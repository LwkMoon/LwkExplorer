//! The file list in every view mode, the This PC page and the preview pane.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Painter, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

use crate::app::{Act, App, Band, SizeState, folder_menu};
use crate::config::{SortKey, ViewMode};
use crate::fsx::{self, Drive, DriveKind};
use crate::glyph;
use crate::icons;
use crate::preview::State as PState;
use crate::tab::Location;
use crate::theme::*;
use crate::widgets::*;
use crate::winshell;

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Row,
    Inline,
    Tile,
    Icon(f32),
}

impl App {
    pub fn content(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 6, right: 2, top: 2, bottom: 0 }))
            .show(ui, |ui| {
                if !self.dual {
                    self.content_body(ui, acts, true);
                    return;
                }
                // Dual pane: the same view drawn twice, once per pane's tab.
                let full = ui.max_rect();
                let half = (full.width() - 8.0) / 2.0;
                let rects = [
                    Rect::from_min_size(full.min, vec2(half, full.height())),
                    Rect::from_min_max(pos2(full.min.x + half + 8.0, full.min.y), full.max),
                ];
                for pane in 0..2 {
                    self.active = self.pane_tabs[pane];
                    let focused = pane == self.focus_pane;
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rects[pane]), |ui| {
                        ui.set_clip_rect(rects[pane]);
                        self.content_body(ui, acts, focused);
                    });
                    self.tm().scroll_to_cursor = false;
                    let bar = Rect::from_min_size(rects[pane].min, vec2(rects[pane].width(), 2.0));
                    ui.painter().rect_filled(bar, CornerRadius::same(1), if focused { GOLD } else { BORDER });
                }
                let mid = full.min.x + half + 4.0;
                ui.painter().line_segment([pos2(mid, full.top()), pos2(mid, full.bottom())], Stroke::new(1.0, BORDER));
                self.pane_rects = rects;
                self.active = self.pane_tabs[self.focus_pane];
            });
    }

    fn content_body(&mut self, ui: &mut Ui, acts: &mut Vec<Act>, focused: bool) {
        {
            {
                if self.t().loc == Location::ThisPc {
                    self.this_pc(ui, acts);
                    return;
                }
                if let Some(err) = &self.t().load_error {
                    centered_note(ui, glyph::ERROR, &format!("Can't open this folder\n{err}"));
                    return;
                }
                let area = ui.max_rect();
                let bg = ui.interact(area, Id::unique(("lwk_bg", self.t().view_key())), Sense::click_and_drag());
                // In dual pane, dropping on the other pane's empty space puts
                // the items into its folder.
                if !focused {
                    if let Some(dir) = self.t().loc.dir().cloned() {
                        self.drop_target(ui, &bg, area, &dir, acts);
                    }
                }
                if bg.clicked() {
                    acts.push(Act::ClearSel);
                }
                if bg.drag_started() {
                    if let Some(pos) = bg.interact_pointer_pos() {
                        let additive = ui.input(|i| i.modifiers.command || i.modifiers.shift);
                        let base = if additive { self.t().selected.clone() } else { vec![false; self.t().entries.len()] };
                        self.band = Some(Band { origin: pos, additive, base });
                    }
                }
                if let Some(dir) = self.t().loc.dir().cloned() {
                    let pinned = self.cfg.pinned.contains(&dir);
                    bg.context_menu(|ui| self.background_menu(ui, &dir, pinned, acts));
                }

                let t = self.t();
                if t.loading && !t.soft && t.load_started.elapsed().as_millis() > 120 {
                    loading_bar(ui, Rect::from_min_size(area.min, vec2(area.width(), 2.0)));
                }
                if t.view.is_empty() {
                    if !t.loading {
                        let msg = if t.loc.is_search() {
                            "Nothing found"
                        } else if t.filter.is_empty() {
                            "This folder is empty"
                        } else {
                            "No items match. Press Enter to search subfolders too"
                        };
                        centered_note(ui, glyph::FOLDER, msg);
                    } else if t.load_started.elapsed().as_millis() > 150 {
                        spinner(ui, area.center(), 14.0);
                    }
                    if focused {
                        self.finish_band(ui, &bg);
                    }
                    return;
                }
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match self.cfg.view {
                    ViewMode::Details => self.details(ui, acts),
                    ViewMode::List => self.list_view(ui, acts),
                    mode => self.grid(ui, acts, mode),
                }
                if focused {
                    self.finish_band(ui, &bg);
                }
            }
        }
    }

    /// Rubber band selection: drag on empty space to select a rectangle.
    fn finish_band(&mut self, ui: &Ui, bg: &Response) {
        let Some(band) = &self.band else { return };
        if !bg.dragged() {
            self.band = None;
            return;
        }
        let Some(cur) = ui.input(|i| i.pointer.hover_pos()) else { return };
        let r = Rect::from_two_pos(band.origin, cur);
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("lwk_band")));
        p.rect_filled(r, CornerRadius::same(2), Color32::from_rgba_premultiplied(30, 25, 8, 40));
        p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, GOLD), StrokeKind::Inside);
        let mut sel = band.base.clone();
        sel.resize(self.t().entries.len(), false);
        for (tab, idx, ir) in self.item_rects.borrow().iter() {
            if *tab == self.active && ir.intersects(r) {
                sel[*idx] = if band.additive { !band.base.get(*idx).copied().unwrap_or(false) } else { true };
            }
        }
        let t = self.tm();
        t.selected = sel;
        let first = t.selected_indices().next();
        if first.is_some() {
            t.cursor = first;
            t.anchor = first;
        }
    }

    /// Scroll offset that brings `row` into view, if it is not already.
    fn fix_scroll(&self, row: usize, row_len: f32) -> Option<f32> {
        let t = self.t();
        if !t.scroll_to_cursor || t.last_view_len <= 0.0 {
            return None;
        }
        let y = row as f32 * row_len;
        if y < t.last_scroll {
            Some(y)
        } else if y + row_len > t.last_scroll + t.last_view_len {
            Some(y + row_len - t.last_view_len)
        } else {
            None
        }
    }

    fn details(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let row_h = 26.0;
        let w = ui.available_width();
        // Narrow (dual pane): drop the Type column, then Date, to keep names readable.
        let [cd, ctp, cs] = self.cfg.col_widths;
        let c_type = if w < 640.0 { 0.0 } else { ctp };
        let c_date = if w < 420.0 { 0.0 } else { cd };
        let c_size = cs;
        let name_w = (w - c_date - c_type - c_size - 14.0).max(140.0);
        self.detail_cols.set([name_w, c_date, c_type, c_size]);
        let cols = [(SortKey::Name, name_w), (SortKey::Modified, c_date), (SortKey::Type, c_type), (SortKey::Size, c_size)];

        let (hr, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
        let mut x = hr.left();
        for (k, cw) in cols.into_iter().filter(|(_, cw)| *cw > 0.0) {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(cw, 28.0));
            let resp = ui.interact(r, Id::unique(("lwk_hdr", self.t().view_key(), k as u8)), Sense::click());
            let ht = hover_t(ui, resp.id, resp.hovered());
            let p = ui.painter();
            paint_hover(p, r.shrink(1.0), ht, 4, resp.is_pointer_button_down_on());
            let tx = if k == SortKey::Name { r.left() + 34.0 } else { r.left() + 10.0 };
            let sorted = self.cfg.sort_key == k;
            let color = if sorted { GOLD } else { lerp_color(TEXT_DIM, GOLD_LIGHT, ht) };
            let label = if k == SortKey::Type && self.t().loc.is_search() { "Folder" } else { k.label() };
            let galley = p.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), color);
            let gw = galley.size().x;
            p.galley(pos2(tx, r.center().y - galley.size().y / 2.0), galley, color);
            if sorted {
                let g = if self.cfg.sort_desc { glyph::ARROW_DOWN } else { glyph::ARROW_UP };
                p.text(pos2(tx + gw + 10.0, r.center().y), Align2::CENTER_CENTER, g, icon_font(9.0), GOLD);
            }
            p.line_segment([pos2(r.right(), r.top() + 7.0), pos2(r.right(), r.bottom() - 7.0)], Stroke::new(1.0, BORDER));
            if resp.clicked() {
                acts.push(Act::Sort(k));
            }
            // Drag the divider after a column to resize (the last one is the edge).
            if k != SortKey::Size {
                let grip = Rect::from_center_size(pos2(r.right(), r.center().y), vec2(8.0, 28.0));
                let g = ui.interact(grip, resp.id.with("resize"), Sense::drag());
                if g.hovered() || g.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    ui.painter().line_segment([grip.center_top(), grip.center_bottom()], Stroke::new(2.0, GOLD));
                }
                if g.dragged() {
                    let dx = g.drag_delta().x;
                    let cw = &mut self.cfg.col_widths;
                    match k {
                        // Widening the name takes room from the date column.
                        SortKey::Name => cw[0] -= dx,
                        SortKey::Modified => cw[0] += dx,
                        _ => cw[1] += dx,
                    }
                    for c in cw.iter_mut() {
                        *c = c.clamp(60.0, 420.0);
                    }
                }
                if g.drag_stopped() {
                    self.cfg.save();
                }
            }
            x += cw;
        }
        ui.painter().line_segment(
            [pos2(hr.left(), hr.bottom() - 1.0), pos2(hr.right(), hr.bottom() - 1.0)],
            Stroke::new(1.0, BORDER),
        );

        let n = self.t().view.len();
        let page = ((self.t().last_view_len / row_h) as usize).saturating_sub(1).max(1);
        let t = self.tm();
        t.step_h = 0;
        t.step_v = 1;
        t.page = page;
        let mut sa = ScrollArea::vertical().id_salt(("lwk_details", self.t().view_key())).auto_shrink([false, false]);
        if let Some(off) = self.t().cursor_pos().and_then(|p| self.fix_scroll(p, row_h)) {
            sa = sa.vertical_scroll_offset(off);
        }
        let out = sa.show_rows(ui, row_h, n, |ui, range| {
            for pos in range {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                self.item(ui, rect, pos, Layout::Row, name_w, acts);
            }
        });
        let t = self.tm();
        t.last_scroll = out.state.clamped_offset().y;
        t.last_view_len = out.inner_rect.height();
    }

    fn list_view(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let row_h = 26.0;
        let cw = 260.0;
        let h = (ui.available_height() - 18.0).max(row_h);
        let rpc = ((h / row_h).floor() as usize).max(1);
        let n = self.t().view.len();
        let ncols = n.div_ceil(rpc);
        let t = self.tm();
        t.step_h = rpc;
        t.step_v = 1;
        t.page = rpc;

        let mut sa = ScrollArea::horizontal().id_salt(("lwk_list", self.t().view_key())).auto_shrink([false, false]);
        if let Some(off) = self.t().cursor_pos().and_then(|p| self.fix_scroll(p / rpc, cw)) {
            sa = sa.horizontal_scroll_offset(off);
        }
        // A mouse wheel only scrolls vertically, so turn it sideways here.
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 && ui.rect_contains_pointer(ui.max_rect()) {
            sa = sa.horizontal_scroll_offset((self.t().last_scroll - wheel).max(0.0));
        }
        let out = sa.show_viewport(ui, |ui, vp| {
            let (rect, _) = ui.allocate_exact_size(vec2(ncols as f32 * cw, rpc as f32 * row_h), Sense::hover());
            let c0 = (vp.min.x / cw).floor().max(0.0) as usize;
            let c1 = ((vp.max.x / cw).ceil() as usize).min(ncols);
            for c in c0..c1 {
                for r in 0..rpc {
                    let pos = c * rpc + r;
                    if pos >= n {
                        break;
                    }
                    let cell = Rect::from_min_size(rect.min + vec2(c as f32 * cw, r as f32 * row_h), vec2(cw, row_h));
                    self.item(ui, cell, pos, Layout::Inline, 0.0, acts);
                }
            }
        });
        let t = self.tm();
        t.last_scroll = out.state.clamped_offset().x;
        t.last_view_len = out.inner_rect.width();
    }

    fn grid(&mut self, ui: &mut Ui, acts: &mut Vec<Act>, mode: ViewMode) {
        let (cell, layout) = match mode {
            ViewMode::SmallIcons => (vec2(230.0, 26.0), Layout::Inline),
            ViewMode::Tiles => (vec2(290.0, 66.0), Layout::Tile),
            ViewMode::MediumIcons => (vec2(108.0, 108.0), Layout::Icon(52.0)),
            ViewMode::LargeIcons => (vec2(144.0, 150.0), Layout::Icon(90.0)),
            _ => (vec2(212.0, 222.0), Layout::Icon(156.0)),
        };
        let avail = ui.available_width() - 14.0;
        let cols = ((avail / cell.x).floor() as usize).max(1);
        let stretch = matches!(layout, Layout::Icon(_));
        let cell_w = if stretch { avail / cols as f32 } else { cell.x };
        let n = self.t().view.len();
        let rows = n.div_ceil(cols);
        let page = cols * ((self.t().last_view_len / cell.y) as usize).max(1);
        let t = self.tm();
        t.step_h = 1;
        t.step_v = cols;
        t.page = page;

        let mut sa = ScrollArea::vertical().id_salt(("lwk_grid", self.t().view_key())).auto_shrink([false, false]);
        if let Some(off) = self.t().cursor_pos().and_then(|p| self.fix_scroll(p / cols, cell.y)) {
            sa = sa.vertical_scroll_offset(off);
        }
        let out = sa.show_rows(ui, cell.y, rows, |ui, range| {
            for r in range {
                let (row_rect, _) = ui.allocate_exact_size(vec2(cols as f32 * cell_w, cell.y), Sense::hover());
                for c in 0..cols {
                    let pos = r * cols + c;
                    if pos >= n {
                        break;
                    }
                    let rect = Rect::from_min_size(row_rect.min + vec2(c as f32 * cell_w, 0.0), vec2(cell_w, cell.y));
                    self.item(ui, rect, pos, layout, 0.0, acts);
                }
            }
        });
        let t = self.tm();
        t.last_scroll = out.state.clamped_offset().y;
        t.last_view_len = out.inner_rect.height();
    }

    /// One file or folder, in any layout. Handles hover glow, selection,
    /// clicks, drag and drop, and the right-click menu.
    fn item(&self, ui: &Ui, cell: Rect, pos: usize, layout: Layout, name_w: f32, acts: &mut Vec<Act>) {
        let t = self.t();
        let idx = t.view[pos] as usize;
        let e = &t.entries[idx];
        let rect = match layout {
            Layout::Row => cell.shrink2(vec2(2.0, 1.0)),
            Layout::Inline => cell.shrink2(vec2(2.0, 1.0)),
            _ => cell.shrink(3.0),
        };
        let id = Id::unique(("lwk_item", t.view_key(), idx));
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        self.item_rects.borrow_mut().push((self.active, idx, rect));
        let dir_path = if e.is_dir { t.path_of(idx) } else { None };
        let is_target = dir_path.as_ref().is_some_and(|d| self.drop_target(ui, &resp, rect, d, acts));
        let hovered = (resp.hovered() && self.drag.is_none()) || is_target;
        let ht = hover_t(ui, id, hovered);
        let selected = t.selected[idx];
        let p = ui.painter();
        let bar = matches!(layout, Layout::Row | Layout::Inline);
        if selected {
            paint_selected(p, rect, ht, 5, bar);
        } else {
            paint_hover(p, rect, ht, 5, resp.is_pointer_button_down_on() && self.drag.is_none());
            if t.cursor == Some(idx) {
                p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, BORDER), StrokeKind::Inside);
            }
        }

        let path_is_cut = !self.cut_set.is_empty() && t.path_of(idx).is_some_and(|pp| self.cut_set.contains(&pp));
        let fade = if path_is_cut { 0.45 } else { 1.0 };
        let base_text = if e.hidden() { TEXT_DIM } else { TEXT };
        let name_color = lerp_color(base_text, GOLD_LIGHT, ht * 0.7).gamma_multiply(fade);
        let renaming =
            t.rename.as_ref().is_some_and(|r| r.orig == e.name && e.dir.as_deref().is_none_or(|d| d == r.dir.as_path()));
        let cy = rect.center().y;
        let ext = e.ext();

        match layout {
            Layout::Row => {
                let ir = Rect::from_center_size(pos2(rect.left() + 18.0, cy), vec2(18.0, 18.0)).expand(ht * 1.0);
                paint_icon(p, ir, e.is_dir, ext, fade);
                if renaming {
                    *self.rename_rect.borrow_mut() = Some(Rect::from_min_max(
                        pos2(rect.left() + 30.0, rect.top()),
                        pos2(rect.left() + name_w - 8.0, rect.bottom()),
                    ));
                } else {
                    let g = elided(p, &e.name, 13.5, name_color, name_w - 44.0, 1, false);
                    p.galley(pos2(rect.left() + 32.0, cy - g.size().y / 2.0), g, name_color);
                }
                let small = FontId::proportional(12.5);
                let dim = lerp_color(TEXT_DIM, TEXT, ht * 0.5).gamma_multiply(fade);
                let [_, c_date, c_type, c_size] = self.detail_cols.get();
                let mut cx = cell.left() + name_w;
                if c_date > 0.0 {
                    p.text(pos2(cx + 10.0, cy), Align2::LEFT_CENTER, fsx::format_time(e.modified), small.clone(), dim);
                }
                cx += c_date;
                // In search results this column shows where each item is.
                let third = match (&t.loc, &e.dir) {
                    (Location::Search { root, .. }, Some(d)) => {
                        let rel = d.strip_prefix(root).unwrap_or(d);
                        if rel.as_os_str().is_empty() { ".".to_owned() } else { rel.display().to_string() }
                    }
                    _ => e.type_name(),
                };
                if c_type > 0.0 {
                    let tg = elided(p, &third, 12.5, dim, c_type - 16.0, 1, false);
                    p.galley(pos2(cx + 10.0, cy - tg.size().y / 2.0), tg, dim);
                }
                cx += c_type;
                let size_text = if e.is_dir {
                    match dir_path.as_ref().and_then(|d| self.sizes.get(d)) {
                        Some(SizeState::Done(b, _)) => fsx::format_size(*b),
                        Some(SizeState::Working) => "...".to_owned(),
                        None => String::new(),
                    }
                } else {
                    fsx::format_size(e.size)
                };
                let sc = if e.is_dir { GOLD_DARK } else { dim };
                p.text(pos2(cx + c_size - 12.0, cy), Align2::RIGHT_CENTER, size_text, small, sc);
            }
            Layout::Inline => {
                let ir = Rect::from_center_size(pos2(rect.left() + 16.0, cy), vec2(17.0, 17.0)).expand(ht * 1.0);
                paint_icon(p, ir, e.is_dir, ext, fade);
                if renaming {
                    *self.rename_rect.borrow_mut() = Some(Rect::from_min_max(pos2(rect.left() + 28.0, rect.top()), rect.max));
                } else {
                    let g = elided(p, &e.name, 13.5, name_color, rect.width() - 40.0, 1, false);
                    p.galley(pos2(rect.left() + 30.0, cy - g.size().y / 2.0), g, name_color);
                }
            }
            Layout::Tile => {
                let icon = 46.0 * (1.0 + 0.05 * ht);
                let ir = Rect::from_center_size(pos2(rect.left() + 8.0 + 23.0, cy), vec2(icon, icon));
                self.icon_or_thumb(p, ir, idx, e.is_dir, ext, fade, 96);
                let tx = rect.left() + 66.0;
                let tw = rect.right() - tx - 6.0;
                let top = rect.top() + 8.0;
                if renaming {
                    *self.rename_rect.borrow_mut() = Some(Rect::from_min_size(pos2(tx - 4.0, top - 2.0), vec2(tw + 4.0, 22.0)));
                } else {
                    let name = elided(p, &e.name, 13.5, name_color, tw, 1, false);
                    p.galley(pos2(tx, top), name, name_color);
                }
                let dim = TEXT_DIM.gamma_multiply(fade);
                let kind = elided(p, &e.type_name(), 12.0, dim, tw, 1, false);
                p.galley(pos2(tx, top + 19.0), kind, dim);
                if !e.is_dir {
                    p.text(pos2(tx, top + 36.0), Align2::LEFT_TOP, fsx::format_size(e.size), FontId::proportional(12.0), dim);
                }
            }
            Layout::Icon(icon) => {
                // Icons grow a little under the mouse, so the hover is obvious.
                let s = icon * (1.0 + 0.06 * ht);
                let ir = Rect::from_center_size(pos2(rect.center().x, rect.top() + 6.0 + icon / 2.0), vec2(s, s));
                self.icon_or_thumb(p, ir, idx, e.is_dir, ext, fade, if icon >= 80.0 { 192 } else { 96 });
                let ty = rect.top() + icon + 12.0;
                if renaming {
                    *self.rename_rect.borrow_mut() =
                        Some(Rect::from_min_size(pos2(rect.left() + 2.0, ty - 2.0), vec2(rect.width() - 4.0, 24.0)));
                } else {
                    let g = elided(p, &e.name, 13.0, name_color, rect.width() - 10.0, 2, true);
                    p.galley(pos2(rect.center().x, ty), g, name_color);
                }
            }
        }

        // Events
        if resp.double_clicked() {
            acts.push(Act::Open(idx));
        } else if resp.clicked() {
            let m = ui.input(|i| i.modifiers);
            acts.push(Act::Click { idx, ctrl: m.command, shift: m.shift });
        }
        if resp.middle_clicked() {
            if let Some(d) = &dir_path {
                acts.push(Act::GoNewTab(Location::Folder(d.clone())));
            }
        }
        if resp.drag_started() {
            acts.push(Act::DragStart(idx));
        }
        if resp.secondary_clicked() {
            acts.push(Act::RightSel(idx));
        }
        resp.context_menu(|ui| self.item_menu(ui, idx, acts));
    }

    fn item_menu(&self, ui: &mut Ui, idx: usize, acts: &mut Vec<Act>) {
        let t = self.t();
        let Some(path) = t.path_of(idx) else { return };
        let e = &t.entries[idx];
        let multi = t.selected.get(idx).copied().unwrap_or(false) && t.selected_indices().nth(1).is_some();
        if menu_item(ui, glyph::OPEN, "Open", "Enter") {
            acts.push(Act::Open(idx));
            ui.close();
        }
        if t.loc.is_search() && menu_item(ui, glyph::FOLDER, "Open file location", "") {
            acts.push(Act::OpenLocation(path.clone()));
            ui.close();
        }
        if e.is_dir {
            if menu_item(ui, glyph::NEW_TAB, "Open in new tab", "Middle click") {
                acts.push(Act::GoNewTab(Location::Folder(path.clone())));
                ui.close();
            }
            if menu_item(ui, glyph::NEW_WINDOW, "Open in new window", "") {
                acts.push(Act::NewWindow(path.clone()));
                ui.close();
            }
        } else {
            if menu_item(ui, glyph::OPEN_WITH, "Open with...", "") {
                acts.push(Act::OpenPath(path.clone(), Some("openas")));
                ui.close();
            }
            if matches!(e.ext(), "exe" | "bat" | "cmd" | "msi" | "ps1" | "com")
                && menu_item(ui, glyph::SHIELD, "Run as administrator", "")
            {
                acts.push(Act::OpenPath(path.clone(), Some("runas")));
                ui.close();
            }
        }
        ui.separator();
        if menu_item(ui, glyph::CUT, "Cut", "Ctrl+X") {
            acts.push(Act::Cut);
            ui.close();
        }
        if menu_item(ui, glyph::COPY, "Copy", "Ctrl+C") {
            acts.push(Act::Copy);
            ui.close();
        }
        if e.is_dir && menu_item_enabled(ui, glyph::PASTE, "Paste into folder", "", winshell::has_files()) {
            acts.push(Act::Paste(Some(path.clone())));
            ui.close();
        }
        if multi && menu_item(ui, glyph::RENAME, "Rename all...", "F2") {
            acts.push(Act::BulkRename);
            ui.close();
        }
        if self.dual {
            if menu_item(ui, glyph::COPY, "Copy to other pane", "") {
                acts.push(Act::ToOtherPane(false));
                ui.close();
            }
            if menu_item(ui, glyph::MOVE, "Move to other pane", "") {
                acts.push(Act::ToOtherPane(true));
                ui.close();
            }
        }
        if menu_item(ui, glyph::ZIP, "Compress to ZIP", "") {
            acts.push(Act::Compress(t.paths_for(idx)));
            ui.close();
        }
        if !e.is_dir
            && matches!(e.ext(), "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "cab")
            && menu_item(ui, glyph::EXTRACT, "Extract here", "")
        {
            acts.push(Act::Extract(path.clone()));
            ui.close();
        }
        if !multi && menu_item(ui, glyph::RENAME, "Rename", "F2") {
            acts.push(Act::StartRename(idx));
            ui.close();
        }
        if menu_item(ui, glyph::DELETE, "Delete", "Del") {
            acts.push(Act::Delete { permanent: false });
            ui.close();
        }
        if menu_item(ui, glyph::DELETE_FOREVER, "Delete permanently", "Shift+Del") {
            acts.push(Act::Delete { permanent: true });
            ui.close();
        }
        ui.separator();
        if e.is_dir {
            crate::app::pin_item(ui, &path, self.cfg.pinned.contains(&path), acts);
            if menu_item(ui, glyph::SIZE, "Calculate size", "") {
                acts.push(Act::CalcSize(path.clone()));
                ui.close();
            }
        }
        if menu_item(ui, glyph::COPY_PATH, "Copy path", "Ctrl+Shift+C") {
            acts.push(Act::CopyText(self.paths_text(t.paths_for(idx))));
            ui.close();
        }
        let term_dir = if e.is_dir { path.clone() } else { path.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
        if menu_item(ui, glyph::TERMINAL, "Open terminal here", "") {
            acts.push(Act::Terminal(term_dir));
            ui.close();
        }
        if menu_item(ui, glyph::MORE, "Show more options", "Shift+F10") {
            acts.push(Act::ShellMenu(t.paths_for(idx)));
            ui.close();
        }
        if menu_item(ui, glyph::EXPLORER, "Show in Windows Explorer", "") {
            acts.push(Act::ShowInExplorer(path.clone()));
            ui.close();
        }
        ui.separator();
        if menu_item(ui, glyph::INFO, "Properties", "Alt+Enter") {
            acts.push(Act::Props(path));
            ui.close();
        }
    }

    fn background_menu(&self, ui: &mut Ui, dir: &std::path::Path, pinned: bool, acts: &mut Vec<Act>) {
        ui.menu_button("View", |ui| {
            for v in ViewMode::ALL {
                if check_item(ui, self.cfg.view == v, v.label()) {
                    acts.push(Act::SetView(v));
                    ui.close();
                }
            }
        });
        ui.menu_button("Sort by", |ui| {
            for k in SortKey::ALL {
                if check_item(ui, self.cfg.sort_key == k, k.label()) {
                    if self.cfg.sort_key != k {
                        acts.push(Act::Sort(k));
                    }
                    ui.close();
                }
            }
            ui.separator();
            if check_item(ui, !self.cfg.sort_desc, "Ascending") {
                acts.push(Act::SortDesc(false));
                ui.close();
            }
            if check_item(ui, self.cfg.sort_desc, "Descending") {
                acts.push(Act::SortDesc(true));
                ui.close();
            }
        });
        if menu_item(ui, glyph::REFRESH, "Refresh", "F5") {
            acts.push(Act::Refresh);
            ui.close();
        }
        ui.separator();
        if menu_item_enabled(ui, glyph::PASTE, "Paste", "Ctrl+V", winshell::has_files()) {
            acts.push(Act::Paste(None));
            ui.close();
        }
        if menu_item(ui, glyph::UNDO, "Undo", "Ctrl+Z") {
            acts.push(Act::Undo);
            ui.close();
        }
        ui.separator();
        if menu_item(ui, glyph::FOLDER, "New folder", "Ctrl+Shift+N") {
            acts.push(Act::NewFolder);
            ui.close();
        }
        if menu_item(ui, glyph::DOCUMENT, "New text document", "") {
            acts.push(Act::NewTextFile);
            ui.close();
        }
        ui.separator();
        if menu_item(ui, glyph::SELECT_ALL, "Select all", "Ctrl+A") {
            acts.push(Act::SelectAll);
            ui.close();
        }
        crate::app::pin_item(ui, dir, pinned, acts);
        if menu_item(ui, glyph::TERMINAL, "Open terminal here", "") {
            acts.push(Act::Terminal(dir.to_path_buf()));
            ui.close();
        }
        if menu_item(ui, glyph::COPY_PATH, "Copy folder path", "") {
            acts.push(Act::CopyText(dir.display().to_string()));
            ui.close();
        }
        if menu_item(ui, glyph::MORE, "Show more options", "Shift+F10") {
            acts.push(Act::ShellMenuBg(dir.to_path_buf()));
            ui.close();
        }
        if menu_item(ui, glyph::EXPLORER, "Open in Windows Explorer", "") {
            acts.push(Act::OpenPath(dir.to_path_buf(), Some("explore")));
            ui.close();
        }
        ui.separator();
        if menu_item(ui, glyph::INFO, "Properties", "") {
            acts.push(Act::Props(dir.to_path_buf()));
            ui.close();
        }
    }

    fn this_pc(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(10.0);
            page_title(ui, "Quick access");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for k in &self.known {
                    let (rect, resp) = ui.allocate_exact_size(vec2(210.0, 58.0), Sense::click());
                    let target = self.drop_target(ui, &resp, rect, &k.path, acts);
                    let t = hover_t(ui, resp.id, resp.hovered() || target);
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), SURFACE);
                    paint_hover(p, rect, t, 8, resp.is_pointer_button_down_on());
                    let gs = 20.0 + 2.0 * t;
                    p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::CENTER_CENTER, k.glyph, icon_font(gs), lerp_color(GOLD, GOLD_LIGHT, t));
                    p.text(pos2(rect.left() + 50.0, rect.top() + 19.0), Align2::LEFT_CENTER, k.name, FontId::proportional(14.0), lerp_color(TEXT, GOLD_LIGHT, t));
                    let sub = elided(p, &k.path.display().to_string(), 11.5, TEXT_DIM, rect.width() - 60.0, 1, false);
                    p.galley(pos2(rect.left() + 50.0, rect.top() + 31.0), sub, TEXT_DIM);
                    let loc = Location::Folder(k.path.clone());
                    if resp.middle_clicked() {
                        acts.push(Act::GoNewTab(loc));
                    } else if resp.clicked() {
                        acts.push(Act::Go(loc));
                    }
                    let pinned = self.cfg.pinned.contains(&k.path);
                    resp.context_menu(|ui| folder_menu(ui, &k.path, pinned, acts));
                }
            });
            // Recently visited folders (not the ones already above).
            let recent: Vec<std::path::PathBuf> = self
                .cfg
                .recent
                .iter()
                .filter(|p| !self.known.iter().any(|k| &k.path == *p) && p.parent().is_some())
                .take(8)
                .cloned()
                .collect();
            if !recent.is_empty() {
                ui.add_space(22.0);
                page_title(ui, "Recent folders");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for path in &recent {
                        let (rect, resp) = ui.allocate_exact_size(vec2(210.0, 46.0), Sense::click());
                        let target = self.drop_target(ui, &resp, rect, path, acts);
                        let t = hover_t(ui, resp.id, resp.hovered() || target);
                        let p = ui.painter();
                        p.rect_filled(rect, CornerRadius::same(8), SURFACE);
                        paint_hover(p, rect, t, 8, resp.is_pointer_button_down_on());
                        icons::paint(p, Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(24.0, 24.0)), true, "");
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let ng = elided(p, &name, 13.5, lerp_color(TEXT, GOLD_LIGHT, t), rect.width() - 56.0, 1, false);
                        p.galley(pos2(rect.left() + 44.0, rect.top() + 7.0), ng, TEXT);
                        let parent = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
                        let pg = elided(p, &parent, 11.0, TEXT_DIM, rect.width() - 56.0, 1, false);
                        p.galley(pos2(rect.left() + 44.0, rect.top() + 25.0), pg, TEXT_DIM);
                        let loc = Location::Folder(path.clone());
                        if resp.middle_clicked() {
                            acts.push(Act::GoNewTab(loc));
                        } else if resp.clicked() {
                            acts.push(Act::Go(loc));
                        }
                        let pinned = self.cfg.pinned.contains(path);
                        resp.on_hover_text(path.display().to_string()).context_menu(|ui| folder_menu(ui, path, pinned, acts));
                    }
                });
            }
            ui.add_space(22.0);
            page_title(ui, "Devices and drives");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for d in &self.drives {
                    let (rect, resp) = ui.allocate_exact_size(vec2(300.0, 78.0), Sense::click());
                    let target = self.drop_target(ui, &resp, rect, &d.root, acts);
                    let t = hover_t(ui, resp.id, resp.hovered() || target);
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), SURFACE);
                    paint_hover(p, rect, t, 8, resp.is_pointer_button_down_on());
                    let gs = 30.0 + 3.0 * t;
                    p.text(pos2(rect.left() + 32.0, rect.center().y), Align2::CENTER_CENTER, drive_glyph(d.kind), icon_font(gs), lerp_color(GOLD, GOLD_LIGHT, t));
                    let tx = rect.left() + 62.0;
                    p.text(pos2(tx, rect.top() + 20.0), Align2::LEFT_CENTER, d.display(), FontId::proportional(14.0), lerp_color(TEXT, GOLD_LIGHT, t));
                    let bar = Rect::from_min_size(pos2(tx, rect.top() + 36.0), vec2(rect.right() - tx - 16.0, 6.0));
                    usage_bar(p, bar, d);
                    if d.total > 0 {
                        let txt = format!("{} free of {}", fsx::format_size(d.free), fsx::format_size(d.total));
                        p.text(pos2(tx, rect.top() + 57.0), Align2::LEFT_CENTER, txt, FontId::proportional(12.0), TEXT_DIM);
                    }
                    let loc = Location::Folder(d.root.clone());
                    if resp.middle_clicked() {
                        acts.push(Act::GoNewTab(loc));
                    } else if resp.clicked() {
                        acts.push(Act::Go(loc));
                    }
                    let pinned = self.cfg.pinned.contains(&d.root);
                    resp.context_menu(|ui| folder_menu(ui, &d.root, pinned, acts));
                }
            });
        });
    }

    pub fn preview_pane(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // Decide what to preview: the item under the cursor, if selected.
        let target = {
            let t = self.t();
            t.cursor.filter(|&c| t.selected.get(c).copied().unwrap_or(false)).and_then(|c| {
                let e = &t.entries[c];
                t.path_of(c).map(|p| (p, e.is_dir, e.ext().to_owned(), e.name.clone(), e.type_name(), e.size, e.modified))
            })
        };
        match &target {
            Some((p, is_dir, ext, ..)) => self.preview.request(p.clone(), *is_dir, ext, &self.ctx),
            None => self.preview.clear(),
        }
        egui::Panel::right("preview")
            .resizable(true)
            .default_size(300.0)
            .size_range(220.0..=560.0)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(egui::Margin::same(14)))
            .show(ui, |ui| {
                let Some((path, is_dir, ext, name, kind, size, modified)) = target else {
                    centered_note(ui, glyph::PREVIEW, "Select a file to preview it");
                    return;
                };
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let w = ui.available_width();
                    match &self.preview.state {
                        PState::Image(tex, _) => {
                            let s = tex.resolution_vec2();
                            let scale = (w / s.x).min(320.0 / s.y).min(1.0);
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(tex.id(), s * scale)).corner_radius(6));
                        }
                        _ => {
                            // Videos and PDFs: use the Windows thumbnail.
                            let key = (path.clone(), 256);
                            let thumb = if self.cfg.thumbnails && !is_dir && has_thumbnail(&ext) {
                                match self.thumbs.get(&key) {
                                    Some(Some(tex)) => Some(tex.clone()),
                                    Some(None) => None,
                                    None => {
                                        self.thumb_wanted.borrow_mut().push(key);
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            if let Some(tex) = thumb {
                                let s = tex.resolution_vec2();
                                let scale = (w / s.x).min(320.0 / s.y).min(1.0);
                                ui.add(egui::Image::new(egui::load::SizedTexture::new(tex.id(), s * scale)).corner_radius(6));
                            } else {
                                let (r, _) = ui.allocate_exact_size(vec2(w, 120.0), Sense::hover());
                                icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(96.0, 96.0)), is_dir, &ext);
                            }
                        }
                    }
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(&name).size(16.0).color(TEXT));
                    ui.label(egui::RichText::new(&kind).size(12.5).color(TEXT_DIM));
                    ui.add_space(8.0);
                    let row = |ui: &mut Ui, k: &str, v: String| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(k).size(12.5).color(TEXT_DIM));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(egui::RichText::new(v).size(12.5).color(TEXT));
                            });
                        });
                    };
                    if !is_dir {
                        row(ui, "Size", fsx::format_size(size));
                    }
                    row(ui, "Modified", fsx::format_time(modified));
                    match &self.preview.state {
                        PState::Image(_, [iw, ih]) => row(ui, "Dimensions", format!("{iw} x {ih}")),
                        PState::Folder { files, folders } => row(ui, "Contains", format!("{files} files, {folders} folders")),
                        _ => {}
                    }
                    if is_dir {
                        match self.sizes.get(&path) {
                            Some(SizeState::Done(b, f)) => row(ui, "Total size", format!("{} in {f} files", fsx::format_size(*b))),
                            Some(SizeState::Working) => {
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                    spinner(ui, r.center(), 6.0);
                                    ui.label(egui::RichText::new("Calculating size...").size(12.5).color(GOLD));
                                });
                            }
                            None => {
                                ui.add_space(4.0);
                                if dialog_btn(ui, "Calculate size", false).clicked() {
                                    acts.push(Act::CalcSize(path.clone()));
                                }
                            }
                        }
                    }
                    ui.add_space(10.0);
                    match &self.preview.state {
                        PState::Loading => {
                            let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
                            spinner(ui, r.center(), 10.0);
                        }
                        PState::Text(text, cut) => {
                            egui::Frame::new().fill(BG).corner_radius(6).inner_margin(8).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new(text.as_str()).monospace().size(11.5).color(TEXT));
                                if *cut {
                                    ui.label(egui::RichText::new("(showing the start of the file)").size(11.0).color(TEXT_DIM));
                                }
                            });
                        }
                        PState::Error(e) => {
                            ui.label(egui::RichText::new(e).size(12.0).color(DANGER));
                        }
                        _ => {}
                    }
                });
            });
    }
}

impl App {
    /// Draws the Windows thumbnail when there is one (photos, videos, PDFs),
    /// otherwise the normal icon. Missing thumbnails are requested in the
    /// background and appear when ready.
    fn icon_or_thumb(&self, p: &Painter, rect: Rect, idx: usize, is_dir: bool, ext: &str, fade: f32, px: i32) {
        if self.cfg.thumbnails && !is_dir && has_thumbnail(ext) {
            if let Some(path) = self.t().path_of(idx) {
                let key = (path, px);
                match self.thumbs.get(&key) {
                    Some(Some(tex)) => {
                        let s = tex.resolution_vec2();
                        let scale = (rect.width() / s.x).min(rect.height() / s.y);
                        let r = Rect::from_center_size(rect.center(), s * scale);
                        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                        p.image(tex.id(), r, uv, Color32::WHITE.gamma_multiply(fade));
                        p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, BORDER), StrokeKind::Outside);
                        return;
                    }
                    Some(None) => {}
                    None => self.thumb_wanted.borrow_mut().push(key),
                }
            }
        }
        paint_icon(p, rect, is_dir, ext, fade);
    }
}

fn has_thumbnail(ext: &str) -> bool {
    matches!(icons::category(ext), icons::Cat::Image | icons::Cat::Video | icons::Cat::Pdf)
}

fn paint_icon(p: &Painter, rect: Rect, is_dir: bool, ext: &str, fade: f32) {
    if fade >= 1.0 {
        icons::paint(p, rect, is_dir, ext);
    } else {
        // Cut items look faded, like in Explorer.
        let mut faded = p.clone();
        faded.multiply_opacity(fade);
        icons::paint(&faded, rect, is_dir, ext);
    }
}

pub fn drive_glyph(kind: DriveKind) -> &'static str {
    match kind {
        DriveKind::Removable => glyph::USB,
        DriveKind::Network => glyph::NETWORK,
        DriveKind::Optical => glyph::DISC,
        _ => glyph::DRIVE,
    }
}

pub fn usage_bar(p: &Painter, bar: Rect, d: &Drive) {
    p.rect_filled(bar, CornerRadius::same(3), BORDER);
    if d.total > 0 {
        let used = 1.0 - d.free as f32 / d.total as f32;
        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * used.clamp(0.0, 1.0), bar.height()));
        p.rect_filled(fill, CornerRadius::same(3), if used > 0.9 { DANGER } else { GOLD });
    }
}

fn page_title(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(text).color(TEXT).size(17.0));
    });
    ui.add_space(8.0);
}

pub fn centered_note(ui: &mut Ui, g: &str, text: &str) {
    let rect = ui.max_rect();
    let p = ui.painter();
    p.text(rect.center() - vec2(0.0, 30.0), Align2::CENTER_CENTER, g, icon_font(34.0), GOLD_DARK);
    p.text(rect.center() + vec2(0.0, 14.0), Align2::CENTER_TOP, text, FontId::proportional(14.0), TEXT_DIM);
}
