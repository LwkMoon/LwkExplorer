//! Windows shell features through COM:
//! - the full Windows right-click menu ("Show more options": 7-Zip, WinRAR,
//!   VS Code, Send to, ...), on its own thread so slow menu extensions never
//!   freeze the window
//! - thumbnails from the Windows thumbnail cache (photos, videos, PDFs)
//! - .lnk shortcuts (read them, and create our Start menu entry)

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, IShellItemImageFactory, IShellLinkW, ILFindLastID,
    SHBindToParent, SHCreateItemFromParsingName, SHGetDesktopFolder, SHParseDisplayName, SIIGBF_THUMBNAILONLY,
    ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR};

fn hs(p: &Path) -> HSTRING {
    HSTRING::from(p.as_os_str())
}

fn com_init() {
    // SAFETY: per thread COM init; S_FALSE (already initialized) is fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

// ---------------------------------------------------------------------------
// Shortcuts

pub fn create_shortcut(lnk: &Path, target: &Path, description: &str) -> windows::core::Result<()> {
    com_init();
    // SAFETY: COM objects created and used on this thread only.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&hs(target))?;
        link.SetDescription(&HSTRING::from(description))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&hs(lnk), true)
    }
}

/// Where a .lnk points, without searching for moved targets (that can hang
/// on a disconnected network drive).
pub fn resolve_shortcut(lnk: &Path) -> Option<PathBuf> {
    com_init();
    // SAFETY: COM objects created and used on this thread only.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&hs(lnk), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        if len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }
}

// ---------------------------------------------------------------------------
// The Windows right-click menu

pub enum MenuRequest {
    /// Menu for these items (all in the same folder).
    Items(Vec<PathBuf>),
    /// Menu for the empty space of a folder (New, Paste, Open in Terminal...).
    Background(PathBuf),
}

const WM_SHOW_MENU: u32 = WM_APP + 2;

static QUEUE: Mutex<Vec<(MenuRequest, bool)>> = Mutex::new(Vec::new());
static HELPER: OnceLock<isize> = OnceLock::new();

thread_local! {
    static ACTIVE: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

/// Shows the Windows menu at the mouse. `extended` adds the hidden verbs
/// (like holding Shift in Explorer).
pub fn show_menu(req: MenuRequest, extended: bool) {
    start_menu_thread();
    QUEUE.lock().unwrap().push((req, extended));
    for _ in 0..200 {
        if let Some(&h) = HELPER.get() {
            // SAFETY: the helper window lives for the whole process.
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut _)), WM_SHOW_MENU, WPARAM(0), LPARAM(0));
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn start_menu_thread() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("lwk-shellmenu".into())
            .spawn(|| {
                com_init();
                // SAFETY: a private hidden window and a normal message loop.
                unsafe {
                    let class = HSTRING::from("LwkExplorerShellMenu");
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(menu_wndproc),
                        lpszClassName: PCWSTR(class.as_ptr()),
                        ..Default::default()
                    };
                    RegisterClassW(&wc);
                    let Ok(hwnd) = CreateWindowExW(
                        WS_EX_TOOLWINDOW,
                        PCWSTR(class.as_ptr()),
                        PCWSTR(class.as_ptr()),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        None,
                        None,
                    ) else {
                        return;
                    };
                    let _ = HELPER.set(hwnd.0 as isize);
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .expect("spawn shell menu thread");
    });
}

unsafe extern "system" fn menu_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: standard window procedure on the menu thread.
    unsafe {
        if msg == WM_SHOW_MENU {
            let reqs: Vec<(MenuRequest, bool)> = std::mem::take(&mut *QUEUE.lock().unwrap());
            for (req, extended) in reqs {
                let _ = run_menu(hwnd, req, extended);
            }
            return LRESULT(0);
        }
        // Submenus like "Send to" and "Open with" are drawn by the extension
        // itself; it needs to see these messages.
        if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
            let handled = ACTIVE.with(|a| {
                let a = a.borrow();
                let cm = a.as_ref()?;
                if let Ok(cm3) = cm.cast::<IContextMenu3>() {
                    let mut res = LRESULT(0);
                    if cm3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut res)).is_ok() {
                        return Some(res);
                    }
                } else if let Ok(cm2) = cm.cast::<IContextMenu2>() {
                    if cm2.HandleMenuMsg(msg, wparam, lparam).is_ok() {
                        return Some(LRESULT(0));
                    }
                }
                None
            });
            if let Some(r) = handled {
                return r;
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

struct Pidls(Vec<*mut ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for &p in &self.0 {
            // SAFETY: allocated by SHParseDisplayName.
            unsafe { CoTaskMemFree(Some(p as *const _)) };
        }
    }
}

fn parse(path: &Path) -> windows::core::Result<*mut ITEMIDLIST> {
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: out pointer is valid; freed by Pidls.
    unsafe { SHParseDisplayName(&hs(path), None, &mut pidl, 0, None)? };
    Ok(pidl)
}

/// Builds the Windows menu for a request without showing it. The pidls are
/// returned too: they must outlive the menu.
unsafe fn build_menu(
    hwnd: HWND,
    req: &MenuRequest,
    extended: bool,
) -> windows::core::Result<(IContextMenu, HMENU, Pidls)> {
    // SAFETY: COM calls on an STA thread.
    unsafe {
        let mut pidls = Pidls(Vec::new());
        let cm: IContextMenu = match req {
            MenuRequest::Items(paths) => {
                for p in paths {
                    pidls.0.push(parse(p)?);
                }
                if pidls.0.is_empty() {
                    return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG));
                }
                let parent: IShellFolder = SHBindToParent(pidls.0[0], None)?;
                let children: Vec<*const ITEMIDLIST> =
                    pidls.0.iter().map(|&p| ILFindLastID(p) as *const ITEMIDLIST).collect();
                parent.GetUIObjectOf(hwnd, &children, None)?
            }
            MenuRequest::Background(dir) => {
                pidls.0.push(parse(dir)?);
                let desktop = SHGetDesktopFolder()?;
                let folder: IShellFolder = desktop.BindToObject(pidls.0[0], None)?;
                folder.CreateViewObject(hwnd)?
            }
        };
        let menu = CreatePopupMenu()?;
        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags).ok()?;
        Ok((cm, menu, pidls))
    }
}

unsafe fn run_menu(hwnd: HWND, req: MenuRequest, extended: bool) -> windows::core::Result<()> {
    // SAFETY: COM calls on this STA thread; pidls outlive the menu.
    unsafe {
        let (cm, menu, _pidls) = build_menu(hwnd, &req, extended)?;
        ACTIVE.with(|a| *a.borrow_mut() = Some(cm.clone()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this the menu would not close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None);
        ACTIVE.with(|a| *a.borrow_mut() = None);
        let id = cmd.0;
        if id > 0 {
            let offset = (id - 1) as usize;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: 0x4000 /* CMIC_MASK_UNICODE */ | CMIC_MASK_PTINVOKE,
                hwnd,
                lpVerb: PCSTR(offset as *const u8),
                lpVerbW: PCWSTR(offset as *const u16),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: pt,
                ..Default::default()
            };
            let _ = cm.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO);
        }
        let _ = DestroyMenu(menu);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Taskbar progress (the green fill on the taskbar button while copying)

#[derive(Clone, Copy, PartialEq)]
pub enum TaskbarState {
    None,
    Progress(u64, u64),
    Paused(u64, u64),
    Busy,
}

thread_local! {
    static TASKBAR: RefCell<Option<windows::Win32::UI::Shell::ITaskbarList3>> = const { RefCell::new(None) };
}

/// Our main window: the visible top-level window of this process.
fn main_window() -> Option<HWND> {
    static FOUND: OnceLock<isize> = OnceLock::new();
    if let Some(&h) = FOUND.get() {
        return Some(HWND(h as *mut _));
    }
    struct Search(u32, isize);
    unsafe extern "system" fn each(h: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: `data` points at the Search on the caller's stack.
        unsafe {
            let s = &mut *(data.0 as *mut Search);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == s.0 && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                s.1 = h.0 as isize;
                return false.into();
            }
            true.into()
        }
    }
    let mut s = Search(std::process::id(), 0);
    // SAFETY: the callback only touches `s` during this call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Search as isize));
    }
    if s.1 == 0 {
        return None;
    }
    let _ = FOUND.set(s.1);
    Some(HWND(s.1 as *mut _))
}

/// Shows copy progress on the taskbar button. Call on the UI thread.
pub fn set_taskbar(state: TaskbarState) {
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
    };
    let Some(hwnd) = main_window() else { return };
    TASKBAR.with(|tb| {
        let mut tb = tb.borrow_mut();
        if tb.is_none() {
            com_init();
            // SAFETY: COM object used on this (UI) thread only.
            let list: Option<ITaskbarList3> = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok() };
            if let Some(l) = &list {
                // SAFETY: as above.
                if unsafe { l.HrInit() }.is_err() {
                    return;
                }
            }
            *tb = list;
        }
        let Some(list) = tb.as_ref() else { return };
        // SAFETY: valid window of this process.
        unsafe {
            let _ = match state {
                TaskbarState::None => list.SetProgressState(hwnd, TBPF_NOPROGRESS),
                TaskbarState::Busy => list.SetProgressState(hwnd, TBPF_INDETERMINATE),
                TaskbarState::Progress(done, total) => {
                    let _ = list.SetProgressState(hwnd, TBPF_NORMAL);
                    list.SetProgressValue(hwnd, done, total.max(1))
                }
                TaskbarState::Paused(done, total) => {
                    let _ = list.SetProgressState(hwnd, TBPF_PAUSED);
                    list.SetProgressValue(hwnd, done, total.max(1))
                }
            };
        }
    });
}

// ---------------------------------------------------------------------------
// Dragging files out to other apps

#[windows::core::implement(windows::Win32::System::Ole::IDropSource)]
struct DropSource;

impl windows::Win32::System::Ole::IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(
        &self,
        escape: windows::core::BOOL,
        keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, S_OK};
        use windows::Win32::System::SystemServices::MK_LBUTTON;
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: windows::Win32::System::Ole::DROPEFFECT) -> windows::core::HRESULT {
        windows::Win32::Foundation::DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub enum DragOut {
    Copied,
    Moved,
    Cancelled,
}

/// Hands the files to Windows drag and drop, so they can be dropped on the
/// desktop, Explorer, a chat window, an email... Blocks until the drop ends.
/// Call on the UI thread.
pub fn drag_out(paths: &[PathBuf]) -> DragOut {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT, DoDragDrop, IDropSource};
    use windows::Win32::UI::Shell::SHCreateDataObject;
    let Some(parent) = paths.first().and_then(|p| p.parent()) else { return DragOut::Cancelled };
    // SAFETY: COM on the UI thread (OLE is initialized by the window); pidls
    // live until the drag has ended.
    unsafe {
        let mut pidls = Pidls(Vec::new());
        let Ok(folder) = parse(parent) else { return DragOut::Cancelled };
        pidls.0.push(folder);
        for p in paths {
            match parse(p) {
                Ok(id) => pidls.0.push(id),
                Err(_) => return DragOut::Cancelled,
            }
        }
        let children: Vec<*const ITEMIDLIST> = pidls.0[1..].iter().map(|&p| ILFindLastID(p) as *const ITEMIDLIST).collect();
        let Ok(data) = SHCreateDataObject::<_, IDataObject>(Some(folder as *const _), Some(&children), None) else {
            return DragOut::Cancelled;
        };
        let source: IDropSource = DropSource.into();
        let mut effect = DROPEFFECT(0);
        let hr = DoDragDrop(&data, &source, DROPEFFECT(1 | 2 | 4), &mut effect);
        if hr != windows::Win32::Foundation::DRAGDROP_S_DROP {
            DragOut::Cancelled
        } else if effect.0 & 2 != 0 {
            DragOut::Moved
        } else {
            DragOut::Copied
        }
    }
}

// ---------------------------------------------------------------------------
// Thumbnails

pub struct Thumb {
    pub path: PathBuf,
    pub size: i32,
    pub image: Option<egui::ColorImage>,
}

/// A worker that asks Windows for thumbnails. Windows keeps its own thumbnail
/// cache on disk, so folders seen before come back fast. Newest requests are
/// served first, so scrolling quickly doesn't queue up old work.
pub fn spawn_thumbnailer(ctx: egui::Context) -> (Sender<(PathBuf, i32)>, Receiver<Thumb>) {
    let (req_tx, req_rx) = channel::<(PathBuf, i32)>();
    let (res_tx, res_rx) = channel();
    std::thread::Builder::new()
        .name("lwk-thumbs".into())
        .spawn(move || {
            com_init();
            let mut stack: Vec<(PathBuf, i32)> = Vec::new();
            loop {
                if stack.is_empty() {
                    match req_rx.recv() {
                        Ok(r) => stack.push(r),
                        Err(_) => return,
                    }
                }
                stack.extend(req_rx.try_iter());
                // Keep only the newest few hundred; old ones scrolled away.
                if stack.len() > 300 {
                    stack.drain(..stack.len() - 300);
                }
                let Some((path, size)) = stack.pop() else { continue };
                let image = thumbnail(&path, size);
                if res_tx.send(Thumb { path, size, image }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        })
        .expect("spawn thumbnail thread");
    (req_tx, res_rx)
}

fn thumbnail(path: &Path, size: i32) -> Option<egui::ColorImage> {
    // SAFETY: COM and GDI calls on this thread; the bitmap is deleted below.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&hs(path), None).ok()?;
        let hbm: HBITMAP = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_THUMBNAILONLY).ok()?;
        let result = bitmap_to_image(hbm);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        result
    }
}

unsafe fn bitmap_to_image(hbm: HBITMAP) -> Option<egui::ColorImage> {
    // SAFETY: reads the bitmap into a buffer sized from its own header.
    unsafe {
        let mut bmp = BITMAP::default();
        if GetObjectW(HGDIOBJ(hbm.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bmp as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bmp.bmWidth, bmp.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        // BGRA (premultiplied) to RGBA. Many thumbnails have no alpha at all.
        let opaque = buf.chunks_exact(4).all(|p| p[3] == 0);
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            if opaque {
                px[3] = 255;
            }
        }
        Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names of the top level entries of a Windows menu.
    fn menu_names(menu: HMENU) -> Vec<String> {
        // SAFETY: reads strings from a menu we own.
        unsafe {
            let n = GetMenuItemCount(Some(menu));
            (0..n)
                .filter_map(|i| {
                    let mut buf = [0u16; 256];
                    let len = GetMenuStringW(menu, i as u32, Some(&mut buf), MF_BYPOSITION);
                    (len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]).replace('&', ""))
                })
                .collect()
        }
    }

    #[test]
    fn windows_menu_for_a_file_has_its_usual_entries() {
        com_init();
        let file = std::env::temp_dir().join(format!("lwk-menu-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        // SAFETY: test thread is STA after com_init.
        let names = unsafe {
            let (_cm, menu, _p) = build_menu(HWND::default(), &MenuRequest::Items(vec![file.clone()]), false).unwrap();
            let names = menu_names(menu);
            let _ = DestroyMenu(menu);
            names
        };
        let _ = std::fs::remove_file(&file);
        let all = names.join(" | ").to_lowercase();
        assert!(names.len() > 3, "menu: {all}");
        assert!(all.contains("open") && all.contains("properties"), "menu: {all}");
    }

    #[test]
    fn windows_menu_for_folder_background_has_new_and_properties() {
        com_init();
        let dir = std::env::temp_dir();
        // SAFETY: test thread is STA after com_init.
        let names = unsafe {
            let (_cm, menu, _p) = build_menu(HWND::default(), &MenuRequest::Background(dir), false).unwrap();
            let names = menu_names(menu);
            let _ = DestroyMenu(menu);
            names
        };
        let all = names.join(" | ").to_lowercase();
        assert!(all.contains("new") && all.contains("properties"), "menu: {all}");
    }

    #[test]
    fn taskbar_progress_object_initializes() {
        use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
        com_init();
        // SAFETY: COM object used on the test thread only.
        unsafe {
            let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).unwrap();
            list.HrInit().unwrap();
        }
    }

    #[test]
    fn shortcuts_round_trip() {
        let lnk = std::env::temp_dir().join(format!("lwk-link-{}.lnk", std::process::id()));
        let target = std::env::temp_dir();
        create_shortcut(&lnk, &target, "test").unwrap();
        let back = resolve_shortcut(&lnk).unwrap();
        let _ = std::fs::remove_file(&lnk);
        assert_eq!(back.canonicalize().unwrap(), target.canonicalize().unwrap());
    }

    #[test]
    fn photos_get_real_thumbnails() {
        com_init();
        let windir = std::env::var("WINDIR").unwrap();
        let img = PathBuf::from(windir).join(r"Web\Wallpaper\Windows\img0.jpg");
        if !img.exists() {
            return;
        }
        let t = thumbnail(&img, 96).expect("thumbnail");
        let [w, h] = t.resolution();
        assert!(w > 0 && h > 0 && w <= 96 && h <= 96, "{w}x{h}");
    }
}

/// Puts the logo embedded in the exe (resource 1, see build.rs) on the main
/// window at the sizes Windows asks for, so the taskbar button shows it.
/// Returns false until the window exists.
pub fn apply_window_icon() -> bool {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON,
        SendMessageW, WM_SETICON,
    };
    let Some(h) = main_window() else { return false };
    // SAFETY: loads icons from our own module and hands them to our own
    // window; Windows keeps them for the life of the process.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let s = GetSystemMetrics(metric);
            let icon = LoadImageW(module, 1 as *const u16, IMAGE_ICON, s, s, LR_DEFAULTCOLOR);
            if !icon.is_null() {
                SendMessageW(h.0 as _, WM_SETICON, which as usize, icon as isize);
            }
        }
    }
    true
}
