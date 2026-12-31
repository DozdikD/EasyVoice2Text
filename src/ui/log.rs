//! Debug console: a frameless glass window in the same style as the settings
//! menu. Monospace lines with tinted timestamps, a thin dark scrollbar and
//! stick-to-bottom scrolling so the newest line stays visible. The window is
//! a FIXED size: no edge drags, no corner grip — the layout never shifts.

use egui::{Color32, Context, Pos2, Vec2, ViewportBuilder};

use crate::app::{App, Mode};
use crate::ui::shared::{
    close_requested, glass_header, glass_tint, screen_rect_pt, to_birth_pt, to_birth_sz,
    widget_rect,
};
use crate::win32::{glass_window_exists, LOG_TITLE};

/// Viewport id of the debug console.
pub fn log_vp() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("v2t_log")
}

pub fn draw_log(a: &mut App, ctx: &Context) {
    // The console follows the root (the restore invariant everywhere
    // else: console == root visible && log_visible). Without this gate a
    // Ctrl+Shift+D landing while the root hides under an open menu —
    // the paint-while-hidden chain keeps this pass alive — would create
    // the log window beside the invisible disc: an orphan until the
    // next restore. The flag stays set; the restore paths re-show it.
    if !(a.settings.overlay_visible || a.mode() == Mode::Recording) {
        if glass_window_exists(LOG_TITLE) {
            crate::ui::shared::set_log_visible(ctx, false);
        }
        return;
    }
    let u = crate::i18n::ui(&a.settings.lang);
    // Anchored on the LEFT of the widget window on the creation frame only,
    // so dragging the header afterwards sticks.
    let wr = widget_rect(ctx);
    let mut builder = ViewportBuilder::default()
        .with_title(LOG_TITLE)
        // Fixed size: the window is not resizable and inner_size is pinned
        // on the creation frame, so the layout never shifts.
        .with_resizable(false)
        .with_decorations(false)
        // Opaque surface on purpose: the viewport clear color is global
        // transparent, so a lagging swapchain could otherwise leave a
        // transparent hole showing whatever window sat behind.
        .with_transparent(false)
        .with_always_on_top()
        .with_taskbar(false);
    if !glass_window_exists(LOG_TITLE) {
        // Birth-space conversion (shared::to_birth_*): the fresh window's
        // position/size are applied with the primary monitor's scale, not
        // the widget's — no-op on equal scales.
        builder = builder.with_inner_size(to_birth_sz(ctx, Vec2::new(a.log_w, a.log_h)));
        // Always open on the LEFT of the widget, vertically centered on it;
        // flipped to the right only when the screen edge leaves no room.
        let sr = screen_rect_pt(ctx, log_vp());
        let mut x = wr.min.x - a.log_w - 12.0;
        if x < sr.min.x + 8.0 {
            // Flipped to the right side: keep it on screen there too, a
            // widget near the right edge leaves no room either.
            x = (wr.max.x + 12.0).min(sr.max.x - a.log_w - 8.0);
        }
        builder = builder.with_position(to_birth_pt(
            ctx,
            Pos2::new(
                x.max(sr.min.x + 8.0),
                (wr.center().y - a.log_h / 2.0)
                    .min((sr.max.y - a.log_h - 8.0).max(sr.min.y + 8.0))
                    .max(sr.min.y + 8.0),
            ),
        ));
    }

    let (fill, stroke) = glass_tint(a.theme_light);
    let (ts_col, body_col) = if a.theme_light {
        (Color32::from_gray(130), Color32::from_gray(24))
    } else {
        (Color32::from_gray(130), Color32::from_gray(232))
    };

    crate::win32::style_glass_once(LOG_TITLE, a.theme_light, 230, &mut a.log_styled);

    let mut close = false;
    ctx.show_viewport_immediate(log_vp(), builder, |ui, _class| {
        if close_requested(ctx) {
            close = true;
            return;
        }
        // CentralPanel (not Frame) on purpose: it always covers the whole
        // viewport; the rounded corners cut into the transparent surface.
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, stroke))
                    // Tight top margin: the header caption sits near the
                    // window edge like a native title bar.
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 4,
                        bottom: 12,
                    })
                    .outer_margin(crate::ui::shared::CARD_RING)
                    .corner_radius(egui::CornerRadius::same(
                        crate::ui::shared::CARD_RADIUS,
                    )),
            )
            .show(ui, |ui| {
                if glass_header(ui, ctx, u.debug_win).0 {
                    close = true;
                }
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        // Render a bounded tail only: the history grows to
                        // LOG_MAX_LINES (4000) and every line is a wrapped
                        // two-label galley — laying all of them out each
                        // frame made long sessions stutter. Older lines stay
                        // in the ring; the counter above says how many.
                        const RENDER_MAX: usize = 600;
                        let hidden = a.log_hist.len().saturating_sub(RENDER_MAX);
                        if hidden > 0 {
                            ui.colored_label(
                                ui.visuals().weak_text_color(),
                                crate::i18n::fill(u.log_more, &[&hidden.to_string()]),
                            );
                        }
                        for line in a.log_hist.iter().skip(hidden) {
                            // "[timestamp] rest": tint the timestamp part.
                            let split = line.find(']');
                            match split {
                                Some(i) if line.starts_with('[') => {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            ts_col,
                                            egui::RichText::new(&line[..=i]).monospace().size(12.0),
                                        );
                                        let rest = line[i + 1..].trim_start();
                                        if !rest.is_empty() {
                                            ui.colored_label(
                                                body_col,
                                                egui::RichText::new(rest).monospace().size(12.0),
                                            );
                                        }
                                    });
                                }
                                _ => {
                                    ui.colored_label(
                                        body_col,
                                        egui::RichText::new(line).monospace().size(12.0),
                                    );
                                }
                            }
                        }
                    });
            });
    });

    if close {
        a.settings.log_visible = false;
        a.settings.save();
        // Hide the window THIS frame: the viewport was already marked used
        // by this pass, so pass-end GC leaves it on screen until the next
        // repaint (a one-frame-orphan, same class as the menu close).
        crate::ui::shared::set_log_visible(ctx, false);
        // Drop the style cache: a recreated window may reuse the same HWND
        // value, and the early-return would skip LWA_ALPHA/DWM/NCCALCSIZE.
        a.log_styled = None;
    }
}