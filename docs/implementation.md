# Implementation Notes & Regression Guardrails

Read this document before modifying `crates/desktop`, `crates/server`, or `android/`. Every item below corresponds to a real bug encountered and fixed during testing.

## 1. Desktop (`crates/desktop`) Guardrails

### Cross-Platform Design Tokens & Endfield Desktop UI (`design/theme-tokens.json`, `crates/desktop/ui/components/`)
- **Single Source of Truth**: `design/theme-tokens.json` defines Dark/Light bases (`#18191B` / `#F2F4F7`, default `opacity_pct: 100`, configurable `0.0–1.0` in `0.1` steps), accent presets (`yellow` `#E6E71D`, `magenta` `#FF2A85`), geometry, and semantic colors. `crates/desktop/build.rs` generates `OUT_DIR/generated_tokens.slint` (`export global Theme`) and 16×16 dot-grid tiles (`dot_grid_dark.png`, `dot_grid_light.png`) at build time.
- **No Nested Inline Edit Scrollbars**: Inline `edit-input` and `sub-input` set `allow-inner-scroll: false` and expand to full content height (`max(32px, edit-content-h + 14px)`) so only the single outer list scrolls.

### Chinese Font Fallback (Slint Software Renderer)
- **Pitfall**: Without `default-font-family`, Slint's software renderer (`parley` / `fontique`) on Windows falls back to a Japanese font, dropping Simplified-Chinese-only glyphs (e.g., `导`, `证`, `书`, `选`, `连`, `动`).
- **Rule**: Keep `default-font-family: "Microsoft YaHei UI";` on `AppWindow` in `crates/desktop/ui/app.slint`.

### HiDPI Startup Positioning & Mixed-DPI Monitors
- **Pitfall**: Before `app.run()` displays the window, `window.scale_factor()` returns `1.0`, causing right-docked windows to spawn half off-screen once Windows applies `125%`/`150%` DPI scaling.
- **Rule**: Always compute window bounds in **physical pixels** (`PhysicalPosition` / `PhysicalSize`), re-run `apply_window_geometry` in the post-init timer (`80ms`), and re-apply whenever `scale_factor()` changes in the poll loop.

### Multi-Monitor Dragging, Inner-Seam Hover & Windows `SM_CXMINTRACK` Guardrail (`crates/desktop/src/dock.rs`)
- **Pitfall 1**: Hard clamping against `SPI_GETWORKAREA` locks the window to the primary monitor and creates an invisible wall between dual monitors.
- **Pitfall 2**: Without `min-width: 26px; min-height: 96px;` on `AppWindow`, `winit`'s `WM_GETMINMAXINFO` leaves Windows's default `SM_CXMINTRACK` (`~136–204px`) intact, causing a tucked right-docked tab on the left monitor to spill onto the right monitor, flip `monitor_at_point()` to the right monitor, stretch `edge_right` across the entire right screen, and trigger an infinite expand/close loop whenever cursor Y matches the tab.
- **Rule**:
  - Keep all multi-monitor snap, tucked rect, and hover/leave hit-zone math centralized and unit-tested in `crates/desktop/src/dock.rs`.
  - Keep `min-width: 26px; min-height: 96px;` on `AppWindow` AND anchor the `26px` D-tab + `capsule-touch` to the docked edge (`parent.width - 26px` when `dock-right`); read back `actual_w` after `set_size` so zero pixels ever cross an inner seam even if the OS clamps window width.
  - Always resolve the docked monitor from the **expanded card's center** (`docked_monitor()`), never from the tucked tab's OS-reported rect, and enforce strict half-open monitor bounds `[mon.left, mon.right())` on both tucked trigger (`is_cursor_in_tucked_trigger`) and expanded keep-zone (`is_cursor_in_expanded_keep_zone`).
  - Outer edges use a `42px` snap with hard clamping (`120ms` hover); inner shared seams use a `26px` snap with `36px` break-through (`220ms` hover, zero inward margin).

### True OS Foreground Focus & Auto-Tuck Reliability
- **Pitfall 1**: Slint's internal `TextInput.has-focus` remains `true` even after the user clicks another OS application (Chrome/VS Code), permanently blocking auto-tuck.
- **Pitfall 2**: Fast drags can occasionally miss `PointerEventKind::up`, leaving `st.drag` or `st.resize` stuck as `Some(...)`.
- **Rule**:
  - Gate `any_input_focused` on Win32 `is_window_foreground()` (`GetForegroundWindow` PID check). When the window loses OS foreground, auto-commit any active `editing_id` and clear `startup_hold`.
  - Check `is_lbutton_down()` (`GetAsyncKeyState(VK_LBUTTON)`) in the `65ms` poll timer to auto-finalize any stale drag/resize session.
  - Use OS `GetCursorPos()` for edge hover/leave detection (unfocused transparent windows do not reliably deliver `TouchArea::moved`).

### Multiline Display, Scrollable Inputs & Variable-Height Drag Hit-Testing
- **Rule**: Never hardcode `32px` row height or count only `\n` for line heights (word-wrapped single paragraphs also span multiple lines). Use Slint's `body-text.preferred-height` and the reusable `MultiLineInput` component (fixed `inner-input.width: max(0px, flick.width - 4px)` to avoid Slint width↔content-height binding loops; `Flickable { interactive: false }` inside a `TouchArea` handling `scroll-event` so mouse text-selection is never stolen while wheel scrolling & `cursor-position-changed` auto-scrolling work seamlessly).
- **Drag-to-Reorder on Scrollable Multi-Line Lists**:
  - Keep `list-flick` set to `interactive: false` wrapped in an outer `list-scroll-area := TouchArea` handling `scroll-event` — Slint's default `interactive: true` hijacks vertical left-mouse drags once multi-line rows make the list scrollable.
  - Keep per-row button hitboxes (`chk-touch`, `pin-row-touch`, `addsub-touch`, `del-touch`) bounded to the top `32px` (line 1) so multi-line lower whitespace falls through to `row-touch` for dragging.
  - Report each row's true `computed-h` via `report-row-height(id, h)`, clamp drag auto-scroll against `(list-view-height - list-content-height).min(0.0)`, and compute insertion slots via neighbor vertical midpoints (`dock::compute_drag_slot`).

### Sync Timeouts, Schema Self-Healing & VPN Resilience (`crates/desktop/src/sync.rs`, `android/.../TodoruApi.kt`)
- Never set a global request timeout on the shared `reqwest::Client` (it would kill the long-lived `/api/events` SSE stream). Instead, apply per-request `.timeout(15s)` on `bootstrap_account`, `flush_outbox`, and `delta_sync`, wrap the SSE handshake `.send()` in `tokio::time::timeout(15s, ...)`, and guard `stream.next()` with a `70s` idle watchdog (server pings every `25s`). All retry backoff sleeps must `tokio::select!` on `SyncCommand::FlushAndSync` / `ForceFullSync` so clicking **「重试 / 刷新」** interrupts backoff immediately.
- **Schema Migration Full Reconcile (`schema_sync_ver`)**: Whenever a new synced column (like `parent_id`) is added to SQLite, bump `schema_sync_ver` so existing clients clear `last_sync_ms` once and execute a full `GET /api/todos?include_deleted=true` reconcile. Manual Refresh and cold startup also perform full reconcile, and incremental syncs subtract a `60s` safety overlap window (`since - 60_000`) to prevent minor device clock skew from skipping updates.

### Single Instance, In-Place Silent Self-Update & Native OS Integrations
- Acquire named mutex `Local\io.todoru.desktop.singleton` via `CreateMutexW` on startup to prevent duplicate overlapping instances.
- **Silent Self-Update Handoff (`crates/desktop/src/updater.rs`)**: Both the Installer edition (`%LOCALAPPDATA%\todoru\todoru-desktop.exe`) and Portable edition replace `std::env::current_exe()` atomically (`cur -> cur.old`, `cur.new -> cur`, rollback on error) after SHA-256 verification against `checksums.txt`. Before spawning the new binary with `--post-update`, the old process **must** call `platform::release_single_instance()`, and the new binary retries mutex acquisition (`25 × 120ms`) and deletes leftover `.old` / `.new` files. Auto-restart waits until the user is not typing, editing, dragging, or resizing.
- **Proxy Fallback & Zero-API-Rate-Limit Version Check**: Never query unauthenticated `api.github.com` (60 req/hr shared-IP limit causes HTTP 403 on VPN/office networks). All updaters (Desktop, CLI, Android) probe `https://github.com/Majowaveon/todoru/releases/latest` with redirects disabled to read the `Location` header tag (`v<ver>`), then construct deterministic `releases/download/<tag>/...` URLs. All requests try the configured proxy (default `127.0.0.1:7890`, `3s` connect timeout) first and automatically fall back to a direct connection (`no_proxy` / `Proxy.NO_PROXY`, `8s` timeout). On failed desktop checks, retry in `15 min` instead of waiting `6 hours`.
- Use native Win32 clipboard (`OpenClipboard` / `SetClipboardData(CF_UNICODETEXT)`) and registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) — never spawn PowerShell subprocesses.
- Keep fixed tray ID `"io.todoru.desktop.tray"` so Windows remembers taskbar pin placement across restarts.

## 2. Server (`crates/server` & `deploy/`) Guardrails

- **Fast Restarts with Active SSE**: Axum graceful shutdown waits for open `/api/events` SSE streams. Keep `TimeoutStopSec=5` in `deploy/todoru.service` so `systemctl restart` completes promptly (clients auto-reconnect in 2s).
- **Schema Migrations**: Always run idempotent `ALTER TABLE` migrations on open (`db.rs`) so existing `todoru.db` files upgrade cleanly with zero data loss.
- **Nginx SSE Proxy**: Keep `proxy_buffering off;`, `proxy_cache off;`, and `proxy_read_timeout 3600s;` in `deploy/nginx-todoru.conf`.

## 3. Android (`android/`) Guardrails

- **Combined TLS TrustManager**: `TodoruApi.kt` merges **System CAs + Build-Time Embedded CA (`R.raw.embedded_ca`) + Optional User CA** in one `X509TrustManager`. Never disable TLS certificate validation.
- **Swipe-to-Archive (`SwipeTodoTouchHelper.kt`)**: In `MainActivity` and `FloatingEdgeService`, always reset `view.animate().cancel()`, `view.translationX = 0f`, and `view.alpha = 1f` at the start of `BaseAdapter.getView()` so recycled rows never appear shifted/faded.
- **In-App APK Updates (`TodoruUpdater.kt`)**: Requires `REQUEST_INSTALL_PACKAGES` permission and `FileProvider` (`@xml/file_paths` exposing `cache-path`). Always check `packageManager.canRequestPackageInstalls()` before launching `ACTION_VIEW` for the verified cached APK.
- **Android 14+ Foreground Service & Gesture Exclusion**: `FloatingEdgeService` declares `foregroundServiceType="specialUse"` and `PROPERTY_SPECIAL_USE_FGS_SUBTYPE` in `AndroidManifest.xml`, only starts when enabled and `SYSTEM_ALERT_WINDOW` is granted, sets `systemGestureExclusionRects` (API 29+) on the pull-tab so edge-back gestures never hijack drags, and persists `overlay_dock_right` + `overlay_y_ratio`.
- **PKCS12 Keystore**: `keytool -storetype PKCS12` uses the same password for both store and key entry; keep `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_PASSWORD` identical.
