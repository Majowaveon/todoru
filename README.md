# todoru

Ultra-lightweight, zero-chrome, self-hosted multi-device todo list (*Tuturu~*).

- **Near-zero footprint**:
  - **Server** (`todoru-server`): Rust + Axum + SQLite WAL + SSE (~2.6 MB binary, ~5 MB RAM, 0% idle CPU)
  - **Desktop** (`todoru-desktop`): Rust + Slint software renderer (cross-platform Windows / macOS / Linux, dark translucent edge-tucking capsule, ~15–25 MB RAM, no Chromium / WebView2)
  - **CLI** (`todoru`): AI & developer friendly (`--json`, priority prefixes `!` / `!!`, live SSE `watch`)
  - **Android** (`android/`): Pure native Kotlin + Home Screen Widget (`RemoteViewsService`), ~1–2 MB APK, **0 MB** background daemon
- **Zero-Chrome UI**: No headers, no stat banners, no empty-state text, no registration/admin bloat — only your tasks.
- **Simple multi-user isolation**: Users and per-device tokens are managed directly via server CLI (`todoru-server user add <name>`), with strict `user_id` isolation for both SQLite and SSE channels.

## Quick Start

### 1. Server (Linux)

```bash
cargo build --release --bin todoru-server
sudo install -m 755 target/release/todoru-server /usr/local/bin/todoru-server
sudo mkdir -p /var/lib/todoru
sudo install -m 644 deploy/todoru.service /etc/systemd/system/todoru.service
sudo systemctl enable --now todoru.service
```

Create a user and issue a device token:

```bash
todoru-server --db /var/lib/todoru/todoru.db user add mayuri \
  --label pc \
  --public-url https://your-host/todoru
```

Issue an extra device token (e.g. for your phone) without revoking existing ones:

```bash
todoru-server --db /var/lib/todoru/todoru.db token add mayuri \
  --label android \
  --public-url https://your-host/todoru
```

### 2. CLI (`todoru`)

```bash
todoru login "todoru://https://your-host/todoru#<token>" --ca-cert /path/to/ca.crt
todoru add "!! Ship todoru"
todoru add "! Review PR"
todoru list
todoru --json list
todoru done 1
todoru watch
```

### 3. Desktop Edge Widget (`todoru-desktop`)

- Reads the same config saved by `todoru login` (or click the tiny `•••` icon to paste a `todoru://...#token` URI).
- **Edge Capsule**: Hover the 5px edge pill (`120ms` anti-accidental delay) to slide out; move away (`350ms`) to tuck back.
- **Global Hotkey**: `Alt + Space` to expand & focus input from anywhere; `Enter` to add; `Esc` to tuck.
- **Pin**: Click the top-right ring icon to pin permanently on screen edge.
- **Priority**: Prefix with `!` (high) or `!!` (urgent), or click the left hairline on any row.
- **Move**: Drag the top grip strip vertically or across the screen center to snap to the opposite edge.

### 4. Android Home Screen Widget

Built automatically by GitHub Actions (`.github/workflows/build.yml` → artifact `todoru-android-apk`).

1. Install `app-release.apk` and open `todoru` once.
2. Paste your `todoru://...#token` URI (and optional private CA PEM if using a private CA), then tap `✓`.
3. Add the **todoru** widget to your home screen — tap any item to check it off immediately, tap `+` for a floating single-line quick-add box, or `⟳` to force sync.
