# Build, CI/CD & Deployment Guide

## 1. Versioning (`yymmdd-id`)

- Format: `yymmdd-<daily_id>` in `Asia/Shanghai` (UTC+8), resetting to `1` every day (e.g., `261209-8`, `261210-1`).
- Computed automatically in GitHub Actions by taking `max(existing vYYMMDD-* tags) + 1`, so documentation commits never skip version numbers.
- Android `versionCode` uses `YYMMDDII` (e.g., `26120908`), guaranteeing strictly monotonic in-place APK upgrades.

## 2. CI Triggers & Release Assets (`.github/workflows/build.yml`)

- **Trigger**: `push` to `main` (ignoring `**.md`, `docs/**`, `.gitignore`, `LICENSE`) or manual `workflow_dispatch`.
- **GitHub Release (`Latest`)**: Automatically creates/updates tag `v<yymmdd-id>` with **5 bare direct-download artifacts + SHA-256 checksums** (no zip wrapper):
  1. `todoru-setup-windows-x86_64-<yymmdd-id>.exe` — Per-user NSIS Installer (`%LOCALAPPDATA%\todoru\`, installs `todoru-desktop.exe` + `todoru.exe`, Start Menu shortcuts, Windows Uninstaller; no admin UAC required)
  2. `todoru-portable-windows-x86_64-<yymmdd-id>.exe` — Single-file portable Windows desktop binary (also downloaded by Desktop in-place auto-updater)
  3. `todoru-cli-windows-x86_64-<yymmdd-id>.exe` — Single-file Windows CLI (supports `todoru update [--check] [--proxy <url>]`)
  4. `todoru-android-<yymmdd-id>.apk` — Formally signed & `apksigner`-verified Android APK
  5. `todoru-server-linux-x86_64-<yymmdd-id>` — Linux x86_64 server binary
  6. `checksums.txt` — SHA-256 verification manifest for all 5 artifacts

## 3. GitHub Repository Secrets (Names Only — Never Commit Values)

| Secret Name | Purpose |
| :--- | :--- |
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded PKCS12 release keystore for consistent APK upgrades. |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password. |
| `ANDROID_KEY_ALIAS` | Key entry alias (e.g., `todoru`). |
| `ANDROID_KEY_PASSWORD` | Key entry password (same as keystore password for PKCS12). |
| `TODORU_EMBEDDED_CA_PEM` | Optional private CA public certificate PEM baked into Windows & Android clients at build time. |
| `TODORU_DEFAULT_SERVER_URL` | Optional default server base URL baked into clients for zero-config `/api/bootstrap` on first launch. |

## 4. Local Build (Windows)

Run inside Visual Studio 2022 Developer Command Prompt (`vcvars64.bat`):

```cmd
set TODORU_BUILD_VERSION=261209-dev
set TODORU_EMBEDDED_CA_FILE=C:\path\to\ca.crt
set TODORU_DEFAULT_SERVER_URL=https://your-host/todoru
cargo test -p todoru-core -p todoru-server -p todoru-cli
cargo build --release --bin todoru --bin todoru-desktop
```

## 5. Self-Hosted Server Deployment (Linux)

```bash
cargo build --release --bin todoru-server
sudo install -m 755 target/release/todoru-server /usr/local/bin/todoru-server
sudo mkdir -p /var/lib/todoru
sudo install -m 644 deploy/todoru.service /etc/systemd/system/todoru.service
sudo systemctl enable --now todoru.service
```

Mount `deploy/nginx-todoru.conf` inside your HTTPS Nginx `server {}` block, then manage users/tokens directly via CLI:

```bash
todoru-server --db /var/lib/todoru/todoru.db user add <name> --public-url https://your-host/todoru
todoru-server --db /var/lib/todoru/todoru.db user list
todoru-server --db /var/lib/todoru/todoru.db token add <name> --label android --public-url https://your-host/todoru
todoru-server --db /var/lib/todoru/todoru.db token revoke <token_id>
```
