//! File system layer. Everything here that touches the disk runs on a worker
//! thread; the UI only receives finished results through channels.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use eframe::egui;

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;

pub struct Entry {
    pub name: String,
    /// Lowercase name, used for sorting, filtering and type-ahead.
    pub lower: String,
    pub is_dir: bool,
    pub size: u64,
    /// Last write time as a Windows FILETIME (100 ns ticks since 1601).
    pub modified: u64,
    pub attrs: u32,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0
    }

    /// Lowercase extension without the dot, empty for folders.
    pub fn ext(&self) -> &str {
        if self.is_dir {
            return "";
        }
        match self.lower.rsplit_once('.') {
            Some((_, ext)) if !ext.is_empty() && ext.len() <= 12 => ext,
            _ => "",
        }
    }

    pub fn type_name(&self) -> String {
        if self.is_dir {
            "File folder".to_owned()
        } else {
            let ext = self.ext();
            if ext.is_empty() {
                "File".to_owned()
            } else {
                format!("{} File", ext.to_uppercase())
            }
        }
    }
}

pub enum LoadMsg {
    Batch(Vec<Entry>),
    Done(Option<String>),
}

/// Reads a directory on a worker thread and streams the entries back in
/// batches, so huge folders start showing immediately.
pub fn spawn_list(path: PathBuf, generation: u64, tx: Sender<(u64, LoadMsg)>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let read = match std::fs::read_dir(&path) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send((generation, LoadMsg::Done(Some(e.to_string()))));
                ctx.request_repaint();
                return;
            }
        };
        let mut batch = Vec::with_capacity(256);
        let mut last_send = Instant::now();
        let mut first = true;
        for item in read.flatten() {
            // On Windows the metadata comes from the directory listing itself,
            // so this does not cost an extra disk access per file.
            let Ok(meta) = item.metadata() else { continue };
            let name = item.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let is_dir = meta.is_dir();
            batch.push(Entry {
                name,
                lower,
                is_dir,
                size: if is_dir { 0 } else { meta.file_size() },
                modified: meta.last_write_time(),
                attrs: meta.file_attributes(),
            });
            let limit = if first { 200 } else { 4000 };
            if batch.len() >= limit || last_send.elapsed() > Duration::from_millis(60) {
                if tx.send((generation, LoadMsg::Batch(std::mem::take(&mut batch)))).is_err() {
                    return;
                }
                ctx.request_repaint();
                last_send = Instant::now();
                first = false;
            }
        }
        if !batch.is_empty() {
            let _ = tx.send((generation, LoadMsg::Batch(batch)));
        }
        let _ = tx.send((generation, LoadMsg::Done(None)));
        ctx.request_repaint();
    });
}

/// Case-insensitive natural order: "file2" sorts before "file10".
/// Both inputs are expected to be lowercase already.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let an = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let bn = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let (ad, ar) = a.split_at(an);
                let (bd, br) = b.split_at(bn);
                let at = trim_zeros(ad);
                let bt = trim_zeros(bd);
                let ord = at.len().cmp(&bt.len()).then_with(|| at.cmp(bt)).then_with(|| an.cmp(&bn));
                if ord != Ordering::Equal {
                    return ord;
                }
                a = ar;
                b = br;
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(y);
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let start = d.iter().position(|&c| c != b'0').unwrap_or(d.len());
    &d[start..]
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.2} {}", UNITS[u])
    }
}

pub fn format_time(filetime: u64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    if filetime == 0 {
        return String::new();
    }
    let ft = FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 };
    // SAFETY: plain value structs passed by pointer to Win32 time conversion.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02}  {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}

// ---------------------------------------------------------------------------
// Drives and known folders

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    Other,
}

#[derive(Clone)]
pub struct Drive {
    pub root: PathBuf,
    pub letter: char,
    pub label: String,
    pub kind: DriveKind,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn display(&self) -> String {
        format!("{} ({}:)", self.label, self.letter)
    }
}

#[derive(Clone)]
pub struct KnownFolder {
    pub name: &'static str,
    pub path: PathBuf,
    pub glyph: &'static str,
}

pub enum SysMsg {
    Known(Vec<KnownFolder>),
    Drives(Vec<Drive>),
}

/// Loads the quick access folders and the drive list in the background.
pub fn spawn_sys(tx: Sender<SysMsg>, ctx: egui::Context, with_known: bool) {
    std::thread::spawn(move || {
        if with_known {
            let _ = tx.send(SysMsg::Known(known_folders()));
            ctx.request_repaint();
        }
        let _ = tx.send(SysMsg::Drives(drives()));
        ctx.request_repaint();
    });
}

pub fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn drives() -> Vec<Drive> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    let mut out = Vec::new();
    // SAFETY: buffers are sized correctly and strings are null terminated.
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let wroot = wide(OsStr::new(&root));
            let kind = match GetDriveTypeW(wroot.as_ptr()) {
                2 => DriveKind::Removable,
                3 | 6 => DriveKind::Fixed,
                4 => DriveKind::Network,
                5 => DriveKind::Optical,
                _ => DriveKind::Other,
            };
            let mut label_buf = [0u16; 261];
            let has_media = GetVolumeInformationW(
                wroot.as_ptr(),
                label_buf.as_mut_ptr(),
                label_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            ) != 0;
            if !has_media && kind != DriveKind::Fixed && kind != DriveKind::Network {
                continue; // empty card reader or DVD drive
            }
            let len = label_buf.iter().position(|&c| c == 0).unwrap_or(0);
            let mut label = String::from_utf16_lossy(&label_buf[..len]);
            if label.is_empty() {
                label = match kind {
                    DriveKind::Fixed => "Local Disk",
                    DriveKind::Removable => "USB Drive",
                    DriveKind::Network => "Network Drive",
                    DriveKind::Optical => "CD Drive",
                    DriveKind::Other => "Drive",
                }
                .to_owned();
            }
            let (mut free, mut total) = (0u64, 0u64);
            GetDiskFreeSpaceExW(wroot.as_ptr(), &mut free, &mut total, std::ptr::null_mut());
            out.push(Drive { root: PathBuf::from(root), letter, label, kind, total, free });
        }
    }
    out
}

fn known_folders() -> Vec<KnownFolder> {
    use crate::glyph;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
        FOLDERID_Profile, FOLDERID_Videos,
    };
    let list = [
        ("Home", &FOLDERID_Profile, glyph::HOME),
        ("Desktop", &FOLDERID_Desktop, glyph::DESKTOP),
        ("Downloads", &FOLDERID_Downloads, glyph::DOWNLOAD),
        ("Documents", &FOLDERID_Documents, glyph::DOCUMENT),
        ("Pictures", &FOLDERID_Pictures, glyph::PICTURE),
        ("Music", &FOLDERID_Music, glyph::MUSIC),
        ("Videos", &FOLDERID_Videos, glyph::VIDEO),
    ];
    list.into_iter()
        .filter_map(|(name, id, glyph)| known_folder_path(id).map(|path| KnownFolder { name, path, glyph }))
        .collect()
}

fn known_folder_path(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    // SAFETY: SHGetKnownFolderPath allocates the string, we free it after copying.
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p);
        if hr < 0 || p.is_null() {
            return None;
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        let s = std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, len));
        CoTaskMemFree(p as _);
        Some(PathBuf::from(s))
    }
}

// ---------------------------------------------------------------------------
// Shell actions. These can block for a moment, so they run on a thread.

fn with_com(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize};
        // SAFETY: COM is initialized and released on this thread only.
        unsafe {
            CoInitializeEx(std::ptr::null(), 0x2 | 0x4); // apartment threaded, no OLE1 DDE
        }
        f();
        unsafe { CoUninitialize() };
    });
}

/// Opens a file with its default app (or runs a verb such as "openas").
pub fn shell_open(path: &Path, verb: Option<&'static str>) {
    let path = path.to_path_buf();
    with_com(move || {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let file = wide(path.as_os_str());
        let verb_w = verb.map(|v| wide(OsStr::new(v)));
        let dir = path.parent().map(|d| wide(d.as_os_str()));
        // SAFETY: all strings live until the call returns.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                file.as_ptr(),
                std::ptr::null(),
                dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                SW_SHOWNORMAL,
            );
        }
    });
}

/// Shows the Windows properties dialog for a file or folder.
pub fn shell_properties(path: &Path) {
    let path = path.to_path_buf();
    with_com(move || {
        use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW};
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;
        let file = wide(path.as_os_str());
        let verb = wide(OsStr::new("properties"));
        // SAFETY: the struct is zero initialized and the strings outlive the call.
        unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = 0x0000_000C; // SEE_MASK_INVOKEIDLIST
            info.lpVerb = verb.as_ptr();
            info.lpFile = file.as_ptr();
            info.nShow = SW_SHOW;
            ShellExecuteExW(&mut info);
        }
    });
}

/// Opens Windows Terminal (or PowerShell if it is missing) in a folder.
pub fn open_terminal(dir: &Path) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    let ok = Command::new("wt.exe").arg("-d").arg(dir).spawn().is_ok();
    if !ok {
        let _ = Command::new("powershell.exe")
            .arg("-NoExit")
            .current_dir(dir)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn();
    }
}
