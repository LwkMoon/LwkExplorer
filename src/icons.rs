//! File and folder icons drawn with vector shapes. Drawing them costs nothing
//! on disk, unlike asking the shell for each file's icon.

use eframe::egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::theme::{GOLD, GOLD_DARK, GOLD_LIGHT};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cat {
    Generic,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Doc,
    Pdf,
    Exe,
}

pub fn category(ext: &str) -> Cat {
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "svg" | "tif" | "tiff" | "heic" | "avif"
        | "psd" | "raw" => Cat::Image,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "ts" => Cat::Video,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" => Cat::Audio,
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "iso" | "cab" => Cat::Archive,
        "rs" | "js" | "jsx" | "tsx" | "py" | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "kt" | "go" | "rb"
        | "php" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "sh" | "ps1" | "bat"
        | "cmd" | "lua" | "sql" | "swift" | "dart" | "vue" | "svelte" | "md" | "ini" | "cfg" | "lock" => {
            Cat::Code
        }
        "doc" | "docx" | "txt" | "rtf" | "odt" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" | "odp" | "ods"
        | "epub" | "log" => Cat::Doc,
        "pdf" => Cat::Pdf,
        "exe" | "msi" | "dll" | "appx" | "msix" | "lnk" | "sys" | "com" | "scr" => Cat::Exe,
        _ => Cat::Generic,
    }
}

pub fn cat_color(cat: Cat) -> Color32 {
    match cat {
        Cat::Generic => Color32::from_rgb(0x7A, 0x78, 0x72),
        Cat::Image => Color32::from_rgb(0x5B, 0xB8, 0x8A),
        Cat::Video => Color32::from_rgb(0xC9, 0x6B, 0xD8),
        Cat::Audio => Color32::from_rgb(0xE0, 0x8A, 0x4E),
        Cat::Archive => Color32::from_rgb(0xB8, 0x92, 0x5A),
        Cat::Code => Color32::from_rgb(0x5A, 0x9B, 0xE0),
        Cat::Doc => Color32::from_rgb(0x6F, 0x8F, 0xD8),
        Cat::Pdf => Color32::from_rgb(0xE0, 0x5A, 0x5A),
        Cat::Exe => GOLD,
    }
}

/// Paints a folder or file icon centered in `rect`, as large as fits.
pub fn paint(p: &Painter, rect: Rect, is_dir: bool, ext: &str) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), vec2(s, s));
    if is_dir {
        folder(p, r);
    } else {
        file(p, r, ext);
    }
}

fn folder(p: &Painter, r: Rect) {
    let s = r.width();
    let rad = CornerRadius::same((s * 0.08).clamp(1.0, 6.0) as u8);
    let l = r.left() + s * 0.04;
    let rt = r.right() - s * 0.04;
    let top = r.top() + s * 0.14;
    let bot = r.bottom() - s * 0.12;
    // tab
    p.rect_filled(Rect::from_min_max(pos2(l, top), pos2(l + s * 0.42, top + s * 0.2)), rad, GOLD_DARK);
    // back
    p.rect_filled(Rect::from_min_max(pos2(l, top + s * 0.08), pos2(rt, bot)), rad, GOLD_DARK);
    // front
    p.rect_filled(Rect::from_min_max(pos2(l, top + s * 0.22), pos2(rt, bot)), rad, GOLD);
    if s >= 40.0 {
        // soft highlight along the top edge of the front
        let y = top + s * 0.22 + s * 0.02;
        p.line_segment(
            [pos2(l + s * 0.04, y), pos2(rt - s * 0.04, y)],
            Stroke::new((s * 0.02).max(1.0), GOLD_LIGHT.gamma_multiply(0.6)),
        );
    }
}

fn file(p: &Painter, r: Rect, ext: &str) {
    let s = r.width();
    let cat = category(ext);
    let color = cat_color(cat);
    let w = s * 0.70;
    let h = s * 0.90;
    let l = r.center().x - w / 2.0;
    let t = r.center().y - h / 2.0;
    let rt = l + w;
    let b = t + h;
    let fold = w * 0.30;
    let sheet = Color32::from_rgb(0x2E, 0x2E, 0x35);
    let edge = Color32::from_rgb(0x4A, 0x4A, 0x52);
    let pts: Vec<Pos2> = vec![pos2(l, t), pos2(rt - fold, t), pos2(rt, t + fold), pos2(rt, b), pos2(l, b)];
    p.add(Shape::convex_polygon(pts, sheet, Stroke::new((s / 32.0).max(1.0), edge)));
    p.add(Shape::convex_polygon(
        vec![pos2(rt - fold, t), pos2(rt, t + fold), pos2(rt - fold, t + fold)],
        Color32::from_rgb(0x50, 0x50, 0x59),
        Stroke::NONE,
    ));

    if s < 26.0 {
        // small: a colored stripe tells the type at a glance
        let band = Rect::from_min_max(pos2(l + w * 0.18, b - h * 0.42), pos2(rt - w * 0.18, b - h * 0.18));
        p.rect_filled(band, CornerRadius::same(1), color);
        return;
    }
    let band = Rect::from_min_max(pos2(l - w * 0.10, b - h * 0.46), pos2(rt - w * 0.16, b - h * 0.16));
    p.rect_filled(band, CornerRadius::same((s * 0.04) as u8), color);
    if !ext.is_empty() {
        let label: String = ext.chars().take(4).collect::<String>().to_uppercase();
        let size = (band.height() * 0.62).min(band.width() / (label.len() as f32 * 0.62));
        p.text(band.center(), Align2::CENTER_CENTER, label, FontId::proportional(size), Color32::from_rgb(0x12, 0x12, 0x14));
    }
}
