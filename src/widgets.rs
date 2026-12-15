//! Custom widgets. Every clickable thing reacts: a soft gold glow fades in on
//! hover, a deeper tint shows while pressed, and selection keeps a gold edge.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Galley, Id, Painter, Rect, Response, Sense, Shadow, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use std::sync::Arc;

use crate::theme::*;

/// Hover amount 0..1 that eases in and out instead of snapping.
pub fn hover_t(ui: &Ui, id: Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id.with("hover"), on, 0.12)
}

/// The shared hover look: gold glow around, warm tint inside, faint gold edge.
pub fn paint_hover(p: &Painter, rect: Rect, t: f32, radius: u8, pressed: bool) {
    if t <= 0.001 && !pressed {
        return;
    }
    let t = if pressed { 1.0 } else { t };
    let glow = Shadow { offset: [0, 0], blur: 16, spread: 0, color: GOLD.gamma_multiply(0.16 * t) };
    p.add(glow.as_shape(rect, CornerRadius::same(radius)));
    let fill = if pressed { PRESSED } else { lerp_color(BG, HOVER_GOLD, t) };
    p.rect_filled(rect, CornerRadius::same(radius), fill);
    p.rect_stroke(rect, CornerRadius::same(radius), Stroke::new(1.0, GOLD.gamma_multiply(0.38 * t)), StrokeKind::Inside);
}

/// Selected look, brighter when hovered too.
pub fn paint_selected(p: &Painter, rect: Rect, t: f32, radius: u8, bar: bool) {
    let glow = Shadow { offset: [0, 0], blur: 18, spread: 0, color: GOLD.gamma_multiply(0.10 + 0.14 * t) };
    p.add(glow.as_shape(rect, CornerRadius::same(radius)));
    p.rect_filled(rect, CornerRadius::same(radius), lerp_color(SEL_SOLID, SEL_SOLID_HOVER, t));
    p.rect_stroke(rect, CornerRadius::same(radius), Stroke::new(1.0, GOLD.gamma_multiply(0.55 + 0.3 * t)), StrokeKind::Inside);
    if bar {
        p.rect_filled(
            Rect::from_min_size(pos2(rect.left() + 1.0, rect.center().y - 7.0), vec2(3.0, 14.0)),
            CornerRadius::same(2),
            GOLD,
        );
    }
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn elided(p: &Painter, text: &str, size: f32, color: Color32, max_w: f32, rows: usize, center: bool) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping { max_width: max_w.max(8.0), max_rows: rows, break_anywhere: true, overflow_character: Some('…') };
    if center {
        job.halign = Align::Center;
    }
    p.layout_job(job)
}

/// Square toolbar button with an icon glyph.
pub fn icon_btn(ui: &mut Ui, g: &str, tip: &str, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 32.0), sense);
    let t = hover_t(ui, resp.id, enabled && resp.hovered());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        paint_hover(p, rect, t, 6, enabled && resp.is_pointer_button_down_on());
        let color = if !enabled { TEXT_DIM.gamma_multiply(0.4) } else { lerp_color(TEXT, GOLD_LIGHT, t) };
        p.text(rect.center(), Align2::CENTER_CENTER, g, icon_font(14.0), color);
    }
    resp.on_hover_text(tip)
}

/// Command bar button: icon + label, transparent until hovered.
pub fn cmd_btn(ui: &mut Ui, g: &str, label: &str, active: bool, enabled: bool) -> Response {
    let font = FontId::proportional(13.5);
    let tw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x;
    let w = if label.is_empty() { 32.0 } else { tw + 42.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), sense);
    let t = hover_t(ui, resp.id, enabled && resp.hovered());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if active {
            paint_selected(p, rect, t, 6, false);
        } else {
            paint_hover(p, rect, t, 6, enabled && resp.is_pointer_button_down_on());
        }
        let (gc, tc) = if !enabled {
            (TEXT_DIM.gamma_multiply(0.4), TEXT_DIM.gamma_multiply(0.5))
        } else if active {
            (GOLD_LIGHT, GOLD_LIGHT)
        } else {
            (lerp_color(GOLD, GOLD_LIGHT, t), lerp_color(TEXT, GOLD_LIGHT, t))
        };
        let gx = if label.is_empty() { rect.center().x } else { rect.left() + 16.0 };
        p.text(pos2(gx, rect.center().y), Align2::CENTER_CENTER, g, icon_font(13.0), gc);
        if !label.is_empty() {
            p.text(pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, label, font, tc);
        }
    }
    resp
}

/// A row inside a context menu or dropdown. Lights up on hover.
pub fn menu_item(ui: &mut Ui, g: &str, label: &str, shortcut: &str) -> bool {
    menu_row(ui, g, label, shortcut, true, false).clicked()
}

pub fn menu_item_enabled(ui: &mut Ui, g: &str, label: &str, shortcut: &str, enabled: bool) -> bool {
    menu_row(ui, g, label, shortcut, enabled, false).clicked()
}

pub fn check_item(ui: &mut Ui, on: bool, label: &str) -> bool {
    menu_row(ui, if on { crate::glyph::CHECK } else { "" }, label, "", true, on).clicked()
}

fn menu_row(ui: &mut Ui, g: &str, label: &str, shortcut: &str, enabled: bool, on: bool) -> Response {
    let w = ui.available_width().max(230.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), sense);
    let t = hover_t(ui, resp.id, enabled && resp.hovered());
    let p = ui.painter();
    paint_hover(p, rect, t, 5, enabled && resp.is_pointer_button_down_on());
    let dim = !enabled;
    let gc = if dim { TEXT_DIM.gamma_multiply(0.4) } else { lerp_color(GOLD, GOLD_LIGHT, t) };
    let tc = if dim {
        TEXT_DIM.gamma_multiply(0.6)
    } else if on {
        GOLD_LIGHT
    } else {
        lerp_color(TEXT, GOLD_LIGHT, t)
    };
    if !g.is_empty() {
        p.text(pos2(rect.left() + 16.0, rect.center().y), Align2::CENTER_CENTER, g, icon_font(13.0), gc);
    }
    p.text(pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.5), tc);
    if !shortcut.is_empty() {
        p.text(
            pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            shortcut,
            FontId::proportional(12.0),
            TEXT_DIM,
        );
    }
    resp
}

/// Dialog button: filled, gold when it is the main action.
pub fn dialog_btn(ui: &mut Ui, label: &str, primary: bool) -> Response {
    let font = FontId::proportional(13.5);
    let tw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2((tw + 32.0).max(96.0), 32.0), Sense::click());
    let t = hover_t(ui, resp.id, resp.hovered());
    let p = ui.painter();
    let pressed = resp.is_pointer_button_down_on();
    if primary {
        let glow = Shadow { offset: [0, 0], blur: 18, spread: 0, color: GOLD.gamma_multiply(0.15 + 0.25 * t) };
        p.add(glow.as_shape(rect, CornerRadius::same(6)));
        let fill = if pressed { GOLD_DARK } else { lerp_color(GOLD, GOLD_LIGHT, t * 0.6) };
        p.rect_filled(rect, CornerRadius::same(6), fill);
        p.text(rect.center(), Align2::CENTER_CENTER, label, font, Color32::from_rgb(0x14, 0x12, 0x0C));
    } else {
        p.rect_filled(rect, CornerRadius::same(6), SURFACE);
        paint_hover(p, rect, t, 6, pressed);
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, BORDER), StrokeKind::Inside);
        p.text(rect.center(), Align2::CENTER_CENTER, label, font, lerp_color(TEXT, GOLD_LIGHT, t));
    }
    resp
}

/// Checkbox in the theme: gold box with a check mark, row lights up on hover.
pub fn check_row(ui: &mut Ui, value: &mut bool, label: &str) -> Response {
    let font = FontId::proportional(13.5);
    let tw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT).size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 40.0, 28.0), Sense::click());
    if resp.clicked() {
        *value = !*value;
    }
    let t = hover_t(ui, resp.id, resp.hovered());
    let p = ui.painter();
    paint_hover(p, rect, t, 5, resp.is_pointer_button_down_on());
    let bx = egui::Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(16.0, 16.0));
    if *value {
        p.rect_filled(bx, CornerRadius::same(4), GOLD);
        p.text(bx.center(), Align2::CENTER_CENTER, crate::glyph::CHECK, icon_font(10.0), Color32::from_rgb(0x14, 0x12, 0x0C));
    } else {
        p.rect_stroke(bx, CornerRadius::same(4), Stroke::new(1.5, lerp_color(TEXT_DIM, GOLD, t)), StrokeKind::Inside);
    }
    p.text(pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, label, font, lerp_color(TEXT, GOLD_LIGHT, t));
    resp
}

/// Small spinning arc, used while something is loading.
pub fn spinner(ui: &Ui, center: egui::Pos2, radius: f32) {
    let time = ui.input(|i| i.time) as f32;
    let start = time * 5.0;
    let n = 24;
    let pts: Vec<egui::Pos2> = (0..=n)
        .map(|i| {
            let a = start + i as f32 / n as f32 * std::f32::consts::PI * 1.4;
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, GOLD)));
    ui.ctx().request_repaint();
}

/// Thin animated bar along the top of an area while it loads.
pub fn loading_bar(ui: &Ui, rect: Rect) {
    let time = ui.input(|i| i.time) as f32;
    let w = rect.width() * 0.25;
    let x = rect.left() + ((time * 0.9).fract() * (rect.width() + w)) - w;
    let bar = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2((x + w).min(rect.right()), rect.top() + 2.0));
    ui.painter().rect_filled(bar, CornerRadius::ZERO, GOLD);
    ui.ctx().request_repaint();
}

pub fn progress_bar(p: &Painter, rect: Rect, frac: f32) {
    p.rect_filled(rect, CornerRadius::same(3), BORDER);
    let fill = Rect::from_min_size(rect.min, vec2(rect.width() * frac.clamp(0.0, 1.0), rect.height()));
    p.rect_filled(fill, CornerRadius::same(3), GOLD);
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).color(TEXT_DIM).size(11.0).strong());
    });
    ui.add_space(4.0);
}

pub fn vsep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
    ui.painter().line_segment([rect.center_top(), rect.center_bottom()], Stroke::new(1.0, BORDER));
}
