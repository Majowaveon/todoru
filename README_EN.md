# todoru

[中文](README.md) | **English**

An ultra-lightweight, zero-chrome, dark-translucent multi-device todo list (*Tuturu~*).

Always docked at the edge of your desktop and on your Android home screen — showing nothing but your tasks.

## Footprint

| Platform | RAM | Disk | CPU |
| :--- | :---: | :---: | :---: |
| **Windows Desktop** | ~5 MB | ~11 MB | ~0% |
| **Linux Server** | ~5.6 MB | ~2.6 MB | 0.0% |
| **Android** | 0 MB (overlay off) / ~20 MB (overlay on) | ~417 KB (APK) | ~0% |

## Features

- **Near-Zero Footprint**: Native Rust + Slint desktop, Rust + SQLite server, and pure native Kotlin Android app — no Electron or WebView overhead.
- **Zero-Chrome Dark UI**: Translucent dark card with no headers, stat bars, or clutter.
- **Edge Docking & Multi-Monitor Snap**: Drag and resize freely; magnetically snaps to outer screen edges and dual-monitor seams, folding into a subtle semi-circular `todoru` pull-tab that expands on hover.
- **Fast Task Flow**:
  - `Alt + Space` global quick-add from anywhere; `Esc` to tuck away.
  - Prefix `!` / `!!` for priority levels; `Shift + Enter` for multiline notes (collapsed to first line + `···`).
  - Single-click leaf items to edit inline; check off to archive instantly, grouped by completion date.
  - **Single-Level Sub-Todos & Pin-Expand**: Click trailing `+` on any row to add sub-todos on demand; parent tasks display static `done/total` progress, support click-to-expand or pin-to-stay-expanded, and always require manual parent check-off.
- **Seamless Multi-Device Sync**: Auto-provisions a personal token on first launch; share one `todoru://` URI to sync across PC and phone.
- **Android Draggable Edge Overlay & Anti-Mistap**:
  - Swipe left or right on tasks to archive safely without accidental taps.
  - Optional global floating edge pull-tab that drags freely across the screen and snaps to either left or right edge.
- **Silent Auto-Update**: Background updates enabled by default, with configurable proxy and automatic direct-connection fallback.

## Screenshots

> Drop screenshots into `docs/screenshots/` and uncomment the table below to display them.

<!--
| Desktop (Expanded) | Desktop (Docked Edge Tab) |
| :---: | :---: |
| ![Desktop Expanded](docs/screenshots/desktop-expanded.png) | ![Desktop Tucked](docs/screenshots/desktop-tucked.png) |

| Android App | Android Widget / Edge Overlay |
| :---: | :---: |
| ![Android App](docs/screenshots/android-app.png) | ![Android Widget](docs/screenshots/android-widget.png) |
-->

## Download

Grab the latest release from [GitHub Releases (Latest)](https://github.com/Majowaveon/todoru/releases/latest):

- **Windows Installer (Recommended)**: `todoru-setup-windows-x86_64-<ver>.exe` (per-user install with Start Menu & Uninstaller, supports silent in-place updates)
- **Windows Portable**: `todoru-portable-windows-x86_64-<ver>.exe` (single-file green edition, also supports silent in-place self-updates)
- **Android**: `todoru-android-<ver>.apk` (supports in-place upgrades and in-app updates)

---

> For architecture, CLI usage, self-hosting, and contributor guidelines, see [AGENTS.md](AGENTS.md).
