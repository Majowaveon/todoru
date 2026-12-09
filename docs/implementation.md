# Implementation Notes & Regression Guardrails

Read this document before modifying `crates/desktop`, `crates/server`, or `android/`. Every item below corresponds to a real bug encountered and fixed during testing.

## 1. Desktop (`crates/desktop`) Guardrails

### Chinese Font Fallback (Slint Software Renderer)
- **Pitfall**: Without `default-font-family`, Slint's software renderer (`parley` / `fontique`) on Windows falls back to a Japanese font, dropping Simplified-Chinese-only glyphs (e.g., `导`, `证`, `书`, `选`, `连`, `动`).
- **Rule**: Keep `default-font-family: "Microsoft YaHei UI";` on `AppWindow` in `crates/desktop/ui/app.slint`.

### HiDPI Startup Positioning & Mixed-DPI Monitors
- **Pitfall**: Before `app.run()` displays the window, `window.scale_factor()` returns `1.0`, causing right-docked windows to spawn half off-screen once Windows applies `125%`/`150%` DPI scaling.
- **Rule**: Always compute window bounds in **physical pixels** (`PhysicalPosition` / `PhysicalSize`), re-run `apply_window_geometry` in the post-init timer (`80ms`), and re-apply whenever `scale_factor()` changes in the poll loop.

### Multi-Monitor Dragging & Outer-Edge-Only Snap
- **Pitfall**: Clamping against `SPI_GETWORKAREA` locks the window to the primary monitor and creates an invisible wall between dual monitors.
- **Rule**: Enumerate all screens via `EnumDisplayMonitors` (`platform::list_monitors()`). Only enable magnetic snapping on edges where `is_outer_left_edge` / `is_outer_right_edge` is true (no neighboring monitor shares that boundary).

### True OS Foreground Focus & Auto-Tuck Reliability
- **Pitfall 1**: Slint's internal `TextInput.has-focus` remains `true` even after the user clicks another OS application (Chrome/VS Code), permanently blocking auto-tuck.
- **Pitfall 2**: Fast drags can occasionally miss `PointerEventKind::up`, leaving `st.drag` or `st.resize` stuck as `Some(...)`.
- **Rule**:
  - Gate `any_input_focused` on Win32 `is_window_foreground()` (`GetForegroundWindow` PID check). When the window loses OS foreground, auto-commit any active `editing_id` and clear `startup_hold`.
  - Check `is_lbutton_down()` (`GetAsyncKeyState(VK_LBUTTON)`) in the `65ms` poll timer to auto-finalize any stale drag/resize session.
  - Use OS `GetCursorPos()` for edge hover/leave detection (unfocused transparent windows do not reliably deliver `TouchArea::moved`).

### Inline Editing Without Vertical Jump
- **Rule**: Keep single-line edit rows at the exact same `32px` height with no added border and `vertical-alignment: center` (`y: 0px`), only expanding row height when `editing-lines > 1`. Use `init => { self.focus(); }` on the edit `TextInput` and `FocusScope::capture-key-pressed` to intercept `Return` (submit) while allowing `Shift + Return` (newline).

### Single Instance & Native OS Integrations
- Acquire named mutex `Local\io.todoru.desktop.singleton` via `CreateMutexW` on startup to prevent duplicate overlapping instances.
- Use native Win32 clipboard (`OpenClipboard` / `SetClipboardData(CF_UNICODETEXT)`) and registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) — never spawn PowerShell subprocesses.
- Keep fixed tray ID `"io.todoru.desktop.tray"` so Windows remembers taskbar pin placement across restarts.

## 2. Server (`crates/server` & `deploy/`) Guardrails

- **Fast Restarts with Active SSE**: Axum graceful shutdown waits for open `/api/events` SSE streams. Keep `TimeoutStopSec=5` in `deploy/todoru.service` so `systemctl restart` completes promptly (clients auto-reconnect in 2s).
- **Schema Migrations**: Always run idempotent `ALTER TABLE` migrations on open (`db.rs`) so existing `todoru.db` files upgrade cleanly with zero data loss.
- **Nginx SSE Proxy**: Keep `proxy_buffering off;`, `proxy_cache off;`, and `proxy_read_timeout 3600s;` in `deploy/nginx-todoru.conf`.

## 3. Android (`android/`) Guardrails

- **Combined TLS TrustManager**: `TodoruApi.kt` merges **System CAs + Build-Time Embedded CA (`R.raw.embedded_ca`) + Optional User CA** in one `X509TrustManager`. Never disable TLS certificate validation.
- **Clickable Empty Widget**: Always attach `setEmptyView(R.id.widget_list, R.id.widget_empty_tap)` AND bind `MainActivity` `PendingIntent` to `widget_root`, `widget_open_area`, and `widget_empty_tap`, or tapping an empty widget does nothing.
- **Android 14+ Foreground Service**: `FloatingEdgeService` must declare `foregroundServiceType="specialUse"` and `PROPERTY_SPECIAL_USE_FGS_SUBTYPE` in `AndroidManifest.xml`, and only start when the user enables the toggle and grants `SYSTEM_ALERT_WINDOW`.
- **PKCS12 Keystore**: `keytool -storetype PKCS12` uses the same password for both store and key entry; keep `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_PASSWORD` identical.
