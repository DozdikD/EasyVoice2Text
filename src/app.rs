//! Application state and the eframe app: hotkeys, audio, ASR, auto-stop,
//! recording lifecycle and hotkey capture.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use arboard::Clipboard;
use eframe::egui::{self, Context, ViewportCommand};
use global_hotkey::hotkey::{HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tinyasr::{Event, Models, Session, Word};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsWindow, SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON,
};

use crate::asr::words_to_text;
use crate::settings::{Settings, GRACE_CHOICES_MS};
use crate::theme;
use crate::ui;
use crate::win32::*;

/// Fixed hotkey that toggles the debug log window.
const LOG_HOTKEY_STR: &str = "ctrl+shift+KeyD";
/// Repaint interval for the recording pulse, ms.
const PULSE_MS: u64 = 66;
/// Log history cap in lines (older lines are trimmed).
const LOG_MAX_LINES: usize = 4000;
/// Log-line sender installed by App::new: log_line routes through it so
/// hook-thread lines never race the UI thread's log_hist.
static LOG_TX: std::sync::Mutex<Option<mpsc::Sender<String>>> = std::sync::Mutex::new(None);
/// Lines logged before App::new installs LOG_TX and the APP pointer
/// (startup model loads): buffered and replayed into log_hist once the
/// App exists — the log is the only place that can say so, and dropping
/// the startup errors would hide a broken model pack from the console.
static PRE_LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// Mirror of settings.ptt for the watcher thread: the hotkey channel
/// carries a snapshot taken AT EVENT TIME, so toggling PTT in the menu
/// between press and release cannot mismatch the events.
pub static PTT: AtomicBool = AtomicBool::new(false);
/// Synchronized mirror of `settings.lang` for threads that read the
/// language without borrowing App (the update-check loop): the UI
/// thread rewrites that String in `select_lang`, and a concurrent
/// read through the raw App pointer would be a data race.
pub static LANG_MIRROR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Mirror of `settings.applied_tag` for the update-check thread: the tag
/// of the release that was already applied. A rebuilt asset carrying the
/// SAME tag would otherwise re-trigger the update loop after every
/// relaunch (the relaunched build still reports the old version).
pub static APPLIED_MIRROR: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// How long the captured hotkey combo stays visible on the widget, ms.
const PREVIEW_MS: u64 = 1500;
/// Voice activation: speech must accumulate this many above-gate samples
/// (100 ms at 16 kHz) before it starts a recording — sample-count based, so
/// chunk batches and frame pacing cannot skew it. Short clicks and cough-like
/// bursts never reach it; a spoken word always does. The pre-roll covers the
/// accumulated part, so a short hold only costs responsiveness, never audio.
const VOICE_HOLD_SAMPLES: usize = 16_000 * 100 / 1000;
/// Voice activation: silence longer than this (ms worth of samples) resets
/// the accumulated run — pauses between syllables (up to this) do not. The
/// budget is deliberate: spaced impulses stack through it, so two desk taps
/// (or a tap then a word) start the recording — tap-to-start is a feature.
const VOICE_GAP_MS: u128 = 120;
const VOICE_GAP_SAMPLES: usize = (16_000 * VOICE_GAP_MS / 1000) as usize;
/// Voice activation: pre-roll kept in idle so the first word of the
/// triggered recording is not clipped (seconds of 16 kHz mono).
const PREROLL_SECS: f64 = 0.7;
/// Voice activation: pause after a recording ends before the trigger can
/// fire again — the tail of the user's own phrase must not re-trigger it.
const VOICE_COOLDOWN_MS: u128 = 1000;
/// Voice activation + auto-stop on: fixed safety cap on a single recording
/// (seconds). With auto-stop the recording always ends on silence, so the
/// cap only guards against a never-ending stream of sound.
const VOICE_AUTOSTOP_CAP_SECS: u32 = 90;

/// UI mode of the widget.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Idle,
    Recording,
    /// Waiting for the user to press a new hotkey combination.
    Capture,
}

impl Mode {
    const fn as_u8(self) -> u8 {
        match self {
            Mode::Idle => 0,
            Mode::Recording => 1,
            Mode::Capture => 2,
        }
    }
    const fn from_u8(v: u8) -> Mode {
        match v {
            1 => Mode::Recording,
            2 => Mode::Capture,
            _ => Mode::Idle,
        }
    }
}

pub struct App {
    pub settings: Settings,
    /// Mode as a raw discriminant: the hook thread reads it cross-thread,
    /// so it must be an atomic (a plain enum field would be a data race).
    pub mode: AtomicU8,
    /// Captured hotkey combo shown on the widget (cleared on next capture).
    pub capture_preview: String,
    /// Deadline while the capture preview stays visible after a successful
    /// capture (the mode flips to Idle immediately, the text must survive).
    pub preview_until: Option<Instant>,
    pub manager: GlobalHotKeyManager,
    pub rec_hotkey: HotKey,
    pub log_hotkey: HotKey,
    /// Cached HWND of the widget window (for the window icon).
    widget_hwnd: usize,
    win_icon_set: bool,
    /// Log lines rendered by the glass console window (owned by the UI
    /// thread; hook-thread lines arrive through `log_rx`).
    pub log_hist: Vec<String>,
    /// Log lines sent from other threads (tray clicks, icon errors).
    pub log_rx: mpsc::Receiver<String>,
    /// True while the current recording was started by a push-to-talk press:
    /// release finishes it even if the PTT checkbox was toggled off mid-hold.
    pub ptt_rec: bool,
    /// Id of the combo whose hold started the current PTT recording: the
    /// release must match IT, not the current rec_hotkey.id() — the user
    /// can change the hotkey mid-hold through the menu, and the release
    /// event carries the id of the combo that was physically pressed.
    pub ptt_hold_id: Option<u32>,
    /// True while a hotkey hold started in toggle mode (not PTT): switching
    /// PTT on mid-hold must not turn the release into a stop.
    pub toggle_hold: bool,
    /// Capture keys forwarded from the hook thread (vk code + modifiers
    /// read on the hook thread at the moment of the event).
    pub key_rx: mpsc::Receiver<(u32, Modifiers)>,
    /// Update-check results from the worker thread: a newer release tag
    /// (the check only sends when there is one; failures log instead).
    update_rx: mpsc::Receiver<String>,
    /// Update-pipeline stages from the worker thread (status window).
    update_status_rx: mpsc::Receiver<crate::update::Stage>,
    // Recording pipeline. The session borrows `models` inside this same App;
    // sound because App is boxed once and only ever accessed via the raw
    // pointer (never moved afterwards), and `app()` hands out &'static mut.
    session: Option<Session<'static>>,
    buf: Vec<f32>,
    acc: Vec<Word>,
    eou_deadline: Option<Instant>,
    /// Last moment the mic level was above the voice gate. Word/Eou pushes
    /// count the grace from here (not from the event arrival): delayed
    /// ASR events would otherwise stretch the pause past the user's grace.
    /// Also logged on auto-stop together with `arm_src`.
    last_loud: Option<Instant>,
    /// Which event armed the deadline last ("level"/"words"/"eou"); logged
    /// on auto-stop.
    arm_src: &'static str,
    started_at: Option<Instant>,
    /// True when the CURRENT recording was started by the voice trigger
    /// (not by the hotkey/PTT or a widget click): only voice recordings
    /// are subject to the length cap.
    rec_by_voice: bool,
    /// Voice-activation trigger: rolling pre-roll of idle chunks (so the
    /// first word is not clipped when speech starts the recording), the
    /// accumulated above-gate run with its silence budget, and the
    /// post-stop cooldown. All sample/Instant based, never frame based.
    pub preroll: Vec<f32>,
    pub voice_run: usize,
    pub voice_gap: usize,
    pub voice_cooldown: Option<Instant>,
    pub target_hwnd: AtomicUsize,
    pub level: f32,
    /// Smoothed mic level (per-frame lerp) for organic ring width and disc
    /// breathing instead of per-frame jitter.
    pub lvl_smooth: f32,
    /// Recording-ring fade in/out (0..1) so the ring never pops.
    pub rec_fade: f32,
    /// Sonar ripple phase, advanced per second scaled by the mic level.
    pub ripple_ph: f32,
    /// Last frame timestamp for the ripple-phase delta.
    pub frame_at: Instant,
    /// Spawn-animation start (scale + fade in); None once settled.
    pub spawn_at: Option<Instant>,
    /// Widget window top-left captured when the spawn animation started;
    /// the window slides up from here to its final spot.
    pub spawn_base: Option<egui::Pos2>,
    /// Frames to skip before capturing spawn_base (lets the placement
    /// viewport command land so the slide starts from the resting spot).
    pub spawn_arm: u32,
    /// Collapse-to-tray animation start (mirror of the spawn, faster);
    /// None once the window is hidden.
    pub collapse_at: Option<Instant>,
    /// Widget window top-left captured when the collapse started; the
    /// window slides back down from here before hiding.
    pub collapse_base: Option<egui::Pos2>,
    /// Gesture hint timer (tooltip dismissed after 5 s or first click).
    pub hint_at: Option<Instant>,
    /// Hint already dismissed this run (shown at every launch).
    pub hint_done: bool,
    /// Animated position of the gestures-hint switch knob (0..1).
    pub sw_anim: f32,
    /// Animated knob position of the autostart switch (0..1).
    pub as_w_anim: f32,
    /// Animated knob positions of the recording switches (0..1).
    pub ptt_anim: f32,
    pub autostop_anim: f32,
    pub sounds_anim: f32,
    /// Animated knob position of the voice-activation switch (0..1).
    pub voice_anim: f32,
    /// Animated segment indices of the segmented controls (pause, theme).
    pub seg_grace_anim: f32,
    pub seg_theme_anim: f32,
    /// Animated segment index of the recording length cap.
    pub seg_cap_anim: f32,
    /// Startup welcome toast clock: set at launch (when the widget is
    /// visible); None once shown/expired or cancelled by recording.
    pub welcome_at: Option<Instant>,
    /// True while the welcome toast should be drawn (set per frame).
    pub welcome_now: bool,
    /// Last measured content height of the welcome toast (for its
    /// vertical centering; one-frame lag is invisible on a static line).
    pub welcome_h: f32,
    /// Welcome toast entrance animation progress (0..1, smoothstepped).
    pub welcome_p: f32,
    /// Instant the entrance animation started (first frame the toast shows).
    pub welcome_anim_t: Option<Instant>,
    /// Typewriter progress of the welcome text (0..1); runs after the
    /// entrance settles and types the greeting out char by char.
    pub welcome_tp: f32,
    /// Newer release tag found by the update check: drives the green menu
    /// badge and the update toast. None while fresh or not checked yet.
    pub update: Option<String>,
    /// Auto-hide deadline of the update toast (the menu badge stays).
    pub update_toast_until: Option<Instant>,
    /// True once the update toast has actually been drawn at least once
    /// since it was armed: an expiry without a draw means the root window
    /// was hidden (collapsed to the tray) the whole time, and the toast
    /// gets a fresh window instead of being dropped unseen.
    pub update_toast_shown: bool,
    /// Live stage of a running update (status window); None when idle.
    pub upd_status: Option<crate::update::Stage>,
    /// System user name for the welcome message.
    pub user_name: String,
    pub pulse: u32,
    // Drag state for the widget (egui drives the native window move).
    pub drag_moved: bool,
    /// Release-after-drag happened: persist the drop spot on the NEXT
    /// frame, when the OS-drag rect has caught up with the real window.
    pub drag_persist: bool,
    /// Window rect at the last held frame: OS drag keeps the pointer still
    /// inside the widget, so movement is detected through this instead of
    /// egui's drag events. None while no button is held.
    pub drag_prev: Option<egui::Pos2>,
    /// Window rect at the FIRST held frame of the current gesture: the
    /// per-frame 1.5 pt threshold misses SLOW drags (every step under
    /// the threshold), so the release compares the TOTAL travel against
    /// this origin instead. None while no button is held.
    pub drag_start: Option<egui::Pos2>,
    /// The gesture began while the collapse slide was running: its window
    /// travel belongs to the animation, not to the user — the release must
    /// not persist the mid-slide spot (which would sink the resting spot
    /// by up to 30 pt for the next spawn/collapse cycle).
    pub drag_collapse: bool,
    /// One-shot: the grab block's snap handoff armed the current gesture
    /// at the resting spot (drag_prev/drag_start = base, zero snap delta).
    /// The interaction section's rect watch must skip this frame — the
    /// pre-snap outer_rect would otherwise overwrite the handoff and the
    /// ~30 pt snap would read as window travel (a click becomes a drag).
    pub drag_snap: bool,
    /// Set when a widget press dismissed the open settings menu: the
    /// matching release-click only closes the menu and must not also
    /// toggle a recording. Cleared at the start of every fresh gesture.
    pub menu_absorb: bool,
    // Menu / first-frame state.
    pub menu_open: bool,
    /// Open-animation clock for the settings menu (None = settled).
    pub menu_at: Option<Instant>,
    /// Content of the settings menu measured at least once for the current
    /// window generation: the window stays hidden until then, so the first
    /// visible frame already sits at the real measured anchor (see ui::menu).
    pub menu_ready: bool,
    /// Theme+HWND a glass window was last styled with; avoids the per-frame
    /// DWM churn that flickered the acrylic backdrop.
    pub menu_styled: Option<(bool, usize)>,
    pub log_styled: Option<(bool, usize)>,
    pub bubble_styled: Option<(bool, usize)>,
    /// Settings-menu window height in points; re-measured from the content
    /// every frame so the window always fits everything (see ui::menu).
    pub menu_h: f32,
    /// Console window size in points (fixed — the console is not resizable).
    pub log_w: f32,
    pub log_h: f32,
    /// Live transcription shown in the bubble while recording.
    pub live_text: String,
    /// Bubble window height in points; re-measured from the content
    /// every frame (see ui::bubble).
    pub bubble_h: f32,
    pub grace_choice: u8,
    pub positioned: bool,
    pub vis_synced: Option<bool>,
    /// Current Windows theme (for adapting egui visuals); polled every 2 s.
    pub theme_light: bool,
    pub theme_at: Instant,
    // Microphone.
    pub host: cpal::Host,
    pub stream: Option<cpal::Stream>,
    /// Recording start/stop blips (None when no output device exists).
    pub sfx: crate::sfx::Sfx,
    pub audio_tx: mpsc::Sender<Vec<f32>>,
    pub audio_rx: mpsc::Receiver<Vec<f32>>,
    /// Hotkey events forwarded from the watcher thread, each paired with
    /// the push-to-talk flag snapshot taken at event time.
    pub hotkey_rx: mpsc::Receiver<(GlobalHotKeyEvent, bool)>,
    pub models: Models,
    pub quitting: bool,
    /// The exit sequence (flush + remove_tray + Close) fires once: the
    /// viewport close is asynchronous, and extra frames would repeat it.
    pub quit_cmd_sent: bool,
    /// Update restart: the moment (a short visible "Restarting" frame) at
    /// which the app takes the normal exit path after the new build is
    /// spawned — remove_tray + viewport close instead of a hard
    /// process::exit that skipped them and left a ghost tray icon.
    pub quit_at: Option<Instant>,
}

impl App {
    pub fn mode(&self) -> Mode {
        Mode::from_u8(self.mode.load(Ordering::Relaxed))
    }
    pub fn set_mode(&self, m: Mode) {
        self.mode.store(m.as_u8(), Ordering::Relaxed);
    }

    /// Switch the decode language. When the loaded pack does not carry the
    /// code, the pack that does is loaded and swapped in live (the active
    /// session is dropped first; the next recording starts on the new model).
    /// `Err` carries a message for a pack that cannot be loaded.
    pub fn select_lang(&mut self, code: &str) -> Result<(), String> {
        if code == self.settings.lang {
            return Ok(());
        }
        // A switch mid-dictation settles the running recording first: the
        // swap below drops the session, and the live loop would otherwise
        // unwrap a missing one (or silently lose the dictation).
        if self.mode() == Mode::Recording {
            finish_recording();
        }
        if !self.models.langs().contains(&code) {
            let pack = crate::asr::pack_for(code)
                .ok_or_else(|| format!("no model pack carries \"{code}\""))?;
            // Drop the running session before its models move out from
            // under it (Session borrows `models` through the app pointer).
            self.session = None;
            let m =
                crate::asr::load_pack(&pack, crate::asr::threads()).map_err(|e| e.to_string())?;
            self.models = m;
            log_line(&format!("model pack: {}", pack.display()));
        }
        self.settings.lang = code.to_string();
        *LANG_MIRROR.lock().unwrap_or_else(|e| e.into_inner()) = self.settings.lang.clone();
        self.settings.save();
        Ok(())
    }

    /// Re-arm (or clear) the silence deadline from the outside — the menu's
    /// autostop toggle: a stale deadline armed before the flag was
    /// switched off would fire the instant autostop comes back, stopping
    /// the recording although speech never actually paused. A live PTT
    /// hold is excluded like the in-loop arm sites are: the hold ends on
    /// release, and a deadline firing under the still-held key would
    /// break the PTT contract.
    pub fn rearm_eou_deadline(&mut self) {
        self.eou_deadline = if self.settings.autostop && !self.ptt_rec {
            Some(Instant::now() + Duration::from_millis(self.settings.grace_ms))
        } else {
            None
        };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        models: Models,
        settings: Settings,
        host: cpal::Host,
        audio_tx: mpsc::Sender<Vec<f32>>,
        audio_rx: mpsc::Receiver<Vec<f32>>,
        hotkey_rx: mpsc::Receiver<(GlobalHotKeyEvent, bool)>,
        key_rx: mpsc::Receiver<(u32, Modifiers)>,
        update_rx: mpsc::Receiver<String>,
        update_status_rx: mpsc::Receiver<crate::update::Stage>,
    ) -> App {
        // The debug console never reopens on its own at startup: only the
        // widget shows until the user opens it (menu button / Ctrl+Shift+D),
        // even if the app was quit with the console open.
        let mut settings = settings;
        settings.log_visible = false;
        // The widget always greets a fresh launch: a previous session that
        // ended collapsed in the tray must not drag the next one into the
        // tray — and since the welcome toast only arms for a visible widget
        // (welcome_at below), a hidden start would silently drop it too.
        // Session-only reset: the ini keeps whatever was last saved there.
        settings.overlay_visible = true;
        // The persisted segment choice wins: a custom pause of exactly a
        // preset value (2/5/10 s) is indistinguishable from the preset in
        // grace_ms alone, and deriving the selection from the value would
        // silently flip the custom segment back to a preset on restart.
        // Old inis without the key fall back to deriving it from grace_ms
        // (an off-preset value means the custom segment was active).
        let grace_choice = if settings.grace_choice_saved {
            settings.grace_choice.min(GRACE_CHOICES_MS.len() as u8)
        } else {
            GRACE_CHOICES_MS
                .iter()
                .position(|&m| m == settings.grace_ms)
                .unwrap_or(GRACE_CHOICES_MS.len()) as u8
        };
        // An off-preset legacy value (the old 7 s preset, a hand-edited
        // ini) lands on the custom segment: adopt it into custom_grace_ms,
        // the field that segment shows and edits, or the menu would
        // display the stale custom default while the old value applies.
        if !GRACE_CHOICES_MS.contains(&settings.grace_ms) {
            settings.custom_grace_ms = settings.grace_ms;
        }
        // Persist the derived selection back into settings: the local
        // copy feeds App and the menu, but settings still carries the
        // struct default — the first save() would write grace_choice=1
        // while the behaviour uses the derived value, and after the
        // restart the menu would highlight a preset the pause does not
        // match (off-preset legacy value: menu "5 s", behaviour 7 s).
        settings.grace_choice = grace_choice;
        // A stale/foreign language code would panic every session: fall back
        // to Russian when the loaded pack carries it, else to its first
        // language.
        if !models.langs().contains(&settings.lang.as_str()) {
            settings.lang = if models.langs().contains(&"ru") {
                "ru".to_string()
            } else {
                models.langs().first().map(|l| l.to_string()).unwrap_or_default()
            };
        }
        // Log plumbing: the UI thread owns log_hist; other threads (tray,
        // icon errors) send through the channel installed here.
        let (log_tx, log_rx) = mpsc::channel::<String>();
        // Poison-tolerant like the rest of the code: a panic in the UI
        // thread must not brick logging for the hook thread too.
        *LOG_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(log_tx);
        PTT.store(settings.ptt, Ordering::Relaxed);
        // The sound engine holds its own default_host() handle; the
        // struct's host moves into the App for the input stream.
        let sfx = crate::sfx::Sfx::new();
        App {
            mode: AtomicU8::new(Mode::Idle.as_u8()),
            capture_preview: String::new(),
            preview_until: None,
            manager: GlobalHotKeyManager::new().expect("failed to init hotkey manager"),
            rec_hotkey: settings.hotkey,
            log_hotkey: LOG_HOTKEY_STR.parse().expect("bad log hotkey"),
            widget_hwnd: 0,
            win_icon_set: false,
            log_hist: {
                // Replay the pre-App lines (startup model loads) so the
                // console shows them from the first open.
                let mut hist = Vec::new();
                for l in PRE_LOG.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
                    push_hist(&mut hist, l);
                }
                hist
            },
            log_rx,
            ptt_rec: false,
            ptt_hold_id: None,
            toggle_hold: false,
            key_rx,
            update_rx,
            update_status_rx,
            session: None,
            buf: Vec::new(),
            acc: Vec::new(),
            eou_deadline: None,
            last_loud: None,
            arm_src: "level",
            started_at: None,
            rec_by_voice: false,
            preroll: Vec::new(),
            voice_run: 0,
            voice_gap: 0,
            voice_cooldown: None,
            target_hwnd: AtomicUsize::new(0),
            level: 0.0,
            lvl_smooth: 0.0,
            rec_fade: 0.0,
            ripple_ph: 0.0,
            frame_at: Instant::now(),
            // The widget fades/scales in on the first frame too.
            spawn_at: Some(Instant::now()),
            spawn_base: None,
            spawn_arm: 2,
            collapse_at: None,
            collapse_base: None,
            hint_at: None,
            // Same invariant the menu toggle keeps (menu.rs: a disabled
            // hint is a done hint): the restore paths gate on hint_done,
            // so starting with the hint off must not send them into a
            // Visible(true) command that draw_hint cancels the same frame.
            hint_done: !settings.hint_enabled,
            sw_anim: if settings.hint_enabled { 1.0 } else { 0.0 },
            as_w_anim: if settings.autostart { 1.0 } else { 0.0 },
            ptt_anim: if settings.ptt { 1.0 } else { 0.0 },
            autostop_anim: if settings.autostop { 1.0 } else { 0.0 },
            sounds_anim: if settings.sounds { 1.0 } else { 0.0 },
            voice_anim: if settings.voice_mode { 1.0 } else { 0.0 },
            seg_grace_anim: grace_choice as f32,
            seg_cap_anim: crate::settings::cap_choice_idx(settings.max_rec_secs) as f32,
            seg_theme_anim: match settings.theme {
                None => 0.0,
                Some(true) => 1.0,
                Some(false) => 2.0,
            },
            // Welcome toast only when the widget is actually visible at
            // startup; recording cancels it (bubble shows live text).
            welcome_at: if settings.overlay_visible {
                Some(Instant::now())
            } else {
                None
            },
            welcome_now: false,
            welcome_h: 0.0,
            welcome_p: 0.0,
            welcome_anim_t: None,
            welcome_tp: 0.0,
            user_name: std::env::var("USERNAME").unwrap_or_default(),
            update: None,
            update_toast_until: None,
            update_toast_shown: false,
            upd_status: None,
            pulse: 0,
            drag_moved: false,
            drag_persist: false,
            drag_prev: None,
            drag_start: None,
            drag_collapse: false,
            drag_snap: false,
            menu_absorb: false,
            menu_open: false,
            menu_at: None,
            menu_ready: false,
            menu_styled: None,
            log_styled: None,
            bubble_styled: None,
            menu_h: 560.0,
            log_w: 560.0,
            log_h: 340.0,
            live_text: String::new(),
            bubble_h: 48.0,
            grace_choice,
            positioned: false,
            vis_synced: None,
            theme_light: settings.theme.unwrap_or_else(os_light_theme),
            theme_at: Instant::now(),
            host,
            stream: None,
            sfx,
            audio_tx,
            audio_rx,
            hotkey_rx,
            models,
            quitting: false,
            quit_cmd_sent: false,
            quit_at: None,
            settings,
        }
    }
}

thread_local! {
    pub static APP: Cell<*mut App> = const { Cell::new(std::ptr::null_mut()) };
}

/// The one and only App instance (single-threaded app; hooks and callbacks
/// all run on the main thread).
pub fn app() -> &'static mut App {
    unsafe { &mut *APP.with(|c| c.get()) }
}

/// Append a line to the log history (rendered by the console viewport).
pub fn log_line(s: &str) {
    // Stamp the event time on the CALLING thread (the UI thread and the
    // hook thread both log): "[HH:MM:SS] text", which the console paints
    // with a tinted timestamp prefix.
    let s = format!("[{}] {}", crate::win32::now_hms(), s);
    // Route through the channel once installed: log_line is also called
    // from the hook thread (tray events, icon errors), and log_hist has a
    // single owner — the UI thread, which folds `log_rx` in logic().
    let tx = LOG_TX.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = tx.as_ref() {
        let _ = tx.send(s.to_string());
        return;
    }
    drop(tx);
    // tx is None only before App::new installs it (the startup model
    // load logs here): nobody owns the history yet — buffer the line
    // for replay into log_hist (see PRE_LOG) instead of dropping it,
    // so a broken model pack stays visible in the console. From App::new
    // on the channel above takes every line, and the APP pointer is
    // stored only AFTER the constructor returns — there is no window
    // where a direct push_hist into the thread-local could run.
    let mut buf = PRE_LOG.lock().unwrap_or_else(|e| e.into_inner());
    buf.push(s);
    if buf.len() > LOG_MAX_LINES {
        let cut = buf.len() - LOG_MAX_LINES;
        buf.drain(..cut);
    }
}

fn push_hist(hist: &mut Vec<String>, s: String) {
    hist.push(s);
    if hist.len() > LOG_MAX_LINES {
        let cut = hist.len() - LOG_MAX_LINES;
        hist.drain(..cut);
    }
}

// ---------------------------------------------------------------------------
// Log window / capture / recording lifecycle
// ---------------------------------------------------------------------------

pub fn toggle_log() {
    let a = app();
    a.settings.log_visible = !a.settings.log_visible;
    a.settings.save();
}

/// Apply the active theme (manual menu choice or OS) right now: egui
/// visuals plus the native chrome of the root window. The glass windows
/// re-style themselves from `theme_light` on their next frame.
pub fn apply_theme_now(a: &mut App, ctx: &Context) {
    let light = a.settings.theme.unwrap_or_else(os_light_theme);
    a.theme_light = light;
    theme::apply_theme(ctx, light);
    style_widget_window(light);
    ctx.request_repaint();
}

/// Menu: "Сменить хоткей…". The LL hook is installed once at startup and
/// stays; it only acts while mode == Capture.
pub fn start_capture() {
    let a = app();
    // An in-flight recording ends first (same contract as select_lang):
    // capture mode would otherwise freeze the session mid-decode and the
    // final text would only paste after the hotkey is set.
    if a.mode() == Mode::Recording {
        finish_recording();
    }
    let u = crate::i18n::ui(&a.settings.lang);
    a.set_mode(Mode::Capture);
    a.capture_preview.clear();
    a.preview_until = None;
    log_line(u.capture_prompt);
}

/// Leave capture mode. `Some(hk)` registers the new hotkey (falling back to
/// the old one when registration fails); `None` is a plain cancel (Esc).
pub fn end_capture(hk: Option<HotKey>) {
    let a = app();
    let u = crate::i18n::ui(&a.settings.lang);
    if a.mode() != Mode::Capture {
        return;
    }
    if let Some(hk) = hk {
        let old = a.rec_hotkey;
        let _ = a.manager.unregister(old);
        match a.manager.register(hk) {
            Ok(()) => {
                // Show the ACTIVE combination; it must survive the mode
                // flip back to Idle for a moment. (Before the move below.)
                a.capture_preview = hk.to_string();
                a.preview_until = Some(Instant::now() + Duration::from_millis(PREVIEW_MS));
                a.rec_hotkey = hk;
                a.settings.hotkey = hk;
                a.settings.save();
                log_line(&crate::i18n::fill(u.hotkey_new, &[&hk]));
                if hk.id() == a.log_hotkey.id() {
                    // The record branch wins over the log branch on the
                    // same id: say so instead of swallowing the log hotkey.
                    log_line(u.hotkey_clash_log);
                }
            }
            Err(e) => {
                let rolled = a.manager.register(old).is_ok();
                let tail = if rolled {
                    crate::i18n::fill(u.hotkey_kept, &[&old])
                } else {
                    crate::i18n::fill(u.hotkey_rollback_fail, &[&old])
                };
                // Preview what actually stayed active (the old hotkey),
                // not the rejected one.
                a.capture_preview = old.to_string();
                a.preview_until = Some(Instant::now() + Duration::from_millis(PREVIEW_MS));
                log_line(&format!(
                    "{}, {}",
                    crate::i18n::fill(u.hotkey_not_reg, &[&e]),
                    tail
                ));
            }
        }
    } else {
        log_line(u.capture_cancelled);
    }
    a.set_mode(Mode::Idle);
}

pub fn toggle_recording() {
    if app().mode() == Mode::Recording {
        finish_recording();
    } else {
        // Widget click: never a voice-triggered recording (the cap below).
        app().rec_by_voice = false;
        start_recording();
    }
}

/// Apply the found update: download, swap the exe, relaunch into it. The
/// transfer runs on a worker thread (the UI keeps rendering); success arms
/// the restart-exit (see quit_at) once the new build is spawned, an error
/// is logged.
pub fn do_update(a: &mut App) {
    if a.upd_status.is_some() {
        // An update is already running: extra clicks do nothing.
        return;
    }
    let Some(tag) = a.update.clone() else {
        return;
    };
    let u = crate::i18n::ui(&a.settings.lang);
    log_line(&crate::i18n::fill(u.update_start, &[&tag]));
    let lang = a.settings.lang.clone();
    // The status window appears right away; the worker reports each stage.
    a.upd_status = Some(crate::update::Stage::Download(0, 0));
    // Fresh download: drop the previous run's speed/ETA cache.
    crate::ui::widget::reset_dl_cache();
    std::thread::spawn(move || {
        match crate::update::apply(&tag, &lang) {
            // Success: apply() reported Stage::Restart, which arms quit_at
            // on the UI side; the process exits through the normal path.
            Ok(()) => {}
            Err(e) => {
                log_line(&crate::i18n::fill(u.update_err, &[&e]));
                crate::update::send_stage(crate::update::Stage::Failed(e));
            }
        }
    });
}

pub fn start_recording() {
    // Clicking the widget while a hotkey capture is pending cancels it,
    // otherwise the LL hook would stay installed and swallow the keyboard.
    if app().mode() == Mode::Capture {
        end_capture(None);
    }
    let a = app();
    let u = crate::i18n::ui(&a.settings.lang);
    match Session::new(&a.models, &a.settings.lang, Default::default()) {
        Ok(s) => a.session = Some(s),
        Err(e) => {
            // Degraded start: log and stay idle instead of killing the app.
            // A failed start must not leave ptt_rec/toggle_hold armed: the
            // release event that would clear them may never come.
            a.ptt_rec = false;
            a.ptt_hold_id = None;
            a.toggle_hold = false;
            // Voice mode retries on the NEXT loud chunk — without a cooldown
            // a persistently failing session (broken pack) would re-enter
            // start_recording every ~1 s and spam the log.
            a.voice_cooldown = Some(Instant::now());
            log_line(&crate::i18n::fill(u.session_fail, &[&e]));
            return;
        }
    }
    a.buf.clear();
    a.acc.clear();
    a.live_text.clear();
    // Fresh bubble height: the previous recording's tall card would be
    // born around the "listening…" text and shrink a frame later.
    a.bubble_h = 48.0;
    // Voice activation keeps a pre-roll of idle audio: prepend it so the
    // word that triggered the recording is not clipped (also helps a manual
    // start — the last moments before the click are kept).
    if !a.preroll.is_empty() {
        a.buf.extend_from_slice(&a.preroll);
        a.preroll.clear();
    }
    a.welcome_at = None;
    a.welcome_now = false;
    // Silence guard tied to the user's grace choice: no speech at all means
    // tinyasr emits no Eou, so the session would run to the hard cap. The
    // same grace is used everywhere: session start, word activity and
    // post-phrase Eou. A PTT HOLD never needs the guard: the release ends
    // the session (`ptt_rec` marks exactly that recording — a widget click
    // under the PTT setting is still a toggle and keeps the guard).
    a.eou_deadline = if a.settings.autostop && !a.ptt_rec {
        Some(Instant::now() + Duration::from_millis(a.settings.grace_ms))
    } else {
        None
    };
    // Fresh per recording: a stale last-loud from a previous one would
    // drag word/Eou pushes (and the auto-stop log) into the past.
    a.last_loud = None;
    a.started_at = Some(Instant::now());
    let fg = foreground_hwnd();
    if fg != 0 && !own_hwnd(fg) {
        a.target_hwnd.store(fg, Ordering::Relaxed);
    }
    a.set_mode(Mode::Recording);
    a.pulse = 0;
    if a.settings.sounds {
        a.sfx.start();
    }
    log_line(u.recording);
}

/// Serialises the paste workers: two quick dictations could otherwise
/// interleave clipboard-set / Ctrl+V and paste the newer text twice.
static PASTE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Global mirror of App::quitting for threads that cannot borrow the App
/// (the update worker runs on a fresh thread): it checks this before
/// spawning the relaunch bat, so a Quit during the update is not undone
/// by the restart seconds later.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Record the exit intent for non-UI threads (menu Quit, restart-exit).
pub fn set_quitting(q: bool) {
    QUITTING.store(q, Ordering::Relaxed);
}

/// Whether the app is on its way out.
pub fn quitting() -> bool {
    QUITTING.load(Ordering::Relaxed)
}
/// Number of paste workers still running (clipboard + focus settle +
/// inject). The exit path waits for it to drain: closing the viewport
/// right after `finish_recording` spawned one would kill the paste
/// before the text lands (a regression the sync version never had).
static PASTE_PENDING: AtomicUsize = AtomicUsize::new(0);
/// Epoch-ms of the FIRST frame the exit gate found a paste worker still
/// running (u64::MAX = not started yet): caps the gate's wait at 2 s.
static PASTE_WAIT_SINCE: AtomicU64 = AtomicU64::new(u64::MAX);

/// Exit-gate guard: decrements PASTE_PENDING on drop, so a paste worker
/// that panics mid-body still releases the quit path — without it a stuck
/// counter would hang the exit (the gate's 2 s cap is the other half of
/// the protection, for a wedged-but-alive worker). Declared first inside
/// the worker so it drops last, after the lock guard.
struct PastePending;
impl Drop for PastePending {
    fn drop(&mut self) {
        PASTE_PENDING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Freeze the session, collect the final text, log it, copy to clipboard,
/// then focus the paste target (the last external window the tracker saw —
/// it follows Alt+Tab during the recording) and send Ctrl+V so the text
/// lands in its input field.
pub fn finish_recording() {
    let a = app();
    // PTT bookkeeping: the hold that started this recording is over. Drop
    // the bubble's style cache too — the bubble window is about to close,
    // and a recreated window may reuse the same HWND value.
    a.ptt_rec = false;
    a.ptt_hold_id = None;
    a.bubble_styled = None;
    // Voice activation: the phrase just ended — hold the trigger off for a
    // second so its own tail (or the paste click) cannot re-start recording.
    a.voice_run = 0;
    a.voice_gap = 0;
    a.voice_cooldown = Some(Instant::now());
    let u = crate::i18n::ui(&a.settings.lang);
    if a.settings.sounds {
        a.sfx.stop();
    }
    // Defensive: every caller guards on mode == Recording (which always has
    // a session), so a missing session means a double finish — just settle.
    let Some(mut s) = a.session.take() else {
        a.set_mode(Mode::Idle);
        a.level = 0.0;
        return;
    };
    // Known limitation: chunks that arrive while the blocking finish()
    // decodes (~100-300 ms of speech tail) land in the channel after this
    // drain and are dropped — the session cannot take them anymore.
    while let Ok(chunk) = a.audio_rx.try_recv() {
        a.buf.extend_from_slice(&chunk);
    }
    if !a.buf.is_empty() {
        // The final push can freeze words too (Commit/Replace), exactly
        // like the live loop's pushes: fold them into `acc` before the
        // text is built, or the last committed words of the buffer are
        // lost (finish() only returns what is still open).
        let events = s.push(&a.buf);
        a.buf.clear();
        for ev in events {
            match ev {
                Event::Commit(ws) => a.acc.extend(ws),
                Event::Replace(ws) => a.acc = ws,
                _ => {}
            }
        }
    }
    // Start from the words already frozen during the recording (a pause can
    // end the turn before we stop); finish() adds whatever is still open.
    let mut text = words_to_text(&a.acc);
    for ev in s.finish() {
        match ev {
            Event::Commit(ws) => {
                let t = words_to_text(&ws);
                if text.is_empty() {
                    text = t;
                } else {
                    text.push(' ');
                    text.push_str(&t);
                }
            }
            Event::Replace(ws) => {
                text = words_to_text(&ws);
            }
            _ => {}
        }
    }
    let text = text.trim().to_string();
    a.set_mode(Mode::Idle);
    a.level = 0.0;
    log_line(u.stopped);
    if text.is_empty() {
        log_line(u.no_speech);
        return;
    }
    log_line(&crate::i18n::fill(u.result, &[&text]));
    // Clipboard + focus + paste run on a worker: the 60 ms focus settle and
    // the clipboard round-trip used to freeze every window (widget, menu,
    // bubble) right when the user reaches for the next hotkey. The log
    // lines travel through the same channel as the UI's, so ordering against
    // a fresh user action may interleave — harmless.
    let target0 = a.target_hwnd.load(Ordering::Relaxed);
    let lang = a.settings.lang.clone();
    PASTE_PENDING.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        // Exit-gate guard: drops (and decrements PASTE_PENDING) even if the
        // body below panics — declared first so it outlives the lock guard.
        let _pending = PastePending;
        let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let u = crate::i18n::ui(&lang);
        match Clipboard::new() {
            Ok(mut cb) => {
                if cb.set_text(&text).is_ok() {
                    // Return focus to the window the user was dictating into,
                    // then send Ctrl+V so the text lands in its input field.
                    // Fresh launch with no prior external focus: the tracker
                    // never ran and start_recording only ever sees the
                    // widget's own window — fall back to whatever still has
                    // the foreground (the text is on the clipboard either way).
                    let mut target = target0;
                    if target == 0 {
                        let fg = foreground_hwnd();
                        if fg != 0 && !own_hwnd(fg) {
                            target = fg;
                        }
                    }
                    let mut focused = set_foreground(target);
                    if !focused && target != 0 {
                        // The recorded target died between start and paste:
                        // fall back to whatever still holds the foreground.
                        let fg = foreground_hwnd();
                        if fg != 0 && !own_hwnd(fg) {
                            target = fg;
                            focused = set_foreground(target);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(60));
                    let n = send_ctrl_v();
                    let title = foreground_title();
                    if n > 0 {
                        log_line(&crate::i18n::fill(u.paste_ok, &[&title, &n, &focused]));
                    } else {
                        log_line(&crate::i18n::fill(u.paste_fail, &[&title]));
                    }
                } else {
                    log_line(u.clip_fail);
                }
            }
            Err(e) => log_line(&crate::i18n::fill(u.clip_unavailable, &[&e])),
        }
        // PASTE_PENDING is released by the `_pending` guard on drop (and on
        // a panic unwinding through here) — see its definition above.
    });
}

// ---------------------------------------------------------------------------
// eframe app
// ---------------------------------------------------------------------------

pub struct VoiceApp {
    pub app: App,
}

// No-op drop, on purpose: eframe drops the boxed App when run_native
// returns, but the hook thread and the update thread hold raw App
// pointers (win32::AppPtr) that they keep dereferencing until process
// exit — a freed App would be a use-after-free for them. Suppressing
// the drop keeps the memory mapped for the whole process; the cost is
// one App per process, reclaimed at exit anyway.
impl Drop for VoiceApp {
    fn drop(&mut self) {}
}

impl eframe::App for VoiceApp {
    /// Fully transparent clear color: every window paints its own glass
    /// background (the widget disc, the menu card), so nothing else shows.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    /// App logic: hotkeys, audio, auto-stop. Runs even while the widget
    /// window is hidden (the watcher thread requests repaints on hotkeys).
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // Fold log lines sent by other threads (tray, icon errors) into the
        // history: the UI thread is log_hist's single owner.
        let mut new_lines = false;
        while let Ok(line) = self.app.log_rx.try_recv() {
            push_hist(&mut self.app.log_hist, line);
            new_lines = true;
        }
        if new_lines && self.app.settings.log_visible {
            ctx.request_repaint();
        }
        // Tray icon clicks (set by tray_proc on the hook thread).
        if TRAY_MENU.swap(false, Ordering::Relaxed) {
            // The gesture opens the MENU ONLY: a hidden widget stays hidden
            // until "Show mic" in the menu (or the tray's left click) brings
            // it back. Keeping the root's pass alive on a hidden root is the
            // paint-while-hidden chain below — the root's ui pass is what
            // registers the menu viewport and reveals it once measured.
            // A second tray click while the menu is already open must not
            // restart the slide-in (it would also reset the measured
            // height for a frame): the menu stays as it is.
            if !self.app.menu_open {
                self.app.menu_open = true;
                // Re-scan models/ so a pack dropped while the app runs shows up.
                crate::asr::refresh_packs();
                self.app.menu_at = Some(Instant::now());
                self.app.menu_ready = false;
            }
        }
        // Menu open on a HIDDEN root: eframe runs no pass for a hidden root
        // window, and the root's ui pass is what registers the menu viewport
        // (show_viewport_immediate) and reveals it once the style and the
        // content measure are ready. A single paint-while-hidden request from
        // the gesture frame would leave the menu created but never revealed,
        // so re-queue it every frame while this state lasts; the chain stops
        // by itself the moment the menu closes or the root shows again.
        if self.app.menu_open && self.app.vis_synced == Some(false) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        if TRAY_TOGGLE.swap(false, Ordering::Relaxed) {
            self.app.settings.overlay_visible = !self.app.settings.overlay_visible;
            self.app.settings.save();
            // While dictating the widget stays visible even when the user
            // collapses to the tray (right-click target for the menu): only
            // play the spawn animation when it is a genuine reveal.
            let rec = self.app.mode() == Mode::Recording;
            let want = self.app.settings.overlay_visible || rec;
            if want {
                self.app.collapse_at = None;
                self.app.collapse_base = None;
                if !rec {
                    self.app.spawn_at = Some(Instant::now());
                    self.app.spawn_arm = 0;
                }
            } else {
                // Collapsing to the tray: the disc folds away (widget-side
                // animation) and the window hides on the last frame.
                // The menu closes fully with the widget: restoring from the
                // tray must not bring an open menu back.
                self.app.menu_open = false;
                self.app.menu_at = None;
                self.app.menu_ready = false;
                self.app.collapse_base = None;
                // Hide the companion windows THIS frame, not on the last
                // collapse frame: their draw gates (menu_open/welcome) are
                // already off, so leaving them up would freeze them beside
                // the shrinking disc for the whole ~350 ms slide. Every
                // other hide path does the same.
                ui::menu::set_menu_visible(ctx, false);
                if glass_window_exists("v2t_upd") {
                    ctx.send_viewport_cmd_to(
                        egui::ViewportId::from_hash_of("v2t_upd"),
                        ViewportCommand::Visible(false),
                    );
                }
                ui::bubble::set_bubble_visible(ctx, false);
                ui::shared::set_hint_visible(ctx, false);
                if self.app.vis_synced == Some(false) {
                    // Root already hidden (the update hid it): draw_widget
                    // renders no frames, so an armed collapse_at would never
                    // complete and the 16 ms cadence gate would spin in the
                    // tray forever. There is no fold left to animate.
                    self.app.collapse_at = None;
                } else {
                    self.app.collapse_at = Some(Instant::now());
                }
            }
            // Apply right here: a hidden root window may render no frames,
            // so the ui()-side visibility sync would never run.
            self.app.vis_synced = Some(want);
            if want {
                ui::shared::set_widget_visible(ctx, want);
            }
            // The console follows its OWN flag (same rule as the generic
            // vis-sync block): overlay_visible alone would re-show a
            // console the user closed with X before collapsing.
            ui::shared::set_log_visible(
                ctx,
                self.app.settings.overlay_visible && self.app.settings.log_visible,
            );
            // Hint follows its OWN dismissed flag: draw_hint hides the
            // window while hint_done (or welcome), so re-showing it here
            // would flash one frame of a window the same frame's ui pass
            // hides again (the TRAY_MENU path above already gates it).
            if want && !self.app.hint_done {
                ui::shared::set_hint_visible(ctx, want);
            }
            ctx.request_repaint();
        }
        // Give the native window our mic icon (taskbar / alt-tab) once the
        // widget window exists.
        // Re-validate the cached hwnd first: winit could re-create the
        // widget window (a new HWND value), and the icon must follow it —
        // a stale latched flag would leave the new window with the winit
        // default forever. IsWindow on a dead handle is cheap.
        if self.app.win_icon_set
            && self.app.widget_hwnd != 0
            && unsafe { IsWindow(self.app.widget_hwnd as HWND) } == 0
        {
            self.app.widget_hwnd = 0;
            self.app.win_icon_set = false;
        }
        if !self.app.win_icon_set {
            if self.app.widget_hwnd == 0 {
                self.app.widget_hwnd = find_window(WIDGET_TITLE);
            }
            if self.app.widget_hwnd != 0 {
                // Shared with the tray icon (created once, destroyed on
                // exit). Latch only on a NON-EMPTY icon: a transient
                // DIB/DC failure returning 0 would otherwise bake the
                // winit default icon into the taskbar for good, while
                // the tray has its own retry for exactly this case.
                let icon = crate::win32::mic_icon() as isize;
                if icon != 0 {
                    self.app.win_icon_set = true;
                    unsafe {
                        SendMessageW(
                            self.app.widget_hwnd as HWND,
                            WM_SETICON,
                            ICON_SMALL as _,
                            icon,
                        );
                        SendMessageW(self.app.widget_hwnd as HWND, WM_SETICON, ICON_BIG as _, icon);
                    }
                }
            }
        }
        // First frame: place the widget window (saved position or centered).
        if !self.app.positioned {
            self.app.positioned = true;
            match (self.app.settings.overlay_x, self.app.settings.overlay_y) {
                (Some(x), Some(y)) => {
                    // Mixed-DPI: the saved spot lives in the point space of
                    // the monitor where it was dragged. When the widget lands
                    // on a monitor with a different scale, convert through
                    // physical pixels so it appears at the same physical
                    // spot instead of being rescaled by the new ppp. Old
                    // inis without overlay_ppp keep the plain interpretation.
                    let mut cx = x as f32;
                    let mut cy = y as f32;
                    if let Some(saved_ppp) = self.app.settings.overlay_ppp {
                        let now_ppp = ctx.viewport(|v| v.input.pixels_per_point).max(0.01);
                        if (saved_ppp - now_ppp).abs() > 0.01 {
                            let k = saved_ppp / now_ppp;
                            cx *= k;
                            cy *= k;
                        }
                    }
                    ui::shared::move_widget_center(
                        ctx,
                        cx + ui::shared::WIDGET_PT / 2.0,
                        cy + ui::shared::WIDGET_PT / 2.0,
                    )
                }
                _ => ui::shared::center_widget(ctx),
            }
        }
        // Keep the native window visibility in sync with settings. The
        // Option starts unsynced so the first frame always applies it —
        // and App::new forces overlay_visible=true at launch, so that
        // first frame always takes the SHOW branch below.
        let want = self.app.settings.overlay_visible
            // While dictating the disc shows even when "hidden", so there is
            // always a right-click target to get the menu back.
            || self.app.mode() == Mode::Recording;
        if self.app.vis_synced != Some(want) {
            self.app.vis_synced = Some(want);
            if want {
                self.app.collapse_at = None;
                self.app.collapse_base = None;
                ui::shared::set_widget_visible(ctx, want);
                // Shown only because dictation started while collapsed to the
                // tray: play the spawn animation instead of popping in.
                if !self.app.settings.overlay_visible {
                    self.app.spawn_at = Some(Instant::now());
                    self.app.spawn_arm = 0;
                }
            } else {
                // Mirror of the spawn, faster: fold away, then hide.
                self.app.collapse_at = Some(Instant::now());
                self.app.collapse_base = None;
                // Same contract as the tray toggle: the menu closes fully
                // with the widget.
                self.app.menu_open = false;
                self.app.menu_at = None;
                self.app.menu_ready = false;
                // Same-frame companion hide as the tray toggle (its
                // comment: "Every other hide path does the same"). The
                // menu is the critical one — draw_menu is gated by
                // menu_open and runs no further, so its window would
                // freeze beside the shrinking disc for the whole ~350 ms
                // slide. Toast/bubble/hint self-heal at collapse
                // completion, but hiding them here keeps this path
                // identical to the tray one.
                ui::menu::set_menu_visible(ctx, false);
                if glass_window_exists("v2t_upd") {
                    ctx.send_viewport_cmd_to(
                        egui::ViewportId::from_hash_of("v2t_upd"),
                        ViewportCommand::Visible(false),
                    );
                }
                ui::bubble::set_bubble_visible(ctx, false);
                ui::shared::set_hint_visible(ctx, false);
            }
            // The console follows the hide/show setting AND its own
            // log_visible flag, not the recording exception: collapsing to
            // the tray hides it, restoring brings it back only if it was
            // open (overlay_visible alone would re-show a user-closed
            // console).
            ui::shared::set_log_visible(
                ctx,
                self.app.settings.overlay_visible && self.app.settings.log_visible,
            );
            // Same hint gate as the TRAY_TOGGLE path above: no one-frame
            // ghost of a window draw_hint re-hides this very frame.
            if want && !self.app.hint_done {
                ui::shared::set_hint_visible(ctx, want);
            }
        }
        // Escape closes the settings menu (the LL hook swallows keys during
        // hotkey capture, so the two never conflict).
        if self.app.menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            // Save here as well: Esc while the pointer still drags the
            // mic-sensitivity slider never fires its drag_stopped save.
            self.app.settings.save();
            self.app.menu_open = false;
            self.app.menu_at = None;
            self.app.menu_ready = false;
            // Hide the window THIS frame (same orphan class as the other
            // close paths): the viewport was already used by the previous
            // pass, so pass-end GC leaves it up until the next repaint —
            // which the idle cadence may delay by ~1 s.
            ui::menu::set_menu_visible(ctx, false);
        }

        // Adapt the egui visuals (menu, popups) to the Windows theme; the
        // registry is cheap to poll, so theme switches apply live. A manual
        // choice in the settings menu overrides the OS theme.
        if self.app.theme_at.elapsed() >= Duration::from_secs(2) {
            self.app.theme_at = Instant::now();
            let light = self
                .app
                .settings
                .theme
                .unwrap_or_else(os_light_theme);
            if light != self.app.theme_light {
                self.app.theme_light = light;
                theme::apply_theme(ctx, light);
                // Win11 chrome for the root (widget) window too.
                style_widget_window(light);
            }
        }

        // Update check result (worker thread): a newer tag arms the toast
        // and the green menu badge; a failed check logged inside the worker.
        // Periodic re-checks repeat the same tag: log every time, but toast
        // only when the found tag actually changed.
        while let Ok(tag) = self.app.update_rx.try_recv() {
            // Log EVERY found tag, even one the gate below drops: the tray
            // console is the only record that a check ran at all.
            let u = crate::i18n::ui(&self.app.settings.lang);
            log_line(&crate::i18n::fill(u.update_log, &[&tag]));
            // An update is already running (status window up) or the exit
            // is armed: the toast would only flash for a frame before the
            // restart swaps the process — and the new build re-checks
            // anyway. The badge still gets the tag, though: a release that
            // lands mid-download should not stay hidden until the next
            // periodic check (30 min) after the status window closes.
            if self.app.upd_status.is_some() || self.app.quitting {
                self.app.update = Some(tag);
                continue;
            }
            if self.app.update.as_deref() != Some(tag.as_str()) {
                self.app.update = Some(tag);
                // Arm at NOW: the toast's expiry check measures 20 s of
                // `until.elapsed()`, so a future deadline would double the
                // lifetime to 40 s (the re-arm path in draw_update_toast
                // arms at now for the same reason).
                self.app.update_toast_until = Some(Instant::now());
                self.app.update_toast_shown = false;
                ctx.request_repaint();
            }
        }
        // Update-pipeline stages: drive the status window (download %,
        // unpack, install, restart).
        while let Ok(st) = self.app.update_status_rx.try_recv() {
            // The restart stage carries the tag of the build ACTUALLY
            // downloaded (fetch_zip re-fetches releases/latest; the badge
            // tag may have moved on to a newer release mid-download):
            // persist that one, or the next check would compare the wrong
            // tag and swallow (or re-offer) a release.
            let restart_tag = match &st {
                crate::update::Stage::Restart(t) => Some(t.clone()),
                _ => None,
            };
            self.app.upd_status = Some(st);
            if let Some(tag) = restart_tag {
                self.app.settings.applied_tag = tag.clone();
                self.app.settings.save();
                *APPLIED_MIRROR.lock().unwrap_or_else(|e| e.into_inner()) = tag;
                // The relaunch cmd sleeps ~2 s before starting the new
                // build; give the Restart frame a moment to show, then
                // take the normal exit path (tray removal + viewport
                // close) instead of the worker's hard process::exit.
                self.app.quit_at = Some(Instant::now() + Duration::from_millis(600));
            }
            ctx.request_repaint();
        }

        // Global hotkeys (forwarded from the watcher thread, each paired
        // with the PTT snapshot taken at event time).
        while let Ok((ev, ptt)) = self.app.hotkey_rx.try_recv() {
            // The rec branch also matches the PTT hold's ORIGINAL id: a
            // hotkey changed mid-hold makes the release carry an id the
            // current rec_hotkey no longer has, and the hold would never
            // end on release.
            if ev.id == self.app.rec_hotkey.id()
                || self.app.ptt_hold_id == Some(ev.id)
            {
                // Voice activation owns the start: the record hotkey (and
                // with it PTT) goes silent. The widget click still works.
                // Exception: a hold that began as PTT must still END on
                // release even if voice mode was switched on mid-hold —
                // otherwise ptt_rec sticks and the auto-stop guards sleep.
                if self.app.settings.voice_mode {
                    if self.app.ptt_rec && ev.state == HotKeyState::Released {
                        if self.app.mode() == Mode::Recording {
                            finish_recording();
                        }
                        self.app.ptt_rec = false;
                        self.app.ptt_hold_id = None;
                        self.app.toggle_hold = false;
                    }
                    continue;
                }
                // Push-to-talk: record while held, stop on release. The
                // `ptt_rec` flag covers a checkbox toggled between press and
                // release — the hold that started a PTT recording still ends
                // it on release.
                if ptt || self.app.ptt_rec {
                    match ev.state {
                        HotKeyState::Pressed => {
                            if self.app.mode() != Mode::Recording {
                                // Set BEFORE start_recording: the grace
                                // guards read ptt_rec to skip the auto-stop
                                // deadline for this hold.
                                self.app.ptt_rec = true;
                                self.app.ptt_hold_id = Some(ev.id);
                                self.app.toggle_hold = false;
                                self.app.rec_by_voice = false;
                                start_recording();
                            } else {
                                // A PTT press landing on a RUNNING
                                // recording adopts the hold: the press
                                // did not start it, so its release must
                                // stop it (tap = stop). Without this the
                                // release would only clear the stale
                                // toggle_hold of the PREVIOUS
                                // toggle-starting hold, and the recording
                                // would survive one more full tap — the
                                // contract broken by one tap when PTT was
                                // switched on mid-recording. The
                                // toggle-STARTING hold (its press ran in
                                // the toggle branch while ptt was still
                                // false) keeps its keep-going contract:
                                // this else never runs for it.
                                self.app.toggle_hold = false;
                            }
                        }
                        HotKeyState::Released => {
                            // A hold that started in toggle mode keeps
                            // toggling even if PTT was switched on mid-hold:
                            // only a hold that began as PTT ends on release.
                            // (The release event's `ptt` snapshot is taken
                            // NOW, so it cannot tell the hold's origin —
                            // `ptt_rec`/`toggle_hold` do.)
                            if self.app.mode() == Mode::Recording
                                && (self.app.ptt_rec || !self.app.toggle_hold)
                            {
                                finish_recording();
                            }
                            self.app.ptt_rec = false;
                            self.app.ptt_hold_id = None;
                            self.app.toggle_hold = false;
                        }
                    }
                } else if ev.state == HotKeyState::Pressed {
                    toggle_recording();
                    self.app.toggle_hold = self.app.mode() == Mode::Recording;
                }
            } else if ev.id == self.app.log_hotkey.id() && ev.state == HotKeyState::Pressed {
                toggle_log();
            }
        }

        // Hotkey-capture keys forwarded from the hook thread (modifiers
        // were snapshotted there, at the moment of the key event).
        while let Ok((vk, mods)) = self.app.key_rx.try_recv() {
            if self.app.mode() != Mode::Capture {
                continue;
            }
            if vk == 0x1B {
                end_capture(None); // Escape cancels
            } else if !matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C)
                && let Some(c) = vk_to_code(vk)
            {
                let hk = HotKey::new(Some(mods), c);
                // end_capture arms the preview itself — with the ACTIVE
                // combination (the new hk, or the old one when the
                // registration failed).
                end_capture(Some(hk));
            }
        }

        // Stream error (device unplugged, default device moved): reopen on
        // the saved or the new default device. Rate-limited inside
        // take_stream_err; open_mic borrows the app through the global
        // accessor, so calling it mid-logic is safe. A degraded start
        // (every candidate failed at launch → no stream → no error
        // callbacks ever fire) retries the whole list under the same 1 s
        // gate, so a headset plugged in after startup is still picked up.
        // Skipped while quitting: the exit path is already flushing.
        if !self.app.quitting {
            let no_stream = self.app.stream.is_none();
            if crate::audio::take_stream_err() || (no_stream && crate::audio::reopen_due()) {
                crate::audio::open_mic();
            }
        }

        // Update restart due: flip the normal exit path on (it flushes an
        // in-flight recording, removes the tray icon and closes the
        // viewport — none of which a hard process::exit did).
        if self.app.quit_at.is_some_and(|t| Instant::now() >= t) {
            self.app.quit_at = None;
            self.app.quitting = true;
            set_quitting(true);
        }

        if self.app.quitting {
            if !self.app.quit_cmd_sent {
                // Flush an in-flight recording so the dictated text is
                // pasted instead of silently dropped on exit.
                if self.app.mode() == Mode::Recording {
                    finish_recording();
                }
                // A paste worker may still be mid-flight (clipboard +
                // 60 ms focus settle + inject): closing the viewport now
                // would kill it before the text lands. Wait it out —
                // ~100 ms at most — then take the normal exit path.
                // The wait is CAPPED at 2 s: a clipboard COM deadlock
                // would otherwise hang the exit forever (the Drop guard
                // covers panics, not a wedged worker).
                if PASTE_PENDING.load(Ordering::Relaxed) > 0 {
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    // Stamp the clock ONCE, on the first frame that sees a
                    // pending worker: a per-frame fetch_max renews the
                    // budget every frame, so the 2 s cap would never fire
                    // for a wedged worker — the very case the cap exists
                    // for (a clipboard COM deadlock).
                    let _ = PASTE_WAIT_SINCE.compare_exchange(
                        u64::MAX,
                        now_ms,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    );
                    let since = PASTE_WAIT_SINCE.load(Ordering::Relaxed);
                    if since == u64::MAX || now_ms - since < 2000 {
                        ctx.request_repaint();
                        return;
                    }
                } else {
                    // Idle again: reset the wait clock so a SECOND paste
                    // worker spawned before the exit gets its own fresh
                    // 2 s budget instead of inheriting the first one's
                    // (already expired) observation.
                    PASTE_WAIT_SINCE.store(u64::MAX, Ordering::Relaxed);
                }
                remove_tray();
                ctx.send_viewport_cmd(ViewportCommand::Close);
                self.app.quit_cmd_sent = true;
            }
            return;
        }

        if self.app.mode() == Mode::Recording {
            self.app.pulse = self.app.pulse.wrapping_add(1);

            // Collect and push audio.
            let mut level_sum = 0.0f64;
            let mut level_n = 0usize;
            while let Ok(chunk) = self.app.audio_rx.try_recv() {
                for s in &chunk {
                    level_sum += (s * *s) as f64;
                }
                level_n += chunk.len();
                self.app.buf.extend_from_slice(&chunk);
            }
            if level_n > 0 {
                self.app.level = ((level_sum / level_n as f64).sqrt() as f32 * 4.0).clamp(0.0, 1.0);
            } else {
                // No audio this frame (device starved): decay the level so
                // silence still arms the end-of-utterance timer instead of
                // freezing the ring at the last loud value.
                self.app.level *= 0.5;
            }
            // Silence timer tied to the user's grace choice: voice pauses
            // the countdown, silence arms it — the pause counts from the
            // last sound, not from the last ASR event. With a 5-10 s grace
            // this leaves plenty of room for inter-word pauses.
            if self.app.level > self.app.settings.level_gate() {
                self.app.eou_deadline = None;
                self.app.last_loud = Some(Instant::now());
            } else if self.app.settings.autostop
                && self.app.eou_deadline.is_none()
                && !self.app.ptt_rec
            {
                self.app.eou_deadline = Some(
                    Instant::now() + Duration::from_millis(self.app.settings.grace_ms),
                );
                self.app.arm_src = "level";
            }
            if !self.app.buf.is_empty() {
                let events = self.app.session.as_mut().unwrap().push(&self.app.buf);
                self.app.buf.clear();
                for ev in events {
                    // Word activity pushes the deadline out: Commit/Replace
                    // carry frozen words, Partial carries open ones. Empty
                    // partials (silence/noise frames) carry no words and
                    // leave the deadline untouched.
                    let has_words = match &ev {
                        Event::Commit(ws) | Event::Replace(ws) => !ws.is_empty(),
                        Event::Partial { open, tail } => {
                            !open.is_empty() || !tail.is_empty()
                        }
                        _ => false,
                    };
                    // Same `ptt_rec` guard as the start and timer gates:
                    // a held PTT key ends on release, never on a pause.
                    // With autostop off no deadline is ever consumed —
                    // arming one would be dead work.
                    if has_words && self.app.settings.autostop && !self.app.ptt_rec {
                        // Words push the countdown by the grace, counted
                        // from the last LOUD moment (not from this event's
                        // arrival): a trailing word committed after the
                        // voice ended would otherwise stretch the pause
                        // past the user's grace by the ASR latency.
                        let base =
                            self.app.last_loud.unwrap_or_else(Instant::now);
                        self.app.eou_deadline = Some(
                            base + Duration::from_millis(self.app.settings.grace_ms),
                        );
                        self.app.arm_src = "words";
                    }
                    match ev {
                        Event::Commit(ws) => {
                            // Frozen during the pause: keep them, finish()
                            // won't repeat them.
                            self.app.acc.extend(ws);
                        }
                        Event::Replace(ws) => self.app.acc = ws,
                        Event::Partial { open, tail } => {
                            let committed = words_to_text(&self.app.acc);
                            let partial = words_to_text(&[open, tail].concat());
                            let text = if committed.is_empty() {
                                partial
                            } else {
                                format!("{committed} {partial}")
                            }
                            .trim()
                            .to_string();
                            self.app.live_text = text.clone();
                        }
                        // Same `ptt_rec` guard as the start/timer gates: a
                        // PTT HOLD is ended by its release, so an
                        // end-of-utterance must not auto-stop it; a toggle
                        // recording (widget click, even with the PTT setting
                        // on) keeps the auto-stop.
                        Event::Eou { p, .. }
                            if p > self.app.settings.vad_gate()
                                && self.app.settings.autostop
                                && !self.app.ptt_rec =>
                        {
                            // Same last-loud base as the word pushes: the
                            // Eou event itself arrives after the voice ended
                            // (end-of-utterance lag), so arming from its
                            // arrival would overshoot the grace.
                            let base =
                                self.app.last_loud.unwrap_or_else(Instant::now);
                            self.app.eou_deadline = Some(
                                base
                                    + Duration::from_millis(self.app.settings.grace_ms),
                            );
                            self.app.arm_src = "eou";
                        }
                        _ => {}
                    }
                }
            }
            let auto_stop = self.app.settings.autostop
                && self
                    .app
                    .eou_deadline
                    .is_some_and(|d| Instant::now() >= d);
            // The cap guards voice activation in both of its scenarios:
            // with auto-stop off the recording is "talk forever", so the
            // user-chosen length cap (menu row) cuts it; with auto-stop on
            // a runaway dictation would otherwise never end, so a fixed
            // 90 s safety cap applies. Hotkey/PTT recordings are uncapped:
            // the cap keys off the START trigger (rec_by_voice), not the
            // current voice_mode flag — a hold that began as PTT and
            // outlived a mid-hold voice_mode switch keeps its uncapped
            // contract.
            let cap = self.app.rec_by_voice
                && {
                    let cap_secs = if self.app.settings.autostop {
                        VOICE_AUTOSTOP_CAP_SECS
                    } else {
                        self.app.settings.max_rec_secs
                    };
                    cap_secs > 0
                        && self.app.started_at.is_some_and(|t| {
                            t.elapsed().as_secs_f64() > cap_secs as f64
                        })
                };
            if auto_stop || cap {
                // Instrumentation: how long the pause really was and what
                // armed the deadline last (the "5 s" may be measured from a
                // late word/Eou event, not from the end of speech).
                let sil = self
                    .app
                    .last_loud
                    .map(|t| t.elapsed().as_secs_f32())
                    // No above-gate sample at all: the honest number is
                    // the time since the recording started.
                    .or_else(|| self.app.started_at.map(|t| t.elapsed().as_secs_f32()))
                    .unwrap_or(f32::NAN);
                if self.app.settings.autostop {
                    log_line(&format!(
                        "autostop: {:.1} s since last voice, deadline armed by '{}', cap={cap}",
                        sil, self.app.arm_src
                    ));
                } else {
                    // Length-cap stop with autostop off: no deadline was
                    // armed, so naming one would be a lie.
                    log_line(&format!(
                        "cap: {:.1} s since last voice (length cap, autostop off)",
                        sil
                    ));
                }
                finish_recording();
            }
        } else {
            // Idle or capture: drop audio — unless voice activation listens.
            let listening =
                self.app.settings.voice_mode && self.app.mode() != Mode::Capture;
            if !listening {
                // A ring kept from a previous listening period would
                // prepend minutes-old audio to a manual start (capture
                // mode, voice_mode off): clear it so the recording only
                // ever gets current audio.
                self.app.preroll.clear();
            }
            while let Ok(chunk) = self.app.audio_rx.try_recv() {
                if !listening {
                    continue;
                }
                // Pre-roll ring: keep only the last PREROLL_SECS of audio.
                let max = (16_000.0 * PREROLL_SECS) as usize;
                self.app.preroll.extend_from_slice(&chunk);
                if self.app.preroll.len() > max {
                    self.app.preroll.drain(..self.app.preroll.len() - max);
                }
                // Sustained voice above the sensitivity gate starts the
                // recording. The run counts samples (frame pacing cannot
                // skew it); short silences inside speech eat the gap budget
                // instead of resetting the run; the cooldown keeps the
                // phrase's own tail from re-triggering it.
                let rms = (chunk.iter().map(|s| (*s * *s) as f64).sum::<f64>()
                    / chunk.len().max(1) as f64)
                    .sqrt() as f32;
                if rms > self.app.settings.voice_gate() {
                    self.app.voice_gap = 0;
                    self.app.voice_run += chunk.len();
                    let cd_ok = match self.app.voice_cooldown {
                        Some(t) => t.elapsed().as_millis() >= VOICE_COOLDOWN_MS,
                        None => true,
                    };
                    if self.app.voice_run >= VOICE_HOLD_SAMPLES && cd_ok {
                        self.app.voice_run = 0;
                        self.app.rec_by_voice = true;
                        start_recording();
                        // The chunks still in the channel belong to the
                        // recording now: leave them for the Recording
                        // branch (next frame) instead of feeding them
                        // into the pre-roll that start_recording just
                        // consumed.
                        break;
                    } else if !cd_ok {
                        // The cooldown is still eating the previous
                        // phrase's tail: a run accumulated on the tail
                        // must not fire instantly at expiry — require a
                        // fresh hold of real speech after it.
                        self.app.voice_run = 0;
                    }
                } else {
                    self.app.voice_gap += chunk.len();
                    if self.app.voice_gap > VOICE_GAP_SAMPLES {
                        self.app.voice_run = 0;
                        self.app.voice_gap = 0;
                    }
                }
            }
        }

        // Keep the pulse animated while recording; run at frame rate during
        // spawn/fade/hint animations so they are not choppy; otherwise wake up
        // once a second so the theme poll above keeps running when nothing
        // repaints.
        let animating = self.app.spawn_at.is_some()
            || self.app.collapse_at.is_some()
            || self.app.menu_at.is_some()
            // The capture preview, the recording fade, the hint timer and
            // the toast deadline only advance inside ui passes — a hidden
            // root (tray) runs none, so polling for them there would burn
            // 16 ms frames with nothing to animate (the fade would freeze
            // mid-value forever and keep the poll at frame rate until
            // restore). The status window below is a SEPARATE viewport
            // that stays up while the root hides, so it keeps its own
            // ungated cadence.
            || ((self.app.settings.overlay_visible || self.app.mode() == Mode::Recording)
                && (self
                    .app
                    .preview_until
                    .is_some_and(|t| std::time::Instant::now() < t)
                    || (self.app.rec_fade > 0.02) != (self.app.mode() == Mode::Recording)
                    || (self.app.settings.hint_enabled && !self.app.hint_done)
                    || self
                        .app
                        .update_toast_until
                        .is_some_and(|t| t.elapsed().as_secs_f32() < 20.0)
                    || self.app.welcome_at.is_some()))
            // A failed status window is static text: the 16 ms cadence
            // would burn CPU on an animation that never plays. The
            // running stages (download progress) still need it.
            || self
                .app
                .upd_status
                .as_ref()
                .is_some_and(|s| !matches!(s, crate::update::Stage::Failed(_)));
        ctx.request_repaint_after(Duration::from_millis(if animating {
            16
        } else if self.app.mode() == Mode::Recording
            // Voice activation listens in idle: wake at pulse rate so the
            // trigger is evaluated near-real-time, not once a second.
            || (self.app.settings.voice_mode && self.app.mode() == Mode::Idle)
        {
            PULSE_MS
        } else {
            1000
        }));
    }

    /// Drawing: the widget fills the (transparent) central panel.
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let t_ui = std::time::Instant::now();
        // Frame cadence probe: idle repaints land ~1 s apart by design, so a
        // spike far above that means the main thread stalled somewhere.
        thread_local! {
            static LAST_UI: std::cell::Cell<Option<std::time::Instant>> =
                const { std::cell::Cell::new(None) };
        }
        LAST_UI.with(|c| {
            if let Some(prev) = c.get() {
                let gap = t_ui.duration_since(prev);
                if gap.as_millis() > 150 {
                    eprintln!("frame gap: {:?} (log lines {})", gap, self.app.log_hist.len());
                }
            }
            c.set(Some(t_ui));
        });
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                ui::widget::draw_widget(&mut self.app, &ctx, ui);
            });
        if self.app.menu_open {
            ui::menu::draw_menu(&mut self.app, &ctx);
        }
        if self.app.settings.log_visible {
            ui::log::draw_log(&mut self.app, &ctx);
        }
        // Welcome toast: 0.8 s after launch until ~7.3 s; recording cancels
        // it (the bubble then carries the live transcription instead).
        let mut welcome = false;
        if let Some(t0) = self.app.welcome_at {
            let e = t0.elapsed();
            if e >= std::time::Duration::from_millis(7300) {
                self.app.welcome_at = None;
            } else {
                welcome = e >= std::time::Duration::from_millis(800);
            }
        }
        self.app.welcome_now = welcome;
        // Entrance animation: the card fades in over ~0.5 s with an
        // ease-out curve (fast start, soft landing — no visible steps),
        // then the greeting types itself out over ~2 s. Both reset when
        // the toast ends or is cancelled by recording.
        if welcome {
            let t = *self.app.welcome_anim_t.get_or_insert_with(Instant::now);
            let e = t.elapsed().as_secs_f32();
            let p = (e / 0.5).clamp(0.0, 1.0);
            let inn = 1.0 - (1.0 - p).powi(3);
            // Exit: the caret lingers a full second after typing ends
            // (3.5 s -> 4.5 s), then the whole toast — card AND text —
            // fades out over 1.8 s. The fade starts gently (alpha falls
            // with 1−q², zero slope at the beginning) so the departure
            // feels unhurried.
            let q = ((e - 4.5) / 1.8).clamp(0.0, 1.0);
            let out = 1.0 - q * q;
            self.app.welcome_p = inn.min(out);
            // Typewriter: ~3 s for the whole line (slow enough to read
            // the characters land one by one).
            self.app.welcome_tp = ((e - 0.5) / 3.0).clamp(0.0, 1.0);
        } else {
            self.app.welcome_anim_t = None;
            self.app.welcome_p = 0.0;
            self.app.welcome_tp = 0.0;
        }
        if self.app.mode() == Mode::Recording || welcome {
            ui::bubble::draw_bubble(&mut self.app, &ctx);
        }
        ui::widget::draw_hint(&mut self.app, &ctx);
        ui::widget::draw_update_toast(&mut self.app, &ctx);
        ui::widget::draw_update_status(&mut self.app, &ctx);
        let d = t_ui.elapsed();
        if d.as_millis() > 50 {
            eprintln!("slow ui frame: {:?} (log lines {})", d, self.app.log_hist.len());
        }
    }
}