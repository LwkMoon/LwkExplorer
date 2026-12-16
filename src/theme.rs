//! Obsidian black and gold theme, plus font setup using the fonts Windows
//! already has in memory (Segoe UI and Segoe MDL2 Assets for icons).

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle,
    Visuals, vec2,
};

pub const BG: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x10);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x13, 0x13, 0x16);
pub const SURFACE: Color32 = Color32::from_rgb(0x1B, 0x1B, 0x1F);
pub const BORDER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x31);
pub const TEXT: Color32 = Color32::from_rgb(0xE9, 0xE6, 0xDF);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8F, 0x8C, 0x85);
pub const GOLD: Color32 = Color32::from_rgb(0xD4, 0xAF, 0x37);
pub const GOLD_LIGHT: Color32 = Color32::from_rgb(0xF2, 0xD2, 0x74);
pub const GOLD_DARK: Color32 = Color32::from_rgb(0x9C, 0x7C, 0x1E);
/// Warm tint under hovered things.
pub const HOVER_GOLD: Color32 = Color32::from_rgb(0x24, 0x20, 0x15);
/// Fill while the mouse button is held on something.
pub const PRESSED: Color32 = Color32::from_rgb(0x33, 0x2B, 0x14);
/// Opaque selection fills (normal and hovered).
pub const SEL_SOLID: Color32 = Color32::from_rgb(0x2A, 0x24, 0x12);
pub const SEL_SOLID_HOVER: Color32 = Color32::from_rgb(0x38, 0x2F, 0x15);
pub const DANGER: Color32 = Color32::from_rgb(0xE0, 0x6C, 0x5A);

pub const ICON_FAMILY: &str = "icons";

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICON_FAMILY.into()))
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);

    let mut v = Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = SURFACE;
    v.extreme_bg_color = SURFACE;
    v.faint_bg_color = SIDEBAR;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    let shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.selection.bg_fill = Color32::from_rgb(0x6B, 0x57, 0x1A);
    v.selection.stroke = Stroke::new(1.0, GOLD_LIGHT);
    v.hyperlink_color = GOLD;
    v.text_cursor.stroke = Stroke::new(1.5, GOLD);

    let radius = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = SURFACE;
    w.noninteractive.weak_bg_fill = SURFACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = SURFACE;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = HOVER_GOLD;
    w.hovered.weak_bg_fill = HOVER_GOLD;
    w.hovered.bg_stroke = Stroke::new(1.0, GOLD_DARK);
    w.hovered.fg_stroke = Stroke::new(1.0, GOLD_LIGHT);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = PRESSED;
    w.active.weak_bg_fill = PRESSED;
    w.active.bg_stroke = Stroke::new(1.0, GOLD_DARK);
    w.active.fg_stroke = Stroke::new(1.0, GOLD);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = HOVER_GOLD;
    w.open.weak_bg_fill = HOVER_GOLD;
    w.open.bg_stroke = Stroke::new(1.0, BORDER);
    w.open.fg_stroke = Stroke::new(1.0, GOLD_LIGHT);
    w.open.corner_radius = radius;

    let mut style = egui::Style { visuals: v, ..Default::default() };
    style.spacing.item_spacing = vec2(6.0, 4.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.interact_size.y = 26.0;
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Body, FontId::proportional(13.5)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Heading, FontId::proportional(18.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();

    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}

fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let load = |file: &str| std::fs::read(dir.join(file)).ok();

    let mut fonts = FontDefinitions::default();
    let mut text_fonts = Vec::new();
    for (name, file) in [("segoe", "segoeui.ttf")] {
        if let Some(bytes) = load(file) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            text_fonts.push(name.to_owned());
        }
    }
    // Windows 11 ships Segoe Fluent Icons, Windows 10 has Segoe MDL2 Assets.
    // They share the same code points.
    let icons = load("SegoeIcons.ttf").or_else(|| load("segmdl2.ttf"));
    if let Some(bytes) = icons {
        fonts.font_data.insert("icons".into(), Arc::new(FontData::from_owned(bytes)));
    }

    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        for (i, f) in text_fonts.iter().enumerate() {
            list.insert(i, f.clone());
        }
    }
    let mut icon_list = vec!["icons".to_owned()];
    icon_list.extend(text_fonts);
    fonts.families.insert(FontFamily::Name(ICON_FAMILY.into()), icon_list);
    ctx.set_fonts(fonts.clone());
    *FONTS.lock().unwrap() = Some(fonts);
}

static FONTS: std::sync::Mutex<Option<FontDefinitions>> = std::sync::Mutex::new(None);

/// Extra scripts Segoe UI can't draw. Each font is loaded only the first time
/// a file name needs it, so nobody pays memory for scripts they don't use.
const FALLBACKS: &[(&str, &[&str], fn(char) -> bool)] = &[
    ("cjk", &["msyh.ttc", "YuGothM.ttc", "simsun.ttc"], |c| {
        matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
    }),
    ("korean", &["malgun.ttf"], |c| matches!(c as u32, 0x1100..=0x11FF | 0xAC00..=0xD7AF | 0x3130..=0x318F)),
    ("indic", &["Nirmala.ttf", "mangal.ttf"], |c| matches!(c as u32, 0x0900..=0x0DFF)),
    ("thai", &["leelawui.ttf", "tahoma.ttf"], |c| matches!(c as u32, 0x0E00..=0x0E7F)),
    ("symbols", &["seguisym.ttf"], |c| matches!(c as u32, 0x2190..=0x2BFF | 0x1F000..=0x1FAFF)),
];

/// Loads fallback fonts for any script in `names` that isn't covered yet.
pub fn ensure_fonts_for<'a>(ctx: &egui::Context, names: impl Iterator<Item = &'a str>) {
    static LOADED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let loaded = LOADED.load(std::sync::atomic::Ordering::Relaxed);
    let mut needed = 0u32;
    for name in names {
        for c in name.chars().filter(|&c| c as u32 >= 0x0900) {
            for (i, (_, _, test)) in FALLBACKS.iter().enumerate() {
                if loaded & (1 << i) == 0 && test(c) {
                    needed |= 1 << i;
                }
            }
        }
    }
    if needed == 0 {
        return;
    }
    let mut guard = FONTS.lock().unwrap();
    let Some(fonts) = guard.as_mut() else { return };
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    for (i, (key, files, _)) in FALLBACKS.iter().enumerate() {
        if needed & (1 << i) == 0 {
            continue;
        }
        // Mark as tried even if the font is missing, so we don't retry forever.
        LOADED.fetch_or(1 << i, std::sync::atomic::Ordering::Relaxed);
        let Some(bytes) = files.iter().find_map(|f| std::fs::read(dir.join(f)).ok()) else { continue };
        fonts.font_data.insert((*key).into(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name(ICON_FAMILY.into())] {
            fonts.families.entry(family).or_default().push((*key).to_owned());
        }
    }
    ctx.set_fonts(fonts.clone());
}

/// Window icon: the LwkExplorer logo, rasterized at startup (no image files).
pub fn app_icon() -> egui::IconData {
    app_icon_sized(64)
}

/// The logo at any square size (the tray wants 32x32).
pub fn app_icon_sized(size: usize) -> egui::IconData {
    const SS: usize = 4; // supersampling per axis
    let back: &[(f32, f32)] =
        &[(0.17, 0.27), (0.42, 0.27), (0.48, 0.33), (0.83, 0.33), (0.83, 0.76), (0.17, 0.76)];
    let front: &[(f32, f32)] = &[(0.17, 0.41), (0.83, 0.41), (0.83, 0.76), (0.17, 0.76)];
    let bolt: &[(f32, f32)] = &[
        (0.55, 0.45),
        (0.43, 0.61),
        (0.51, 0.61),
        (0.46, 0.73),
        (0.60, 0.55),
        (0.52, 0.55),
        (0.57, 0.45),
    ];
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                    let c: [f32; 4] = if !in_round_rect(px, py, 0.02, 0.98, 0.22) {
                        [0.0; 4]
                    } else if in_poly(px, py, bolt) {
                        [0.07, 0.07, 0.08, 1.0]
                    } else if in_poly(px, py, front) {
                        [0.83, 0.69, 0.22, 1.0]
                    } else if in_poly(px, py, back) {
                        [0.61, 0.49, 0.12, 1.0]
                    } else {
                        [0.07, 0.07, 0.08, 1.0]
                    };
                    for k in 0..4 {
                        acc[k] += c[k];
                    }
                }
            }
            let samples = (SS * SS) as f32;
            let a = acc[3] / samples;
            let i = (y * size + x) * 4;
            for k in 0..3 {
                let v = if a > 0.0 { acc[k] / samples / a } else { 0.0 };
                rgba[i + k] = (v * 255.0).round() as u8;
            }
            rgba[i + 3] = (a * 255.0).round() as u8;
        }
    }
    egui::IconData { rgba, width: size as u32, height: size as u32 }
}

fn in_round_rect(x: f32, y: f32, lo: f32, hi: f32, r: f32) -> bool {
    if x < lo || x > hi || y < lo || y > hi {
        return false;
    }
    let cx = x.clamp(lo + r, hi - r);
    let cy = y.clamp(lo + r, hi - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn in_poly(x: f32, y: f32, pts: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod icon_file {
    /// Writes assets/LwkExplorer.ico, the icon embedded in the exe (see
    /// build.rs). Run after changing the logo:
    /// cargo test write_ico_file -- --ignored
    #[test]
    #[ignore]
    fn write_ico_file() {
        use image::codecs::ico::{IcoEncoder, IcoFrame};
        let frames: Vec<IcoFrame> = [16, 20, 24, 32, 40, 48, 64, 128, 256]
            .iter()
            .map(|&s| {
                let icon = super::app_icon_sized(s);
                IcoFrame::as_png(&icon.rgba, icon.width, icon.height, image::ExtendedColorType::Rgba8).unwrap()
            })
            .collect();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("LwkExplorer.ico");
        let file = std::fs::File::create(path).unwrap();
        IcoEncoder::new(file).encode_images(&frames).unwrap();
    }
}
