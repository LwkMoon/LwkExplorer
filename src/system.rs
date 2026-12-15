//! Making LwkExplorer the default file manager, and undoing it.
//!
//! Everything here is per user (HKEY_CURRENT_USER), needs no admin rights and
//! is fully reversible: "Restore Windows Explorer" deletes exactly the keys we
//! added and Windows goes back to its own behavior.
//!
//! What gets registered:
//! - Folders and drives: a default "open" verb pointing at LwkExplorer, so a
//!   double-clicked folder on the desktop or a folder opened by another app
//!   opens here.
//! - Win+E (and the File Explorer taskbar icon's "new window"): the command
//!   for the Home/This PC shell object.
//!
//! The registered path is a stable installed copy in
//! %LOCALAPPDATA%\Programs\LwkExplorer, so rebuilding or moving the download
//! never breaks folder opening.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, RRF_RT_REG_SZ,
};

use crate::fsx::wide;

const VERB: &str = "lwkexplorer";
const WIN_E_KEY: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("LwkExplorer"))
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join("LwkExplorer.exe"))
}

fn set_str(path: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let p = wide(path.as_ref());
    let n = name.map(|n| wide(n.as_ref()));
    let v = wide(value.as_ref());
    // SAFETY: valid null terminated strings; the key is closed before return.
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let r = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            p.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if r != ERROR_SUCCESS {
            return Err(format!("Could not write the registry ({r})"));
        }
        let r = RegSetValueExW(
            key,
            n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            0,
            REG_SZ,
            v.as_ptr() as *const u8,
            (v.len() * 2) as u32,
        );
        RegCloseKey(key);
        if r != ERROR_SUCCESS {
            return Err(format!("Could not write the registry ({r})"));
        }
    }
    Ok(())
}

fn get_str(path: &str, name: Option<&str>) -> Option<String> {
    let p = wide(path.as_ref());
    let n = name.map(|n| wide(n.as_ref()));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buffer and size describe the same allocation.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            p.as_ptr(),
            n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut size,
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Deletes a key we created, with everything under it.
fn delete_tree(path: &str) {
    let p = wide(path.as_ref());
    // SAFETY: deletes only keys under our own, fixed paths.
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, p.as_ptr());
    }
}

fn delete_value(path: &str, name: Option<&str>) {
    let p = wide(path.as_ref());
    let n = name.map(|n| wide(n.as_ref()));
    // SAFETY: valid strings.
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()));
    }
}

fn notify_shell() {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    // SAFETY: tells Explorer that associations changed.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}

/// Copies the running exe to the install folder (if it is not already the
/// installed copy) and returns the installed path.
pub fn install() -> Result<PathBuf, String> {
    let target = installed_exe().ok_or("LOCALAPPDATA is not set")?;
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    if !same_file(&current, &target) {
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        std::fs::copy(&current, &target).map_err(|e| {
            format!("Could not copy LwkExplorer to {} ({e}). If it is running from there, close it from the tray first.", target.display())
        })?;
    }
    create_start_menu_shortcut(&target);
    Ok(target)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Start menu entry, so LwkExplorer can be found by searching for it.
fn create_start_menu_shortcut(exe: &Path) {
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let lnk = PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\LwkExplorer.lnk");
    let _ = crate::shell::create_shortcut(&lnk, exe, "Fast file explorer");
}

fn command_for(exe: &Path, arg: &str) -> String {
    if arg.is_empty() { format!("\"{}\"", exe.display()) } else { format!("\"{}\" {arg}", exe.display()) }
}

/// Makes LwkExplorer open folders, drives and Win+E.
pub fn make_default() -> Result<PathBuf, String> {
    let exe = install()?;
    for class in ["Directory", "Drive"] {
        let base = format!(r"Software\Classes\{class}\shell");
        set_str(&format!(r"{base}\{VERB}"), None, "Open in LwkExplorer")?;
        set_str(&format!(r"{base}\{VERB}"), Some("Icon"), &format!("\"{}\"", exe.display()))?;
        set_str(&format!(r"{base}\{VERB}\command"), None, &command_for(&exe, "\"%1\""))?;
        set_str(&base, None, VERB)?;
    }
    let cmd = format!(r"{WIN_E_KEY}\shell\opennewwindow\command");
    set_str(&cmd, None, &command_for(&exe, ""))?;
    // An empty DelegateExecute makes Windows run our command instead of
    // Explorer's built in handler.
    set_str(&cmd, Some("DelegateExecute"), "")?;
    notify_shell();
    Ok(exe)
}

/// Puts everything back the way Windows had it.
pub fn restore_explorer() {
    for class in ["Directory", "Drive"] {
        let base = format!(r"Software\Classes\{class}\shell");
        if get_str(&base, None).as_deref() == Some(VERB) {
            delete_value(&base, None);
        }
        delete_tree(&format!(r"{base}\{VERB}"));
    }
    delete_tree(WIN_E_KEY);
    notify_shell();
}

/// True when folders currently open in LwkExplorer.
pub fn is_default() -> bool {
    get_str(r"Software\Classes\Directory\shell", None).as_deref() == Some(VERB)
        && get_str(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None).is_some()
}

pub fn set_start_with_windows(on: bool) -> Result<(), String> {
    if on {
        let exe = install()?;
        set_str(RUN_KEY, Some("LwkExplorer"), &command_for(&exe, "--background"))
    } else {
        delete_value(RUN_KEY, Some("LwkExplorer"));
        Ok(())
    }
}

pub fn starts_with_windows() -> bool {
    get_str(RUN_KEY, Some("LwkExplorer")).is_some()
}

/// Turns what Windows passes us into a folder, or None for "This PC".
/// Things we can't show (Control Panel, Recycle Bin, libraries) go back to
/// Windows Explorer so nothing is ever a dead end.
pub enum Target {
    ThisPc,
    Folder(PathBuf),
    /// A file: open its folder.
    FileIn(PathBuf),
    Explorer(String),
}

pub fn parse_target(arg: &str) -> Target {
    let a = arg.trim().trim_matches('"');
    if a.is_empty() {
        return Target::ThisPc;
    }
    let lower = a.to_ascii_lowercase();
    const THIS_PC: &str = "::{20d04fe0-3aea-1069-a2d8-08002b30309d}";
    const HOME: &str = "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}";
    if lower == THIS_PC || lower == HOME || lower == "shell:mycomputerfolder" {
        return Target::ThisPc;
    }
    if lower.starts_with("::") || lower.starts_with("shell:") {
        return Target::Explorer(a.to_owned());
    }
    let mut p = PathBuf::from(a);
    if a.len() == 2 && a.ends_with(':') {
        p = PathBuf::from(format!("{a}\\"));
    }
    if p.is_dir() {
        Target::Folder(p)
    } else if p.is_file() {
        Target::FileIn(p)
    } else {
        Target::Explorer(a.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_arguments_are_understood() {
        assert!(matches!(parse_target(""), Target::ThisPc));
        assert!(matches!(parse_target("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), Target::ThisPc));
        assert!(matches!(parse_target("::{645FF040-5081-101B-9F08-00AA002F954E}"), Target::Explorer(_)));
        assert!(matches!(parse_target("shell:RecycleBinFolder"), Target::Explorer(_)));
        let windir = std::env::var("WINDIR").unwrap();
        assert!(matches!(parse_target(&windir), Target::Folder(_)));
        assert!(matches!(parse_target(&format!("\"{windir}\"")), Target::Folder(_)));
        assert!(matches!(parse_target(&format!(r"{windir}\notepad.exe")), Target::FileIn(_)));
        assert!(matches!(parse_target("C:"), Target::Folder(_)));
    }
}

/// Hands something we can't show to Windows Explorer.
pub fn open_in_windows_explorer(arg: &str) {
    let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    let _ = std::process::Command::new(windir.join("explorer.exe")).arg(arg).spawn();
}
