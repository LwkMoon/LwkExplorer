<p align="center"><picture><source media="(max-width:600px) and (prefers-color-scheme:dark)" srcset=".github/banner/banner-phone-dark.svg"><source media="(max-width:600px)" srcset=".github/banner/banner-phone-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/banner/banner-dark.svg"><source media="(prefers-color-scheme: light)" srcset=".github/banner/banner-light.svg"><img src=".github/banner/banner-dark.svg" width="100%" alt="LwkExplorer: A file explorer that never waits for the disk. Built for slow Windows PCs."></picture></p>

# LwkExplorer

A fast, lightweight file explorer for Windows, written in Rust.

LwkExplorer is built for machines where Windows Explorer lags: old laptops,
slow hard drives and low memory. It opens instantly, never freezes while
loading big folders, and uses a fraction of the resources. It can fully
replace Windows Explorer, and switching back is one click.

**[Download LwkExplorer.exe](https://github.com/LwkMoon/LwkExplorer/releases/latest/download/LwkExplorer.exe)** (6 MB, no installer) &middot; [Website](https://explorer.lwkmoon.dev) &middot; [Releases](https://github.com/LwkMoon/LwkExplorer/releases)

<p align="center"><img src="https://explorer.lwkmoon.dev/img/hero.png" alt="LwkExplorer copying a 2 GB file while browsing Downloads"></p>

> Status: early, first public release (0.1.0). See [docs/PLAN.md](docs/PLAN.md) for the roadmap.

## Goals

- Opens in under 200 ms
- Uses under 50 MB of RAM (about 10 MB while waiting in the tray)
- Never blocks the UI on disk access
- Obsidian black and gold look, inspired by Windows 11

## Features

**Browsing**
- Tabs, sidebar with Quick Access, pinned folders, drives and Recycle Bin
- Every view Explorer has: details, list, tiles, small to extra large icons
  (Ctrl+mouse wheel changes the size)
- Thumbnails for photos, videos and PDFs from the Windows thumbnail cache
- Search inside all subfolders, with `*` and `?` wildcards
- Address bar with folder suggestions as you type
- Preview pane for images, text and code
- Recent folders on the This PC page, optional reopening of last session
- Dual pane (F3): two folders side by side, copy or move between them
- Each folder remembers its view; photo and video folders open in large icons
- Resizable Details columns; window size and position are remembered
- Folder tree in the sidebar
- File names in any language (Chinese, Japanese, Korean, Hindi, Arabic...)

**File operations**
- Copy and move engine with live speed, time left, pause and cancel; jobs
  run one at a time so a hard drive never thrashes between two copies
- Cut, copy and paste that work with Explorer and every other app
- Recycle Bin delete, permanent delete, rename in place, bulk rename
  (find and replace or numbering), undo for all of them
- Drag and drop, rubber band selection, type to jump
- The full Windows right-click menu ("Show more options") for 7-Zip,
  WinRAR, VS Code and every other shell extension
- Folder view updates by itself when files change
- Copy progress on the taskbar button, and a tray message when a long copy
  finishes in the background
- Compress to ZIP and extract archives (uses the tar.exe built into Windows)

**Replacing Explorer**
- Settings, "Make LwkExplorer the default": Win+E, This PC and folders
  opened from other apps open in LwkExplorer
- Stays in the tray after closing, so the next window opens instantly
- One instance: new windows become tabs
- Anything it can't show (Control Panel, Recycle Bin) goes to Windows
  Explorer, so nothing is a dead end

## Keyboard

| Keys | Action |
| --- | --- |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut, paste |
| Del / Shift+Del | Recycle Bin / delete permanently |
| F2 | Rename (several selected: bulk rename) |
| Ctrl+Shift+N | New folder |
| Ctrl+Z | Undo |
| Ctrl+Shift+P | Command palette |
| Ctrl+T / Ctrl+W / Ctrl+Tab | New tab, close tab, next tab |
| Alt+Left / Alt+Right / Alt+Up | Back, forward, up |
| Ctrl+L or Alt+D | Edit the address (Tab completes a folder) |
| Ctrl+F, then Enter | Filter this folder, then search subfolders |
| Shift+F10 | Windows right-click menu |
| Alt+P | Preview pane |
| F3 | Dual pane |
| Alt+Enter | Properties |
| Ctrl+Shift+1 to 7 | Switch view |
| Ctrl+N | New window |

## Command line

```
LwkExplorer.exe [folder]               open a folder (or This PC)
LwkExplorer.exe --search *.mp4 D:\     search a folder and its subfolders
LwkExplorer.exe --new-window [folder]  separate window, not a tab
LwkExplorer.exe --background           start hidden in the tray
LwkExplorer.exe --make-default         open folders, drives and Win+E here
LwkExplorer.exe --restore-explorer     give them back to Windows Explorer
```

## Making it the default, and undoing it

Open Settings (gear icon, top right) and press **Make LwkExplorer the
default**. LwkExplorer copies itself to
`%LOCALAPPDATA%\Programs\LwkExplorer` and registers that copy for the
current user only (no admin rights, nothing system wide).

To go back, press **Restore Windows Explorer** in the same place, or run
`LwkExplorer.exe --restore-explorer`. Please restore Explorer before deleting
LwkExplorer, otherwise folders would have nothing to open them.

## Building

You need the Rust toolchain (stable, MSVC) on Windows 10 or 11.

```
cargo build --release
cargo test
```

The binary ends up at `target/release/LwkExplorer.exe`.

For measuring startup, set `LWK_BENCH=<file>`: the app writes timings from
process start and closes itself after the first frame.

## License

MIT. See [LICENSE](LICENSE).
