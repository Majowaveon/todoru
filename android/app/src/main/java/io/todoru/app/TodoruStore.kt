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
    val pageId: String? = null,
    val deleted: Boolean = false
)

data class PageItem(
    val id: String,
    val name: String,
    val sortOrder: Double,
    val createdAt: Long,
    val updatedAt: Long,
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

class TodoruStore(context: Context) : SQLiteOpenHelper(context, "todoru.db", null, 4) {

    private val prefs = context.applicationContext.getSharedPreferences("todoru_prefs", Context.MODE_PRIVATE)

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS pages (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                sort_order REAL NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                deleted INTEGER NOT NULL DEFAULT 0
            )
            """.trimIndent()
        )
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
                page_id TEXT,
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
        if (oldVersion < 4) {
            try {
                db.execSQL(
                    """
                    CREATE TABLE IF NOT EXISTS pages (
                        id TEXT PRIMARY KEY,
                        name TEXT NOT NULL,
                        sort_order REAL NOT NULL DEFAULT 0,
                        created_at INTEGER NOT NULL,
                        updated_at INTEGER NOT NULL,
                        deleted INTEGER NOT NULL DEFAULT 0
                    )
                    """.trimIndent()
                )
            } catch (_: Exception) {
            }
            try {
                db.execSQL("ALTER TABLE todos ADD COLUMN page_id TEXT")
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
        if (prefs.getInt("schema_sync_ver", 0) < 4) {
            prefs.edit()
                .remove("last_sync_ms")
                .putInt("schema_sync_ver", 4)
                .apply()
        }
    }

    fun activePageId(): String = prefs.getString("active_page_id", "")?.trim().orEmpty()

    fun setActivePageId(pageId: String) {
        prefs.edit().putString("active_page_id", pageId.trim()).apply()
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

    fun isDarkTheme(): Boolean = prefs.getBoolean("theme_is_dark", TodoruThemeTokens.DEFAULT_IS_DARK)

    fun setDarkTheme(isDark: Boolean) {
        prefs.edit().putBoolean("theme_is_dark", isDark).apply()
    }

    fun accentId(): Int = prefs.getInt("theme_accent_id", TodoruThemeTokens.DEFAULT_ACCENT_ID)
        .coerceIn(0, TodoruThemeTokens.ACCENTS.lastIndex)

    fun setAccentId(id: Int) {
        prefs.edit().putInt("theme_accent_id", id.coerceIn(0, TodoruThemeTokens.ACCENTS.lastIndex)).apply()
    }

    fun overlayOpacityPct(): Int {
        val raw = prefs.getInt("overlay_opacity_pct", TodoruThemeTokens.DEFAULT_OPACITY_PCT)
        return ((raw + 5) / 10 * 10).coerceIn(0, 100)
    }

    fun setOverlayOpacityPct(pct: Int) {
        val snapped = ((pct + 5) / 10 * 10).coerceIn(0, 100)
        prefs.edit().putInt("overlay_opacity_pct", snapped).apply()
    }

    fun showDecor(): Boolean = prefs.getBoolean("theme_show_decor", TodoruThemeTokens.DEFAULT_SHOW_DECOR)

    fun setShowDecor(show: Boolean) {
        prefs.edit().putBoolean("theme_show_decor", show).apply()
    }

    fun resolveTheme(applyOverlayOpacity: Boolean = false): TodoruThemeTokens.ResolvedTheme {
        return TodoruThemeTokens.resolve(
            isDark = isDarkTheme(),
            accentId = accentId(),
            opacityPct = if (applyOverlayOpacity) overlayOpacityPct() else 100,
            showDecor = showDecor()
        )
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
        writableDatabase.execSQL("DELETE FROM pages")
        writableDatabase.execSQL("DELETE FROM outbox")
        prefs.edit().remove("last_sync_ms").remove("pinned_expanded_ids").remove("active_page_id").apply()
    }

    fun requeueLocalForMerge() {
        val existingPages = listPages()
        val existing = queryTodos("deleted = 0")
        clearTodos()
        val now = System.currentTimeMillis()
        val pageIdMap = existingPages.associate { it.id to UUID.randomUUID().toString() }
        for (oldP in existingPages) {
            val freshPid = pageIdMap[oldP.id] ?: UUID.randomUUID().toString()
            val page = oldP.copy(id = freshPid, updatedAt = now)
            upsertPage(page)
            pushOutbox(
                "page_create",
                JSONObject().apply {
                    put("id", page.id)
                    put("name", page.name)
                    put("sort_order", page.sortOrder)
                    put("updated_at", page.updatedAt)
                }
            )
        }
        val idMap = existing.associate { it.id to UUID.randomUUID().toString() }
        val ordered = existing.filter { it.parentId == null } + existing.filter { it.parentId != null }
        for (old in ordered) {
            val freshId = idMap[old.id] ?: UUID.randomUUID().toString()
            val freshParent = old.parentId?.let { idMap[it] }
            val freshPage = old.pageId?.let { pageIdMap[it] }
            val item = old.copy(id = freshId, parentId = freshParent, pageId = freshPage, updatedAt = now)
            upsertTodo(item)
            pushOutbox(
                "create",
                JSONObject().apply {
                    put("id", item.id)
                    put("title", item.title)
                    put("priority", item.priority)
                    put("sort_order", item.sortOrder)
                    if (item.parentId != null) put("parent_id", item.parentId)
                    if (item.pageId != null) put("page_id", item.pageId)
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

    // ==================== PAGES CRUD & ORDERING ====================

    fun listPages(): List<PageItem> {
        val out = mutableListOf<PageItem>()
        readableDatabase.rawQuery(
            "SELECT id, name, sort_order, created_at, updated_at, deleted FROM pages WHERE deleted = 0 ORDER BY sort_order ASC, created_at ASC",
            null
        ).use { c ->
            while (c.moveToNext()) {
                out.add(
                    PageItem(
                        id = c.getString(0),
                        name = c.getString(1),
                        sortOrder = c.getDouble(2),
                        createdAt = c.getLong(3),
                        updatedAt = c.getLong(4),
                        deleted = c.getInt(5) != 0
                    )
                )
            }
        }
        return out
    }

    fun getPage(id: String): PageItem? {
        readableDatabase.rawQuery(
            "SELECT id, name, sort_order, created_at, updated_at, deleted FROM pages WHERE id = ?",
            arrayOf(id)
        ).use { c ->
            if (!c.moveToFirst()) return null
            return PageItem(
                id = c.getString(0),
                name = c.getString(1),
                sortOrder = c.getDouble(2),
                createdAt = c.getLong(3),
                updatedAt = c.getLong(4),
                deleted = c.getInt(5) != 0
            )
        }
    }

    fun upsertPage(page: PageItem) {
        val existing = getPage(page.id)
        if (existing != null && page.updatedAt < existing.updatedAt) return
        val cv = ContentValues().apply {
            put("id", page.id)
            put("name", page.name)
            put("sort_order", page.sortOrder)
            put("created_at", page.createdAt)
            put("updated_at", page.updatedAt)
            put("deleted", if (page.deleted) 1 else 0)
        }
        writableDatabase.insertWithOnConflict("pages", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun createPageLocal(rawName: String): PageItem? {
        val name = rawName.trim().take(20)
        if (name.isEmpty() || name == "默认") return null
        listPages().firstOrNull { it.name == name }?.let { return it }
        val now = System.currentTimeMillis()
        val sort = nextPageSortOrder()
        val page = PageItem(
            id = UUID.randomUUID().toString(),
            name = name,
            sortOrder = sort,
            createdAt = now,
            updatedAt = now,
            deleted = false
        )
        upsertPage(page)
        pushOutbox(
            "page_create",
            JSONObject().apply {
                put("id", page.id)
                put("name", page.name)
                put("sort_order", page.sortOrder)
                put("updated_at", page.updatedAt)
            }
        )
        return page
    }

    fun renamePageLocal(id: String, rawName: String): PageItem? {
        val cur = getPage(id) ?: return null
        val name = rawName.trim().take(20)
        if (name.isEmpty() || name == "默认" || name == cur.name) return cur
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val updated = cur.copy(name = name, updatedAt = now)
        upsertPage(updated)
        pushOutbox(
            "page_update",
            JSONObject().apply {
                put("id", updated.id)
                put("name", updated.name)
                put("updated_at", updated.updatedAt)
            }
        )
        return updated
    }

    fun pageTodoCount(pageId: String): Int {
        readableDatabase.rawQuery(
            "SELECT COUNT(*) FROM todos WHERE deleted = 0 AND page_id = ?",
            arrayOf(pageId)
        ).use { c ->
            return if (c.moveToFirst()) c.getInt(0) else 0
        }
    }

    fun deletePageLocal(id: String, deleteTodos: Boolean) {
        val cur = getPage(id) ?: return
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        upsertPage(cur.copy(deleted = true, updatedAt = now))
        if (deleteTodos) {
            writableDatabase.execSQL(
                """
                UPDATE todos SET deleted = 1, updated_at = MAX(updated_at + 1, ?)
                WHERE deleted = 0 AND (page_id = ? OR parent_id IN (SELECT id FROM todos WHERE page_id = ?))
                """.trimIndent(),
                arrayOf(now, id, id)
            )
        } else {
            writableDatabase.execSQL(
                """
                UPDATE todos SET page_id = NULL, updated_at = MAX(updated_at + 1, ?)
                WHERE deleted = 0 AND (page_id = ? OR parent_id IN (SELECT id FROM todos WHERE page_id = ?))
                """.trimIndent(),
                arrayOf(now, id, id)
            )
        }
        if (activePageId() == id) {
            setActivePageId("")
        }
        pushOutbox(
            "page_delete",
            JSONObject().apply {
                put("id", id)
                put("delete_todos", deleteTodos)
            }
        )
    }

    fun reorderPageLocal(pageId: String, targetIdx: Int) {
        val dragged = getPage(pageId) ?: return
        val others = listPages().filter { it.id != pageId }
        val otherOrders = others.map { it.sortOrder }
        val now = System.currentTimeMillis()
        val computed = computeInsertSortOrder(otherOrders, targetIdx)
        if (computed != null) {
            val updated = dragged.copy(sortOrder = computed, updatedAt = maxOf(now, dragged.updatedAt + 1))
            upsertPage(updated)
            pushOutbox(
                "page_update",
                JSONObject().apply {
                    put("id", updated.id)
                    put("sort_order", updated.sortOrder)
                    put("updated_at", updated.updatedAt)
                }
            )
        } else {
            val reordered = others.toMutableList()
            reordered.add(targetIdx.coerceIn(0, reordered.size), dragged)
            reordered.forEachIndexed { idx, pg ->
                val ns = (idx + 1) * 1000.0
                val updated = pg.copy(sortOrder = ns, updatedAt = maxOf(now, pg.updatedAt + 1))
                upsertPage(updated)
                pushOutbox(
                    "page_update",
                    JSONObject().apply {
                        put("id", updated.id)
                        put("sort_order", updated.sortOrder)
                        put("updated_at", updated.updatedAt)
                    }
                )
            }
        }
    }

    private fun nextPageSortOrder(): Double {
        readableDatabase.rawQuery("SELECT MAX(sort_order) FROM pages WHERE deleted = 0", null).use { c ->
            if (c.moveToFirst() && !c.isNull(0)) {
                return c.getDouble(0) + 1000.0
            }
        }
        return 1000.0
    }

    fun listAllNonDeleted(): List<TodoItem> = queryTodos("deleted = 0")

    fun listActive(): List<TodoItem> = queryTodos("deleted = 0 AND done = 0")

    fun listCompleted(): List<TodoItem> = queryTodos("deleted = 0 AND done = 1")
        .sortedByDescending { it.completedAt ?: it.updatedAt }

    fun listDeleted(): List<TodoItem> = queryTodos("deleted = 1")
        .sortedByDescending { it.updatedAt }
        .take(120)

    fun countVisibleChildren(parentId: String): Int {
        readableDatabase.rawQuery(
            "SELECT COUNT(*) FROM todos WHERE deleted = 0 AND parent_id = ?",
            arrayOf(parentId)
        ).use { c ->
            return if (c.moveToFirst()) c.getInt(0) else 0
        }
    }

    private fun queryTodos(where: String): List<TodoItem> {
        val out = mutableListOf<TodoItem>()
        readableDatabase.rawQuery(
            """
            SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted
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
                        pageId = if (c.isNull(9)) null else c.getString(9)?.takeIf { it.isNotBlank() },
                        deleted = c.getInt(10) != 0
                    )
                )
            }
        }
        return out
    }

    fun getTodo(id: String): TodoItem? {
        readableDatabase.rawQuery(
            "SELECT id, title, done, priority, sort_order, created_at, updated_at, completed_at, parent_id, page_id, deleted FROM todos WHERE id = ?",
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
                pageId = if (c.isNull(9)) null else c.getString(9)?.takeIf { it.isNotBlank() },
                deleted = c.getInt(10) != 0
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
            if (!item.pageId.isNullOrBlank()) put("page_id", item.pageId) else putNull("page_id")
            put("deleted", if (item.deleted) 1 else 0)
        }
        writableDatabase.insertWithOnConflict("todos", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun createLocal(rawInput: String, parentId: String? = null, pageId: String? = null): TodoItem? {
        val (prio, title) = parsePriorityPrefix(rawInput)
        if (title.isEmpty()) return null
        val cleanParent = parentId?.trim()?.takeIf { it.isNotEmpty() }
        val resolvedPage = if (cleanParent != null) {
            getTodo(cleanParent)?.pageId
        } else {
            pageId?.trim()?.takeIf { it.isNotEmpty() }
        }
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
            pageId = resolvedPage,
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
                if (item.pageId != null) put("page_id", item.pageId)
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
        return setPriorityLocal(id, (cur.priority + 1) % 3)
    }

    fun setPriorityLocal(id: String, priority: Int): TodoItem? {
        val cur = getTodo(id) ?: return null
        val nextP = priority.coerceIn(0, 2)
        if (cur.priority == nextP) return cur
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val updated = cur.copy(priority = nextP, updatedAt = now)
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

    fun moveTodoToPageLocal(id: String, targetPageId: String?): Boolean {
        val cur = getTodo(id) ?: return false
        if (cur.parentId != null) return false
        val nextPage = targetPageId?.trim()?.takeIf { it.isNotEmpty() }
        if (cur.pageId == nextPage) return false
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val updated = cur.copy(pageId = nextPage, updatedAt = now)
        upsertTodo(updated)
        if (nextPage != null) {
            writableDatabase.execSQL(
                "UPDATE todos SET page_id = ?, updated_at = MAX(updated_at + 1, ?) WHERE parent_id = ? AND deleted = 0",
                arrayOf(nextPage, now, id)
            )
        } else {
            writableDatabase.execSQL(
                "UPDATE todos SET page_id = NULL, updated_at = MAX(updated_at + 1, ?) WHERE parent_id = ? AND deleted = 0",
                arrayOf(now, id)
            )
        }
        pushOutbox(
            "update",
            JSONObject().apply {
                put("id", updated.id)
                put("page_id", nextPage ?: JSONObject.NULL)
                put("updated_at", updated.updatedAt)
            }
        )
        return true
    }

    fun reorderTodoLocal(todoId: String, activePageId: String, targetIdx: Int): Boolean {
        val dragged = getTodo(todoId) ?: return false
        val all = listActive()
        val others = if (dragged.parentId == null) {
            all.filter {
                it.parentId == null &&
                    (it.pageId ?: "") == activePageId &&
                    it.priority == dragged.priority &&
                    it.id != dragged.id
            }
        } else {
            all.filter {
                it.parentId == dragged.parentId &&
                    it.priority == dragged.priority &&
                    it.id != dragged.id
            }
        }
        if (others.isEmpty()) return false
        val now = System.currentTimeMillis()
        val computed = computeInsertSortOrder(others.map { it.sortOrder }, targetIdx)
        if (computed != null) {
            val updated = dragged.copy(sortOrder = computed, updatedAt = maxOf(now, dragged.updatedAt + 1))
            upsertTodo(updated)
            pushOutbox(
                "update",
                JSONObject().apply {
                    put("id", updated.id)
                    put("sort_order", updated.sortOrder)
                    put("updated_at", updated.updatedAt)
                }
            )
        } else {
            val reordered = others.toMutableList()
            reordered.add(targetIdx.coerceIn(0, reordered.size), dragged)
            reordered.forEachIndexed { idx, it ->
                val ns = (idx + 1) * 1000.0
                val updated = it.copy(sortOrder = ns, updatedAt = maxOf(now, it.updatedAt + 1))
                upsertTodo(updated)
                pushOutbox(
                    "update",
                    JSONObject().apply {
                        put("id", updated.id)
                        put("sort_order", updated.sortOrder)
                        put("updated_at", updated.updatedAt)
                    }
                )
            }
        }
        return true
    }

    private fun computeInsertSortOrder(others: List<Double>, targetIdx: Int): Double? {
        val idx = targetIdx.coerceIn(0, others.size)
        if (others.isEmpty()) return 1000.0
        if (idx == 0) return others[0] - 1000.0
        if (idx == others.size) return others.last() + 1000.0
        val lo = others[idx - 1]
        val hi = others[idx]
        return if (hi > lo && (hi - lo) > 1e-6) (lo + hi) * 0.5 else null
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

    fun restoreDeletedLocal(id: String): TodoItem? {
        val cur = getTodo(id) ?: return null
        val alivePages = listPages().map { it.id }.toHashSet()
        val effectivePage = cur.pageId?.takeIf { alivePages.contains(it) }
        val now = maxOf(System.currentTimeMillis(), cur.updatedAt + 1)
        val restored = cur.copy(deleted = false, pageId = effectivePage, updatedAt = now)
        upsertTodo(restored)
        if (cur.parentId == null) {
            writableDatabase.execSQL(
                "UPDATE todos SET deleted = 0, page_id = ?, updated_at = MAX(updated_at + 1, ?) WHERE parent_id = ? AND deleted = 1",
                arrayOf(effectivePage, now, id)
            )
        } else {
            writableDatabase.execSQL(
                "UPDATE todos SET deleted = 0, page_id = ?, updated_at = MAX(updated_at + 1, ?) WHERE id = ? AND deleted = 1",
                arrayOf(effectivePage, now, cur.parentId)
            )
        }
        pushOutbox(
            "update",
            JSONObject().apply {
                put("id", restored.id)
                put("deleted", false)
                put("updated_at", restored.updatedAt)
            }
        )
        return restored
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
