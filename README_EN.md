<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg" />
  <img src="assets/logo-dark.svg" alt="todoru Logo" width="280" />
</picture>

**An ultra-lightweight, edge-docked, industrial-minimalist multi-device todo list** (*Tuturu~*).

Always docked at the edge of your desktop and on your Android screen — showing nothing but your tasks.

[中文](README.md) | **English** &nbsp;·&nbsp; [Download Latest Release](https://github.com/Majowaveon/todoru/releases/latest)

</div>

---

## Footprint

| Platform | RAM | Disk | CPU |
| :--- | :---: | :---: | :---: |
| **Windows Desktop** | ~5 MB | ~11 MB | ~0% |
| **Linux Server** | ~5.6 MB | ~2.6 MB | 0.0% |
| **Android** | 0 MB (overlay off) / ~20 MB (overlay on) | ~417 KB (APK) | ~0% |

---

## Features

- **Near-Zero Footprint**: Native Rust + Slint software-rendered desktop, Rust + SQLite server, and pure native Kotlin Android app — no Electron or WebView overhead.
- **Industrial Functionalist UI (Single-Source Theme Tokens)**:
  - Live Dark / Light base × Endfield Yellow / Laser Magenta accent switching, plus `0.0–1.0` stepped (`0.1`) background opacity;
  - 45° chamfered checkboxes and solid stencil icons (pinned thumbtacks tilt 45°), with an optional toggle in Settings for the 16px dot-matrix background and 4-corner viewfinder brackets.
- **Edge Docking & Multi-Monitor Snap**: Drag and resize freely; snaps to outer screen edges and dual-monitor seams, folding into a `26px` chamfered `todoru` side-tab that expands on hover.
- **Fast Task Flow**:
  - `Alt + Space` global quick-add from anywhere; `Esc` to tuck away.
  - **Multi-Page Tabs & Drag-to-Reorder**: Create, rename, and drag-reorder page tabs; drag todos within the same priority tier or drop onto tabs to move across pages.
  - **Full Multiline Display & Sub-Todos**: `Shift + Enter` for multiline notes displayed in full; click `+` on any row to add sub-todos on demand with `done/total` readout and pin-expand.
  - **Unified Context Menu & Restorable Trash**: Right-click (PC) or long-press (Android) for Priority / Archive / Pin / Sub-todo / Move / Delete; parent deletion asks for confirmation and moves items into date-grouped expandable trash with one-click full-tree restore.
- **Real-Time Multi-Device Sync**: Auto-provisions a personal token on first launch; share one `todoru://` URI to sync via SSE across PC and phone.
- **Silent Auto-Update**: Rate-limit-free GitHub release checks with configurable proxy and automatic direct fallback; atomic in-place self-updates for both Installer and Portable builds.

---

## Download

Grab the latest release from [GitHub Releases (Latest)](https://github.com/Majowaveon/todoru/releases/latest):

- **Windows Installer (Recommended)**: `todoru-setup-windows-x86_64-<ver>.exe` (per-user install with Start Menu & Uninstaller, supports silent in-place updates)
- **Windows Portable**: `todoru-portable-windows-x86_64-<ver>.exe` (single-file green edition, also supports silent in-place self-updates)
- **Android**: `todoru-android-<ver>.apk` (supports in-place upgrades, in-app updates, and draggable floating edge drawer)

---

> For architecture, CLI usage, self-hosting, and contributor guidelines, see [AGENTS.md](AGENTS.md).
