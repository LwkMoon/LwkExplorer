//! Watches the open folder so the view updates by itself when files change,
//! whether LwkExplorer changed them or another app did.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use eframe::egui;

pub struct Watcher {
    stop: Arc<AtomicBool>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn watch(path: PathBuf, tab_uid: u64, tx: Sender<u64>, ctx: egui::Context) -> Watcher {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        };
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // file name, dir name, attributes, size, last write
        const FILTER: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10;
        let w = crate::fsx::wide(path.as_os_str());
        // SAFETY: the handle is used only on this thread and closed at the end.
        unsafe {
            let h = FindFirstChangeNotificationW(w.as_ptr(), 0, FILTER);
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                return;
            }
            while !flag.load(Ordering::Relaxed) {
                if WaitForSingleObject(h, 400) == 0 {
                    if flag.load(Ordering::Relaxed) || tx.send(tab_uid).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                    if FindNextChangeNotification(h) == 0 {
                        break;
                    }
                }
            }
            FindCloseChangeNotification(h);
        }
    });
    Watcher { stop }
}
