//! A small log of starts, exits and crashes in %APPDATA%\LwkExplorer\log.txt,
//! so a window that disappears can be explained afterwards. When it passes
//! 64 KB it moves to log.old.txt and starts over.

use std::io::Write;
use std::path::PathBuf;

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("LwkExplorer").join("log.txt"))
}

fn now() -> String {
    // SAFETY: SYSTEMTIME is plain data; zero is a valid value.
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: GetLocalTime fills the struct we pass.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Appends one line, stamped with the time and process id.
pub fn write(line: &str) {
    let Some(p) = path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 64 * 1024) {
        let _ = std::fs::rename(&p, p.with_file_name("log.old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} [{}] {}", now(), std::process::id(), line);
    }
}

/// Records any panic (on any thread) before the process stops.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        write(&format!("CRASH in thread '{}' at {}: {}", thread.name().unwrap_or("?"), at, msg));
        default(info);
    }));
}
