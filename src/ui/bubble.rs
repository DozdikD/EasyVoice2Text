//! Floating bubble above the mic widget showing the live transcription
//! while recording. Frameless glass card; its height follows the content
//! (clamped), and once the text overflows the card the view sticks to the
//! bottom so the newest words stay visible.

use egui::{Color32, Context, Pos2, Vec2, ViewportBuilder, ViewportCommand};

use crate::app::{App, Mode};
use crate::ui::shared::{
    fit_height, glass_tint, ppp_of, screen_rect_pt, to_birth_pt, to_birth_sz, widget_rect,
};
use crate::win32::BUBBLE_TITLE;

/// Viewport id of the live-transcription bubble.
fn bubble_vp() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("v2t_bubble")
}

const W: f32 = 340.0;
const MAX_H: f32 = 220.0;

/// Hide the bubble window directly: the update status window owns the
/// screen while an update runs, the bubble must not sit on top of it.
pub fn set_bubble_visible(ctx: &Context, on: bool) {
    // Guard like every other visibility setter: a destroyed bubble viewport
    // would materialise an untitled default state when commanded (the
    // status window's nested pass emits it as a titleless window). The
    // show path is covered anyway — draw_bubble re-commands Visible(true)
    // through its builder on the very next frame.
    if crate::win32::glass_window_exists(BUBBLE_TITLE) {
        ctx.send_viewport_cmd_to(bubble_vp(), ViewportCommand::Visible(on));
    }
}

pub fn draw_bubble(a: &mut App, ctx: &Context) {
    // The update status window owns the screen while an update runs; the
    // bubble must not float over it. Hide via the viewport command, not a
    // bare return: the viewport keeps its last frame otherwise.
    if a.upd_status.is_some() {
        // Guard: once the status window opens the bubble window is
        // destroyed; commanding a never-shown viewport would materialise
        // an untitled state that the status window's nested pass emits as
        // a titleless window every update frame (same class as
        // set_hint_visible's guard).
        if crate::win32::glass_window_exists(BUBBLE_TITLE) {
            ctx.send_viewport_cmd_to(bubble_vp(), ViewportCommand::Visible(false));
        }
        return;
    }
    // Root hidden (collapsed to the tray): the bubble must not float
    // orphaned while the root renders no frames — its own visibility
    // would keep the hidden root's pass alive. The welcome timer and
    // the live transcription freeze with it and resume on restore. A
    // dictation never hits this branch: mid-recording the root stays
    // visible by contract (tray toggle / hide-mic keep it as the
    // right-click target).
    if !(a.settings.overlay_visible || a.mode() == Mode::Recording) {
        if crate::win32::glass_window_exists(BUBBLE_TITLE) {
            ctx.send_viewport_cmd_to(bubble_vp(), ViewportCommand::Visible(false));
        }
        return;
    }
    // Back from a hidden status window: make sure the viewport is shown.
    // Guarded like every other command: on the first recording frame the
    // bubble window does not exist yet, and commanding a never-shown
    // viewport would materialise an untitled default state (the builder
    // below creates it properly in the same frame).
    if crate::win32::glass_window_exists(BUBBLE_TITLE) {
        ctx.send_viewport_cmd_to(bubble_vp(), ViewportCommand::Visible(true));
    }

    let (fill, stroke) = glass_tint(a.theme_light);
    let col = if a.theme_light {
        Color32::from_rgb(30, 30, 34)
    } else {
        Color32::from_rgb(235, 235, 238)
    };

    let u = crate::i18n::ui(&a.settings.lang);
    let empty = a.live_text.trim().is_empty();
    // The startup welcome toast reuses this bubble: bright text, no live
    // transcription (recording cancels the toast before any frame lands).
    let welcome = a.welcome_now;
    // Entrance: fade the whole card in (alpha-scaled frame + stroke).
    let (fill, stroke) = if welcome {
        let w = a.welcome_p;
        let fa = |c: Color32| {
            Color32::from_rgba_unmultiplied(
                c.r(),
                c.g(),
                c.b(),
                // Round, not truncate: welcome_p runs along a curve, and
                // the systematic 1/255 underestimate showed as a stepped
                // alpha on the card's entrance/exit.
                (c.a() as f32 * w).round() as u8,
            )
        };
        (fa(fill), fa(stroke))
    } else {
        (fill, stroke)
    };
    // Cow: the static "listening" label is borrowed, not re-allocated on
    // every recorded frame.
    let text: std::borrow::Cow<str> = if welcome {
        crate::i18n::fill(u.welcome, &[&a.user_name]).into()
    } else if empty {
        u.listening.into()
    } else {
        a.live_text.trim().to_string().into()
    };
    let mut measured: Option<f32> = None;
    // Welcome toast: measure the line up front (wrap width is known: the
    // card is W wide with 12 pt side margins) so the window is born at its
    // final size. Measuring from a drawn widget instead created a feedback
    // loop (window grows -> measure grows -> window grows) that visibly
    // inflated the card and walked the line upward.
    let mut row_w = 0.0;
    // Reserved width of the blinking caret: reserving it keeps the line
    // centred while the caret blinks (no per-blink jitter) and stops the
    // text from wrapping under it.
    let mut caret_w = 0.0;
    if welcome {
        let semibold = || {
            egui::FontId::new(17.0, egui::FontFamily::Name("Segoe UI Semibold".into()))
        };
        caret_w = ctx
            .fonts_mut(|f| {
                f.layout("▍".to_string(), semibold(), egui::Color32::WHITE, 200.0)
                    .size()
                    .x
            });
        let wrap_w = (W - 24.0 - caret_w).max(40.0);
        let gal = ctx.fonts_mut(|f| {
            f.layout(text.to_string(), semibold(), egui::Color32::WHITE, wrap_w)
        });
        let size = gal.size();
        if size.y > 0.5 {
            a.welcome_h = size.y;
        }
        row_w = size.x;
        // No MAX_H cap here: a long name + long greeting can measure
        // taller than the card, and the welcome branch has no scroll
        // area — clamping would clip the bottom lines with no way to
        // reach them. The fit_height call below still bounds the window.
        a.bubble_h = (a.welcome_h + 36.0).max(44.0);
    }
    // Anchor next to the widget window. (Built AFTER the welcome
    // measurement above: the welcome block updates a.bubble_h, and a
    // viewport built before that would be born at the stale height.)
    // Mixed point spaces (same class as the menu): the widget rect is in
    // the ROOT viewport's points while the screen bounds are in the
    // bubble's — convert before the flip/clamp math, or dragging the
    // widget onto a differently-scaled monitor mid-recording would throw
    // the bubble off by the scale factor.
    let wr0 = widget_rect(ctx);
    let k = ctx.viewport(|v| v.input.pixels_per_point).max(0.01) / ppp_of(ctx, bubble_vp());
    let wr = if (k - 1.0).abs() < 0.01 {
        wr0
    } else {
        egui::Rect::from_min_max(wr0.min * k, wr0.max * k)
    };
    let sr = screen_rect_pt(ctx, bubble_vp());
    // The welcome height may exceed MAX_H (see above); the screen-rect
    // clamp below keeps the window on-screen regardless.
    let h = if welcome {
        a.bubble_h.max(44.0)
    } else {
        a.bubble_h.clamp(44.0, MAX_H)
    };
    // Prefer above the widget; flip below when the screen edge is hit.
    let y = if wr.min.y - h - 10.0 >= sr.min.y + 8.0 {
        wr.min.y - h - 10.0
    } else {
        // Flip below; clamp to the bottom edge too when that side is
        // tight as well (widget near the bottom of the screen).
        (wr.max.y + 10.0).min((sr.max.y - h - 8.0).max(sr.min.y + 8.0))
    };
    let x = (wr.center().x - W / 2.0).clamp(sr.min.x + 8.0, (sr.max.x - W - 8.0).max(sr.min.x + 8.0));
    // Birth-space conversion (shared::to_birth_*) applies ONLY on the frame
    // that creates the window: egui-winit uses the birth window's scale there,
    // but afterwards the viewport exists and OuterPosition/InnerSize commands
    // scale with ITS own pixels_per_point — converting again would double
    // the factor under mixed DPI. The window is destroyed and recreated
    // across status/collapse cycles, so the guard is per-frame, not a
    // one-shot latch. (x, y) above are in the bubble viewport's point space
    // either way — on the creation frame ppp_of falls back to root, which is
    // exactly the birth scale.
    let exists = crate::win32::glass_window_exists(BUBBLE_TITLE);
    let builder = ViewportBuilder::default()
        .with_title(BUBBLE_TITLE)
        .with_position(if exists {
            Pos2::new(x, y)
        } else {
            to_birth_pt(ctx, Pos2::new(x, y))
        })
        .with_inner_size(if exists {
            Vec2::new(W, h)
        } else {
            to_birth_sz(ctx, Vec2::new(W, h))
        })
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false);
    crate::win32::style_glass_once(BUBBLE_TITLE, a.theme_light, 200, &mut a.bubble_styled);
    ctx.show_viewport_immediate(bubble_vp(), builder, |ui, _class| {
        // CentralPanel (not Frame) on purpose: it always covers the whole
        // viewport, so no strip of the bare window surface shows through
        // while the window is being resized to fit the text.
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, stroke))
                    .inner_margin(egui::Margin::same(12))
                    .outer_margin(crate::ui::shared::CARD_RING)
                    .corner_radius(egui::CornerRadius::same(
                        crate::ui::shared::CARD_RADIUS,
                    )),
            )
            .show(ui, |ui| {
                let c = if welcome || !empty { col } else { Color32::from_gray(150) };
                if welcome {
                    // Startup toast: centered, no scroll area. The live-text
                    // branch needs ScrollArea + stick_to_bottom, but here the
                    // feedback between stick-to-bottom and the size-to-fit
                    // measurement made the line drift upward frame after
                    // frame. Vertical centering uses the previous frame's
                    // content height (the toast is static, so the one-frame
                    // lag is invisible).
                    let avail = ui.available_height();
                    // Juicier greeting: bold 17 pt, the user's name in the
                    // system accent colour, the rest in the card text colour.
                    let (pre, suf) = match u.welcome.split_once("{}") {
                        Some((p, s)) => (p.to_string(), s.to_string()),
                        None => (text.to_string(), String::new()),
                    };
                    // Entrance fades the card in (frame alpha above); once
                    // it settles the greeting types itself out char by
                    // char (typewriter), text drawn at full opacity.
                    let pre_s = format!("{} ", pre.trim_end());
                    let total = pre_s.chars().count()
                        + a.user_name.chars().count()
                        + suf.chars().count();
                    let mut budget = (a.welcome_tp * total as f32).round() as usize;
                    let mut take = |s: &str| -> String {
                        let n = budget.min(s.chars().count());
                        budget -= n;
                        s.chars().take(n).collect()
                    };
                    let s1 = take(&pre_s);
                    let s2 = take(&a.user_name);
                    let s3 = take(&suf);
                    let mk = |col: egui::Color32, s: &str| {
                        egui::RichText::new(s)
                            .size(17.0)
                            .family(egui::FontFamily::Name("Segoe UI Semibold".into()))
                            .color(col)
                    };
                    // Centre the line: pre-measured width, no feedback.
                    // Zero item spacing so the galley width equals the
                    // drawn width (otherwise the gaps skew the centring);
                    // separators live inside the strings instead. The
                    // bubble is born at final size, so typing never
                    // resizes it.
                    let top = ((avail - a.welcome_h) / 2.0).max(0.0);
                    // Centre text AND caret together (caret_w reserved
                    // above): the line never shifts while the caret blinks.
                    let cx = ((W - 24.0 - row_w - caret_w) / 2.0).max(0.0);
                    let acc = ui.visuals().hyperlink_color;
                    // Exit: text and caret fade together with the card
                    // frame (welcome_p dips below 1 only on the way out;
                    // during entrance the text is still empty).
                    let fadec = |col: Color32| {
                        Color32::from_rgba_unmultiplied(
                            col.r(),
                            col.g(),
                            col.b(),
                            (col.a() as f32 * a.welcome_p).round() as u8,
                        )
                    };
                    let c = fadec(c);
                    let acc = fadec(acc);
                    ui.vertical(|ui| {
                        ui.add_space(top);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(cx);
                            if !s1.is_empty() {
                                ui.label(mk(c, &s1));
                            }
                            if !s2.is_empty() {
                                ui.label(mk(acc, &s2));
                            }
                            if !s3.is_empty() {
                                ui.label(mk(c, &s3));
                            }
                            // Blinking caret rides the typing front.
                            // Typing ends at 3.5 s and the caret lingers
                            // until 4.5 s (~1 s), then disappears. Blink
                            // duty is 2/3 on so it stays clearly visible.
                            let keep = a
                                .welcome_anim_t
                                .map(|t| t.elapsed().as_secs_f32() < 4.5)
                                .unwrap_or(false);
                            let on = a
                                .welcome_anim_t
                                .map(|t| (t.elapsed().as_secs_f32() % 0.9) < 0.6)
                                .unwrap_or(true);
                            if keep && on {
                                ui.label(mk(acc, "▍"));
                            }
                        });
                    });
                    // Window height = content + margins (12 top + 12 bottom
                    // + the 12 pad fit_height adds) so the centered line
                    // keeps symmetric slack.
                    measured = Some(12.0 + a.welcome_h);
                } else {
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&*text).size(15.0).color(c),
                                )
                                .wrap(),
                            );
                            measured = Some(ui.min_rect().max.y);
                        });
                }
            });
    });

    // Size-to-fit: re-measure every frame; resize only on a meaningful
    // change (hysteresis) so the surface never lags the window and leaves
    // a bare strip at the bottom.
    if let Some(bottom) = measured {
        // The welcome branch may exceed MAX_H (no scroll area there);
        // its height formula already bounds it to the measured text.
        let max_h = if welcome {
            (a.welcome_h + 36.0).max(MAX_H)
        } else {
            MAX_H
        };
        a.bubble_h = fit_height(a.bubble_h, bottom, 24.0, 44.0, max_h, 6.0);
    }
}