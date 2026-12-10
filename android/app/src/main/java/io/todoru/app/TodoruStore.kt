package io.todoru.app

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import org.json.JSONObject
import java.util.UUID

data class TodoItem(
    val id: String,
    val title: String,
    val done: Boolean,
    val priority: Int,
    val sortOrder: Double,
    val createdAt: Long,
    val updatedAt: Long,
    val completedAt: Long? = null,
    val parentId: String? = null,
    val deleted: Boolean = false
)

data class OutboxEntry(
    val seq: Long,
    val op: String,
    val payload: JSONObject
)

data class ConnectionConfig(
    val serverUrl: String,
    val token: String,
    val caPem: String
) {
    fun uri(): String = "todoru://${serverUrl.trimEnd('/')}#$token"
}

class TodoruStore(context: Context) : SQLiteOpenHelper(context, "todoru.db", null, 3) {

    private val prefs = context.applicationContext.getSharedPreferences("todoru_prefs", Context.MODE_PRIVATE)

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS todos (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                done INTEGER NOT NULL DEFAULT 0,
                priority INTEGER NOT NULL DEFAULT 0,
                sort_order REAL NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                completed_at INTEGER,
                parent_id TEXT,
                deleted INTEGER NOT NULL DEFAULT 0
            )
            """.trimIndent()
        )
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS outbox (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                op TEXT NOT NULL,
                payload TEXT NOT NULL
            )
            """.trimIndent()
        )
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        if (oldVersion < 2) {
            try {
                db.execSQL("ALTER TABLE todos ADD COLUMN completed_at INTEGER")
            } catch (_: Exception) {
            }
        }
        if (oldVersion < 3) {
            try {
                db.execSQL("ALTER TABLE todos ADD COLUMN parent_id TEXT")
            } catch (_: Exception) {
            }
        }
    }

    fun loadConfig(): ConnectionConfig? {
        val url = prefs.getString("server_url", null)?.trim().orEmpty()
        val token = prefs.getString("token", null)?.trim().orEmpty()
        if (url.isEmpty() || token.isEmpty()) return null
        val caPem = prefs.getString("ca_pem", "").orEmpty()
        return ConnectionConfig(url, token, caPem)
    }

    fun saveConfig(cfg: ConnectionConfig) {
        prefs.edit()
            .putString("server_url", cfg.serverUrl.trim().trimEnd('/'))
            .putString("token", cfg.token.trim())
            .putString("ca_pem", cfg.caPem.trim())
            .apply()
    }

    fun lastSyncMs(): Long? {
        val v = prefs.getLong("last_sync_ms", -1L)
        return if (v > 0L) v else null
    }

    fun setLastSyncMs(ms: Long) {
        prefs.edit().putLong("last_sync_ms", ms).apply()
    }

    fun clearLastSyncMs() {
        prefs.edit().remove("last_sync_ms").apply()
    }

    /**
     * One-time full resync trigger whenever DB schema adds new synced columns (e.g. parent_id),
     * preventing previously fetched rows from staying stuck with NULL parent_id.
     */
    fun ensureSchemaSyncVersion() {
        if (prefs.getInt("schema_sync_ver", 0) < 3) {
            prefs.edit()
                .remove("last_sync_ms")
                .putInt("schema_sync_ver", 3)
                .apply()
        }
    }

    fun isSynced(): Boolean = prefs.getBoolean("synced", false)

    fun syncReason(): String = prefs.getString("sync_reason", "未配置 Token").orEmpty()

    fun setSyncStatus(synced: Boolean, reason: String = "") {
        prefs.edit()
            .putBoolean("synced", synced)
            .putString("sync_reason", reason)
            .apply()
    }

    fun isOverlayEnabled(): Boolean = prefs.getBoolean("overlay_enabled", false)

    fun setOverlayEnabled(enabled: Boolean) {
        prefs.edit().putBoolean("overlay_enabled", enabled).apply()
    }

    fun isOverlayDockRight(): Boolean = prefs.getBoolean("overlay_dock_right", true)

    fun setOverlayDockRight(dockRight: Boolean) {
        prefs.edit().putBoolean("overlay_dock_right", dockRight).apply()
    }

    fun overlayYRatio(): Float = prefs.getFloat("overlay_y_ratio", 0.28f).coerceIn(0.06f, 0.85f)

    fun setOverlayYRatio(ratio: Float) {
        prefs.edit().putFloat("overlay_y_ratio", ratio.coerceIn(0.06f, 0.85f)).apply()
    }

    fun isAutoUpdateEnabled(): Boolean = prefs.getBoolean("auto_update", true)

    fun setAutoUpdateEnabled(enabled: Boolean) {
        prefs.edit().putBoolean("auto_update", enabled).apply()
    }

    fun updateProxy(): String = prefs.getString("update_proxy", DEFAULT_UPDATE_PROXY).orEmpty()

    fun setUpdateProxy(proxy: String) {
        prefs.edit().putString("update_proxy", proxy.trim()).apply()
    }

    fun pinnedExpandedIds(): Set<String> =
        prefs.getStringSet("pinned_expanded_ids", emptySet())?.toSet() ?: emptySet()

    fun togglePinnedExpanded(id: String): Boolean {
        val next = pinnedExpandedIds().toMutableSet()
        val nowPinned = if (next.contains(id)) {
            next.remove(id)
            false
        } else {
            next.add(id)
            true
        }
        prefs.edit().putStringSet("pinned_expanded_ids", next).apply()
        return nowPinned
    }

    fun removePinnedExpanded(id: String) {
        val cur = pinnedExpandedIds()
        if (cur.contains(id)) {
            val next = cur.toMutableSet().apply { remove(id) }
            prefs.edit().putStringSet("pinned_expanded_ids", next).apply()
        }
    }

    fun clearTodos() {
        writableDatabase.execSQL("DELETE FROM todos")
        writableDatabase.execSQL("DELETE FROM outbox")
        prefs.edit().remove("last_sync_ms").remove("pinned_expanded_ids").apply()
    }

    fun requeueLocalForMerge() {
        val existing = queryTodos("deleted = 0")
        clearTodos()
        val now = System.currentTimeMillis()
        val idMap = existing.associate { it.id to UUID.randomUUID().toString() }
        val ordered = existing.filter { it.parentId == null } + existing.filter { it.parentId != null }
        for (old in ordered) {
            val freshId = idMap[old.id] ?: UUID.randomUUID().toString()
            val freshParent = old.parentId?.let { idMap[it] }
            val item = old.copy(id = freshId, parentId = freshParent, updatedAt = now)
            upsertTodo(item)
            pushOutbox(
                "create",
                JSONObject().apply {
                    put("id", item.id)
                    put("title", item.title)
                    put("priority", item.priority)
                    put("sort_order", item.sortOrder)
                    if (item.parentId != null) put("parent_id", item.parentId)
                    put("updated_at", item.updatedAt)
                }
            )
            if (item.done) {
                pushOutbox(
                    "update",
                    JSONObject().apply {
                        put("id", item.id)
                        put("done", true)
                        put("completed_at", item.completedAt ?: now)
                        put("updated_at", now + 1)
                    }
                )
            }
        }
    }

    fun listAllNonDeleted(): List<TodoItem> = queryTodos("deleted = 0")

    fun listActive(): List<TodoItem> = queryTodos("deleted = 0 AND done = 0")

    fun listCompleted(): List<TodoItem> = queryTodos("deleted = 0 AND done = 1")
        .sortedByDescending { it.completedAt ?: it.updatedAt }

    private fun queryTodos(where: String): List<TodoItem> {
        val out = mutableListOf<TodoItem>()
        readableDatabase.rawQuery(
            """
            SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, deleted
            FROM todos
            WHERE $where
            ORDER BY done ASC, priority DESC, sort_order ASC, created_at ASC
            """.trimIndent(),
            null
        ).use { c ->
            while (c.moveToNext()) {
                out.add(
                    TodoItem(
                        id = c.getString(0),
                        title = c.getString(1),
                        done = c.getInt(2) != 0,
                        priority = c.getInt(3).coerceIn(0, 2),
                        sortOrder = c.getDouble(4),
                        createdAt = c.getLong(5),
                        updatedAt = c.getLong(6),
                        completedAt = if (c.isNull(7)) null else c.getLong(7),
                        parentId = if (c.isNull(8)) null else c.getString(8)?.takeIf { it.isNotBlank() },
                        deleted = c.getInt(9) != 0
                    )
                )
            }
        }
        return out
    }

    fun getTodo(id: String): TodoItem? {
        readableDatabase.rawQuery(
            "SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, deleted FROM todos WHERE id = ?",
            arrayOf(id)
        ).use { c ->
            if (!c.moveToFirst()) return null
            return TodoItem(
                id = c.getString(0),
                title = c.getString(1),
                done = c.getInt(2) != 0,
                priority = c.getInt(3).coerceIn(0, 2),
                sortOrder = c.getDouble(4),
                createdAt = c.getLong(5),
                updatedAt = c.getLong(6),
                completedAt = if (c.isNull(7)) null else c.getLong(7),
                parentId = if (c.isNull(8)) null else c.getString(8)?.takeIf { it.isNotBlank() },
                deleted = c.getInt(9) != 0
            )
        }
    }

    fun upsertTodo(item: TodoItem) {
        val existing = getTodo(item.id)
        if (existing != null && item.updatedAt < existing.updatedAt) return
        val cv = ContentValues().apply {
            put("id", item.id)
            put("title", item.title)
            put("done", if (item.done) 1 else 0)
            put("priority", item.priority.coerceIn(0, 2))
            put("sort_order", item.sortOrder)
            put("created_at", item.createdAt)
            put("updated_at", item.updatedAt)
            if (item.completedAt != null) put("completed_at", item.completedAt) else putNull("completed_at")
            if (!item.parentId.isNullOrBlank()) put("parent_id", item.parentId) else putNull("parent_id")
            put("deleted", if (item.deleted) 1 else 0)
        }
        writableDatabase.insertWithOnConflict("todos", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun createLocal(rawInput: String, parentId: String? = null): TodoItem? {
        val (prio, title) = parsePriorityPrefix(rawInput)
        if (title.isEmpty()) return null
        val cleanParent = parentId?.trim()?.takeIf { it.isNotEmpty() }
        val now = System.currentTimeMillis()
        val sort = nextSortOrder()
        val item = TodoItem(
            id = UUID.randomUUID().toString(),
            title = title,
            done = false,
            priority = prio,
            sortOrder = sort,
            createdAt = now,
            updatedAt = now,
            completedAt = null,
            parentId = cleanParent,
            deleted = false
        )
        upsertTodo(item)
        pushOutbox(
            "create",
            JSONObject().apply {
                put("id", item.id)
                put("title", item.title)
                put("priority", item.priority)
                put("sort_order", item.sortOrder)
                if (item.parentId != null) put("parent_id", item.parentId)
                put("updated_at", item.updatedAt)
            }
        )
        return item
    }

    fun toggleDoneLocal(id: String): TodoItem? {
        val cur = getTodo(id) ?: return null
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val nextDone = !cur.done
        val compAt = if (nextDone) now else null
        if (nextDone) removePinnedExpanded(id)
        val updated = cur.copy(done = nextDone, completedAt = compAt, updatedAt = now)
        upsertTodo(updated)
        pushOutbox(
            "update",
            JSONObject().apply {
                put("id", updated.id)
                put("done", updated.done)
                put("completed_at", compAt ?: JSONObject.NULL)
                put("updated_at", updated.updatedAt)
            }
        )
        return updated
    }

    fun cyclePriorityLocal(id: String): TodoItem? {
        val cur = getTodo(id) ?: return null
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val updated = cur.copy(priority = (cur.priority + 1) % 3, updatedAt = now)
        upsertTodo(updated)
        pushOutbox(
            "update",
            JSONObject().apply {
                put("id", updated.id)
                put("priority", updated.priority)
                put("updated_at", updated.updatedAt)
            }
        )
        return updated
    }

    fun updateTitleLocal(id: String, rawTitle: String): TodoItem? {
        val cur = getTodo(id) ?: return null
        val trimmed = rawTitle.trim()
        if (trimmed.isEmpty() || trimmed == cur.title) return cur
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val updated = cur.copy(title = trimmed, updatedAt = now)
        upsertTodo(updated)
        pushOutbox(
            "update",
            JSONObject().apply {
                put("id", updated.id)
                put("title", updated.title)
                put("updated_at", updated.updatedAt)
            }
        )
        return updated
    }

    fun deleteLocal(id: String) {
        val cur = getTodo(id) ?: return
        removePinnedExpanded(id)
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        upsertTodo(cur.copy(deleted = true, updatedAt = now))
        writableDatabase.execSQL(
            "UPDATE todos SET deleted = 1, updated_at = MAX(updated_at, ?) WHERE parent_id = ?",
            arrayOf(now, id)
        )
        pushOutbox("delete", JSONObject().apply { put("id", id) })
    }

    private fun nextSortOrder(): Double {
        readableDatabase.rawQuery("SELECT MAX(sort_order) FROM todos WHERE deleted = 0", null).use { c ->
            if (c.moveToFirst() && !c.isNull(0)) {
                return c.getDouble(0) + 1000.0
            }
        }
        return 1000.0
    }

    private fun pushOutbox(op: String, payload: JSONObject) {
        val cv = ContentValues().apply {
            put("op", op)
            put("payload", payload.toString())
        }
        writableDatabase.insert("outbox", null, cv)
    }

    fun peekOutbox(): List<OutboxEntry> {
        val out = mutableListOf<OutboxEntry>()
        readableDatabase.rawQuery("SELECT seq, op, payload FROM outbox ORDER BY seq ASC", null).use { c ->
            while (c.moveToNext()) {
                out.add(OutboxEntry(c.getLong(0), c.getString(1), JSONObject(c.getString(2))))
            }
        }
        return out
    }

    fun popOutbox(seq: Long) {
        writableDatabase.delete("outbox", "seq = ?", arrayOf(seq.toString()))
    }

    companion object {
        const val DEFAULT_UPDATE_PROXY = "127.0.0.1:7890"

        fun parseConnectionUri(raw: String): Pair<String, String>? {
            val trimmed = raw.trim()
            if (!trimmed.startsWith("todoru://")) return null
            val rest = trimmed.removePrefix("todoru://")
            val idx = rest.lastIndexOf('#')
            if (idx <= 0) return null
            val server = rest.substring(0, idx).trim().trimEnd('/')
            val token = rest.substring(idx + 1).trim()
            if (!(server.startsWith("http://") || server.startsWith("https://")) || token.isEmpty()) {
                return null
            }
            return server to token
        }

        fun parsePriorityPrefix(input: String): Pair<Int, String> {
            val t = input.trim()
            if (t.startsWith("!!")) {
                val rest = t.removePrefix("!!").trim()
                if (rest.isNotEmpty()) return 2 to rest
            }
            if (t.startsWith("!")) {
                val rest = t.removePrefix("!").trim()
                if (rest.isNotEmpty()) return 1 to rest
            }
            return 0 to t
        }
    }
}
