# Changelog

All notable changes to this project, tagged in git (`vX.Y.Z`).

## [1.5.19] - 2026-12-31

- **Housekeeping**: a full re-read of every source file found no new
  bugs - no code changes. Includes the Cargo.lock version bump missed
  by the v1.5.18 release commit.

## [1.5.18] - 2026-12-31

- **9 fixes**:
  - updates: a 404 body ("Not Found") written by curl without `-f` no
    longer poisons every retry — the non-PK file is dropped, so the next
    attempt fetches a fresh URL from zero instead of resuming the garbage
    to full size and failing the magic check until the budget is spent.
  - hotkeys: a PTT press landing on a running recording now adopts the
    hold — its release stops it (tap = stop). Previously the release only
    cleared the stale toggle flag of the previous toggle-starting hold,
    and the recording survived one more full tap when PTT was switched on
    mid-recording.
  - widget: the generic hide path (overlay setting flip) hides the menu /
    toast / bubble / hint in the SAME frame, like the tray toggle — the
    menu window no longer freezes beside the shrinking disc for the whole
    ~350 ms slide.
  - startup: the panic hook is installed before restore_old_exe / the
    instance mutex / DPI awareness — a panic in that pre-window phase
    used to vanish with no console (windows subsystem).
  - lifetime: the boxed App is leaked (no-op Drop) — the hook and update
    threads hold raw App pointers they dereference until process exit;
    eframe dropped the App when the event loop returned.
  - icon: a failed CreateDIBSection now logs through the same shared
    error budget as the CreateIconIndirect failure — a permanently
    failing desktop was silent where the retry loop spins around the
    missing icon.
  - sounds: the redundant dead-check/rebuild in the queue push is gone —
    start/stop already rebuild against the live config before
    synthesizing; the second attempt re-enumerated the devices on every
    chime while the device stayed absent.
  - comments: theme header (12 px window/menu corners, 10 px widget pill,
    not 8/4) and the spawn-curve comment (slow-in smoothstep + sin²
    bounce, not ease-out-back — the formula below is the truth).

## [1.5.17] - 2026-12-31

- **9 fixes**:
  - menu: «Show mic» from a hidden root restores the gesture hint too —
    the hide branch hid it and no other path re-commanded its visibility,
    so the hint stayed gone for good with its timer still "alive".
  - console: a Ctrl+Shift+D landing while the root hides under an open
    menu no longer orphans the log window beside the invisible disc; the
    console follows the root like every other companion window.
  - widget: press-dismiss and the right-click toggle now hide the menu
    window in the SAME frame (the project standard for every close path)
    and drop its style cache.
  - updates: a replaced (smaller) asset no longer breaks the resumed
    download — a partial bigger than the new total is dropped and
    re-fetched from zero instead of burning all eight attempts on a 416.
  - sounds: a chime synthesizes against the LIVE device config (rebuild
    runs before the pluck), so a device swap between the death and the
    chime no longer plays one blip at a wrong pitch.
  - sounds/settings: `Option<Sfx>` flattened (the constructor never
    fails); `settings.<pid>.tmp` orphans from a crashed save are swept
    at the next launch.
  - log routing: the dead direct-push tail removed (the channel is
    always installed before the APP pointer).
  - comments: eight stale/imprecise doc comments corrected (icon retry
    backoff, shared error-log budget, stream drop/play order, pack cache
    staleness, spawn timing, sweep rationale, radius tokens, drag-persist
    timing).

## [1.5.16] - 2026-12-31

- **19 fixes**:
  - sounds: the output stream rebuilds itself — a dead or missing device
    (headset unplugged, a driver glitch at startup) no longer mutes the app
    for good; the next chime re-opens the default device and drops the
    stale queue.
  - tray: TaskbarCreated is registered before the tray window is created (an
    explorer restart landing in between used to lose the icon for good); the
    icon retry burns its budget on every attempt and falls back to a slow
    schedule instead of spinning NIM_ADD forever on a permanently failing
    icon; the exit-race undo reports "not added" instead of a lying log.
  - updates: a competitor's process from another session (ACCESS_DENIED on
    OpenProcess) counts as alive — the temp sweep spares its tree; `\u`
    surrogate pairs glue into one character; curl resumes partial downloads
    (`-C -`); a crash between the rename and the copy is recovered at
    startup (`restore_old_exe`); Quit during an update is no longer undone
    by the relaunch bat.
  - settings: `theme=` parses case-insensitively; `applied_tag` escapes
    newlines like the device name.
  - widget/menu: the tray-collapse hides companion windows in the same
    frame (no frozen menu/bubble beside the shrinking disc) and never arms
    a collapse on an already-hidden root (no 60 fps logic spin in the tray
    after «Обновить»); the update button closes the menu window in the same
    frame and drops the style cache; a mid-dictation hide no longer
    flickers the toast/bubble; the collapse completion hands the PERSISTED
    spot to the next spawn (a drop during the slide is not lost); recording
    starts with a fresh bubble height; the status dismiss mirrors
    vis_synced.
  - vis-sync: the dead first_sync branch removed (App::new forces the
    visible state at launch, so it could never run).

## [1.5.15] - 2026-12-31

- **Tray left double-click toggles the widget**: the pair now fires exactly
  one show/hide toggle, like a single click. The settings menu stays the
  right click's.

## [1.5.14] - 2026-12-31

- **Fresh launch, always**: a session that ended collapsed in the tray no
  longer drags the next one into the tray. The widget now always starts
  visible and shows its welcome toast (the reset is session-only; the ini
  keeps its saved value).

## [1.5.13] - 2026-12-31

- **Tray gestures split**: the right click opens the settings menu only —
  a hidden widget stays hidden until «Показать виджет» in the menu (or the
  left click) brings it back. A hidden root now keeps its UI pass alive
  through a paint-while-hidden chain while the menu is open.
- **Menu hide/show works again**: the widget visibility command targets the
  root viewport explicitly; inside the menu's nested pass it addressed the
  menu window instead, so «Скрыть виджет» only closed the menu.

## [1.5.12] - 2026-12-31

- **Tray regression fix**: the right click opens the settings menu again.
  The gesture-merge refactor of the tray callback compared the callback
  message (WM_TRAY, identical on every arm) instead of the button code
  carried in lParam, so the menu flag was never raised and only the left
  double-click reached the menu.

## [1.5.11] - 2026-12-31

- **181 fixes**:
  - tray: the icon survives explorer restarts (TaskbarCreated), icon and
    NIM_ADD retries burn budgets only against a real window, the exit path
    gates every re-add site against a ghost icon, and a second click no
    longer restarts the open menu's slide-in;
  - gestures: the drag machine re-arms on any press edge, a right click is
    a gesture too, drag_moved/menu_absorb die with their gesture, the grab
    handoff snaps to the persisted resting spot, and a click before the
    hint becomes eligible no longer burns it;
  - visibility: console restore follows the full invariant
    (overlay && log) on every path, toasts and bubbles no longer re-show
    over a hidden root, and hidden-root repaint gates stop the 16 ms poll
    from running in the tray;
  - mixed DPI: birth-space placement converts once, on the creation frame
    only, and rest_pos/bubble anchors go through the real per-window
    scale;
  - mic/audio: a failed reopen clears the stale stream so the retry loop
    re-arms, the degraded branch keeps a restored stream, and the sfx
    stream tries every config candidate with a logged failure instead of
    muting on the first;
  - update: applied_tag persists what was actually downloaded, the
    download cache resets per update, stale temp trees are swept without
    touching a live competitor, and a tag found mid-update still reaches
    the badge;
  - ini: booleans are case-insensitive with last-valid-wins, off-preset
    grace persists its derived segment, and the save is atomic with a
    per-pid temp file;
  - plus: paste off the UI thread, relaunch via env vars, JSON escapes
    decoded properly, version tags stripped of suffixes and build
    metadata, and error-log caps on the icon/tray paths.

## [1.5.10] - 2026-12-31

- **16 fixes**:
  - tray: the first single click after a double-click could be swallowed
    when the second click's release never arrived; the pending-toggle
    flag and its timestamp are now one atomic instead of a racy pair;
  - settings: the ini save is atomic (temp file + rename), so a crash
    mid-write can no longer truncate the tail keys; a hand-edited
    out-of-range pause preset is clamped instead of persisting forever;
  - update checks: the release JSON parser keeps non-ASCII values
    (Cyrillic tags, urls) intact instead of splitting them byte by
    byte; version tags with a capital "V" are recognised; the
    "not copied" counter no longer counts subdirectories;
  - interface language is read through a synchronised mirror - no more
    data race between the update-check thread and the menu;
  - menu: the slide-in always lands on its exact anchor (a dropped
    frame used to pin a residual offset); toggling voice activation
    clears the stale pre-roll, toggling auto-stop re-arms the silence
    deadline instead of stopping instantly when switched back on;
  - bubble: a long welcome greeting is no longer clipped - the card
    grows to fit the text;
  - mic: the old and new stream no longer play side by side for a
    moment on device switch (duplicated audio tail), and a zero-channel
    device config cannot panic the resampler;
  - the failed update status window no longer repaints at 60 fps.

## [1.5.9] - 2026-12-31

- **35 fixes**:
  - voice activation: a push-to-talk hold that was still running when
    voice mode got switched on now ends on key release instead of
    stretching to the recording cap;
  - update checks: the release JSON parser is string-aware (a key
    inside a value no longer shadows the real field), the check worker
    re-reads the interface language on every check instead of keeping
    the launch-time one, and the temp folder is per-process;
  - placement: hint/toast/bubble windows no longer run off the right
    screen edge on their first frame — the not-yet-created viewport
    reported a default 1.0 scale instead of the real DPI;
  - hotkey capture: a captured key could reach the UI twice (LL hook
    plus the GetAsyncKeyState fallback); the fallback now only takes
    over when the hook chain goes quiet;
  - the "custom" pause segment survives a restart even when set to
    exactly 2/5/10 s (the choice is persisted, not derived);
  - sonar rings no longer judder after a day of uptime (the phase
    accumulator wraps), and fade alphas round instead of truncate;
  - the custom pause and length cap no longer arm an unused deadline
    when autostop is off, and the stop log names the real cause;
  - the debug console renders a bounded tail of the 4000-line history
    instead of laying out every line each frame;
  - misc: stale HWNDs pruned from the window-proc map, the autostart
    registry value survives non-UTF-8 paths, the 16 kHz mono mic path
    no longer pays a resampler round-trip per chunk, the ✕ close
    button sits inside the card's rounded corner, switch animations
    are time-based (same speed at 60 and 144 Hz), and a broken
    duplicate `overlay_x/y` in the ini no longer blanks the widget
    position.

## [1.5.8] - 2026-12-31

- **Periodic update checks**: the GitHub release check now repeats every
  30 minutes instead of running once at launch, so a release published
  while the app is up is noticed without a restart. The toast still
  appears only when the found version actually changes; every check
  result stays logged in the debug console.

## [1.5.7] - 2026-12-31

- **26 fixes**:
  - voice activation: the chunks left in the channel when the hold
    threshold fires now feed the new recording instead of being drained
    into the pre-roll; starting a hotkey capture finishes an in-flight
    recording first;
  - the update restart exits through the normal path (tray icon removed,
    viewport closed) instead of a hard `process::exit` that left a ghost
    tray icon, and the restart stage is announced only after the relaunch
    command actually spawns;
  - dictation paste: with no prior external focus (fresh launch) the
    current foreground window is used as the paste target instead of the
    widget's own window;
  - release tags: two-component versions ("v1.6") parse as `.0` instead
    of failing the whole update check; the zip fetch retries on curl
    spawn and file-open failures;
  - tray: a single click landing right after a double-click is no longer
    swallowed by the double-click window; the icon handle is destroyed
    only after `NIM_DELETE` lands;
  - glass styling survives HWND reuse: the style cache verifies the
    subclass marker, so a recycled handle gets its DWM corners, alpha
    and frame hook back;
  - widget: premultiplied vertex colours no longer square the alpha
    (rings and glow were twice as dark as intended); the gestures hint
    sizes to its content instead of clipping long strings; the update
    toast hides together with the widget on collapse; sub-physical-pixel
    DWM jitter no longer marks a plain click as a drag;
  - glass windows: the ✕ closes on press, so dragging the header no
    longer closes the window; placement math uses the target viewport's
    DPI scale (mixed-DPI multi-monitor); the settings-menu sensitivity
    slider span can never invert on very long localizations;
  - status bubble: the welcome bubble is born at its final measured
    height, and the blinking caret's width is reserved in the centring
    so the line no longer shifts while the caret blinks;
  - settings: a UTF-16LE/BE `settings.ini` (editor-saved) loads instead
    of silently resetting every setting; a NaN mic sensitivity falls
    back to the default instead of passing the clamp;
  - audio: the resampler carries its fractional phase across chunk
    boundaries (phase jitter at non-integer source rates); the sound
    queue is capped when the output device stalls;
  - model packs: `.TZF` extensions match case-insensitively.

## [1.5.6] - 2026-12-31

- **Minor bug fixes**:
  - the update check no longer reports «update check failed» when the
    installed build equals the latest release (up-to-date and failed
    outcomes were conflated);
  - the update-check result is now always logged: «update: vX» when a
    newer release exists, «up to date» when there is none;
  - the auto-stop pause now really lasts the chosen grace: trailing
    word/end-of-utterance ASR events arrive up to a second after the
    voice ends and used to re-arm the countdown from their arrival
    time, stretching a 5 s pause to ~5.7 s; pushes are counted from
    the last voiced moment instead, and the auto-stop logs its actual
    pause and the event that armed the deadline last.

## [1.5.5] - 2026-12-31

- **Window-lifecycle fixes** (first-open flash hunt):
  - the settings menu no longer spawns a titleless "egui window" for a
    moment on its first reveal: a visibility command to a never-shown
    viewport materialised a default untitled state that the menu's nested
    immediate pass emitted as a native window;
  - the menu reveal is gated on the styled window existing and the
    content measured once, and the slide-in animates from a freshly
    computed anchor every frame instead of one captured at open;
  - the same untitled-state guard covers the console, hint, menu and
    update-toast visibility helpers, which also kills the per-frame
    viewport churn;
  - `EV2T_LOG=1` installs a stderr logger so eframe/egui window
    lifecycle lines are capturable under the windows subsystem.

## [1.5.4] - 2026-12-31

- **10 fixes**:
  - push-to-talk no longer ends on a mid-hold pause: recognized words
    pushed the autostop silence deadline even while the key was held;
  - a legacy saved pause of 7 s (old preset) is adopted into the custom
    segment instead of showing the stale custom default beside it;
  - the update toast and the update status window animate at frame rate
    instead of the idle 1 Hz repaint cadence;
  - restoring the widget from the tray no longer force-opens the console
    when it had been closed with X;
  - Esc persists the mic sensitivity slider when the menu closes mid-drag
    (the drag-release save never fires on a pruned viewport);
  - the settings menu survives trimmed Windows builds that ship only the
    variable Segoe UI face: font families fall back to a loaded key
    instead of panicking inside epaint;
  - the model-pack cache locks are poison-tolerant like the rest;
  - the debug console flips to the right side of the widget without
    leaving the screen; the mic sensitivity slider guards a too-narrow
    row (long localization) against NaN and an inverted hit rect;
  - the live-transcription bubble hides under the update status window;
  - a right-click no longer cancels the widget spawn animation;
  - eframe start-up failures surface in a message box instead of a
    silent panic under the windows subsystem; double space fixed in the
    RU/EN hotkey labels.

## [1.5.3] - 2026-12-30

- **Pause presets**: the autostop silence choices are now 2 / 5 / 10 s
  (a faster 2 s option for snappy dictation); the custom 1-60 s slider is
  unchanged.
- **4 fixes**:
  - the mic level ring now decays when the audio device starves instead of
    freezing at the last loud value, so the silence timer always arms;
  - the mic sensitivity slider persists to the ini once on release instead
    of rewriting the file on every dragged frame (~60 writes/s);
  - the live-transcription bubble borrows its static "listening" label
    instead of re-allocating it on every recorded frame;
  - the release-asset parser skips the full download-url key (off-by-one).

## [1.5.2] - 2026-12-30

- **Memory optimization**: the eframe renderer switched from wgpu/DX12 to
  glow (OpenGL). Idle RAM dropped from ~375 MB to ~200 MB, and the working
  set with the tinyasr model loaded from ~432 MB to ~240 MB. Transparency,
  shadows and every window render exactly as before.

## [1.5.1] - 2026-12-30

- **4 fixes**:
  - the update toast now hides itself with a viewport command on every
    yield path (status window, welcome bubble, 20 s deadline) instead of
    freezing its last frame on screen;
  - dead code removed: the "manual check" branch of the update drain and
    its i18n key (the check only runs at launch since 1.5.0);
  - the update worker channels are poison-tolerant — a UI-thread panic no
    longer breaks the update threads;
  - tray right-click clears the pending tray action; the repaint gate
    accounts for the collapse timer and preview expiry; stale comments
    in `update.rs`/`menu.rs` rewritten.

## [1.5.0] - 2026-12-30

- **Auto-update**: ~2 s after launch a worker thread asks the GitHub
  releases API (curl.exe) for the newest version. A newer release shows a
  clickable toast under the widget («🆕 vX.Y.Z — нажми, чтобы обновить»,
  30 s, yields to the welcome toast) and a green «новая версия» badge on
  the new **Update** button in the menu (Window section). Clicking either
  downloads the release zip, unpacks it (tar.exe), swaps the exe in place
  (the old one is kept as `*.old`), refreshes `models\` and relaunches the
  new build. With no update known the button runs a manual check and logs
  «Уже последняя версия».
- **No console flash**: every curl/tar/cmd child now carries
  CREATE_NO_WINDOW — the windows-subsystem app no longer flashes a console
  window for a second at launch.

## [1.4.0] - 2026-12-30

- **Voice activation** («Активация голосом»): a recording starts by itself
  when sustained speech is heard — no hotkey, no push-to-talk. The trigger
  counts above-gate audio samples (150 ms at 16 kHz) with a 120 ms pause
  budget, so phrases with gaps still fire while a single desk tap does not;
  stacked taps (two taps within the budget) start a recording too —
  tap-to-start is a feature. The mic sensitivity slider moves the trigger
  gate too. A 0.7 s pre-roll keeps the first word from being clipped and a
  1 s cooldown stops the phrase's own tail from re-triggering the recording.
  While the mode is on, the record hotkey and PTT are muted; the widget
  click remains the manual reserve, and the launch hint says «Говори —
  запишется само».
- **Recording length cap** («Длина записи»): 1 / 3 / 5 / 10 min or unlimited
  (∞), default 3 min. The row appears only for the talk-forever scenario —
  voice activation on with autostop off. Voice activation + autostop keeps a
  fixed 90 s safety cap so a never-ending stream of sound cannot stretch a
  recording forever; hotkey/PTT recordings are uncapped.
- Defaults now match the tuned setup: 5 s autostop pause, 1 s custom pause,
  theme follows the OS (hotkey stays Shift+Z).

## [1.3.0] - 2026-12-30

- Mic sensitivity slider in the settings menu (0-100%, default 50% = old
  behavior). One control moves both "counts as voice" gates: the raw RMS
  level gate and the Silero VAD probability gate. Left = noisy rooms
  (stricter), right = quiet mics (more lenient); the recording autostop
  now fires exactly when the slider says it should.
- The slider is a custom painter-drawn control matching the switch rows:
  label left, track + percent readout right, all centered on the text
  ink line; track width is measured from the label/value galleys, so it
  survives any DPI scale.

## [1.2.4] - 2026-12-30

- A missing or empty `models\` folder no longer kills the app silently:
  `load_models` returns Err and startup shows a localized MessageBox
  ("Модели речи не найдены…" / "Speech models not found…") with the
  concrete reason, then exits with code 1. The windows subsystem has no
  console, so the panic path was invisible to the user.

## [1.2.3] - 2026-12-30

- The exe carries a real icon now: `assets\app.ico` (the tray mic design —
  dark rounded square, red recording glow, light mic) rendered at 16–256 px
  and embedded as a Win32 resource via `build.rs` + `winres`, so Explorer,
  the taskbar and alt-tab show it instead of the default one.

## [1.2.2] - 2026-12-30

- A left click on the widget while the settings menu is open now only
  dismisses the menu; it no longer also toggles a recording (the press
  that closes the menu "absorbs" the matching release-click).
- `asr::all_lang_codes` takes the pack scan before the language-cache
  lock, so the two cache mutexes are never held at once (the lock order
  matched `refresh_packs` by construction instead of by thread affinity).

## [1.2.1] - 2026-12-30

- `--selftest` now bypasses the single-instance mutex: it used to exit
  silently (success code, no output) while the app was already running.

## [1.2.0] - 2026-12-30

- The built exe is now `EasyVoice2Text.exe` — the same casing the menu
  header and the window titles use — instead of the lowercase package name.
  The autostart Run value and the single-instance guard follow the new path
  automatically on the next launch.

## [1.1.6] - 2026-12-30

- Auto-stop now keys off `ptt_rec` (this recording is a held PTT) instead of
  the PTT checkbox: a widget click under the PTT setting is a toggle and
  keeps the grace/auto-stop working, while a real hold is still ended by its
  release alone. Fixes auto-stop being dead for click-recordings when
  push-to-talk was on (a 1.1.5 regression, and a long-standing one for
  silent recordings).

## [1.1.5] - 2026-12-30

- Push-to-talk + auto-stop: an end-of-utterance signal no longer auto-stops
  a recording that is still held (the same `!ptt` guard the start and
  silence gates use — the release ends the session).
- The recording blips queue is poison-tolerant on the producer side too,
  matching the drain callback (a panicked producer can no longer silence
  every later sound).

## [1.1.4] - 2026-12-30

- Fixed a panic when the decode language was switched during recording: the
  running recording is now settled (and pasted) before the model pack swaps.
- A PTT release no longer stops a hold that started in toggle mode when PTT
  was switched on mid-hold (the documented behaviour).
- The language combo shows the stale code when its pack disappears from
  `models\`; any pick then replaces it.
- `grace_ms` from a hand-edited ini is clamped into 1..60 s like the custom
  pause (a 0 ms grace auto-stopped on the first silent frame).
- A failed mic-icon creation is no longer cached: the next call retries.

## [1.1.3] - 2026-12-30

- Restored the 1.1.0 behaviour: a first launch without a settings file
  follows the Windows UI language (the 1.1.2 English-only default reverted).

## [1.1.1] - 2026-12-30

- The decode-language combo always shows English language names.

## [1.1.0] - 2026-12-30

- Languages come from the model packs: every `.tzf` in `models\` contributes
  its language codes (the file stem is the code list), and the decode-language
  menu is a combo built from them — drop a pack in the folder, its languages
  appear. Selecting a language from another pack swaps the model live.
- Interface language rule: Russian for `ru`, English for everything else.
- First launch (no saved language) follows the Windows UI language.

## [1.0.3] - 2026-12-30

- Single instance: a second launch exits quietly (named mutex guard).
- `.gitattributes`: normalize line endings (`* text=auto`).
- New menu switch «Start with Windows»: HKCU Run value, applied immediately
  and re-pointed at the current exe on every launch.

## [1.0.2] - 2026-12-30

- Settings: the custom-grace segment index is derived from the preset list
  length instead of a hardcoded 3 (survives future presets).

## [1.0.1] - 2026-12-30

- Console log lines now carry a `[HH:MM:SS]` timestamp (the console promised
  tinted timestamps but nothing generated them).
- Removed the redundant version footer from the settings menu; the version
  lives in the header only.

## [1.0.0] - 2026-12-30

First stable release. Everything since 0.1.0, condensed:

- Renamed to **EasyVoice2Text**: crate, exe, window/tray titles, settings
  folder `%APPDATA%\EasyVoice2Text` with a one-shot migration from `voice2text`.
- Tray contract: collapse to the tray closes the settings menu fully; restoring
  from the tray brings back the widget only (right-click reopens the menu).
- 10 fixes: 2 bugs + 8 risks resolved (orphaned-menu guard, style-cache
  reset on menu close, watcher-thread sync, and others).
- Menu header: «EasyVoice2Text By Dozdik vX.Y.Z»; version footer in the menu.
- Versioning process: bump `Cargo.toml` → CHANGELOG entry → commit →
  `git tag vX.Y.Z` → push branch + tag.
- Plus everything from 0.1.x: dictation (hotkey → mic → tinyasr → Ctrl+V),
  glass widget, settings menu, tray, debug console, RU/EN, per-monitor DPI.

## [0.1.1] - 2026-12-30

- Menu header shows the program name and version («EasyVoice2Text By Dozdik
  v0.1.1»); the version comes from `CARGO_PKG_VERSION`.

## [0.1.0] - 2026-12-30

Initial release.

- Standalone Rust voice-dictation tool for Windows: hotkey → mic → offline
  recognition (tinyasr, RU/EN) → auto-paste into the focused window via Ctrl+V.
- egui widget with glass styling: click — record, right-click — settings menu;
  gesture hint on first launch; drag to reposition (saved to settings).
- Settings menu: hotkey capture, push-to-talk, auto-stop with configurable
  pause after speech, recording sounds, decode language, theme (auto/light/dark),
  microphone picker, gestures-hint toggle, hide/show widget, quit.
- System tray: left-click shows/hides the widget, right-click reopens the menu.
- Debug console (Ctrl+Shift+D): event log of the recording session.
- Text bubble window with the recognition result.
- RU/EN interface following the decode-language setting.
- Settings persisted to `%APPDATA%\EasyVoice2Text\settings.ini` (migrated from
  the legacy `voice2text` folder on first launch).
- Per-monitor DPI awareness (PER_MONITOR_AWARE_V2).