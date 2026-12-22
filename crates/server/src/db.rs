use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex};
use thiserror::Error;
use todoru_core::{
    CreatePageRequest, CreateTodoRequest, PageItem, TodoItem, UpdatePageRequest, UpdateTodoRequest,
    UserProfile, clamp_priority, new_id, now_ms,
};

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("user already exists: {0}")]
    UserExists(String),
    #[error("user not found: {0}")]
    UserNotFound(String),
    #[error("token not found: {0}")]
    TokenNotFound(String),
    #[error("todo not found: {0}")]
    TodoNotFound(String),
    #[error("page not found: {0}")]
    PageNotFound(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone)]
pub struct UserSummary {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub token_count: i64,
    pub active_todos: i64,
}

#[derive(Debug, Clone)]
pub struct TokenSummary {
    pub id: String,
    pub label: String,
    pub last_used_at: Option<i64>,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS users (
                id          TEXT PRIMARY KEY,
                name        TEXT NOT NULL UNIQUE,
                email       TEXT,
                created_at  INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS tokens (
                id           TEXT PRIMARY KEY,
                user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                token_hash   TEXT NOT NULL UNIQUE,
                label        TEXT NOT NULL DEFAULT 'default',
                created_at   INTEGER NOT NULL,
                last_used_at INTEGER
            );

            CREATE TABLE IF NOT EXISTS pages (
                id          TEXT PRIMARY KEY,
                user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                name        TEXT NOT NULL,
                sort_order  REAL NOT NULL DEFAULT 0,
                created_at  INTEGER NOT NULL,
                updated_at  INTEGER NOT NULL,
                deleted     INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS todos (
                id           TEXT PRIMARY KEY,
                user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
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

            CREATE INDEX IF NOT EXISTS idx_tokens_hash ON tokens(token_hash);
            CREATE INDEX IF NOT EXISTS idx_todos_user_updated ON todos(user_id, updated_at);
            CREATE INDEX IF NOT EXISTS idx_pages_user_updated ON pages(user_id, updated_at);
            "#,
        )?;
        // Safe idempotent migrations for existing databases
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN completed_at INTEGER", []);
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN parent_id TEXT", []);
        let _ = conn.execute("ALTER TABLE todos ADD COLUMN page_id TEXT", []);
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_todos_parent ON todos(user_id, parent_id)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_todos_page ON todos(user_id, page_id)",
            [],
        );
        Ok(())
    }

    pub fn create_user(
        &self,
        name: &str,
        email: Option<&str>,
        initial_label: &str,
    ) -> Result<(String, String, String), DbError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DbError::InvalidInput("user name cannot be empty".into()));
        }
        let conn = self.conn.lock().expect("db lock poisoned");
        let exists: Option<String> = conn
            .query_row("SELECT id FROM users WHERE name = ?1", params![name], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_some() {
            return Err(DbError::UserExists(name.to_string()));
        }

        let user_id = new_id();
        let now = now_ms();
        conn.execute(
            "INSERT INTO users (id, name, email, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![user_id, name, email, now],
        )?;

        let (token_id, raw_token) = insert_token(&conn, &user_id, initial_label, now)?;
        Ok((user_id, token_id, raw_token))
    }

    pub fn list_users(&self) -> Result<Vec<UserSummary>, DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut stmt = conn.prepare(
            r#"
            SELECT
                u.id,
                u.name,
                u.email,
                (SELECT COUNT(*) FROM tokens t WHERE t.user_id = u.id) AS token_count,
                (SELECT COUNT(*) FROM todos td WHERE td.user_id = u.id AND td.deleted = 0 AND td.done = 0) AS active_todos
            FROM users u
            ORDER BY u.created_at ASC
            "#,
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UserSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                email: r.get(2)?,
                token_count: r.get(3)?,
                active_todos: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_user(&self, name: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let changed = conn.execute("DELETE FROM users WHERE name = ?1", params![name])?;
        if changed == 0 {
            return Err(DbError::UserNotFound(name.to_string()));
        }
        Ok(())
    }

    pub fn add_token(&self, username: &str, label: &str) -> Result<(String, String), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let user_id: Option<String> = conn
            .query_row(
                "SELECT id FROM users WHERE name = ?1",
                params![username],
                |r| r.get(0),
            )
            .optional()?;
        let user_id = user_id.ok_or_else(|| DbError::UserNotFound(username.to_string()))?;
        insert_token(&conn, &user_id, label, now_ms())
    }

    pub fn list_tokens(&self, username: &str) -> Result<Vec<TokenSummary>, DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let user_id: Option<String> = conn
            .query_row(
                "SELECT id FROM users WHERE name = ?1",
                params![username],
                |r| r.get(0),
            )
            .optional()?;
        let user_id = user_id.ok_or_else(|| DbError::UserNotFound(username.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, last_used_at FROM tokens WHERE user_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![user_id], |r| {
            Ok(TokenSummary {
                id: r.get(0)?,
                label: r.get(1)?,
                last_used_at: r.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn revoke_token(&self, token_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let changed = conn.execute("DELETE FROM tokens WHERE id = ?1", params![token_id])?;
        if changed == 0 {
            return Err(DbError::TokenNotFound(token_id.to_string()));
        }
        Ok(())
    }

    pub fn authenticate_token(&self, raw_token: &str) -> Result<Option<UserProfile>, DbError> {
        let hash = hash_token(raw_token);
        let conn = self.conn.lock().expect("db lock poisoned");
        let found: Option<(String, String, String, String)> = conn
            .query_row(
                r#"
                SELECT t.id, u.id, u.name, t.label
                FROM tokens t
                JOIN users u ON u.id = t.user_id
                WHERE t.token_hash = ?1
                "#,
                params![hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        if let Some((token_id, user_id, name, token_label)) = found {
            let _ = conn.execute(
                "UPDATE tokens SET last_used_at = ?1 WHERE id = ?2",
                params![now_ms(), token_id],
            );
            Ok(Some(UserProfile {
                user_id,
                name,
                token_label,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn list_todos(
        &self,
        user_id: &str,
        since: Option<i64>,
        include_deleted: bool,
    ) -> Result<Vec<TodoItem>, DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut out = Vec::new();

        if let Some(since_ts) = since {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
                FROM todos
                WHERE user_id = ?1 AND updated_at > ?2
                ORDER BY done ASC, priority DESC, sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id, since_ts], row_to_todo)?;
            for row in rows {
                out.push(row?);
            }
        } else if include_deleted {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
                FROM todos
                WHERE user_id = ?1
                ORDER BY done ASC, priority DESC, sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id], row_to_todo)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
                FROM todos
                WHERE user_id = ?1 AND deleted = 0
                ORDER BY done ASC, priority DESC, sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id], row_to_todo)?;
            for row in rows {
                out.push(row?);
            }
        }

        Ok(out)
    }

    pub fn list_pages(
        &self,
        user_id: &str,
        since: Option<i64>,
        include_deleted: bool,
    ) -> Result<Vec<PageItem>, DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut out = Vec::new();
        if let Some(since_ts) = since {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, name, sort_order, created_at, updated_at, deleted
                FROM pages
                WHERE user_id = ?1 AND updated_at > ?2
                ORDER BY sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id, since_ts], row_to_page)?;
            for row in rows {
                out.push(row?);
            }
        } else if include_deleted {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, name, sort_order, created_at, updated_at, deleted
                FROM pages
                WHERE user_id = ?1
                ORDER BY sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id], row_to_page)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, name, sort_order, created_at, updated_at, deleted
                FROM pages
                WHERE user_id = ?1 AND deleted = 0
                ORDER BY sort_order ASC, created_at ASC
                "#,
            )?;
            let rows = stmt.query_map(params![user_id], row_to_page)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn create_page(&self, user_id: &str, req: CreatePageRequest) -> Result<PageItem, DbError> {
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return Err(DbError::InvalidInput("page name cannot be empty".into()));
        }
        let now = now_ms();
        let updated_at = req.updated_at.unwrap_or(now).max(now);
        let id = req
            .id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(new_id);

        let conn = self.conn.lock().expect("db lock poisoned");

        if let Some(existing_owner) = conn
            .query_row(
                "SELECT user_id FROM pages WHERE id = ?1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if existing_owner != user_id {
                return Err(DbError::InvalidInput("page id conflict".into()));
            }
            conn.execute(
                r#"
                UPDATE pages
                SET name = ?1, updated_at = ?2, deleted = 0
                WHERE id = ?3 AND user_id = ?4
                "#,
                params![name, updated_at, id, user_id],
            )?;
            return fetch_page(&conn, user_id, &id);
        }

        let sort_order = match req.sort_order {
            Some(v) => v,
            None => {
                let max_order: Option<f64> = conn
                    .query_row(
                        "SELECT MAX(sort_order) FROM pages WHERE user_id = ?1 AND deleted = 0",
                        params![user_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                max_order.unwrap_or(0.0) + 1000.0
            }
        };

        conn.execute(
            r#"
            INSERT INTO pages (id, user_id, name, sort_order, created_at, updated_at, deleted)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)
            "#,
            params![id, user_id, name, sort_order, now, updated_at],
        )?;

        fetch_page(&conn, user_id, &id)
    }

    pub fn update_page(
        &self,
        user_id: &str,
        id: &str,
        req: UpdatePageRequest,
    ) -> Result<PageItem, DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let existing = fetch_page(&conn, user_id, id)?;

        let now = now_ms();
        let incoming_ts = req.updated_at.unwrap_or(now);
        if req.updated_at.is_some() && incoming_ts < existing.updated_at {
            return Ok(existing);
        }

        let next_name = match req.name {
            Some(n) => {
                let trimmed = n.trim().to_string();
                if trimmed.is_empty() {
                    return Err(DbError::InvalidInput("page name cannot be empty".into()));
                }
                trimmed
            }
            None => existing.name,
        };
        let next_sort = req.sort_order.unwrap_or(existing.sort_order);
        let next_updated = incoming_ts.max(now).max(existing.updated_at + 1);

        conn.execute(
            r#"
            UPDATE pages
            SET name = ?1, sort_order = ?2, updated_at = ?3
            WHERE id = ?4 AND user_id = ?5
            "#,
            params![next_name, next_sort, next_updated, id, user_id],
        )?;

        fetch_page(&conn, user_id, id)
    }

    pub fn delete_page(
        &self,
        user_id: &str,
        id: &str,
        delete_todos: bool,
    ) -> Result<(i64, Vec<TodoItem>, Vec<String>), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let existing = fetch_page(&conn, user_id, id)?;
        let updated_at = now_ms().max(existing.updated_at + 1);

        conn.execute(
            "UPDATE pages SET deleted = 1, updated_at = ?1 WHERE id = ?2 AND user_id = ?3",
            params![updated_at, id, user_id],
        )?;

        let mut affected_ids = Vec::new();
        {
            let mut stmt = conn.prepare(
                r#"
                SELECT id FROM todos
                WHERE user_id = ?1 AND deleted = 0
                  AND (page_id = ?2 OR parent_id IN (SELECT id FROM todos WHERE user_id = ?1 AND page_id = ?2))
                "#,
            )?;
            let rows = stmt.query_map(params![user_id, id], |r| r.get::<_, String>(0))?;
            for r in rows {
                affected_ids.push(r?);
            }
        }

        if delete_todos {
            if !affected_ids.is_empty() {
                conn.execute(
                    r#"
                    UPDATE todos
                    SET deleted = 1, updated_at = MAX(updated_at + 1, ?1)
                    WHERE user_id = ?2 AND deleted = 0
                      AND (page_id = ?3 OR parent_id IN (SELECT id FROM todos WHERE user_id = ?2 AND page_id = ?3))
                    "#,
                    params![updated_at, user_id, id],
                )?;
            }
            Ok((updated_at, Vec::new(), affected_ids))
        } else {
            let mut moved = Vec::new();
            if !affected_ids.is_empty() {
                conn.execute(
                    r#"
                    UPDATE todos
                    SET page_id = NULL, updated_at = MAX(updated_at + 1, ?1)
                    WHERE user_id = ?2 AND deleted = 0
                      AND (page_id = ?3 OR parent_id IN (SELECT id FROM todos WHERE user_id = ?2 AND page_id = ?3))
                    "#,
                    params![updated_at, user_id, id],
                )?;
                for tid in &affected_ids {
                    if let Ok(it) = fetch_todo(&conn, user_id, tid) {
                        moved.push(it);
                    }
                }
            }
            Ok((updated_at, moved, Vec::new()))
        }
    }

    pub fn create_todo(&self, user_id: &str, req: CreateTodoRequest) -> Result<TodoItem, DbError> {
        let title = req.title.trim().to_string();
        if title.is_empty() {
            return Err(DbError::InvalidInput("title cannot be empty".into()));
        }
        let priority = clamp_priority(req.priority);
        let now = now_ms();
        let updated_at = req.updated_at.unwrap_or(now).max(now);
        let id = req
            .id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(new_id);

        let conn = self.conn.lock().expect("db lock poisoned");

        // Enforce strict 1-level parent_id hierarchy (if target parent itself has a parent, flatten to top-level)
        let resolved_parent = resolve_top_level_parent(&conn, user_id, req.parent_id.as_deref())?;
        // Sub-todos always inherit their parent's page_id if the parent exists
        let resolved_page = if let Some(ref pid) = resolved_parent {
            conn.query_row(
                "SELECT page_id FROM todos WHERE id = ?1 AND user_id = ?2",
                params![pid, user_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten()
            .or_else(|| normalize_opt_id(req.page_id.as_deref()))
        } else {
            normalize_opt_id(req.page_id.as_deref())
        };

        // Idempotent upsert if same user already created this id (offline retry safe)
        if let Some(existing_owner) = conn
            .query_row(
                "SELECT user_id FROM todos WHERE id = ?1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if existing_owner != user_id {
                return Err(DbError::InvalidInput("todo id conflict".into()));
            }
            conn.execute(
                r#"
                UPDATE todos
                SET title = ?1, priority = ?2, updated_at = ?3, parent_id = ?4, page_id = ?5, deleted = 0
                WHERE id = ?6 AND user_id = ?7
                "#,
                params![
                    title,
                    priority as i64,
                    updated_at,
                    resolved_parent,
                    resolved_page,
                    id,
                    user_id
                ],
            )?;
            return fetch_todo(&conn, user_id, &id);
        }

        let sort_order = match req.sort_order {
            Some(v) => v,
            None => {
                let max_order: Option<f64> = conn
                    .query_row(
                        "SELECT MAX(sort_order) FROM todos WHERE user_id = ?1 AND deleted = 0",
                        params![user_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                max_order.unwrap_or(0.0) + 1000.0
            }
        };

        conn.execute(
            r#"
            INSERT INTO todos (id, user_id, title, done, priority, sort_order, created_at, updated_at, parent_id, page_id, deleted)
            VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, 0)
            "#,
            params![
                id,
                user_id,
                title,
                priority as i64,
                sort_order,
                now,
                updated_at,
                resolved_parent,
                resolved_page
            ],
        )?;

        fetch_todo(&conn, user_id, &id)
    }

    pub fn update_todo(
        &self,
        user_id: &str,
        id: &str,
        req: UpdateTodoRequest,
    ) -> Result<(TodoItem, Vec<TodoItem>), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let existing = fetch_todo(&conn, user_id, id)?;

        let now = now_ms();
        let incoming_ts = req.updated_at.unwrap_or(now);

        // Last-Write-Wins guard for out-of-order offline retries
        if req.updated_at.is_some() && incoming_ts < existing.updated_at {
            return Ok((existing, Vec::new()));
        }

        let next_title = match req.title {
            Some(t) => {
                let trimmed = t.trim().to_string();
                if trimmed.is_empty() {
                    return Err(DbError::InvalidInput("title cannot be empty".into()));
                }
                trimmed
            }
            None => existing.title,
        };
        let next_done = req.done.unwrap_or(existing.done);
        let next_priority = req
            .priority
            .map(clamp_priority)
            .unwrap_or(existing.priority);
        let next_sort = req.sort_order.unwrap_or(existing.sort_order);
        let next_updated = incoming_ts.max(now).max(existing.updated_at + 1);
        let next_completed_at = match req.completed_at {
            Some(explicit) => explicit,
            None => {
                if next_done && !existing.done {
                    Some(next_updated)
                } else if !next_done {
                    None
                } else {
                    existing.completed_at.or(Some(existing.updated_at))
                }
            }
        };

        let next_parent_id = match req.parent_id {
            Some(explicit) => {
                let resolved = resolve_top_level_parent(&conn, user_id, explicit.as_deref())?;
                if resolved.as_deref() == Some(id) {
                    None
                } else {
                    resolved
                }
            }
            None => existing.parent_id.clone(),
        };

        // Sub-todos cannot move independently across pages; top-level todos cascade page_id to children
        let (mut next_page_id, cascade_children) = if next_parent_id.is_some() {
            (existing.page_id.clone(), false)
        } else {
            match req.page_id {
                Some(explicit) => {
                    let norm = normalize_opt_id(explicit.as_deref());
                    let changed = norm != existing.page_id;
                    (norm, changed)
                }
                None => (existing.page_id.clone(), false),
            }
        };

        let next_deleted = req.deleted.unwrap_or(existing.deleted);
        let restoring = existing.deleted && !next_deleted;

        // If restoring a todo whose page was deleted, move it back to 默认 (NULL) so it is visible
        if restoring {
            if let Some(ref pid) = next_page_id {
                let page_alive: bool = conn
                    .query_row(
                        "SELECT deleted = 0 FROM pages WHERE id = ?1 AND user_id = ?2",
                        params![pid, user_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .unwrap_or(0)
                    != 0;
                if !page_alive {
                    next_page_id = None;
                }
            }
        }

        conn.execute(
            r#"
            UPDATE todos
            SET title = ?1, done = ?2, priority = ?3, sort_order = ?4, updated_at = ?5, completed_at = ?6, parent_id = ?7, page_id = ?8, deleted = ?9
            WHERE id = ?10 AND user_id = ?11
            "#,
            params![
                next_title,
                if next_done { 1 } else { 0 },
                next_priority as i64,
                next_sort,
                next_updated,
                next_completed_at,
                next_parent_id,
                next_page_id,
                if next_deleted { 1 } else { 0 },
                id,
                user_id
            ],
        )?;

        let mut cascaded = Vec::new();
        if restoring {
            if next_parent_id.is_none() {
                // Restoring a parent cascades restoration to all its deleted children
                let mut child_ids = Vec::new();
                {
                    let mut stmt = conn.prepare(
                        "SELECT id FROM todos WHERE parent_id = ?1 AND user_id = ?2 AND deleted = 1",
                    )?;
                    let rows = stmt.query_map(params![id, user_id], |r| r.get::<_, String>(0))?;
                    for r in rows {
                        child_ids.push(r?);
                    }
                }
                if !child_ids.is_empty() {
                    conn.execute(
                        "UPDATE todos SET deleted = 0, page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE parent_id = ?3 AND user_id = ?4 AND deleted = 1",
                        params![next_page_id, next_updated, id, user_id],
                    )?;
                    for cid in &child_ids {
                        if let Ok(c) = fetch_todo(&conn, user_id, cid) {
                            cascaded.push(c);
                        }
                    }
                }
            } else if let Some(ref pid) = next_parent_id {
                // Restoring a child whose parent is deleted also restores the parent so the child stays visible
                if let Ok(parent) = fetch_todo(&conn, user_id, pid) {
                    if parent.deleted {
                        conn.execute(
                            "UPDATE todos SET deleted = 0, page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE id = ?3 AND user_id = ?4",
                            params![next_page_id, next_updated, pid, user_id],
                        )?;
                        if let Ok(restored_parent) = fetch_todo(&conn, user_id, pid) {
                            cascaded.push(restored_parent);
                        }
                    }
                }
            }
        }
        if cascade_children {
            let mut child_ids = Vec::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT id FROM todos WHERE parent_id = ?1 AND user_id = ?2 AND deleted = 0",
                )?;
                let rows = stmt.query_map(params![id, user_id], |r| r.get::<_, String>(0))?;
                for r in rows {
                    child_ids.push(r?);
                }
            }
            if !child_ids.is_empty() {
                conn.execute(
                    "UPDATE todos SET page_id = ?1, updated_at = MAX(updated_at + 1, ?2) WHERE parent_id = ?3 AND user_id = ?4 AND deleted = 0",
                    params![next_page_id, next_updated, id, user_id],
                )?;
                for cid in &child_ids {
                    if let Ok(c) = fetch_todo(&conn, user_id, cid) {
                        cascaded.push(c);
                    }
                }
            }
        }

        let item = fetch_todo(&conn, user_id, id)?;
        Ok((item, cascaded))
    }

    pub fn delete_todo(&self, user_id: &str, id: &str) -> Result<(i64, Vec<String>), DbError> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let existing = fetch_todo(&conn, user_id, id)?;
        let updated_at = now_ms().max(existing.updated_at + 1);
        conn.execute(
            "UPDATE todos SET deleted = 1, updated_at = ?1 WHERE id = ?2 AND user_id = ?3",
            params![updated_at, id, user_id],
        )?;
        // Also soft-delete direct children so no orphaned sub-todos remain
        let mut child_ids = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id FROM todos WHERE parent_id = ?1 AND user_id = ?2 AND deleted = 0",
            )?;
            let rows = stmt.query_map(params![id, user_id], |r| r.get::<_, String>(0))?;
            for r in rows {
                child_ids.push(r?);
            }
        }
        if !child_ids.is_empty() {
            conn.execute(
                "UPDATE todos SET deleted = 1, updated_at = MAX(updated_at + 1, ?1) WHERE parent_id = ?2 AND user_id = ?3 AND deleted = 0",
                params![updated_at, id, user_id],
            )?;
        }
        Ok((updated_at, child_ids))
    }
}

fn resolve_top_level_parent(
    conn: &Connection,
    user_id: &str,
    raw_parent: Option<&str>,
) -> Result<Option<String>, DbError> {
    let Some(pid) = raw_parent.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let found: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT id, parent_id FROM todos WHERE id = ?1 AND user_id = ?2",
            params![pid, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match found {
        Some((_id, Some(grandparent))) if !grandparent.trim().is_empty() => Ok(Some(grandparent)),
        Some((id, _)) => Ok(Some(id)),
        // If parent hasn't synced yet (offline out-of-order create), preserve the id as-is
        None => Ok(Some(pid.to_string())),
    }
}

fn normalize_opt_id(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn fetch_page(conn: &Connection, user_id: &str, id: &str) -> Result<PageItem, DbError> {
    conn.query_row(
        r#"
        SELECT id, name, sort_order, created_at, updated_at, deleted
        FROM pages
        WHERE id = ?1 AND user_id = ?2
        "#,
        params![id, user_id],
        row_to_page,
    )
    .optional()?
    .ok_or_else(|| DbError::PageNotFound(id.to_string()))
}

fn row_to_page(r: &rusqlite::Row<'_>) -> rusqlite::Result<PageItem> {
    Ok(PageItem {
        id: r.get(0)?,
        name: r.get(1)?,
        sort_order: r.get(2)?,
        created_at: r.get(3)?,
        updated_at: r.get(4)?,
        deleted: r.get::<_, i64>(5)? != 0,
    })
}

fn fetch_todo(conn: &Connection, user_id: &str, id: &str) -> Result<TodoItem, DbError> {
    conn.query_row(
        r#"
        SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
        FROM todos
        WHERE id = ?1 AND user_id = ?2
        "#,
        params![id, user_id],
        row_to_todo,
    )
    .optional()?
    .ok_or_else(|| DbError::TodoNotFound(id.to_string()))
}

fn row_to_todo(r: &rusqlite::Row<'_>) -> rusqlite::Result<TodoItem> {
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
}

fn insert_token(
    conn: &Connection,
    user_id: &str,
    label: &str,
    now: i64,
) -> Result<(String, String), DbError> {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let raw_token = format!("tdr_{}", hex::encode(bytes));
    let token_hash = hash_token(&raw_token);
    let token_id = new_id();
    let label = if label.trim().is_empty() {
        "default"
    } else {
        label.trim()
    };

    conn.execute(
        "INSERT INTO tokens (id, user_id, token_hash, label, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![token_id, user_id, token_hash, label, now],
    )?;

    Ok((token_id, raw_token))
}

pub fn hash_token(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}
