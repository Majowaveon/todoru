# AGENTS.md — todoru

Ultra-lightweight, zero-chrome, self-hosted multi-device todo app (*Tuturu~*).

## Non-Negotiable Principles

1. **Near-Zero Resource Footprint**:
   - Server (`todoru-server`): Rust + Axum + SQLite WAL + SSE (~2.6 MB binary, ~5 MB RSS, 0% idle CPU).
   - Desktop (`todoru-desktop`): Rust + Slint **software renderer** (~7 MB private RAM). **Never introduce Electron, Tauri/WebView2, or Chromium.**
   - Android (`android/`): Pure native Kotlin + `RemoteViews` (~400 KB APK, **0 MB** background RAM when floating overlay is off). **Never introduce Flutter or React Native.**
2. **Zero-Chrome UI**:
   - The main todo list must display **almost no UI text other than user task content**.
   - **Never add** app titles, welcome banners, completion counters, empty-state quotes, or verbose buttons to the main card or home widget.
   - Sync errors belong **only** in Settings and the system tray status item — never as floating red dots on the main card or edge handle.
3. **Security & Repository Hygiene**:
   - **Never commit** private CA certificates (`.crt`/`.pem`), server IPs/domains, user tokens (`tdr_*`), or Android keystores (`.jks`/`.keystore`).
   - All deployment-specific values are injected at build time via environment variables / GitHub Actions Secrets.

## Documentation Index (Load Only What You Need)

- **Product & UX Spec**: [docs/design.md](docs/design.md) — Zero-Chrome rules, semi-circular edge tab, auto-tuck rules, multiline todos, dual-mode Android UX.
- **Architecture & Protocol**: [docs/architecture.md](docs/architecture.md) — Monorepo layout, SQLite schema, HTTP REST + SSE API, Local-First sync & multi-user isolation.
- **Implementation & Pitfalls**: [docs/implementation.md](docs/implementation.md) — Platform-specific code notes and **critical regression guardrails** (read before editing `crates/desktop` or `android/`).
- **Build, CI & Release**: [docs/release.md](docs/release.md) — Local build commands (Windows MSVC), `yymmdd-id` daily versioning, GitHub Secrets catalog, and Linux server deployment.

## Quick Commands

```powershell
# Rust unit & integration tests (Windows: run inside VS 2022 vcvars64.bat)
cargo test -p todoru-core -p todoru-server -p todoru-cli

# Release builds (optional build-time env: TODORU_BUILD_VERSION, TODORU_EMBEDDED_CA_FILE, TODORU_DEFAULT_SERVER_URL)
cargo build --release --bin todoru --bin todoru-desktop
cargo build --release --bin todoru-server
```

## CLI Usage (`todoru`)

```bash
todoru login "todoru://https://your-host/todoru#<token>"
todoru add "!! Ship todoru"
todoru add "! Review PR"
todoru list
todoru --json list
todoru done 1
todoru uri
todoru watch
todoru update --check
```

## Release Artifacts

Published to [GitHub Releases](https://github.com/Majowaveon/todoru/releases/latest) with `checksums.txt` (SHA-256):
- `todoru-setup-windows-x86_64-<ver>.exe` — Per-user NSIS installer (`%LOCALAPPDATA%\todoru`)
- `todoru-portable-windows-x86_64-<ver>.exe` — Single-file portable desktop binary
- `todoru-cli-windows-x86_64-<ver>.exe` — Single-file Windows CLI
- `todoru-android-<ver>.apk` — Signed Android release APK
- `todoru-server-linux-x86_64-<ver>` — Linux x86_64 self-hosted server binary

## Working Rules for Agents

- Before modifying Windows windowing, Slint UI, or Android widgets, read [docs/implementation.md](docs/implementation.md) to avoid regressing solved DPI, font, focus, or multi-monitor bugs.
- Keep `crates/core` dependency-free of GUI/HTTP frameworks so server, CLI, and desktop share identical types.
- Pure documentation changes (`*.md`, `docs/**`) are excluded from CI builds via `paths-ignore`.
