<div align="center">

# Fast Archiver

### Modern GTK 4 + libadwaita Archive Explorer & High-Speed Compressor
<img width="1058" height="870" alt="fastArc" src="https://github.com/user-attachments/assets/2ab559c9-5995-4cac-8a95-532b5b3bd9ef" />
<img width="1058" height="870" alt="aboutfast" src="https://github.com/user-attachments/assets/6d72a07e-a108-4b2c-a7f2-39162121a94b" />


A fast, native, and beautiful archive manager for Linux.
Built in pure Rust. No Electron. No bloat. No nonsense.

[Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)
[GTK4](https://img.shields.io/badge/GTK-4.14-blue?logo=gtk)
[libadwaita](https://img.shields.io/badge/libadwaita-1.6-purple)
[Version](https://img.shields.io/badge/version-1.0.0-green)
[Platform](https://img.shields.io/badge/platform-Linux-lightgrey)

</div>

---

## Overview

**Fast Archiver** is a modern archive explorer and compressor designed for speed, stability, and a clean native desktop experience.

It combines a polished **GTK 4 + libadwaita** interface with a high-performance Rust compression engine supporting the most popular archive formats used today.

Open an archive like a folder. Browse, preview, extract, and compress — without waiting, without freezing the UI, and without a 500 MB application.

## Features

### Archive Explorer
- Browse archive contents instantly without full extraction
- Clean file list with name, size, compressed size, and type
- Navigate folders inside archives
- Native GTK 4 interface with libadwaita design language
- Dark / Light mode support via system theme
- Fast search and filtering inside large archives

### Compression
- Create archives in multiple formats:
  - **ZIP** - Deflate
  - **TAR.GZ** - Gzip
  - **TAR.XZ** - XZ / LZMA2
  - **TAR.ZST** - Zstandard, multi-threaded
  - **7z** - High compression ratio
- Multi-threaded Zstd compression (`zstdmt`) for maximum CPU utilization
- Recursive folder compression with `walkdir`
- Preserve directory structure
- Real-time progress reporting without blocking the UI

### Extraction
- Extract all files or selected files only
- Support for: `zip`, `tar`, `tar.gz`, `tgz`, `tar.xz`, `tar.zst`, `7z`
- Safe extraction with path traversal protection
- Asynchronous extraction using `async-channel`

### Performance
- Written in **100% Rust**
- Release profile optimized for speed and size:
  - `opt-level = 3`
  - `lto = "thin"`
  - `codegen-units = 1`
  - `strip = true`
- No garbage collector, no runtime, no Electron
- UI stays responsive during heavy compression jobs

### Configuration
- Persistent settings stored as JSON via `serde`
- Remembers last folder, compression format, and compression level
- XDG-compliant config directory via `dirs`

## Supported Formats

| Format | Create | Extract | Engine |
| :--- | :---: | :---: | :--- |
| ZIP | ✅ | ✅ | `zip` |
| TAR | ✅ | ✅ | `tar` |
| TAR.GZ | ✅ | ✅ | `flate2` |
| TAR.XZ | ✅ | ✅ | `xz2` |
| TAR.ZST | ✅ | ✅ | `zstd` |
| 7z | ✅ | ✅ | `sevenz-rust` |

## Tech Stack

| Component | Technology |
| :--- | :--- |
| Language | Rust 2021 |
| UI Toolkit | GTK 4.14 |
| Design System | libadwaita 1.6 |
| Async Communication | async-channel |
| Serialization | serde + serde_json |
| Error Handling | anyhow |
| Filesystem Walking | walkdir |

## Requirements

- Linux with GTK 4.14+ and libadwaita 1.6+
- Rust stable toolchain
- System libraries: `gtk4`, `libadwaita`, `xz`, `zstd`

### Fedora / OpenMandriva / RHEL
```bash
sudo dnf install gtk4-devel libadwaita-devel xz-devel libzstd-devel gcc
```

### Debian / Ubuntu
```bash
sudo apt install libgtk-4-dev libadwaita-1-dev liblzma-dev libzstd-dev build-essential
```

### Arch Linux
```bash
sudo pacman -S gtk4 libadwaita xz zstd base-devel
```

## Build From Source

```bash
git clone https://github.com/your-username/fast-archiver.git
cd fast-archiver

cargo build --release
```

Run it:

```bash
./target/release/fast-archiver
```

Or install it to your system:

```bash
cargo install --path .
fast-archiver
```

## Usage

1. Launch **Fast Archiver**
2. Click **Open** or drag & drop an archive into the window
3. Browse the contents like a regular folder
4. Select files and click **Extract**
5. To create a new archive, add files/folders, choose format and level, and click **Compress**

That's it. No wizards. No 20 clicks.

## Project Structure

```
fast-archiver/
├── Cargo.toml
├── README.md
└── src/
    ├── main.rs          # Application entry point
    ├── window.rs        # Main libadwaita window
    ├── archive.rs       # Archive open / list logic
    ├── compress.rs      # Compression engine
    ├── extract.rs       # Extraction engine
    └── config.rs        # Settings persistence
```

## Cargo.toml

```toml
[package]
name = "fast-archiver"
version = "1.0.0"
edition = "2021"
authors = ["Shay Kadosh"]
description = "Modern GTK 4 + libadwaita Archive Explorer & High-Speed Compressor"

[dependencies]
adw = { version = "0.9", package = "libadwaita", features = ["v1_6"] }
anyhow = "1.0"
async-channel = "2"
dirs = "5"
flate2 = "1.0"
gtk = { version = "0.11", package = "gtk4", features = ["v4_14"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
sevenz-rust = { version = "0.6", features = ["compress"] }
tar = "0.4"
walkdir = "2.5"
xz2 = "0.1"
zip = { version = "0.6.6", default-features = false, features = ["deflate"] }
zstd = { version = "0.13", features = ["zstdmt"] }

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = true
```

## Philosophy

> Software should be fast, native, and honest.

Fast Archiver was built because modern archive managers became either:
1. Old and abandoned, or
2. Bloated Electron apps that use 400 MB RAM to unzip a file

This project is the opposite: a small, sharp, native Rust binary that does one job extremely well.

## Roadmap

- [ ] Drag & drop from file manager
- [ ] Password-protected ZIP / 7z
- [ ] Split archives
- [ ] File preview inside archive
- [ ] Nautilus / Dolphin right-click integration
- [ ] Flatpak package
- [ ] RPM / DEB packages

## Author

**Shay Kadosh**

Built with Rust, GTK 4, and libadwaita on Linux.

## License

This project is licensed under the MIT License.
See the `LICENSE` file for details.

---

<div align="center">

**Fast Archiver 1.0.0** — Small binary. Serious speed.

</div>
