# Changelog

All notable changes to this project, tagged in git (`vX.Y.Z`).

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