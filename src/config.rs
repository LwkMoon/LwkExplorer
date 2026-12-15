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

    fn key(self) -> &'static str {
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

    fn from_key(s: &str) -> Option<Self> {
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
        }
    }
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("LwkExplorer").join("config.txt"))
}

impl Config {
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
        for p in &self.pinned {
            out.push_str(&format!("pin={}\n", p.display()));
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, out);
    }
}
