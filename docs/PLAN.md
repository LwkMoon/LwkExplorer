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

## Current measurements (v0.1, release build, target machine)

Measured with `LWK_BENCH=<file>` (see `src/bench.rs`), times from process
creation. The machine had other apps running, so numbers vary between runs.

| Metric | Result | Target |
| --- | --- | --- |
| Idle RAM, 4,933 item folder | 48 MB working set, 38 MB private | under 50 MB |
| Idle CPU | 0 ms over 5 s | 0% |
| List System32 (4,933 items) | about 100 ms, UI never blocked | no freeze |
| First frame on screen | 280 to 600 ms (median about 350) | under 200 ms |
| Windows Explorer, same machine | 84 MB working set | |

Where startup time goes: about 25 ms for Windows to load the exe, about
75 to 150 ms to create the window and OpenGL context, under 15 ms for our
own code and the first frame, then 115 to 185 ms for the Intel driver to draw
the first frame. Almost all of it is GPU driver work, not LwkExplorer.

Plan to hit 200 ms:

1. **Stay resident** (Milestone 4). Keep one hidden LwkExplorer process
   running so Win+E only opens a new window in it. Windows Explorer does the
   same thing; that is why it looks instant.
2. **Try a software renderer** (egui painted on the CPU with softbuffer).
   That skips the OpenGL context and the driver's first-draw cost entirely
   and may also cut RAM.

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

### Milestone 1: Fast browsing (v0.1)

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

### Milestone 2: File operations (v0.2)

- Custom copy and move engine on a background thread with large buffers,
  tuned for HDDs (sequential reads, one file at a time per disk)
- Operation queue with progress, real speed, pause, resume and cancel
- Conflict dialog: replace, skip, keep both, apply to all
- Cut, copy, paste (works with Windows clipboard, so paste from other apps works)
- Delete to Recycle Bin, Shift+Delete for permanent delete
- Rename (F2), new folder, new file
- Drag and drop inside the app and to and from other apps
- Undo for the last move, rename or delete

### Milestone 3: Power user (v0.3)

- Tabs (Ctrl+T, Ctrl+W, Ctrl+Tab), restored on next start
- Optional dual pane mode (F3)
- Command palette (Ctrl+P) for every action
- Windows right click menu, loaded only when asked so it never slows the
  normal menu
- Open terminal here, open in VS Code
- Folder size calculation on demand
- Preview pane (images, text, code)
- Bulk rename

### Milestone 4: Replace Explorer (v0.4)

- Register as the default folder handler so Win+E, Explorer links and
  "Show in folder" from other apps open LwkExplorer
- One-click restore to Windows Explorer
- Single instance: new folder requests open as a tab in the running window
- Settings file and settings screen

### Milestone 5: Search and extras (v0.5+)

- Whole drive instant search by reading the NTFS Master File Table
  (needs admin, optional)
- Archive browsing (zip, 7z)
- Thumbnails on demand with a disk cache
- Network drives and phones (MTP)
- Portable mode

## Release plan

- MIT license
- GitHub releases with a single portable exe
- Small, regular commits so the history shows the project growing
