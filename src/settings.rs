//! Persisted settings (%APPDATA%\EasyVoice2Text\settings.ini, plain key=value).

use std::path::{Path, PathBuf};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};

/// Grace period after an end-of-turn signal before we stop on our own.
pub const GRACE_DEFAULT_MS: u64 = 5000;
pub const GRACE_CHOICES_MS: [u64; 3] = [2000, 5000, 10000];
/// Starting value of the user-defined "custom" pause (seconds control).
pub const CUSTOM_GRACE_DEFAULT_MS: u64 = 1000;
/// Bounds of the custom pause, in whole seconds.
pub const CUSTOM_GRACE_SECS: std::ops::RangeInclusive<u64> = 1..=60;
/// Presets of the recording length cap (seconds); 0 in settings means no cap.
pub const CAP_CHOICES_SECS: [u32; 4] = [60, 180, 300, 600];
/// Starting value of the recording length cap (a preset, so the menu's
/// segment selection always matches the effective cap).
pub const CAP_DEFAULT_SECS: u32 = 180;

/// Index of the preset segment representing `v` (CAP_CHOICES_SECS.len() =
/// unlimited); an off-preset hand-edited value snaps to the nearest preset.
pub fn cap_choice_idx(v: u32) -> usize {
    if v == 0 {
        return CAP_CHOICES_SECS.len();
    }
    CAP_CHOICES_SECS
        .iter()
        .position(|p| *p == v)
        .unwrap_or_else(|| {
            CAP_CHOICES_SECS
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.abs_diff(v))
                .map(|(i, _)| i)
                .unwrap_or(0)
        })
}

#[derive(Clone)]
pub struct Settings {
    pub hotkey: HotKey,
    /// Push-to-talk: record while the hotkey is held, stop on release.
    pub ptt: bool,
    pub autostop: bool,
    /// Record start/stop sounds (synthesized blips).
    pub sounds: bool,
    pub grace_ms: u64,
    /// User-defined pause for the "custom" segment (whole seconds * 1000).
    pub custom_grace_ms: u64,
    /// The pause segment the user picked: 0..2 = preset index, 3 = custom.
    /// Persisted because a custom pause of exactly a preset value (2/5/10 s)
    /// is indistinguishable from the preset in grace_ms alone.
    pub grace_choice: u8,
    /// True when the ini actually carried `grace_choice`: old inis without
    /// the key fall back to deriving the selection from grace_ms.
    pub grace_choice_saved: bool,
    /// Decode language: a code of the model's languages (en / ru / uk).
    pub lang: String,
    /// Microphone device name (None = system default).
    pub mic: Option<String>,
    /// Mic sensitivity 0..1: moves both "counts as voice" gates (raw level
    /// and Silero VAD probability). 0.5 = the historical defaults; higher
    /// = more sensitive (quiet mics), lower = stricter (noisy rooms).
    pub mic_sens: f32,
    /// Widget window position in screen points (None = center on screen).
    pub overlay_x: Option<i32>,
    pub overlay_y: Option<i32>,
    /// Pixels-per-point of the monitor `overlay_x/y` were measured on: the
    /// restore converts through physical pixels when the widget lands on a
    /// monitor with a different scale (mixed-DPI setups). None (old inis)
    /// = trust the saved point space as-is.
    pub overlay_ppp: Option<f32>,
    pub overlay_visible: bool,
    pub log_visible: bool,
    /// Theme override: None = follow the Windows theme, Some(light).
    pub theme: Option<bool>,
    /// Show the gestures hint tooltip at launch.
    pub hint_enabled: bool,
    /// Launch with Windows (HKCU Run value).
    pub autostart: bool,
    /// Voice activation: recording starts by itself when sustained speech is
    /// heard (RMS above level_gate for VOICE_HOLD_MS). While on, the record
    /// hotkey and PTT are muted; the widget click stays as the manual reserve.
    pub voice_mode: bool,
    /// Recording length cap in seconds (0 = no cap). The menu offers presets
    /// (CAP_CHOICES_SECS) plus unlimited; a hand-edited value snaps to the
    /// nearest preset at load.
    pub max_rec_secs: u32,
    /// Release tag already applied (empty until the first update): a
    /// rebuilt asset with the SAME tag must not re-trigger the update
    /// loop — the relaunched build still reports the old version.
    pub applied_tag: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: HotKey::new(Some(Modifiers::SHIFT), Code::KeyZ),
            ptt: false,
            autostop: true,
            sounds: true,
            grace_ms: GRACE_DEFAULT_MS,
            custom_grace_ms: CUSTOM_GRACE_DEFAULT_MS,
            // The 5 s preset (GRACE_DEFAULT_MS) — matches the default value.
            grace_choice: 1,
            grace_choice_saved: false,
            lang: "ru".to_string(),
            mic: None,
            mic_sens: 0.5,
            overlay_x: None,
            overlay_y: None,
            overlay_ppp: None,
            overlay_visible: true,
            log_visible: false,
            // Follow the Windows theme (the menu's "Auto" segment).
            theme: None,
            hint_enabled: true,
            autostart: false,
            voice_mode: false,
            max_rec_secs: CAP_DEFAULT_SECS,
            applied_tag: String::new(),
        }
    }
}

/// Parse an ini boolean, keeping `cur` on an unparseable value: the
/// file follows the same last-valid-wins rule as the numeric keys, so a
/// hand-edited garbage duplicate cannot silently flip a setting back.
fn bool_val(cur: bool, v: &str) -> bool {
    if v.eq_ignore_ascii_case("true") || v == "1" {
        true
    } else if v.eq_ignore_ascii_case("false") || v == "0" {
        false
    } else {
        cur
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .map(|app| PathBuf::from(app).join("EasyVoice2Text").join("settings.ini"))
    }

    /// One-time move of the pre-rename ini (%APPDATA%\voice2text\settings.ini)
    /// into the new folder: the old file is the single source of truth until
    /// it is gone, so a rollback to the old build keeps working from a copy
    /// only while rename() fails.
    fn migrate_legacy(p: &Path) {
        let Some(app) = std::env::var_os("APPDATA") else {
            return;
        };
        let old = PathBuf::from(app).join("voice2text").join("settings.ini");
        if !old.exists() || p.exists() {
            return;
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::rename(&old, p).is_err()
            && std::fs::copy(&old, p).is_ok()
        {
            // Copy-path fallback: remove the old file so it stops
            // shadowing the new one (a second copy attempt would
            // otherwise never run — p.exists() short-circuits above).
            let _ = std::fs::remove_file(&old);
        }
    }

    /// Read the ini tolerating BOM variants: editors save UTF-8 (EF BB BF,
    /// stripped) but also UTF-16LE/BE (FF FE / FE FF), which
    /// read_to_string rejects — that used to fail the whole load and
    /// silently reset every setting.
    fn read_ini(p: &Path) -> Option<String> {
        let bytes = std::fs::read(p).ok()?;
        let (rest, le) = if bytes.starts_with(&[0xFF, 0xFE]) {
            (&bytes[2..], true)
        } else if bytes.starts_with(&[0xFE, 0xFF]) {
            (&bytes[2..], false)
        } else {
            let txt = String::from_utf8_lossy(&bytes);
            return Some(txt.trim_start_matches('\u{feff}').to_string());
        };
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes(*c)
                } else {
                    u16::from_be_bytes(*c)
                }
            })
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    pub fn load() -> Settings {
        let mut s = Settings::default();
        // No saved language yet: follow the Windows UI language instead of
        // the hardcoded default (probed once, three exit paths below).
        let sys_lang = crate::win32::system_lang().to_string();
        let mut lang_saved = false;
        let mut choice_saved = false;
        let Some(p) = Settings::path() else {
            s.lang = sys_lang;
            return s;
        };
        Self::migrate_legacy(&p);
        // Crash sweep: an interrupted save (power loss between the temp
        // write and the rename) leaves a settings.<pid>.tmp orphan, and
        // the pid changes every run — nothing else would ever collect
        // them. Load runs once per launch (the first-instance mutex),
        // before the exit handoff can have a second writer.
        if let Some(dir) = p.parent()
            && let Ok(rd) = std::fs::read_dir(dir)
        {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("settings.") && n.ends_with(".tmp") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        // read_ini strips the BOM so it cannot glue onto the first key
        // and silently kill the hotkey line.
        let Some(txt) = Self::read_ini(&p) else {
            s.lang = sys_lang;
            return s;
        };
        for line in txt.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "hotkey" => {
                    if let Ok(hk) = v.parse::<HotKey>() {
                        s.hotkey = hk;
                    }
                }
                // Last valid value wins (same rule as overlay_x/theme): a
                // garbage duplicate must not silently reset the flag.
                "ptt" => s.ptt = bool_val(s.ptt, v),
                "autostop" => s.autostop = bool_val(s.autostop, v),
                "sounds" => s.sounds = bool_val(s.sounds, v),
                "grace_ms" => {
                    if let Ok(ms) = v.parse::<u64>() {
                        s.grace_ms = ms;
                    }
                }
                "custom_grace_ms" => {
                    if let Ok(ms) = v.parse::<u64>() {
                        s.custom_grace_ms = ms;
                    }
                }
                "grace_choice" => {
                    if let Ok(i) = v.parse::<u8>() {
                        // Clamp to the menu's preset range: a hand-edited
                        // 200 would persist forever and (via the >3 guard
                        // in the grace fallback) block self-healing.
                        s.grace_choice = i.min(3);
                        choice_saved = true;
                    }
                }
                "lang" if !v.is_empty() => {
                    s.lang = v.to_string();
                    lang_saved = true;
                }
                "mic" => s.mic = if v.is_empty() { None } else { Some(v.to_string()) },
                "mic_sens" => {
                    // NaN passes clamp() through unchanged (both compares
                    // false), so gate on finiteness first.
                    if let Ok(v) = v.parse::<f32>()
                        && v.is_finite()
                    {
                        s.mic_sens = v.clamp(0.0, 1.0);
                    }
                }
                // Last valid value wins: a broken duplicate ("overlay_x=abc"
                // after a good one) must not blank the saved spot back to
                // "centre on screen".
                "overlay_x" => {
                    if let Ok(v) = v.parse() {
                        s.overlay_x = Some(v);
                    }
                }
                "overlay_y" => {
                    if let Ok(v) = v.parse() {
                        s.overlay_y = Some(v);
                    }
                }
                "overlay_ppp" => {
                    if let Ok(v) = v.parse::<f32>()
                        && v.is_finite()
                        && v > 0.01
                    {
                        s.overlay_ppp = Some(v);
                    }
                }
                "overlay_visible" => s.overlay_visible = bool_val(s.overlay_visible, v),
                "log_visible" => s.log_visible = bool_val(s.log_visible, v),
                // Last valid value wins (same rule as overlay_x/y): a broken
                // duplicate or a hand-edited "theme=bright" after a good one
                // must not silently reset the saved theme back to auto.
                // Case-insensitive like bool_val: "Theme=Dark" is a valid
                // hand edit, not a broken one.
                "theme" => match v.to_ascii_lowercase().as_str() {
                    "auto" => s.theme = None,
                    "light" => s.theme = Some(true),
                    "dark" => s.theme = Some(false),
                    _ => {}
                },
                "hint_enabled" => s.hint_enabled = bool_val(s.hint_enabled, v),
                "autostart" => s.autostart = bool_val(s.autostart, v),
                "voice_mode" => s.voice_mode = bool_val(s.voice_mode, v),
                "max_rec_secs" => {
                    if let Ok(v) = v.parse::<u32>() {
                        s.max_rec_secs = v;
                    }
                }
                "applied_tag" => s.applied_tag = v.to_string(),
                _ => {}
            }
        }
        if !lang_saved {
            s.lang = sys_lang;
        }
        s.grace_choice_saved = choice_saved;
        // Clamp the custom pause into the menu's documented 1..60 s range:
        // a hand-edited ini must not produce a 0 ms or hour-long pause.
        s.custom_grace_ms = s
            .custom_grace_ms
            .clamp(*CUSTOM_GRACE_SECS.start() * 1000, *CUSTOM_GRACE_SECS.end() * 1000);
        // Same guard for the preset grace: a hand-edited 0 would auto-stop
        // the recording on its first silent frame.
        s.grace_ms = s
            .grace_ms
            .clamp(*CUSTOM_GRACE_SECS.start() * 1000, *CUSTOM_GRACE_SECS.end() * 1000);
        // Snap a hand-edited cap to the nearest menu preset: the segment
        // shows the nearest preset while the effective cap would stay the
        // raw value — snapping at load keeps menu and behaviour in
        // agreement (0 = unlimited maps past the presets and stays 0).
        let cap_idx = cap_choice_idx(s.max_rec_secs);
        s.max_rec_secs = if cap_idx < CAP_CHOICES_SECS.len() {
            CAP_CHOICES_SECS[cap_idx]
        } else {
            0
        };
        s
    }

    /// RMS level above which raw mic input counts as voice (it resets the
    /// auto-stop deadline). More sensitive -> lower gate.
    pub fn level_gate(&self) -> f32 {
        0.24 * (1.0 - self.mic_sens)
    }

    /// Silero VAD probability above which an end-of-utterance event counts
    /// as speech and extends the deadline. More sensitive -> lower gate.
    pub fn vad_gate(&self) -> f32 {
        0.8 - 0.6 * self.mic_sens
    }

    /// RMS level above which idle audio counts as the start of speech (voice
    /// activation trigger): half the auto-stop gate with a noise floor, so
    /// ordinary speech starts a recording without having to be shouted.
    pub fn voice_gate(&self) -> f32 {
        (0.24 * (1.0 - self.mic_sens) * 0.5).max(0.04)
    }

    pub fn save(&self) {
        let Some(p) = Settings::path() else {
            return;
        };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let body = format!(
            "hotkey={}\nptt={}\nautostop={}\nsounds={}\ngrace_ms={}\ncustom_grace_ms={}\ngrace_choice={}\nlang={}\nmic={}\nmic_sens={}\noverlay_x={}\noverlay_y={}\noverlay_ppp={}\noverlay_visible={}\nlog_visible={}\ntheme={}\nhint_enabled={}\nautostart={}\nvoice_mode={}\nmax_rec_secs={}\napplied_tag={}\n",
            self.hotkey,
            self.ptt,
            self.autostop,
            self.sounds,
            self.grace_ms,
            self.custom_grace_ms,
            self.grace_choice,
            self.lang,
            // The ini is line-oriented: a device name carrying \n/\r
            // (some Bluetooth headsets) would split the value in two and
            // the load would silently lose the tail.
            self.mic.as_deref().unwrap_or("").replace(['\n', '\r'], " "),
            self.mic_sens,
            self.overlay_x.map(|x| x.to_string()).unwrap_or_default(),
            self.overlay_y.map(|y| y.to_string()).unwrap_or_default(),
            self.overlay_ppp.map(|v| v.to_string()).unwrap_or_default(),
            self.overlay_visible,
            self.log_visible,
            match self.theme {
                None => "auto",
                Some(true) => "light",
                Some(false) => "dark",
            },
            self.hint_enabled,
            self.autostart,
            self.voice_mode,
            self.max_rec_secs,
            // Same line-splitting guard as `mic` above: a tag carrying
            // \n/\r would break the ini line and lose the tail on load —
            // applied_tag empties out and the same release re-offers.
            self.applied_tag.replace(['\n', '\r'], " "),
        );
        // Atomic save: write a temp file, then rename over the target.
        // A plain fs::write truncates first — a crash/power loss mid-write
        // would leave a half-written ini and silently lose the tail keys.
        // The temp name carries the pid: the exit handoff briefly runs two
        // processes over the same APPDATA, and a shared "settings.tmp"
        // would let the first rename steal the second's bytes.
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        let r = std::fs::write(&tmp, &body).and_then(|_| std::fs::rename(&tmp, &p));
        if let Err(e) = r {
            // A failed rename leaves the temp file behind (a blocked ini
            // would accumulate one per pid forever): drop it.
            let _ = std::fs::remove_file(&tmp);
            // eprintln goes nowhere under the windows subsystem; the log
            // window is the only place a save failure can surface.
            crate::app::log_line(&format!("settings save failed: {e}"));
        }
    }
}