//! One tab: a location, its history, its listing and its selection.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use crate::config::{Config, SortKey};
use crate::fsx::{self, Entry};
use crate::watch::Watcher;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Location {
    ThisPc,
    Folder(PathBuf),
    /// Results of searching a folder and its subfolders.
    Search { root: PathBuf, query: String },
}

impl Location {
    pub fn text(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_owned(),
            Location::Folder(p) => p.display().to_string(),
            Location::Search { root, .. } => root.display().to_string(),
        }
    }

    pub fn short_name(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_owned(),
            Location::Folder(p) => {
                p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
            }
            Location::Search { query, .. } => format!("Search \"{query}\""),
        }
    }

    pub fn dir(&self) -> Option<&PathBuf> {
        match self {
            Location::Folder(p) => Some(p),
            Location::ThisPc | Location::Search { .. } => None,
        }
    }

    /// The folder shown in the address bar: the folder itself, or where a
    /// search started.
    pub fn base(&self) -> Option<&PathBuf> {
        match self {
            Location::Folder(p) | Location::Search { root: p, .. } => Some(p),
            Location::ThisPc => None,
        }
    }

    pub fn is_search(&self) -> bool {
        matches!(self, Location::Search { .. })
    }
}

pub struct Rename {
    /// Folder of the item (search results can come from anywhere).
    pub dir: PathBuf,
    pub orig: String,
    pub text: String,
    pub focus: bool,
    pub is_dir: bool,
}

pub struct Tab {
    pub uid: u64,
    pub loc: Location,
    pub back: Vec<Location>,
    pub fwd: Vec<Location>,
    /// Changes on every navigation; keys scroll state and item ids.
    pub nav_id: u64,
    /// Load id; results from older loads are dropped.
    pub generation: u64,

    pub entries: Vec<Entry>,
    /// Soft reloads fill this, then swap it in at once (no flicker).
    pub staging: Vec<Entry>,
    pub view: Vec<u32>,
    pub selected: Vec<bool>,
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,

    pub loading: bool,
    pub soft: bool,
    pub load_error: Option<String>,
    pub load_started: Instant,
    pub load_ms: Option<f32>,
    pub view_dirty: bool,
    pub reselect: HashSet<String>,
    pub recursor: Option<String>,

    pub filter: String,
    pub applied_filter: String,

    pub scroll_to_cursor: bool,
    pub last_scroll: f32,
    pub last_view_len: f32,
    pub step_h: usize,
    pub step_v: usize,
    pub page: usize,

    pub watcher: Option<Watcher>,
    pub reload_due: Option<Instant>,
    pub rename: Option<Rename>,
    /// View for this tab's folder (remembered or picked for photo folders);
    /// None means the default view.
    pub view_mode: Option<crate::config::ViewMode>,
    /// Stops a running search when the tab goes somewhere else.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl Tab {
    pub fn new(uid: u64, loc: Location) -> Self {
        Self {
            uid,
            loc,
            back: Vec::new(),
            fwd: Vec::new(),
            nav_id: 0,
            generation: 0,
            entries: Vec::new(),
            staging: Vec::new(),
            view: Vec::new(),
            selected: Vec::new(),
            cursor: None,
            anchor: None,
            loading: false,
            soft: false,
            load_error: None,
            load_started: Instant::now(),
            load_ms: None,
            view_dirty: false,
            reselect: HashSet::new(),
            recursor: None,
            filter: String::new(),
            applied_filter: String::new(),
            scroll_to_cursor: false,
            last_scroll: 0.0,
            last_view_len: 0.0,
            step_h: 0,
            step_v: 1,
            page: 10,
            watcher: None,
            reload_due: None,
            rename: None,
            view_mode: None,
            cancel: None,
        }
    }

    /// Unique per tab and per visited folder: keys widget ids and scroll
    /// positions, so two panes showing different tabs never mix them up.
    pub fn view_key(&self) -> (u64, u64) {
        (self.uid, self.nav_id)
    }

    pub fn path_of(&self, idx: usize) -> Option<PathBuf> {
        let e = self.entries.get(idx)?;
        match &e.dir {
            Some(d) => Some(d.join(&e.name)),
            None => self.loc.dir().map(|dir| dir.join(&e.name)),
        }
    }


    /// Remembers what is selected so a reload can bring it back.
    pub fn remember_selection(&mut self) {
        self.reselect = self.selected_indices().map(|i| self.entries[i].name.clone()).collect();
        self.recursor = self.cursor.and_then(|c| self.entries.get(c)).map(|e| e.name.clone());
    }

    /// Re-applies remembered selection after a load finished.
    pub fn restore_selection(&mut self) {
        if self.reselect.is_empty() && self.recursor.is_none() {
            return;
        }
        self.selected.clear();
        self.selected.resize(self.entries.len(), false);
        self.cursor = None;
        for (i, e) in self.entries.iter().enumerate() {
            if self.reselect.contains(&e.name) {
                self.selected[i] = true;
            }
            if self.recursor.as_deref() == Some(e.name.as_str()) {
                self.cursor = Some(i);
            }
        }
        if self.cursor.is_none() {
            self.cursor = self.selected.iter().position(|&s| s);
        }
        self.anchor = self.cursor;
        self.reselect.clear();
        self.recursor = None;
    }

    pub fn rebuild_view(&mut self, cfg: &Config) {
        self.view_dirty = false;
        self.applied_filter = self.filter.clone();
        let needle = self.filter.to_lowercase();
        let show_hidden = cfg.show_hidden;
        let es = &self.entries;
        self.view = (0..es.len() as u32)
            .filter(|&i| {
                let e = &es[i as usize];
                (show_hidden || !e.hidden()) && (needle.is_empty() || e.lower.contains(&needle))
            })
            .collect();
        let key = cfg.sort_key;
        let desc = cfg.sort_desc;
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

    // -- selection ----------------------------------------------------------

    pub fn selected_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.view.iter().map(|&i| i as usize).filter(|&i| self.selected.get(i).copied().unwrap_or(false))
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_indices().filter_map(|i| self.path_of(i)).collect()
    }

    /// Selection, or just `idx` if it is not part of the selection.
    pub fn paths_for(&self, idx: usize) -> Vec<PathBuf> {
        if self.selected.get(idx).copied().unwrap_or(false) {
            self.selected_paths()
        } else {
            self.path_of(idx).into_iter().collect()
        }
    }

    pub fn pos_of(&self, idx: usize) -> Option<usize> {
        self.view.iter().position(|&v| v as usize == idx)
    }

    pub fn cursor_pos(&self) -> Option<usize> {
        self.cursor.and_then(|c| self.pos_of(c))
    }

    pub fn select_only(&mut self, idx: usize) {
        self.selected.fill(false);
        if let Some(s) = self.selected.get_mut(idx) {
            *s = true;
        }
        self.cursor = Some(idx);
        self.anchor = Some(idx);
    }

    pub fn select_range(&mut self, to_pos: usize, additive: bool) {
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

    pub fn move_to(&mut self, pos: usize, shift: bool, ctrl: bool) {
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

    pub fn move_by(&mut self, delta: isize, shift: bool, ctrl: bool) {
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

    pub fn select_all(&mut self) {
        for &i in &self.view {
            self.selected[i as usize] = true;
        }
    }

    pub fn invert_selection(&mut self) {
        for &i in &self.view {
            self.selected[i as usize] = !self.selected[i as usize];
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.fill(false);
        self.anchor = None;
    }
}
