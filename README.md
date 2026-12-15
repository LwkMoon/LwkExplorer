<p align="center"><img src="assets/logo.svg" width="128" alt="LwkExplorer logo"></p>

# LwkExplorer

A fast, lightweight file explorer for Windows, written in Rust.

LwkExplorer is built for machines where Windows Explorer lags: old laptops,
slow hard drives and low memory. It opens instantly, never freezes while
loading big folders, and uses a fraction of the resources.

> Status: early development. See [docs/PLAN.md](docs/PLAN.md) for the roadmap.

## Goals

- Starts in under 200 ms
- Uses under 50 MB of RAM when idle
- Never blocks the UI on disk access
- Obsidian black and gold look, inspired by Windows 11

## Features

- Tabs, sidebar with Quick Access, pinned folders and drives
- Every view Explorer has: details, list, tiles, small to extra large icons
- Copy and move engine with live speed, time left, pause and cancel
- Cut, copy and paste that work with Explorer and other apps
- Recycle Bin delete, permanent delete, rename in place, undo
- Drag and drop, rubber band selection, type to jump
- Preview pane for images, text and code
- Folder view updates by itself when files change
- Obsidian black and gold theme with hover glow on everything

## Keyboard

| Keys | Action |
| --- | --- |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut, paste |
| Del / Shift+Del | Recycle Bin / delete permanently |
| F2 | Rename |
| Ctrl+Shift+N | New folder |
| Ctrl+Z | Undo |
| Ctrl+T / Ctrl+W / Ctrl+Tab | New tab, close tab, next tab |
| Alt+Left / Alt+Right / Alt+Up | Back, forward, up |
| Ctrl+L or Alt+D | Edit the address |
| Ctrl+F | Filter this folder |
| Alt+P | Preview pane |
| Alt+Enter | Properties |
| Ctrl+Shift+1 to 7 | Switch view |
| Ctrl+N | New window |

## Building

You need the Rust toolchain (stable, MSVC) on Windows 10 or 11.

```
cargo build --release
```

The binary ends up at `target/release/LwkExplorer.exe`.

## License

MIT. See [LICENSE](LICENSE).
