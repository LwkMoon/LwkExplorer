use std::collections::HashSet;
use std::path::{Component, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontId, Galley, Id, Key, Margin, Painter, PointerButton, Rect,
    Response, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use crate::config::{Config, SortKey, ViewMode};
use crate::fsx::{self, Drive, DriveKind, Entry, KnownFolder, LoadMsg, SysMsg};
use crate::glyph;
use crate::icons;
use crate::theme::{self, *};

const FILTER_ID: &str = "lwk_filter";
const ADDR_ID: &str = "lwk_addr";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Location {
    ThisPc,
    Folder(PathBuf),
}

impl Location {
    fn text(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_owned(),
            Location::Folder(p) => p.display().to_string(),
        }
    }

    fn short_name(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_owned(),
            Location::Folder(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
        }
    }
}

/// Things the UI asks for while drawing. Applied after the frame is laid out,
/// so drawing code only needs shared access to the app state.
enum Act {
    Click { idx: usize, ctrl: bool, shift: bool },
    Open(usize),
    RightSel(usize),
    Go(Location),
    OpenPath(PathBuf, Option<&'static str>),
    Pin(PathBuf),
    Unpin(PathBuf),
    CopyText(String),
    Terminal(PathBuf),
    Props(PathBuf),
    ClearSel,
    Sort(SortKey),
    SortDesc(bool),
    SetView(ViewMode),
    ToggleHidden,
    Back,
    Forward,
    Up,
    Refresh,
    EditAddress,
}

pub struct App {
    cfg: Config,
    ctx: egui::Context,

    loc: Location,
    back: Vec<Location>,
    fwd: Vec<Location>,
    /// Changes on every navigation; keys scroll state and item ids.
    nav_id: u64,
    /// Changes on every load; stale results from older loads are dropped.
    generation: u64,

    entries: Vec<Entry>,
    /// Visible entries (indices into `entries`), filtered and sorted.
    view: Vec<u32>,
    selected: Vec<bool>,
    cursor: Option<usize>,
    anchor: Option<usize>,

    loading: bool,
    load_error: Option<String>,
    load_started: Instant,
    load_ms: Option<f32>,
    view_dirty: bool,
    reselect: HashSet<String>,

    tx: Sender<(u64, LoadMsg)>,
    rx: Receiver<(u64, LoadMsg)>,
    sys_tx: Sender<SysMsg>,
    sys_rx: Receiver<SysMsg>,
    drives: Vec<Drive>,
    known: Vec<KnownFolder>,

    filter: String,
    applied_filter: String,
    addr_editing: bool,
    addr_text: String,
    addr_focus: bool,
    focus_filter: bool,

    scroll_to_cursor: bool,
    last_scroll: f32,
    last_view_len: f32,
    step_h: usize,
    step_v: usize,
    page: usize,

    typeahead: String,
    typeahead_at: Instant,
    status_msg: Option<(String, Instant)>,

    /// LWK_BENCH=1: close right after the first frames are on screen, used to
    /// measure startup time from outside.
    bench: bool,
    frames: u32,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        crate::bench::mark("theme and fonts");
        let (tx, rx) = channel();
        let (sys_tx, sys_rx) = channel();
        fsx::spawn_sys(sys_tx.clone(), cc.egui_ctx.clone(), true);
        let mut app = Self {
            cfg: Config::load(),
            ctx: cc.egui_ctx.clone(),
            loc: start.map(Location::Folder).unwrap_or(Location::ThisPc),
            back: Vec::new(),
            fwd: Vec::new(),
            nav_id: 0,
            generation: 0,
            entries: Vec::new(),
            view: Vec::new(),
            selected: Vec::new(),
            cursor: None,
            anchor: None,
            loading: false,
            load_error: None,
            load_started: Instant::now(),
            load_ms: None,
            view_dirty: false,
            reselect: HashSet::new(),
            tx,
            rx,
            sys_tx,
            sys_rx,
            drives: Vec::new(),
            known: Vec::new(),
            filter: String::new(),
            applied_filter: String::new(),
            addr_editing: false,
            addr_text: String::new(),
            addr_focus: false,
            focus_filter: false,
            scroll_to_cursor: false,
            last_scroll: 0.0,
            last_view_len: 0.0,
            step_h: 0,
            step_v: 1,
            page: 10,
            typeahead: String::new(),
            typeahead_at: Instant::now(),
            status_msg: None,
            bench: crate::bench::enabled(),
            frames: 0,
        };
        app.load(true);
        crate::bench::mark("app state ready");
        app
    }

    // -----------------------------------------------------------------------
    // Navigation and loading

    fn load(&mut self, new_place: bool) {
        self.generation += 1;
        if new_place {
            self.nav_id += 1;
            self.filter.clear();
            self.applied_filter.clear();
            self.last_scroll = 0.0;
        }
        self.entries.clear();
        self.view.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.load_error = None;
        self.load_ms = None;
        self.typeahead.clear();
        self.addr_editing = false;
        self.addr_text = self.loc.text();
        self.ctx.send_viewport_cmd(ViewportCommand::Title(format!("{} - LwkExplorer", self.loc.short_name())));
        match &self.loc {
            Location::ThisPc => {
                self.loading = false;
                fsx::spawn_sys(self.sys_tx.clone(), self.ctx.clone(), false);
            }
            Location::Folder(p) => {
                self.loading = true;
                self.load_started = Instant::now();
                fsx::spawn_list(p.clone(), self.generation, self.tx.clone(), self.ctx.clone());
            }
        }
    }

    fn go(&mut self, loc: Location) {
        if loc == self.loc {
            self.refresh();
            return;
        }
        let old = std::mem::replace(&mut self.loc, loc);
        self.remember_child(&old);
        self.back.push(old);
        self.fwd.clear();
        self.load(true);
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            let old = std::mem::replace(&mut self.loc, prev);
            self.remember_child(&old);
            self.fwd.push(old);
            self.load(true);
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.fwd.pop() {
            let old = std::mem::replace(&mut self.loc, next);
            self.remember_child(&old);
            self.back.push(old);
            self.load(true);
        }
    }

    fn go_up(&mut self) {
        if let Location::Folder(p) = &self.loc {
            let target = match p.parent() {
                Some(parent) => Location::Folder(parent.to_path_buf()),
                None => Location::ThisPc,
            };
            self.go(target);
        }
    }

    /// When leaving a folder for its parent, select it again in the parent.
    fn remember_child(&mut self, old: &Location) {
        self.reselect.clear();
        if let (Location::Folder(old), Location::Folder(new)) = (old, &self.loc) {
            if old.parent() == Some(new.as_path()) {
                if let Some(name) = old.file_name() {
                    self.reselect.insert(name.to_string_lossy().into_owned());
                }
            }
        }
    }

    fn refresh(&mut self) {
        self.reselect = self.selected_indices().map(|i| self.entries[i].name.clone()).collect();
        self.load(false);
    }

    fn pump(&mut self) {
        while let Ok((generation, msg)) = self.rx.try_recv() {
            if generation != self.generation {
                continue;
            }
            match msg {
                LoadMsg::Batch(mut batch) => {
                    self.entries.append(&mut batch);
                    self.selected.resize(self.entries.len(), false);
                    self.view_dirty = true;
                }
                LoadMsg::Done(err) => {
                    self.loading = false;
                    self.load_error = err;
                    self.load_ms = Some(self.load_started.elapsed().as_secs_f32() * 1000.0);
                    self.view_dirty = true;
                    if !self.reselect.is_empty() {
                        for (i, e) in self.entries.iter().enumerate() {
                            if self.reselect.contains(&e.name) {
                                self.selected[i] = true;
                                if self.cursor.is_none() {
                                    self.cursor = Some(i);
                                    self.anchor = Some(i);
                                }
                            }
                        }
                        self.reselect.clear();
                        self.scroll_to_cursor = true;
                    }
                }
            }
        }
        while let Ok(msg) = self.sys_rx.try_recv() {
            match msg {
                SysMsg::Known(k) => self.known = k,
                SysMsg::Drives(d) => self.drives = d,
            }
        }
        if self.view_dirty {
            self.rebuild_view();
        }
    }

    fn rebuild_view(&mut self) {
        self.view_dirty = false;
        self.applied_filter = self.filter.clone();
        let needle = self.filter.to_lowercase();
        let show_hidden = self.cfg.show_hidden;
        let es = &self.entries;
        self.view = (0..es.len() as u32)
            .filter(|&i| {
                let e = &es[i as usize];
                (show_hidden || !e.hidden()) && (needle.is_empty() || e.lower.contains(&needle))
            })
            .collect();
        let key = self.cfg.sort_key;
        let desc = self.cfg.sort_desc;
        self.view.sort_unstable_by(|&a, &b| {
            let (a, b) = (&es[a as usize], &es[b as usize]);
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let ord = match key {
                    SortKey::Name => std::cmp::Ordering::Equal,
                    SortKey::Modified => a.modified.cmp(&b.modified),
                    SortKey::Size => a.size.cmp(&b.size),
                    SortKey::Type => a.ext().cmp(b.ext()),
                }
                .then_with(|| fsx::natural_cmp(&a.lower, &b.lower));
                if desc { ord.reverse() } else { ord }
            })
        });
    }

    fn path_of(&self, idx: usize) -> Option<PathBuf> {
        match &self.loc {
            Location::Folder(dir) => self.entries.get(idx).map(|e| dir.join(&e.name)),
            Location::ThisPc => None,
        }
    }

    fn open_idx(&mut self, idx: usize) {
        let Some(path) = self.path_of(idx) else { return };
        if self.entries[idx].is_dir {
            self.go(Location::Folder(path));
        } else {
            self.flash(format!("Opening {}", self.entries[idx].name));
            fsx::shell_open(&path, None);
        }
    }

    fn flash(&mut self, msg: String) {
        self.status_msg = Some((msg, Instant::now()));
        self.ctx.request_repaint_after(Duration::from_secs(4));
    }

    // -----------------------------------------------------------------------
    // Selection

    fn selected_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.view.iter().map(|&i| i as usize).filter(|&i| self.selected[i])
    }

    fn pos_of(&self, idx: usize) -> Option<usize> {
        self.view.iter().position(|&v| v as usize == idx)
    }

    fn cursor_pos(&self) -> Option<usize> {
        self.cursor.and_then(|c| self.pos_of(c))
    }

    fn select_only(&mut self, idx: usize) {
        self.selected.fill(false);
        self.selected[idx] = true;
        self.cursor = Some(idx);
        self.anchor = Some(idx);
    }

    fn select_range(&mut self, to_pos: usize, additive: bool) {
        let from = self.anchor.and_then(|a| self.pos_of(a)).unwrap_or(to_pos);
        if !additive {
            self.selected.fill(false);
        }
        for p in from.min(to_pos)..=from.max(to_pos) {
            self.selected[self.view[p] as usize] = true;
        }
        self.cursor = Some(self.view[to_pos] as usize);
        if self.anchor.is_none() {
            self.anchor = self.cursor;
        }
    }

    fn move_to(&mut self, pos: usize, shift: bool, ctrl: bool) {
        let idx = self.view[pos] as usize;
        if shift {
            self.select_range(pos, ctrl);
        } else if ctrl {
            self.cursor = Some(idx);
        } else {
            self.select_only(idx);
        }
        self.scroll_to_cursor = true;
    }

    fn move_by(&mut self, delta: isize, shift: bool, ctrl: bool) {
        let n = self.view.len();
        if n == 0 {
            return;
        }
        let pos = match self.cursor_pos() {
            None => 0,
            Some(p) => (p as isize + delta).clamp(0, n as isize - 1) as usize,
        };
        self.move_to(pos, shift, ctrl);
    }

    fn type_ahead(&mut self, text: &str) {
        if self.typeahead_at.elapsed() > Duration::from_millis(900) {
            self.typeahead.clear();
        }
        self.typeahead_at = Instant::now();
        let text = text.to_lowercase();
        if self.typeahead.is_empty() && text.trim().is_empty() {
            return;
        }
        self.typeahead.push_str(&text);
        let n = self.view.len();
        if n == 0 {
            return;
        }
        let find = |app: &Self, needle: &str, start: usize| {
            (0..n).map(|k| (start + k) % n).find(|&p| app.entries[app.view[p] as usize].lower.starts_with(needle))
        };
        let cur = self.cursor_pos();
        let single = self.typeahead.chars().count() == 1;
        let start = cur.map(|p| if single { p + 1 } else { p }).unwrap_or(0);
        let mut hit = find(self, &self.typeahead, start);
        if hit.is_none() {
            // Pressing the same letter again cycles through matches.
            let mut chars = self.typeahead.chars();
            if let Some(first) = chars.next() {
                if chars.all(|c| c == first) {
                    hit = find(self, &first.to_string(), cur.map_or(0, |p| p + 1));
                }
            }
        }
        if let Some(p) = hit {
            self.move_to(p, false, false);
        }
    }

    // -----------------------------------------------------------------------
    // Keyboard

    fn handle_keys(&mut self, ui: &Ui) {
        let focused = ui.ctx().memory(|m| m.focused());
        let filter_id = Id::unique(FILTER_ID);
        let addr_id = Id::unique(ADDR_ID);
        let typing = focused == Some(filter_id) || focused == Some(addr_id);
        let in_filter = focused == Some(filter_id);

        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    match key {
                        Key::F5 => self.refresh(),
                        Key::L if m.command => self.start_address_edit(),
                        Key::D if m.alt => self.start_address_edit(),
                        Key::F if m.command => self.focus_filter = true,
                        Key::ArrowLeft if m.alt => self.go_back(),
                        Key::ArrowRight if m.alt => self.go_forward(),
                        Key::ArrowUp if m.alt => self.go_up(),
                        _ if typing => {
                            if in_filter {
                                match key {
                                    Key::Escape => {
                                        self.filter.clear();
                                        ui.ctx().memory_mut(|mem| mem.surrender_focus(filter_id));
                                    }
                                    Key::ArrowDown | Key::Enter => {
                                        ui.ctx().memory_mut(|mem| mem.surrender_focus(filter_id));
                                        if self.cursor.is_none() && !self.view.is_empty() {
                                            self.move_to(0, false, false);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Key::Backspace => self.go_back(),
                        Key::Enter => {
                            if let Some(c) = self.cursor {
                                self.open_idx(c);
                            }
                        }
                        Key::Escape => {
                            if !self.filter.is_empty() {
                                self.filter.clear();
                            } else {
                                self.selected.fill(false);
                            }
                        }
                        Key::A if m.command => {
                            for &i in &self.view {
                                self.selected[i as usize] = true;
                            }
                        }
                        Key::C if m.command && m.shift => {
                            let text = self.selection_paths_text(None);
                            if !text.is_empty() {
                                self.ctx.copy_text(text);
                                self.flash("Path copied".to_owned());
                            }
                        }
                        Key::Space if m.command => {
                            if let Some(c) = self.cursor {
                                self.selected[c] = !self.selected[c];
                            }
                        }
                        Key::ArrowDown => self.move_by(self.step_v as isize, m.shift, m.command),
                        Key::ArrowUp => self.move_by(-(self.step_v as isize), m.shift, m.command),
                        Key::ArrowRight if self.step_h > 0 => self.move_by(self.step_h as isize, m.shift, m.command),
                        Key::ArrowLeft if self.step_h > 0 => self.move_by(-(self.step_h as isize), m.shift, m.command),
                        Key::PageDown => self.move_by(self.page as isize, m.shift, m.command),
                        Key::PageUp => self.move_by(-(self.page as isize), m.shift, m.command),
                        Key::Home if !self.view.is_empty() => self.move_to(0, m.shift, m.command),
                        Key::End if !self.view.is_empty() => self.move_to(self.view.len() - 1, m.shift, m.command),
                        _ if m.command && m.shift => {
                            let n = match key {
                                Key::Num1 => 1,
                                Key::Num2 => 2,
                                Key::Num3 => 3,
                                Key::Num4 => 4,
                                Key::Num5 => 5,
                                Key::Num6 => 6,
                                Key::Num7 => 7,
                                _ => 0,
                            };
                            if n > 0 {
                                self.set_view(ViewMode::ALL[n - 1]);
                            }
                        }
                        _ => {}
                    }
                }
                Event::Text(t) if !typing => self.type_ahead(&t),
                _ => {}
            }
        }

        let (b1, b2) =
            ui.input(|i| (i.pointer.button_pressed(PointerButton::Extra1), i.pointer.button_pressed(PointerButton::Extra2)));
        if b1 {
            self.go_back();
        }
        if b2 {
            self.go_forward();
        }
    }

    fn start_address_edit(&mut self) {
        self.addr_editing = true;
        self.addr_focus = true;
        self.addr_text = self.loc.text();
    }

    fn set_view(&mut self, v: ViewMode) {
        self.cfg.view = v;
        self.cfg.save();
        self.scroll_to_cursor = true;
    }

    /// Paths of the selection (or of `fallback` if it is not part of it).
    fn selection_paths_text(&self, fallback: Option<usize>) -> String {
        let mut idxs: Vec<usize> = self.selected_indices().collect();
        if let Some(f) = fallback {
            if !self.selected.get(f).copied().unwrap_or(false) {
                idxs = vec![f];
            }
        }
        idxs.iter().filter_map(|&i| self.path_of(i)).map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n")
    }

    // -----------------------------------------------------------------------
    // Actions

    fn apply(&mut self, acts: Vec<Act>) {
        let generation = self.generation;
        for act in acts {
            let stale = self.generation != generation;
            match act {
                Act::Click { idx, ctrl, shift } if !stale && idx < self.entries.len() => {
                    if shift {
                        if let Some(pos) = self.pos_of(idx) {
                            self.select_range(pos, ctrl);
                        }
                    } else if ctrl {
                        self.selected[idx] = !self.selected[idx];
                        self.cursor = Some(idx);
                        self.anchor = Some(idx);
                    } else {
                        self.select_only(idx);
                    }
                }
                Act::Open(idx) if !stale && idx < self.entries.len() => self.open_idx(idx),
                Act::RightSel(idx) if !stale && idx < self.entries.len() => {
                    if self.selected[idx] {
                        self.cursor = Some(idx);
                    } else {
                        self.select_only(idx);
                    }
                }
                Act::Click { .. } | Act::Open(_) | Act::RightSel(_) => {}
                Act::Go(loc) => self.go(loc),
                Act::OpenPath(p, verb) => fsx::shell_open(&p, verb),
                Act::Pin(p) => {
                    if !self.cfg.pinned.contains(&p) {
                        self.cfg.pinned.push(p);
                        self.cfg.save();
                    }
                }
                Act::Unpin(p) => {
                    self.cfg.pinned.retain(|x| x != &p);
                    self.cfg.save();
                }
                Act::CopyText(t) => {
                    self.ctx.copy_text(t);
                    self.flash("Path copied".to_owned());
                }
                Act::Terminal(p) => fsx::open_terminal(&p),
                Act::Props(p) => fsx::shell_properties(&p),
                Act::ClearSel => {
                    self.selected.fill(false);
                    self.anchor = None;
                }
                Act::Sort(k) => {
                    if self.cfg.sort_key == k {
                        self.cfg.sort_desc = !self.cfg.sort_desc;
                    } else {
                        self.cfg.sort_key = k;
                        self.cfg.sort_desc = false;
                    }
                    self.cfg.save();
                    self.view_dirty = true;
                }
                Act::SortDesc(d) => {
                    self.cfg.sort_desc = d;
                    self.cfg.save();
                    self.view_dirty = true;
                }
                Act::SetView(v) => self.set_view(v),
                Act::ToggleHidden => {
                    self.cfg.show_hidden = !self.cfg.show_hidden;
                    self.cfg.save();
                    self.view_dirty = true;
                }
                Act::Back => self.go_back(),
                Act::Forward => self.go_forward(),
                Act::Up => self.go_up(),
                Act::Refresh => self.refresh(),
                Act::EditAddress => self.start_address_edit(),
            }
        }
        if self.view_dirty {
            self.rebuild_view();
        }
    }

    fn submit_address(&mut self) -> Option<Act> {
        let raw = self.addr_text.trim().trim_matches('"').to_owned();
        if raw.is_empty() || raw.eq_ignore_ascii_case("this pc") {
            return Some(Act::Go(Location::ThisPc));
        }
        let mut text = expand_env(&raw);
        if text.len() == 2 && text.ends_with(':') {
            text.push('\\');
        }
        let path = PathBuf::from(&text);
        if path.is_dir() {
            Some(Act::Go(Location::Folder(path)))
        } else if path.is_file() {
            self.addr_editing = false;
            Some(Act::OpenPath(path, None))
        } else {
            self.flash(format!("Can't find \"{raw}\""));
            None
        }
    }

    // -----------------------------------------------------------------------
    // Layout pieces

    fn toolbar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::top("toolbar")
            .exact_size(46.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(8, 6)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if icon_btn(ui, glyph::BACK, "Back (Alt+Left)", !self.back.is_empty()).clicked() {
                        acts.push(Act::Back);
                    }
                    if icon_btn(ui, glyph::FORWARD, "Forward (Alt+Right)", !self.fwd.is_empty()).clicked() {
                        acts.push(Act::Forward);
                    }
                    let is_folder = matches!(self.loc, Location::Folder(_));
                    if icon_btn(ui, glyph::UP, "Up (Alt+Up)", is_folder).clicked() {
                        acts.push(Act::Up);
                    }
                    if icon_btn(ui, glyph::REFRESH, "Refresh (F5)", true).clicked() {
                        acts.push(Act::Refresh);
                    }
                    ui.add_space(8.0);
                    let filter_w = 250.0;
                    let addr_w = (ui.available_width() - filter_w - 10.0).max(120.0);
                    self.address_bar(ui, addr_w, acts);
                    ui.add_space(8.0);
                    self.filter_box(ui, filter_w.min(ui.available_width()));
                });
            });
    }

    fn address_bar(&mut self, ui: &mut Ui, w: f32, acts: &mut Vec<Act>) {
        let h = 32.0;
        if self.addr_editing {
            let id = Id::unique(ADDR_ID);
            let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(6), SURFACE);
            ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, GOLD_DARK), StrokeKind::Inside);
            let edit = TextEdit::singleline(&mut self.addr_text)
                .id(id)
                .frame(egui::Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .desired_width(w - 20.0);
            let resp = ui.put(rect.shrink2(vec2(10.0, 4.0)), edit);
            if self.addr_focus {
                resp.request_focus();
                self.addr_focus = false;
            } else if resp.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(a) = self.submit_address() {
                        acts.push(a);
                    } else {
                        self.addr_focus = true;
                    }
                } else {
                    self.addr_editing = false;
                    self.addr_text = self.loc.text();
                }
            }
            return;
        }

        let (rect, bg) = ui.allocate_exact_size(vec2(w, h), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(6), SURFACE);
        if bg.hovered() {
            painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, BORDER), StrokeKind::Inside);
        }
        if bg.clicked() {
            acts.push(Act::EditAddress);
        }

        let crumbs = self.crumbs();
        let font = FontId::proportional(13.5);
        let pad = 6.0;
        let sep_w = 16.0;
        let lead = 30.0;
        let widths: Vec<f32> =
            crumbs.iter().map(|(t, _)| painter.layout_no_wrap(t.clone(), font.clone(), TEXT).size().x + pad * 2.0).collect();
        let avail = rect.width() - lead - 30.0;
        let mut start = crumbs.len();
        let mut used = 0.0;
        while start > 0 {
            let cw = widths[start - 1] + sep_w;
            if used + cw > avail && start < crumbs.len() {
                break;
            }
            used += cw;
            start -= 1;
        }

        let cy = rect.center().y;
        let lead_glyph = if self.loc == Location::ThisPc { glyph::PC } else { glyph::FOLDER };
        painter.text(pos2(rect.left() + 16.0, cy), Align2::CENTER_CENTER, lead_glyph, icon_font(14.0), GOLD);
        let mut x = rect.left() + lead;
        if start > 0 {
            painter.text(pos2(x + 4.0, cy), Align2::LEFT_CENTER, "...", font.clone(), TEXT_DIM);
            x += 22.0;
        }
        let last = crumbs.len().saturating_sub(1);
        for (i, (label, loc)) in crumbs.into_iter().enumerate().skip(start) {
            if i > start || start > 0 {
                painter.text(pos2(x + sep_w / 2.0, cy), Align2::CENTER_CENTER, glyph::CHEVRON, icon_font(9.0), TEXT_DIM);
                x += sep_w;
            }
            let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(widths[i], h - 8.0));
            let resp = ui.interact(r.intersect(rect), Id::unique(("lwk_crumb", i)), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, CornerRadius::same(4), HOVER);
            }
            let color = if resp.hovered() {
                GOLD_LIGHT
            } else if i == last {
                TEXT
            } else {
                TEXT_DIM
            };
            painter.text(pos2(r.left() + pad, cy), Align2::LEFT_CENTER, label, font.clone(), color);
            if resp.clicked() {
                acts.push(Act::Go(loc));
            }
            x += widths[i];
        }
    }

    fn crumbs(&self) -> Vec<(String, Location)> {
        let mut out = vec![("This PC".to_owned(), Location::ThisPc)];
        let Location::Folder(path) = &self.loc else { return out };
        let mut acc = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::Prefix(pre) => {
                    acc.push(pre.as_os_str());
                    acc.push("\\");
                    let raw = pre.as_os_str().to_string_lossy().into_owned();
                    let label = self
                        .drives
                        .iter()
                        .find(|d| raw.eq_ignore_ascii_case(&format!("{}:", d.letter)))
                        .map(|d| d.display())
                        .unwrap_or(raw);
                    out.push((label, Location::Folder(acc.clone())));
                }
                Component::RootDir => {
                    if acc.as_os_str().is_empty() {
                        acc.push("\\");
                    }
                }
                Component::Normal(name) => {
                    acc.push(name);
                    out.push((name.to_string_lossy().into_owned(), Location::Folder(acc.clone())));
                }
                _ => {}
            }
        }
        out
    }

    fn filter_box(&mut self, ui: &mut Ui, w: f32) {
        let id = Id::unique(FILTER_ID);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        ui.painter().rect_filled(rect, CornerRadius::same(6), SURFACE);
        let border = if focused { GOLD_DARK } else { BORDER };
        ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), StrokeKind::Inside);
        ui.painter().text(
            pos2(rect.left() + 15.0, rect.center().y),
            Align2::CENTER_CENTER,
            glyph::SEARCH,
            icon_font(13.0),
            if focused { GOLD } else { TEXT_DIM },
        );
        let edit = TextEdit::singleline(&mut self.filter)
            .id(id)
            .frame(egui::Frame::NONE)
            .hint_text("Filter this folder  (Ctrl+F)")
            .align(Align2::LEFT_CENTER)
            .desired_width(w - 40.0);
        ui.put(Rect::from_min_max(pos2(rect.left() + 30.0, rect.top() + 4.0), pos2(rect.right() - 8.0, rect.bottom() - 4.0)), edit);
        if self.focus_filter {
            ui.memory_mut(|m| m.request_focus(id));
            self.focus_filter = false;
        }
    }

    fn command_bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::top("cmdbar")
            .exact_size(40.0)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(10, 4)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.menu_button(icon_label(glyph::VIEW, "View"), |ui| {
                        for v in ViewMode::ALL {
                            if check_item(ui, self.cfg.view == v, v.label()) {
                                acts.push(Act::SetView(v));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if check_item(ui, self.cfg.show_hidden, "Hidden items") {
                            acts.push(Act::ToggleHidden);
                            ui.close();
                        }
                    });
                    ui.menu_button(icon_label(glyph::SORT, "Sort"), |ui| {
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
                    vsep(ui);
                    let hidden = self.cfg.show_hidden;
                    let label = icon_label(glyph::HIDDEN, "Hidden items");
                    if ui.selectable_label(hidden, label).on_hover_text("Show hidden and system files").clicked() {
                        acts.push(Act::ToggleHidden);
                    }
                    if let Location::Folder(dir) = &self.loc {
                        vsep(ui);
                        let pinned = self.cfg.pinned.contains(dir);
                        let (g, t) = if pinned { (glyph::UNPIN, "Unpin") } else { (glyph::PIN, "Pin") };
                        if ui.button(icon_label(g, t)).on_hover_text("Pin this folder to the sidebar").clicked() {
                            acts.push(if pinned { Act::Unpin(dir.clone()) } else { Act::Pin(dir.clone()) });
                        }
                        if ui.button(icon_label(glyph::TERMINAL, "Terminal")).on_hover_text("Open a terminal here").clicked()
                        {
                            acts.push(Act::Terminal(dir.clone()));
                        }
                        if ui.button(icon_label(glyph::COPY, "Copy path")).clicked() {
                            acts.push(Act::CopyText(dir.display().to_string()));
                        }
                    }
                });
            });
    }

    fn status_bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::bottom("status")
            .exact_size(28.0)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(12, 2)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let dim = |s: String| egui::RichText::new(s).color(TEXT_DIM).size(12.5);
                    match &self.loc {
                        Location::ThisPc => {
                            ui.label(dim(format!("{} drives", self.drives.len())));
                        }
                        Location::Folder(_) => {
                            let n = self.view.len();
                            let total = self.entries.iter().filter(|e| self.cfg.show_hidden || !e.hidden()).count();
                            if self.filter.is_empty() {
                                ui.label(dim(format!("{n} items")));
                            } else {
                                ui.label(dim(format!("{n} of {total} items")));
                            }
                            let (count, bytes) = self
                                .selected_indices()
                                .fold((0usize, 0u64), |(c, b), i| (c + 1, b + self.entries[i].size));
                            if count > 0 {
                                ui.label(egui::RichText::new(format!("{count} selected")).color(GOLD).size(12.5));
                                if bytes > 0 {
                                    ui.label(dim(fsx::format_size(bytes)));
                                }
                            }
                            if self.loading {
                                ui.label(egui::RichText::new("Loading...").color(GOLD).size(12.5));
                            }
                        }
                    }
                    if let Some((msg, at)) = &self.status_msg {
                        if at.elapsed() < Duration::from_secs(4) {
                            ui.label(egui::RichText::new(msg).color(GOLD_LIGHT).size(12.5));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (v, g, tip) in [
                            (ViewMode::Tiles, glyph::TILES, "Tiles (Ctrl+Shift+7)"),
                            (ViewMode::Details, glyph::DETAILS, "Details (Ctrl+Shift+6)"),
                        ] {
                            if small_toggle(ui, self.cfg.view == v, g, tip).clicked() {
                                acts.push(Act::SetView(v));
                            }
                        }
                        ui.add_space(10.0);
                        if let Some(ms) = self.load_ms {
                            ui.label(dim(format!("listed in {ms:.0} ms")));
                        }
                    });
                });
            });
    }

    fn sidebar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(232.0)
            .size_range(170.0..=380.0)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(8, 10)))
            .show(ui, |ui| {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if side_item(ui, glyph::PC, "This PC", self.loc == Location::ThisPc).clicked() {
                        acts.push(Act::Go(Location::ThisPc));
                    }

                    section_label(ui, "QUICK ACCESS");
                    for k in &self.known {
                        let loc = Location::Folder(k.path.clone());
                        let resp = side_item(ui, k.glyph, k.name, self.loc == loc);
                        if resp.clicked() {
                            acts.push(Act::Go(loc));
                        }
                        let pinned = self.cfg.pinned.contains(&k.path);
                        resp.context_menu(|ui| folder_menu(ui, &k.path, pinned, acts));
                    }

                    section_label(ui, "PINNED");
                    if self.cfg.pinned.is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(egui::RichText::new("Right-click a folder to pin it").color(TEXT_DIM).size(12.0));
                        });
                    }
                    for p in &self.cfg.pinned {
                        let loc = Location::Folder(p.clone());
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                        let resp = side_item(ui, glyph::PIN, &name, self.loc == loc).on_hover_text(p.display().to_string());
                        if resp.clicked() {
                            acts.push(Act::Go(loc));
                        }
                        resp.context_menu(|ui| folder_menu(ui, p, true, acts));
                    }

                    section_label(ui, "DRIVES");
                    for d in &self.drives {
                        let loc = Location::Folder(d.root.clone());
                        let resp = side_drive(ui, d, self.loc == loc);
                        if resp.clicked() {
                            acts.push(Act::Go(loc));
                        }
                        let pinned = self.cfg.pinned.contains(&d.root);
                        resp.context_menu(|ui| folder_menu(ui, &d.root, pinned, acts));
                    }
                });
            });
    }

    fn content(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 6, right: 2, top: 2, bottom: 0 }))
            .show(ui, |ui| {
                if self.loc == Location::ThisPc {
                    self.this_pc(ui, acts);
                    return;
                }
                if let Some(err) = &self.load_error {
                    centered_note(ui, glyph::ERROR, &format!("Can't open this folder\n{err}"));
                    return;
                }
                let bg = ui.interact(ui.max_rect(), Id::unique(("lwk_bg", self.nav_id)), Sense::click());
                if bg.clicked() {
                    acts.push(Act::ClearSel);
                }
                if let Location::Folder(dir) = &self.loc {
                    let pinned = self.cfg.pinned.contains(dir);
                    bg.context_menu(|ui| {
                        if menu_item(ui, glyph::REFRESH, "Refresh", "F5") {
                            acts.push(Act::Refresh);
                            ui.close();
                        }
                        ui.separator();
                        folder_menu(ui, dir, pinned, acts);
                    });
                }
                if self.view.is_empty() {
                    if !self.loading {
                        let msg = if self.filter.is_empty() { "This folder is empty" } else { "No items match the filter" };
                        centered_note(ui, glyph::FOLDER, msg);
                    }
                    return;
                }
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match self.cfg.view {
                    ViewMode::Details => self.details(ui, acts),
                    ViewMode::List => self.list_view(ui, acts),
                    mode => self.grid(ui, acts, mode),
                }
            });
    }

    /// Scroll offset that brings `row` into view, if it is not already.
    fn fix_scroll(&self, row: usize, row_len: f32) -> Option<f32> {
        if !self.scroll_to_cursor || self.last_view_len <= 0.0 {
            return None;
        }
        let y = row as f32 * row_len;
        if y < self.last_scroll {
            Some(y)
        } else if y + row_len > self.last_scroll + self.last_view_len {
            Some(y + row_len - self.last_view_len)
        } else {
            None
        }
    }

    fn details(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let row_h = 26.0;
        let w = ui.available_width();
        let (c_date, c_type, c_size) = (150.0, 130.0, 96.0);
        let name_w = (w - c_date - c_type - c_size - 14.0).max(160.0);
        let cols = [(SortKey::Name, name_w), (SortKey::Modified, c_date), (SortKey::Type, c_type), (SortKey::Size, c_size)];

        let (hr, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
        let mut x = hr.left();
        for (k, cw) in cols {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(cw, 28.0));
            let resp = ui.interact(r, Id::unique(("lwk_hdr", k as u8)), Sense::click());
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(r.shrink(1.0), CornerRadius::same(4), HOVER);
            }
            let tx = if k == SortKey::Name { r.left() + 34.0 } else { r.left() + 10.0 };
            let sorted = self.cfg.sort_key == k;
            let galley = p.layout_no_wrap(k.label().to_owned(), FontId::proportional(12.5), if sorted { GOLD } else { TEXT_DIM });
            let gw = galley.size().x;
            p.galley(pos2(tx, r.center().y - galley.size().y / 2.0), galley, TEXT_DIM);
            if sorted {
                let g = if self.cfg.sort_desc { glyph::ARROW_DOWN } else { glyph::ARROW_UP };
                p.text(pos2(tx + gw + 10.0, r.center().y), Align2::CENTER_CENTER, g, icon_font(9.0), GOLD);
            }
            p.line_segment([pos2(r.right(), r.top() + 7.0), pos2(r.right(), r.bottom() - 7.0)], Stroke::new(1.0, BORDER));
            if resp.clicked() {
                acts.push(Act::Sort(k));
            }
            x += cw;
        }
        ui.painter().line_segment([pos2(hr.left(), hr.bottom() - 1.0), pos2(hr.right(), hr.bottom() - 1.0)], Stroke::new(1.0, BORDER));

        let n = self.view.len();
        self.step_h = 0;
        self.step_v = 1;
        self.page = ((self.last_view_len / row_h) as usize).saturating_sub(1).max(1);
        let mut sa = ScrollArea::vertical().id_salt(("lwk_details", self.nav_id)).auto_shrink([false, false]);
        if let Some(off) = self.cursor_pos().and_then(|p| self.fix_scroll(p, row_h)) {
            sa = sa.vertical_scroll_offset(off);
        }
        let out = sa.show_rows(ui, row_h, n, |ui, range| {
            for pos in range {
                let idx = self.view[pos] as usize;
                let e = &self.entries[idx];
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                let resp = ui.interact(rect, Id::unique(("lwk_item", self.nav_id, idx)), Sense::click());
                let p = ui.painter();
                self.paint_item_bg(p, rect, idx, resp.hovered(), true);
                let cy = rect.center().y;
                icons::paint(p, Rect::from_center_size(pos2(rect.left() + 20.0, cy), vec2(18.0, 18.0)), e.is_dir, e.ext());
                let name_color = if e.hidden() { TEXT_DIM } else { TEXT };
                let g = elided(p, &e.name, 13.5, name_color, name_w - 44.0, 1, false);
                p.galley(pos2(rect.left() + 34.0, cy - g.size().y / 2.0), g, TEXT);
                let small = FontId::proportional(12.5);
                let mut cx = rect.left() + name_w;
                p.text(pos2(cx + 10.0, cy), Align2::LEFT_CENTER, fsx::format_time(e.modified), small.clone(), TEXT_DIM);
                cx += c_date;
                let tg = elided(p, &e.type_name(), 12.5, TEXT_DIM, c_type - 16.0, 1, false);
                p.galley(pos2(cx + 10.0, cy - tg.size().y / 2.0), tg, TEXT_DIM);
                cx += c_type;
                if !e.is_dir {
                    p.text(pos2(cx + c_size - 12.0, cy), Align2::RIGHT_CENTER, fsx::format_size(e.size), small, TEXT_DIM);
                }
                self.item_events(ui, &resp, idx, acts);
            }
        });
        self.last_scroll = out.state.clamped_offset().y;
        self.last_view_len = out.inner_rect.height();
    }

    fn list_view(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let row_h = 26.0;
        let cw = 260.0;
        let h = (ui.available_height() - 18.0).max(row_h);
        let rpc = ((h / row_h).floor() as usize).max(1);
        let n = self.view.len();
        let ncols = n.div_ceil(rpc);
        self.step_h = rpc;
        self.step_v = 1;
        self.page = rpc;

        let mut sa = ScrollArea::horizontal().id_salt(("lwk_list", self.nav_id)).auto_shrink([false, false]);
        if let Some(off) = self.cursor_pos().and_then(|p| self.fix_scroll(p / rpc, cw)) {
            sa = sa.horizontal_scroll_offset(off);
        }
        // A mouse wheel only scrolls vertically, so turn it sideways here.
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 && ui.rect_contains_pointer(ui.max_rect()) {
            let target = (self.last_scroll - wheel).max(0.0);
            sa = sa.horizontal_scroll_offset(target);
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
                    self.inline_item(ui, cell, pos, acts);
                }
            }
        });
        self.last_scroll = out.state.clamped_offset().x;
        self.last_view_len = out.inner_rect.width();
    }

    fn grid(&mut self, ui: &mut Ui, acts: &mut Vec<Act>, mode: ViewMode) {
        let (cell, icon) = match mode {
            ViewMode::SmallIcons => (vec2(230.0, 26.0), 16.0),
            ViewMode::Tiles => (vec2(290.0, 66.0), 46.0),
            ViewMode::MediumIcons => (vec2(108.0, 108.0), 52.0),
            ViewMode::LargeIcons => (vec2(144.0, 150.0), 90.0),
            _ => (vec2(212.0, 222.0), 156.0),
        };
        let avail = ui.available_width() - 14.0;
        let cols = ((avail / cell.x).floor() as usize).max(1);
        let stretch = !matches!(mode, ViewMode::SmallIcons | ViewMode::Tiles);
        let cell_w = if stretch { avail / cols as f32 } else { cell.x };
        let n = self.view.len();
        let rows = n.div_ceil(cols);
        self.step_h = 1;
        self.step_v = cols;
        self.page = cols * ((self.last_view_len / cell.y) as usize).max(1);

        let mut sa = ScrollArea::vertical().id_salt(("lwk_grid", self.nav_id)).auto_shrink([false, false]);
        if let Some(off) = self.cursor_pos().and_then(|p| self.fix_scroll(p / cols, cell.y)) {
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
                    match mode {
                        ViewMode::SmallIcons => self.inline_item(ui, rect, pos, acts),
                        ViewMode::Tiles => self.tile_item(ui, rect, pos, icon, acts),
                        _ => self.icon_item(ui, rect, pos, icon, acts),
                    }
                }
            }
        });
        self.last_scroll = out.state.clamped_offset().y;
        self.last_view_len = out.inner_rect.height();
    }

    fn inline_item(&self, ui: &Ui, cell: Rect, pos: usize, acts: &mut Vec<Act>) {
        let idx = self.view[pos] as usize;
        let e = &self.entries[idx];
        let rect = cell.shrink2(vec2(2.0, 0.0));
        let resp = ui.interact(rect, Id::unique(("lwk_item", self.nav_id, idx)), Sense::click());
        let p = ui.painter();
        self.paint_item_bg(p, rect, idx, resp.hovered(), true);
        let cy = rect.center().y;
        icons::paint(p, Rect::from_center_size(pos2(rect.left() + 18.0, cy), vec2(17.0, 17.0)), e.is_dir, e.ext());
        let g = elided(p, &e.name, 13.5, if e.hidden() { TEXT_DIM } else { TEXT }, rect.width() - 42.0, 1, false);
        p.galley(pos2(rect.left() + 32.0, cy - g.size().y / 2.0), g, TEXT);
        self.item_events(ui, &resp, idx, acts);
    }

    fn tile_item(&self, ui: &Ui, cell: Rect, pos: usize, icon: f32, acts: &mut Vec<Act>) {
        let idx = self.view[pos] as usize;
        let e = &self.entries[idx];
        let rect = cell.shrink(3.0);
        let resp = ui.interact(rect, Id::unique(("lwk_item", self.nav_id, idx)), Sense::click());
        let p = ui.painter();
        self.paint_item_bg(p, rect, idx, resp.hovered(), false);
        let ir = Rect::from_center_size(pos2(rect.left() + 8.0 + icon / 2.0, rect.center().y), vec2(icon, icon));
        icons::paint(p, ir, e.is_dir, e.ext());
        let tx = ir.right() + 12.0;
        let tw = rect.right() - tx - 6.0;
        let name = elided(p, &e.name, 13.5, if e.hidden() { TEXT_DIM } else { TEXT }, tw, 1, false);
        let kind = elided(p, &e.type_name(), 12.0, TEXT_DIM, tw, 1, false);
        let top = rect.top() + 8.0;
        let lh = name.size().y;
        p.galley(pos2(tx, top), name, TEXT);
        p.galley(pos2(tx, top + lh + 1.0), kind, TEXT_DIM);
        if !e.is_dir {
            p.text(pos2(tx, top + lh * 2.0 + 2.0), Align2::LEFT_TOP, fsx::format_size(e.size), FontId::proportional(12.0), TEXT_DIM);
        }
        self.item_events(ui, &resp, idx, acts);
    }

    fn icon_item(&self, ui: &Ui, cell: Rect, pos: usize, icon: f32, acts: &mut Vec<Act>) {
        let idx = self.view[pos] as usize;
        let e = &self.entries[idx];
        let rect = cell.shrink(3.0);
        let resp = ui.interact(rect, Id::unique(("lwk_item", self.nav_id, idx)), Sense::click());
        let p = ui.painter();
        self.paint_item_bg(p, rect, idx, resp.hovered(), false);
        let ir = Rect::from_center_size(pos2(rect.center().x, rect.top() + 6.0 + icon / 2.0), vec2(icon, icon));
        icons::paint(p, ir, e.is_dir, e.ext());
        let g = elided(p, &e.name, 13.0, if e.hidden() { TEXT_DIM } else { TEXT }, rect.width() - 10.0, 2, true);
        p.galley(pos2(rect.center().x, ir.bottom() + 6.0), g, TEXT);
        self.item_events(ui, &resp, idx, acts);
    }

    fn paint_item_bg(&self, p: &Painter, rect: Rect, idx: usize, hovered: bool, bar: bool) {
        let sel = self.selected[idx];
        let r = rect.shrink2(vec2(2.0, 1.0));
        let radius = CornerRadius::same(5);
        if sel {
            p.rect_filled(r, radius, if hovered { SEL_HOVER } else { SEL });
            if bar {
                p.rect_filled(
                    Rect::from_min_size(pos2(r.left(), r.center().y - 7.0), vec2(3.0, 14.0)),
                    CornerRadius::same(2),
                    GOLD,
                );
            } else {
                p.rect_stroke(r, radius, Stroke::new(1.0, GOLD_DARK), StrokeKind::Inside);
            }
        } else if hovered {
            p.rect_filled(r, radius, HOVER);
        }
        if self.cursor == Some(idx) && !sel {
            p.rect_stroke(r, radius, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        }
    }

    fn item_events(&self, ui: &Ui, resp: &Response, idx: usize, acts: &mut Vec<Act>) {
        if resp.double_clicked() {
            acts.push(Act::Open(idx));
        } else if resp.clicked() {
            let m = ui.input(|i| i.modifiers);
            acts.push(Act::Click { idx, ctrl: m.command, shift: m.shift });
        }
        if resp.secondary_clicked() {
            acts.push(Act::RightSel(idx));
        }
        resp.context_menu(|ui| self.item_menu(ui, idx, acts));
    }

    fn item_menu(&self, ui: &mut Ui, idx: usize, acts: &mut Vec<Act>) {
        let Some(path) = self.path_of(idx) else { return };
        let e = &self.entries[idx];
        if menu_item(ui, glyph::OPEN, "Open", "Enter") {
            acts.push(Act::Open(idx));
            ui.close();
        }
        if !e.is_dir && menu_item(ui, glyph::OPEN_WITH, "Open with...", "") {
            acts.push(Act::OpenPath(path.clone(), Some("openas")));
            ui.close();
        }
        if e.is_dir {
            let pinned = self.cfg.pinned.contains(&path);
            pin_item(ui, &path, pinned, acts);
        }
        ui.separator();
        if menu_item(ui, glyph::COPY, "Copy path", "Ctrl+Shift+C") {
            acts.push(Act::CopyText(self.selection_paths_text(Some(idx))));
            ui.close();
        }
        let term_dir = if e.is_dir { path.clone() } else { path.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
        if menu_item(ui, glyph::TERMINAL, "Open terminal here", "") {
            acts.push(Act::Terminal(term_dir));
            ui.close();
        }
        ui.separator();
        if menu_item(ui, glyph::INFO, "Properties", "") {
            acts.push(Act::Props(path));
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
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), if resp.hovered() { HOVER } else { SURFACE });
                    p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::CENTER_CENTER, k.glyph, icon_font(20.0), GOLD);
                    p.text(pos2(rect.left() + 50.0, rect.top() + 19.0), Align2::LEFT_CENTER, k.name, FontId::proportional(14.0), TEXT);
                    let sub = elided(p, &k.path.display().to_string(), 11.5, TEXT_DIM, rect.width() - 60.0, 1, false);
                    p.galley(pos2(rect.left() + 50.0, rect.top() + 31.0), sub, TEXT_DIM);
                    if resp.clicked() {
                        acts.push(Act::Go(Location::Folder(k.path.clone())));
                    }
                    let pinned = self.cfg.pinned.contains(&k.path);
                    resp.context_menu(|ui| folder_menu(ui, &k.path, pinned, acts));
                }
            });
            ui.add_space(22.0);
            page_title(ui, "Devices and drives");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for d in &self.drives {
                    let (rect, resp) = ui.allocate_exact_size(vec2(300.0, 78.0), Sense::click());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), if resp.hovered() { HOVER } else { SURFACE });
                    p.text(pos2(rect.left() + 32.0, rect.center().y), Align2::CENTER_CENTER, drive_glyph(d.kind), icon_font(30.0), GOLD);
                    let tx = rect.left() + 62.0;
                    p.text(pos2(tx, rect.top() + 20.0), Align2::LEFT_CENTER, d.display(), FontId::proportional(14.0), TEXT);
                    let bar = Rect::from_min_size(pos2(tx, rect.top() + 36.0), vec2(rect.right() - tx - 16.0, 6.0));
                    usage_bar(p, bar, d);
                    if d.total > 0 {
                        let txt = format!("{} free of {}", fsx::format_size(d.free), fsx::format_size(d.total));
                        p.text(pos2(tx, rect.top() + 57.0), Align2::LEFT_CENTER, txt, FontId::proportional(12.0), TEXT_DIM);
                    }
                    if resp.clicked() {
                        acts.push(Act::Go(Location::Folder(d.root.clone())));
                    }
                    let pinned = self.cfg.pinned.contains(&d.root);
                    resp.context_menu(|ui| folder_menu(ui, &d.root, pinned, acts));
                }
            });
        });
    }
}

impl eframe::App for App {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.bench && self.frames == 1 {
            crate::bench::mark("frame 1 painted");
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.pump();
        self.handle_keys(ui);
        let mut acts = Vec::new();
        self.toolbar(ui, &mut acts);
        if self.filter != self.applied_filter {
            self.rebuild_view();
        }
        self.command_bar(ui, &mut acts);
        self.status_bar(ui, &mut acts);
        self.sidebar(ui, &mut acts);
        self.content(ui, &mut acts);
        self.scroll_to_cursor = false;
        self.apply(acts);

        self.frames += 1;
        if self.bench {
            if self.frames <= 2 {
                crate::bench::mark(if self.frames == 1 { "frame 1 built" } else { "frame 2 built" });
            }
            if self.frames >= 2 && !self.loading {
                crate::bench::write_report();
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Small widgets

fn elided(p: &Painter, text: &str, size: f32, color: Color32, max_w: f32, rows: usize, center: bool) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping { max_width: max_w.max(8.0), max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    if center {
        job.halign = Align::Center;
    }
    p.layout_job(job)
}

fn icon_btn(ui: &mut Ui, g: &str, tip: &str, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 32.0), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if enabled && resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(6), HOVER);
        }
        let color = if !enabled {
            TEXT_DIM.gamma_multiply(0.45)
        } else if resp.hovered() {
            GOLD_LIGHT
        } else {
            TEXT
        };
        p.text(rect.center(), Align2::CENTER_CENTER, g, icon_font(14.0), color);
    }
    resp.on_hover_text(tip)
}

fn small_toggle(ui: &mut Ui, on: bool, g: &str, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, CornerRadius::same(4), SEL_HOVER);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), HOVER);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, g, icon_font(12.0), if on { GOLD } else { TEXT_DIM });
    resp.on_hover_text(tip)
}

fn icon_label(g: &str, text: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(g, 0.0, TextFormat::simple(icon_font(13.0), GOLD));
    job.append(text, 8.0, TextFormat::simple(FontId::proportional(13.5), TEXT));
    job
}

fn menu_item(ui: &mut Ui, g: &str, label: &str, shortcut: &str) -> bool {
    let mut job = LayoutJob::default();
    job.append(g, 0.0, TextFormat::simple(icon_font(13.0), GOLD));
    job.append(label, 12.0, TextFormat::simple(FontId::proportional(13.5), TEXT));
    let mut b = egui::Button::new(job).min_size(vec2(230.0, 28.0)).frame(false);
    if !shortcut.is_empty() {
        b = b.shortcut_text(egui::RichText::new(shortcut).color(TEXT_DIM).size(12.0));
    }
    ui.add(b).clicked()
}

fn check_item(ui: &mut Ui, on: bool, label: &str) -> bool {
    let mut job = LayoutJob::default();
    job.append(if on { glyph::CHECK } else { " " }, 0.0, TextFormat::simple(icon_font(11.0), GOLD));
    job.append(label, 12.0, TextFormat::simple(FontId::proportional(13.5), if on { GOLD_LIGHT } else { TEXT }));
    ui.add(egui::Button::new(job).min_size(vec2(190.0, 28.0)).frame(false)).clicked()
}

fn pin_item(ui: &mut Ui, path: &std::path::Path, pinned: bool, acts: &mut Vec<Act>) {
    if pinned {
        if menu_item(ui, glyph::UNPIN, "Unpin from sidebar", "") {
            acts.push(Act::Unpin(path.to_path_buf()));
            ui.close();
        }
    } else if menu_item(ui, glyph::PIN, "Pin to sidebar", "") {
        acts.push(Act::Pin(path.to_path_buf()));
        ui.close();
    }
}

fn folder_menu(ui: &mut Ui, path: &std::path::Path, pinned: bool, acts: &mut Vec<Act>) {
    pin_item(ui, path, pinned, acts);
    if menu_item(ui, glyph::TERMINAL, "Open terminal here", "") {
        acts.push(Act::Terminal(path.to_path_buf()));
        ui.close();
    }
    if menu_item(ui, glyph::COPY, "Copy path", "") {
        acts.push(Act::CopyText(path.display().to_string()));
        ui.close();
    }
    ui.separator();
    if menu_item(ui, glyph::INFO, "Properties", "") {
        acts.push(Act::Props(path.to_path_buf()));
        ui.close();
    }
}

fn vsep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
    ui.painter().line_segment([rect.center_top(), rect.center_bottom()], Stroke::new(1.0, BORDER));
}

fn section_label(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).color(TEXT_DIM).size(11.0).strong());
    });
    ui.add_space(4.0);
}

fn page_title(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(text).color(TEXT).size(17.0));
    });
    ui.add_space(8.0);
}

fn side_item(ui: &mut Ui, g: &str, label: &str, active: bool) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect, CornerRadius::same(6), SEL);
        p.rect_filled(Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0)), CornerRadius::same(2), GOLD);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), HOVER);
    }
    let gc = if active || resp.hovered() { GOLD } else { TEXT_DIM };
    p.text(pos2(rect.left() + 20.0, rect.center().y), Align2::CENTER_CENTER, g, icon_font(14.0), gc);
    let lg = elided(p, label, 13.5, if active { GOLD_LIGHT } else { TEXT }, w - 46.0, 1, false);
    p.galley(pos2(rect.left() + 38.0, rect.center().y - lg.size().y / 2.0), lg, TEXT);
    resp
}

fn side_drive(ui: &mut Ui, d: &Drive, active: bool) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect, CornerRadius::same(6), SEL);
        p.rect_filled(Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0)), CornerRadius::same(2), GOLD);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), HOVER);
    }
    let gc = if active || resp.hovered() { GOLD } else { TEXT_DIM };
    p.text(pos2(rect.left() + 20.0, rect.top() + 15.0), Align2::CENTER_CENTER, drive_glyph(d.kind), icon_font(14.0), gc);
    let lg = elided(p, &d.display(), 13.5, if active { GOLD_LIGHT } else { TEXT }, w - 46.0, 1, false);
    p.galley(pos2(rect.left() + 38.0, rect.top() + 15.0 - lg.size().y / 2.0), lg, TEXT);
    let bar = Rect::from_min_size(pos2(rect.left() + 38.0, rect.top() + 29.0), vec2(w - 50.0, 4.0));
    usage_bar(p, bar, d);
    let tip = format!("{} free of {}", fsx::format_size(d.free), fsx::format_size(d.total));
    resp.on_hover_text(tip)
}

fn usage_bar(p: &Painter, bar: Rect, d: &Drive) {
    p.rect_filled(bar, CornerRadius::same(3), BORDER);
    if d.total > 0 {
        let used = 1.0 - d.free as f32 / d.total as f32;
        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * used.clamp(0.0, 1.0), bar.height()));
        p.rect_filled(fill, CornerRadius::same(3), if used > 0.9 { DANGER } else { GOLD });
    }
}

fn drive_glyph(kind: DriveKind) -> &'static str {
    match kind {
        DriveKind::Removable => glyph::USB,
        DriveKind::Network => glyph::NETWORK,
        DriveKind::Optical => glyph::DISC,
        _ => glyph::DRIVE,
    }
}

fn centered_note(ui: &mut Ui, g: &str, text: &str) {
    let rect = ui.max_rect();
    let p = ui.painter();
    p.text(rect.center() - vec2(0.0, 30.0), Align2::CENTER_CENTER, g, icon_font(34.0), GOLD_DARK);
    p.text(rect.center() + vec2(0.0, 14.0), Align2::CENTER_TOP, text, FontId::proportional(14.0), TEXT_DIM);
}

/// Expands %VAR% references, like Explorer's address bar does.
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}
