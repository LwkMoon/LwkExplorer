//! Single instance. The first LwkExplorer process owns a named pipe; any later
//! launch (Win+E, a folder double-click, a "show in folder" from another app)
//! just writes the folder to that pipe and exits, without ever creating a
//! window. The running instance opens it right away, which is what makes
//! opening feel instant.

use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use eframe::egui;

pub enum Msg {
    /// Open this location ("" means This PC) and bring the window forward.
    Open(String),
}

fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!(r"\\.\pipe\LwkExplorer-{user}")
}

/// Returns true if this process is the first instance. Later instances get
/// false and should call `forward` and exit.
pub fn claim_primary() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let user = std::env::var("USERNAME").unwrap_or_default();
    let name = crate::fsx::wide(std::ffi::OsStr::new(&format!("Local\\LwkExplorer-primary-{user}")));
    // SAFETY: named mutex, intentionally kept open for the life of the process.
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Sends a request to the running instance. Retries for a moment in case it
/// is still starting up.
pub fn forward(location: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    // Let the running instance come to the front: we got focus rights from
    // the user's click or key press, and hand them over.
    // SAFETY: plain call; ASFW_ANY.
    unsafe {
        AllowSetForegroundWindow(u32::MAX);
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if let Ok(mut pipe) = std::fs::OpenOptions::new().write(true).open(pipe_name()) {
            return pipe.write_all(format!("open\t{location}\n").as_bytes()).is_ok();
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

/// Runs the pipe server on a background thread.
pub fn serve(tx: Sender<Msg>, ctx: egui::Context) {
    std::thread::Builder::new()
        .name("lwk-ipc".into())
        .spawn(move || {
            use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
            use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND;
            use windows_sys::Win32::System::Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
                PIPE_WAIT,
            };
            let name = crate::fsx::wide(std::ffi::OsStr::new(&pipe_name()));
            loop {
                // SAFETY: the handle is wrapped in a File right away and closed by it.
                let pipe = unsafe {
                    let h = CreateNamedPipeW(
                        name.as_ptr(),
                        PIPE_ACCESS_INBOUND,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        PIPE_UNLIMITED_INSTANCES,
                        0,
                        4096,
                        0,
                        std::ptr::null(),
                    );
                    if h == INVALID_HANDLE_VALUE {
                        return;
                    }
                    ConnectNamedPipe(h, std::ptr::null_mut());
                    std::fs::File::from_raw_handle(h as _)
                };
                let mut text = String::new();
                let _ = (&pipe).take(64 * 1024).read_to_string(&mut text);
                drop(pipe);
                for line in text.lines() {
                    if let Some(loc) = line.strip_prefix("open\t") {
                        let _ = tx.send(Msg::Open(loc.to_owned()));
                    }
                }
                ctx.request_repaint();
            }
        })
        .expect("spawn ipc thread");
}
