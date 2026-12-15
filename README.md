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

## Building

You need the Rust toolchain (stable, MSVC) on Windows 10 or 11.

```
cargo build --release
```

The binary ends up at `target/release/LwkExplorer.exe`.

## License

MIT. See [LICENSE](LICENSE).
