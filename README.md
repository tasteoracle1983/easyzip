# EasyZip

<p align="center">
  <b>A lightweight, fast and good-looking archiver for Windows</b><br>
  ZIP / 7Z read &amp; write · RAR / tar read-only · 7Z volumes · Win11 context menu · hotkey in-place compression · high-fidelity Office preview
</p>

<p align="center">
  <a href="https://github.com/tasteoracle1983/easyzip/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tasteoracle1983/easyzip/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-blue">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green">
</p>

English | [简体中文](README.zh-CN.md)

EasyZip is built with Rust + Tauri 2: about 6.5 MB installer (the Win11 top-level menu MSIX component is bundled), native performance, no bundled browser runtime (reuses the system WebView2).

## Screenshots

| Home | Archive browser |
| --- | --- |
| ![Home](docs/screenshots/home.png) | ![Archive browser](docs/screenshots/archive-browser.png) |

| Task center | Settings |
| --- | --- |
| ![Task center](docs/screenshots/task-center.png) | ![Settings](docs/screenshots/settings.png) |

| Win11 top-level context menu |
| --- |
| ![Context menu](docs/screenshots/context-menu.png) |

## Features

- **Formats**: full ZIP / 7Z read &amp; write (LZMA2, AES-256 encryption, solid); RAR4/RAR5 read-only (official UnRAR library, encrypted and multi-volume supported); tar family extraction (tar / tar.gz / tgz / tar.bz2 / tar.xz / tar.zst…); Zstandard (`.zst`) both raw-frame and tar-in-zstd
- **Parallel compression**: large ZIP tasks are compressed on all CPU cores (per-file parallel workers); Zstandard is built with `zstdmt` multithreading
- **Nested archive browsing**: double-click a compressed file inside an archive to browse it in place (temp-extracted; encrypted inner archives prompt for their own password), close returns to the outer archive
- **In-archive filename search**: instant filtering in the browser; a non-empty keyword is matched recursively across the whole archive, keyboard navigation included
- **Split archives**: 7Z volumes (`.7z.001/.002…`), fully interoperable with 7-Zip; volumes are joined automatically on extraction and a missing volume is reported by name
- **Explorer integration**: Win11 top-level context menu (MSIX sparse package **bundled in the installer** — registration is automatic, so uninstall/reinstall keeps the menu) + classic verbs, no admin rights required
- **Smart quick actions**: select files in Explorer → `Ctrl+C` → press `Ctrl+Alt+Z` to compress in place; an archive is extracted in place. No window needed — resident mode lives in the system tray. The hotkey is customizable in Settings
- **Exclude patterns**: skip `node_modules`, `.git`, `*.log` and any glob when compressing (GUI wizard and CLI `--exclude`)
- **Format conversion**: convert an archive between zip / 7z / tar… from the archive browser (with progress and cancel) or with `cli convert` (tar outputs are named `.tar.zst` etc.)
- **SHA-256**: compute the checksum of any archive from the browser toolbar or with `cli hash`
- **High-fidelity Office preview**: docx / xlsx / pptx dual-path preview — built-in quick rendering, or convert to PDF via local Office/WPS for pixel-accurate layout
- **Copy files out of an archive**: select entries in the browser → paste in Explorer with `Ctrl+V`
- **Task center, taskbar progress, autostart**, English / 简体中文 UI, 5 color themes + dark/light
- **CLI**: compress / extract / list / clipboard extraction / hash / convert, `--volume` split support, script-friendly

## Security design

- Every extraction path goes through `core-security::safe_join` (Zip Slip path traversal protection, including symlinks);
- `sevenz-rust2` pinned `>= 0.21.1` (CVE-2026-61725);
- Wrong password vs. missing password on encrypted archives produce distinct, clear messages.

## Install

Download `EasyZip_*-x64-setup.exe` from [Releases](https://github.com/tasteoracle1983/easyzip/releases) and install (includes GUI, CLI and context-menu registration; uninstalling cleans up all registry entries automatically).

Windows installers are code-signed through the **SignPath Foundation** open-source signing program (application under review).

## Build from source

Prerequisites: Rust 1.93+, Node.js 22+, Windows 10/11 + WebView2.

```powershell
# One-shot installer build (builds CLI, bundles NSIS; ~6.5 MB)
.\scripts\package.ps1

# Or manually:
cd apps/gui
npm install
npm run tauri build    # output in <workspace-target>/release/bundle/nsis/
```

Development mode and CLI examples:

```bash
cargo test --workspace

cargo run -p easyzip-cli -- cli compress ./somedir --output out.7z
cargo run -p easyzip-cli -- cli extract enc.zip --dest ./out --password pw
cargo run -p easyzip-cli -- cli list out.zip

cd apps/gui && npm run dev        # frontend hot reload
cargo tauri dev                   # GUI dev mode
```

> Debug GUI builds use `devUrl` (requires Vite on port 1420). To run standalone add `--features easyzip-gui/custom-protocol`. See [docs/RELEASING.md](docs/RELEASING.md).

## Project layout

```
easyzip/
├── apps/
│   ├── cli/                 # CLI binary (context-menu verbs / scripting)
│   └── gui/                 # Tauri 2 + React frontend
├── crates/
│   ├── core-archive/        # ZIP/7Z r/w + RAR/tar read-only + 7Z volumes (UnRAR)
│   ├── core-security/       # Zip Slip / symlink protection
│   ├── core-clipboard/      # CF_HDROP clipboard integration
│   ├── core-context/        # context-menu registration
│   └── core-i18n/           # English/Chinese strings
├── docs/screenshots/        # README screenshots
├── shellext/                # Win11 top-level menu COM DLL + MSIX sparse package
└── scripts/package.ps1      # one-shot packaging
```

## Privacy

EasyZip is local software: it **collects and uploads nothing**, with no telemetry, no crash reporting and no network requests. All settings and temporary files stay on your machine under `%LOCALAPPDATA%\EasyZip` and the app-data directory, and are cleaned up when you uninstall the program. Your documents are never touched.

## License

Dual-licensed: [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Third-party licenses: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
