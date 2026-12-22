use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use todoru_core::{
    ClientConfig, PageItem, TodoItem, UpdatePageRequest, UpdateTodoRequest,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum OutboxOp {
    Create { item: TodoItem },
    Update { id: String, req: UpdateTodoRequest },
    Delete { id: String },
    PageCreate { page: PageItem },
    PageUpdate { id: String, req: UpdatePageRequest },
    PageDelete { id: String, delete_todos: bool },
}

#[derive(Debug, Clone)]
pub struct OutboxEntry {
    pub seq: i64,
    pub op: OutboxOp,
}

#[derive(Clone)]
pub struct LocalStore {
    conn: Arc<Mutex<Connection>>,
}

impl LocalStore {
    pub fn open_default() -> Result<Self, rusqlite::Error> {
        let dir = ClientConfig::default_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path: PathBuf = dir.join("desktop-cache.db");
        let conn = Connection::open(path)?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 3000;

            CREATE TABLE IF NOT EXISTS pages (
                id          TEXT PRIMARY KEY,
                name        TEXT NOT NULL,
                sort_order  REAL NOT NULL DEFAULT 0,
                created_at  INTEGER NOT NULL,
                updated_at  INTEGER NOT NULL,
                deleted     INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS todos (
                id           TEXT PRIMARY KEY,
                title        TEXT NOT NULL,
                done         INTEGER NOT NULL DEFAULT 0,
                priority     INTEGER NOT NULL DEFAULT 0,
                sort_order   REAL NOT NULL DEFAULT 0,
                created_at   INTEGER NOT NULL,
                updated_at   INTEGER NOT NULL,
                completed_at INTEGER,
                parent_id    TEXT,
                page_id      TEXT,
                deleted      INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS outbox (
                seq         INTEGER PRIMARY KEY AUTOINCREMENT,
                payload     TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS meta (
                k           TEXT PRIMARY KEY,
                v           TEXT NOT NULL
            );
            "#,
        )?;
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN completed_at INTEGER", []);
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN parent_id TEXT", []);
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN page_id TEXT", []);
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        // One-time full resync marker whenever schema adds synced tables/columns (pages + page_id)
        if store.get_meta("schema_sync_ver").as_deref() != Some("4") {
            store.clear_last_sync_ms();
            store.set_meta("schema_sync_ver", "4");
        }
        Ok(store)
    }

    pub fn list_pages(&self) -> Vec<PageItem> {
        let conn = self.conn.lock().expect("store lock");
        let mut stmt = match conn.prepare(
            r#"
            SELECT id, name, sort_order, created_at, updated_at, deleted
            FROM pages
            WHERE deleted = 0
            ORDER BY sort_order ASC, created_at ASC
            "#,
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(PageItem {
                id: r.get(0)?,
                name: r.get(1)?,
                sort_order: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
                deleted: r.get::<_, i64>(5)? != 0,
            })
        });
        match rows {
            Ok(iter) => iter.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn get_page(&self, id: &str) -> Option<PageItem> {
        let conn = self.conn.lock().expect("store lock");
        conn.query_row(
            "SELECT id, name, sort_order, created_at, updated_at, deleted FROM pages WHERE id = ?1",
            params![id],
            |r| {
                Ok(PageItem {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    sort_order: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                    deleted: r.get::<_, i64>(5)? != 0,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn next_page_sort_order(&self) -> f64 {
        let conn = self.conn.lock().expect("store lock");
        let max_order: Option<f64> = conn
            .query_row(
                "SELECT MAX(sort_order) FROM pages WHERE deleted = 0",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        max_order.unwrap_or(0.0) + 1000.0
    }

    pub fn upsert_page(&self, page: &PageItem) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            r#"
            INSERT INTO pages (id, name, sort_order, created_at, updated_at, deleted)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                sort_order = excluded.sort_order,
                updated_at = excluded.updated_at,
                deleted = excluded.deleted
            WHERE excluded.updated_at >= pages.updated_at
            "#,
            params![
                page.id,
                page.name,
                page.sort_order,
                page.created_at,
                page.updated_at,
                if page.deleted { 1 } else { 0 },
            ],
        );
    }

    pub fn mark_page_deleted_only(&self, id: &str, updated_at: i64) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            "UPDATE pages SET deleted = 1, updated_at = MAX(updated_at, ?1) WHERE id = ?2",
            params![updated_at, id],
        );
    }

    pub fn mark_page_deleted_local(&self, id: &str, updated_at: i64, delete_todos: bool) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            "UPDATE pages SET deleted = 1, updated_at = MAX(updated_at, ?1) WHERE id = ?2",
            params![updated_at, id],
        );
        if delete_todos {
            let _ = conn.execute(
                r#"
                UPDATE todos
                SET deleted = 1, updated_at = MAX(updated_at + 1, ?1)
                WHERE deleted = 0
                  AND (page_id = ?2 OR parent_id IN (SELECT id FROM todos WHERE page_id = ?2))
                "#,
                params![updated_at, id],
            );
        } else {
            let _ = conn.execute(
                r#"
                UPDATE todos
                SET page_id = NULL, updated_at = MAX(updated_at + 1, ?1)
                WHERE deleted = 0
                  AND (page_id = ?2 OR parent_id IN (SELECT id FROM todos WHERE page_id = ?2))
                "#,
                params![updated_at, id],
            );
        }
    }

    pub fn page_todo_count(&self, page_id: &str) -> usize {
        let conn = self.conn.lock().expect("store lock");
        conn.query_row(
            "SELECT COUNT(*) FROM todos WHERE deleted = 0 AND page_id = ?1",
            params![page_id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize
    }

    pub fn update_children_page_local(
        &self,
        parent_id: &str,
        page_id: Option<&str>,
        updated_at: i64,
    ) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            "UPDATE todos SET page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE parent_id = ?3 AND deleted = 0",
            params![page_id, updated_at, parent_id],
        );
    }

    pub fn list_visible(&self) -> Vec<TodoItem> {
        let conn = self.conn.lock().expect("store lock");
        let mut stmt = match conn.prepare(
            r#"
            SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
            FROM todos
            WHERE deleted = 0
            ORDER BY done ASC, priority DESC, sort_order ASC, created_at ASC
            "#,
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(TodoItem {
                id: r.get(0)?,
                title: r.get(1)?,
                done: r.get::<_, i64>(2)? != 0,
                priority: r.get::<_, i64>(3)?.clamp(0, 2) as u8,
                sort_order: r.get(4)?,
                created_at: r.get(5)?,
                updated_at: r.get(6)?,
                completed_at: r.get(7)?,
                parent_id: r.get(8)?,
                page_id: r.get(9)?,
                deleted: r.get::<_, i64>(10)? != 0,
            })
        });
        match rows {
            Ok(iter) => iter.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn get_todo(&self, id: &str) -> Option<TodoItem> {
        let conn = self.conn.lock().expect("store lock");
        conn.query_row(
            r#"
            SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
            FROM todos WHERE id = ?1
            "#,
            params![id],
            |r| {
                Ok(TodoItem {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    done: r.get::<_, i64>(2)? != 0,
                    priority: r.get::<_, i64>(3)?.clamp(0, 2) as u8,
                    sort_order: r.get(4)?,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                    completed_at: r.get(7)?,
                    parent_id: r.get(8)?,
                    page_id: r.get(9)?,
                    deleted: r.get::<_, i64>(10)? != 0,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn next_sort_order(&self) -> f64 {
        let conn = self.conn.lock().expect("store lock");
        let max_order: Option<f64> = conn
            .query_row(
                "SELECT MAX(sort_order) FROM todos WHERE deleted = 0",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        max_order.unwrap_or(0.0) + 1000.0
    }

    pub fn upsert_todo(&self, item: &TodoItem) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            r#"
            INSERT INTO todos (id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                done = excluded.done,
                priority = excluded.priority,
                sort_order = excluded.sort_order,
                updated_at = excluded.updated_at,
                completed_at = excluded.completed_at,
                parent_id = excluded.parent_id,
                page_id = excluded.page_id,
                deleted = excluded.deleted
            WHERE excluded.updated_at >= todos.updated_at
            "#,
            params![
                item.id,
                item.title,
                if item.done { 1 } else { 0 },
                item.priority as i64,
                item.sort_order,
                item.created_at,
                item.updated_at,
                item.completed_at,
                item.parent_id,
                item.page_id,
                if item.deleted { 1 } else { 0 },
            ],
        );
    }

    pub fn mark_deleted(&self, id: &str, updated_at: i64) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            "UPDATE todos SET deleted = 1, updated_at = MAX(updated_at, ?1) WHERE id = ?2 OR parent_id = ?2",
            params![updated_at, id],
        );
    }

    pub fn count_visible_children(&self, parent_id: &str) -> usize {
        let conn = self.conn.lock().expect("store lock");
        conn.query_row(
            "SELECT COUNT(*) FROM todos WHERE deleted = 0 AND parent_id = ?1",
            params![parent_id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize
    }

    pub fn list_deleted(&self) -> Vec<TodoItem> {
        let conn = self.conn.lock().expect("store lock");
        let mut stmt = match conn.prepare(
            r#"
            SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
            FROM todos
            WHERE deleted = 1
            ORDER BY updated_at DESC
            LIMIT 120
            "#,
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(TodoItem {
                id: r.get(0)?,
                title: r.get(1)?,
                done: r.get::<_, i64>(2)? != 0,
                priority: r.get::<_, i64>(3)?.clamp(0, 2) as u8,
                sort_order: r.get(4)?,
                created_at: r.get(5)?,
                updated_at: r.get(6)?,
                completed_at: r.get(7)?,
                parent_id: r.get(8)?,
                page_id: r.get(9)?,
                deleted: r.get::<_, i64>(10)? != 0,
            })
        });
        match rows {
            Ok(iter) => iter.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Restores a soft-deleted todo locally. If it is a parent, cascades restoration to its deleted children;
    /// if it is a child whose parent is deleted, restores the parent as well.
    pub fn restore_deleted_local(&self, id: &str, updated_at: i64) -> Option<TodoItem> {
        let item = self.get_todo(id)?;
        let conn = self.conn.lock().expect("store lock");

        // If item's page was deleted, bring it back to 默认 (NULL) so it is visible
        let effective_page = match &item.page_id {
            Some(pid) => {
                let alive: bool = conn
                    .query_row(
                        "SELECT deleted = 0 FROM pages WHERE id = ?1",
                        params![pid],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .unwrap_or(0)
                    != 0;
                if alive { Some(pid.clone()) } else { None }
            }
            None => None,
        };

        let ts = updated_at.max(item.updated_at + 1);
        let _ = conn.execute(
            "UPDATE todos SET deleted = 0, page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE id = ?3",
            params![effective_page, ts, id],
        );

        if item.parent_id.is_none() {
            let _ = conn.execute(
                "UPDATE todos SET deleted = 0, page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE parent_id = ?3 AND deleted = 1",
                params![effective_page, ts, id],
            );
        } else if let Some(ref pid) = item.parent_id {
            let _ = conn.execute(
                "UPDATE todos SET deleted = 0, page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE id = ?3 AND deleted = 1",
                params![effective_page, ts, pid],
            );
        }
        drop(conn);
        self.get_todo(id)
    }

    pub fn clear_all_todos(&self) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute("DELETE FROM todos", []);
        let _ = conn.execute("DELETE FROM pages", []);
        let _ = conn.execute("DELETE FROM outbox", []);
        let _ = conn.execute("DELETE FROM meta WHERE k = 'last_sync_ms'", []);
    }

    /// Keep current non-deleted local pages & todos and re-queue them with fresh UUIDs to merge into a newly imported account.
    pub fn requeue_local_for_merge(&self) {
        let existing_pages = self.list_pages();
        let existing = self.list_visible();
        self.clear_all_todos();
        let now = todoru_core::now_ms();
        let mut page_id_map = std::collections::HashMap::new();
        for mut page in existing_pages {
            let new_pid = todoru_core::new_id();
            page_id_map.insert(page.id.clone(), new_pid.clone());
            page.id = new_pid;
            page.updated_at = now;
            self.upsert_page(&page);
            self.push_outbox(&OutboxOp::PageCreate { page });
        }

        let mut id_map = std::collections::HashMap::new();
        for item in &existing {
            id_map.insert(item.id.clone(), todoru_core::new_id());
        }
        // Queue parents before children so parent_id always exists first on server
        let (parents, children): (Vec<_>, Vec<_>) = existing
            .into_iter()
            .partition(|it| it.parent_id.is_none());
        for mut item in parents.into_iter().chain(children.into_iter()) {
            let new_todo_id = id_map
                .get(&item.id)
                .cloned()
                .unwrap_or_else(todoru_core::new_id);
            let remapped_parent = item
                .parent_id
                .as_ref()
                .and_then(|pid| id_map.get(pid).cloned());
            let remapped_page = item
                .page_id
                .as_ref()
                .and_then(|pid| page_id_map.get(pid).cloned());
            let was_done = item.done;
            let comp_at = item.completed_at;
            item.id = new_todo_id.clone();
            item.parent_id = remapped_parent;
            item.page_id = remapped_page;
            item.updated_at = now;
            self.upsert_todo(&item);
            self.push_outbox(&OutboxOp::Create { item: item.clone() });
            if was_done {
                self.push_outbox(&OutboxOp::Update {
                    id: new_todo_id,
                    req: UpdateTodoRequest {
                        done: Some(true),
                        completed_at: Some(comp_at.or(Some(now))),
                        updated_at: Some(now + 1),
                        ..Default::default()
                    },
                });
            }
        }
    }

    pub fn push_outbox(&self, op: &OutboxOp) {
        if let Ok(json) = serde_json::to_string(op) {
            let conn = self.conn.lock().expect("store lock");
            let _ = conn.execute("INSERT INTO outbox (payload) VALUES (?1)", params![json]);
        }
    }

    pub fn peek_outbox(&self) -> Vec<OutboxEntry> {
        let conn = self.conn.lock().expect("store lock");
        let mut stmt = match conn.prepare("SELECT seq, payload FROM outbox ORDER BY seq ASC") {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            let seq: i64 = r.get(0)?;
            let payload: String = r.get(1)?;
            Ok((seq, payload))
        });
        match rows {
            Ok(iter) => iter
                .filter_map(Result::ok)
                .filter_map(|(seq, p)| {
                    serde_json::from_str::<OutboxOp>(&p)
                        .ok()
                        .map(|op| OutboxEntry { seq, op })
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn pop_outbox(&self, seq: i64) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute("DELETE FROM outbox WHERE seq = ?1", params![seq]);
    }

    pub fn get_meta(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().expect("store lock");
        conn.query_row("SELECT v FROM meta WHERE k = ?1", params![key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, val: &str) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute(
            "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![key, val],
        );
    }

    pub fn last_sync_ms(&self) -> Option<i64> {
        self.get_meta("last_sync_ms").and_then(|s| s.parse().ok())
    }

    pub fn set_last_sync_ms(&self, ms: i64) {
        self.set_meta("last_sync_ms", &ms.to_string());
    }

    pub fn clear_last_sync_ms(&self) {
        let conn = self.conn.lock().expect("store lock");
        let _ = conn.execute("DELETE FROM meta WHERE k = 'last_sync_ms'", []);
    }
}
