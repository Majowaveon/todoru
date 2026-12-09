# todoru

Ultra-lightweight, zero-chrome, self-hosted multi-device todo list (*Tuturu~*).

## Highlights

- **Near-Zero Footprint**:
  - **Server (`todoru-server`)**: Rust + Axum + SQLite WAL + SSE (~2.6 MB binary, ~5 MB RSS, 0% idle CPU).
  - **Desktop (`todoru-desktop`)**: Rust + Slint software renderer (Windows / macOS / Linux, ~7 MB private RAM, no Electron/WebView2).
  - **CLI (`todoru`)**: ~1.8 MB single binary with `--json` output for terminal & AI workflows.
  - **Android (`todoru-android.apk`)**: ~400 KB pure native Kotlin APK, **0 MB** background memory in widget mode.
- **Zero-Chrome Dark Translucent UI**: Only your tasks — no headers, stat bars, or clutter.
- **Effortless Onboarding & Sync**:
  - First launch automatically bootstraps a personal token (`POST /api/bootstrap`).
  - Sync across devices by exporting/importing one `todoru://...#token` URI (with option to clear or merge local todos on import).
- **Desktop Interactions**:
  - Free-floating drag across single/multi-monitor setups; magnetic snap on outer screen edges collapsing into a visible semi-circular pull-tab (`‹` / `›`).
  - Edge & corner resizing, `Alt + Space` global quick-add, `Shift + Enter` multiline todos (collapsed to first line + `···`), single-click inline edit, instant archive grouped by completion date, and Windows autostart toggle.
- **Android Dual Mode**:
  - **Home Screen Widget** (0 background battery/RAM) + one-tap pin from Settings.
  - **Optional Global Floating Edge Tab** over any app (toggleable in Settings).

## Download

Grab the latest bare binaries (`.exe`, `.apk`, Linux server binary — no zip) directly from [GitHub Releases (Latest)](https://github.com/Majowaveon/todoru/releases/latest).

## CLI Usage

```bash
todoru login "todoru://https://your-host/todoru#<token>"
todoru add "!! Ship todoru"
todoru add "! Review PR"
todoru list
todoru --json list
todoru done 1
todoru uri
todoru watch
```

## Documentation

- [AGENTS.md](AGENTS.md) — Core project guardrails & AI context index
- [docs/design.md](docs/design.md) — Product & UX specifications
- [docs/architecture.md](docs/architecture.md) — Monorepo, SQLite schema, REST + SSE sync protocol
- [docs/implementation.md](docs/implementation.md) — Platform implementation notes & regression checklist
- [docs/release.md](docs/release.md) — Local build, CI/CD (`yymmdd-id`), Secrets, and Linux server deployment
