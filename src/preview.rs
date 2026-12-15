//! Preview pane (Alt+P). Images and text are loaded on a worker thread and
//! only for the one item under the cursor, so it costs nothing when closed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

pub enum Loaded {
    Image(ColorImage, [u32; 2]),
    Text(String, bool),
    Folder { files: usize, folders: usize },
    Nothing,
    Error(String),
}

pub enum State {
    Empty,
    Loading,
    Image(TextureHandle, [u32; 2]),
    Text(String, bool),
    Folder { files: usize, folders: usize },
    Nothing,
    Error(String),
}

pub struct Preview {
    pub path: Option<PathBuf>,
    pub state: State,
    tx: Sender<(PathBuf, Loaded)>,
    rx: Receiver<(PathBuf, Loaded)>,
}

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico"];
const TEXT_EXT: &[&str] = &[
    "txt", "md", "log", "ini", "cfg", "conf", "json", "toml", "yaml", "yml", "xml", "csv", "rs", "js", "jsx", "ts",
    "tsx", "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "rb", "php", "html", "htm", "css", "scss", "sh",
    "ps1", "bat", "cmd", "lua", "sql", "swift", "dart", "vue", "svelte", "gitignore", "gitattributes", "env",
    "lock", "editorconfig", "srt", "nfo",
];

impl Preview {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { path: None, state: State::Empty, tx, rx }
    }

    pub fn clear(&mut self) {
        self.path = None;
        self.state = State::Empty;
    }

    pub fn request(&mut self, path: PathBuf, is_dir: bool, ext: &str, ctx: &egui::Context) {
        if self.path.as_ref() == Some(&path) {
            return;
        }
        self.path = Some(path.clone());
        self.state = State::Loading;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let kind = if is_dir {
            0
        } else if IMAGE_EXT.contains(&ext) {
            1
        } else if TEXT_EXT.contains(&ext) || ext.is_empty() {
            2
        } else {
            3
        };
        std::thread::spawn(move || {
            let loaded = match kind {
                0 => count_folder(&path),
                1 => load_image(&path),
                2 => load_text(&path),
                _ => Loaded::Nothing,
            };
            let _ = tx.send((path, loaded));
            ctx.request_repaint();
        });
    }

    /// Takes finished loads; ignores ones for items no longer selected.
    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((path, loaded)) = self.rx.try_recv() {
            if self.path.as_ref() != Some(&path) {
                continue;
            }
            self.state = match loaded {
                Loaded::Image(img, size) => State::Image(ctx.load_texture("lwk-preview", img, TextureOptions::LINEAR), size),
                Loaded::Text(t, cut) => State::Text(t, cut),
                Loaded::Folder { files, folders } => State::Folder { files, folders },
                Loaded::Nothing => State::Nothing,
                Loaded::Error(e) => State::Error(e),
            };
        }
    }
}

fn count_folder(path: &Path) -> Loaded {
    match std::fs::read_dir(path) {
        Ok(rd) => {
            let (mut files, mut folders) = (0, 0);
            for e in rd.flatten() {
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    folders += 1;
                } else {
                    files += 1;
                }
            }
            Loaded::Folder { files, folders }
        }
        Err(e) => Loaded::Error(e.to_string()),
    }
}

fn load_image(path: &Path) -> Loaded {
    const MAX: u32 = 720;
    let img = match image::open(path) {
        Ok(i) => i,
        Err(e) => return Loaded::Error(e.to_string()),
    };
    let size = [img.width(), img.height()];
    let img = if img.width() > MAX || img.height() > MAX { img.thumbnail(MAX, MAX) } else { img };
    let rgba = img.to_rgba8();
    let ci = ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
    Loaded::Image(ci, size)
}

fn load_text(path: &Path) -> Loaded {
    use std::io::Read;
    const MAX: usize = 48 * 1024;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return Loaded::Error(e.to_string()),
    };
    let mut buf = vec![0u8; MAX + 1];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) => return Loaded::Error(e.to_string()),
        }
    }
    let cut = n > MAX;
    buf.truncate(n.min(MAX));
    // Binary files have NUL bytes early on; don't show garbage.
    if buf.iter().take(4096).any(|&b| b == 0) {
        return Loaded::Nothing;
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    Loaded::Text(text, cut)
}
