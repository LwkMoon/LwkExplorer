//! Notification area (tray) icon while LwkExplorer keeps running in the
//! background. Click it to open a window, right-click for Open / Quit.

use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use eframe::egui;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub enum Msg {
    Show,
    Quit,
}

const CALLBACK: u32 = WM_APP + 1;
const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;

struct Shared {
    tx: Sender<Msg>,
    ctx: egui::Context,
    taskbar_created: u32,
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
static HWND_CELL: OnceLock<usize> = OnceLock::new();

fn send(msg: Msg) {
    if let Some(s) = SHARED.get() {
        let s = s.lock().unwrap();
        let _ = s.tx.send(msg);
        s.ctx.request_repaint();
    }
}

/// Starts the tray icon on its own thread (it needs a message loop).
pub fn start(tx: Sender<Msg>, ctx: egui::Context) {
    std::thread::Builder::new()
        .name("lwk-tray".into())
        .spawn(move || {
            // SAFETY: registers a private window class and runs a standard
            // message loop on this thread.
            unsafe {
                let taskbar_created = RegisterWindowMessageW(crate::fsx::wide("TaskbarCreated".as_ref()).as_ptr());
                let _ = SHARED.set(Mutex::new(Shared { tx, ctx, taskbar_created }));
                let class = crate::fsx::wide("LwkExplorerTray".as_ref());
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wndproc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: std::ptr::null_mut(),
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class.as_ptr(),
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return;
                }
                let _ = HWND_CELL.set(hwnd as usize);
                add_icon(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                remove_icon(hwnd);
            }
        })
        .expect("spawn tray thread");
}

/// Shows a notification bubble from the tray icon (if it is running).
pub fn notify(title: &str, text: &str) {
    use windows_sys::Win32::UI::Shell::{NIF_INFO, NIIF_INFO, NIM_MODIFY};
    let Some(&h) = HWND_CELL.get() else { return };
    // SAFETY: modifies our own icon; strings are copied into fixed buffers.
    unsafe {
        let mut nid = icon_data(h as HWND);
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        let t: Vec<u16> = title.encode_utf16().take(63).collect();
        nid.szInfoTitle[..t.len()].copy_from_slice(&t);
        let b: Vec<u16> = text.encode_utf16().take(255).collect();
        nid.szInfo[..b.len()].copy_from_slice(&b);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Removes the icon (call before the process exits).
pub fn stop() {
    if let Some(&h) = HWND_CELL.get() {
        // SAFETY: the window belongs to the tray thread; WM_CLOSE ends its loop.
        unsafe {
            remove_icon(h as HWND);
            PostMessageW(h as HWND, WM_CLOSE, 0, 0);
        }
    }
}

unsafe fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: zeroed POD struct filled with valid values below.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

unsafe fn add_icon(hwnd: HWND) {
    // SAFETY: valid window handle and a freshly created icon.
    unsafe {
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = CALLBACK;
        nid.hIcon = make_icon();
        let tip: Vec<u16> = "LwkExplorer".encode_utf16().collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

unsafe fn remove_icon(hwnd: HWND) {
    // SAFETY: same identity as when added.
    unsafe {
        let nid = icon_data(hwnd);
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Builds an HICON from the same logo the window uses.
unsafe fn make_icon() -> HICON {
    let icon = crate::theme::app_icon_sized(32);
    let (w, h) = (icon.width as i32, icon.height as i32);
    // Windows wants BGRA.
    let mut bgra = icon.rgba.clone();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let and_mask = vec![0u8; (h * ((w + 15) / 16 * 2)) as usize];
    // SAFETY: buffers are sized for a 32x32, 32 bits per pixel icon.
    unsafe { CreateIcon(std::ptr::null_mut(), w, h, 1, 32, and_mask.as_ptr(), bgra.as_ptr()) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: standard window procedure; all calls use this window's handle.
    unsafe {
        if msg == CALLBACK {
            match lparam as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => send(Msg::Show),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let menu = CreatePopupMenu();
                    AppendMenuW(menu, MF_STRING, CMD_OPEN, crate::fsx::wide("Open LwkExplorer".as_ref()).as_ptr());
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(menu, MF_STRING, CMD_QUIT, crate::fsx::wide("Quit".as_ref()).as_ptr());
                    let mut pt = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    // Needed so the menu closes when clicking elsewhere.
                    SetForegroundWindow(hwnd);
                    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
                    DestroyMenu(menu);
                    match cmd as usize {
                        CMD_OPEN => send(Msg::Show),
                        CMD_QUIT => send(Msg::Quit),
                        _ => {}
                    }
                }
                _ => {}
            }
            return 0;
        }
        if let Some(s) = SHARED.get() {
            // Explorer restarted: put the icon back.
            if msg == s.lock().unwrap().taskbar_created {
                add_icon(hwnd);
                return 0;
            }
        }
        if msg == WM_CLOSE {
            DestroyWindow(hwnd);
            return 0;
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
