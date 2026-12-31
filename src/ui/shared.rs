//! Shared UI helpers: viewport options/positioning, the glass palette, the
//! frameless glass header and the menu widgets.

use egui::{Color32, Context, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand};

/// Widget window inner size, logical points (the OS scales it per monitor).
pub const WIDGET_PT: f32 = 76.0;

/// Root (widget) viewport options: small, frameless, transparent, topmost.
pub fn widget_options() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(crate::win32::WIDGET_TITLE)
        .with_inner_size(Vec2::splat(WIDGET_PT))
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_visible(false)
}

/// Center the widget window on its monitor.
pub fn center_widget(ctx: &Context) {
    if let Some(cmd) = ViewportCommand::center_on_screen(ctx) {
        ctx.send_viewport_cmd(cmd);
    }
}

/// Show or hide the widget window. The tray icon stays as the restore path
/// while hidden.
pub fn set_widget_visible(ctx: &Context, on: bool) {
    // Explicit ROOT target on purpose: the menu's hide/show buttons call
    // this from INSIDE the menu's nested immediate pass, where a bare
    // send would address the pass's current viewport (the menu window)
    // and leave the disc on screen.
    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Visible(on));
}

/// Show or hide the debug console together with the widget: collapsing to
/// the tray hides both windows at once.
pub fn set_log_visible(ctx: &Context, on: bool) {
    // Only while the console window exists: a command to a never-shown
    // viewport materialises a default (untitled) viewport state, and the
    // menu's nested immediate pass emits it as a brief titleless window.
    if crate::win32::glass_window_exists(crate::win32::LOG_TITLE) {
        ctx.send_viewport_cmd_to(crate::ui::log::log_vp(), ViewportCommand::Visible(on));
    }
}

/// Show or hide the first-run hint together with the widget: it is drawn
/// from the root pass, so collapsing to the tray would otherwise leave it
/// floating on screen with no way to dismiss it.
pub fn set_hint_visible(ctx: &Context, on: bool) {
    // Same guard as set_log_visible: never materialise an untitled state
    // for a hint window that was never shown.
    if crate::win32::glass_window_exists("v2t_hint") {
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of("v2t_hint"),
            ViewportCommand::Visible(on),
        );
    }
}

/// Move the widget window so its center lands at (x, y) in screen points.
pub fn move_widget_center(ctx: &Context, x: f32, y: f32) {
    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(
        x - WIDGET_PT / 2.0,
        y - WIDGET_PT / 2.0,
    )));
}

/// Outer rect of the widget window (fallback: a small rect near the origin).
pub fn widget_rect(ctx: &Context) -> Rect {
    ctx.input(|i| i.viewport().outer_rect)
        .unwrap_or_else(|| Rect::from_center_size(egui::pos2(40.0, 40.0), egui::vec2(80.0, 80.0)))
}

/// Pixels-per-point of a viewport, with the fallback rule documented in
/// `screen_rect_pt`: a viewport that was never rendered reports 1.0 — fall
/// back to the CURRENT (root) viewport's scale, the space placements are
/// anchored to.
pub fn ppp_of(ctx: &Context, vp: egui::ViewportId) -> f32 {
    let ppp = ctx.viewport_for(vp, |v| v.input.pixels_per_point);
    let ppp = if (ppp - 1.0).abs() < f32::EPSILON {
        let cur = ctx.viewport(|v| v.input.pixels_per_point);
        if (cur - 1.0).abs() > f32::EPSILON {
            cur
        } else {
            ppp
        }
    } else {
        ppp
    };
    ppp.max(0.01)
}

/// Bounds of the whole virtual desktop (all monitors combined) in screen
/// points. Viewport coordinates are global with (0,0) at the virtual screen
/// origin, so this is the rect to clamp placements against — a single
/// monitor's `monitor_size` would misplace the bubble/hint on a second
/// monitor.
pub fn screen_rect_pt(ctx: &Context, vp: egui::ViewportId) -> Rect {
    let (vx, vy, w, h) = crate::win32::virtual_screen_px();
    // The ppp of the viewport being placed: under mixed DPI the root
    // viewport's scale would mis-size the virtual desktop in this
    // viewport's own point space (and every clamp/flip against it).
    // Caveat: `viewport_for` INSERTS a default state (ppp = 1.0) for a
    // viewport that does not exist yet — and hint/toast/bubble placements
    // run BEFORE the first show_viewport_immediate frame ever creates it.
    // On that first frame the default would divide the virtual screen by
    // 1.0 instead of the real scale, inflating every clamp by the DPI
    // factor (at 175% the edge-flip test passed almost always and the card
    // ran off-screen). Fall back to the CURRENT viewport's scale — the
    // placement is anchored to the widget, which lives on it — until the
    // target viewport reports a real one.
    let ppp = ppp_of(ctx, vp);
    // The virtual screen can start left/above the primary monitor
    // (negative SM_X/YVIRTUALSCREEN): keep that origin, not ZERO.
    Rect::from_min_size(
        Pos2::new(vx as f32 / ppp, vy as f32 / ppp),
        Vec2::new(w as f32 / ppp, h as f32 / ppp),
    )
}

/// Scale from root-viewport point space into the point space of a window
/// that does not exist yet: egui-winit applies a fresh window's builder
/// position and inner size with the BIRTH window's scale factor, and Windows
/// places CW_USEDEFAULT windows on the primary monitor — under mixed DPI that
/// scale differs from the widget's, so an unconverted value lands at the wrong
/// offset and the wrong physical size. No-op on equal scales (the common
/// single-monitor case).
fn birth_k(ctx: &Context) -> f32 {
    ctx.viewport(|v| v.input.pixels_per_point)
        .max(0.01)
        / crate::win32::primary_ppp()
}

/// Convert a point from root-viewport space into the birth window's space
/// (see birth_k).
pub fn to_birth_pt(ctx: &Context, p: Pos2) -> Pos2 {
    let k = birth_k(ctx);
    if (k - 1.0).abs() < 0.01 {
        p
    } else {
        Pos2::new(p.x * k, p.y * k)
    }
}

/// Convert an inner size from root-viewport space into the birth window's
/// space (see birth_k).
pub fn to_birth_sz(ctx: &Context, s: Vec2) -> Vec2 {
    let k = birth_k(ctx);
    if (k - 1.0).abs() < 0.01 {
        s
    } else {
        Vec2::new(s.x * k, s.y * k)
    }
}

/// Corner radius of the glass cards (menu / bubble / log / widget plate):
/// the window surface is transparent around the panel, so a rounded panel
/// shows the desktop through the cut corners. The windows use DWM square
/// corners (DWMWCP_DONOT_ROUND) so their own rounding never adds a stray
/// arc around the card.
pub const CARD_RADIUS: u8 = 16;

/// Inset of a glass card's frame inside the window. The hairline stroke uses
/// StrokeKind::Inside, so it stays fully on the surface even when the card
/// is flush to the window edge; no inset is needed (a previous 1 px inset
/// made the window's own translucent edge show as a stray outline).
///
/// The frame's total margin also grows the outer rect, which the size-to-fit
/// viewport math (min_rect / max_rect) relies on — keeping the constant here
/// documents that the zero value is deliberate.
pub const CARD_RING: egui::Margin = egui::Margin::ZERO;

/// The shared glass card palette (menu / bubble / log panels): milky or
/// smoked tint over the LWA_ALPHA-transparent window + hairline stroke.
/// Both themes use a comparable tint alpha so the see-through level
/// matches; the dark one is smoked glass.
pub fn glass_tint(light: bool) -> (Color32, Color32) {
    if light {
        (
            Color32::from_rgba_unmultiplied(248, 248, 251, 220),
            Color32::from_rgba_unmultiplied(255, 255, 255, 190),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(22, 22, 28, 200),
            Color32::from_rgba_unmultiplied(255, 255, 255, 44),
        )
    }
}

/// True when the user asked to close a frameless glass window (native
/// caption close, or Esc while THIS window has the keyboard focus — Esc in
/// another window must not close it too).
pub fn close_requested(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.viewport().close_requested()
            || (i.key_pressed(egui::Key::Escape) && i.viewport().focused.unwrap_or(false))
    })
}

/// Size-to-fit with hysteresis: given the measured content bottom (viewport
/// points) and the window frame padding, return the new window height. Only
/// changes meaningfully past `hysteresis` so the surface never lags the
/// window and leaves a bare strip.
pub fn fit_height(current: f32, bottom: f32, pad: f32, min: f32, max: f32, hysteresis: f32) -> f32 {
    let need = (bottom + pad).ceil().clamp(min, max);
    if (need - current).abs() > hysteresis {
        need
    } else {
        current
    }
}

/// Frameless glass header shared by the settings menu and the debug console:
/// painted title + ✕ button, dragging via the native move loop (StartDrag —
/// screen-space, no per-frame position feedback). Returns `(closed,
/// dragged)`: `dragged` is true on frames where a native move was issued
/// from the header — callers animating the window position use it to hand
/// the window over to the user's drag.
pub fn glass_header(ui: &mut egui::Ui, ctx: &Context, title: &str) -> (bool, bool) {
    let dark = ui.visuals().dark_mode;
    let (hrect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 34.0),
        egui::Sense::click_and_drag(),
    );
    let csz = 24.0;
    // Close button hugs the window edge, but stays INSIDE the card's
    // rounded corner: the panel clips at radius 16, so a circle centred
    // further right would have its top arc cut off by the corner (the
    // hover zone then disagreed with the visible glyph).
    let ccenter = Pos2::new(
        hrect.max.x - csz / 2.0 - 4.0,
        hrect.min.y + csz / 2.0,
    );
    let crect = Rect::from_center_size(ccenter, egui::vec2(csz, csz));
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let over_close = pointer.map(|p| crect.expand(3.0).contains(p)).unwrap_or(false);

    let p = ui.painter();
    p.text(
        Pos2::new(hrect.min.x + 2.0, hrect.min.y + 12.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(14.5),
        if dark {
            Color32::from_gray(238)
        } else {
            Color32::from_gray(28)
        },
    );
    if over_close {
        p.circle_filled(
            ccenter,
            csz / 2.0,
            if dark {
                Color32::from_rgba_unmultiplied(255, 255, 255, 30)
            } else {
                Color32::from_rgba_unmultiplied(0, 0, 0, 18)
            },
        );
    }
    p.text(
        ccenter,
        egui::Align2::CENTER_CENTER,
        "✕",
        egui::FontId::proportional(13.0),
        if dark {
            Color32::from_gray(228)
        } else {
            Color32::from_gray(45)
        },
    );

    let mut close = false;
    let mut dragged = false;
    // Native move loop (same as the widget): the system drag moves the
    // window in screen space. Re-sent every frame while pressed: the first
    // press may only focus the window (StartDrag is ignored without focus).
    if resp.is_pointer_button_down_on() {
        let primary = ctx
            .input(|i| i.pointer.button_down(egui::PointerButton::Primary));
        if primary && !over_close {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            dragged = true;
        }
    }
    // Close on the PRESS over the ✕, not on release: a native drag moves
    // the window under a stationary pointer (egui sees no motion), so the
    // release-frame over_close reads geometry that lags the moved window —
    // a drag ending near the ✕ would close it instead of just moving it.
    if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary))
        && over_close
    {
        close = true;
    }
    (close, dragged)
}

/// Engraved glass groove: a dark hairline with a bright line under it.
pub fn glass_separator(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 7.0), egui::Sense::hover());
    let y = (rect.min.y + rect.max.y) / 2.0;
    let dark = ui.visuals().dark_mode;
    let p = ui.painter();
    let (xa, xb) = (rect.min.x, rect.max.x);
    p.line_segment(
        [Pos2::new(xa, y - 0.5), Pos2::new(xb, y - 0.5)],
        egui::Stroke::new(1.0, if dark {
            Color32::from_rgba_unmultiplied(0, 0, 0, 90)
        } else {
            Color32::from_rgba_unmultiplied(120, 130, 145, 70)
        }),
    );
    p.line_segment(
        [Pos2::new(xa, y + 0.5), Pos2::new(xb, y + 0.5)],
        egui::Stroke::new(1.0, if dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 34)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 210)
        }),
    );
}

/// Section caption: Fluent-style small uppercase label in weak color.
pub fn menu_section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(title.to_uppercase())
            .size(11.0)
            .strong()
            .color(ui.visuals().weak_text_color()),
    );
    ui.add_space(6.0);
}

/// Full-width glass button (34 px, Fluent control height).
pub fn menu_button(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add_sized(
        egui::vec2(ui.available_width(), 34.0),
        egui::Button::new(label),
    )
    .clicked()
}