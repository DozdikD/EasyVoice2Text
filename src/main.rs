//! EasyVoice2Text: dictation with a global hotkey, powered by tinyasr (Russian).
//!
//! A floating mic widget (egui/eframe) on the desktop shows the state
//! (idle / recording / hotkey capture). Click the widget (or press the
//! hotkey, Shift+Z by default) to start/stop dictation; right-click for the
//! settings menu. Recording also stops on its own once the end-of-turn head
//! says the speaker has finished. The final text is pasted (synthetic Ctrl+V)
//! into the window that had focus when dictation started, and stays on the
//! clipboard. A toggleable debug console (glass viewport, Ctrl+Shift+D)
//! mirrors everything the app logs.

// No console window when started from Explorer / a shortcut; inherited stdout
// handles (cargo run, --selftest) still work.
#![windows_subsystem = "windows"]

mod app;
mod asr;
mod audio;
mod i18n;
mod settings;
mod sfx;
mod theme;
mod ui;
mod update;
mod win32;

use std::sync::mpsc;

use global_hotkey::GlobalHotKeyEvent;

use app::{App, VoiceApp};
use settings::Settings;
use theme::install_fonts;
use ui::shared::widget_options;
use win32::{set_dpi_awareness, style_widget_window};

/// Interval between periodic update checks (30 min).
const CHECK_EVERY_SECS: u64 = 30 * 60;

/// Minimal stderr logger for `EV2T_LOG=1`: eframe and egui log the window
/// lifecycle (viewport/window creation, recreation, removal) at `debug`
/// level; under the windows subsystem those lines vanish without one.
struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Debug
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
        }
    }
    fn flush(&self) {}
}

fn main() {
    // The panic hook goes FIRST: everything below it (restore_old_exe,
    // the instance mutex, DPI awareness) runs before a window exists,
    // and under the windows subsystem a panic there would vanish with
    // no console. The hook is process-wide (UI thread, hook thread,
    // workers). run_native only returns Err for eframe's own failures —
    // an app panic propagates through it instead of becoming an Err.
    std::panic::set_hook(Box::new(|info| {
        win32::error_box(&format!("EasyVoice2Text: {info}"));
    }));

    // Recovery first: a crash mid-update-swap can leave only the `.old`
    // exe on disk, and nothing else would ever launch.
    update::restore_old_exe();
    // The self-test bypasses the single-instance guard: it opens no window
    // and must run even while the app is already up (otherwise it would
    // exit silently with a success code and no output).
    let selftest = std::env::args().any(|a| a == "--selftest");
    // A second launch finds the instance mutex held and exits quietly.
    if !selftest && !win32::first_instance() {
        return;
    }
    set_dpi_awareness();

    if std::env::var_os("EV2T_LOG").is_some() {
        let _ = log::set_boxed_logger(Box::new(StderrLog));
        log::set_max_level(log::LevelFilter::Debug);
    }



    let settings = Settings::load();
    // Models come after settings: the saved language picks the model pack
    // to load (the user may have dropped extra .tzf files into models/).
    // A broken install shows a dialog instead of dying silently (no console
    // in this subsystem).
    let models = match asr::load_models(&settings.lang) {
        Ok(m) => m,
        Err(e) => {
            let u = crate::i18n::ui(&settings.lang);
            win32::error_box(&crate::i18n::fill(u.models_err, &[&e]));
            std::process::exit(1);
        }
    };
    if selftest {
        asr::selftest(&models);
        return;
    }

    let host = cpal::default_host();
    let (audio_tx, audio_rx) = mpsc::channel::<Vec<f32>>();
    let (hotkey_tx, hotkey_rx) = mpsc::channel::<(GlobalHotKeyEvent, bool)>();
    let (key_tx, key_rx) = mpsc::channel::<(u32, global_hotkey::hotkey::Modifiers)>();
    let (upd_tx, upd_rx) = mpsc::channel::<String>();
    update::install_tx(upd_tx.clone());
    let (ust_tx, ust_rx) = mpsc::channel::<update::Stage>();
    update::install_status_tx(ust_tx);

    let options = eframe::NativeOptions {
        viewport: widget_options(),
        ..Default::default()
    };

    let run = eframe::run_native(
        "EasyVoice2Text",
        options,
        Box::new(move |cc| {
            // Watcher thread: blocks on the global-hotkey channel and wakes
            // the UI thread, so hotkeys work even while the widget is hidden.
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                while let Ok(ev) = GlobalHotKeyEvent::receiver().recv() {
                    // Snapshot the PTT flag at event time: toggling it in the
                    // menu between press and release must not mismatch.
                    let ptt = crate::app::PTT.load(std::sync::atomic::Ordering::Relaxed);
                    let _ = hotkey_tx.send((ev, ptt));
                    ctx.request_repaint();
                }
            });

            let va = VoiceApp {
                app: App::new(
                    models,
                    settings,
                    host,
                    audio_tx,
                    audio_rx,
                    hotkey_rx,
                    key_rx,
                    upd_rx,
                    ust_rx,
                ),
            };
            install_fonts(&cc.egui_ctx);
            let mut boxed = Box::new(va);
            // Register the boxed App in the thread-local (stable address).
            app::APP.with(|c| c.set(&mut boxed.app));
            // Seed the synchronized language mirror (the update thread
            // reads it instead of racing `settings.lang` through the raw
            // App pointer).
            *app::LANG_MIRROR.lock().unwrap_or_else(|e| e.into_inner()) =
                boxed.app.settings.lang.clone();
            // Same mirror for the applied-release tag (the check thread
            // reads it to skip a rebuilt same-tag asset).
            *app::APPLIED_MIRROR.lock().unwrap_or_else(|e| e.into_inner()) =
                boxed.app.settings.applied_tag.clone();
            // Re-point the autostart Run value at this exe (a moved build
            // would otherwise keep launching from its old path). AFTER the
            // APP pointer, LOG_TX and the language mirror exist: a registry
            // failure is logged through log_line, which drops silently
            // (and in the wrong language) before App::new installs them.
            win32::set_autostart(boxed.app.settings.autostart);
            // Start with the right theme; logic() keeps it in sync afterwards.
            theme::apply_theme(&cc.egui_ctx, app::app().theme_light);
            style_widget_window(app::app().theme_light);
            // The bare-glyph widget must not carry winit's undecorated
            // shadow: its 1px non-client strip survives as a bright line
            // along the top of the otherwise empty window.
            if let Some(w) = cc.winit_window() {
                use winit::platform::windows::WindowExtWindows as _;
                w.set_undecorated_shadow(false);
            }
            win32::frame_changed(win32::find_window(win32::WIDGET_TITLE));
            let a = app::app();
            let u = i18n::ui(&a.settings.lang);
            let (rec_hk, log_hk) = (a.rec_hotkey, a.log_hotkey);
            // Degraded start: a hotkey already owned by another app is
            // logged, not fatal — the widget click still toggles recording.
            if let Err(e) = a.manager.register(rec_hk) {
                app::log_line(&i18n::fill(u.hotkey_fail, &[&rec_hk, &e]));
            }
            if let Err(e) = a.manager.register(log_hk) {
                app::log_line(&i18n::fill(u.log_hotkey_fail, &[&log_hk, &e]));
            }
            // Keyboard hook lives on its own pumped thread (see win32).
            win32::start_hook_thread(win32::AppPtr(&mut boxed.app), key_tx, cc.egui_ctx.clone());
            audio::open_mic();
            app::log_line(&i18n::fill(u.ready, &[&rec_hk]));
            // Update check ~2 s after launch, then every 30 min: a slow
            // network never delays the window; a newer release lands as a
            // toast + menu badge. The periodic re-check notices a release
            // published while the app runs, without a restart.
            {
                let ctx = cc.egui_ctx.clone();
                // The update thread reads the CURRENT language per check:
                // the menu can switch it mid-run, and a launch-time copy
                // would keep the check logs in the stale language. The
                // language comes from LANG_MIRROR (select_lang keeps it in
                // sync); APP is thread-local, so like the hook thread it
                // publishes the App pointer into its own slot first (the
                // boxed App lives for the whole process — the raw pointer
                // stays valid).
                let app_raw = win32::AppPtr(&mut boxed.app);
                std::thread::spawn(move || {
                    app::APP.with(|c| c.set(app_raw.get()));
                    let mut first = true;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(if first {
                            2
                        } else {
                            CHECK_EVERY_SECS
                        }));
                        first = false;
                        // The mirror, not `settings.lang`: the UI thread
                        // rewrites that String in select_lang, and a
                        // concurrent clone through the raw App pointer
                        // would be a data race.
                        let lang =
                            app::LANG_MIRROR.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        let applied =
                            app::APPLIED_MIRROR.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        crate::update::spawn_check(lang, applied);
                        // The check worker reports through the channel; nudge
                        // the UI so the toast appears without waiting a frame.
                        ctx.request_repaint();
                    }
                });
            }
            Ok(boxed)
        }),
    );
    // Under the windows subsystem a panic would vanish: surface the
    // failure in a message box, like the model-load error above.
    if let Err(e) = run {
        win32::error_box(&format!("eframe failed: {e}"));
    }
}