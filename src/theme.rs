//! Fluent / Win11 egui theme and font installation.

use std::path::PathBuf;

use eframe::egui::{self, Context};

/// Fluent / Win11 egui theme: 12 px window/menu corners, 10 px widget
/// pill, hairline strokes, system-accent selection, tinted fill buttons.
fn modern_visuals(light: bool) -> egui::Visuals {
    let mut v = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    // Fluent radius tokens: flyouts/windows 12 px. Widget buttons do NOT
    // use a token radius — the loop below gives them a 10 px pill shape.
    v.window_corner_radius = egui::CornerRadius::same(12);
    v.menu_corner_radius = egui::CornerRadius::same(12);
    v.window_fill = if light {
        egui::Color32::from_rgba_unmultiplied(249, 249, 251, 228)
    } else {
        egui::Color32::from_rgba_unmultiplied(30, 30, 34, 228)
    };
    v.panel_fill = v.window_fill;
    // System accent when Windows has none: #005FB8 light / #60CDFF dark.
    let accent = if light {
        egui::Color32::from_rgb(0, 95, 184)
    } else {
        egui::Color32::from_rgb(96, 205, 255)
    };
    v.selection.bg_fill = accent;
    v.selection.stroke = egui::Stroke::new(1.0, accent);
    v.hyperlink_color = accent;
    // Buttons: milky glass cards with a bright bevel edge (the glassmorphism
    // reference look), pill radius. Inactive: faint fill + soft rim;
    // hover/active: brighter.
    let tint = |a: u8| egui::Color32::from_rgba_unmultiplied(255, 255, 255, a);
    for wv in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        wv.corner_radius = egui::CornerRadius::same(10);
        wv.expansion = 0.0;
    }
    // Light mode needs a cool rim: white-on-white would vanish.
    v.widgets.inactive.weak_bg_fill = if light {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 150)
    } else {
        tint(26)
    };
    v.widgets.inactive.bg_stroke = egui::Stroke::new(
        1.0,
        if light {
            egui::Color32::from_rgba_unmultiplied(122, 138, 160, 90)
        } else {
            tint(40)
        },
    );
    v.widgets.hovered.weak_bg_fill = if light {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 195)
    } else {
        tint(40)
    };
    v.widgets.hovered.bg_stroke = egui::Stroke::new(
        1.0,
        if light {
            egui::Color32::from_rgba_unmultiplied(122, 138, 160, 120)
        } else {
            tint(64)
        },
    );
    v.widgets.active.weak_bg_fill = if light {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 225)
    } else {
        tint(56)
    };
    v.widgets.active.bg_stroke = egui::Stroke::new(
        1.0,
        if light {
            egui::Color32::from_rgba_unmultiplied(122, 138, 160, 150)
        } else {
            tint(84)
        },
    );
    // Scrollbar handle (also radio/slider fill): soft gray that brightens on
    // hover/press.
    v.widgets.inactive.bg_fill = if light {
        egui::Color32::from_rgb(128, 128, 140)
    } else {
        egui::Color32::from_rgb(118, 118, 132)
    };
    v.widgets.hovered.bg_fill = if light {
        egui::Color32::from_rgb(96, 96, 110)
    } else {
        egui::Color32::from_rgb(152, 152, 168)
    };
    v.widgets.active.bg_fill = if light {
        egui::Color32::from_rgb(76, 76, 90)
    } else {
        egui::Color32::from_rgb(184, 184, 200)
    };
    // Readable label text: near-white on the translucent dark glass.
    v.override_text_color = Some(if light {
        egui::Color32::from_gray(22)
    } else {
        egui::Color32::from_gray(236)
    });
    v.weak_text_color = Some(if light {
        egui::Color32::from_gray(88)
    } else {
        egui::Color32::from_gray(168)
    });
    v
}

/// True once install_fonts registered the named "Segoe UI" families.
/// apply_theme reads it: on a trimmed Windows without any of the three
/// faces the named families would resolve to an empty chain (epaint
/// logs "No text will be visible"), so the named text styles are only
/// inserted when the families exist.
static FAMILIES_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Push the theme into the context: visuals, Segoe UI text styles, log chrome.
pub fn apply_theme(ctx: &Context, light: bool) {
    ctx.set_visuals(modern_visuals(light));
    ctx.global_style_mut(|s| {
        if FAMILIES_READY.load(std::sync::atomic::Ordering::Relaxed) {
            s.text_styles.insert(
                egui::TextStyle::Body,
                egui::FontId::new(14.0, egui::FontFamily::Name("Segoe UI".into())),
            );
            s.text_styles.insert(
                egui::TextStyle::Heading,
                egui::FontId::new(14.5, egui::FontFamily::Name("Segoe UI Semibold".into())),
            );
        }
        // Breathing room for the modern look.
        s.spacing.item_spacing = egui::vec2(10.0, 7.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        // Thin Win11-style scrollbar (console + bubble).
        s.spacing.scroll = egui::style::ScrollStyle::thin();
    });
}

/// Use the Windows Segoe UI faces (regular + semibold) as the UI typeface.
pub fn install_fonts(ctx: &Context) {
    let mut defs = egui::FontDefinitions::default();
    let mut dir = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()));
    dir.push("Fonts");
    let mut have = false;
    let faces: [(&str, &[&str]); 3] = [
        ("v2t.var", &["SegUIVar.ttf"]),
        ("v2t.reg", &["segoeui.ttf"]),
        // Semibold is seguisb.ttf; segoeuib.ttf (Bold) is a usable
        // stand-in when the machine lacks it. segoeuiz.ttf is Bold
        // ITALIC — it sat here by mistake and rendered the Heading
        // style italic.
        ("v2t.semibold", &["seguisb.ttf", "segoeuib.ttf"]),
    ];
    for (key, files) in faces {
        for file in files {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                defs.font_data.insert(
                    key.to_owned(),
                    std::sync::Arc::new(egui::FontData::from_owned(bytes)),
                );
                have = true;
                break;
            }
        }
    }
    if !have {
        return;
    }
    // egui panics when a family references a font_data key that was never
    // loaded (a trimmed Windows may ship SegUIVar.ttf only), so every
    // family insert names a key that is actually present: regular prefers
    // the static regular face, semibold the static semibold/bold face,
    // and the variable font covers both roles as the fallback.
    let loaded = |k: &str| defs.font_data.contains_key(k);
    let reg = ["v2t.reg", "v2t.var", "v2t.semibold"]
        .into_iter()
        .find(|k| loaded(k))
        .unwrap_or("v2t.var")
        .to_owned();
    let sb = ["v2t.semibold", "v2t.var", "v2t.reg"]
        .into_iter()
        .find(|k| loaded(k))
        .unwrap_or(&reg)
        .to_owned();
    defs.families
        .insert(egui::FontFamily::Name("Segoe UI".into()), vec![reg]);
    defs.families.insert(
        egui::FontFamily::Name("Segoe UI Semibold".into()),
        vec![sb],
    );
    // Our faces go first; egui's built-ins remain as glyph fallbacks.
    let mut chain: Vec<String> = Vec::new();
    for key in ["v2t.var", "v2t.reg", "v2t.semibold"] {
        if defs.font_data.contains_key(key) {
            chain.push(key.to_owned());
        }
    }
    if let Some(old) = defs.families.remove(&egui::FontFamily::Proportional) {
        chain.extend(old);
    }
    defs.families.insert(egui::FontFamily::Proportional, chain);
    ctx.set_fonts(defs);
    // Both named families are registered above (each resolves to a
    // loaded key), so apply_theme may insert the named text styles.
    FAMILIES_READY.store(true, std::sync::atomic::Ordering::Relaxed);
}