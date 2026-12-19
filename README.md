# Storage Viewer

![Storage Viewer dashboard](assets/screenshot.png)

A small desktop app to see how much space your drives use and find the folders and files taking up the most room. Built with Rust and egui.

No files are ever deleted automatically. Storage Viewer only shows sizes, so you decide what to clean up in File Explorer.

## Features

- Shows all detected drives with used/free space, filesystem, and drive type (SSD/HDD)
- Scans a drive or folder and lists the biggest items inside it
- Shows the largest individual files under the current folder
- Click a folder to go deeper, click a file to open it in Explorer
- Breadcrumbs and a Back button to move around
- Quick shortcuts to Home, Downloads, AppData (Windows), and Temp
- Cancel a scan at any time
- Dark UI, responsive, no admin rights or internet needed

## Download

Prebuilt files are in the `dist/` folder:

| File | Description |
| --- | --- |
| `StorageViewer.exe` | Portable app, just run it |
| `StorageViewer-Setup.exe` | Installer for Windows 10/11 64-bit |
| `StorageViewer-portable.zip` | Portable build in a zip |

On first run, Windows SmartScreen may warn you because the app is not code-signed. Click **More info** → **Run anyway**.

## Usage

1. Open the app. It selects your default drive and starts scanning.
2. Click a drive card to scan another drive.
3. Use **Langsung ke:** (quick links) to scan common folders.
4. In the results:
   - **Terbesar di folder ini**: largest items directly inside the current folder
   - **File terbesar**: largest files found anywhere under the current folder
5. Click a folder to scan it, or click a file to reveal it in Explorer.

The UI text is currently in Indonesian.

## Build from source

Requirements: Rust toolchain with edition 2024 support (Rust 1.85+).

```bash
# Run in development
cargo run

# Build optimized release binary
cargo build --release
```

The release binary is written to `target/release/`.

On Windows, the built binary can be renamed to `StorageViewer.exe`.

### Installer (optional)

Install [NSIS](https://nsis.sourceforge.io/) and run:

```bash
makensis installer/StorageViewer.nsi
```

### Tests

```bash
cargo test
```

## Notes

- Folders without read permission are skipped.
- Symlinks, Windows junctions, and OneDrive placeholders are skipped so data is not counted twice.
- Sizes use 1024-based units (KB/MB/GB), close to what Windows shows.
- Sizes may differ slightly from Windows Properties because of hardlinks and system files.
- Do not delete system files like `pagefile.sys`, `hiberfil.sys`, or anything inside the Windows folder.

## Project structure

```text
src/
  main.rs   UI, app state, drawing, and event handling
  scan.rs   Disk listing, folder scanning, formatting, Explorer integration
assets/     App icons
installer/  NSIS installer script
dist/       Prebuilt binaries
```

## Tech stack

- [Rust](https://www.rust-lang.org/)
- [egui / eframe](https://github.com/emilk/egui) for the GUI
- [rayon](https://github.com/rayon-rs/rayon) for parallel folder scanning
- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) for disk info

## License

No license yet. Add one before publishing if you want others to reuse the code.
