# LwkExplorer Plan

## Vision

A file explorer for Windows that is fast on weak hardware and is good enough to
replace Windows Explorer completely. It opens instantly, never freezes, and
stays out of the way of the rest of the machine.

## Target machine

The baseline we design for is a real low end laptop:

| Part | Spec |
| --- | --- |
| CPU | Intel i5-5300U, 2 cores / 4 threads |
| RAM | 8 GB, often under 1 GB free |
| GPU | Intel HD Graphics 5500 |
| Disk | 5400 rpm SATA HDD |
| OS | Windows 10 Pro 22H2 (Windows 11 should also work) |

If it feels fast here, it feels fast everywhere.

## Hard targets

| Metric | Target |
| --- | --- |
| Cold start to usable window | under 200 ms |
| Idle RAM (working set) | under 50 MB |
| Idle CPU | 0% (no repaint unless something changed) |
| Folder with 10,000 files | lists without freezing the UI |
| UI thread | never touches the disk |

## Current measurements (v0.3, release build, target machine)

Measured with `LWK_BENCH=<file>` (see `src/bench.rs`), times from process
creation. The machine had other apps running and often under 300 MB of free
RAM, so numbers vary between runs.

| Metric | Result | Target |
| --- | --- | --- |
| Open a window when running in the tray (Win+E) | 100 to 220 ms | under 200 ms |
| Cold start, first frame on screen | 258 to 480 ms (median about 300) | |
| Idle RAM, 4,933 item folder | 48.6 MB working set, 38 MB private | under 50 MB |
| Idle RAM, 10 large thumbnails | 53 MB working set | |
| RAM while waiting in the tray | 9 to 12 MB | |
| Idle CPU | 0 ms over 5 s | 0% |
| List System32 (4,933 items) | about 100 ms, UI never blocked | no freeze |
| Search `*.txt` in a small tree | 132 ms, results stream in | |
| Copy 700 MB file, same HDD | about 60 MB/s, UI stays responsive | |
| Exe size | 6.1 MB | |
| Windows Explorer, same machine | 84 MB working set | |

Where cold start time goes: about 25 ms for Windows to load the exe, 75 to
150 ms to create the window and OpenGL context, under 15 ms for our own code
and the first frame, then 115 to 185 ms for the Intel driver to draw the
first frame. That is why LwkExplorer stays in the tray: later windows skip
all of it, the same trick Windows Explorer uses.

Still to try: a CPU (software) renderer, which would skip the OpenGL setup
for the very first start and may cut RAM further.

## Design rules

1. **The UI thread never waits on the disk.** Every directory read, size
   calculation, copy and search runs on a worker thread. The UI shows what it
   has and fills in the rest as it arrives.
2. **Do less I/O.** No thumbnails, no shell icon lookups and no file content
   reads unless the user asks for them. On an HDD every extra seek costs
   milliseconds.
3. **Draw only what is visible.** Lists are virtualized, so 100 or 100,000
   rows cost the same per frame.
4. **Repaint only on change.** No animation loops while idle.
5. **One small native binary.** No browser engine, no runtime, no installer
   required.

## Stack

- **Language:** Rust
- **UI:** egui via eframe with the OpenGL (glow) backend. Immediate mode,
  repaints only on input, fully custom theme, small binary. wgpu was skipped
  because it costs more RAM and startup time on old Intel GPUs.
- **Windows APIs:** windows-sys for drives, shell execute, recycle bin, file
  operations, clipboard and the shell context menu.
- **Theme:** obsidian black surfaces with gold accents, Windows 11 style
  spacing and rounded corners.

## Features

Status: Milestones 1 to 4 are done, Milestone 5 is partly done. Items marked
(done) are built; (tested) means checked in the running app or by an
automated test (`cargo test`, 20 tests including real copy, move, zip and
Windows shell menu checks).

### Milestone 1: Fast browsing (v0.1) (done)

- Window with obsidian and gold theme
- Sidebar: Quick Access (Desktop, Downloads, Documents, Pictures, Music,
  Videos), Pinned folders, Drives with free space bars
- Background directory loading with virtualized list
- Views: Details, List, Tiles, Icons (small, medium, large)
- Sort by name, date, type, size (folders first, natural number order)
- Back, forward, up, refresh, editable address bar with breadcrumbs
- Filter as you type in the current folder
- Open files with their default app, open folders in place
- Show or hide hidden files
- Status bar with item count, selection count and selection size
- Keyboard: arrows, Enter, Backspace, Alt+Left/Right, Ctrl+L, Ctrl+F, F5

### Milestone 2: File operations (v0.2) (done)

- (done) Copy and move engine on one background thread, jobs run one after
  another so an HDD never seeks between two copies; big files skip the OS cache
- (done) Progress panel with real speed, time left, pause, resume and cancel
- (done) Conflict dialog: replace, skip, keep both, apply to all
- (done) Cut, copy, paste through the Windows clipboard, so it works with
  Explorer and every other app in both directions; cut items show faded
- (done) Delete to Recycle Bin, Shift+Delete for permanent delete with a confirm
- (done) Rename in place (F2), new folder (Ctrl+Shift+N), new text document
- (done) Drag and drop to folders, sidebar, breadcrumbs and tabs (Ctrl copies)
- (done) Drop files from other apps to copy them in
- (done) Undo (Ctrl+Z) for rename, new item, copy and move
- (done) Folder watching: the view updates by itself when files change
- (done) Drag files out of LwkExplorer into other apps
- (done, tested) Compress to ZIP and extract archives (zip, 7z, rar, tar)
  with the tar.exe that ships with Windows

### Milestone 3: Power user (v0.3) (done)

- (done) Tabs (Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+1..9, middle click opens in a tab)
- (done) Reopen last folders on start (setting)
- (done) Rubber band selection, Ctrl+A, Ctrl+I invert, type to jump
- (done) Hover glow and press feedback on every control
- (done, tested) Preview pane (Alt+P): images, text and code, video and PDF
  thumbnails, folder contents
- (done) Folder size on demand
- (done) Open terminal here, open in new window, show in Windows Explorer,
  run as administrator, open with
- (done) Command palette (Ctrl+Shift+P) for every action and folder
- (done, tested) Windows right click menu ("Show more options", Shift+F10)
  with all shell extensions, in its own thread
- (done, tested) Search inside subfolders with * and ? wildcards
- (done, tested) Bulk rename: find and replace, or numbering
- (done, tested) Open .lnk shortcuts to folders inside LwkExplorer
- (done, tested) Thumbnails for photos, videos and PDFs from the Windows cache
- (done) Folder tree in the sidebar that follows the current folder
- (done) Address bar folder suggestions (arrows and Tab)
- (done) Recent folders on the This PC page
- (done, tested) Fonts for Chinese, Japanese, Korean, Indic and symbol names,
  loaded only when a name needs them
- (done) Ctrl+mouse wheel changes the icon size
- (done) Dual pane mode (F3) with copy or move to the other pane
- (done) Details columns adapt to narrow panes
- (done) Resizable columns in Details view, widths remembered
- (done) View remembered per folder; photo and video folders open in large icons
- (done) Window size, position and maximized state remembered
- (done, tested) Copy progress on the taskbar button; tray message when a long
  job finishes in the background

### Milestone 4: Replace Explorer (v0.4) (done)

- (done, tested) Register as the default folder handler so Win+E, This PC and
  folders opened by other apps open LwkExplorer; per user, no admin
- (done, tested) One-click restore to Windows Explorer
- (done, tested) Single instance: later launches hand their folder over to the
  running window in about 100 ms and exit
- (done, tested) Stay in the tray after closing (about 10 MB) for instant reopening
- (done) Start with Windows (optional), Start menu entry
- (done) Settings screen
- (done) Warning before quitting while files are still copying
- (done, tested) Things LwkExplorer can't show (Control Panel, Recycle Bin, libraries) go to
  Windows Explorer automatically

### Milestone 5: Search and extras (v0.5+)

- Whole drive instant search by reading the NTFS Master File Table
  (needs admin, optional)
- Browse inside zip files without extracting
- Network drives and phones (MTP)
- Portable mode
- Right-to-left text (Arabic, Urdu, Hebrew) shows letters correctly but the
  word order of mixed names is not perfect yet (egui has no bidi support)
- A CPU renderer to make the very first start faster
## Release plan

- MIT license
- GitHub releases with a single portable exe
- Small, regular commits so the history shows the project growing
