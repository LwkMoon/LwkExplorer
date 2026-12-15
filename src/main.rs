#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bench;
mod config;
mod fsx;
mod glyph;
mod icons;
mod ops;
mod preview;
mod tab;
mod theme;
mod views;
mod watch;
mod widgets;
mod winshell;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

fn main() -> eframe::Result {
    bench::mark("main");
    // Never show "There is no disk in the drive" popups while probing drives.
    // SAFETY: plain Win32 call with constant flags.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0x0001 | 0x8000);
    }

    let start = std::env::args_os().nth(1).map(PathBuf::from).filter(|p| p.is_dir());

    let (pos, size) = initial_placement();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LwkExplorer")
            .with_app_id("LwkExplorer")
            .with_position(pos)
            .with_inner_size(size)
            .with_min_inner_size([520.0, 320.0])
            .with_icon(Arc::new(theme::app_icon())),
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    bench::mark("options ready");
    eframe::run_native("LwkExplorer", options, Box::new(move |cc| {
        bench::mark("window and GL ready");
        Ok(Box::new(app::App::new(cc, start)))
    }))
}

/// Centers the window on the desktop work area (the screen minus the
/// taskbar), using up to 85% of it. The process is not DPI aware yet at this
/// point, so Windows reports the work area in logical points, which is what
/// the viewport builder expects.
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
