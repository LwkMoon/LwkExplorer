//! Embeds the app icon (assets/LwkExplorer.ico) in the exe, so the file, the
//! Start menu, pinned taskbar buttons and Alt+Tab all show the logo.
//! Needs rc.exe from the Windows SDK; without it the build still works, the
//! exe just has no icon of its own.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/LwkExplorer.ico");
    println!("cargo:rerun-if-changed=assets/LwkExplorer.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found, building without an embedded icon");
        return;
    };
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("LwkExplorer.res");
    let ok = Command::new(&rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("assets/LwkExplorer.rc")
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        println!("cargo:warning=rc.exe failed, building without an embedded icon");
    }
}

/// rc.exe on PATH, or the newest one in the Windows 10/11 SDK.
fn find_rc() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "arm64" } else { "x64" };
    let roots = [std::env::var("ProgramFiles(x86)").ok(), std::env::var("ProgramFiles").ok()];
    let mut found: Vec<PathBuf> = roots
        .into_iter()
        .flatten()
        .map(|r| Path::new(&r).join("Windows Kits").join("10").join("bin"))
        .filter_map(|bin| std::fs::read_dir(bin).ok())
        .flatten()
        .flatten()
        .map(|e| e.path().join(arch).join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}
