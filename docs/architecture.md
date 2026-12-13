# Architecture & Sync Protocol

## 1. Monorepo Layout

```text
todoru/
├── Cargo.toml                  # Rust workspace (opt-level="z", LTO, strip, panic="abort")
├── crates/
│   ├── core/                   # Shared protocol types, URI parser, build-time constants
│   ├── server/                 # Axum HTTP + SSE server, SQLite WAL, user/token admin CLI
│   ├── cli/                    # `todoru` CLI (human & AI --json interface)
│   └── desktop/                # `todoru-desktop` cross-platform Slint GUI + local SQLite cache
├── android/                    # Native Kotlin Android app + Home Widget + FloatingEdgeService
├── deploy/                     # systemd unit, Nginx reverse-proxy snippet, Dockerfile
└── .github/workflows/build.yml # CI test, build, signing, and bare GitHub Releases
```

## 2. Data Model (SQLite WAL)

Server database (`crates/server/src/db.rs`):

```sql
users  (id PK, name UNIQUE, email NULL, created_at)
tokens (id PK, user_id FK CASCADE, token_hash UNIQUE, label, created_at, last_used_at)
pages  (id PK, user_id FK CASCADE, name, sort_order, created_at, updated_at, deleted)
todos  (id PK, user_id FK CASCADE, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id NULL, page_id NULL, deleted)
```

- **Auth & Isolation**: Each user can hold multiple device tokens (`users` 1:N `tokens`). Only `SHA-256(token)` is persisted. Every SQL query filters by `user_id`, and SSE broadcasts are isolated per `user_id` (`EventHub`).
- **Pages / Tabs (`pages` + `todos.page_id`)**: `page_id = NULL` represents the built-in non-deletable **「默认」** page. Custom pages sync across all devices (`sort_order` supports drag reordering). Moving a top-level todo to another page cascades `page_id` to its children; sub-todos cannot move independently across pages. Deleting a custom page supports two modes: `mode=move_to_default` (moves todos back to `NULL`) or `mode=delete_todos` (soft-deletes todos in that page).
- **Single-Level Sub-Todos**: Optional `parent_id` creates a strictly 1-level parent/child relationship (nested attempts flatten to top-level parent). Deleting a parent cascades soft-delete (`deleted = 1`) and SSE `delete` events to its children. Completing all children never auto-completes the parent.
- **Ordering**: `done ASC, priority DESC, sort_order ASC, created_at ASC`. Manual drag reordering uses midpoint `sort_order` (with automatic bucket re-normalization when gap `< 1e-6`) strictly constrained within the same priority tier (and same parent for sub-todos). Completed history sorts by `COALESCE(completed_at, updated_at) DESC`.
- **Soft Delete**: `deleted = 1` preserves tombstones so delta sync propagates deletions across offline devices.

## 3. HTTP REST + SSE Protocol

All `/api/*` endpoints except `/api/bootstrap` require `Authorization: Bearer <token>`.

| Endpoint | Method | Purpose |
| :--- | :--- | :--- |
| `/health` | `GET` | Unauthenticated health check (`{"status":"ok","service":"todoru"}`). |
| `/api/bootstrap` | `POST` | Creates an anonymous user + initial device token (per-IP rate limited: 12/hour). |
| `/api/me` | `GET` | Verifies token and returns `{user_id, name, token_label}`. |
| `/api/todos?since=<ms>&include_deleted=<bool>` | `GET` | Full or incremental delta sync returning `{items, pages, server_time}`. |
| `/api/todos` | `POST` | Idempotent create/upsert by client UUIDv7; broadcasts SSE `upsert`. |
| `/api/todos/{id}` | `PATCH` | Partial update with Last-Write-Wins (`updated_at`); manages `completed_at` and cascades `page_id` to children; broadcasts SSE `upsert`. |
| `/api/todos/{id}` | `DELETE` | Soft-deletes item (`deleted = 1`); broadcasts SSE `delete`. |
| `/api/pages` | `GET`/`POST` | List or idempotently create/upsert a custom page; broadcasts SSE `page_upsert`. |
| `/api/pages/{id}` | `PATCH`/`DELETE` | Rename/reorder page or soft-delete (`?mode=move_to_default\|delete_todos`); broadcasts SSE `page_upsert`/`page_delete` + affected todo events. |
| `/api/events` | `GET` | Per-user SSE stream (`event: todo`, 25s keep-alive ping). |

## 4. Connection URI Format

```text
todoru://<https://host[:port][/subpath]>#<raw_token>
```

Parsed identically by `todoru-core::ConnectionUri`, `todoru` CLI, `todoru-desktop`, and Android `TodoruStore`.

## 5. Local-First Sync & Merge Strategy

- **Optimistic UI**: Desktop (`desktop-cache.db`) and Android (`todoru.db`) write mutations locally first (`<1ms` UI update), enqueue an `outbox` entry, and flush asynchronously.
- **Desktop Real-Time**: Maintains a single lightweight SSE stream with exponential backoff reconnect (`2s → 30s`) and delta resync on reconnect.
- **Android Zero-Daemon Sync**: Never holds a background SSE/WebSocket. Sync triggers on user actions (toggle/add/refresh) plus low-power `WorkManager` periodic sync (every 30 min when connected).
- **Token Import Merge**: When importing a token with "clear local" disabled, local non-deleted items are re-assigned fresh UUIDs (preventing cross-user PK conflicts) and queued into `outbox` to merge into the destination account.
