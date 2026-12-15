//! Startup timing. With LWK_BENCH=<file path> the app records checkpoints,
//! measured from the moment Windows created the process, and writes them to
//! that file when it closes.

use std::sync::Mutex;

static MARKS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

pub fn enabled() -> bool {
    std::env::var_os("LWK_BENCH").is_some()
}

/// Milliseconds since this process was created.
pub fn since_start_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut a, mut b, mut c, mut now) = (z(), z(), z(), z(), z());
    // SAFETY: all pointers are to local FILETIME values.
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut a, &mut b, &mut c);
        GetSystemTimePreciseAsFileTime(&mut now);
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64;
    (t(now) - t(created)) / 10_000.0
}

pub fn mark(label: &'static str) {
    if enabled() {
        if let Ok(mut m) = MARKS.lock() {
            m.push((label, since_start_ms()));
        }
    }
}

pub fn write_report() {
    let Some(path) = std::env::var_os("LWK_BENCH") else { return };
    let Ok(marks) = MARKS.lock() else { return };
    let text: String = marks.iter().map(|(l, ms)| format!("{ms:8.1} ms  {l}\n")).collect();
    let _ = std::fs::write(path, text);
}
