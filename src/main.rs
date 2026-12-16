#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bench;
mod bulk;
mod config;
mod fsx;
mod glyph;
mod icons;
mod instance;
mod log;
mod ops;
mod palette;
mod preview;
mod shell;
mod system;
mod tab;
mod theme;
mod tray;
mod views;
mod watch;
mod widgets;
mod winshell;

use std::sync::Arc;

use eframe::egui;

/// How this process was started.
pub struct Launch {
    /// What to open: a folder, a file (open its folder), or "" for This PC.
    pub target: String,
    /// Start hidden in the tray (used by "Start with Windows").
    pub background: bool,
    /// This process is the main instance and serves requests from later ones.
    pub serve: bool,
    /// --search <text>: start with a search of the target folder.
    pub search: Option<String>,
}

fn main() -> eframe::Result {
    bench::mark("main");
    // Never show "There is no disk in the drive" popups while probing drives.
    // SAFETY: plain Win32 call with constant flags.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0x0001 | 0x8000);
    }

    log::install_panic_hook();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let flag = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    let background = flag("--background");
    let new_window = flag("--new-window");
    let search_at = args.iter().position(|a| a.eq_ignore_ascii_case("--search"));
    let search = search_at.and_then(|i| args.get(i + 1)).cloned();
    let target = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && search_at.is_none_or(|s| *i != s + 1))
        .map(|(_, a)| a.clone())
        .unwrap_or_default();

    // Command line switches for scripts and installers. They print nothing
    // (this is a windowed app); the exit code says whether it worked.
    if flag("--make-default") {
        std::process::exit(if system::make_default().is_ok() { 0 } else { 1 });
    }
    if flag("--restore-explorer") {
        system::restore_explorer();
        std::process::exit(if system::is_default() { 1 } else { 0 });
    }

    // Control Panel, Recycle Bin and other special places go to Windows
    // Explorer, so nothing ever ends up as a dead end.
    if let system::Target::Explorer(s) = system::parse_target(&target) {
        system::open_in_windows_explorer(&s);
        return Ok(());
    }

    // Already running? Hand the request over and quit. No window, no GPU
    // setup: this is what makes Win+E and folder opens instant.
    let independent = new_window || bench::enabled() || std::env::var_os("LWK_SNAPSHOT").is_some();
    let primary = independent || instance::claim_primary();
    if !primary && instance::forward(&target) {
        return Ok(());
    }

    let (mut pos, mut size) = initial_placement();
    // Reopen where it was last time, if that is still on screen.
    let saved = config::Config::load();
    if let Some([x, y, w, h]) = saved.window {
        let work = initial_work_area();
        let visible = x + 80.0 < work.max.x && y + 20.0 < work.max.y && x + w > work.min.x + 80.0 && y >= work.min.y - 10.0;
        if visible && w >= 520.0 && h >= 320.0 {
            pos = egui::pos2(x, y);
            size = egui::vec2(w, h);
        }
    }
    // Development aid for snapshots: LWK_SIZE=1200x1000.
    if let Some((w, h)) = std::env::var("LWK_SIZE").ok().and_then(|s| s.split_once('x').map(|(a, b)| (a.parse().ok(), b.parse().ok()))) {
        if let (Some(w), Some(h)) = (w, h) {
            size = egui::vec2(w, h);
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LwkExplorer")
            .with_app_id("LwkExplorer")
            .with_position(pos)
            .with_inner_size(size)
            .with_min_inner_size([520.0, 320.0])
            .with_visible(!background)
            .with_maximized(saved.maximized)
            .with_icon(Arc::new(theme::app_icon())),
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    log::write(&format!("start {} {}", env!("CARGO_PKG_VERSION"), args.join(" ")));
    let launch = Launch { target, background, serve: primary && !independent, search };
    bench::mark("options ready");
    let result = eframe::run_native("LwkExplorer", options, Box::new(move |cc| {
        bench::mark("window and GL ready");
        Ok(Box::new(app::App::new(cc, launch)))
    }));
    match &result {
        Ok(()) => log::write("exit"),
        Err(e) => log::write(&format!("exit with error: {e}")),
    }
    result
}

/// Centers the window on the desktop work area (the screen minus the
/// taskbar), using up to 85% of it. The process is not DPI aware yet at this
/// point, so Windows reports the work area in logical points, which is what
/// the viewport builder expects.
/// The desktop work area (screen minus taskbar) in logical points.
fn initial_work_area() -> egui::Rect {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut r = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    // SAFETY: SPI_GETWORKAREA writes one RECT into the pointer we pass.
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0);
    }
    egui::Rect::from_min_max(egui::pos2(r.left as f32, r.top as f32), egui::pos2(r.right as f32, r.bottom as f32))
}

fn initial_placement() -> (egui::Pos2, egui::Vec2) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut r = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    // SAFETY: SPI_GETWORKAREA writes one RECT into the pointer we pass.
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0);
    }
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let size = egui::vec2((w * 0.85).min(1200.0), (h * 0.85).min(760.0) - 32.0);
    let pos = egui::pos2(r.left as f32 + (w - size.x) / 2.0, r.top as f32 + (h - size.y - 32.0) / 2.0);
    (pos, size)
}
