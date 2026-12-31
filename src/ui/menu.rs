//! Settings menu as a separate frameless window (opened by right click):
//! LWA_ALPHA glass chrome + faint egui tint, height measured from the content
//! so everything always fits without scrolling. Anchored next to the widget
//! only on the frame the window is created, so dragging the header sticks.

use egui::{Color32, Context, Pos2, Vec2, ViewportBuilder, ViewportCommand};

use crate::app::{start_capture, App, Mode};
use crate::audio;
use crate::settings::{CAP_CHOICES_SECS, GRACE_CHOICES_MS, CUSTOM_GRACE_SECS};
use crate::ui::shared::*;
use crate::win32::MENU_TITLE;

/// Viewport id of the settings menu window.
fn menu_vp() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("v2t_menu")
}

/// Show/hide the menu window directly. Collapsing the widget to the tray
/// hides the root window, which stops eframe's passes: an orphaned menu
/// viewport would stay on screen forever, so the hide paths call this.
pub fn set_menu_visible(ctx: &Context, on: bool) {
    // Only while the menu window exists: a command to a never-shown
    // viewport materialises a default untitled state, which another
    // viewport's nested immediate pass would emit as a brief titleless
    // window (same class as set_hint_visible's guard).
    if crate::win32::glass_window_exists(MENU_TITLE) {
        ctx.send_viewport_cmd_to(menu_vp(), ViewportCommand::Visible(on));
    }
}

/// Width of the settings menu window in points.
const MENU_WIDTH: f32 = 330.0;

pub fn draw_menu(a: &mut App, ctx: &Context) {
    // Anchor the menu right next to the widget window, kept inside the
    // virtual screen: flip to the widget's left when the right side is
    // tight, and clamp Y for the (up to 1000 pt tall) menu.
    // Mixed point spaces: the widget rect is in the ROOT viewport's points
    // while the screen bounds and MENU_WIDTH are in the menu's — and
    // OuterPosition is scaled by the TARGET viewport's ppp (egui-winit).
    // Under mixed DPI the two differ, so convert the widget rect into the
    // menu's space before any flip/clamp math.
    let wr0 = widget_rect(ctx);
    let k = ctx.viewport(|v| v.input.pixels_per_point).max(0.01) / ppp_of(ctx, menu_vp());
    let wr = if (k - 1.0).abs() < 0.01 {
        wr0
    } else {
        egui::Rect::from_min_max(wr0.min * k, wr0.max * k)
    };
    let sr = screen_rect_pt(ctx, menu_vp());
    let x = if wr.max.x + 8.0 + MENU_WIDTH <= sr.max.x - 8.0 {
        wr.max.x + 8.0
    } else {
        (wr.min.x - 8.0 - MENU_WIDTH).max(sr.min.x + 8.0)
    };
    let y = (wr.center().y - a.menu_h / 2.0)
        .clamp(sr.min.y + 8.0, (sr.max.y - a.menu_h - 8.0).max(sr.min.y + 8.0));
    let pos = Pos2::new(x, y);
    // Birth-space conversion (shared::to_birth_*) ONLY on the creation
    // frame: egui-winit applies a fresh window's position/size with the
    // primary monitor's scale. After the window exists, OuterPosition and
    // the size-to-fit InnerSize command scale with the menu viewport's own
    // ppp — converting menu_h (measured in that space) again would double
    // the factor under mixed DPI. Pos above is already in the menu
    // viewport's space (k-converted from the widget rect); on the creation
    // frame that space IS the root space (ppp_of fallback), so the birth
    // conversion composes correctly.
    let exists = crate::win32::glass_window_exists(MENU_TITLE);
    let mut builder = ViewportBuilder::default()
        .with_title(MENU_TITLE)
        .with_inner_size(if exists {
            Vec2::new(MENU_WIDTH, a.menu_h)
        } else {
            to_birth_sz(ctx, Vec2::new(MENU_WIDTH, a.menu_h))
        })
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false);
    if !exists {
        builder = builder.with_position(to_birth_pt(ctx, pos));
    }

    // Open animation (~300 ms): the window slides in from a lower-right
    // offset to its anchor. No alpha fade — the window keeps its settled
    // translucency (252) from the very first frame instead of flashing
    // opaque and settling. Driven by the freshly computed anchor every
    // frame (not a base captured at open): the window is born hidden at
    // the stale initial height, so a captured base would freeze the wrong
    // anchor for the whole slide.
    let e = match a.menu_at {
        Some(t0) => {
            let k = (t0.elapsed().as_secs_f32() / 0.3).clamp(0.0, 1.0);
            if k >= 1.0 {
                // Settle frame: send the exact anchor BEFORE clearing the
                // flag — the dispatch below checks menu_at.is_some(), so
                // clearing first skips it, and a frame dropped mid-slide
                // would leave the residual offset pinned forever.
                ctx.send_viewport_cmd_to(menu_vp(), ViewportCommand::OuterPosition(pos));
                a.menu_at = None;
                1.0
            } else {
                k * k * (3.0 - 2.0 * k)
            }
        }
        None => 1.0,
    };
    // Drive the MENU viewport (not the root/widget one): issuing
    // OuterPosition against `ctx` directly would move the widget window
    // instead — the menu would pop in without animation while the widget
    // jiggled.
    if a.menu_at.is_some() {
        let off = Vec2::new(24.0, 18.0) * (1.0 - e);
        ctx.send_viewport_cmd_to(menu_vp(), ViewportCommand::OuterPosition(pos + off));
    }
    let (fill, stroke) = glass_tint(a.theme_light);
    // Menu density: one fixed tint alpha for both themes so their
    // transparency matches (the bubble and log keep the shared value).
    let fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 212);
    // Glass look = window alpha (252/255) + milky egui tint + hairline
    // stroke: dense but still translucent, identical in both themes. No DWM
    // backdrop: on a fresh open the Mica slab latched opaque in the dark
    // theme. Restyle only on creation / theme flip: per-frame DWM churn
    // flickered the backdrop on the light theme.
    crate::win32::style_glass_once(MENU_TITLE, a.theme_light, 252, &mut a.menu_styled);
    // Keep the window hidden until its DWM chrome + alpha are applied AND
    // the content has been measured once (menu_ready), so the first
    // presented frame is already the settled translucent look at the real
    // measured anchor: no opaque flash, no stale-height window clipped at
    // the wrong y, no native caption frame before the slide-in starts.
    let styled_now = a.menu_styled.is_some()
        && crate::win32::find_window(MENU_TITLE) != 0
        && a.menu_ready;
    builder = builder.with_visible(styled_now);

    let mut close = false;
    let mut hdr_dragged = false;
    let mut measured: Option<f32> = None;
    ctx.show_viewport_immediate(menu_vp(), builder, |ui, _class| {
        if close_requested(ctx) {
            close = true;
            return;
        }
        // CentralPanel (not Frame) on purpose: it always covers the whole
        // viewport, so no strip of the bare window surface shows through
        // while the window is being resized to fit the content.
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, stroke))
                    // Tight top margin: the header caption sits near the
                    // window edge like a native title bar.
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 4,
                        bottom: 16,
                    })
                    .outer_margin(crate::ui::shared::CARD_RING)
                    .corner_radius(egui::CornerRadius::same(
                        crate::ui::shared::CARD_RADIUS,
                    )),
            )
            .show(ui, |ui| {
                let (closed_hdr, dragged_hdr) = glass_header(
                    ui,
                    ctx,
                    &format!(
                        "{} v{}",
                        crate::win32::APP_HEADER,
                        env!("CARGO_PKG_VERSION")
                    ),
                );
                if closed_hdr {
                    close = true;
                }
                if dragged_hdr {
                    hdr_dragged = true;
                }
                ui.add_space(6.0);
                menu_body(a, ui, ctx, &mut close);
                // Bottom of the last widget, in viewport points.
                measured = Some(ui.min_rect().max.y);
            });
    });

    // A header drag during the slide takes over: cancel the animation so
    // the settle frame does not yank the window back to its anchor.
    // glass_header reports a drag on ANY primary press over the header,
    // so a bare CLICK mid-slide would otherwise leave the window pinned at
    // its mid-slide offset (up to 24x18 pt) until the next manual drag:
    // send the exact anchor first, completing the slide. A real drag
    // continues natively from there (StartDrag keeps the move loop).
    if hdr_dragged {
        if a.menu_at.is_some() {
            ctx.send_viewport_cmd_to(menu_vp(), ViewportCommand::OuterPosition(pos));
        }
        a.menu_at = None;
    }

    // Size-to-fit: re-measure every frame and resize the window on the next
    // one (a changed builder inner_size is applied by eframe as a command).
    if let Some(bottom) = measured {
        a.menu_h = fit_height(a.menu_h, bottom, 18.0, 240.0, 1000.0, 1.5);
        // The anchor height is real now: the visibility gate above lets the
        // window show from the next frame on.
        a.menu_ready = true;
    }
    if close {
        a.menu_open = false;
        a.menu_at = None;
        a.menu_ready = false;
        // Hide the window THIS frame: the viewport was already marked used
        // by show_viewport_immediate, so the pass-end GC leaves it on
        // screen until the next frame (a one-frame orphan).
        set_menu_visible(ctx, false);
        // Drop the style cache: a recreated window may reuse the same HWND
        // value, and the early-return would skip LWA_ALPHA/DWM/NCCALCSIZE.
        a.menu_styled = None;
    }
}

/// Phone-style switch row: label on the left, sliding track + knob on
/// the right. `t` (0..1) is the animated knob position. Returns true when
/// the state flipped.
fn toggle_row(ui: &mut egui::Ui, t: f32, label: &str) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
    let p = ui.painter();
    p.text(
        rect.left_center() + egui::vec2(2.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        ui.visuals().text_color(),
    );
    // Track: accent pill when on, neutral gray when off (cross-faded by t).
    let sw = egui::vec2(38.0, 20.0);
    let sr = egui::Rect::from_center_size(
        rect.right_center() - egui::vec2(sw.x / 2.0, 0.0),
        sw,
    );
    let r = sw.y / 2.0;
    let off = Color32::from_gray(if ui.visuals().dark_mode { 90 } else { 170 });
    let on = ui.visuals().selection.bg_fill;
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    let track = Color32::from_rgb(mix(off.r(), on.r()), mix(off.g(), on.g()), mix(off.b(), on.b()));
    p.rect(sr, r, track, egui::Stroke::NONE, egui::StrokeKind::Middle);
    // Knob: white disc sliding between the track ends.
    let kr = r - 3.0;
    let kc = egui::pos2(
        sr.min.x + 3.0 + kr + t * (sr.width() - 6.0 - 2.0 * kr),
        sr.center().y,
    );
    p.circle(kc, kr, Color32::WHITE, egui::Stroke::NONE);
    response.clicked()
}

/// Eases a switch knob position `cur` toward `target` (0..1); requests a
/// repaint while it moves so the knob glides like a native phone switch.
fn step_switch_anim(cur: f32, target: f32, ctx: &Context) -> f32 {
    if (cur - target).abs() > 0.01 {
        ctx.request_repaint();
        // Time-based easing: a fixed per-frame factor makes the knob run
        // ~2.4x faster on a 144 Hz monitor than on 60 Hz. The 26/s rate
        // reproduces the old 0.35-per-frame feel at 60 fps.
        let dt = ctx.input(|i| i.unstable_dt).clamp(0.001, 0.1);
        cur + (target - cur) * (1.0 - (-dt * 26.0).exp())
    } else {
        target
    }
}

/// iOS-style segmented control: one capsule container, the selected segment
/// carries an accent pill that slides between segments (`anim` is the
/// animated segment index). Returns the clicked segment index.
fn segment_row(ui: &mut egui::Ui, labels: &[String], anim: f32) -> Option<usize> {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    let pad = 3.0;
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(pad, pad),
        rect.max - egui::vec2(pad, pad),
    );
    let n = labels.len();
    let w = inner.width() / n as f32;
    let p = ui.painter();
    // Capsule container behind the segments.
    p.rect(
        inner,
        inner.height() / 2.0,
        ui.visuals().faint_bg_color,
        egui::Stroke::NONE,
        egui::StrokeKind::Middle,
    );
    // Accent pill sliding over the selected segment.
    let pill = egui::Rect::from_min_size(
        egui::pos2(inner.min.x + anim * w + 1.0, inner.min.y + 1.0),
        egui::vec2(w - 2.0, inner.height() - 2.0),
    );
    p.rect(
        pill,
        pill.height() / 2.0,
        ui.visuals().selection.bg_fill,
        egui::Stroke::NONE,
        egui::StrokeKind::Middle,
    );
    // Labels: white under the pill, muted elsewhere (flips at the
    // midpoint). Nearest-segment test on purpose: a strict `< 0.5`
    // distance check leaves BOTH neighbours muted for the exact frame
    // the pill sits on the midpoint — a one-frame double-dim flash.
    let sel = (anim.round() as isize).clamp(0, n as isize - 1) as usize;
    for (i, label) in labels.iter().enumerate() {
        let col = if i == sel {
            Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        p.text(
            egui::pos2(inner.min.x + (i as f32 + 0.5) * w, inner.center().y),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.0),
            col,
        );
    }
    if response.clicked() {
        let pos = response.interact_pointer_pos()?;
        // A click in the container's padding must not select segment 0.
        if inner.contains(pos) {
            Some((((pos.x - inner.min.x) / w) as usize).min(n - 1))
        } else {
            None
        }
    } else {
        None
    }
}

/// Menu contents: recording options, microphone, window actions.
fn menu_body(a: &mut App, ui: &mut egui::Ui, ctx: &Context, close: &mut bool) {
    let u = crate::i18n::ui(&a.settings.lang);
    // --- Recording ---
    menu_section(ui, u.sec_recording);
    // Voice activation: when on, it replaces the hotkey and PTT controls —
    // sustained speech starts the recording by itself.
    let vm_target = if a.settings.voice_mode { 1.0 } else { 0.0 };
    a.voice_anim = step_switch_anim(a.voice_anim, vm_target, ctx);
    if toggle_row(ui, a.voice_anim, u.voice_mode) {
        a.settings.voice_mode = !a.settings.voice_mode;
        a.settings.save();
        a.voice_run = 0;
        a.voice_gap = 0;
        // The pre-roll only refills while listening: switching voice
        // activation off would otherwise leave a stale buffer that the
        // next manual/PTT recording prepends (phantom words on start).
        a.preroll.clear();
        crate::app::log_line(&crate::i18n::fill(
            u.voice_mode_log,
            &[&if a.settings.voice_mode { u.on } else { u.off }],
        ));
    }
    if !a.settings.voice_mode {
        if menu_button(ui, &crate::i18n::fill(u.change_hotkey, &[&a.rec_hotkey])) {
            *close = true;
            start_capture();
        }
        // Phone-style switch rows for the recording options.
        let ptt_target = if a.settings.ptt { 1.0 } else { 0.0 };
        a.ptt_anim = step_switch_anim(a.ptt_anim, ptt_target, ctx);
        if toggle_row(ui, a.ptt_anim, u.ptt_label) {
            a.settings.ptt = !a.settings.ptt;
            a.settings.save();
            // Keep the watcher-thread mirror in sync (events carry the snapshot).
            crate::app::PTT.store(a.settings.ptt, std::sync::atomic::Ordering::Relaxed);
            crate::app::log_line(&crate::i18n::fill(
                u.ptt_log,
                &[&if a.settings.ptt { u.on } else { u.off }],
            ));
        }
    }
    let auto_target = if a.settings.autostop { 1.0 } else { 0.0 };
    a.autostop_anim = step_switch_anim(a.autostop_anim, auto_target, ctx);
    if toggle_row(ui, a.autostop_anim, u.autostop) {
        a.settings.autostop = !a.settings.autostop;
        a.settings.save();
        // Re-arm (or clear) the silence deadline mid-recording: a stale
        // deadline armed before the flag was switched off would fire the
        // instant autostop comes back, stopping the recording although
        // speech never actually paused.
        a.rearm_eou_deadline();
        crate::app::log_line(&crate::i18n::fill(
            u.autostop_log,
            &[&if a.settings.autostop { u.on } else { u.off }],
        ));
    }
    let sfx_target = if a.settings.sounds { 1.0 } else { 0.0 };
    a.sounds_anim = step_switch_anim(a.sounds_anim, sfx_target, ctx);
    if toggle_row(ui, a.sounds_anim, u.sounds) {
        a.settings.sounds = !a.settings.sounds;
        a.settings.save();
        crate::app::log_line(&crate::i18n::fill(
            u.sounds_log,
            &[&if a.settings.sounds { u.on } else { u.off }],
        ));
    }
    // --- Recording length cap ---
    // Only relevant for the "talk forever" scenario: voice activation is on
    // and the auto-stop silence does not end the recording, so the only
    // thing that could cut it off is the length cap. With hotkey/PTT (or
    // auto-stop) the cap row would just be noise.
    if a.settings.voice_mode && !a.settings.autostop {
        ui.add_space(6.0);
        menu_section(ui, u.sec_cap);
        let mut cap_labels: Vec<String> = CAP_CHOICES_SECS
            .iter()
            .map(|s| crate::i18n::fill(u.sec_min, &[s]))
            .collect();
        cap_labels.push(u.cap_inf.to_string());
        let cap_idx = crate::settings::cap_choice_idx(a.settings.max_rec_secs);
        a.seg_cap_anim = step_switch_anim(a.seg_cap_anim, cap_idx as f32, ctx);
        if let Some(i) = segment_row(ui, &cap_labels, a.seg_cap_anim)
            && i != cap_idx
        {
            a.settings.max_rec_secs = if i < CAP_CHOICES_SECS.len() {
                CAP_CHOICES_SECS[i]
            } else {
                0
            };
            a.settings.save();
        }
    }
    // --- Auto-stop pause (segmented control + custom seconds) ---
    ui.add_space(6.0);
    menu_section(ui, u.sec_pause);
    let mut grace_labels: Vec<String> = GRACE_CHOICES_MS
        .iter()
        .map(|ms| {
            if ms.is_multiple_of(1000) {
                crate::i18n::fill(u.sec_s, &[&(ms / 1000)])
            } else {
                crate::i18n::fill(u.ms, &[ms])
            }
        })
        .collect();
    grace_labels.push(u.custom.to_string());
    a.seg_grace_anim = step_switch_anim(a.seg_grace_anim, a.grace_choice as f32, ctx);
    if let Some(i) = segment_row(ui, &grace_labels, a.seg_grace_anim)
        && i != a.grace_choice as usize
    {
        a.grace_choice = i as u8;
        a.settings.grace_choice = i as u8;
        a.settings.grace_ms = if i < GRACE_CHOICES_MS.len() {
            GRACE_CHOICES_MS[i]
        } else {
            a.settings.custom_grace_ms
        };
        a.settings.save();
    }
    // Custom pause: whole seconds, applied live while its segment is active.
    if a.grace_choice as usize >= GRACE_CHOICES_MS.len() {
        let mut secs = (a.settings.custom_grace_ms / 1000)
            .clamp(*CUSTOM_GRACE_SECS.start(), *CUSTOM_GRACE_SECS.end());
        let dv = egui::DragValue::new(&mut secs)
            .range(CUSTOM_GRACE_SECS.clone())
            .speed(1)
            .suffix(u.sec_unit);
        let resp = ui.add(dv);
        if resp.changed() {
            a.settings.custom_grace_ms = secs * 1000;
            a.settings.grace_ms = a.settings.custom_grace_ms;
            // A typed value lands in the ini at once; a DRAG does not fire
            // `changed()` on its release frame (egui clears DRAGGED and the
            // value stops moving), so the persist rides the separate
            // drag_stopped branch below — a per-frame save during the drag
            // would rewrite the ini ~60×/s otherwise (same class the
            // mic_sens slider avoids).
            if !resp.dragged() {
                a.settings.save();
            }
        }
        if resp.drag_stopped() {
            a.settings.save();
        }
    }

    // --- Decode language ---
    ui.add_space(10.0);
    glass_separator(ui);
    ui.add_space(8.0);
    menu_section(ui, u.sec_lang);
    // The list is derived from the model packs on disk: a pack's file name
    // is its language codes ("en-ru-uk.tzf"). Names localize through the
    // CURRENT interface language; selecting a code from another pack swaps
    // the model live (App::select_lang).
    let langs = crate::asr::all_lang_codes();
    // Language names are always shown in English (the codes themselves are
    // universal; a second naming would only add noise).
    let lang_name = |c: &str| {
        let n = crate::i18n::lang_name(c);
        if n.is_empty() {
            c.to_string()
        } else {
            n.to_string()
        }
    };
    let lang_labels: Vec<String> = langs.iter().map(|c| lang_name(c)).collect();
    // A saved code missing from the list (its pack was dropped while the
    // app ran): index MAX keeps "no selection" honest — the combo shows the
    // stale code and any real pick replaces it (idx < langs.len() < MAX).
    let cur_idx = langs
        .iter()
        .position(|c| *c == a.settings.lang)
        .unwrap_or(usize::MAX);
    let mut idx = cur_idx;
    let combo_w = ui.available_width();
    egui::ComboBox::from_id_salt("lang_pick")
        .selected_text(
            lang_labels
                .get(cur_idx)
                .cloned()
                .unwrap_or_else(|| a.settings.lang.clone()),
        )
        .width(combo_w)
        .show_ui(ui, |ui| {
            // Long language names wrap instead of truncating (same as the
            // mic picker below).
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for (i, o) in lang_labels.iter().enumerate() {
                ui.selectable_value(&mut idx, i, o);
            }
        });
    if idx != cur_idx && !langs.is_empty() {
        let code = langs[idx].clone();
        let name = lang_name(&code);
        match a.select_lang(&code) {
            Ok(()) => {
                crate::app::log_line(&crate::i18n::fill(u.lang_log, &[&name]));
                // The tray tooltip lives outside egui — re-apply it by hand.
                crate::win32::refresh_tray_tip();
            }
            Err(e) => crate::app::log_line(&e),
        }
    }

    // --- Theme ---
    ui.add_space(10.0);
    glass_separator(ui);
    ui.add_space(8.0);
    menu_section(ui, u.sec_theme);
    let theme_idx: usize = match a.settings.theme {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    a.seg_theme_anim = step_switch_anim(a.seg_theme_anim, theme_idx as f32, ctx);
    let theme_labels: Vec<String> = [u.theme_auto_s, u.theme_light, u.theme_dark]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    if let Some(i) = segment_row(ui, &theme_labels, a.seg_theme_anim) {
        let new_theme = match i {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        if new_theme != a.settings.theme {
            a.settings.theme = new_theme;
            a.settings.save();
            crate::app::apply_theme_now(a, ctx);
        }
    }

    // --- Microphone ---
    ui.add_space(10.0);
    glass_separator(ui);
    ui.add_space(8.0);
    menu_section(ui, u.sec_mic);
    let mics = audio::mic_list_cached();
    // ComboBox (listbox) picker: "по умолчанию" + every detected device;
    // the full width matches the other menu rows.
    let mut options = vec![u.mic_default.to_string()];
    options.extend(mics.iter().cloned());
    // A saved device that is not currently enumerated (e.g. a disconnected
    // BT headset) would vanish from the list and lock the combo on
    // "по умолчанию": show it explicitly so it can be seen and replaced.
    let cur_idx = match a.settings.mic.as_ref() {
        None => 0,
        Some(c) => match options.iter().position(|o| o == c) {
            Some(i) => i,
            None => {
                options.push(crate::i18n::fill(u.mic_offline, &[&c]));
                options.len() - 1
            }
        },
    };
    let mut idx = cur_idx;
    let combo_w = ui.available_width();
    egui::ComboBox::from_id_salt("mic_pick")
        .selected_text(options[cur_idx].clone())
        .width(combo_w)
        .show_ui(ui, |ui| {
            // Long device names wrap onto extra lines instead of being
            // truncated at the popup edge (the combo forces Extend).
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for (i, o) in options.iter().enumerate() {
                ui.selectable_value(&mut idx, i, o);
            }
        });
    if idx != cur_idx {
        a.settings.mic = if idx == 0 {
            None
        } else if idx - 1 < mics.len() {
            mics.get(idx - 1).cloned()
        } else {
            // The stale-device row: no enumerated device behind it — keep
            // the saved name, or the combo snaps back to "по умолчанию".
            a.settings.mic.clone()
        };
        a.settings.save();
        audio::open_mic();
    }
    // Mic sensitivity: one slider moves both "counts as voice" gates (raw
    // level and Silero VAD probability). 50% keeps the historical defaults;
    // left = noisy rooms (stricter), right = quiet mics (more lenient).
    // Same painter pattern as toggle_row: exact-height row, label at
    // left_center, value at right_center, track+knob on the row's center
    // line — so nothing can sit a pixel off the text baseline.
    ui.add_space(6.0);
    let (row_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 26.0),
        egui::Sense::hover(),
    );
    let text_col = ui.visuals().text_color();
    let p = ui.painter();
    let font_id = egui::FontId::proportional(14.0);
    p.text(
        row_rect.left_center() + egui::vec2(2.0, 0.0),
        egui::Align2::LEFT_CENTER,
        u.mic_sens,
        font_id.clone(),
        text_col,
    );
    let sens_pct = a.settings.mic_sens * 100.0;
    let val_text = format!("{:.0}%", sens_pct);
    p.text(
        row_rect.right_center() + egui::vec2(-2.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        val_text.clone(),
        font_id.clone(),
        text_col,
    );
    // Track geometry: fills the free span between the label and the percent
    // readout (widths measured in logical px, so it survives any DPI scale).
    let label_w = p
        .layout_no_wrap(u.mic_sens.to_string(), font_id.clone(), text_col)
        .size()
        .x;
    let val_w = p.layout_no_wrap(val_text, font_id, text_col).size().x;
    let x0 = row_rect.min.x + 2.0 + label_w + 14.0;
    let x1 = row_rect.max.x - 2.0 - val_w - 12.0;
    // A very long localization could invert the span: keep it positive so
    // the hit rect, the knob and the fill never degenerate (the track then
    // just overlaps the percent readout — better than a dead slider).
    let x1 = x1.max(x0 + 20.0);
    // Text ink center sits ~4.5 phys px (2.5 logical) below the galley rect
    // center (font descent); the switch rows hide this behind their tall
    // pill, a thin track does not — so center the track on the ink line.
    let cy = row_rect.center().y + 2.5;
    let knob_x = x0 + (sens_pct / 100.0).clamp(0.0, 1.0) * (x1 - x0);
    let hit = egui::Rect::from_min_max(
        egui::pos2(x0 - 10.0, row_rect.min.y),
        egui::pos2(x1 + 10.0, row_rect.max.y),
    );
    let resp = ui.interact(hit, ui.scope_id().with("mic_sens"), egui::Sense::click_and_drag());
    let track_col = Color32::from_gray(if ui.visuals().dark_mode { 90 } else { 170 });
    // Chunky track like the menu's native controls (switch track is 20px).
    let th = 10.0;
    // Filled part: accent from the start to the knob.
    p.rect(
        egui::Rect::from_min_max(egui::pos2(x0, cy - th / 2.0), egui::pos2(knob_x, cy + th / 2.0)),
        th / 2.0,
        ui.visuals().selection.bg_fill,
        egui::Stroke::NONE,
        egui::StrokeKind::Middle,
    );
    // Rest of the track in neutral gray.
    p.rect(
        egui::Rect::from_min_max(egui::pos2(knob_x, cy - th / 2.0), egui::pos2(x1, cy + th / 2.0)),
        th / 2.0,
        track_col,
        egui::Stroke::NONE,
        egui::StrokeKind::Middle,
    );
    // Knob: white disc, same as the switch rows.
    p.circle(egui::pos2(knob_x, cy), 9.0, Color32::WHITE, egui::Stroke::NONE);
    // Track the pointer while interacting, but persist only once when the
    // interaction ends — saving per dragged frame rewrites the ini ~60
    // times a second.
    if (resp.dragged() || resp.clicked())
        && let Some(hp) = resp.interact_pointer_pos()
    {
        // The guard keeps a too-narrow row (long localization) from
        // dividing by zero or a negative span: NaN would poison the
        // value and invert the hit rect.
        let nt = ((hp.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        a.settings.mic_sens = nt;
    }
    if resp.drag_stopped() || resp.clicked() {
        a.settings.save();
    }

    // --- Window ---
    ui.add_space(10.0);
    glass_separator(ui);
    ui.add_space(8.0);
    menu_section(ui, u.sec_window);
    // Phone-style switch row: enable/disable the launch gestures hint.
    // Turning it on re-arms the tooltip so it shows right away for its
    // 5 s window. The knob position animates toward the target (easing
    // per frame) like the native phone switches do.
    let target = if a.settings.hint_enabled { 1.0 } else { 0.0 };
    a.sw_anim = step_switch_anim(a.sw_anim, target, ctx);
    if toggle_row(ui, a.sw_anim, u.hint_toggle) {
        a.settings.hint_enabled = !a.settings.hint_enabled;
        a.settings.save();
        a.hint_at = None;
        a.hint_done = !a.settings.hint_enabled;
        crate::app::log_line(&crate::i18n::fill(
            u.hint_log,
            &[&if a.settings.hint_enabled { u.on } else { u.off }],
        ));
    }
    let hide = a.settings.overlay_visible;
    // Phone-style switch row: launch with Windows (HKCU Run value, applied
    // immediately; the app re-points it at its own exe on every launch).
    let aw_target = if a.settings.autostart { 1.0 } else { 0.0 };
    a.as_w_anim = step_switch_anim(a.as_w_anim, aw_target, ctx);
    if toggle_row(ui, a.as_w_anim, u.autostart_w) {
        a.settings.autostart = !a.settings.autostart;
        a.settings.save();
        crate::win32::set_autostart(a.settings.autostart);
        crate::app::log_line(&crate::i18n::fill(
            u.autostart_log,
            &[&if a.settings.autostart { u.on } else { u.off }],
        ));
    }
    // --- Update (GitHub releases) ---
    // A real button like all the others; when a newer release is known a
    // green "new version" pill is painted inside its right edge (the whole
    // button is the click target). Without an update the button stays
    // disabled ("no updates"); the check runs at launch and every 30 min.
    let has_upd = a.update.is_some();
    // Inactive (grey label) until a newer release is known; the click is
    // guarded below, so the frame stays the usual rounded glass button.
    let label = if has_upd {
        egui::RichText::new(u.update).strong()
    } else {
        egui::RichText::new(u.update_none).color(ui.visuals().weak_text_color())
    };
    // Inactive until a newer release is known: add_enabled makes the widget
    // unclickable (no press feedback); the grey label comes from the
    // disabled text colour. The hand cursor is pinned back to an arrow.
    let size = egui::vec2(ui.available_width(), 34.0);
    let resp = if has_upd {
        ui.add_sized(size, egui::Button::new(label))
    } else {
        // Disabled UI keeps the centred label of a normally sized button;
        // min_size alone would leave the text hugging the left edge.
        ui.add_enabled_ui(false, |ui| ui.add_sized(size, egui::Button::new(label)))
            .inner
    };
    if !has_upd && resp.contains_pointer() {
        // Only while the pointer is over THIS button: reset unconditionally
        // at the end of the frame it also erases the hand cursors the
        // buttons/combos above it set on hover (last write wins).
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    if has_upd {
        let galley = ui.painter().layout_no_wrap(
            u.update_badge.to_string(),
            egui::FontId::proportional(12.0),
            Color32::WHITE,
        );
        let size = galley.size();
        let pad = egui::vec2(10.0, 4.0);
        let pill = egui::vec2(size.x + 2.0 * pad.x, size.y + 2.0 * pad.y);
        let r = resp.rect;
        let center = egui::pos2(r.max.x - 8.0 - pill.x / 2.0, r.center().y);
        let pr = egui::Rect::from_center_size(center, pill);
        ui.painter().rect(
            pr,
            egui::CornerRadius::same(10),
            Color32::from_rgb(35, 134, 54),
            egui::Stroke::NONE,
            egui::StrokeKind::Middle,
        );
        ui.painter().galley(pr.min + pad, galley, Color32::WHITE);
    }
    if has_upd && resp.clicked() {
        crate::app::do_update(a);
        if a.upd_status.is_some() {
            // The update owns the screen: close the menu and hide every
            // other window, leaving only the status bubble. The disc is
            // the exception: mid-dictation it stays visible (the rec
            // contract — right-click target), like every other hide path.
            a.menu_open = false;
            a.menu_at = None;
            a.menu_ready = false;
            // Close the menu window THIS frame (like every other close
            // path): the root hides in this same click, eframe runs no
            // further pass, and an open menu would stay orphaned until
            // the idle GC. Drop the style cache with it — a recreated
            // window may reuse the same HWND value.
            set_menu_visible(ctx, false);
            a.menu_styled = None;
            set_widget_visible(ctx, a.mode() == Mode::Recording);
            set_log_visible(ctx, false);
            set_hint_visible(ctx, false);
            // Mirror the visibility this path just applied (same
            // invariant the hide_mic path keeps): the generic vis-sync
            // would otherwise see a stale Some(true) and think the root
            // is still on screen after the update hid it.
            a.vis_synced = Some(a.mode() == Mode::Recording);
            // Guard like every other hide call: commanding a never-shown
            // viewport would materialise an untitled default state.
            if crate::win32::glass_window_exists(crate::win32::BUBBLE_TITLE) {
                crate::ui::bubble::set_bubble_visible(ctx, false);
            }
        }
    }
    if menu_button(ui, if hide { u.hide_mic } else { u.show_mic }) {
        *close = true;
        // While dictating the disc stays visible even when the SETTING
        // says hidden — the same contract the tray toggle and the vis-sync
        // path enforce (right-click target for the menu). Hiding mid-
        // dictation collapses the menu/console only.
        let rec = a.mode() == Mode::Recording;
        // Was the disc actually on screen before this click? A show that
        // follows a mid-dictation hide must NOT replay the spawn slide:
        // the window never left its resting spot.
        let was_visible = a.settings.overlay_visible || rec;
        a.settings.overlay_visible = !hide;
        a.settings.save();
        // Collapse to the tray: the console hides with the widget.
        set_widget_visible(ctx, !hide || rec);
        // Show obeys the log_visible SETTING too: a console closed with ✕
        // stays a hidden window whose draw is gated by that flag — forcing
        // it visible here would leave an orphan frame on screen nobody
        // repaints or hides (the other restore paths in app.rs use the
        // flag as well).
        set_log_visible(ctx, !hide && a.settings.log_visible);
        // Mirror the visibility this path just applied: the generic
        // vis-sync below would otherwise see the stale Some(true) and
        // arm a collapse animation on an already-hidden root — 60 fps of
        // logic frames in the tray with nothing to animate until the
        // next restore clears the flag.
        a.vis_synced = Some(!hide || rec);
        if hide {
            // The root hides this very frame and eframe runs no further
            // pass: close the menu window here, or it stays orphaned.
            // Restoring from the tray brings the widget back without the
            // menu: right-click opens it again.
            set_menu_visible(ctx, false);
            // The hint's 5 s timer does not tick while the root is hidden:
            // hide it here too, or it stays orphaned on screen until the
            // next restore (which would re-show it anyway).
            set_hint_visible(ctx, false);
            // Mid-dictation the root STAYS visible: the toast expiry check
            // and draw_bubble run every frame and would resurrect both
            // next frame — hiding them here only flickered one frame.
            // (The hint is different: its restore is gated by hint_done,
            // so it stays hidden.)
            if !rec {
                // The toast's expiry check lives in the root's ui pass: with
                // the root hidden it never runs and the toast window would
                // hang on screen. draw_update_toast re-shows/re-arms it on
                // restore (the shown flag decides).
                if crate::win32::glass_window_exists("v2t_upd") {
                    crate::ui::widget::hide_update_toast(ctx);
                }
                // The welcome bubble is the same orphan class.
                crate::ui::bubble::set_bubble_visible(ctx, false);
            }
        }
        // Restoring plays the spawn animation like the tray toggle does;
        // the resting spot comes from the collapse preset or a capture.
        // Skipped when the disc never left (mid-dictation hide/show).
        if !hide && !was_visible {
            a.spawn_at = Some(std::time::Instant::now());
            a.spawn_arm = 0;
            // Drop a collapse that was mid-slide (tray-hide → right-click
            // → "Show mic" within the 350 ms window): otherwise the
            // completion branch fires after the spawn finishes and the
            // fresh disc immediately slides back down and hides itself,
            // plus vis_synced reads true while the window is gone. The
            // other show-restore paths in app.rs clear these too.
            a.collapse_at = None;
            a.collapse_base = None;
            // The hint's restore contract applies to THIS path too: the
            // hide branch above hid it, and draw_hint never re-commands
            // visibility itself (immediate viewports persist; the builder
            // only patches its delta). Without this the hint would stay
            // hidden for good with hint_done still false — the timer
            // frozen while the root hides keeps it "alive" but invisible.
            if !a.hint_done {
                set_hint_visible(ctx, true);
            }
        }
    }
    if menu_button(ui, u.quit) {
        *close = true;
        a.quitting = true;
        crate::app::set_quitting(true);
    }
}