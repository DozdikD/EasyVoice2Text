//! The floating mic widget: a minimal mic glyph with a soft radial halo
//! painted into the (transparent) central panel of the root window, themed
//! for light and dark. Recording wraps it in a red level-reactive ring,
//! hotkey capture in an amber one. Left click toggles dictation, drag moves
//! the window, right click opens the settings menu.

use egui::epaint::{Mesh, Vertex};
use egui::{Color32, Context, Pos2, Rect, Shape, ViewportCommand};

use crate::app::{toggle_recording, App, Mode};
use crate::ui::shared::{
    screen_rect_pt, set_log_visible, set_widget_visible, to_birth_pt, to_birth_sz, widget_rect,
    WIDGET_PT,
};

/// Persist the widget's resting spot (virtual top-left of the full-size
/// disc, so the saved position survives collapses and drives the
/// spawn/collapse geometry).
fn persist_widget_pos(ctx: &Context, a: &mut App) {
    if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
        a.settings.overlay_x = Some((r.center().x - WIDGET_PT / 2.0).round() as i32);
        a.settings.overlay_y = Some((r.center().y - WIDGET_PT / 2.0).round() as i32);
        // The point space this spot was measured in: the first-frame restore
        // converts through physical pixels when the widget lands on a
        // monitor with a different scale (mixed-DPI setups).
        a.settings.overlay_ppp = Some(ctx.viewport(|v| v.input.pixels_per_point).max(0.01));
        a.settings.save();
    }
}

/// Theme-matched widget colors: glyph foreground, halo glow, recording ring
/// and hotkey-capture ring.
struct Palette {
    fg: [u8; 3],
    glow: [u8; 3],
    rec: [u8; 3],
    capture: [u8; 3],
}

fn palette(light: bool) -> Palette {
    if light {
        Palette {
            fg: [18, 18, 20],
            glow: [96, 104, 122],
            rec: [206, 62, 62],
            capture: [214, 132, 26],
        }
    } else {
        Palette {
            fg: [238, 238, 242],
            glow: [198, 208, 232],
            rec: [226, 88, 88],
            capture: [255, 205, 95],
        }
    }
}

/// Premultiplied sRGBA (the mesh vertex format egui expects).
fn premul(rgb: [u8; 3], a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    // from_rgba_unmultiplied would premultiply AGAIN (rgb·a²): the rgb is
    // already scaled by a here, so take the premultiplied constructor.
    Color32::from_rgba_premultiplied(
        (rgb[0] as f32 * a) as u8,
        (rgb[1] as f32 * a) as u8,
        (rgb[2] as f32 * a) as u8,
        (a * 255.0) as u8,
    )
}

/// Smooth radial glow as a triangle fan: four vertex rings with a quadratic
/// alpha falloff, so the GPU interpolates the gradient without the banding
/// concentric discs would show.
fn halo_mesh(center: Pos2, radius: f32, glow: [u8; 3], al_max: f32) -> Mesh {
    const SEGS: usize = 48;
    // Ring radii (fraction of `radius`) and alphas (quadratic falloff).
    const RADII: [f32; 4] = [0.0, 0.40, 0.72, 1.0];
    const FALLOFF: [f32; 4] = [1.0, 0.45, 0.13, 0.0];
    let mut mesh = Mesh {
        texture_id: egui::TextureId::default(),
        ..Default::default()
    };
    for ring in 0..RADII.len() {
        let col = premul(glow, al_max * FALLOFF[ring]);
        let rr = radius * RADII[ring];
        if ring == 0 {
            mesh.vertices.push(Vertex {
                pos: center,
                color: col,
                uv: Pos2::ZERO,
            });
            continue;
        }
        for i in 0..SEGS {
            let ang = std::f32::consts::TAU * i as f32 / SEGS as f32;
            mesh.vertices.push(Vertex {
                pos: center + egui::vec2(ang.cos(), ang.sin()) * rr,
                color: col,
                uv: Pos2::ZERO,
            });
        }
    }
    // Index the rings: center fan first, then quad strips between neighbours.
    let base = [0usize, 1, 1 + SEGS, 1 + 2 * SEGS];
    for k in 0..3 {
        let (b0, b1) = (base[k], base[k + 1]);
        for i in 0..SEGS {
            let n = (i + 1) % SEGS;
            if k == 0 {
                mesh.indices
                    .extend([0, (b1 + i) as u32, (b1 + n) as u32]);
            } else {
                mesh.indices.extend([
                    (b0 + i) as u32,
                    (b0 + n) as u32,
                    (b1 + n) as u32,
                ]);
                mesh.indices
                    .extend([(b0 + i) as u32, (b1 + n) as u32, (b1 + i) as u32]);
            }
        }
    }
    mesh
}

/// The resting top-left of the widget window in screen points: the saved
/// drag position. None before the first drag — callers then fall back to
/// the live window rect. Using the saved spot (instead of the live rect)
/// keeps the spawn/collapse geometry correct even when an animation is
/// interrupted mid-slide.
///
/// Mixed DPI: the saved spot lives in the point space of the monitor where
/// it was dragged (`overlay_ppp` records that scale). Convert through
/// physical pixels into the CURRENT root's space — the same conversion the
/// startup placement does in app.rs — or the spawn/collapse/grab anchors
/// land at the wrong offset when the widget's monitor scale changed.
fn rest_pos(a: &App, ctx: &Context) -> Option<egui::Pos2> {
    let (Some(x), Some(y)) = (a.settings.overlay_x, a.settings.overlay_y) else {
        return None;
    };
    let mut cx = x as f32;
    let mut cy = y as f32;
    if let Some(saved_ppp) = a.settings.overlay_ppp {
        let now_ppp = ctx.viewport(|v| v.input.pixels_per_point).max(0.01);
        if (saved_ppp - now_ppp).abs() > 0.01 {
            let k = saved_ppp / now_ppp;
            cx *= k;
            cy *= k;
        }
    }
    Some(egui::pos2(cx, cy))
}

pub fn draw_widget(a: &mut App, ctx: &Context, ui: &mut egui::Ui) {
    let available = ui.available_size();
    let (response, painter) = ui.allocate_painter(available, egui::Sense::click_and_drag());

    let center = response.rect.center();
    let radius = (available.x.min(available.y) / 2.0) - 3.0;
    let p = palette(a.theme_light);
    // Spawn animation: ~700 ms after (re)show (0.12 s fade-in lead +
    // the 0.6 s slide). Fade uses smoothstep (no velocity kick at either
    // end); scale is a slow-in smoothstep plus a soft sin² bounce at the
    // end, starting clearly small, so the widget visibly unfolds. (The
    // formula below is the truth — an earlier ease-out-back front-loaded
    // the pop into the first frames and read as an instant appearance.)
    // A primary grab during the animation wins: stop moving the window —
    // and put it back on its resting spot first, or the (persisted) drop
    // position keeps the mid-slide offset. A right-click only opens the
    // menu and must not cancel the slide-in.
    let grab = a.spawn_at.is_some()
        && ctx.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
    if grab {
        // A press on the very first spawn frame can arrive before the base
        // is captured (the capture below runs later in this same pass):
        // fall back to the persisted resting spot, or — before the first
        // drag ever persisted one — to the window's CURRENT position, so
        // the grab always snaps somewhere coherent instead of cancelling
        // the slide mid-way and freezing the widget 30 pt low for good
        // (the next cycles would then capture the offset spot as their
        // base and drift further each time).
        let base = a
            .spawn_base
            .or_else(|| rest_pos(a, ctx))
            .or_else(|| ctx.input(|i| i.viewport().outer_rect).map(|r| r.min));
        if let Some(base) = base {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(base));
            // The snap to the resting spot would read as window travel and
            // swallow the grab's release-click (and slide the window out
            // from under the pointer): hand the gesture the resting spot as
            // its origin and start it clean — exactly like the arm block in
            // the interaction section — so the snap delta is zero and a
            // real drag afterwards is still detected from here.
            a.drag_prev = Some(base);
            a.drag_start = Some(base);
            a.drag_moved = false;
            a.drag_collapse = false;
            a.menu_absorb = false;
            // Tell the interaction section below to leave the handoff
            // alone on this frame: the pre-snap outer_rect would
            // overwrite drag_prev/drag_start and the snap itself would
            // read as travel (see drag_snap's doc comment).
            a.drag_snap = true;
        }
        a.spawn_at = None;
        a.spawn_base = None;
    }
    let (fade, pop) = match a.spawn_at {
        Some(t0) => {
            // Lead offset: the window becomes visible ~120 ms after the
            // hotkey/tray click, so the curve must stay at zero until then,
            // otherwise most of the pop is over before the first frame.
            let k = ((t0.elapsed().as_secs_f32() - 0.12) / 0.6).clamp(0.0, 1.0);
            // Slide-in: while the spawn runs, the window itself eases up
            // from 30 pt below its resting spot. The base is either handed
            // over by the collapse animation (the spot it started from) or
            // captured once after spawn_arm frames, so the placement command
            // (first frame) has already landed and the slide starts from the
            // real spot.
            if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                if a.spawn_base.is_none() {
                    match rest_pos(a, ctx) {
                        Some(p) => a.spawn_base = Some(p),
                        None => {
                            if a.spawn_arm > 0 {
                                a.spawn_arm -= 1;
                            } else {
                                a.spawn_base = Some(outer.min);
                            }
                        }
                    }
                }
                if let Some(base) = a.spawn_base {
                    let e = k * k * (3.0 - 2.0 * k); // smoothstep, same as fade
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(
                        base.x,
                        base.y + 30.0 * (1.0 - e),
                    )));
                }
            }
            if k >= 1.0 {
                a.spawn_at = None;
                a.spawn_base = None;
                (1.0, 1.0)
            } else {
                let s = k * k * (3.0 - 2.0 * k); // smoothstep fade
                // Slow-in scale plus a soft bounce at the end. Ease-out-back
                // front-loaded the pop into the first frames, which read as
                // an instant appearance.
                let over = ((k - 0.75) / 0.25).clamp(0.0, 1.0);
                let bump = (over * std::f32::consts::PI).sin();
                // sin^2 envelope: zero slope at both ends of the bump, so the
                // scale curve stays C1-continuous into and out of the bounce.
                (s, s * (1.0 + 0.07 * bump * bump))
            }
        }
        // Collapse-to-tray animation: mirror of the spawn but faster (~350 ms,
        // no lead) and reversed — the disc shrinks and fades while the window
        // slides back down 30 pt; on the last frame the window hides.
        None => match a.collapse_at {
            Some(t0) => {
                let k = (t0.elapsed().as_secs_f32() / 0.35).clamp(0.0, 1.0);
                let s = k * k * (3.0 - 2.0 * k); // smoothstep, same as the fade
                if a.collapse_base.is_none() {
                    match rest_pos(a, ctx) {
                        Some(p) => a.collapse_base = Some(p),
                        None => {
                            if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                                a.collapse_base = Some(outer.min);
                            }
                        }
                    }
                }
                if let Some(base) = a.collapse_base {
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(
                        base.x,
                        base.y + 30.0 * s,
                    )));
                }
                if k >= 1.0 {
                    // Hand the resting spot to the next spawn: the window
                    // hides 30 pt lower, and the spawn then eases up from
                    // exactly that hidden spot to the true resting one — no
                    // end-of-animation jump, no per-cycle drift. Prefer the
                    // PERSISTED spot over collapse_base: a drag that started
                    // before the collapse armed (drag_collapse=false) moves
                    // the window past the captured base and persists a new
                    // spot on release — handing the stale base would snap
                    // the next spawn back to the pre-drag point. With no
                    // drag the two agree (collapse_base was captured FROM
                    // rest_pos). A drag STILL running at completion leaves
                    // spawn_base unset: its release persists the spot —
                    // possibly deferred until a re-show frame, since this
                    // frame hides the root — and the spawn capture path
                    // reads the persisted settings either way.
                    let base = if a.drag_prev.is_some() {
                        None
                    } else {
                        rest_pos(a, ctx).or(a.collapse_base)
                    };
                    if let Some(base) = base {
                        a.spawn_base = Some(base);
                    }
                    a.collapse_at = None;
                    a.collapse_base = None;
                    set_widget_visible(ctx, false);
                    // Tray-collapse: hiding the root stops eframe's passes,
                    // so close the menu window here or it stays orphaned.
                    // (The collapse paths reset menu_open up front, so the
                    // menu never comes back with the widget — EXCEPT a
                    // right-click landing mid-slide re-arms it after that
                    // reset; clear the flags here too, the contract holds.)
                    a.menu_open = false;
                    a.menu_at = None;
                    a.menu_ready = false;
                    crate::ui::menu::set_menu_visible(ctx, false);
                    // Same orphan class: the update toast would stay
                    // floating where the hidden widget was.
                    if crate::win32::glass_window_exists("v2t_upd") {
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::from_hash_of("v2t_upd"),
                            ViewportCommand::Visible(false),
                        );
                    }
                    // And the welcome bubble: a collapse during the
                    // welcome (0.8–7.3 s) would otherwise freeze it on
                    // screen until the next restore.
                    crate::ui::bubble::set_bubble_visible(ctx, false);
                    // Same class again: the first-run hint (up to ~5 s
                    // after the welcome) would stay orphaned on screen
                    // while the widget sits in the tray. The restore
                    // gates (`!hint_done`) still bring it back — this
                    // only hides it for the hidden-root duration.
                    crate::ui::shared::set_hint_visible(ctx, false);
                    (0.0, 0.0)
                } else {
                    // pop = 1 - s keeps sc = 0.35 + 0.65 * pop inside the
                    // same 1.0 -> 0.35 range the spawn scale uses.
                    (1.0 - s, 1.0 - s)
                }
            }
            None => (1.0, 1.0),
        },
    };
    let sc = 0.35 + 0.65 * pop;
    let radius = radius * sc;
    // Frame time first: the smooths below are dt-based so their speed does
    // not depend on the repaint cadence (16 ms while animating, 66 ms pulse).
    let now = std::time::Instant::now();
    let dt = now.saturating_duration_since(a.frame_at).as_secs_f32().min(0.1);
    a.frame_at = now;
    // The recording ring fades in/out over ~200 ms instead of popping.
    let rec_target = if a.mode() == Mode::Recording { 1.0 } else { 0.0 };
    a.rec_fade += (rec_target - a.rec_fade) * (1.0 - (-dt * 8.0).exp());
    if (a.rec_fade - rec_target).abs() < 0.005 {
        a.rec_fade = rec_target;
    }
    // Smoothed mic level: organic ring width and disc breathing instead of
    // per-frame jitter.
    a.lvl_smooth += (a.level - a.lvl_smooth) * (1.0 - (-dt * 16.0).exp());
    // Sonar phase advances with the voice level: louder speech races the
    // waves outward, pauses let them creep. Wrapped to 1.0: the phase is
    // periodic (the rings add i/4 and take % 1.0 anyway), and an unwrapped
    // f32 accumulator loses precision after a day of uptime — the ring
    // increments per frame would fall under the float's eps and the
    // sonar would visibly quantize/judder.
    a.ripple_ph = (a.ripple_ph + dt * (0.45 + 1.30 * a.lvl_smooth)) % 1.0;
    let c32 = |rgb: [u8; 3], alpha: f32| premul(rgb, alpha * fade);
    // Shared breathing phase for the recording animation (ring alpha, disc
    // rim glow), so all recording cues pulse in sync. The frame counter is
    // wrapped before the float cast: past 2^24 frames the cast loses phase
    // precision (the argument is periodic, so the wrap is invisible).
    let breath = 0.5 + 0.5 * (((a.pulse % 31416) as f32) * 0.2).sin();
    let recording = a.mode() == Mode::Recording;
    // The disc breathes slightly with the voice while recording.
    let disc_r = radius * 0.60 * (if recording { 1.0 + 0.05 * a.lvl_smooth } else { 1.0 });

    // Rounded-square tile (the widget's plate): fills the window like a menu
    // card, themed per surface, with a hairline rim; the glyph floats on top
    // and a faint halo glows behind for depth.
    {
        let hovered = response.hovered();
        let (plate, rim) = if a.theme_light {
            (
                Color32::from_rgba_unmultiplied(252, 252, 255, 162),
                Color32::from_rgba_unmultiplied(255, 255, 255, 210),
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(46, 50, 64, 162),
                Color32::from_rgba_unmultiplied(255, 255, 255, 30),
            )
        };
        let pa = (plate.a() as f32 * if hovered { 1.07 } else { 1.0 }).min(255.0) as u8;
        // The plate and rim join the spawn/collapse fade: without it the
        // opaque tile pops in / cuts out while only the glyph faded.
        let plate = Color32::from_rgba_unmultiplied(
            plate.r(),
            plate.g(),
            plate.b(),
            (pa as f32 * fade).round() as u8,
        );
        let rim = Color32::from_rgba_unmultiplied(
            rim.r(),
            rim.g(),
            rim.b(),
            (rim.a() as f32 * fade).round() as u8,
        );
        let halo_al = (if a.theme_light { 0.12 } else { 0.22 })
            + if recording { 0.15 * a.lvl_smooth } else { 0.0 };
        // Fades to zero inside the window bounds (76pt, radius*1.0 < 38) so
        // the glow never clips against the window edge as a faint square.
        painter.add(Shape::Mesh(std::sync::Arc::new(halo_mesh(
            center,
            radius,
            p.glow,
            halo_al * fade,
        ))));
        let tile = Rect::from_center_size(center, response.rect.size() * sc).shrink(1.5);
        let cr = egui::CornerRadius::same(crate::ui::shared::CARD_RADIUS);
        painter.rect_filled(tile, cr, plate);
        painter.rect_stroke(tile, cr, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);
        // Clearly visible round face for the mic glyph inside the tile: a
        // bright disc in light theme, a lifted slate circle in dark.
        let (disc, mut disc_rim) = if a.theme_light {
            (
                Color32::from_rgba_unmultiplied(255, 255, 255, 235),
                Color32::from_rgba_unmultiplied(206, 210, 222, 170),
            )
        } else {
            (
                Color32::from_rgba_unmultiplied(74, 80, 102, 235),
                Color32::from_rgba_unmultiplied(255, 255, 255, 36),
            )
        };
        // While recording (and fading out) the disc rim breathes with the
        // ring colour, tying the whole widget into one pulse.
        if a.rec_fade > 0.02 {
            disc_rim = c32(p.rec, (0.45 + 0.45 * breath) * a.rec_fade);
        }
        painter.circle_filled(center, disc_r, disc);
        painter.circle_stroke(center, disc_r, egui::Stroke::new(1.0, disc_rim));
    }

    // Accent ring: red while recording (width follows the mic level, alpha
    // pulses), amber while binding a hotkey.
    if a.mode() != Mode::Idle || a.rec_fade > 0.02 {
        let (rgb, al) = if a.mode() == Mode::Capture {
            (p.capture, 1.0)
        } else {
            (p.rec, (0.55 + 0.45 * breath) * a.rec_fade)
        };
        let rr = disc_r;
        let lw = 2.0 + a.lvl_smooth.clamp(0.0, 1.0) * 5.0;
        painter.circle_stroke(center, rr, egui::Stroke::new(lw, c32(rgb, al)));
        if a.rec_fade > 0.02 {
            // Sonar ripples: four phase-offset rings expanding outward with
            // ease-out deceleration, thinning and fading as they travel; each
            // ripple gets a soft glow pass under a crisp one. Light theme:
            // vivid red pops on the milky tile; dark theme: pale rose glows
            // on the slate disc.
            let ripple = if a.theme_light {
                [224, 74, 74]
            } else {
                [255, 186, 186]
            };
            for i in 0..4u32 {
                let ph = (a.ripple_ph + i as f32 / 4.0) % 1.0;
                let e = 1.0 - (1.0 - ph) * (1.0 - ph); // ease-out expansion
                let fade = (1.0 - e) * (1.0 - e) * a.rec_fade;
                // Travel from just outside the ring to the widget window
                // edge (radius + margin), where the wave fades out.
                let wr = rr + 1.0 + e * (radius + 3.0 - rr);
                let lw = 2.4 - 1.5 * e; // thinner as the wave travels
                painter.circle_stroke(
                    center,
                    wr,
                    egui::Stroke::new(lw + 2.5, c32(ripple, 0.30 * fade)),
                );
                painter.circle_stroke(
                    center,
                    wr,
                    egui::Stroke::new(lw, c32(ripple, 0.90 * fade)),
                );
            }
        }
    }

    // Mic glyph: capsule + U-cradle + stem + base, clean rounded strokes.
    {
        let bw = radius * 0.30;
        let bh = radius * 0.50;
        let top = center.y - bh * 0.72;
        let capsule = Rect::from_min_max(
            Pos2::new(center.x - bw / 2.0, top),
            Pos2::new(center.x + bw / 2.0, top + bh),
        );
        painter.rect_filled(
            capsule,
            egui::CornerRadius::same((bw * 0.5) as u8),
            c32(p.fg, 1.0),
        );
        // U-cradle: partial arc approximated by a polyline (24 segments read
        // as smooth at this width).
        let cr = bh * 0.42;
        let cc = Pos2::new(center.x, top + bh - cr * 0.15);
        let mut pts = Vec::with_capacity(25);
        for i in 0..=24u32 {
            let ang = (20.0 + 140.0 * i as f32 / 24.0).to_radians();
            pts.push(cc + egui::vec2(cr * ang.cos(), cr * ang.sin()));
        }
        painter.add(egui::epaint::PathShape::line(
            pts,
            egui::Stroke::new(2.0, c32(p.fg, 1.0)),
        ));
        let stem_top = cc.y + cr * 0.95;
        painter.line_segment(
            [
                Pos2::new(center.x, stem_top),
                Pos2::new(center.x, stem_top + radius * 0.13),
            ],
            egui::Stroke::new(2.0, c32(p.fg, 1.0)),
        );
        painter.line_segment(
            [
                Pos2::new(center.x - radius * 0.18, stem_top + radius * 0.13),
                Pos2::new(center.x + radius * 0.18, stem_top + radius * 0.13),
            ],
            egui::Stroke::new(2.0, c32(p.fg, 1.0)),
        );
    }

    // Capture preview text under the glyph. It stays visible for a moment
    // after a successful capture (the mode is already back to Idle), so the
    // user sees what was bound.
    let preview_live = a.mode() == Mode::Capture
        || a.preview_until.is_some_and(|t| std::time::Instant::now() < t);
    if preview_live {
        let label = if a.capture_preview.is_empty() {
            crate::i18n::ui(&a.settings.lang).press_key
        } else {
            a.capture_preview.as_str()
        };
        painter.text(
            Pos2::new(center.x, center.y + radius * 0.80),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(10.0),
            c32(p.fg, 1.0),
        );
    }

    // ---- interaction ----
    // Deferred drop persistence from a previous frame's release: by now
    // the outer_rect has caught up with the real window position, so the
    // saved spot matches the actual drop point (persisting on the release
    // frame itself would save a spot one frame short).
    if a.drag_persist {
        persist_widget_pos(ctx, a);
        a.drag_persist = false;
    }
    if response.is_pointer_button_down_on() {
        // Any press starts a fresh gesture: a stale drag flag from the
        // previous one must not swallow this click (right-click menu).
        // Re-arm on the press EDGE of ANY button, not on
        // drag_prev.is_none(): a release frame can be skipped entirely
        // (root hidden mid-gesture — collapse hid the window while the
        // button was still down), so drag_prev stays stale and the old
        // gesture's flags would poison the new one (dead drag detection,
        // a swallowed click). The secondary button counts too: a right
        // click as the FIRST frame after such a restore must still open
        // the menu (drag_moved would otherwise suppress it).
        let press_edge = ctx.input(|i| {
            i.pointer.button_pressed(egui::PointerButton::Primary)
                || i.pointer.button_pressed(egui::PointerButton::Secondary)
        }) || a.drag_prev.is_none();
        if press_edge {
            a.drag_moved = false;
            a.menu_absorb = false;
        }
        // Only the primary button drags the window (and closes the menu);
        // a right-click StartDrag would swallow `secondary_clicked`.
        let primary = ctx.input(|i| {
            i.pointer.button_down(egui::PointerButton::Primary)
        });
        if primary {
            if a.menu_open {
                a.menu_open = false;
                // Orphan guard: draw_menu's settle frame (the only
                // consumer of menu_at/menu_ready) is gated by menu_open —
                // leaving them set would keep the repaint gate pinned at
                // 60 fps forever after a press-dismiss. The right-click
                // toggle and the collapse-completion path clear these
                // too.
                a.menu_at = None;
                a.menu_ready = false;
                // Hide the menu window THIS frame (the project standard
                // for every close path): draw_menu is gated by menu_open
                // and runs no further, so leaving it up would orphan the
                // window until the next-frame GC. Drop the style cache
                // with it — a recreated window may reuse the same HWND.
                crate::ui::menu::set_menu_visible(ctx, false);
                a.menu_styled = None;
                // This press dismisses the menu; the matching release-click
                // must not also toggle a recording (menu_absorb below).
                a.menu_absorb = true;
            }
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            // OS drag moves the window under a stationary pointer, so egui's
            // dragged() never fires: watch the window rect for movement
            // instead. The first held frame arms the watch; any real
            // movement marks the release as a drag.
            if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
                // The grab block's snap handoff armed this gesture at the
                // resting spot; the pre-snap rect would poison the origin
                // and read the snap as travel. Skip the frame, consume the
                // one-shot.
                if a.drag_snap {
                    a.drag_snap = false;
                } else {
                    // First held frame: remember the gesture origin — the
                    // per-frame threshold below misses SLOW drags (every
                    // step under it), and the release compares the TOTAL
                    // travel against this origin instead.
                    if press_edge {
                        a.drag_start = Some(r.min);
                        // A gesture that begins while the collapse slide
                        // runs travels with the ANIMATION, not the user:
                        // remember it so the release does not persist the
                        // mid-slide spot.
                        a.drag_collapse = a.collapse_at.is_some();
                    }
                    // Any real movement marks the release as a drag. A
                    // gesture that began during the collapse slide is
                    // exempt: the ANIMATION moves the window ~2 pt/frame
                    // there, which would otherwise swallow a plain click
                    // on the disc.
                    if let Some(prev) = a.drag_prev
                        && !a.drag_collapse
                        // 1.5 pt: at 175% DPI one physical px of DWM jitter
                        // is ~0.57 pt, so a 0.5 threshold flagged plain
                        // clicks as drags. Real drags move several pt per
                        // frame.
                        && (r.min - prev).length() > 1.5
                    {
                        a.drag_moved = true;
                    }
                    a.drag_prev = Some(r.min);
                }
            }
        }
    } else {
        // Release frame: a slow drag slipped past the per-frame 1.5 pt
        // jitter threshold — judge the TOTAL window travel since the
        // press. A stationary press stays a click; anything that
        // travelled (the OS drag moved the widget under the pointer) is
        // a drag: persist the drop spot and suppress the release-click
        // toggle below.
        if let (Some(start), Some(r)) =
            (a.drag_start, ctx.input(|i| i.viewport().outer_rect))
            && !a.drag_collapse
            && (r.min - start).length() > 1.5
        {
            a.drag_moved = true;
        }
        if a.drag_moved && !a.drag_collapse {
            a.drag_persist = true;
        }
    }
    if a.drag_prev.is_some() && !response.is_pointer_button_down_on() {
        a.drag_prev = None;
        a.drag_start = None;
        a.drag_collapse = false;
        a.drag_snap = false;
    }
    // The release-click must be judged BEFORE the drag flags reset: egui's
    // dragged() only fires on egui-side pointer motion, which an OS StartDrag
    // swallows, so a slow OS drag reaches the release frame with every flag
    // still false — the total-travel check above is the only signal that this
    // was a drag, and the click/toggle suppression must see it in time.
    let clicked = response.clicked();
    let secondary = response.secondary_clicked();
    if response.dragged() {
        a.drag_moved = true;
    }
    if response.drag_stopped() {
        // Persist wherever the user dropped the widget.
        persist_widget_pos(ctx, a);
    }
    // An absorbed click belongs to the open menu (it closes the menu
    // instead of toggling the recording): keep the flag so the hint
    // below does not count it as "looking at the hint" either.
    // Consumed ONLY on the release frame (where `clicked` fires): the
    // press frame that SET the flag must not eat it — an ungated take
    // runs every frame and would swallow the flag before the release.
    let absorbed = clicked && std::mem::take(&mut a.menu_absorb);
    if clicked && !a.drag_moved && !absorbed {
        toggle_recording();
    }
    // Like the left click: a drag that moved the window must not count as
    // a menu toggle.
    if secondary && !a.drag_moved {
        a.menu_open = !a.menu_open;
        if a.menu_open {
            // Re-scan models/ so a pack dropped while the app runs shows up.
            crate::asr::refresh_packs();
            a.menu_at = Some(std::time::Instant::now());
            a.menu_ready = false;
        } else {
            // Closing via this toggle must clear the slide deadline too
            // (every other close path does): a stale `menu_at` would keep
            // the animating gate at 16 ms forever — the app never falls
            // back to the 1 s idle poll.
            a.menu_at = None;
            a.menu_ready = false;
            // Same same-frame close as every other path: draw_menu is
            // gated by menu_open and runs no further this pass.
            crate::ui::menu::set_menu_visible(ctx, false);
            a.menu_styled = None;
        }
        // Idle widget renders no frames; without a repaint the menu
        // viewport would never appear.
        ctx.request_repaint();
    }
    // A widget gesture dismisses the hint for this run. A drag that moved
    // the window keeps it: dragging the disc is not "looking at the
    // hint", and the hint should survive until a real click or the 5 s
    // timeout. The secondary gate mirrors the menu toggle above: a right
    // DRAG is not a gesture at the hint either.
    // The hint_at gate: a click BEFORE the hint ever became eligible
    // (the welcome window suppresses it for the first 7.3 s) must not
    // burn it — there was nothing on screen to acknowledge, and the 5 s
    // budget has not started. Without this a typical first click on the
    // disc lost the hint for the whole session.
    if a.hint_at.is_some()
        && !a.hint_done
        && ((clicked && !a.drag_moved && !absorbed) || (secondary && !a.drag_moved))
    {
        a.hint_done = true;
        crate::ui::shared::set_hint_visible(ctx, false);
    }
    // The release frame's decisions above needed drag_moved; clear it now
    // that the pointer is up. Without this a stale flag survives into
    // every later frame, and the else-branch above re-arms drag_persist
    // each frame — a full ini rewrite per frame for the rest of the run.
    // menu_absorb goes the same way: the release frame above already
    // consumed it (line ~593); surviving a gesture it would only swallow
    // a later click when the release frame was skipped.
    if !response.is_pointer_button_down_on() {
        a.drag_moved = false;
        a.menu_absorb = false;
    }
}

/// Hide the update-toast window from OUTSIDE its own pass: the hide_mic
/// path hides the root without another ui frame, and the toast's expiry
/// check (which hides it) never runs while the root is hidden. Callers
/// guard with glass_window_exists.
pub fn hide_update_toast(ctx: &Context) {
    ctx.send_viewport_cmd_to(
        egui::ViewportId::from_hash_of("v2t_upd"),
        ViewportCommand::Visible(false),
    );
}

/// Gesture hint: a small glass tooltip beside the widget explaining the
/// gestures. Shown at every launch (after the welcome toast), dismissed by
/// the first widget click or after 5 s.
pub fn draw_hint(a: &mut App, ctx: &Context) {
    // Root hidden (tray, or a launch with overlay_visible=false): the
    // tooltip must not float beside an invisible disc — the same orphan
    // class bubble.rs gates against. Freezing here also freezes the
    // 5 s budget: without this gate the hidden root's ~1 s poll frames
    // keep the timer running and a tray period longer than 5 s burns
    // the hint before it is ever seen (the restore gates then skip a
    // hint_done window).
    if !(a.settings.overlay_visible || a.mode() == Mode::Recording) {
        if crate::win32::glass_window_exists("v2t_hint") {
            crate::ui::shared::set_hint_visible(ctx, false);
        }
        if a.hint_at.is_some() {
            a.hint_at = Some(std::time::Instant::now());
        }
        return;
    }
    // The status window owns the screen while an update runs: the hint
    // must not float beside the hidden disc over it. The status window
    // keeps the root pass alive, so without this gate the hint
    // resurrects until its 5 s timeout (same orphan class as the
    // toast/bubble guards).
    if a.upd_status.is_some() {
        if crate::win32::glass_window_exists("v2t_hint") {
            crate::ui::shared::set_hint_visible(ctx, false);
        }
        // Same budget freeze as the hidden-root gate above: the status
        // window keeps the root pass alive, so without the re-arm a
        // long update would burn the 5 s of hint time and the restore
        // below would flash a window that is already expired.
        if a.hint_at.is_some() {
            a.hint_at = Some(std::time::Instant::now());
        }
        return;
    }
    if a.hint_done || a.welcome_at.is_some() {
        // The restore paths re-command the hint visible unconditionally
        // (set_hint_visible(true)): hide it again here while the window
        // exists, or a dismissed/timed-out hint resurrects with its stale
        // content and nobody ever hides it again (same orphan class as
        // the toast/bubble guards).
        if crate::win32::glass_window_exists("v2t_hint") {
            crate::ui::shared::set_hint_visible(ctx, false);
        }
        return;
    }
    if !a.settings.hint_enabled {
        // Toggle switched off while the tooltip was up: hide the window.
        if crate::win32::glass_window_exists("v2t_hint") {
            crate::ui::shared::set_hint_visible(ctx, false);
        }
        return;
    }
    let t0 = *a.hint_at.get_or_insert_with(std::time::Instant::now);
    if t0.elapsed().as_secs_f32() > 5.0 {
        a.hint_done = true;
        crate::ui::shared::set_hint_visible(ctx, false);
        return;
    }
    let wr = widget_rect(ctx);
    // Whole-virtual-desktop rect in points (multi-monitor safe: a single
    // monitor's size would misplace the hint on a second screen).
    let screen = screen_rect_pt(ctx, egui::ViewportId::from_hash_of("v2t_hint"));
    // Size the tooltip to its content: the fixed 200 pt width clipped the
    // longer EN/RU voice strings ("Speak — it records itself · ...").
    let hint = {
        let u = crate::i18n::ui(&a.settings.lang);
        if a.settings.voice_mode {
            u.gesture_hint_voice
        } else {
            u.gesture_hint
        }
    };
    let (w, h) = ((hint.chars().count() as f32 * 6.5 + 28.0).clamp(200.0, 460.0), 34.0);
    let x = if wr.max.x + 8.0 + w <= screen.max.x {
        wr.max.x + 8.0
    } else {
        (wr.min.x - 8.0 - w).max(screen.min.x + 4.0)
    };
    let y = (wr.center().y - h / 2.0).clamp(screen.min.y + 4.0, screen.max.y - h - 4.0);
    let mut builder = egui::ViewportBuilder::default()
        .with_title("v2t_hint")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        // Birth-space conversion (shared::to_birth_*): the fresh window's
        // position/size are applied with the primary monitor's scale, not
        // the widget's — no-op on equal scales.
        .with_inner_size(to_birth_sz(ctx, egui::vec2(w, h)))
        .with_resizable(false);
    if !crate::win32::glass_window_exists("v2t_hint") {
        builder = builder.with_position(to_birth_pt(ctx, Pos2::new(x, y)));
    }
    let light = a.theme_light;
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("v2t_hint"),
        builder,
        |ui, _| {
            let (fill, stroke, fg) = if light {
                (
                    Color32::from_rgba_unmultiplied(250, 250, 252, 235),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                    Color32::from_rgb(30, 30, 34),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(26, 28, 36, 235),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                    Color32::from_rgb(235, 235, 240),
                )
            };
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, stroke))
                        .inner_margin(egui::Margin::same(6))
                        .corner_radius(egui::CornerRadius::ZERO),
                )
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.label(egui::RichText::new(hint).color(fg).size(12.0));
                    });
                });
        },
    );
    // The idle widget renders no frames; keep the hint timer alive.
    ctx.request_repaint();
}

/// Update toast: a small glass bubble under the widget announcing a newer
/// release. Purely informational (the update itself runs from the menu):
/// it lives 20 s after the check finds something (the green menu badge
/// stays regardless) and yields to the welcome toast while that one is up.
pub fn draw_update_toast(a: &mut App, ctx: &Context) {
    let vp = egui::ViewportId::from_hash_of("v2t_upd");
    // Every non-drawing path hides the viewport with a command, not a bare
    // return: an immediate viewport keeps its last frame otherwise (same
    // orphan class as the bubble/status windows). The command goes only
    // while the toast window exists: a never-shown viewport would
    // materialise an untitled state that the status window's nested pass
    // emits as a titleless window every update frame (same class as
    // set_hint_visible's guard).
    let hide = || {
        if crate::win32::glass_window_exists("v2t_upd") {
            ctx.send_viewport_cmd_to(vp, ViewportCommand::Visible(false));
        }
    };
    if a.upd_status.is_some() {
        // The status window owns the screen while an update runs.
        hide();
        return;
    }
    let Some(tag) = a.update.clone() else {
        hide();
        return;
    };
    // Root hidden (collapsed to the tray): show nothing. This runs AFTER
    // draw_menu in the same frame, so without this gate the hide_mic
    // path's hide would be overwritten by a Visible(true) below
    // (last-write-wins) and the toast would orphan on screen — and its
    // visibility would keep the hidden root's full pass alive, burning
    // frame rate until the deadline. The re-arm branch below hands the
    // toast a fresh window on restore instead.
    if !(a.settings.overlay_visible || a.mode() == Mode::Recording) {
        hide();
        return;
    }
    let until = match a.update_toast_until {
        Some(t) => t,
        None => {
            hide();
            return;
        }
    };
    if a.welcome_at.is_some() {
        // The welcome bubble owns the moment; the toast waits it out and
        // keeps its deadline fresh, or a long welcome would spend the whole
        // 20 s before the toast is ever shown. Armed at NOW (not now+20 s):
        // the expiry check measures 20 s of `until.elapsed()`, so a future
        // deadline would stretch the lifetime to 40 s.
        a.update_toast_until = Some(std::time::Instant::now());
        // `update_toast_shown` stays as it is: a toast that ALREADY got
        // its frame must still close on expiry after the welcome, and
        // resetting the flag here would make the post-welcome expiry take
        // the re-arm branch and hand out a second full 20 s window.
        hide();
        ctx.request_repaint();
        return;
    }
    if until.elapsed().as_secs_f32() > 20.0 {
        if a.update_toast_shown {
            a.update_toast_until = None;
            hide();
            return;
        }
        // The deadline ran out while the root window was hidden (the app
        // sat collapsed in the tray): the toast never got a single frame.
        // Show it now with a fresh 20 s window instead of dropping it
        // unseen.
        a.update_toast_until = Some(std::time::Instant::now());
    }
    ctx.send_viewport_cmd_to(vp, ViewportCommand::Visible(true));
    a.update_toast_shown = true;
    let wr = widget_rect(ctx);
    let screen = screen_rect_pt(ctx, vp);
    let light = a.theme_light;
    let u = crate::i18n::ui(&a.settings.lang);
    let text = crate::i18n::fill(u.update_toast, &[&tag]);
    // Size the bubble to its content: the text plus room for the blue
    // "New" badge (~46 px) and the frame margins, clamped to sane bounds.
    let (w, h) = (
        (text.chars().count() as f32 * 6.5 + 28.0 + 46.0).clamp(240.0, 460.0),
        34.0,
    );
    let x = if wr.max.x + 8.0 + w <= screen.max.x {
        wr.max.x + 8.0
    } else {
        (wr.min.x - 8.0 - w).max(screen.min.x + 4.0)
    };
    // Below the widget's band: never over the mic glyph or the hint.
    // Near the screen bottom there is no room below — flip above the
    // widget instead; a clamped y would land INSIDE the widget's band.
    let y = if wr.max.y + 8.0 + h <= screen.max.y {
        wr.max.y + 8.0
    } else {
        (wr.min.y - 8.0 - h).max(screen.min.y + 4.0)
    };
    let mut builder = egui::ViewportBuilder::default()
        .with_title("v2t_upd")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        // Birth-space conversion (shared::to_birth_*): see draw_hint.
        .with_inner_size(to_birth_sz(ctx, egui::vec2(w, h)))
        .with_resizable(false);
    if !crate::win32::glass_window_exists("v2t_upd") {
        builder = builder.with_position(to_birth_pt(ctx, Pos2::new(x, y)));
    }
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("v2t_upd"),
        builder,
        |ui, _| {
            let (fill, stroke, fg) = if light {
                (
                    Color32::from_rgba_unmultiplied(250, 250, 252, 235),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                    Color32::from_rgb(30, 30, 34),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(26, 28, 36, 235),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                    Color32::from_rgb(235, 235, 240),
                )
            };
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, stroke))
                        .inner_margin(egui::Margin::same(6))
                        .corner_radius(egui::CornerRadius::ZERO),
                )
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            egui::Frame::new()
                                .fill(Color32::from_rgb(0, 120, 212))
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(8, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(u.update_new)
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                });
                            ui.label(egui::RichText::new(&text).color(fg).size(12.0));
                        });
                    });
                });
        },
    );
    // The idle widget renders no frames; keep the toast timer alive.
    ctx.request_repaint();
}

/// Last download sample (instant, bytes done) for the speed/ETA line.
static DL_HIST: std::sync::Mutex<Option<(std::time::Instant, usize)>> =
    std::sync::Mutex::new(None);
/// Last computed speed/ETA line. Kept between frames so the label does not
/// blink on the ticks without progress; the window size stays fixed anyway.
static DL_LINE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Reset the download speed/ETA cache: a new update starts at Download and
/// the previous run's line would otherwise show for the first frames.
pub fn reset_dl_cache() {
    *DL_HIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Status window of a running update: the current stage label plus a
/// download progress bar. Centered on screen; it stays up until the app
/// restarts into the new build (or shows the failure and waits).
pub fn draw_update_status(a: &mut App, ctx: &Context) {
    let Some(stage) = a.upd_status.clone() else {
        return;
    };
    let light = a.theme_light;
    let u = crate::i18n::ui(&a.settings.lang);
    let (text, frac) = match &stage {
        crate::update::Stage::Download(done, total) => {
            // Speed and ETA from the previous sample of the same download.
            // The result is cached in DL_LINE so the label keeps showing
            // between progress ticks instead of blinking.
            if *total > 0 {
                let now = std::time::Instant::now();
                let mut hist = DL_HIST.lock().unwrap_or_else(|e| e.into_inner());
                let resample;
                if let Some((t0, d0)) = *hist {
                    let dt = now.duration_since(t0).as_secs_f32();
                    if *done > d0 && dt > 0.05 {
                        let speed = (*done - d0) as f32 / dt;
                        if speed > 1.0 {
                            let left = (*total as f32 - *done as f32) / speed;
                            let dmb = format!("{:.1}", *done as f32 / 1_048_576.0);
                            let tmb = format!("{:.1}", *total as f32 / 1_048_576.0);
                            let smb = format!("{:.1}", speed / 1_048_576.0);
                            let eta = left.ceil().to_string();
                            *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = Some(crate::i18n::fill(
                                u.upd_dl_line2,
                                &[&dmb, &tmb, &smb, &eta],
                            ));
                        }
                    }
                    // Resample only on real progress: the UI redraws between
                    // ticks with the same `done`, and overwriting the sample
                    // there would always yield 0 B/s. A stale sample after a
                    // stall (no progress for over a second) is dropped too,
                    // so the next tick measures a fresh short window instead
                    // of averaging the whole stall into the speed.
                    resample = *done != d0 || dt > 1.0;
                } else {
                    resample = true;
                }
                if resample {
                    *hist = Some((now, *done));
                }
            }
            if *total > 0 {
                (
                    crate::i18n::fill(u.upd_dl, &[&(done * 100 / total).to_string()]),
                    Some(*done as f32 / *total as f32),
                )
            } else {
                // Size unknown yet: plain label, no bar. Strip the whole
                // " {} %" placeholder, not just " {}", or a dangling "%"
                // would stay on the label.
                (
                    u.upd_dl
                        .replace(" {} %", "")
                        .replace("{} %", "")
                        .replace(" {}", "")
                        .replace("{}", ""),
                    None,
                )
            }
        }
        crate::update::Stage::Unpack => {
            *DL_HIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            (u.upd_unpack.to_string(), None)
        }
        crate::update::Stage::Install => {
            *DL_HIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            (u.upd_install.to_string(), None)
        }
        crate::update::Stage::Restart(_) => {
            *DL_HIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            (u.upd_restart.to_string(), None)
        }
        crate::update::Stage::Failed(e) => {
            *DL_HIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *DL_LINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            // The error text can carry a long OS/curl message; the window
            // height is fixed, so cap it before it wraps out of the frame.
            let msg = if e.chars().count() > 64 {
                let head: String = e.chars().take(63).collect();
                format!("{head}…")
            } else {
                e.clone()
            };
            (crate::i18n::fill(u.update_err, &[&msg]), None)
        }
    };
    // Shown (or blank while the first speed sample is pending) on every
    // frame of the download stage: the label never blinks away.
    let line2 = if matches!(stage, crate::update::Stage::Download(_, _)) {
        DL_LINE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
    } else {
        String::new()
    };
    // A failed update parks here until the user clicks the window away;
    // clicking restores the widget and the console.
    let failed = matches!(stage, crate::update::Stage::Failed(_));
    let mut dismiss = false;
    // Fixed size for every stage and every download tick: the window never
    // resizes mid-update, and the (possibly blank) detail line keeps its
    // slot so the layout stays put.
    let (w, h) = (320.0, 122.0);
    let screen = screen_rect_pt(ctx, egui::ViewportId::from_hash_of("v2t_updst"));
    let pos = egui::pos2(screen.center().x - w / 2.0, screen.center().y - h / 2.0);
    // Birth-space conversion on the creation frame only (shared::
    // to_birth_*): the fresh window's position/size are applied with the
    // primary monitor's scale — without it, a centred status window lands
    // off-centre and physically smaller under mixed DPI. No-op on equal
    // scales.
    let exists = crate::win32::glass_window_exists("v2t_updst");
    let mut builder = egui::ViewportBuilder::default()
        .with_title("v2t_updst")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_inner_size(to_birth_sz(ctx, egui::vec2(w, h)))
        .with_resizable(false);
    if !exists {
        builder = builder.with_position(to_birth_pt(ctx, pos));
    }
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("v2t_updst"),
        builder,
        |ui, _| {
            let (fill, stroke, fg) = if light {
                (
                    Color32::from_rgba_unmultiplied(250, 250, 252, 240),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                    Color32::from_rgb(30, 30, 34),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(26, 28, 36, 240),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                    Color32::from_rgb(235, 235, 240),
                )
            };
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, stroke))
                        .inner_margin(egui::Margin::same(12))
                        .corner_radius(egui::CornerRadius::same(10)),
                )
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(&text).color(fg).size(13.0));
                        ui.label(
                            egui::RichText::new(&line2)
                                .color(ui.visuals().weak_text_color())
                                .size(11.0),
                        );
                        if let Some(f) = frac {
                            ui.add_space(6.0);
                            ui.add(egui::ProgressBar::new(f).animate(true));
                        }
                        if failed {
                            ui.add_space(4.0);
                            if ui.small_button(u.upd_dismiss).clicked() {
                                dismiss = true;
                            }
                        }
                    });
                });
        },
    );
    if dismiss {
        a.upd_status = None;
        // Hide the window THIS frame: the Failed stage asks for no
        // repaints, so without the command the dismissed window (with
        // its clicked button) would sit on screen until the ~1 s idle
        // poll GCs it on the next root frame — the same class the Esc
        // menu path fixes in app.rs.
        if crate::win32::glass_window_exists("v2t_updst") {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of("v2t_updst"),
                ViewportCommand::Visible(false),
            );
        }
        // A tag found while the status window was up reached only the
        // badge (the toast gate drops it mid-run): give it the toast
        // now, otherwise it would stay hidden until the next periodic
        // check re-finds the same tag and the equality gate skips it.
        if a.update.is_some() && a.update_toast_until.is_none() {
            a.update_toast_until = Some(std::time::Instant::now());
            a.update_toast_shown = false;
        }
        // Bring the hidden windows back the way they were configured.
        // The recording exception applies again: a dictation that outlived
        // the status window keeps its disc on screen.
        set_widget_visible(ctx, a.settings.overlay_visible || a.mode() == Mode::Recording);
        // Mirror the visibility applied here (same invariant the hide paths
        // keep): the generic vis-sync would otherwise see a stale Some(false)
        // and re-run a redundant set_widget_visible next frame.
        a.vis_synced = Some(a.settings.overlay_visible || a.mode() == Mode::Recording);
        // The console follows its OWN flag AND the root's visibility:
        // overlay_visible alone would re-show a console the user closed
        // before the update, and log_visible alone would resurrect it
        // next to a tray-hidden root (the invariant is
        // console == overlay_visible && log_visible, like every other
        // restore path in app.rs).
        set_log_visible(ctx, a.settings.overlay_visible && a.settings.log_visible);
        // The hint follows the same restore contract as the tray paths,
        // INCLUDING the root-visibility gate: a hint that was never
        // dismissed comes back only beside a visible disc (draw_hint's
        // timer freezes while the root hides, so it cannot linger).
        if !a.hint_done && (a.settings.overlay_visible || a.mode() == Mode::Recording) {
            crate::ui::shared::set_hint_visible(ctx, true);
        }
    }
    // Stages like unpack/install emit no progress messages; keep the
    // window animating so the bar and label stay responsive. The Failed
    // stage is static text: no repaint request, or the window burns 60 fps
    // until the user clicks it away (events repaint on their own).
    if !failed {
        ctx.request_repaint();
    }
}