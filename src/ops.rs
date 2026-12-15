//! Copy and move engine.
//!
//! Jobs run one after another on a single worker thread. On a hard drive two
//! copies at once make the disk head jump back and forth between them, which
//! is a big part of why Explorer gets slow; one at a time is faster overall.
//! Files are copied with CopyFileExW (the same kernel path Explorer uses
//! underneath), large files without the OS cache so they don't push everything
//! else out of memory.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::winshell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Copy,
    Move,
    Delete,
    /// Pack the sources into the zip file at dest.
    Compress,
    /// Unpack the single source archive into the folder dest.
    Extract,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Queued,
    Scanning,
    Running,
    Done,
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Clone)]
pub struct ConflictAsk {
    pub name: String,
    pub dest_dir: PathBuf,
    pub src_size: u64,
    pub dst_size: u64,
    pub src_time: u64,
    pub dst_time: u64,
}

#[derive(Default)]
pub struct Progress {
    pub phase: Option<Phase>,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_files: u64,
    pub done_files: u64,
    pub current: String,
    pub speed: f64,
    pub errors: Vec<String>,
    pub ask: Option<ConflictAsk>,
    /// Top level (from, to) pairs that finished, used for undo.
    pub results: Vec<(PathBuf, PathBuf)>,
    pub finished: Option<Instant>,
    speed_mark: Option<(Instant, u64)>,
}

impl Progress {
    pub fn phase(&self) -> Phase {
        self.phase.unwrap_or(Phase::Queued)
    }

    pub fn eta(&self) -> Option<Duration> {
        if self.speed < 1.0 || self.total_bytes <= self.done_bytes {
            return None;
        }
        Some(Duration::from_secs_f64((self.total_bytes - self.done_bytes) as f64 / self.speed))
    }

    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            self.done_bytes as f32 / self.total_bytes as f32
        } else if self.total_files > 0 {
            self.done_files as f32 / self.total_files as f32
        } else {
            0.0
        }
    }
}

pub struct Job {
    pub id: u64,
    pub kind: Kind,
    pub dest: PathBuf,
    pub count: usize,
    pub first_name: String,
    pub progress: Arc<Mutex<Progress>>,
    pub paused: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
    answer: Sender<(Choice, bool)>,
    pub undo_taken: bool,
    pub dismissed: bool,
    pub submitted: Instant,
    /// The finish notification was handled.
    pub announced: bool,
}

impl Job {
    pub fn title(&self) -> String {
        let what = if self.count == 1 { format!("\"{}\"", self.first_name) } else { format!("{} items", self.count) };
        let to = self.dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.dest.display().to_string());
        match self.kind {
            Kind::Copy => format!("Copying {what} to {to}"),
            Kind::Move => format!("Moving {what} to {to}"),
            Kind::Delete => format!("Deleting {what}"),
            Kind::Compress => format!("Compressing {what} to {to}"),
            Kind::Extract => format!("Extracting {what} to {to}"),
        }
    }
}

struct Work {
    kind: Kind,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    progress: Arc<Mutex<Progress>>,
    paused: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    answers: Receiver<(Choice, bool)>,
}

pub struct Engine {
    pub jobs: Vec<Job>,
    queue: Sender<Work>,
    next_id: u64,
}

impl Engine {
    pub fn new(ctx: egui::Context) -> Self {
        let (queue, rx) = channel::<Work>();
        std::thread::Builder::new()
            .name("lwk-ops".into())
            .spawn(move || {
                for work in rx {
                    run(work, &ctx);
                }
            })
            .expect("spawn file operation thread");
        Self { jobs: Vec::new(), queue, next_id: 1 }
    }

    pub fn submit(&mut self, kind: Kind, sources: Vec<PathBuf>, dest: PathBuf) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let progress = Arc::new(Mutex::new(Progress::default()));
        let paused = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let (answer, answers) = channel();
        let first_name =
            sources.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.jobs.push(Job {
            id,
            kind,
            dest: dest.clone(),
            count: sources.len(),
            first_name,
            progress: progress.clone(),
            paused: paused.clone(),
            cancel: cancel.clone(),
            answer,
            undo_taken: false,
            dismissed: false,
            submitted: Instant::now(),
            announced: false,
        });
        let _ = self.queue.send(Work { kind, sources, dest, progress, paused, cancel, answers });
        id
    }

    pub fn answer(&self, id: u64, choice: Choice, all: bool) {
        if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
            j.progress.lock().unwrap().ask = None;
            let _ = j.answer.send((choice, all));
        }
    }

    pub fn busy(&self) -> bool {
        self.jobs.iter().any(|j| matches!(j.progress.lock().unwrap().phase(), Phase::Queued | Phase::Scanning | Phase::Running))
    }

    /// Drops finished jobs a few seconds after they end (kept if they had errors
    /// until the user dismisses them).
    pub fn cleanup(&mut self) {
        self.jobs.retain(|j| {
            if j.dismissed {
                return false;
            }
            let p = j.progress.lock().unwrap();
            match p.finished {
                Some(t) => !p.errors.is_empty() || t.elapsed() < Duration::from_secs(4),
                None => true,
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Worker

enum Step {
    MkDir(PathBuf),
    /// Whole item moved by renaming it (same drive).
    Rename(PathBuf, PathBuf),
    File { src: PathBuf, dst: PathBuf, size: u64, time: u64 },
    RemoveDir(PathBuf),
}

fn run(w: Work, ctx: &egui::Context) {
    let set = |f: &dyn Fn(&mut Progress)| {
        f(&mut w.progress.lock().unwrap());
        ctx.request_repaint();
    };
    set(&|p| p.phase = Some(Phase::Scanning));

    if w.kind == Kind::Delete {
        return run_delete(&w, ctx);
    }
    if matches!(w.kind, Kind::Compress | Kind::Extract) {
        return run_archive(&w, ctx);
    }

    let mut steps = Vec::new();
    let mut tops = Vec::new();
    let (mut total_bytes, mut total_files) = (0u64, 0u64);
    let mut errors = Vec::new();

    for src in &w.sources {
        if w.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(name) = src.file_name() else { continue };
        let meta = match std::fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(e) => {
                errors.push(format!("{}: {e}", src.display()));
                continue;
            }
        };
        let is_dir = meta.is_dir();
        let mut dst = w.dest.join(name);
        if src.parent() == Some(w.dest.as_path()) {
            if w.kind == Kind::Move {
                continue; // moving into the folder it is already in
            }
            dst = w.dest.join(winshell::copy_name(&w.dest, &name.to_string_lossy(), is_dir));
        }
        if is_dir && w.dest.starts_with(src) {
            errors.push(format!("Can't put \"{}\" inside itself", name.to_string_lossy()));
            continue;
        }
        if w.kind == Kind::Move && winshell::same_volume(src, &w.dest) && !dst.exists() {
            steps.push(Step::Rename(src.clone(), dst.clone()));
            total_files += 1;
            tops.push((src.clone(), dst));
            continue;
        }
        if is_dir {
            let mut dirs = Vec::new();
            scan(src, &dst, &mut steps, &mut dirs, &mut total_bytes, &mut total_files, &w, &mut errors);
            if w.kind == Kind::Move {
                for d in dirs.into_iter().rev() {
                    steps.push(Step::RemoveDir(d));
                }
            }
        } else {
            use std::os::windows::fs::MetadataExt;
            total_bytes += meta.len();
            total_files += 1;
            steps.push(Step::File { src: src.clone(), dst: dst.clone(), size: meta.len(), time: meta.last_write_time() });
        }
        tops.push((src.clone(), dst));
        let (b, f) = (total_bytes, total_files);
        set(&|p| {
            p.total_bytes = b;
            p.total_files = f;
        });
    }

    {
        let mut p = w.progress.lock().unwrap();
        p.total_bytes = total_bytes;
        p.total_files = total_files;
        p.errors = errors;
        p.phase = Some(Phase::Running);
        p.speed_mark = Some((Instant::now(), 0));
    }
    ctx.request_repaint();

    let mut remembered: Option<Choice> = None;
    let mut done_bytes = 0u64;
    let mut skipped: Vec<PathBuf> = Vec::new();

    for step in steps {
        if w.cancel.load(Ordering::Relaxed) {
            break;
        }
        while w.paused.load(Ordering::Relaxed) && !w.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(80));
        }
        match step {
            Step::MkDir(d) => {
                if let Err(e) = std::fs::create_dir_all(&d) {
                    push_err(&w, format!("{}: {e}", d.display()));
                }
            }
            Step::Rename(src, dst) => {
                set_current(&w, &src);
                if let Err(e) = std::fs::rename(&src, &dst) {
                    push_err(&w, format!("{}: {e}", src.display()));
                }
                w.progress.lock().unwrap().done_files += 1;
            }
            Step::File { src, mut dst, size, time } => {
                set_current(&w, &src);
                if let Ok(existing) = std::fs::metadata(&dst) {
                    let choice = match remembered {
                        Some(c) => c,
                        None => {
                            use std::os::windows::fs::MetadataExt;
                            let ask = ConflictAsk {
                                name: dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                                dest_dir: dst.parent().map(Path::to_path_buf).unwrap_or_default(),
                                src_size: size,
                                dst_size: existing.len(),
                                src_time: time,
                                dst_time: existing.last_write_time(),
                            };
                            match ask_user(&w, ask, ctx) {
                                Some((c, all)) => {
                                    if all {
                                        remembered = Some(c);
                                    }
                                    c
                                }
                                None => break, // cancelled while asking
                            }
                        }
                    };
                    match choice {
                        Choice::Skip => {
                            done_bytes += size;
                            skipped.push(src.clone());
                            let mut p = w.progress.lock().unwrap();
                            p.done_bytes = done_bytes;
                            p.done_files += 1;
                            continue;
                        }
                        Choice::KeepBoth => {
                            let dir = dst.parent().map(Path::to_path_buf).unwrap_or_default();
                            let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let (stem, ext) = winshell::split_ext(&name, false);
                            dst = dir.join(winshell::unique_name(&dir, stem, ext));
                        }
                        Choice::Replace => {}
                    }
                }
                let moved_fast = w.kind == Kind::Move && winshell::same_volume(&src, &dst) && std::fs::rename(&src, &dst).is_ok();
                if !moved_fast {
                    match copy_file(&src, &dst, size, done_bytes, &w, ctx) {
                        Ok(()) => {
                            if w.kind == Kind::Move {
                                if let Err(e) = winshell::delete_permanently(&src) {
                                    push_err(&w, format!("Copied but could not remove {}: {e}", src.display()));
                                }
                            }
                        }
                        Err(e) => {
                            if !w.cancel.load(Ordering::Relaxed) {
                                push_err(&w, format!("{}: {e}", src.display()));
                            }
                        }
                    }
                }
                done_bytes += size;
                let mut p = w.progress.lock().unwrap();
                p.done_bytes = done_bytes;
                p.done_files += 1;
            }
            Step::RemoveDir(d) => {
                // Only removes it if everything inside was moved out.
                let _ = std::fs::remove_dir(&d);
            }
        }
        ctx.request_repaint();
    }

    let cancelled = w.cancel.load(Ordering::Relaxed);
    let mut p = w.progress.lock().unwrap();
    p.phase = Some(if cancelled { Phase::Cancelled } else { Phase::Done });
    p.finished = Some(Instant::now());
    p.results = if cancelled { Vec::new() } else { tops };
    p.current.clear();
    drop(p);
    ctx.request_repaint();
    ctx.request_repaint_after(Duration::from_millis(4100));
}

#[allow(clippy::too_many_arguments)]
fn scan(
    src: &Path,
    dst: &Path,
    steps: &mut Vec<Step>,
    dirs: &mut Vec<PathBuf>,
    bytes: &mut u64,
    files: &mut u64,
    w: &Work,
    errors: &mut Vec<String>,
) {
    use std::os::windows::fs::MetadataExt;
    if w.cancel.load(Ordering::Relaxed) {
        return;
    }
    steps.push(Step::MkDir(dst.to_path_buf()));
    dirs.push(src.to_path_buf());
    let rd = match std::fs::read_dir(src) {
        Ok(r) => r,
        Err(e) => {
            errors.push(format!("{}: {e}", src.display()));
            return;
        }
    };
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let s = e.path();
        let d = dst.join(e.file_name());
        // Junctions and symlinks are not followed: copying through them can loop.
        if meta.file_attributes() & 0x400 != 0 {
            errors.push(format!("Skipped link {}", s.display()));
            continue;
        }
        if meta.is_dir() {
            scan(&s, &d, steps, dirs, bytes, files, w, errors);
        } else {
            *bytes += meta.len();
            *files += 1;
            steps.push(Step::File { src: s, dst: d, size: meta.len(), time: meta.last_write_time() });
        }
    }
    let mut p = w.progress.lock().unwrap();
    p.total_bytes = *bytes;
    p.total_files = *files;
    p.current = src.display().to_string();
}

/// Zip and unzip with the tar.exe that ships with Windows 10 and 11 (it reads
/// zip, 7z, rar, tar and gz, and writes zip). No extra download needed.
fn run_archive(w: &Work, ctx: &egui::Context) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    {
        let mut p = w.progress.lock().unwrap();
        p.phase = Some(Phase::Running);
        p.total_files = 1;
        p.current = w.sources.first().and_then(|s| s.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    }
    ctx.request_repaint();
    let tar = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join(r"System32\tar.exe");
    let mut cmd = std::process::Command::new(&tar);
    cmd.creation_flags(CREATE_NO_WINDOW);
    match w.kind {
        Kind::Compress => {
            let dir = w.sources.first().and_then(|s| s.parent()).map(Path::to_path_buf).unwrap_or_default();
            cmd.arg("-a").arg("-c").arg("-f").arg(&w.dest).arg("-C").arg(&dir);
            for s in &w.sources {
                if let Some(n) = s.file_name() {
                    cmd.arg(n);
                }
            }
        }
        _ => {
            if let Err(e) = std::fs::create_dir_all(&w.dest) {
                push_err(w, format!("{}: {e}", w.dest.display()));
            }
            cmd.arg("-x").arg("-f").arg(&w.sources[0]).arg("-C").arg(&w.dest);
        }
    }
    let result = match cmd.spawn() {
        Ok(mut child) => loop {
            if w.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                if w.kind == Kind::Compress {
                    let _ = std::fs::remove_file(&w.dest);
                }
                break Ok(());
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break Ok(()),
                Ok(Some(status)) => break Err(format!("tar.exe stopped with {status}")),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => break Err(e.to_string()),
            }
        },
        Err(e) => Err(format!("Could not start {}: {e}", tar.display())),
    };
    if let Err(e) = result {
        push_err(w, e);
    }
    let mut p = w.progress.lock().unwrap();
    p.done_files = 1;
    p.phase = Some(if w.cancel.load(Ordering::Relaxed) { Phase::Cancelled } else { Phase::Done });
    p.finished = Some(Instant::now());
    p.current.clear();
    drop(p);
    ctx.request_repaint();
    ctx.request_repaint_after(Duration::from_millis(4100));
}

fn run_delete(w: &Work, ctx: &egui::Context) {
    {
        let mut p = w.progress.lock().unwrap();
        p.phase = Some(Phase::Running);
        p.total_files = w.sources.len() as u64;
    }
    for src in &w.sources {
        if w.cancel.load(Ordering::Relaxed) {
            break;
        }
        set_current(w, src);
        if let Err(e) = winshell::delete_permanently(src) {
            push_err(w, format!("{}: {e}", src.display()));
        }
        w.progress.lock().unwrap().done_files += 1;
        ctx.request_repaint();
    }
    let mut p = w.progress.lock().unwrap();
    p.phase = Some(if w.cancel.load(Ordering::Relaxed) { Phase::Cancelled } else { Phase::Done });
    p.finished = Some(Instant::now());
    drop(p);
    ctx.request_repaint();
    ctx.request_repaint_after(Duration::from_millis(4100));
}

fn set_current(w: &Work, path: &Path) {
    w.progress.lock().unwrap().current =
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
}

fn push_err(w: &Work, e: String) {
    w.progress.lock().unwrap().errors.push(e);
}

/// Shows the conflict question and waits for the answer (or a cancel).
fn ask_user(w: &Work, ask: ConflictAsk, ctx: &egui::Context) -> Option<(Choice, bool)> {
    w.progress.lock().unwrap().ask = Some(ask);
    ctx.request_repaint();
    loop {
        match w.answers.recv_timeout(Duration::from_millis(200)) {
            Ok(a) => return Some(a),
            Err(RecvTimeoutError::Timeout) => {
                if w.cancel.load(Ordering::Relaxed) {
                    w.progress.lock().unwrap().ask = None;
                    return None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

struct CopyCtx<'a> {
    w: &'a Work,
    base: u64,
    egui: &'a egui::Context,
    last_ui: std::cell::Cell<Instant>,
}

unsafe extern "system" fn on_progress(
    _total: i64,
    transferred: i64,
    _stream_size: i64,
    _stream_done: i64,
    _stream: u32,
    _reason: u32,
    _src: *mut c_void,
    _dst: *mut c_void,
    data: *const c_void,
) -> u32 {
    const PROGRESS_CONTINUE: u32 = 0;
    const PROGRESS_CANCEL: u32 = 1;
    // SAFETY: `data` is the CopyCtx passed to CopyFileExW below, alive for the call.
    let c = unsafe { &*(data as *const CopyCtx) };
    while c.w.paused.load(Ordering::Relaxed) && !c.w.cancel.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(80));
    }
    if c.w.cancel.load(Ordering::Relaxed) {
        return PROGRESS_CANCEL;
    }
    let now = Instant::now();
    if now.duration_since(c.last_ui.get()) >= Duration::from_millis(100) {
        c.last_ui.set(now);
        let done = c.base + transferred as u64;
        let mut p = c.w.progress.lock().unwrap();
        p.done_bytes = done;
        if let Some((t0, b0)) = p.speed_mark {
            let dt = now.duration_since(t0).as_secs_f64();
            if dt >= 0.5 {
                let inst = done.saturating_sub(b0) as f64 / dt;
                p.speed = if p.speed == 0.0 { inst } else { p.speed * 0.6 + inst * 0.4 };
                p.speed_mark = Some((now, done));
            }
        }
        drop(p);
        c.egui.request_repaint();
    }
    PROGRESS_CONTINUE
}

fn copy_file(src: &Path, dst: &Path, size: u64, base: u64, w: &Work, ctx: &egui::Context) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::CopyFileExW;
    const COPY_FILE_NO_BUFFERING: u32 = 0x1000;
    let s = crate::fsx::wide(src.as_os_str());
    let d = crate::fsx::wide(dst.as_os_str());
    let cctx = CopyCtx { w, base, egui: ctx, last_ui: std::cell::Cell::new(Instant::now()) };
    // Big files skip the OS cache: it keeps RAM free and is faster on HDDs.
    let flags = if size > 128 * 1024 * 1024 { COPY_FILE_NO_BUFFERING } else { 0 };
    // SAFETY: strings are null terminated and `cctx` outlives the call.
    let ok = unsafe {
        CopyFileExW(s.as_ptr(), d.as_ptr(), Some(on_progress), &cctx as *const CopyCtx as *const c_void, std::ptr::null_mut(), flags)
    };
    if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lwk-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait(engine: &Engine, id: u64) -> Phase {
        let job = engine.jobs.iter().find(|j| j.id == id).unwrap();
        for _ in 0..600 {
            let phase = job.progress.lock().unwrap().phase();
            if matches!(phase, Phase::Done | Phase::Cancelled) {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("job did not finish");
    }

    #[test]
    fn copies_folders_and_moves_files() {
        let root = temp("copy");
        let src = root.join("src");
        std::fs::create_dir_all(src.join("inner")).unwrap();
        std::fs::write(src.join("a.txt"), "hello").unwrap();
        std::fs::write(src.join("inner").join("b.txt"), "world").unwrap();
        let dest = root.join("dest");
        std::fs::create_dir_all(&dest).unwrap();

        let mut engine = Engine::new(egui::Context::default());
        let id = engine.submit(Kind::Copy, vec![src.clone()], dest.clone());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert_eq!(std::fs::read_to_string(dest.join("src").join("inner").join("b.txt")).unwrap(), "world");
        assert!(src.join("a.txt").exists(), "copy must keep the original");

        // Copying into the same folder makes "name - Copy".
        let id = engine.submit(Kind::Copy, vec![src.join("a.txt")], src.clone());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert!(src.join("a - Copy.txt").exists());

        let id = engine.submit(Kind::Move, vec![src.join("a.txt")], dest.clone());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert!(dest.join("a.txt").exists());
        assert!(!src.join("a.txt").exists(), "move must remove the original");

        // A folder can't go inside itself.
        let id = engine.submit(Kind::Copy, vec![src.clone()], src.join("inner"));
        assert_eq!(wait(&engine, id), Phase::Done);
        assert!(!engine.jobs.last().unwrap().progress.lock().unwrap().errors.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zips_and_unzips_with_windows_tar() {
        let root = temp("zip");
        std::fs::write(root.join("one.txt"), "1").unwrap();
        std::fs::write(root.join("two.txt"), "2").unwrap();
        let mut engine = Engine::new(egui::Context::default());
        let zip = root.join("pack.zip");
        let id = engine.submit(Kind::Compress, vec![root.join("one.txt"), root.join("two.txt")], zip.clone());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert!(zip.metadata().unwrap().len() > 0);
        let out = root.join("pack");
        let id = engine.submit(Kind::Extract, vec![zip], out.clone());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert_eq!(std::fs::read_to_string(out.join("two.txt")).unwrap(), "2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn permanent_delete_removes_everything() {
        let root = temp("del");
        std::fs::create_dir_all(root.join("x").join("y")).unwrap();
        std::fs::write(root.join("x").join("y").join("z.txt"), "z").unwrap();
        let mut engine = Engine::new(egui::Context::default());
        let id = engine.submit(Kind::Delete, vec![root.join("x")], PathBuf::new());
        assert_eq!(wait(&engine, id), Phase::Done);
        assert!(!root.join("x").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
