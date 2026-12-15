//! Tiny settings file in %APPDATA%\LwkExplorer\config.txt (key=value lines).

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Details,
    List,
    Tiles,
    SmallIcons,
    MediumIcons,
    LargeIcons,
    ExtraLargeIcons,
}

impl ViewMode {
    pub const ALL: [ViewMode; 7] = [
        ViewMode::ExtraLargeIcons,
        ViewMode::LargeIcons,
        ViewMode::MediumIcons,
        ViewMode::SmallIcons,
        ViewMode::List,
        ViewMode::Details,
        ViewMode::Tiles,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Details",
            ViewMode::List => "List",
            ViewMode::Tiles => "Tiles",
            ViewMode::SmallIcons => "Small icons",
            ViewMode::MediumIcons => "Medium icons",
            ViewMode::LargeIcons => "Large icons",
            ViewMode::ExtraLargeIcons => "Extra large icons",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ViewMode::Details => "details",
            ViewMode::List => "list",
            ViewMode::Tiles => "tiles",
            ViewMode::SmallIcons => "small",
            ViewMode::MediumIcons => "medium",
            ViewMode::LargeIcons => "large",
            ViewMode::ExtraLargeIcons => "xlarge",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
}

impl SortKey {
    pub const ALL: [SortKey; 4] = [SortKey::Name, SortKey::Modified, SortKey::Type, SortKey::Size];

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Modified => "Date modified",
            SortKey::Type => "Type",
            SortKey::Size => "Size",
        }
    }

    fn key(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Modified => "modified",
            SortKey::Type => "type",
            SortKey::Size => "size",
        }
    }
}

pub struct Config {
    pub pinned: Vec<PathBuf>,
    pub view: ViewMode,
    pub show_hidden: bool,
    pub sort_key: SortKey,
    pub sort_desc: bool,
    pub show_preview: bool,
    /// Stay in the tray after the window closes, so it reopens instantly.
    pub keep_running: bool,
    pub thumbnails: bool,
    /// Folders visited lately, newest first.
    pub recent: Vec<PathBuf>,
    /// Reopen the tabs from last time when starting without a folder.
    pub restore_tabs: bool,
    pub last_tabs: Vec<PathBuf>,
    /// Details view column widths: date, type, size (name takes the rest).
    pub col_widths: [f32; 3],
    /// Last normal window position and size (x, y, width, height), and
    /// whether it was maximized.
    pub window: Option<[f32; 4]>,
    pub maximized: bool,
    /// Views chosen for particular folders, newest first.
    pub folder_views: Vec<(PathBuf, ViewMode)>,
    /// Open photo and video folders in large icons (unless a view was chosen).
    pub smart_views: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pinned: Vec::new(),
            view: ViewMode::Details,
            show_hidden: false,
            sort_key: SortKey::Name,
            sort_desc: false,
            show_preview: false,
            keep_running: true,
            thumbnails: true,
            recent: Vec::new(),
            restore_tabs: false,
            last_tabs: Vec::new(),
            col_widths: [150.0, 130.0, 96.0],
            window: None,
            maximized: false,
            folder_views: Vec::new(),
            smart_views: true,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("LwkExplorer").join("config.txt"))
}

impl Config {
    /// The view remembered for a folder, if any.
    pub fn folder_view(&self, dir: &std::path::Path) -> Option<ViewMode> {
        self.folder_views.iter().find(|(p, _)| p == dir).map(|(_, v)| *v)
    }

    pub fn remember_view(&mut self, dir: &std::path::Path, view: ViewMode) {
        self.folder_views.retain(|(p, _)| p != dir);
        self.folder_views.insert(0, (dir.to_path_buf(), view));
        self.folder_views.truncate(300);
    }

    /// Moves a folder to the front of the recent list.
    pub fn touch_recent(&mut self, dir: &std::path::Path) {
        self.recent.retain(|p| p != dir);
        self.recent.insert(0, dir.to_path_buf());
        self.recent.truncate(12);
    }

    pub fn load() -> Self {
        let mut cfg = Config::default();
        let Some(text) = config_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return cfg;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "pin" => cfg.pinned.push(PathBuf::from(v)),
                "view" => cfg.view = ViewMode::from_key(v).unwrap_or(cfg.view),
                "hidden" => cfg.show_hidden = v == "1",
                "sort" => {
                    cfg.sort_key = SortKey::ALL.into_iter().find(|s| s.key() == v).unwrap_or(cfg.sort_key)
                }
                "desc" => cfg.sort_desc = v == "1",
                "preview" => cfg.show_preview = v == "1",
                "resident" => cfg.keep_running = v == "1",
                "thumbs" => cfg.thumbnails = v == "1",
                "recent" => cfg.recent.push(PathBuf::from(v)),
                "restore" => cfg.restore_tabs = v == "1",
                "tab" => cfg.last_tabs.push(PathBuf::from(v)),
                "win" => {
                    let w: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if let [x, y, a, b] = w[..] {
                        cfg.window = Some([x, y, a, b]);
                    }
                }
                "max" => cfg.maximized = v == "1",
                "smart" => cfg.smart_views = v == "1",
                "fview" => {
                    if let Some((key, path)) = v.split_once('|') {
                        if let Some(view) = ViewMode::from_key(key) {
                            cfg.folder_views.push((PathBuf::from(path), view));
                        }
                    }
                }
                "cols" => {
                    let w: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if let [a, b, c] = w[..] {
                        cfg.col_widths = [a, b, c];
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        let mut out = String::new();
        out.push_str(&format!("view={}\n", self.view.key()));
        out.push_str(&format!("hidden={}\n", self.show_hidden as u8));
        out.push_str(&format!("sort={}\n", self.sort_key.key()));
        out.push_str(&format!("desc={}\n", self.sort_desc as u8));
        out.push_str(&format!("preview={}\n", self.show_preview as u8));
        out.push_str(&format!("resident={}\n", self.keep_running as u8));
        out.push_str(&format!("thumbs={}\n", self.thumbnails as u8));
        out.push_str(&format!("restore={}\n", self.restore_tabs as u8));
        let [a, b, c] = self.col_widths;
        out.push_str(&format!("cols={a:.0},{b:.0},{c:.0}\n"));
        if let Some([x, y, w, h]) = self.window {
            out.push_str(&format!("win={x:.0},{y:.0},{w:.0},{h:.0}\n"));
        }
        out.push_str(&format!("max={}\n", self.maximized as u8));
        out.push_str(&format!("smart={}\n", self.smart_views as u8));
        for (p, v) in &self.folder_views {
            out.push_str(&format!("fview={}|{}\n", v.key(), p.display()));
        }
        for p in &self.pinned {
            out.push_str(&format!("pin={}\n", p.display()));
        }
        for p in &self.recent {
            out.push_str(&format!("recent={}\n", p.display()));
        }
        for p in &self.last_tabs {
            out.push_str(&format!("tab={}\n", p.display()));
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, out);
    }
}
