use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, CornerRadius, Event, FontId, Id, Key, Margin, PointerButton, Pos2, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, ViewportCommand, pos2, vec2,
};

use crate::config::{Config, SortKey, ViewMode};
use crate::fsx::{self, Drive, Entry, KnownFolder, LoadMsg, SysMsg};
use crate::glyph;
use crate::icons;
use crate::ops::{self, Choice, Engine, Kind, Phase};
use crate::preview::Preview;
use crate::tab::{Location, Rename, Tab};
use crate::theme::{self, *};
use crate::widgets::*;
use crate::winshell;
use crate::{instance, system, tray};

pub const FILTER_ID: &str = "lwk_filter";
pub const ADDR_ID: &str = "lwk_addr";
pub const RENAME_ID: &str = "lwk_rename";

/// Things the UI asks for while drawing; applied after the frame is laid out.
pub enum Act {
    Click { idx: usize, ctrl: bool, shift: bool },
    Open(usize),
    RightSel(usize),
    Go(Location),
    GoNewTab(Location),
    OpenPath(PathBuf, Option<&'static str>),
    Pin(PathBuf),
    Unpin(PathBuf),
    CopyText(String),
    Terminal(PathBuf),
    Props(PathBuf),
    ShowInExplorer(PathBuf),
    NewWindow(PathBuf),
    CalcSize(PathBuf),
    ClearSel,
    SelectAll,
    InvertSel,
    Sort(SortKey),
    SortDesc(bool),
    SetView(ViewMode),
    ToggleHidden,
    TogglePreview,
    Back,
    Forward,
    Up,
    Refresh,
    EditAddress,
    Cut,
    Copy,
    Paste(Option<PathBuf>),
    Delete { permanent: bool },
    StartRename(usize),
    NewFolder,
    NewTextFile,
    Undo,
    DragStart(usize),
    DropOn(PathBuf),
    NewTab,
    CloseTab(usize),
    SwitchTab(usize),
    JobPause(u64, bool),
    JobCancel(u64),
    JobDismiss(u64),
    Answer(u64, Choice, bool),
    ConfirmDelete,
    CancelConfirm,
    OpenSettings,
    /// The full Windows right-click menu for items, or a folder's background.
    ShellMenu(Vec<PathBuf>),
    ShellMenuBg(PathBuf),
    RecycleBin,
    /// Expand or collapse a folder in the sidebar tree.
    TreeToggle(PathBuf),
    /// Open the folder containing this item, with the item selected.
    OpenLocation(PathBuf),
    BulkRename,
    FocusFilter,
    Palette,
    Compress(Vec<PathBuf>),
    Extract(PathBuf),
    ToggleDual,
    /// Copy (false) or move (true) the selection to the other pane's folder.
    ToOtherPane(bool),
}

pub enum Undo {
    Rename { dir: PathBuf, from: String, to: String },
    Created(PathBuf),
    Copied(Vec<PathBuf>),
    Moved(Vec<(PathBuf, PathBuf)>),
    /// A bulk rename: (folder, old name, new name) for each item.
    Bulk(Vec<(PathBuf, String, String)>),
}

pub struct Drag {
    pub paths: Vec<PathBuf>,
    pub src_dir: PathBuf,
    pub label: String,
}

pub struct Band {
    pub origin: Pos2,
    pub additive: bool,
    pub base: Vec<bool>,
}

pub enum SizeState {
    Working,
    Done(u64, u64),
}

pub struct App {
    pub cfg: Config,
    pub ctx: egui::Context,

    pub tabs: Vec<Tab>,
    pub active: usize,
    next_uid: u64,
    next_gen: u64,

    tx: Sender<(u64, LoadMsg)>,
    rx: Receiver<(u64, LoadMsg)>,
    sys_tx: Sender<SysMsg>,
    sys_rx: Receiver<SysMsg>,
    watch_tx: Sender<u64>,
    watch_rx: Receiver<u64>,
    msg_tx: Sender<String>,
    msg_rx: Receiver<String>,
    size_tx: Sender<(PathBuf, u64, u64)>,
    size_rx: Receiver<(PathBuf, u64, u64)>,

    pub drives: Vec<Drive>,
    pub known: Vec<KnownFolder>,
    pub engine: Engine,
    undo: Vec<Undo>,
    pub cut_set: HashSet<PathBuf>,
    clip_seq: u32,
    pub preview: Preview,
    pub sizes: HashMap<PathBuf, SizeState>,
    pub confirm: Option<Vec<PathBuf>>,

    pub drag: Option<Drag>,
    pub band: Option<Band>,
    /// Item rects drawn this frame (for rubber band selection).
    pub item_rects: RefCell<Vec<(usize, usize, Rect)>>,
    /// Where the rename box goes this frame, if the item is on screen.
    pub rename_rect: RefCell<Option<Rect>>,

    pub addr_editing: bool,
    pub addr_text: String,
    addr_focus: bool,
    pub focus_filter: bool,
    typeahead: String,
    typeahead_at: Instant,
    pub status_msg: Option<(String, Instant)>,

    bench: bool,
    frames: u32,

    /// Requests from later launches (Win+E, folder opens).
    ipc_rx: Option<Receiver<instance::Msg>>,
    tray_tx: Sender<tray::Msg>,
    tray_rx: Receiver<tray::Msg>,
    tray_on: bool,
    /// This is the main instance (it can stay in the background).
    serve: bool,
    pub hidden: bool,
    quitting: bool,
    /// The exe's own icon has been put on the window (see shell::apply_window_icon).
    icon_set: bool,
    pub quit_confirm: bool,
    pub settings: Option<SettingsView>,

    /// Thumbnails from Windows, keyed by path and pixel size. None means the
    /// file has no thumbnail (draw the normal icon).
    pub thumbs: HashMap<(PathBuf, i32), Option<egui::TextureHandle>>,
    /// Thumbnails the visible items asked for this frame.
    pub thumb_wanted: RefCell<Vec<(PathBuf, i32)>>,
    thumb_pending: HashSet<(PathBuf, i32)>,
    thumb_worker: Option<(Sender<(PathBuf, i32)>, Receiver<crate::shell::Thumb>)>,
    last_zoom: Instant,
    /// LWK_SNAPSHOT=<png>: save the window's own pixels once loaded, then quit.
    snapshot: Option<(PathBuf, bool)>,
    /// Settings changed in the background (recent folders); saved a moment later.
    cfg_dirty_at: Option<Instant>,

    /// Address bar folder suggestions.
    addr_suggest: Vec<String>,
    addr_sel: Option<usize>,
    addr_list: Option<(PathBuf, Vec<String>)>,
    addr_listing: Option<PathBuf>,
    addr_list_tx: Sender<(PathBuf, Vec<String>)>,
    addr_list_rx: Receiver<(PathBuf, Vec<String>)>,

    pub bulk: Option<crate::bulk::BulkRename>,
    pub palette: Option<crate::palette::Palette>,

    /// Sidebar folder tree: open folders, their subfolders (None while
    /// loading) and folders the tree asked for this frame.
    tree_open: HashSet<PathBuf>,
    tree_children: HashMap<PathBuf, Option<Vec<PathBuf>>>,
    tree_wanted: RefCell<Vec<PathBuf>>,
    tree_tx: Sender<(PathBuf, Vec<PathBuf>)>,
    tree_rx: Receiver<(PathBuf, Vec<PathBuf>)>,
    /// Scroll the sidebar to the current folder once it is drawn.
    tree_scroll: std::cell::Cell<bool>,

    /// Dual pane (F3): which tab each pane shows, which pane has focus, and
    /// where the panes were drawn last frame (for click to focus).
    pub dual: bool,
    pub pane_tabs: [usize; 2],
    pub focus_pane: usize,
    pub pane_rects: [Rect; 2],
    /// Details column widths for the pane being drawn: name, date, type, size.
    pub detail_cols: std::cell::Cell<[f32; 4]>,
    taskbar_state: crate::shell::TaskbarState,
    taskbar_at: Instant,
    started: Instant,
}

/// What the settings screen shows, read once when it opens.
pub struct SettingsView {
    pub is_default: bool,
    pub startup: bool,
    pub message: Option<(String, bool)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: crate::Launch) -> Self {
        theme::apply(&cc.egui_ctx);
        crate::bench::mark("theme and fonts");
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = channel();
        let (sys_tx, sys_rx) = channel();
        let (watch_tx, watch_rx) = channel();
        let (msg_tx, msg_rx) = channel();
        let (size_tx, size_rx) = channel();
        fsx::spawn_sys(sys_tx.clone(), ctx.clone(), true);
        winshell::install_paste_hook();
        let (mut loc, select) = location_for(&launch.target);
        if let (Some(query), Some(root)) = (launch.search.clone(), loc.dir().cloned().or_else(|| std::env::current_dir().ok())) {
            loc = Location::Search { root, query };
        }
        let (tray_tx, tray_rx) = channel();
        let (addr_list_tx, addr_list_rx) = channel();
        let (tree_tx, tree_rx) = channel();
        let ipc_rx = launch.serve.then(|| {
            let (itx, irx) = channel();
            instance::serve(itx, ctx.clone());
            irx
        });
        let mut app = Self {
            cfg: Config::load(),
            engine: Engine::new(ctx.clone()),
            ctx,
            tabs: vec![Tab::new(1, loc)],
            active: 0,
            next_uid: 2,
            next_gen: 1,
            tx,
            rx,
            sys_tx,
            sys_rx,
            watch_tx,
            watch_rx,
            msg_tx,
            msg_rx,
            size_tx,
            size_rx,
            drives: Vec::new(),
            known: Vec::new(),
            undo: Vec::new(),
            cut_set: HashSet::new(),
            clip_seq: 0,
            preview: Preview::new(),
            sizes: HashMap::new(),
            confirm: None,
            drag: None,
            band: None,
            item_rects: RefCell::new(Vec::new()),
            rename_rect: RefCell::new(None),
            addr_editing: false,
            addr_text: String::new(),
            addr_focus: false,
            focus_filter: false,
            typeahead: String::new(),
            typeahead_at: Instant::now(),
            status_msg: None,
            bench: crate::bench::enabled(),
            frames: 0,
            ipc_rx,
            tray_tx,
            tray_rx,
            tray_on: false,
            serve: launch.serve,
            hidden: launch.background,
            quitting: false,
            icon_set: false,
            quit_confirm: false,
            settings: None,
            thumbs: HashMap::new(),
            thumb_wanted: RefCell::new(Vec::new()),
            thumb_pending: HashSet::new(),
            thumb_worker: None,
            last_zoom: Instant::now(),
            snapshot: std::env::var_os("LWK_SNAPSHOT").map(|p| (PathBuf::from(p), false)),
            cfg_dirty_at: None,
            addr_suggest: Vec::new(),
            addr_sel: None,
            addr_list: None,
            addr_listing: None,
            addr_list_tx,
            addr_list_rx,
            bulk: None,
            palette: None,
            tree_open: HashSet::new(),
            tree_children: HashMap::new(),
            tree_wanted: RefCell::new(Vec::new()),
            tree_tx,
            tree_rx,
            tree_scroll: std::cell::Cell::new(false),
            dual: false,
            pane_tabs: [0, 0],
            focus_pane: 0,
            pane_rects: [Rect::NOTHING; 2],
            detail_cols: std::cell::Cell::new([300.0, 150.0, 130.0, 96.0]),
            taskbar_state: crate::shell::TaskbarState::None,
            taskbar_at: Instant::now(),
            started: Instant::now(),
        };
        if let Some(name) = select {
            app.tabs[0].reselect.insert(name.clone());
            app.tabs[0].recursor = Some(name);
        }
        if launch.target.is_empty() && launch.search.is_none() && !launch.background {
            app.restore_session();
        }
        app.load(0, true, false);
        app.update_tray();
        // Development aid for screenshots: LWK_OPEN=settings or palette.
        match std::env::var("LWK_OPEN").as_deref() {
            Ok("settings") => app.open_settings(),
            Ok("palette") => app.palette = Some(crate::palette::Palette::new()),
            Ok("dual") => app.toggle_dual(),
            Ok("paste") => app.paste(None),
            _ => {}
        }
        crate::bench::mark("app state ready");
        app
    }

    pub fn t(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tm(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    // -----------------------------------------------------------------------
    // Loading

    /// Starts listing tab `ti`. A soft load keeps showing the old listing and
    /// swaps the new one in when it is complete (used for auto refresh).
    fn load(&mut self, ti: usize, new_place: bool, soft: bool) {
        if new_place {
            let remembered = self.tabs[ti].loc.dir().and_then(|d| self.cfg.folder_view(d));
            self.tabs[ti].view_mode = remembered;
            if let Location::Folder(p) = &self.tabs[ti].loc {
                let p = p.clone();
                self.cfg.touch_recent(&p);
                self.cfg_dirty_at.get_or_insert(Instant::now());
            }
        }
        let generation = self.next_gen;
        self.next_gen += 1;
        let ctx = self.ctx.clone();
        let tx = self.tx.clone();
        let watch_tx = self.watch_tx.clone();
        let is_active = ti == self.active;
        let t = &mut self.tabs[ti];
        t.generation = generation;
        t.reload_due = None;
        if new_place {
            t.nav_id += 1;
            t.filter.clear();
            t.applied_filter.clear();
            t.last_scroll = 0.0;
            t.rename = None;
            t.watcher = t.loc.dir().map(|d| crate::watch::watch(d.clone(), t.uid, watch_tx, ctx.clone()));
        }
        t.soft = soft;
        t.staging.clear();
        if !soft {
            t.entries.clear();
            t.view.clear();
            t.selected.clear();
            t.cursor = None;
            t.anchor = None;
        }
        t.load_error = None;
        if let Some(c) = t.cancel.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        match t.loc.clone() {
            Location::ThisPc => {
                t.loading = false;
                fsx::spawn_sys(self.sys_tx.clone(), ctx, false);
            }
            Location::Folder(p) => {
                t.loading = true;
                t.load_started = Instant::now();
                fsx::spawn_list(p, generation, tx, ctx);
            }
            Location::Search { root, query } => {
                t.loading = true;
                t.load_started = Instant::now();
                let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                t.cancel = Some(cancel.clone());
                fsx::spawn_search(root, query, generation, tx, ctx, cancel);
            }
        }
        if is_active {
            self.after_location_change();
        }
    }

    fn after_location_change(&mut self) {
        self.addr_editing = false;
        self.addr_text = self.t().loc.text();
        self.typeahead.clear();
        self.preview.clear();
        self.thumbs.clear();
        self.thumb_pending.clear();
        self.reveal_in_tree();
        let title = format!("{} - LwkExplorer", self.t().loc.short_name());
        self.ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }

    pub fn go(&mut self, loc: Location) {
        if loc == self.t().loc {
            self.refresh();
            return;
        }
        let old = std::mem::replace(&mut self.tm().loc, loc);
        self.remember_child(&old);
        let t = self.tm();
        t.back.push(old);
        t.fwd.clear();
        self.load(self.active, true, false);
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.tm().back.pop() {
            let old = std::mem::replace(&mut self.tm().loc, prev);
            self.remember_child(&old);
            self.tm().fwd.push(old);
            self.load(self.active, true, false);
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.tm().fwd.pop() {
            let old = std::mem::replace(&mut self.tm().loc, next);
            self.remember_child(&old);
            self.tm().back.push(old);
            self.load(self.active, true, false);
        }
    }

    fn go_up(&mut self) {
        if let Location::Folder(p) = &self.t().loc {
            let target = match p.parent() {
                Some(parent) => Location::Folder(parent.to_path_buf()),
                None => Location::ThisPc,
            };
            self.go(target);
        }
    }

    /// When leaving a folder for its parent, select it again in the parent.
    fn remember_child(&mut self, old: &Location) {
        let t = self.tm();
        t.reselect.clear();
        t.recursor = None;
        if let (Location::Folder(old), Location::Folder(new)) = (old, &t.loc) {
            if old.parent() == Some(new.as_path()) {
                if let Some(name) = old.file_name() {
                    let name = name.to_string_lossy().into_owned();
                    t.reselect.insert(name.clone());
                    t.recursor = Some(name);
                    t.scroll_to_cursor = true;
                }
            }
        }
    }

    pub fn refresh(&mut self) {
        self.tm().remember_selection();
        self.load(self.active, false, true);
    }

    fn pump(&mut self) {
        while let Ok((generation, msg)) = self.rx.try_recv() {
            let Some(ti) = self.tabs.iter().position(|t| t.generation == generation) else { continue };
            let cfg = &self.cfg;
            let t = &mut self.tabs[ti];
            match msg {
                LoadMsg::Batch(mut batch) => {
                    theme::ensure_fonts_for(&self.ctx, batch.iter().map(|e| e.name.as_str()));
                    if t.soft {
                        t.staging.append(&mut batch);
                    } else {
                        t.entries.append(&mut batch);
                        t.selected.resize(t.entries.len(), false);
                        t.view_dirty = true;
                    }
                }
                LoadMsg::Done(err) => {
                    if t.soft {
                        if err.is_none() {
                            if t.reselect.is_empty() && t.recursor.is_none() {
                                t.remember_selection();
                            }
                            t.entries = std::mem::take(&mut t.staging);
                        }
                        t.soft = false;
                    }
                    t.loading = false;
                    t.load_error = err;
                    t.load_ms = Some(t.load_started.elapsed().as_secs_f32() * 1000.0);
                    t.selected.resize(t.entries.len(), false);
                    t.restore_selection();
                    t.rebuild_view(cfg);
                    // Photo and video folders open in large icons, like Explorer.
                    if cfg.smart_views && t.view_mode.is_none() && t.loc.dir().is_some() {
                        let files: Vec<&Entry> = t.entries.iter().filter(|e| !e.is_dir && !e.hidden()).collect();
                        let media = files
                            .iter()
                            .filter(|e| matches!(icons::category(e.ext()), icons::Cat::Image | icons::Cat::Video))
                            .count();
                        if files.len() >= 4 && media * 10 >= files.len() * 6 {
                            t.view_mode = Some(ViewMode::LargeIcons);
                        }
                    }
                    if t.cursor.is_some() {
                        t.scroll_to_cursor = true;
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
        // Folder changed on disk: reload shortly (changes come in bursts).
        while let Ok(uid) = self.watch_rx.try_recv() {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.uid == uid) {
                if t.reload_due.is_none() {
                    t.reload_due = Some(Instant::now() + Duration::from_millis(350));
                    self.ctx.request_repaint_after(Duration::from_millis(360));
                }
            }
        }
        let due: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.loading && t.rename.is_none() && t.reload_due.is_some_and(|d| Instant::now() >= d))
            .map(|(i, _)| i)
            .collect();
        for ti in due {
            self.tabs[ti].remember_selection();
            self.load(ti, false, true);
        }
        while let Ok(m) = self.msg_rx.try_recv() {
            self.flash(m);
        }
        while let Ok((dir, subdirs)) = self.tree_rx.try_recv() {
            self.tree_children.insert(dir, Some(subdirs));
        }
        while let Ok((p, bytes, files)) = self.size_rx.try_recv() {
            self.sizes.insert(p, SizeState::Done(bytes, files));
        }
        let cfg = &self.cfg;
        for t in &mut self.tabs {
            if t.view_dirty {
                t.rebuild_view(cfg);
            }
        }

        // Finished copy/move jobs become undoable.
        for j in &mut self.engine.jobs {
            if j.undo_taken {
                continue;
            }
            let p = j.progress.lock().unwrap();
            if p.phase() == Phase::Done {
                j.undo_taken = true;
                if matches!(j.kind, Kind::Compress | Kind::Extract) && p.errors.is_empty() {
                    self.undo.push(Undo::Created(j.dest.clone()));
                }
                if !p.results.is_empty() {
                    match j.kind {
                        Kind::Copy => self.undo.push(Undo::Copied(p.results.iter().map(|(_, d)| d.clone()).collect())),
                        Kind::Move => self.undo.push(Undo::Moved(p.results.clone())),
                        Kind::Delete | Kind::Compress | Kind::Extract => {}
                    }
                }
            }
        }
        self.update_taskbar_and_notify();
        self.engine.cleanup();
        if self.engine.busy() {
            self.ctx.request_repaint_after(Duration::from_millis(250));
        }
        // Someone else changed the clipboard: our cut marks no longer apply.
        if !self.cut_set.is_empty() && winshell::sequence() != self.clip_seq {
            self.cut_set.clear();
        }
        if self.cfg_dirty_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            self.cfg_dirty_at = None;
            self.cfg.save();
        }
        self.preview.pump(&self.ctx);
        if let Some((_, rx)) = &self.thumb_worker {
            let done: Vec<crate::shell::Thumb> = rx.try_iter().collect();
            for th in done {
                let key = (th.path, th.size);
                if !self.thumb_pending.remove(&key) {
                    continue; // asked for in a folder we already left
                }
                let tex = th.image.map(|img| self.ctx.load_texture("lwk-thumb", img, egui::TextureOptions::LINEAR));
                self.thumbs.insert(key, tex);
            }
        }
    }

    /// Sends this frame's thumbnail wishes to the worker (started on first use).
    fn request_thumbs(&mut self) {
        let wanted = std::mem::take(&mut *self.thumb_wanted.borrow_mut());
        if wanted.is_empty() {
            return;
        }
        let ctx = self.ctx.clone();
        let (tx, _) = self.thumb_worker.get_or_insert_with(|| crate::shell::spawn_thumbnailer(ctx));
        for key in wanted {
            if !self.thumbs.contains_key(&key) && self.thumb_pending.insert(key.clone()) {
                let _ = tx.send(key);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Background mode, tray and requests from other launches

    /// Closing the window keeps the process alive (in the tray) so the next
    /// Win+E opens instantly.
    fn resident(&self) -> bool {
        self.serve && self.cfg.keep_running
    }

    fn update_tray(&mut self) {
        if self.resident() && !self.tray_on {
            tray::start(self.tray_tx.clone(), self.ctx.clone());
            self.tray_on = true;
        } else if !self.resident() && self.tray_on {
            tray::stop();
            self.tray_on = false;
        }
    }

    /// Another launch asked to open something (Win+E, a folder double-click).
    fn open_request(&mut self, target: &str) {
        if let system::Target::Explorer(s) = system::parse_target(target) {
            system::open_in_windows_explorer(&s);
            return;
        }
        let (loc, select) = location_for(target);
        if self.hidden {
            // The window was "closed": start fresh, like a new Explorer window.
            let uid = self.next_uid;
            self.next_uid += 1;
            self.tabs = vec![Tab::new(uid, loc)];
            self.active = 0;
        } else {
            let uid = self.next_uid;
            self.next_uid += 1;
            let at = self.active + 1;
            self.tabs.insert(at, Tab::new(uid, loc));
            self.active = at;
        }
        if let Some(name) = select {
            let t = self.tm();
            t.reselect.insert(name.clone());
            t.recursor = Some(name);
        }
        self.load(self.active, true, false);
        self.show_window();
    }

    fn show_window(&mut self) {
        if self.hidden {
            crate::log::write("window shown from the background");
        }
        self.hidden = false;
        self.ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        self.ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.ctx.request_repaint();
    }

    /// Remembers the open folders for "reopen last folders".
    fn save_session(&mut self) {
        // Window placement, for next time (not while maximized or hidden).
        let (outer, inner, maxed, mini) = self.ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized.unwrap_or(false), v.minimized.unwrap_or(false))
        });
        if !self.hidden && !mini {
            self.cfg.maximized = maxed;
            if let (false, Some(o), Some(i)) = (maxed, outer, inner) {
                self.cfg.window = Some([o.min.x, o.min.y, i.width(), i.height()]);
            }
        }
        self.cfg.last_tabs = self.tabs.iter().filter_map(|t| t.loc.dir().cloned()).collect();
        self.cfg_dirty_at = None;
        self.cfg.save();
    }

    /// Opens last time's folders as tabs (first one replaces tab 0). Returns
    /// true if it did.
    fn restore_session(&mut self) -> bool {
        if !self.cfg.restore_tabs {
            return false;
        }
        let dirs: Vec<PathBuf> = self.cfg.last_tabs.iter().filter(|p| p.is_dir()).cloned().collect();
        if dirs.is_empty() {
            return false;
        }
        self.tabs.clear();
        for d in dirs {
            let uid = self.next_uid;
            self.next_uid += 1;
            self.tabs.push(Tab::new(uid, Location::Folder(d)));
        }
        self.active = 0;
        for i in 1..self.tabs.len() {
            self.load(i, true, false);
        }
        true
    }

    /// "Closes" the window but keeps running in the tray.
    fn hide_to_background(&mut self) {
        self.save_session();
        self.ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        self.hidden = true;
        // Drop the open folders and give memory back to Windows while hidden.
        let uid = self.next_uid;
        self.next_uid += 1;
        self.tabs = vec![Tab::new(uid, Location::ThisPc)];
        self.active = 0;
        self.preview.clear();
        self.drag = None;
        self.band = None;
        self.addr_editing = false;
        trim_memory();
    }

    fn quit(&mut self) {
        self.save_session();
        self.quitting = true;
        for j in &self.engine.jobs {
            j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.tray_on {
            tray::stop();
            self.tray_on = false;
        }
        self.ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        self.ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// The window's close button (or closing the last tab).
    fn handle_close_request(&mut self, ui: &Ui) {
        if !ui.input(|i| i.viewport().close_requested()) || self.quitting {
            return;
        }
        if !self.resident() && !self.engine.busy() {
            self.save_session();
        }
        if self.resident() {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            crate::log::write("window closed, still running in the tray");
            self.hide_to_background();
        } else if self.engine.busy() {
            // Quitting now would stop a copy halfway.
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            self.quit_confirm = true;
        } else {
            crate::log::write(if self.serve { "window closed (keep running in the background is off)" } else { "window closed" });
        }
    }

    /// "123 GB free" for the drive of the open folder.
    fn free_space_text(&self) -> Option<String> {
        let base = self.t().loc.base()?.to_string_lossy().to_ascii_uppercase();
        let letter = base.chars().next()?;
        let d = self.drives.iter().find(|d| d.letter == letter && base.get(1..2) == Some(":"))?;
        (d.total > 0).then(|| format!("{} free on {}:", fsx::format_size(d.free), d.letter))
    }

    /// Ctrl+mouse wheel steps through the icon sizes, like in Explorer.
    fn zoom_view(&mut self, bigger: bool) {
        const STEPS: [ViewMode; 6] = [
            ViewMode::Details,
            ViewMode::List,
            ViewMode::SmallIcons,
            ViewMode::MediumIcons,
            ViewMode::LargeIcons,
            ViewMode::ExtraLargeIcons,
        ];
        let cur = if self.view() == ViewMode::Tiles { ViewMode::MediumIcons } else { self.view() };
        let i = STEPS.iter().position(|&v| v == cur).unwrap_or(0);
        let next = if bigger { (i + 1).min(STEPS.len() - 1) } else { i.saturating_sub(1) };
        if STEPS[next] != self.view() {
            self.set_view(STEPS[next]);
        }
    }

    /// Development aid: grabs the rendered frame straight from the GPU (works
    /// even when the screen is off) and writes it as a PNG.
    fn snapshot_step(&mut self, ui: &Ui) {
        let Some((path, requested)) = self.snapshot.clone() else { return };
        let delay = std::env::var("LWK_SNAPSHOT_DELAY").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let settled = self.frames > 20
            && !self.t().loading
            && self.thumb_pending.is_empty()
            && self.started.elapsed() >= Duration::from_millis(delay);
        if !requested && settled {
            self.snapshot = Some((path.clone(), true));
            let ctx = ui.ctx().clone();
            let done = egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8);
                ctx.send_viewport_cmd(ViewportCommand::Close);
                ctx.request_repaint();
            });
            ui.ctx().send_viewport_cmd(ViewportCommand::Screenshot(done));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }

    pub fn open_settings(&mut self) {
        self.settings =
            Some(SettingsView { is_default: system::is_default(), startup: system::starts_with_windows(), message: None });
    }

    /// Copy progress on the taskbar button, and a tray message when a long
    /// job ends while the window is hidden or in the background.
    fn update_taskbar_and_notify(&mut self) {
        let (mut done, mut total, mut running, mut paused, mut scanning) = (0u64, 0u64, false, true, false);
        for j in &self.engine.jobs {
            let p = j.progress.lock().unwrap();
            match p.phase() {
                Phase::Queued | Phase::Scanning => {
                    running = true;
                    scanning = true;
                    paused = false;
                }
                Phase::Running => {
                    running = true;
                    done += p.done_bytes;
                    total += p.total_bytes;
                    if !j.paused.load(std::sync::atomic::Ordering::Relaxed) {
                        paused = false;
                    }
                }
                _ => {}
            }
        }
        let state = if !running {
            crate::shell::TaskbarState::None
        } else if total == 0 || (scanning && done == 0) {
            crate::shell::TaskbarState::Busy
        } else if paused {
            crate::shell::TaskbarState::Paused(done, total)
        } else {
            crate::shell::TaskbarState::Progress(done, total)
        };
        if state != self.taskbar_state && (self.taskbar_at.elapsed() > Duration::from_millis(250) || !running) {
            self.taskbar_state = state;
            self.taskbar_at = Instant::now();
            if !self.hidden {
                crate::shell::set_taskbar(state);
            }
        }
        let in_background = self.hidden || !self.ctx.input(|i| i.viewport().focused.unwrap_or(true));
        for j in &mut self.engine.jobs {
            if j.announced {
                continue;
            }
            let p = j.progress.lock().unwrap();
            if !matches!(p.phase(), Phase::Done | Phase::Cancelled) {
                continue;
            }
            j.announced = true;
            if in_background && self.tray_on && j.submitted.elapsed() > Duration::from_secs(8) {
                let what = if p.errors.is_empty() { "Finished".to_owned() } else { format!("Finished with {} problems", p.errors.len()) };
                crate::tray::notify(&j.title(), &what);
            }
        }
    }

    pub fn flash(&mut self, msg: String) {
        self.status_msg = Some((msg, Instant::now()));
        self.ctx.request_repaint_after(Duration::from_secs(4));
    }

    fn open_idx(&mut self, idx: usize) {
        let Some(path) = self.t().path_of(idx) else { return };
        let e = &self.t().entries[idx];
        // Shortcuts to folders open here instead of in Windows Explorer.
        let folder_shortcut =
            if e.ext() == "lnk" { crate::shell::resolve_shortcut(&path).filter(|t| t.is_dir()) } else { None };
        if e.is_dir {
            self.go(Location::Folder(path));
        } else if let Some(target) = folder_shortcut {
            self.go(Location::Folder(target));
        } else {
            let name = e.name.clone();
            self.flash(format!("Opening {name}..."));
            fsx::shell_open(&path, None);
        }
    }

    fn open_tab(&mut self, loc: Location) {
        let uid = self.next_uid;
        self.next_uid += 1;
        let at = self.active + 1;
        self.tabs.insert(at, Tab::new(uid, loc));
        for p in &mut self.pane_tabs {
            if *p >= at {
                *p += 1;
            }
        }
        self.active = at;
        self.pane_tabs[self.focus_pane] = at;
        self.load(at, true, false);
    }

    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            self.ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.tabs.remove(i);
        if self.active >= self.tabs.len() || self.active > i {
            self.active = self.active.saturating_sub(1);
        }
        for p in &mut self.pane_tabs {
            if *p > i || *p >= self.tabs.len() {
                *p = p.saturating_sub(1);
            }
        }
        self.pane_tabs[self.focus_pane] = self.active;
        self.fix_panes();
        self.after_location_change();
    }

    fn switch_tab(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.active {
            if self.dual && self.pane_tabs[1 - self.focus_pane] == i {
                self.focus_pane = 1 - self.focus_pane;
            }
            self.active = i;
            self.pane_tabs[self.focus_pane] = i;
            self.after_location_change();
        }
    }

    /// Turns dual pane on or off. With one tab, a second one is opened on the
    /// same folder for the other side.
    fn toggle_dual(&mut self) {
        if self.dual {
            self.dual = false;
            return;
        }
        if self.tabs.len() == 1 {
            let uid = self.next_uid;
            self.next_uid += 1;
            self.tabs.push(Tab::new(uid, self.t().loc.clone()));
            self.load(1, true, false);
        }
        let other = if self.active + 1 < self.tabs.len() { self.active + 1 } else { self.active - 1 };
        self.pane_tabs = [self.active, other];
        self.focus_pane = 0;
        self.dual = true;
    }

    /// Keeps the pane tab indices valid after tabs change.
    fn fix_panes(&mut self) {
        let n = self.tabs.len();
        if n < 2 {
            self.dual = false;
            self.pane_tabs = [0, 0];
            self.focus_pane = 0;
            return;
        }
        for p in &mut self.pane_tabs {
            *p = (*p).min(n - 1);
        }
        self.pane_tabs[self.focus_pane] = self.active;
        let f = self.focus_pane;
        if self.pane_tabs[1 - f] == self.pane_tabs[f] {
            self.pane_tabs[1 - f] = if self.active + 1 < n { self.active + 1 } else { self.active - 1 };
        }
    }

    /// A click in the other pane gives it focus before anything else runs, so
    /// the click acts on that pane's folder.
    fn focus_pane_under_pointer(&mut self, ui: &Ui) {
        if !self.dual {
            return;
        }
        self.fix_panes();
        let pressed = ui.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None });
        let other = 1 - self.focus_pane;
        if pressed.is_some_and(|p| self.pane_rects[other].contains(p)) {
            self.focus_pane = other;
            self.active = self.pane_tabs[other];
            self.addr_editing = false;
            self.addr_text = self.t().loc.text();
            let title = format!("{} - LwkExplorer", self.t().loc.short_name());
            self.ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
    }

    /// Folder shown in the pane without focus (dual pane only).
    pub fn other_pane_dir(&self) -> Option<PathBuf> {
        if !self.dual {
            return None;
        }
        self.tabs.get(self.pane_tabs[1 - self.focus_pane]).and_then(|t| t.loc.dir().cloned())
    }

    // -----------------------------------------------------------------------
    // File operations

    fn current_dir(&self) -> Option<PathBuf> {
        self.t().loc.dir().cloned()
    }

    fn put_on_clipboard(&mut self, cut: bool) {
        let paths = self.t().selected_paths();
        if paths.is_empty() {
            return;
        }
        if winshell::set_files(&paths, cut) {
            self.clip_seq = winshell::sequence();
            self.cut_set = if cut { paths.iter().cloned().collect() } else { HashSet::new() };
            let n = paths.len();
            let what = if n == 1 { "1 item".to_owned() } else { format!("{n} items") };
            self.flash(if cut { format!("Cut {what}. Paste it somewhere to move it.") } else { format!("Copied {what}") });
        } else {
            self.flash("Could not open the clipboard, try again".to_owned());
        }
    }

    fn paste(&mut self, target: Option<PathBuf>) {
        let Some(dest) = target.or_else(|| self.current_dir()) else { return };
        let Some((paths, cut)) = winshell::get_files() else {
            self.flash("Nothing to paste".to_owned());
            return;
        };
        let kind = if cut { Kind::Move } else { Kind::Copy };
        self.engine.submit(kind, paths, dest);
        if cut {
            winshell::clear_if(winshell::sequence());
            self.cut_set.clear();
        }
    }

    fn delete(&mut self, permanent: bool) {
        let paths = self.t().selected_paths();
        if paths.is_empty() {
            return;
        }
        if permanent {
            self.confirm = Some(paths);
            return;
        }
        let tx = self.msg_tx.clone();
        let ctx = self.ctx.clone();
        let n = paths.len();
        let s = if n == 1 { "" } else { "s" };
        self.flash(format!("Moving {n} item{s} to the Recycle Bin..."));
        std::thread::spawn(move || {
            let msg = match winshell::recycle(&paths) {
                Ok(()) => format!("Moved {n} item{s} to the Recycle Bin"),
                Err(e) => e,
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn start_rename(&mut self, idx: usize) {
        let t = self.tm();
        let Some(dir) = t.path_of(idx).and_then(|p| p.parent().map(Path::to_path_buf)) else { return };
        let Some(e) = t.entries.get(idx) else { return };
        t.rename = Some(Rename { dir, orig: e.name.clone(), text: e.name.clone(), focus: true, is_dir: e.is_dir });
        t.select_only(idx);
        t.scroll_to_cursor = true;
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.tm().rename.take() else { return };
        let dir = r.dir.clone();
        let new = r.text.trim().to_owned();
        if new == r.orig {
            return;
        }
        if let Err(e) = winshell::validate_name(&new) {
            self.flash(e.to_owned());
            self.tm().rename = Some(Rename { focus: true, ..r });
            return;
        }
        let differs_only_in_case = new.eq_ignore_ascii_case(&r.orig);
        if !differs_only_in_case && dir.join(&new).exists() {
            self.flash(format!("\"{new}\" already exists here"));
            self.tm().rename = Some(Rename { focus: true, ..r });
            return;
        }
        match std::fs::rename(dir.join(&r.orig), dir.join(&new)) {
            Ok(()) => {
                let cfg = &self.cfg;
                let t = &mut self.tabs[self.active];
                let found = t.entries.iter().position(|e| {
                    e.name == r.orig && e.dir.as_deref().is_none_or(|d| d == dir.as_path())
                });
                if let Some(i) = found {
                    t.entries[i].lower = new.to_lowercase();
                    t.entries[i].name = new.clone();
                    t.rebuild_view(cfg);
                    t.select_only(i);
                    t.scroll_to_cursor = true;
                }
                self.undo.push(Undo::Rename { dir, from: r.orig, to: new });
            }
            Err(e) => self.flash(format!("Can't rename: {e}")),
        }
    }

    fn create_new(&mut self, folder: bool) {
        let Some(dir) = self.current_dir() else { return };
        let name = if folder {
            winshell::unique_name(&dir, "New folder", "")
        } else {
            winshell::unique_name(&dir, "New Text Document", ".txt")
        };
        let path = dir.join(&name);
        let res = if folder { std::fs::create_dir(&path) } else { std::fs::File::create(&path).map(|_| ()) };
        if let Err(e) = res {
            self.flash(format!("Can't create it here: {e}"));
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_secs() + 11_644_473_600) * 10_000_000)
            .unwrap_or(0);
        let cfg = &self.cfg;
        let t = &mut self.tabs[self.active];
        t.entries.push(Entry {
            lower: name.to_lowercase(),
            name: name.clone(),
            is_dir: folder,
            size: 0,
            modified: now,
            attrs: if folder { 0x10 } else { 0x20 },
            dir: None,
        });
        t.selected.push(false);
        t.filter.clear();
        t.rebuild_view(cfg);
        let idx = t.entries.len() - 1;
        self.undo.push(Undo::Created(path));
        self.start_rename(idx);
    }

    fn undo(&mut self) {
        let Some(u) = self.undo.pop() else {
            self.flash("Nothing to undo".to_owned());
            return;
        };
        match u {
            Undo::Rename { dir, from, to } => match std::fs::rename(dir.join(&to), dir.join(&from)) {
                Ok(()) => self.flash(format!("Renamed \"{to}\" back to \"{from}\"")),
                Err(e) => self.flash(format!("Undo failed: {e}")),
            },
            Undo::Created(p) => self.recycle_quiet(vec![p], "Removed the new item"),
            Undo::Copied(ps) => self.recycle_quiet(ps, "Removed the copies (they are in the Recycle Bin)"),
            Undo::Bulk(items) => {
                let mut failed = 0;
                for (dir, from, to) in items.iter().rev() {
                    if std::fs::rename(dir.join(to), dir.join(from)).is_err() {
                        failed += 1;
                    }
                }
                self.flash(if failed == 0 { format!("Undid renaming {} items", items.len()) } else { format!("Undo: {failed} items could not be renamed back") });
            }
            Undo::Moved(pairs) => {
                // Group by where things came from and move them back.
                let mut groups: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
                for (from, to) in pairs {
                    if let Some(parent) = from.parent() {
                        groups.entry(parent.to_path_buf()).or_default().push(to);
                    }
                }
                for (dest, items) in groups {
                    self.engine.submit(Kind::Move, items, dest);
                }
                self.flash("Moving the items back".to_owned());
            }
        }
    }

    fn recycle_quiet(&mut self, paths: Vec<PathBuf>, done: &'static str) {
        let tx = self.msg_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let msg = match winshell::recycle(&paths) {
                Ok(()) => done.to_owned(),
                Err(e) => e,
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn compress(&mut self, paths: Vec<PathBuf>) {
        let Some(dir) = paths.first().and_then(|p| p.parent()).map(Path::to_path_buf) else { return };
        let base = if paths.len() == 1 {
            let name = paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let is_dir = paths[0].is_dir();
            winshell::split_ext(&name, is_dir).0.to_owned()
        } else {
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Archive".to_owned())
        };
        let zip = dir.join(winshell::unique_name(&dir, &base, ".zip"));
        self.engine.submit(Kind::Compress, paths, zip);
    }

    fn extract(&mut self, archive: PathBuf) {
        let Some(dir) = archive.parent().map(Path::to_path_buf) else { return };
        let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = name.split('.').next().unwrap_or(&name).to_owned();
        let dest = dir.join(winshell::unique_name(&dir, &stem, ""));
        self.engine.submit(Kind::Extract, vec![archive], dest);
    }

    fn calc_size(&mut self, path: PathBuf) {
        if matches!(self.sizes.get(&path), Some(SizeState::Working)) {
            return;
        }
        self.sizes.insert(path.clone(), SizeState::Working);
        let tx = self.size_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            use std::os::windows::fs::MetadataExt;
            let (mut bytes, mut files) = (0u64, 0u64);
            let mut stack = vec![path.clone()];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(m) = e.metadata() else { continue };
                    if m.is_dir() {
                        if m.file_attributes() & 0x400 == 0 {
                            stack.push(e.path());
                        }
                    } else {
                        bytes += m.len();
                        files += 1;
                    }
                }
            }
            let _ = tx.send((path, bytes, files));
            ctx.request_repaint();
        });
    }

    fn drop_on(&mut self, target: PathBuf, ctrl: bool, shift: bool) {
        let Some(drag) = self.drag.take() else { return };
        if target == drag.src_dir || drag.paths.iter().any(|p| target.starts_with(p)) {
            return;
        }
        let same = drag.paths.first().is_some_and(|p| winshell::same_volume(p, &target));
        let kind = if ctrl {
            Kind::Copy
        } else if shift || same {
            Kind::Move
        } else {
            Kind::Copy
        };
        self.engine.submit(kind, drag.paths, target);
    }

    // -----------------------------------------------------------------------
    // Keyboard

    fn handle_keys(&mut self, ui: &Ui) {
        let focused = ui.ctx().memory(|m| m.focused());
        let filter_id = Id::unique(FILTER_ID);
        let addr_id = Id::unique(ADDR_ID);
        let rename_id = Id::unique(RENAME_ID);
        let renaming = self.t().rename.is_some();
        let typing = focused == Some(filter_id) || focused == Some(addr_id) || focused == Some(rename_id) || renaming;
        let in_filter = focused == Some(filter_id);
        let modal = self.confirm.is_some()
            || self.settings.is_some()
            || self.quit_confirm
            || self.bulk.is_some()
            || self.palette.is_some()
            || self.engine.jobs.iter().any(|j| j.progress.lock().unwrap().ask.is_some());

        // Ctrl+V with files on the clipboard never reaches egui (it only
        // forwards text); a thread keyboard hook catches it instead.
        if winshell::take_paste_press() && !typing && !modal {
            self.paste(None);
        }

        if modal {
            return;
        }

        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Copy if !typing => self.put_on_clipboard(false),
                // egui reports Shift+Del as Cut (an old Windows shortcut); in a file
                // manager Shift+Del means delete permanently, like in Explorer.
                Event::Cut if !typing => {
                    let m = ui.input(|i| i.modifiers);
                    if m.shift && !m.command {
                        self.delete(true);
                    } else {
                        self.put_on_clipboard(true);
                    }
                }
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    if renaming {
                        if key == Key::Escape {
                            self.tm().rename = None;
                        }
                        continue;
                    }
                    match key {
                        Key::F5 => self.refresh(),
                        Key::L if m.command => self.start_address_edit(),
                        Key::D if m.alt => self.start_address_edit(),
                        Key::F4 => self.start_address_edit(),
                        Key::F if m.command => self.focus_filter = true,
                        Key::E if m.command => self.focus_filter = true,
                        Key::T if m.command => {
                            let loc = self.t().loc.clone();
                            self.open_tab(loc);
                        }
                        Key::W if m.command => self.close_tab(self.active),
                        Key::Tab if m.command => {
                            let n = self.tabs.len();
                            let i = if m.shift { (self.active + n - 1) % n } else { (self.active + 1) % n };
                            self.switch_tab(i);
                        }
                        Key::N if m.command && m.shift => self.create_new(true),
                        Key::N if m.command => {
                            if let Some(d) = self.current_dir() {
                                spawn_window(&d);
                            }
                        }
                        Key::P if m.alt => self.toggle_preview(),
                        Key::F3 => self.toggle_dual(),
                        Key::ArrowLeft if m.alt => self.go_back(),
                        Key::ArrowRight if m.alt => self.go_forward(),
                        Key::ArrowUp if m.alt => self.go_up(),
                        Key::Enter if m.alt => {
                            if let Some(p) = self.t().cursor.and_then(|c| self.t().path_of(c)).or(self.current_dir()) {
                                fsx::shell_properties(&p);
                            }
                        }
                        _ if typing => {
                            if in_filter {
                                match key {
                                    Key::Escape => {
                                        self.tm().filter.clear();
                                        ui.ctx().memory_mut(|mem| mem.surrender_focus(filter_id));
                                    }
                                    Key::Enter if !self.t().filter.trim().is_empty() && self.t().loc.base().is_some() => {
                                        // Enter in the filter box searches all subfolders.
                                        ui.ctx().memory_mut(|mem| mem.surrender_focus(filter_id));
                                        let query = self.t().filter.trim().to_owned();
                                        if let Some(root) = self.t().loc.base().cloned() {
                                            self.go(Location::Search { root, query });
                                        }
                                    }
                                    Key::ArrowDown | Key::Enter => {
                                        ui.ctx().memory_mut(|mem| mem.surrender_focus(filter_id));
                                        if self.t().cursor.is_none() && !self.t().view.is_empty() {
                                            self.tm().move_to(0, false, false);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Key::Backspace => self.go_back(),
                        Key::Enter => {
                            if let Some(c) = self.t().cursor {
                                self.open_idx(c);
                            }
                        }
                        Key::Escape => {
                            if self.drag.is_some() {
                                self.drag = None;
                            } else if !self.t().filter.is_empty() {
                                self.tm().filter.clear();
                            } else {
                                self.tm().clear_selection();
                            }
                        }
                        Key::Delete => self.delete(m.shift),
                        Key::F10 if m.shift => {
                            let paths = self.t().selected_paths();
                            if !paths.is_empty() {
                                crate::shell::show_menu(crate::shell::MenuRequest::Items(paths), false);
                            } else if let Some(d) = self.current_dir() {
                                crate::shell::show_menu(crate::shell::MenuRequest::Background(d), false);
                            }
                        }
                        Key::F2 => {
                            if self.t().selected_indices().nth(1).is_some() {
                                self.open_bulk_rename();
                            } else if let Some(c) = self.t().cursor {
                                self.start_rename(c);
                            }
                        }
                        Key::P if m.command => self.palette = Some(crate::palette::Palette::new()),
                        Key::Z if m.command => self.undo(),
                        Key::A if m.command => self.tm().select_all(),
                        Key::I if m.command => self.tm().invert_selection(),
                        Key::C if m.command && m.shift => {
                            let text = self.paths_text(self.t().selected_paths());
                            if !text.is_empty() {
                                self.ctx.copy_text(text);
                                self.flash("Path copied".to_owned());
                            }
                        }
                        Key::Space if m.command => {
                            if let Some(c) = self.t().cursor {
                                let t = self.tm();
                                t.selected[c] = !t.selected[c];
                            }
                        }
                        Key::ArrowDown => {
                            let s = self.t().step_v as isize;
                            self.tm().move_by(s, m.shift, m.command)
                        }
                        Key::ArrowUp => {
                            let s = self.t().step_v as isize;
                            self.tm().move_by(-s, m.shift, m.command)
                        }
                        Key::ArrowRight if self.t().step_h > 0 => {
                            let s = self.t().step_h as isize;
                            self.tm().move_by(s, m.shift, m.command)
                        }
                        Key::ArrowLeft if self.t().step_h > 0 => {
                            let s = self.t().step_h as isize;
                            self.tm().move_by(-s, m.shift, m.command)
                        }
                        Key::PageDown => {
                            let s = self.t().page as isize;
                            self.tm().move_by(s, m.shift, m.command)
                        }
                        Key::PageUp => {
                            let s = self.t().page as isize;
                            self.tm().move_by(-s, m.shift, m.command)
                        }
                        Key::Home if !self.t().view.is_empty() => self.tm().move_to(0, m.shift, m.command),
                        Key::End if !self.t().view.is_empty() => {
                            let last = self.t().view.len() - 1;
                            self.tm().move_to(last, m.shift, m.command)
                        }
                        _ if m.command && m.shift => {
                            if let Some(n) = digit(key).filter(|&n| (1..=7).contains(&n)) {
                                self.set_view(ViewMode::ALL[n - 1]);
                            }
                        }
                        _ if m.command => {
                            if let Some(n) = digit(key).filter(|&n| n >= 1) {
                                let i = if n == 9 { self.tabs.len() - 1 } else { n - 1 };
                                self.switch_tab(i);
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
        let needle = self.typeahead.clone();
        let t = self.tm();
        let n = t.view.len();
        if n == 0 {
            return;
        }
        let find = |t: &Tab, needle: &str, start: usize| {
            (0..n).map(|k| (start + k) % n).find(|&p| t.entries[t.view[p] as usize].lower.starts_with(needle))
        };
        let cur = t.cursor_pos();
        let single = needle.chars().count() == 1;
        let start = cur.map(|p| if single { p + 1 } else { p }).unwrap_or(0);
        let mut hit = find(t, &needle, start);
        if hit.is_none() {
            let mut chars = needle.chars();
            if let Some(first) = chars.next() {
                if chars.all(|c| c == first) {
                    hit = find(t, &first.to_string(), cur.map_or(0, |p| p + 1));
                }
            }
        }
        if let Some(p) = hit {
            t.move_to(p, false, false);
        }
    }

    fn start_address_edit(&mut self) {
        self.addr_editing = true;
        self.addr_focus = true;
        self.addr_text = self.t().loc.text();
    }

    /// The view of the tab being drawn.
    pub fn view(&self) -> ViewMode {
        self.t().view_mode.unwrap_or(self.cfg.view)
    }

    /// Sets the view for this folder (remembered) and as the default for
    /// folders that have none.
    fn set_view(&mut self, v: ViewMode) {
        self.cfg.view = v;
        self.tm().view_mode = Some(v);
        if let Some(dir) = self.t().loc.dir().cloned() {
            self.cfg.remember_view(&dir, v);
        }
        self.cfg.save();
        self.tm().scroll_to_cursor = true;
    }

    fn toggle_preview(&mut self) {
        self.cfg.show_preview = !self.cfg.show_preview;
        self.cfg.save();
        if !self.cfg.show_preview {
            self.preview.clear();
        }
    }

    pub fn paths_text(&self, paths: Vec<PathBuf>) -> String {
        paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n")
    }

    // -----------------------------------------------------------------------
    // Actions

    fn apply(&mut self, acts: Vec<Act>, ui: &Ui) {
        let generation = self.t().generation;
        let mods = ui.input(|i| i.modifiers);
        for act in acts {
            let stale = self.t().generation != generation;
            let n = self.t().entries.len();
            match act {
                Act::Click { idx, ctrl, shift } if !stale && idx < n => {
                    let t = self.tm();
                    if shift {
                        if let Some(pos) = t.pos_of(idx) {
                            t.select_range(pos, ctrl);
                        }
                    } else if ctrl {
                        t.selected[idx] = !t.selected[idx];
                        t.cursor = Some(idx);
                        t.anchor = Some(idx);
                    } else {
                        t.select_only(idx);
                    }
                }
                Act::Open(idx) if !stale && idx < n => self.open_idx(idx),
                Act::RightSel(idx) if !stale && idx < n => {
                    let t = self.tm();
                    if t.selected[idx] {
                        t.cursor = Some(idx);
                    } else {
                        t.select_only(idx);
                    }
                }
                Act::StartRename(idx) if !stale && idx < n => self.start_rename(idx),
                Act::DragStart(idx) if !stale && idx < n => {
                    if !self.t().selected[idx] {
                        self.tm().select_only(idx);
                    }
                    let paths = self.t().selected_paths();
                    let src = self.current_dir().or_else(|| paths.first().and_then(|p| p.parent().map(Path::to_path_buf)));
                    if let (Some(dir), false) = (src, paths.is_empty()) {
                        let label = if paths.len() == 1 {
                            paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        } else {
                            format!("{} items", paths.len())
                        };
                        self.drag = Some(Drag { paths, src_dir: dir, label });
                    }
                }
                Act::Click { .. } | Act::Open(_) | Act::RightSel(_) | Act::StartRename(_) | Act::DragStart(_) => {}
                Act::Go(loc) => self.go(loc),
                Act::GoNewTab(loc) => self.open_tab(loc),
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
                Act::ShowInExplorer(p) => winshell::show_in_explorer(&p),
                Act::NewWindow(p) => spawn_window(&p),
                Act::CalcSize(p) => self.calc_size(p),
                Act::ClearSel => {
                    if !mods.command && !mods.shift {
                        self.tm().clear_selection();
                    }
                }
                Act::SelectAll => self.tm().select_all(),
                Act::InvertSel => self.tm().invert_selection(),
                Act::Sort(k) => {
                    if self.cfg.sort_key == k {
                        self.cfg.sort_desc = !self.cfg.sort_desc;
                    } else {
                        self.cfg.sort_key = k;
                        self.cfg.sort_desc = false;
                    }
                    self.cfg.save();
                    self.mark_all_dirty();
                }
                Act::SortDesc(d) => {
                    self.cfg.sort_desc = d;
                    self.cfg.save();
                    self.mark_all_dirty();
                }
                Act::SetView(v) => self.set_view(v),
                Act::ToggleHidden => {
                    self.cfg.show_hidden = !self.cfg.show_hidden;
                    self.cfg.save();
                    self.mark_all_dirty();
                }
                Act::TogglePreview => self.toggle_preview(),
                Act::Back => self.go_back(),
                Act::Forward => self.go_forward(),
                Act::Up => self.go_up(),
                Act::Refresh => self.refresh(),
                Act::EditAddress => self.start_address_edit(),
                Act::Cut => self.put_on_clipboard(true),
                Act::Copy => self.put_on_clipboard(false),
                Act::Paste(target) => self.paste(target),
                Act::Delete { permanent } => self.delete(permanent),
                Act::NewFolder => self.create_new(true),
                Act::NewTextFile => self.create_new(false),
                Act::Undo => self.undo(),
                Act::DropOn(p) => self.drop_on(p, mods.command, mods.shift),
                Act::NewTab => self.open_tab(Location::ThisPc),
                Act::CloseTab(i) => self.close_tab(i),
                Act::SwitchTab(i) => self.switch_tab(i),
                Act::JobPause(id, on) => {
                    if let Some(j) = self.engine.jobs.iter().find(|j| j.id == id) {
                        j.paused.store(on, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                Act::JobCancel(id) => {
                    if let Some(j) = self.engine.jobs.iter().find(|j| j.id == id) {
                        j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        j.paused.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                Act::JobDismiss(id) => {
                    if let Some(j) = self.engine.jobs.iter_mut().find(|j| j.id == id) {
                        j.dismissed = true;
                    }
                }
                Act::Answer(id, c, all) => self.engine.answer(id, c, all),
                Act::ConfirmDelete => {
                    if let Some(paths) = self.confirm.take() {
                        self.engine.submit(Kind::Delete, paths, PathBuf::new());
                    }
                }
                Act::CancelConfirm => self.confirm = None,
                Act::OpenSettings => self.open_settings(),
                Act::ShellMenu(paths) => crate::shell::show_menu(crate::shell::MenuRequest::Items(paths), mods.shift),
                Act::BulkRename => self.open_bulk_rename(),
                Act::Compress(paths) => self.compress(paths),
                Act::ToggleDual => self.toggle_dual(),
                Act::ToOtherPane(mv) => {
                    if let Some(dest) = self.other_pane_dir() {
                        let paths = self.t().selected_paths();
                        if !paths.is_empty() {
                            self.engine.submit(if mv { Kind::Move } else { Kind::Copy }, paths, dest);
                        }
                    }
                }
                Act::Extract(archive) => self.extract(archive),
                Act::FocusFilter => self.focus_filter = true,
                Act::Palette => self.palette = Some(crate::palette::Palette::new()),
                Act::OpenLocation(p) => {
                    if let (Some(dir), Some(name)) = (p.parent(), p.file_name()) {
                        let name = name.to_string_lossy().into_owned();
                        self.go(Location::Folder(dir.to_path_buf()));
                        let t = self.tm();
                        t.reselect.insert(name.clone());
                        t.recursor = Some(name);
                    }
                }
                Act::TreeToggle(p) => {
                    if !self.tree_open.remove(&p) {
                        self.tree_open.insert(p);
                    }
                }
                Act::RecycleBin => system::open_in_windows_explorer("shell:RecycleBinFolder"),
                Act::ShellMenuBg(dir) => crate::shell::show_menu(crate::shell::MenuRequest::Background(dir), mods.shift),
            }
        }
        let cfg = &self.cfg;
        for t in &mut self.tabs {
            if t.view_dirty {
                t.rebuild_view(cfg);
            }
        }
    }

    fn mark_all_dirty(&mut self) {
        for t in &mut self.tabs {
            t.view_dirty = true;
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
    // Top bars

    fn tab_bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::top("tabbar")
            .exact_size(36.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin { left: 8, right: 8, top: 5, bottom: 0 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let n = self.tabs.len();
                    let avail = ui.available_width() - 40.0;
                    let w = (avail / n as f32).clamp(90.0, 220.0);
                    for i in 0..n {
                        let active = i == self.active;
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 31.0), Sense::click());
                        let t = hover_t(ui, resp.id, resp.hovered());
                        let p = ui.painter();
                        let shape_rect = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() + 4.0));
                        if active {
                            p.rect_filled(shape_rect, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, BG);
                            p.rect_filled(
                                Rect::from_min_size(pos2(rect.left() + 10.0, rect.top()), vec2(rect.width() - 20.0, 2.0)),
                                CornerRadius::same(1),
                                GOLD,
                            );
                        } else {
                            p.rect_filled(shape_rect.shrink2(vec2(0.0, 2.0)), CornerRadius::same(6), lerp_color(SIDEBAR, HOVER_GOLD, t));
                        }
                        if !active && self.dual && i == self.pane_tabs[1 - self.focus_pane] {
                            // The tab showing in the other pane.
                            p.rect_filled(
                                Rect::from_min_size(pos2(rect.left() + 10.0, rect.top()), vec2(rect.width() - 20.0, 2.0)),
                                CornerRadius::same(1),
                                GOLD_DARK,
                            );
                        }
                        let loc = self.tabs[i].loc.clone();
                        let g = if loc == Location::ThisPc { glyph::PC } else { glyph::FOLDER };
                        p.text(pos2(rect.left() + 16.0, rect.center().y), Align2::CENTER_CENTER, g, icon_font(12.0), GOLD);
                        let tc = if active { TEXT } else { lerp_color(TEXT_DIM, GOLD_LIGHT, t) };
                        let name = elided(p, &loc.short_name(), 13.0, tc, w - 60.0, 1, false);
                        p.galley(pos2(rect.left() + 30.0, rect.center().y - name.size().y / 2.0), name, tc);
                        let cr = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
                        let cresp = ui.interact(cr, resp.id.with("close"), Sense::click());
                        if active || resp.hovered() || cresp.hovered() {
                            let ct = hover_t(ui, cresp.id, cresp.hovered());
                            let p = ui.painter();
                            if ct > 0.0 {
                                p.rect_filled(cr, CornerRadius::same(4), lerp_color(SIDEBAR, PRESSED, ct));
                            }
                            p.text(cr.center(), Align2::CENTER_CENTER, glyph::CLOSE, icon_font(9.0), lerp_color(TEXT_DIM, GOLD_LIGHT, ct));
                        }
                        if cresp.clicked() || resp.middle_clicked() {
                            acts.push(Act::CloseTab(i));
                        } else if resp.clicked() {
                            acts.push(Act::SwitchTab(i));
                        }
                        if let Some(dir) = loc.dir() {
                            self.drop_target(ui, &resp, rect, dir, acts);
                        }
                    }
                    if icon_btn(ui, glyph::ADD, "New tab (Ctrl+T)", true).clicked() {
                        acts.push(Act::NewTab);
                    }
                });
            });
    }

    fn toolbar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::top("toolbar")
            .exact_size(46.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(8, 6)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if icon_btn(ui, glyph::BACK, "Back (Alt+Left)", !self.t().back.is_empty()).clicked() {
                        acts.push(Act::Back);
                    }
                    if icon_btn(ui, glyph::FORWARD, "Forward (Alt+Right)", !self.t().fwd.is_empty()).clicked() {
                        acts.push(Act::Forward);
                    }
                    let is_folder = self.t().loc.dir().is_some();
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
            ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, GOLD), StrokeKind::Inside);

            // Suggestions: arrows pick, Tab completes (keys taken before the
            // text box sees them).
            let has_focus = ui.ctx().memory(|m| m.has_focus(id));
            let mut complete: Option<String> = None;
            if has_focus && !self.addr_suggest.is_empty() {
                let n = self.addr_suggest.len();
                let (down, up, tab) = ui.input_mut(|i| {
                    (
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                        i.consume_key(egui::Modifiers::NONE, Key::Tab),
                    )
                });
                if down {
                    self.addr_sel = Some(self.addr_sel.map_or(0, |s| (s + 1) % n));
                }
                if up {
                    self.addr_sel = Some(self.addr_sel.map_or(n - 1, |s| (s + n - 1) % n));
                }
                if tab {
                    complete = Some(self.addr_suggest[self.addr_sel.unwrap_or(0)].clone());
                }
            }
            if let Some(full) = complete.take() {
                self.addr_text = full;
                self.addr_sel = None;
                set_cursor_end(ui.ctx(), id, &self.addr_text);
            }

            let edit = TextEdit::singleline(&mut self.addr_text)
                .id(id)
                .frame(egui::Frame::NONE)
                .lock_focus(true)
                .align(Align2::LEFT_CENTER)
                .desired_width(w - 20.0);
            let resp = ui.put(rect.shrink2(vec2(10.0, 4.0)), edit);
            if resp.changed() {
                self.addr_sel = None;
            }
            self.update_addr_suggestions();
            if has_focus && !self.addr_suggest.is_empty() {
                let ctx = ui.ctx().clone();
                let mut picked = None;
                egui::Area::new(Id::unique("lwk_addr_suggest"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(rect.left_bottom() + vec2(0.0, 4.0))
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(SURFACE)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(4))
                            .show(ui, |ui| {
                                ui.set_width(w - 8.0);
                                for (i, s) in self.addr_suggest.iter().enumerate() {
                                    let (r, resp) = ui.allocate_exact_size(vec2(w - 8.0, 26.0), Sense::click());
                                    let t = hover_t(ui, resp.id, resp.hovered());
                                    if self.addr_sel == Some(i) {
                                        paint_selected(ui.painter(), r, t, 5, true);
                                    } else {
                                        paint_hover(ui.painter(), r, t, 5, false);
                                    }
                                    ui.painter().text(pos2(r.left() + 16.0, r.center().y), Align2::CENTER_CENTER, glyph::FOLDER, icon_font(12.0), GOLD);
                                    let g = elided(ui.painter(), s, 13.0, TEXT, w - 50.0, 1, false);
                                    ui.painter().galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, TEXT);
                                    if resp.clicked() {
                                        picked = Some(s.clone());
                                    }
                                }
                            });
                    });
                if let Some(p) = picked {
                    acts.push(Act::Go(Location::Folder(PathBuf::from(p))));
                    self.addr_editing = false;
                    return;
                }
            }

            if self.addr_focus {
                resp.request_focus();
                select_all_text(ui.ctx(), id, &self.addr_text);
                self.addr_focus = false;
            } else if resp.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(sel) = self.addr_sel.take().and_then(|s| self.addr_suggest.get(s).cloned()) {
                        self.addr_text = sel;
                    }
                    if let Some(a) = self.submit_address() {
                        acts.push(a);
                    } else {
                        self.addr_focus = true;
                    }
                } else {
                    self.addr_editing = false;
                    self.addr_text = self.t().loc.text();
                }
            }
            return;
        }

        let (rect, bg) = ui.allocate_exact_size(vec2(w, h), Sense::click());
        let bt = hover_t(ui, bg.id, bg.hovered());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(6), SURFACE);
        painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, lerp_color(BORDER, GOLD_DARK, bt)), StrokeKind::Inside);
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
        let lead_glyph = match self.t().loc {
            Location::ThisPc => glyph::PC,
            Location::Search { .. } => glyph::SEARCH,
            Location::Folder(_) => glyph::FOLDER,
        };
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
            let t = hover_t(ui, resp.id, resp.hovered());
            paint_hover(&painter, r, t, 4, resp.is_pointer_button_down_on());
            let color = if i == last { lerp_color(TEXT, GOLD_LIGHT, t) } else { lerp_color(TEXT_DIM, GOLD_LIGHT, t) };
            painter.text(pos2(r.left() + pad, cy), Align2::LEFT_CENTER, label, font.clone(), color);
            if let Location::Folder(dir) = &loc {
                self.drop_target(ui, &resp, r, dir, acts);
            }
            if resp.middle_clicked() {
                acts.push(Act::GoNewTab(loc));
            } else if resp.clicked() {
                acts.push(Act::Go(loc));
            }
            x += widths[i];
        }
    }

    /// Keeps the folder suggestions for the typed path up to date. The folder
    /// is listed on a worker thread; results show up a moment later.
    fn update_addr_suggestions(&mut self) {
        while let Ok((dir, names)) = self.addr_list_rx.try_recv() {
            self.addr_listing = None;
            self.addr_list = Some((dir, names));
        }
        let text = self.addr_text.trim().trim_matches('"').to_owned();
        let Some(cut) = text.rfind(['\\', '/']) else {
            self.addr_suggest.clear();
            return;
        };
        let (dir, partial) = (PathBuf::from(&text[..=cut]), text[cut + 1..].to_lowercase());
        let have = self.addr_list.as_ref().is_some_and(|(d, _)| *d == dir);
        if !have && self.addr_listing.as_ref() != Some(&dir) {
            self.addr_listing = Some(dir.clone());
            let tx = self.addr_list_tx.clone();
            let ctx = self.ctx.clone();
            let dir = dir.clone();
            std::thread::spawn(move || {
                let mut names: Vec<String> = std::fs::read_dir(&dir)
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                names.sort_by_key(|n| n.to_lowercase());
                let _ = tx.send((dir, names));
                ctx.request_repaint();
            });
        }
        self.addr_suggest = match &self.addr_list {
            Some((d, names)) if *d == dir => names
                .iter()
                .filter(|n| n.to_lowercase().starts_with(&partial))
                .filter(|n| !n.eq_ignore_ascii_case(&partial) || partial.is_empty())
                .take(8)
                .map(|n| format!("{}{}\\", &text[..=cut], n))
                .collect(),
            _ => Vec::new(),
        };
        if self.addr_sel.is_some_and(|s| s >= self.addr_suggest.len()) {
            self.addr_sel = None;
        }
    }

    fn crumbs(&self) -> Vec<(String, Location)> {
        let mut out = vec![("This PC".to_owned(), Location::ThisPc)];
        let loc = &self.t().loc;
        let Some(path) = loc.base() else { return out };
        if loc.is_search() {
            out.extend(self.path_crumbs(path));
            out.push((loc.short_name(), loc.clone()));
            return out;
        }
        out.extend(self.path_crumbs(path));
        out
    }

    fn path_crumbs(&self, path: &Path) -> Vec<(String, Location)> {
        let mut out = Vec::new();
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
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        let t = hover_t(ui, resp.id, resp.hovered() || focused);
        ui.painter().rect_filled(rect, CornerRadius::same(6), SURFACE);
        let border = if focused { GOLD } else { lerp_color(BORDER, GOLD_DARK, t) };
        ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), StrokeKind::Inside);
        ui.painter().text(
            pos2(rect.left() + 15.0, rect.center().y),
            Align2::CENTER_CENTER,
            glyph::SEARCH,
            icon_font(13.0),
            if focused { GOLD } else { lerp_color(TEXT_DIM, GOLD, t) },
        );
        let edit = TextEdit::singleline(&mut self.tabs[self.active].filter)
            .id(id)
            .frame(egui::Frame::NONE)
            .hint_text("Filter, Enter searches subfolders")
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
            .exact_size(42.0)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(10, 5)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let in_folder = self.t().loc.dir().is_some();
                    let has_sel = self.t().selected_indices().next().is_some();
                    let new = cmd_btn(ui, glyph::ADD, "New", false, in_folder);
                    egui::Popup::menu(&new).show(|ui| {
                        if menu_item(ui, glyph::FOLDER, "Folder", "Ctrl+Shift+N") {
                            acts.push(Act::NewFolder);
                            ui.close();
                        }
                        if menu_item(ui, glyph::DOCUMENT, "Text document", "") {
                            acts.push(Act::NewTextFile);
                            ui.close();
                        }
                    });
                    vsep(ui);
                    if cmd_btn(ui, glyph::CUT, "", false, has_sel).on_hover_text("Cut (Ctrl+X)").clicked() {
                        acts.push(Act::Cut);
                    }
                    if cmd_btn(ui, glyph::COPY, "", false, has_sel).on_hover_text("Copy (Ctrl+C)").clicked() {
                        acts.push(Act::Copy);
                    }
                    if cmd_btn(ui, glyph::PASTE, "", false, in_folder).on_hover_text("Paste (Ctrl+V)").clicked() {
                        acts.push(Act::Paste(None));
                    }
                    if cmd_btn(ui, glyph::RENAME, "", false, has_sel).on_hover_text("Rename (F2)").clicked() {
                        if let Some(c) = self.t().cursor {
                            acts.push(Act::StartRename(c));
                        }
                    }
                    if cmd_btn(ui, glyph::DELETE, "", false, has_sel)
                        .on_hover_text("Delete (Del)\nShift+Del deletes permanently")
                        .clicked()
                    {
                        acts.push(Act::Delete { permanent: ui.input(|i| i.modifiers.shift) });
                    }
                    vsep(ui);
                    let sort = cmd_btn(ui, glyph::SORT, "Sort", false, true);
                    egui::Popup::menu(&sort).show(|ui| {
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
                    let view = cmd_btn(ui, glyph::VIEW, "View", false, true);
                    egui::Popup::menu(&view).show(|ui| {
                        for v in ViewMode::ALL {
                            if check_item(ui, self.view() == v, v.label()) {
                                acts.push(Act::SetView(v));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if check_item(ui, self.cfg.show_hidden, "Hidden items") {
                            acts.push(Act::ToggleHidden);
                            ui.close();
                        }
                        if check_item(ui, self.cfg.show_preview, "Preview pane") {
                            acts.push(Act::TogglePreview);
                            ui.close();
                        }
                        if check_item(ui, self.dual, "Dual pane   F3") {
                            acts.push(Act::ToggleDual);
                            ui.close();
                        }
                    });
                    let more = cmd_btn(ui, glyph::MORE, "", false, true).on_hover_text("More");
                    egui::Popup::menu(&more).show(|ui| {
                        if menu_item(ui, glyph::SEARCH, "Command palette", "Ctrl+Shift+P") {
                            acts.push(Act::Palette);
                            ui.close();
                        }
                        ui.separator();
                        if menu_item(ui, glyph::SELECT_ALL, "Select all", "Ctrl+A") {
                            acts.push(Act::SelectAll);
                            ui.close();
                        }
                        if menu_item(ui, glyph::INVERT, "Invert selection", "Ctrl+I") {
                            acts.push(Act::InvertSel);
                            ui.close();
                        }
                        if menu_item(ui, glyph::CLEAR, "Select none", "Esc") {
                            acts.push(Act::ClearSel);
                            ui.close();
                        }
                        ui.separator();
                        if menu_item_enabled(ui, glyph::UNDO, "Undo", "Ctrl+Z", !self.undo.is_empty()) {
                            acts.push(Act::Undo);
                            ui.close();
                        }
                        if let Some(dir) = self.current_dir() {
                            ui.separator();
                            if menu_item(ui, glyph::NEW_WINDOW, "Open new window", "Ctrl+N") {
                                acts.push(Act::NewWindow(dir.clone()));
                                ui.close();
                            }
                            if menu_item(ui, glyph::EXPLORER, "Open in Windows Explorer", "") {
                                acts.push(Act::OpenPath(dir.clone(), Some("explore")));
                                ui.close();
                            }
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if cmd_btn(ui, glyph::SETTINGS, "", false, true).on_hover_text("Settings").clicked() {
                            acts.push(Act::OpenSettings);
                        }
                        vsep(ui);
                        if cmd_btn(ui, glyph::PREVIEW, "", self.cfg.show_preview, true).on_hover_text("Preview pane (Alt+P)").clicked() {
                            acts.push(Act::TogglePreview);
                        }
                        if cmd_btn(ui, glyph::HIDDEN, "", self.cfg.show_hidden, true).on_hover_text("Show hidden items").clicked() {
                            acts.push(Act::ToggleHidden);
                        }
                        if let Some(dir) = self.current_dir() {
                            if cmd_btn(ui, glyph::TERMINAL, "", false, true).on_hover_text("Open a terminal here").clicked() {
                                acts.push(Act::Terminal(dir.clone()));
                            }
                            let pinned = self.cfg.pinned.contains(&dir);
                            let (g, tip) = if pinned { (glyph::UNPIN, "Unpin from sidebar") } else { (glyph::PIN, "Pin to sidebar") };
                            if cmd_btn(ui, g, "", pinned, true).on_hover_text(tip).clicked() {
                                acts.push(if pinned { Act::Unpin(dir) } else { Act::Pin(dir) });
                            }
                        }
                    });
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
                    let t = self.t();
                    match &t.loc {
                        Location::ThisPc => {
                            ui.label(dim(format!("{} drives", self.drives.len())));
                        }
                        Location::Folder(_) | Location::Search { .. } => {
                            let n = t.view.len();
                            let search = t.loc.is_search();
                            let total = t.entries.iter().filter(|e| self.cfg.show_hidden || !e.hidden()).count();
                            if search {
                                ui.label(dim(format!("{n} found")));
                            } else if t.filter.is_empty() {
                                ui.label(dim(format!("{n} items")));
                            } else {
                                ui.label(dim(format!("{n} of {total} items")));
                            }
                            let (count, bytes) =
                                t.selected_indices().fold((0usize, 0u64), |(c, b), i| (c + 1, b + t.entries[i].size));
                            if count > 0 {
                                ui.label(egui::RichText::new(format!("{count} selected")).color(GOLD).size(12.5));
                                if bytes > 0 {
                                    ui.label(dim(fsx::format_size(bytes)));
                                }
                            }
                            if t.loading && !t.soft {
                                let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                spinner(ui, r.center(), 6.0);
                                let what = if search { "Searching..." } else { "Loading..." };
                                ui.label(egui::RichText::new(format!("{what} {}", t.entries.len())).color(GOLD).size(12.5));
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
                            (ViewMode::LargeIcons, glyph::LARGE_ICONS, "Large icons (Ctrl+Shift+2)"),
                            (ViewMode::Details, glyph::DETAILS, "Details (Ctrl+Shift+6)"),
                        ] {
                            let on = self.view() == v;
                            let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
                            let ht = hover_t(ui, resp.id, resp.hovered());
                            let p = ui.painter();
                            if on {
                                paint_selected(p, rect, ht, 4, false);
                            } else {
                                paint_hover(p, rect, ht, 4, resp.is_pointer_button_down_on());
                            }
                            let gc = if on { GOLD } else { lerp_color(TEXT_DIM, GOLD_LIGHT, ht) };
                            p.text(rect.center(), Align2::CENTER_CENTER, g, icon_font(12.0), gc);
                            if resp.on_hover_text(tip).clicked() {
                                acts.push(Act::SetView(v));
                            }
                        }
                        ui.add_space(10.0);
                        if let Some(free) = self.free_space_text() {
                            ui.label(dim(free));
                            ui.add_space(14.0);
                        }
                        if let Some(ms) = self.t().load_ms {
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
                    let cur = self.t().loc.clone();
                    if self.side_item(ui, glyph::PC, "This PC", cur == Location::ThisPc, None, acts).clicked() {
                        acts.push(Act::Go(Location::ThisPc));
                    }
                    if self
                        .side_item(ui, glyph::DELETE, "Recycle Bin", false, None, acts)
                        .on_hover_text("Opens in Windows Explorer")
                        .clicked()
                    {
                        acts.push(Act::RecycleBin);
                    }

                    section_label(ui, "QUICK ACCESS");
                    for k in self.known.clone() {
                        let loc = Location::Folder(k.path.clone());
                        let resp = self.side_item(ui, k.glyph, k.name, cur == loc, Some(&k.path), acts);
                        side_nav(&resp, loc, acts);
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
                    for p in self.cfg.pinned.clone() {
                        let loc = Location::Folder(p.clone());
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                        let resp = self.side_item(ui, glyph::PIN, &name, cur == loc, Some(&p), acts).on_hover_text(p.display().to_string());
                        side_nav(&resp, loc, acts);
                        resp.context_menu(|ui| folder_menu(ui, &p, true, acts));
                    }

                    section_label(ui, "DRIVES");
                    for d in self.drives.clone() {
                        let loc = Location::Folder(d.root.clone());
                        let resp = self.side_drive(ui, &d, cur == loc, acts);
                        // Expand arrow on the right of the drive row.
                        let open = self.tree_open.contains(&d.root);
                        let ar = Rect::from_center_size(pos2(resp.rect.right() - 14.0, resp.rect.top() + 15.0), vec2(22.0, 22.0));
                        let aresp = ui.interact(ar, resp.id.with("expand"), Sense::click());
                        let at = hover_t(ui, aresp.id, aresp.hovered());
                        paint_hover(ui.painter(), ar, at, 4, aresp.is_pointer_button_down_on());
                        let g = if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON };
                        ui.painter().text(ar.center(), Align2::CENTER_CENTER, g, icon_font(9.0), lerp_color(TEXT_DIM, GOLD_LIGHT, at));
                        if aresp.clicked() {
                            acts.push(Act::TreeToggle(d.root.clone()));
                        } else {
                            side_nav(&resp, loc, acts);
                        }
                        let pinned = self.cfg.pinned.contains(&d.root);
                        resp.context_menu(|ui| folder_menu(ui, &d.root, pinned, acts));
                        if open {
                            self.tree_rows(ui, &d.root, 1, &cur, acts);
                        }
                    }
                });
            });
        self.load_tree_requests();
    }

    /// Subfolders of `dir` in the sidebar tree, recursively for open ones.
    fn tree_rows(&self, ui: &mut Ui, dir: &Path, depth: usize, cur: &Location, acts: &mut Vec<Act>) {
        let Some(children) = self.tree_children.get(dir) else {
            self.tree_wanted.borrow_mut().push(dir.to_path_buf());
            return;
        };
        let Some(children) = children else {
            ui.horizontal(|ui| {
                ui.add_space(20.0 + depth as f32 * 14.0);
                ui.label(egui::RichText::new("Loading...").size(11.5).color(TEXT_DIM));
            });
            return;
        };
        let w = ui.available_width();
        for child in children.iter().take(400) {
            let indent = 8.0 + depth as f32 * 14.0;
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
            let target = self.drop_target(ui, &resp, rect, child, acts);
            let active = cur.dir() == Some(child);
            let t = hover_t(ui, resp.id, resp.hovered() || target);
            let p = ui.painter();
            if active {
                paint_selected(p, rect, t, 5, false);
                if self.tree_scroll.replace(false) {
                    ui.scroll_to_rect(rect, Some(Align::Center));
                }
            } else {
                paint_hover(p, rect, t, 5, resp.is_pointer_button_down_on());
            }
            let open = self.tree_open.contains(child);
            let ar = Rect::from_center_size(pos2(rect.left() + indent + 6.0, rect.center().y), vec2(18.0, 20.0));
            let aresp = ui.interact(ar, resp.id.with("expand"), Sense::click());
            let g = if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON };
            let ac = if aresp.hovered() { GOLD_LIGHT } else { TEXT_DIM };
            ui.painter().text(ar.center(), Align2::CENTER_CENTER, g, icon_font(8.0), ac);
            icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.left() + indent + 24.0, rect.center().y), vec2(15.0, 15.0)), true, "");
            let name = child.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let tc = if active { GOLD_LIGHT } else { lerp_color(TEXT, GOLD_LIGHT, t) };
            let lg = elided(ui.painter(), &name, 13.0, tc, w - indent - 42.0, 1, false);
            ui.painter().galley(pos2(rect.left() + indent + 36.0, rect.center().y - lg.size().y / 2.0), lg, tc);
            if aresp.clicked() {
                acts.push(Act::TreeToggle(child.clone()));
            } else {
                side_nav(&resp, Location::Folder(child.clone()), acts);
            }
            let pinned = self.cfg.pinned.contains(child);
            resp.on_hover_text(child.display().to_string()).context_menu(|ui| folder_menu(ui, child, pinned, acts));
            if open {
                self.tree_rows(ui, child, depth + 1, cur, acts);
            }
        }
        if children.len() > 400 {
            ui.horizontal(|ui| {
                ui.add_space(20.0 + depth as f32 * 14.0);
                ui.label(egui::RichText::new(format!("and {} more", children.len() - 400)).size(11.5).color(TEXT_DIM));
            });
        }
    }

    /// Lists the folders the tree asked for, on worker threads.
    fn load_tree_requests(&mut self) {
        let wanted = std::mem::take(&mut *self.tree_wanted.borrow_mut());
        for dir in wanted {
            if self.tree_children.contains_key(&dir) {
                continue;
            }
            self.tree_children.insert(dir.clone(), None);
            let tx = self.tree_tx.clone();
            let ctx = self.ctx.clone();
            let show_hidden = self.cfg.show_hidden;
            std::thread::spawn(move || {
                use std::os::windows::fs::MetadataExt;
                let mut dirs: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map(|rd| {
                        rd.flatten()
                            .filter_map(|e| {
                                let m = e.metadata().ok()?;
                                let hidden = m.file_attributes() & 0x6 != 0;
                                (m.is_dir() && (show_hidden || !hidden)).then(|| e.path())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                dirs.sort_by(|a, b| {
                    let (x, y) = (a.to_string_lossy().to_lowercase(), b.to_string_lossy().to_lowercase());
                    fsx::natural_cmp(&x, &y)
                });
                let _ = tx.send((dir, dirs));
                ctx.request_repaint();
            });
        }
    }

    /// Opens the tree along the path to the current folder, like Explorer.
    fn reveal_in_tree(&mut self) {
        if let Some(dir) = self.t().loc.dir().cloned() {
            for a in dir.ancestors().skip(1) {
                self.tree_open.insert(a.to_path_buf());
            }
        }
    }

    fn side_item(&self, ui: &mut Ui, g: &str, label: &str, active: bool, drop: Option<&PathBuf>, acts: &mut Vec<Act>) -> egui::Response {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
        let target = drop.is_some_and(|d| self.drop_target(ui, &resp, rect, d, acts));
        let t = hover_t(ui, resp.id, resp.hovered() || target);
        let p = ui.painter();
        if active {
            paint_selected(p, rect, t, 6, true);
        } else {
            paint_hover(p, rect, t, 6, resp.is_pointer_button_down_on());
        }
        let gc = if active { GOLD } else { lerp_color(TEXT_DIM, GOLD, t) };
        p.text(pos2(rect.left() + 20.0, rect.center().y), Align2::CENTER_CENTER, g, icon_font(14.0), gc);
        let tc = if active { GOLD_LIGHT } else { lerp_color(TEXT, GOLD_LIGHT, t) };
        let lg = elided(p, label, 13.5, tc, w - 46.0, 1, false);
        p.galley(pos2(rect.left() + 38.0, rect.center().y - lg.size().y / 2.0), lg, tc);
        resp
    }

    fn side_drive(&self, ui: &mut Ui, d: &Drive, active: bool, acts: &mut Vec<Act>) -> egui::Response {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click());
        let target = self.drop_target(ui, &resp, rect, &d.root, acts);
        let t = hover_t(ui, resp.id, resp.hovered() || target);
        let p = ui.painter();
        if active {
            paint_selected(p, rect, t, 6, true);
        } else {
            paint_hover(p, rect, t, 6, resp.is_pointer_button_down_on());
        }
        let gc = if active { GOLD } else { lerp_color(TEXT_DIM, GOLD, t) };
        p.text(pos2(rect.left() + 20.0, rect.top() + 15.0), Align2::CENTER_CENTER, crate::views::drive_glyph(d.kind), icon_font(14.0), gc);
        let tc = if active { GOLD_LIGHT } else { lerp_color(TEXT, GOLD_LIGHT, t) };
        let lg = elided(p, &d.display(), 13.5, tc, w - 46.0, 1, false);
        p.galley(pos2(rect.left() + 38.0, rect.top() + 15.0 - lg.size().y / 2.0), lg, tc);
        let bar = Rect::from_min_size(pos2(rect.left() + 38.0, rect.top() + 29.0), vec2(w - 50.0, 4.0));
        crate::views::usage_bar(p, bar, d);
        let tip = format!("{} free of {}", fsx::format_size(d.free), fsx::format_size(d.total));
        resp.on_hover_text(tip)
    }

    /// Marks `resp` as a place where dragged items can be dropped. Returns true
    /// while something is being dragged over it.
    pub fn drop_target(&self, ui: &Ui, resp: &egui::Response, rect: Rect, dir: &Path, acts: &mut Vec<Act>) -> bool {
        let Some(drag) = &self.drag else { return false };
        if !resp.contains_pointer() || drag.paths.iter().any(|p| p == dir) {
            return false;
        }
        let p = ui.painter();
        p.rect_stroke(rect.shrink(1.0), CornerRadius::same(6), Stroke::new(1.5, GOLD), StrokeKind::Inside);
        if ui.input(|i| i.pointer.primary_released()) {
            acts.push(Act::DropOn(dir.to_path_buf()));
        }
        true
    }

    // -----------------------------------------------------------------------
    // Overlays

    fn ops_panel(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.engine.jobs.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Area::new(Id::unique("lwk_ops"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-14.0, -40.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: egui::Color32::from_black_alpha(160) })
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(360.0);
                        for (i, j) in self.engine.jobs.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }
                            job_card(ui, j, acts);
                        }
                    });
            });
    }

    fn conflict_dialog(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let ask = self.engine.jobs.iter().find_map(|j| j.progress.lock().unwrap().ask.clone().map(|a| (j.id, a)));
        let Some((id, ask)) = ask else { return };
        let ctx = ui.ctx().clone();
        let all_id = Id::unique("lwk_conflict_all");
        let mut all = ctx.data(|d| d.get_temp::<bool>(all_id).unwrap_or(false));
        modal(&ctx, "lwk_conflict", |ui| {
            ui.label(egui::RichText::new("This item already exists").size(17.0).color(TEXT));
            ui.add_space(6.0);
            let folder = ask.dest_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.label(egui::RichText::new(format!("\"{}\" is already in {}", ask.name, folder)).color(TEXT_DIM));
            ui.add_space(10.0);
            egui::Grid::new("lwk_conflict_grid").num_columns(3).spacing([16.0, 6.0]).show(ui, |ui| {
                ui.label("");
                ui.label(egui::RichText::new("Size").color(TEXT_DIM).size(12.0));
                ui.label(egui::RichText::new("Modified").color(TEXT_DIM).size(12.0));
                ui.end_row();
                let newer = |a: u64, b: u64| if a > b { "  (newer)" } else { "" };
                ui.label(egui::RichText::new("Incoming").color(GOLD));
                ui.label(fsx::format_size(ask.src_size));
                ui.label(format!("{}{}", fsx::format_time(ask.src_time), newer(ask.src_time, ask.dst_time)));
                ui.end_row();
                ui.label(egui::RichText::new("Existing").color(TEXT));
                ui.label(fsx::format_size(ask.dst_size));
                ui.label(format!("{}{}", fsx::format_time(ask.dst_time), newer(ask.dst_time, ask.src_time)));
                ui.end_row();
            });
            ui.add_space(10.0);
            check_row(ui, &mut all, "Do this for all remaining conflicts");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if dialog_btn(ui, "Replace", true).clicked() {
                    acts.push(Act::Answer(id, Choice::Replace, all));
                }
                if dialog_btn(ui, "Keep both", false).clicked() {
                    acts.push(Act::Answer(id, Choice::KeepBoth, all));
                }
                if dialog_btn(ui, "Skip", false).clicked() {
                    acts.push(Act::Answer(id, Choice::Skip, all));
                }
                if dialog_btn(ui, "Cancel", false).clicked() {
                    acts.push(Act::JobCancel(id));
                }
            });
        });
        ctx.data_mut(|d| d.insert_temp(all_id, all));
    }

    fn confirm_dialog(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some(paths) = &self.confirm else { return };
        let ctx = ui.ctx().clone();
        let n = paths.len();
        let what = if n == 1 {
            format!("\"{}\"", paths[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
        } else {
            format!("These {n} items")
        };
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        modal(&ctx, "lwk_confirm", |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(glyph::WARNING).font(icon_font(20.0)).color(DANGER));
                ui.label(egui::RichText::new("Delete permanently?").size(17.0).color(TEXT));
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "{what} will be deleted for good. They won't go to the Recycle Bin and this can't be undone."
                ))
                .color(TEXT_DIM),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if dialog_btn(ui, "Delete", true).clicked() || enter {
                    acts.push(Act::ConfirmDelete);
                }
                if dialog_btn(ui, "Cancel", false).clicked() || esc {
                    acts.push(Act::CancelConfirm);
                }
            });
        });
    }

    fn quit_dialog(&mut self, ui: &mut Ui) {
        if !self.quit_confirm {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut quit = false;
        let mut stay = false;
        modal(&ctx, "lwk_quit", |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(glyph::WARNING).font(icon_font(20.0)).color(GOLD));
                ui.label(egui::RichText::new("Files are still being copied").size(17.0).color(TEXT));
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("If you close LwkExplorer now, the copy stops and the last file may be incomplete.")
                    .color(TEXT_DIM),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                stay = dialog_btn(ui, "Keep copying", true).clicked();
                quit = dialog_btn(ui, "Close anyway", false).clicked();
            });
        });
        if stay {
            self.quit_confirm = false;
        } else if quit {
            self.quit_confirm = false;
            crate::log::write("quit with copies running (Close anyway)");
            self.quit();
        }
    }

    fn settings_dialog(&mut self, ui: &mut Ui) {
        let Some(view) = &self.settings else { return };
        let (is_default, startup) = (view.is_default, view.startup);
        let message = view.message.clone();
        let ctx = ui.ctx().clone();
        let mut close = ui.input(|i| i.key_pressed(Key::Escape));
        let mut make_default = false;
        let mut restore = false;
        let mut keep_running = self.cfg.keep_running;
        let mut start_with_windows = startup;
        let mut show_hidden = self.cfg.show_hidden;
        let mut show_preview = self.cfg.show_preview;
        let mut thumbnails = self.cfg.thumbnails;
        let mut smart_views = self.cfg.smart_views;
        let mut restore_tabs = self.cfg.restore_tabs;
        modal(&ctx, "lwk_settings", |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(glyph::SETTINGS).font(icon_font(18.0)).color(GOLD));
                ui.label(egui::RichText::new("Settings").size(18.0).color(TEXT));
            });
            ui.add_space(12.0);

            ui.label(egui::RichText::new("DEFAULT FILE MANAGER").size(11.0).strong().color(TEXT_DIM));
            ui.add_space(4.0);
            let (g, text, color) = if is_default {
                (glyph::CHECK, "LwkExplorer opens your folders, drives and Win+E.", GOLD_LIGHT)
            } else {
                (glyph::EXPLORER, "Windows Explorer opens your folders right now.", TEXT)
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(g).font(icon_font(13.0)).color(GOLD));
                ui.label(egui::RichText::new(text).color(color));
            });
            ui.add_space(6.0);
            if is_default {
                restore = dialog_btn(ui, "Restore Windows Explorer", false).clicked();
            } else {
                make_default = dialog_btn(ui, "Make LwkExplorer the default", true).clicked();
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Win+E, This PC and folders opened from the desktop or other apps will open here. \
                         Anything LwkExplorer can't show, like Control Panel, still opens in Windows Explorer. \
                         You can switch back here at any time.",
                    )
                    .size(12.0)
                    .color(TEXT_DIM),
                );
            }
            if let Some((msg, ok)) = &message {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(msg).size(12.5).color(if *ok { GOLD_LIGHT } else { DANGER }));
            }

            ui.add_space(14.0);
            ui.label(egui::RichText::new("SPEED").size(11.0).strong().color(TEXT_DIM));
            ui.add_space(2.0);
            check_row(ui, &mut keep_running, "Keep running in the tray so it opens instantly");
            check_row(ui, &mut start_with_windows, "Start with Windows (hidden in the tray)");
            check_row(ui, &mut restore_tabs, "Reopen the folders from last time");

            ui.add_space(14.0);
            ui.label(egui::RichText::new("VIEW").size(11.0).strong().color(TEXT_DIM));
            ui.add_space(2.0);
            check_row(ui, &mut show_hidden, "Show hidden files");
            check_row(ui, &mut show_preview, "Show the preview pane");
            check_row(ui, &mut thumbnails, "Show thumbnails for photos, videos and PDFs");
            check_row(ui, &mut smart_views, "Open photo and video folders in large icons");

            ui.add_space(16.0);
            ui.horizontal(|ui| {
                close |= dialog_btn(ui, "Done", true).clicked();
                ui.label(
                    egui::RichText::new(format!("LwkExplorer {}", env!("CARGO_PKG_VERSION"))).size(11.5).color(TEXT_DIM),
                );
            });
        });

        if make_default {
            let msg = match system::make_default() {
                Ok(exe) => (format!("Done. Folders now open with {}", exe.display()), true),
                Err(e) => (e, false),
            };
            self.settings = Some(SettingsView { is_default: system::is_default(), startup, message: Some(msg) });
        }
        if restore {
            system::restore_explorer();
            let msg = ("Windows Explorer is back as the default.".to_owned(), true);
            self.settings = Some(SettingsView { is_default: system::is_default(), startup, message: Some(msg) });
        }
        if start_with_windows != startup {
            let res = system::set_start_with_windows(start_with_windows);
            if let Some(v) = &mut self.settings {
                v.startup = system::starts_with_windows();
                if let Err(e) = res {
                    v.message = Some((e, false));
                }
            }
        }
        if keep_running != self.cfg.keep_running
            || show_hidden != self.cfg.show_hidden
            || show_preview != self.cfg.show_preview
            || thumbnails != self.cfg.thumbnails
            || restore_tabs != self.cfg.restore_tabs
            || smart_views != self.cfg.smart_views
        {
            if show_hidden != self.cfg.show_hidden {
                self.mark_all_dirty();
            }
            self.cfg.keep_running = keep_running;
            self.cfg.show_hidden = show_hidden;
            self.cfg.show_preview = show_preview;
            self.cfg.thumbnails = thumbnails;
            self.cfg.restore_tabs = restore_tabs;
            self.cfg.smart_views = smart_views;
            self.cfg.save();
            self.update_tray();
        }
        if close {
            self.settings = None;
        }
    }

    fn open_bulk_rename(&mut self) {
        let t = self.t();
        let items: Vec<crate::bulk::Item> = t
            .selected_indices()
            .filter_map(|i| {
                let path = t.path_of(i)?;
                Some(crate::bulk::Item {
                    dir: path.parent()?.to_path_buf(),
                    name: t.entries[i].name.clone(),
                    is_dir: t.entries[i].is_dir,
                })
            })
            .collect();
        if items.len() > 1 {
            self.bulk = Some(crate::bulk::BulkRename::new(items));
        }
    }

    fn bulk_dialog(&mut self, ui: &mut Ui) {
        let Some(b) = self.bulk.as_mut() else { return };
        let ctx = ui.ctx().clone();
        let mut apply = false;
        let mut cancel = ui.input(|i| i.key_pressed(Key::Escape));
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        modal(&ctx, "lwk_bulk", |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(glyph::RENAME).font(icon_font(18.0)).color(GOLD));
                ui.label(egui::RichText::new(format!("Rename {} items", b.items.len())).size(18.0).color(TEXT));
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let mut replace = b.mode == crate::bulk::Mode::Replace;
                if check_row(ui, &mut replace, "Find and replace").clicked() {
                    b.mode = crate::bulk::Mode::Replace;
                    b.focus = true;
                }
                let mut number = b.mode == crate::bulk::Mode::Number;
                if check_row(ui, &mut number, "Number them").clicked() {
                    b.mode = crate::bulk::Mode::Number;
                    b.focus = true;
                }
            });
            ui.add_space(8.0);
            let field = |ui: &mut Ui, label: &str, text: &mut String, focus: bool| {
                ui.horizontal(|ui| {
                    ui.add_sized([90.0, 24.0], egui::Label::new(egui::RichText::new(label).color(TEXT_DIM)));
                    let r = ui.add(TextEdit::singleline(text).desired_width(330.0));
                    if focus {
                        r.request_focus();
                    }
                });
            };
            match b.mode {
                crate::bulk::Mode::Replace => {
                    field(ui, "Find", &mut b.find, b.focus);
                    field(ui, "Replace with", &mut b.replace, false);
                }
                crate::bulk::Mode::Number => {
                    field(ui, "Name", &mut b.pattern, b.focus);
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 24.0], egui::Label::new(egui::RichText::new("Start at").color(TEXT_DIM)));
                        ui.add(egui::DragValue::new(&mut b.start).range(0..=999_999));
                    });
                    ui.label(egui::RichText::new("# marks where the number goes: \"Trip ###\" gives Trip 001, Trip 002...").size(11.5).color(TEXT_DIM));
                }
            }
            b.focus = false;
            ui.add_space(10.0);
            ui.label(egui::RichText::new("PREVIEW").size(11.0).strong().color(TEXT_DIM));
            let names = b.new_names();
            egui::Frame::new().fill(BG).corner_radius(6).inner_margin(8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (it, new) in b.items.iter().zip(&names).take(8) {
                    ui.horizontal(|ui| {
                        let changed = *new != it.name;
                        ui.label(egui::RichText::new(&it.name).size(12.5).color(TEXT_DIM));
                        ui.label(egui::RichText::new(glyph::CHEVRON).font(icon_font(8.0)).color(TEXT_DIM));
                        ui.label(egui::RichText::new(new).size(12.5).color(if changed { GOLD_LIGHT } else { TEXT_DIM }));
                    });
                }
                if b.items.len() > 8 {
                    ui.label(egui::RichText::new(format!("and {} more", b.items.len() - 8)).size(12.0).color(TEXT_DIM));
                }
            });
            let problem = b.problem();
            if let Some(p) = problem.as_ref().or(b.error.as_ref()) {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(p).size(12.5).color(DANGER));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                apply = (dialog_btn(ui, "Rename", true).clicked() || enter) && problem.is_none();
                cancel |= dialog_btn(ui, "Cancel", false).clicked();
            });
        });
        if apply {
            let (done, errors) = b.apply();
            let n = done.len();
            if !done.is_empty() {
                self.undo.push(Undo::Bulk(done));
            }
            if errors.is_empty() {
                self.bulk = None;
                self.flash(format!("Renamed {n} items"));
            } else if let Some(b) = self.bulk.as_mut() {
                b.error = Some(format!("{} could not be renamed: {}", errors.len(), errors[0]));
            }
            self.refresh();
        } else if cancel {
            self.bulk = None;
        }
    }

    /// Everything the palette can do right now.
    fn palette_commands(&self) -> Vec<(String, &'static str, Act)> {
        let mut c: Vec<(String, &'static str, Act)> = Vec::new();
        let dir = self.current_dir();
        let has_sel = self.t().selected_indices().next().is_some();
        if dir.is_some() {
            c.push(("New folder".into(), "Ctrl+Shift+N", Act::NewFolder));
            c.push(("New text document".into(), "", Act::NewTextFile));
            c.push(("Paste".into(), "Ctrl+V", Act::Paste(None)));
        }
        if has_sel {
            c.push(("Cut".into(), "Ctrl+X", Act::Cut));
            c.push(("Copy".into(), "Ctrl+C", Act::Copy));
            c.push(("Delete (Recycle Bin)".into(), "Del", Act::Delete { permanent: false }));
            c.push(("Delete permanently".into(), "Shift+Del", Act::Delete { permanent: true }));
            c.push(("Rename all selected".into(), "F2", Act::BulkRename));
            c.push(("Copy path".into(), "Ctrl+Shift+C", Act::CopyText(self.paths_text(self.t().selected_paths()))));
            c.push(("Show more options".into(), "Shift+F10", Act::ShellMenu(self.t().selected_paths())));
        }
        c.push(("Undo".into(), "Ctrl+Z", Act::Undo));
        c.push(("Select all".into(), "Ctrl+A", Act::SelectAll));
        c.push(("Invert selection".into(), "Ctrl+I", Act::InvertSel));
        c.push(("Search subfolders".into(), "Ctrl+F, Enter", Act::FocusFilter));
        c.push(("Refresh".into(), "F5", Act::Refresh));
        c.push(("Go up".into(), "Alt+Up", Act::Up));
        c.push(("Back".into(), "Alt+Left", Act::Back));
        c.push(("Forward".into(), "Alt+Right", Act::Forward));
        c.push(("New tab".into(), "Ctrl+T", Act::NewTab));
        c.push(("Close tab".into(), "Ctrl+W", Act::CloseTab(self.active)));
        c.push(("Toggle hidden files".into(), "", Act::ToggleHidden));
        c.push(("Toggle preview pane".into(), "Alt+P", Act::TogglePreview));
        c.push(("Toggle dual pane".into(), "F3", Act::ToggleDual));
        if self.dual && has_sel {
            c.push(("Copy to other pane".into(), "", Act::ToOtherPane(false)));
            c.push(("Move to other pane".into(), "", Act::ToOtherPane(true)));
        }
        for v in ViewMode::ALL {
            c.push((format!("View: {}", v.label()), "", Act::SetView(v)));
        }
        for k in SortKey::ALL {
            c.push((format!("Sort by {}", k.label().to_lowercase()), "", Act::Sort(k)));
        }
        c.push(("Settings".into(), "", Act::OpenSettings));
        c.push(("Open Recycle Bin".into(), "", Act::RecycleBin));
        if let Some(d) = &dir {
            c.push(("Open terminal here".into(), "", Act::Terminal(d.clone())));
            c.push(("Copy folder path".into(), "", Act::CopyText(d.display().to_string())));
            c.push(("Open new window".into(), "Ctrl+N", Act::NewWindow(d.clone())));
            c.push(("Open in Windows Explorer".into(), "", Act::OpenPath(d.clone(), Some("explore"))));
            if self.cfg.pinned.contains(d) {
                c.push(("Unpin this folder".into(), "", Act::Unpin(d.clone())));
            } else {
                c.push(("Pin this folder".into(), "", Act::Pin(d.clone())));
            }
        }
        c.push(("Go to This PC".into(), "", Act::Go(Location::ThisPc)));
        let mut places: Vec<PathBuf> = self.known.iter().map(|k| k.path.clone()).collect();
        places.extend(self.cfg.pinned.iter().cloned());
        places.extend(self.cfg.recent.iter().cloned());
        places.extend(self.drives.iter().map(|d| d.root.clone()));
        let mut seen = HashSet::new();
        for p in places {
            if seen.insert(p.clone()) {
                c.push((format!("Go to {}", p.display()), "", Act::Go(Location::Folder(p))));
            }
        }
        c
    }

    fn palette_dialog(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.palette.is_none() {
            return;
        }
        let ctx = ui.ctx().clone();
        let id = Id::unique("lwk_palette");
        let (down, up, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        let commands = self.palette_commands();
        let Some(pal) = self.palette.as_mut() else { return };
        let mut hits: Vec<usize> =
            (0..commands.len()).filter(|&i| crate::palette::matches(&pal.query, &commands[i].0)).take(12).collect();
        if down && !hits.is_empty() {
            pal.sel = (pal.sel + 1) % hits.len();
        }
        if up && !hits.is_empty() {
            pal.sel = (pal.sel + hits.len() - 1) % hits.len();
        }
        let mut run: Option<usize> = if enter { hits.get(pal.sel).copied() } else { None };
        let mut close = esc;
        let rect = ctx.content_rect();
        let area = egui::Area::new(Id::unique("lwk_palette_area"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(rect.center().x - 260.0, rect.top() + 70.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, GOLD_DARK))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: egui::Color32::from_black_alpha(180) })
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(glyph::SEARCH).font(icon_font(14.0)).color(GOLD));
                            let r = ui.add(
                                TextEdit::singleline(&mut pal.query)
                                    .id(id)
                                    .frame(egui::Frame::NONE)
                                    .hint_text("Type a command or a folder")
                                    .desired_width(480.0),
                            );
                            if pal.focus {
                                r.request_focus();
                                pal.focus = false;
                            }
                            if r.changed() {
                                pal.sel = 0;
                            }
                        });
                        ui.separator();
                        hits = (0..commands.len())
                            .filter(|&i| crate::palette::matches(&pal.query, &commands[i].0))
                            .take(12)
                            .collect();
                        if hits.is_empty() {
                            ui.label(egui::RichText::new("No matching command").color(TEXT_DIM));
                        }
                        for (n, &ci) in hits.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(520.0, 28.0), Sense::click());
                            let t = hover_t(ui, resp.id, resp.hovered());
                            if n == pal.sel {
                                paint_selected(ui.painter(), r, t, 5, true);
                            } else {
                                paint_hover(ui.painter(), r, t, 5, false);
                            }
                            let g = elided(ui.painter(), &commands[ci].0, 13.5, TEXT, 380.0, 1, false);
                            ui.painter().galley(pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, TEXT);
                            ui.painter().text(
                                pos2(r.right() - 10.0, r.center().y),
                                Align2::RIGHT_CENTER,
                                commands[ci].1,
                                FontId::proportional(12.0),
                                TEXT_DIM,
                            );
                            if resp.clicked() {
                                run = Some(ci);
                            }
                        }
                    });
            });
        // Clicking outside closes it.
        let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        if outside {
            close = true;
        }
        if let Some(ci) = run {
            let mut commands = commands;
            acts.push(commands.swap_remove(ci).2);
            close = true;
        }
        if close {
            self.palette = None;
        }
    }

    /// The rename box, drawn on top of the item being renamed.
    fn rename_editor(&mut self, ui: &mut Ui) {
        let Some(rect) = *self.rename_rect.borrow() else { return };
        let id = Id::unique(RENAME_ID);
        let ctx = ui.ctx().clone();
        let mut commit = false;
        let mut cancel = false;
        let Some(r) = self.tabs[self.active].rename.as_mut() else { return };
        egui::Area::new(Id::unique("lwk_rename_area"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(&ctx, |ui| {
                let frame_rect = Rect::from_min_size(rect.min, vec2(rect.width().max(160.0), rect.height().max(24.0)));
                ui.painter().rect_filled(frame_rect, CornerRadius::same(4), SURFACE);
                ui.painter().rect_stroke(frame_rect, CornerRadius::same(4), Stroke::new(1.5, GOLD), StrokeKind::Outside);
                let resp = ui.put(
                    frame_rect.shrink2(vec2(6.0, 2.0)),
                    TextEdit::singleline(&mut r.text).id(id).frame(egui::Frame::NONE).align(Align2::LEFT_CENTER),
                );
                if r.focus {
                    resp.request_focus();
                    let (stem, _) = winshell::split_ext(&r.orig, r.is_dir);
                    let n = stem.chars().count();
                    if let Some(mut st) = egui::text_edit::TextEditState::load(&ctx, id) {
                        st.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(n),
                        )));
                        st.store(&ctx, id);
                    }
                    r.focus = false;
                } else if resp.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    } else {
                        commit = true;
                    }
                }
            });
        if cancel {
            self.tm().rename = None;
        } else if commit {
            self.commit_rename();
        }
    }

    fn drag_badge(&self, ui: &Ui) {
        let Some(d) = &self.drag else { return };
        let Some(pos) = ui.input(|i| i.pointer.hover_pos()) else { return };
        let ctrl = ui.input(|i| i.modifiers.command);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("lwk_drag")));
        let verb = if ctrl { "Copy" } else { "Move" };
        let text = format!("{verb}  {}", d.label);
        let galley = painter.layout_no_wrap(text, FontId::proportional(13.0), TEXT);
        let r = Rect::from_min_size(pos + vec2(16.0, 14.0), galley.size() + vec2(40.0, 14.0));
        painter.add(egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: egui::Color32::from_black_alpha(150) }.as_shape(r, CornerRadius::same(6)));
        painter.rect_filled(r, CornerRadius::same(6), SURFACE);
        painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, GOLD_DARK), StrokeKind::Inside);
        let g = if ctrl { glyph::COPY } else { glyph::MOVE };
        painter.text(pos2(r.left() + 16.0, r.center().y), Align2::CENTER_CENTER, g, icon_font(12.0), GOLD);
        painter.galley(pos2(r.left() + 30.0, r.center().y - galley.size().y / 2.0), galley, TEXT);
    }

    /// Dragging items past the edge of the window hands them to Windows, so
    /// they can be dropped on the desktop, in Explorer, a chat or an email.
    fn drag_out_of_window(&mut self, ui: &Ui) {
        if self.drag.is_none() {
            return;
        }
        let inside = ui.ctx().content_rect().shrink(2.0);
        let outside = ui.input(|i| {
            i.pointer.primary_down() && i.pointer.hover_pos().is_none_or(|p| !inside.contains(p))
        });
        if !outside {
            return;
        }
        let Some(drag) = self.drag.take() else { return };
        let n = drag.paths.len();
        let s = if n == 1 { "" } else { "s" };
        match crate::shell::drag_out(&drag.paths) {
            crate::shell::DragOut::Copied => self.flash(format!("Copied {n} item{s}")),
            crate::shell::DragOut::Moved => self.flash(format!("Moved {n} item{s}")),
            crate::shell::DragOut::Cancelled => {}
        }
    }

    /// Files dragged in from other apps: copy them into the open folder.
    fn external_drop(&mut self, ui: &Ui) {
        let (hovering, dropped): (bool, Vec<PathBuf>) = ui.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect(),
            )
        });
        let Some(dir) = self.current_dir() else { return };
        if hovering {
            let rect = ui.ctx().content_rect();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("lwk_dropzone")));
            painter.rect_filled(rect.shrink(6.0), CornerRadius::same(10), egui::Color32::from_black_alpha(140));
            painter.rect_stroke(rect.shrink(6.0), CornerRadius::same(10), Stroke::new(2.0, GOLD), StrokeKind::Inside);
            let msg = format!("Drop to copy into {}", self.t().loc.short_name());
            painter.text(rect.center(), Align2::CENTER_CENTER, msg, FontId::proportional(18.0), GOLD_LIGHT);
        }
        let dropped: Vec<PathBuf> =
            dropped.into_iter().filter(|p| !p.as_os_str().is_empty() && p.parent() != Some(dir.as_path())).collect();
        if !dropped.is_empty() {
            self.engine.submit(Kind::Copy, dropped, dir);
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.bench && self.frames == 1 {
            crate::bench::mark("frame 1 painted");
        }
        // Runs even while the window is hidden in the tray.
        let requests: Vec<String> = match &self.ipc_rx {
            Some(rx) => rx.try_iter().map(|instance::Msg::Open(s)| s).collect(),
            None => Vec::new(),
        };
        for r in requests {
            self.open_request(&r);
        }
        let tray_msgs: Vec<tray::Msg> = self.tray_rx.try_iter().collect();
        for m in tray_msgs {
            match m {
                tray::Msg::Show => {
                    if self.hidden && !self.restore_session() {
                        self.load(self.active, true, false);
                    } else if self.hidden {
                        self.load(0, true, false);
                    }
                    self.show_window();
                }
                tray::Msg::Quit => {
                    crate::log::write("quit from the tray menu");
                    self.quit();
                }
            }
        }
        if self.hidden {
            // Keep file operations ticking while hidden.
            self.pump();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.focus_pane_under_pointer(ui);
        self.handle_close_request(ui);
        self.pump();
        self.handle_keys(ui);
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 && self.t().loc != Location::ThisPc && self.last_zoom.elapsed() > Duration::from_millis(120) {
            self.last_zoom = Instant::now();
            self.zoom_view(zoom > 1.0);
        }
        self.item_rects.borrow_mut().clear();
        *self.rename_rect.borrow_mut() = None;
        let mut acts = Vec::new();
        self.tab_bar(ui, &mut acts);
        self.toolbar(ui, &mut acts);
        let cfg = &self.cfg;
        let t = &mut self.tabs[self.active];
        if t.filter != t.applied_filter {
            t.rebuild_view(cfg);
        }
        self.command_bar(ui, &mut acts);
        self.status_bar(ui, &mut acts);
        self.sidebar(ui, &mut acts);
        if self.cfg.show_preview {
            self.preview_pane(ui, &mut acts);
        }
        self.content(ui, &mut acts);
        self.request_thumbs();
        self.tm().scroll_to_cursor = false;
        self.rename_editor(ui);
        self.ops_panel(ui, &mut acts);
        self.conflict_dialog(ui, &mut acts);
        self.confirm_dialog(ui, &mut acts);
        self.quit_dialog(ui);
        self.settings_dialog(ui);
        self.bulk_dialog(ui);
        self.palette_dialog(ui, &mut acts);
        self.drag_badge(ui);
        self.drag_out_of_window(ui);
        self.external_drop(ui);
        // Mouse released somewhere that is not a drop target: drop nothing.
        let released = ui.input(|i| i.pointer.primary_released() || !i.pointer.primary_down());
        self.apply(acts, ui);
        if released {
            self.drag = None;
        }

        self.frames += 1;
        if !self.icon_set && !self.hidden && self.frames > 2 {
            self.icon_set = crate::shell::apply_window_icon();
        }
        self.snapshot_step(ui);
        if self.bench {
            if self.frames <= 2 {
                crate::bench::mark(if self.frames == 1 { "frame 1 built" } else { "frame 2 built" });
            }
            if self.frames >= 2 && !self.t().loading {
                crate::bench::write_report();
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers

fn digit(key: Key) -> Option<usize> {
    Some(match key {
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    })
}

fn side_nav(resp: &egui::Response, loc: Location, acts: &mut Vec<Act>) {
    if resp.middle_clicked() {
        acts.push(Act::GoNewTab(loc));
    } else if resp.clicked() {
        acts.push(Act::Go(loc));
    }
}

fn job_card(ui: &mut Ui, j: &ops::Job, acts: &mut Vec<Act>) {
    let p = j.progress.lock().unwrap();
    let phase = p.phase();
    let paused = j.paused.load(std::sync::atomic::Ordering::Relaxed);
    ui.horizontal(|ui| {
        let g = match (phase, j.kind) {
            (Phase::Done, _) if p.errors.is_empty() => glyph::CHECK,
            (Phase::Done | Phase::Cancelled, _) => glyph::WARNING,
            (_, Kind::Delete) => glyph::DELETE,
            (_, Kind::Move) => glyph::MOVE,
            _ => glyph::COPY,
        };
        ui.label(egui::RichText::new(g).font(icon_font(14.0)).color(GOLD));
        let title = elided(ui.painter(), &j.title(), 13.5, TEXT, 250.0, 1, false);
        ui.label(title);
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            match phase {
                Phase::Done | Phase::Cancelled => {
                    if icon_btn(ui, glyph::CLOSE, "Dismiss", true).clicked() {
                        acts.push(Act::JobDismiss(j.id));
                    }
                }
                _ => {
                    if icon_btn(ui, glyph::CLOSE, "Cancel", true).clicked() {
                        acts.push(Act::JobCancel(j.id));
                    }
                    if matches!(j.kind, Kind::Copy | Kind::Move) {
                        let (g, tip) = if paused { (glyph::PLAY, "Resume") } else { (glyph::PAUSE, "Pause") };
                        if icon_btn(ui, g, tip, true).clicked() {
                            acts.push(Act::JobPause(j.id, !paused));
                        }
                    }
                }
            }
        });
    });
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let frac = if phase == Phase::Done { 1.0 } else { p.fraction() };
    progress_bar(ui.painter(), bar, frac);
    if matches!(phase, Phase::Scanning) {
        loading_bar(ui, bar);
    }
    let dim = |s: String| egui::RichText::new(s).color(TEXT_DIM).size(12.0);
    let line = match phase {
        Phase::Queued => "Waiting for the previous job to finish".to_owned(),
        Phase::Scanning => format!("Counting files... {} found", p.total_files),
        Phase::Running if paused => {
            format!("Paused at {} of {}", fsx::format_size(p.done_bytes), fsx::format_size(p.total_bytes))
        }
        Phase::Running if j.kind == Kind::Delete => format!("{} of {} items", p.done_files, p.total_files),
        Phase::Running if matches!(j.kind, Kind::Compress | Kind::Extract) => "Working, big archives take a while".to_owned(),
        Phase::Running => {
            let mut s = format!("{} of {}", fsx::format_size(p.done_bytes), fsx::format_size(p.total_bytes));
            if p.speed > 0.0 {
                s.push_str(&format!("   {}/s", fsx::format_size(p.speed as u64)));
            }
            if let Some(eta) = p.eta() {
                s.push_str(&format!("   {} left", format_eta(eta)));
            }
            s
        }
        Phase::Done if p.errors.is_empty() => format!("Done, {} items", p.done_files),
        Phase::Done => format!("Finished with {} problem{}", p.errors.len(), if p.errors.len() == 1 { "" } else { "s" }),
        Phase::Cancelled => "Cancelled".to_owned(),
    };
    ui.label(dim(line));
    if matches!(phase, Phase::Running) && !p.current.is_empty() {
        let g = elided(ui.painter(), &p.current, 12.0, TEXT_DIM, 340.0, 1, false);
        ui.label(g);
    }
    if matches!(phase, Phase::Done | Phase::Cancelled) && !p.errors.is_empty() {
        egui::CollapsingHeader::new(egui::RichText::new("Show problems").color(DANGER).size(12.0))
            .id_salt(("lwk_job_err", j.id))
            .show(ui, |ui| {
                ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for e in &p.errors {
                        ui.label(egui::RichText::new(e).color(TEXT_DIM).size(11.5));
                    }
                });
            });
    }
}

fn format_eta(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s.div_ceil(60))
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

fn modal(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Modal::new(Id::unique(id.to_owned()))
        .backdrop_color(egui::Color32::from_black_alpha(150))
        .frame(
            egui::Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_max_width(440.0);
            add(ui);
        });
}

fn set_cursor_end(ctx: &egui::Context, id: Id, text: &str) {
    if let Some(mut st) = egui::text_edit::TextEditState::load(ctx, id) {
        let end = egui::text::CCursor::new(text.chars().count());
        st.cursor.set_char_range(Some(egui::text_selection::CCursorRange::one(end)));
        st.store(ctx, id);
    }
}

fn select_all_text(ctx: &egui::Context, id: Id, text: &str) {
    if let Some(mut st) = egui::text_edit::TextEditState::load(ctx, id) {
        st.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(text.chars().count()),
        )));
        st.store(ctx, id);
    }
}

pub fn spawn_window(dir: &Path) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--new-window").arg(dir).spawn();
    }
}

/// What a launch argument opens, plus a file name to select (when a file was
/// passed, its folder opens with the file selected).
fn location_for(target: &str) -> (Location, Option<String>) {
    match system::parse_target(target) {
        system::Target::Folder(p) => (Location::Folder(p), None),
        system::Target::FileIn(p) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
            match p.parent() {
                Some(dir) => (Location::Folder(dir.to_path_buf()), name),
                None => (Location::ThisPc, None),
            }
        }
        system::Target::ThisPc | system::Target::Explorer(_) => (Location::ThisPc, None),
    }
}

/// Lets Windows page out what a hidden window does not need.
fn trim_memory() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: (-1, -1) is the documented way to trim the working set.
    unsafe {
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn pin_item(ui: &mut Ui, path: &Path, pinned: bool, acts: &mut Vec<Act>) {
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

/// Menu for a folder that is not an item in the list (sidebar, tiles).
pub fn folder_menu(ui: &mut Ui, path: &Path, pinned: bool, acts: &mut Vec<Act>) {
    if menu_item(ui, glyph::NEW_TAB, "Open in new tab", "Middle click") {
        acts.push(Act::GoNewTab(Location::Folder(path.to_path_buf())));
        ui.close();
    }
    if menu_item(ui, glyph::NEW_WINDOW, "Open in new window", "") {
        acts.push(Act::NewWindow(path.to_path_buf()));
        ui.close();
    }
    pin_item(ui, path, pinned, acts);
    ui.separator();
    if menu_item_enabled(ui, glyph::PASTE, "Paste here", "", winshell::has_files()) {
        acts.push(Act::Paste(Some(path.to_path_buf())));
        ui.close();
    }
    if menu_item(ui, glyph::TERMINAL, "Open terminal here", "") {
        acts.push(Act::Terminal(path.to_path_buf()));
        ui.close();
    }
    if menu_item(ui, glyph::COPY_PATH, "Copy path", "") {
        acts.push(Act::CopyText(path.display().to_string()));
        ui.close();
    }
    ui.separator();
    if menu_item(ui, glyph::INFO, "Properties", "Alt+Enter") {
        acts.push(Act::Props(path.to_path_buf()));
        ui.close();
    }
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
