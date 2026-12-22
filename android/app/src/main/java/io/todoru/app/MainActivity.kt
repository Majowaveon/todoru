package io.todoru.app

import android.app.Activity
import android.app.AlertDialog
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Paint
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class MainActivity : Activity() {

    private sealed class ListRow {
        data class Todo(
            val item: TodoItem,
            val isSub: Boolean = false,
            val subDone: Int = 0,
            val subTotal: Int = 0,
            val expanded: Boolean = false,
            val pinExpanded: Boolean = false,
            val parentLabel: String? = null,
            val isDeleted: Boolean = false
        ) : ListRow()

        data class DateHeader(val label: String) : ListRow()
    }

    private lateinit var store: TodoruStore
    private lateinit var adapter: TodoAdapter
    private lateinit var popupLayer: FrameLayout
    private lateinit var tabController: TodoruUiHelper.TabStripController
    private lateinit var dragController: TodoruUiHelper.TodoDragController
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var showCompleted = false
    private var expandedParentId: String? = null
    private var expandedDeletedParentId: String? = null
    private var activePageId: String = ""
    private val dateFmt = SimpleDateFormat("MM-dd", Locale.getDefault())

    private var pkgVer: String = "dev"
    private var pendingUpdateInfo: ReleaseUpdate? = null
    private var readyApkFile: File? = null
    private var readyApkVersion: String? = null
    private var updateBusy = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        store = TodoruStore(this)
        SyncWorker.ensurePeriodic(this)

        val listView = findViewById<ListView>(R.id.main_list)
        val listFrame = findViewById<FrameLayout>(R.id.main_list_frame)
        val tabsContainer = findViewById<LinearLayout>(R.id.main_tabs_container)
        val addPageBtn = findViewById<TextView>(R.id.btn_main_add_page)
        popupLayer = findViewById(R.id.main_popup_layer)
        val input = findViewById<EditText>(R.id.main_input)
        val submitBtn = findViewById<TextView>(R.id.btn_main_submit)
        val settingsPanel = findViewById<View>(R.id.panel_settings)
        val uriInput = findViewById<EditText>(R.id.input_uri)
        val clearOnImportChk = findViewById<CheckBox>(R.id.chk_clear_on_import)
        val autoUpdateChk = findViewById<CheckBox>(R.id.chk_auto_update)
        val updateProxyInput = findViewById<EditText>(R.id.input_update_proxy)
        val updateActionBtn = findViewById<TextView>(R.id.btn_update_action)
        val mainUpdateBtn = findViewById<TextView>(R.id.btn_main_update)
        val toggleCompletedBtn = findViewById<TextView>(R.id.btn_toggle_completed)
        val copyBtn = findViewById<TextView>(R.id.btn_copy_uri)
        val saveBtn = findViewById<TextView>(R.id.btn_save_settings)
        val overlayBtn = findViewById<TextView>(R.id.btn_toggle_overlay)

        pkgVer = try {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "dev"
        } catch (_: Exception) {
            "dev"
        }
        findViewById<TextView>(R.id.txt_version).text = "todoru $pkgVer"

        adapter = TodoAdapter()
        listView.adapter = adapter

        activePageId = store.activePageId()
        addPageBtn.background = TodoruUiHelper.roundedBg("#12FFFFFF", dp(6), "#22FFFFFF", dp(1).toInt())
        addPageBtn.setOnClickListener {
            TodoruUiHelper.showTextInputOverlay(
                ctx = this,
                popupLayer = popupLayer,
                titleText = "新建分页",
                hintText = "例如：工作",
                confirmLabel = "创建"
            ) { name ->
                val created = store.createPageLocal(name)
                if (created != null) {
                    activePageId = created.id
                    store.setActivePageId(activePageId)
                    expandedParentId = null
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            }
        }

        tabController = TodoruUiHelper.TabStripController(
            ctx = this,
            tabContainer = tabsContainer,
            onSelectPage = { pid ->
                if (activePageId != pid) {
                    activePageId = pid
                    store.setActivePageId(pid)
                    expandedParentId = null
                    expandedDeletedParentId = null
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                }
            },
            onOpenTabMenu = { page ->
                TodoruUiHelper.showTabMenuOverlay(
                    ctx = this,
                    popupLayer = popupLayer,
                    page = page,
                    onRename = {
                        TodoruUiHelper.showTextInputOverlay(
                            ctx = this,
                            popupLayer = popupLayer,
                            titleText = "重命名分页",
                            hintText = "输入新名称",
                            initialText = page.name,
                            confirmLabel = "保存"
                        ) { newName ->
                            store.renamePageLocal(page.id, newName)
                            render()
                            FloatingEdgeService.notifyRefresh(this)
                            triggerSync()
                        }
                    },
                    onDelete = {
                        val cnt = store.pageTodoCount(page.id)
                        TodoruUiHelper.showDeletePageConfirmOverlay(
                            ctx = this,
                            popupLayer = popupLayer,
                            page = page,
                            todoCount = cnt
                        ) { deleteTodos ->
                            store.deletePageLocal(page.id, deleteTodos)
                            if (activePageId == page.id) {
                                activePageId = ""
                                store.setActivePageId("")
                            }
                            render()
                            FloatingEdgeService.notifyRefresh(this)
                            triggerSync()
                        }
                    }
                )
            },
            onReorderPage = { pageId, targetIdx ->
                store.reorderPageLocal(pageId, targetIdx)
                render()
                FloatingEdgeService.notifyRefresh(this)
                triggerSync()
            }
        )

        dragController = TodoruUiHelper.TodoDragController(
            ctx = this,
            listView = listView,
            listFrame = listFrame,
            tabController = tabController,
            getRows = { adapter.currentDragRows() },
            getActivePageId = { activePageId },
            onMoveToPage = { todoId, targetPageId ->
                if (store.moveTodoToPageLocal(todoId, targetPageId.takeIf { it.isNotEmpty() })) {
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            },
            onReorder = { todoId, targetSlotIdx ->
                if (store.reorderTodoLocal(todoId, activePageId, targetSlotIdx)) {
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            }
        )

        store.loadConfig()?.let { cfg ->
            uriInput.setText(cfg.uri())
        } ?: run {
            if (TodoruApi.defaultServerUrl(this).isEmpty()) {
                settingsPanel.visibility = View.VISIBLE
            }
        }

        autoUpdateChk.isChecked = store.isAutoUpdateEnabled()
        autoUpdateChk.setOnCheckedChangeListener { _, checked ->
            store.setAutoUpdateEnabled(checked)
            if (checked && pendingUpdateInfo != null && readyApkFile == null && !updateBusy) {
                startUpdateCheck(manual = false, forceDownload = true)
            }
        }

        updateProxyInput.setText(store.updateProxy())
        updateProxyInput.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                store.setUpdateProxy(s?.toString().orEmpty())
            }
        })

        mainUpdateBtn.setOnClickListener {
            readyApkFile?.takeIf { it.exists() }?.let { apk ->
                TodoruUpdater.installApk(this, apk)
            }
        }

        updateActionBtn.setOnClickListener {
            if (updateBusy) return@setOnClickListener
            val ready = readyApkFile
            if (ready != null && ready.exists()) {
                TodoruUpdater.installApk(this, ready)
                return@setOnClickListener
            }
            startUpdateCheck(manual = true, forceDownload = pendingUpdateInfo != null)
        }

        findViewById<View>(R.id.btn_main_settings).setOnClickListener {
            settingsPanel.visibility =
                if (settingsPanel.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            updateSyncBanner()
            updateOverlayButton()
        }

        findViewById<View>(R.id.btn_main_refresh).setOnClickListener {
            triggerSync(forceFull = true)
        }

        copyBtn.setOnClickListener {
            val uri = uriInput.text?.toString()?.trim().orEmpty()
            if (uri.isNotEmpty()) {
                val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("todoru", uri))
                copyBtn.text = "已复制 ✓"
                copyBtn.postDelayed({ copyBtn.text = "导出 Token" }, 1500)
            }
        }

        saveBtn.setOnClickListener {
            val parsed = TodoruStore.parseConnectionUri(uriInput.text?.toString().orEmpty())
            if (parsed == null) {
                uriInput.setBackgroundColor(Color.parseColor("#44F25F5C"))
                return@setOnClickListener
            }
            uriInput.setBackgroundColor(Color.parseColor("#14FFFFFF"))
            store.saveConfig(
                ConnectionConfig(
                    serverUrl = parsed.first,
                    token = parsed.second,
                    caPem = ""
                )
            )
            if (clearOnImportChk.isChecked) {
                store.clearTodos()
            } else {
                store.requeueLocalForMerge()
            }
            saveBtn.text = "已保存 ✓"
            saveBtn.postDelayed({ saveBtn.text = "导入并连接" }, 1200)
            render()
            triggerSync(forceFull = true)
        }

        overlayBtn.setOnClickListener {
            if (store.isOverlayEnabled()) {
                store.setOverlayEnabled(false)
                FloatingEdgeService.stop(this)
                updateOverlayButton()
            } else {
                if (Settings.canDrawOverlays(this)) {
                    store.setOverlayEnabled(true)
                    FloatingEdgeService.start(this)
                    updateOverlayButton()
                } else {
                    store.setOverlayEnabled(true)
                    startActivity(
                        Intent(
                            Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                            Uri.parse("package:$packageName")
                        )
                    )
                }
            }
        }

        toggleCompletedBtn.setOnClickListener {
            showCompleted = !showCompleted
            render()
        }

        submitBtn.background = TodoruUiHelper.roundedBg("#443FB950", dp(16), "#663FB950", dp(1).toInt())
        val commitNewTodo = {
            val text = input.text?.toString()?.trim().orEmpty()
            if (text.isNotEmpty()) {
                store.createLocal(text, pageId = activePageId.takeIf { it.isNotEmpty() })
                input.setText("")
                render()
                FloatingEdgeService.notifyRefresh(this)
                triggerSync()
            }
        }
        submitBtn.setOnClickListener { commitNewTodo() }
        input.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                submitBtn.visibility = if (s?.toString()?.trim().isNullOrEmpty()) View.GONE else View.VISIBLE
            }
        })
        input.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE || actionId == EditorInfo.IME_ACTION_SEND) {
                commitNewTodo()
                true
            } else {
                false
            }
        }

        render()
        updateSyncBanner()
        updateOverlayButton()
        triggerSync(forceFull = true)
        startUpdateCheck(manual = false, forceDownload = false)
    }

    override fun onResume() {
        super.onResume()
        // Auto-start overlay right after returning from Android overlay permission screen
        if (store.isOverlayEnabled()) {
            if (Settings.canDrawOverlays(this)) {
                FloatingEdgeService.start(this)
            } else {
                store.setOverlayEnabled(false)
            }
        }
        updateOverlayButton()
        render()
    }

    override fun onBackPressed() {
        if (popupLayer.visibility == View.VISIBLE) {
            TodoruUiHelper.dismissPopup(popupLayer)
            return
        }
        super.onBackPressed()
    }

    override fun onDestroy() {
        super.onDestroy()
        scope.cancel()
    }

    private fun dp(v: Int): Float = v * resources.displayMetrics.density

    private fun updateOverlayButton() {
        val btn = findViewById<TextView>(R.id.btn_toggle_overlay)
        val on = store.isOverlayEnabled() && Settings.canDrawOverlays(this)
        btn.text = if (on) "侧边悬浮：开" else "侧边悬浮：关"
        btn.setBackgroundColor(Color.parseColor(if (on) "#333FB950" else "#18FFFFFF"))
    }

    private fun updateSyncBanner() {
        val banner = findViewById<View>(R.id.banner_sync_status)
        val dot = findViewById<View>(R.id.dot_sync_status)
        val txt = findViewById<TextView>(R.id.txt_sync_status)
        if (store.isSynced()) {
            banner.setBackgroundColor(Color.parseColor("#1A3FB950"))
            dot.setBackgroundColor(Color.parseColor("#FF3FB950"))
            txt.text = "已同步"
        } else {
            banner.setBackgroundColor(Color.parseColor("#1AF25F5C"))
            dot.setBackgroundColor(Color.parseColor("#FFF25F5C"))
            val reason = store.syncReason().ifBlank { "连接失败" }
            txt.text = "未同步 · $reason"
        }
    }

    private fun setUpdateUi(label: String, highlight: Boolean, showTopBadge: Boolean) {
        val btn = findViewById<TextView>(R.id.btn_update_action)
        val topBadge = findViewById<TextView>(R.id.btn_main_update)
        btn.text = label
        if (highlight) {
            btn.setBackgroundColor(Color.parseColor("#443FB950"))
            btn.setTextColor(Color.parseColor("#FFE6E8EC"))
        } else {
            btn.setBackgroundColor(Color.parseColor("#18FFFFFF"))
            btn.setTextColor(Color.parseColor("#FF9AA3B2"))
        }
        topBadge.visibility = if (showTopBadge) View.VISIBLE else View.GONE
    }

    private fun startUpdateCheck(manual: Boolean, forceDownload: Boolean) {
        if (updateBusy) return
        updateBusy = true
        val proxy = store.updateProxy()
        val autoEnabled = store.isAutoUpdateEnabled()
        if (manual) {
            setUpdateUi("检查中…", highlight = false, showTopBadge = readyApkFile != null)
        }

        scope.launch {
            try {
                val info = pendingUpdateInfo?.takeIf { forceDownload }
                    ?: withContext(Dispatchers.IO) {
                        TodoruUpdater.checkLatest(pkgVer, proxy)
                    }
                if (info == null) {
                    pendingUpdateInfo = null
                    readyApkFile = null
                    readyApkVersion = null
                    setUpdateUi(if (manual) "已是最新" else "检查更新", highlight = false, showTopBadge = false)
                    updateBusy = false
                    return@launch
                }

                pendingUpdateInfo = info
                if (autoEnabled || forceDownload || manual) {
                    setUpdateUi("下载 ${info.version}…", highlight = false, showTopBadge = false)
                    val file = withContext(Dispatchers.IO) {
                        TodoruUpdater.downloadAndVerify(this@MainActivity, info, proxy, pkgVer)
                    }
                    readyApkFile = file
                    readyApkVersion = info.version
                    setUpdateUi("安装 ${info.version}", highlight = true, showTopBadge = true)
                    if (manual) {
                        TodoruUpdater.installApk(this@MainActivity, file)
                    }
                } else {
                    setUpdateUi("更新 ${info.version}", highlight = true, showTopBadge = false)
                }
            } catch (_: Exception) {
                if (manual) {
                    setUpdateUi("检查失败·重试", highlight = false, showTopBadge = readyApkFile != null)
                }
            } finally {
                updateBusy = false
            }
        }
    }

    private fun triggerSync(forceFull: Boolean = false) {
        scope.launch {
            withContext(Dispatchers.IO) {
                TodoruApi.syncAll(this@MainActivity, store, forceFull = forceFull)
            }
            store.loadConfig()?.let { cfg ->
                val uriInput = findViewById<EditText>(R.id.input_uri)
                if (uriInput.text.isNullOrBlank()) {
                    uriInput.setText(cfg.uri())
                }
            }
            updateSyncBanner()
            render()
            FloatingEdgeService.notifyRefresh(this@MainActivity)
        }
    }

    private fun showEditDialog(item: TodoItem) {
        val edit = EditText(this).apply {
            setText(item.title)
            setSelection(item.title.length)
            setTextColor(Color.parseColor("#FFE6E8EC"))
            setHintTextColor(Color.parseColor("#55E6E8EC"))
            setBackgroundColor(Color.parseColor("#18FFFFFF"))
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            gravity = Gravity.TOP or Gravity.START
            isVerticalScrollBarEnabled = true
            minLines = 2
            maxLines = 10
            val pad = dp(12).toInt()
            setPadding(pad, pad, pad, pad)
        }
        AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setView(edit)
            .setPositiveButton("保存") { _, _ ->
                val updated = edit.text?.toString()?.trim().orEmpty()
                if (updated.isNotEmpty() && updated != item.title) {
                    store.updateTitleLocal(item.id, updated)
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun showAddSubDialog(parentId: String) {
        val edit = EditText(this).apply {
            hint = "添加子待办"
            setTextColor(Color.parseColor("#FFE6E8EC"))
            setHintTextColor(Color.parseColor("#55E6E8EC"))
            setBackgroundColor(Color.parseColor("#18FFFFFF"))
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            gravity = Gravity.TOP or Gravity.START
            isVerticalScrollBarEnabled = true
            minLines = 2
            maxLines = 6
            val pad = dp(12).toInt()
            setPadding(pad, pad, pad, pad)
        }
        AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setView(edit)
            .setPositiveButton("添加") { _, _ ->
                val text = edit.text?.toString()?.trim().orEmpty()
                if (text.isNotEmpty()) {
                    store.createLocal(text, parentId = parentId)
                    expandedParentId = parentId
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun showUnifiedRowMenu(row: ListRow.Todo) {
        val item = row.item
        val targetParentId = if (row.isSub) (item.parentId ?: item.id) else item.id
        TodoruUiHelper.showUnifiedTodoMenu(
            ctx = this,
            popupLayer = popupLayer,
            item = item,
            isSub = row.isSub,
            subTotal = row.subTotal,
            pinExpanded = row.pinExpanded,
            pages = store.listPages(),
            onSetPriority = { p ->
                store.setPriorityLocal(item.id, p)
                render()
                FloatingEdgeService.notifyRefresh(this)
                triggerSync()
            },
            onToggleArchive = {
                store.toggleDoneLocal(item.id)
                render()
                FloatingEdgeService.notifyRefresh(this)
                triggerSync()
            },
            onTogglePinExpand = {
                val nowPinned = store.togglePinnedExpanded(item.id)
                if (!nowPinned && expandedParentId == item.id) {
                    expandedParentId = null
                }
                render()
                FloatingEdgeService.notifyRefresh(this)
            },
            onAddSub = {
                expandedParentId = targetParentId
                render()
                showAddSubDialog(targetParentId)
            },
            onMoveToPage = { targetPid ->
                if (store.moveTodoToPageLocal(item.id, targetPid.takeIf { it.isNotEmpty() })) {
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            },
            onDelete = {
                val subCnt = if (item.parentId == null) store.countVisibleChildren(item.id) else 0
                val doDelete = {
                    store.deleteLocal(item.id)
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
                if (subCnt > 0) {
                    TodoruUiHelper.showDeleteTodoConfirmOverlay(
                        ctx = this,
                        popupLayer = popupLayer,
                        titleText = item.title,
                        subCount = subCnt,
                        onConfirm = doDelete
                    )
                } else {
                    doDelete()
                }
            }
        )
    }

    private fun render() {
        val pages = store.listPages()
        activePageId = store.activePageId()
        if (activePageId.isNotEmpty() && pages.none { it.id == activePageId }) {
            activePageId = ""
            store.setActivePageId("")
        }
        tabController.render(pages, activePageId)

        val all = store.listAllNonDeleted()
        val parentTitles = HashMap<String, String>()
        val parentPages = HashMap<String, String>()
        val subCounts = HashMap<String, Pair<Int, Int>>()
        val activeChildren = HashMap<String, MutableList<TodoItem>>()
        val topActive = mutableListOf<TodoItem>()
        val completed = mutableListOf<TodoItem>()

        for (t in all) {
            if (t.parentId == null) {
                parentTitles[t.id] = t.title.substringBefore('\n').trim()
                parentPages[t.id] = t.pageId.orEmpty()
            }
        }
        for (t in all) {
            val pid = t.parentId
            val effectivePage = if (pid != null) {
                parentPages[pid] ?: t.pageId.orEmpty()
            } else {
                t.pageId.orEmpty()
            }
            if (effectivePage != activePageId) continue

            if (pid != null) {
                val prev = subCounts[pid] ?: (0 to 0)
                subCounts[pid] = (prev.first + if (t.done) 1 else 0) to (prev.second + 1)
                if (t.done) {
                    completed.add(t)
                } else {
                    activeChildren.getOrPut(pid) { mutableListOf() }.add(t)
                }
            } else if (t.done) {
                completed.add(t)
            } else {
                topActive.add(t)
            }
        }
        completed.sortByDescending { it.completedAt ?: it.updatedAt }

        val pinnedSet = store.pinnedExpandedIds()
        val rows = mutableListOf<ListRow>()
        var expandedStillExists = false
        for (p in topActive) {
            val counts = subCounts[p.id] ?: (0 to 0)
            val isPinExp = counts.second > 0 && pinnedSet.contains(p.id)
            val isSelectedExp = expandedParentId == p.id
            val isExpanded = isPinExp || isSelectedExp
            if (isSelectedExp) expandedStillExists = true
            rows.add(
                ListRow.Todo(
                    item = p,
                    isSub = false,
                    subDone = counts.first,
                    subTotal = counts.second,
                    expanded = isExpanded,
                    pinExpanded = isPinExp
                )
            )
            if (isExpanded) {
                activeChildren[p.id]?.forEach { child ->
                    rows.add(ListRow.Todo(item = child, isSub = true))
                }
            }
        }
        if (expandedParentId != null && !expandedStillExists) {
            expandedParentId = null
        }

        // Collect soft-deleted history grouped by deletion date ("已删除 · MM-dd"),
        // matching the exact expandable parent + indented sub-todo tree format of active items
        val validPageIds = pages.map { it.id }.toHashSet()
        val allDeleted = store.listDeleted()
        val deletedParentIds = allDeleted.filter { it.parentId == null }.map { it.id }.toHashSet()
        val deletedChildrenMap = HashMap<String, MutableList<TodoItem>>()
        for (d in allDeleted) {
            val pid = d.parentId
            if (pid != null && deletedParentIds.contains(pid)) {
                deletedChildrenMap.getOrPut(pid) { mutableListOf() }.add(d)
            }
        }
        deletedChildrenMap.values.forEach { kids ->
            kids.sortWith(
                compareBy<TodoItem> { it.done }
                    .thenByDescending { it.priority }
                    .thenBy { it.sortOrder }
                    .thenBy { it.createdAt }
            )
        }

        val deletedTopItems = mutableListOf<TodoItem>()
        for (d in allDeleted) {
            val pid = d.parentId
            if (pid != null && deletedParentIds.contains(pid)) continue
            val effPage = when {
                pid != null && parentPages[pid]?.let { validPageIds.contains(it) } == true -> parentPages[pid]!!
                d.pageId != null && validPageIds.contains(d.pageId) -> d.pageId
                else -> ""
            }
            if (effPage != activePageId) continue
            deletedTopItems.add(d)
            if (deletedTopItems.size >= 30) break
        }

        var expandedDelExists = false
        if (showCompleted) {
            var lastDate = ""
            for (c in completed) {
                val d = dateFmt.format(Date(c.completedAt ?: c.updatedAt))
                if (d != lastDate) {
                    rows.add(ListRow.DateHeader(d))
                    lastDate = d
                }
                val pLabel = c.parentId?.let { parentTitles[it] }
                rows.add(ListRow.Todo(item = c, parentLabel = pLabel))
            }
            var lastDelDate = ""
            for (d in deletedTopItems) {
                val ds = dateFmt.format(Date(d.updatedAt))
                if (ds != lastDelDate) {
                    rows.add(ListRow.DateHeader("已删除 · $ds"))
                    lastDelDate = ds
                }
                val pid = d.parentId
                if (pid != null) {
                    val pLabel = parentTitles[pid]
                    rows.add(ListRow.Todo(item = d, parentLabel = pLabel, isDeleted = true))
                } else {
                    val kids = deletedChildrenMap[d.id]
                    val subTotal = kids?.size ?: 0
                    val subDone = kids?.count { it.done } ?: 0
                    val isExp = subTotal > 0 && expandedDeletedParentId == d.id
                    if (isExp) expandedDelExists = true
                    rows.add(
                        ListRow.Todo(
                            item = d,
                            isSub = false,
                            subDone = subDone,
                            subTotal = subTotal,
                            expanded = isExp,
                            isDeleted = true
                        )
                    )
                    if (isExp) {
                        kids?.forEach { kid ->
                            rows.add(ListRow.Todo(item = kid, isSub = true, isDeleted = true))
                        }
                    }
                }
            }
        }
        if (expandedDeletedParentId != null && !expandedDelExists) {
            expandedDeletedParentId = null
        }
        adapter.submit(rows)

        val toggleBtn = findViewById<TextView>(R.id.btn_toggle_completed)
        toggleBtn.visibility = if (completed.isNotEmpty() || deletedTopItems.isNotEmpty()) View.VISIBLE else View.GONE
        toggleBtn.text = if (showCompleted) "▴" else "▾"
    }

    private inner class TodoAdapter : BaseAdapter() {
        private var rows: List<ListRow> = emptyList()

        fun submit(next: List<ListRow>) {
            rows = next
            notifyDataSetChanged()
        }

        fun currentDragRows(): List<TodoruUiHelper.DragRowInfo?> = rows.map { r ->
            when (r) {
                is ListRow.Todo -> if (r.isDeleted) null else TodoruUiHelper.DragRowInfo(
                    id = r.item.id,
                    parentId = r.item.parentId,
                    isSub = r.isSub,
                    priority = r.item.priority,
                    done = r.item.done
                )
                is ListRow.DateHeader -> null
            }
        }

        override fun getCount(): Int = rows.size
        override fun getItem(position: Int): Any = rows[position]
        override fun getItemId(position: Int): Long = position.toLong()
        override fun getViewTypeCount(): Int = 2
        override fun getItemViewType(position: Int): Int = when (rows[position]) {
            is ListRow.Todo -> 0
            is ListRow.DateHeader -> 1
        }

        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            when (val row = rows[position]) {
                is ListRow.DateHeader -> {
                    val tv = (convertView as? TextView) ?: TextView(this@MainActivity).apply {
                        textSize = 11f
                        setTextColor(Color.parseColor("#55E6E8EC"))
                        setPadding(12, 10, 12, 4)
                    }
                    tv.text = row.label
                    return tv
                }

                is ListRow.Todo -> {
                    val view = convertView ?: LayoutInflater.from(this@MainActivity)
                        .inflate(R.layout.widget_todo_item, parent, false)
                    view.animate().cancel()
                    view.translationX = 0f
                    view.alpha = 1f

                    val leftPad = if (row.isSub) dp(22).toInt() else dp(2).toInt()
                    val vPad = dp(2).toInt()
                    view.setPadding(leftPad, vPad, dp(4).toInt(), vPad)

                    val item = row.item
                    val prio = view.findViewById<View>(R.id.widget_item_prio)
                    val check = view.findViewById<ImageView>(R.id.widget_item_check)
                    val title = view.findViewById<TextView>(R.id.widget_item_title)
                    val badge = view.findViewById<TextView>(R.id.widget_item_badge)
                    val addSubBtn = view.findViewById<TextView>(R.id.widget_item_add_sub)
                    val pinBtn = view.findViewById<ImageView>(R.id.widget_item_pin)

                    if (row.isDeleted) {
                        prio.setBackgroundColor(Color.TRANSPARENT)
                        check.setImageResource(R.drawable.ic_checkbox_unchecked)
                        check.alpha = 0.45f
                        title.text = if (row.parentLabel != null) "${row.parentLabel} / ${item.title}" else item.title
                        title.setTextColor(Color.parseColor("#44E6E8EC"))
                        title.paintFlags = title.paintFlags or Paint.STRIKE_THRU_TEXT_FLAG

                        val hasDeletedSubs = !row.isSub && row.subTotal > 0
                        badge.visibility = View.VISIBLE
                        if (hasDeletedSubs) {
                            badge.text = "${row.subDone}/${row.subTotal} · ↩"
                            badge.setTextColor(Color.parseColor("#CC3FB950"))
                        } else {
                            badge.text = "↩ 恢复"
                            badge.setTextColor(Color.parseColor("#CC3FB950"))
                        }
                        addSubBtn.visibility = View.GONE
                        addSubBtn.setOnClickListener(null)
                        pinBtn.visibility = View.GONE
                        pinBtn.setOnClickListener(null)

                        val doRestore = {
                            store.restoreDeletedLocal(item.id)
                            render()
                            FloatingEdgeService.notifyRefresh(this@MainActivity)
                            triggerSync()
                        }
                        prio.setOnClickListener(null)
                        check.setOnClickListener { doRestore() }
                        badge.setOnClickListener { doRestore() }
                        SwipeTodoTouchHelper.attach(
                            view = view,
                            thresholdPx = dp(52),
                            onSwipeMenu = null,
                            onTap = {
                                if (hasDeletedSubs) {
                                    expandedDeletedParentId = if (expandedDeletedParentId == item.id) null else item.id
                                    render()
                                } else {
                                    doRestore()
                                }
                            },
                            onDragStart = null,
                            onDragMove = null,
                            onDragEnd = null
                        )
                        return view
                    }

                    check.alpha = 1f
                    badge.setOnClickListener(null)
                    prio.setBackgroundColor(
                        when (item.priority) {
                            2 -> Color.parseColor("#FFF25F5C")
                            1 -> Color.parseColor("#FFF5A623")
                            else -> Color.TRANSPARENT
                        }
                    )
                    check.setImageResource(
                        if (item.done) R.drawable.ic_checkbox_checked else R.drawable.ic_checkbox_unchecked
                    )
                    title.text = if (row.parentLabel != null) "${row.parentLabel} / ${item.title}" else item.title
                    if (item.done) {
                        title.setTextColor(Color.parseColor("#55E6E8EC"))
                        title.paintFlags = title.paintFlags or Paint.STRIKE_THRU_TEXT_FLAG
                    } else {
                        title.setTextColor(Color.parseColor("#FFE6E8EC"))
                        title.paintFlags = title.paintFlags and Paint.STRIKE_THRU_TEXT_FLAG.inv()
                    }

                    if (!row.isSub && !item.done && row.subTotal > 0) {
                        badge.visibility = View.VISIBLE
                        badge.text = "${row.subDone}/${row.subTotal}"
                        badge.setTextColor(
                            Color.parseColor(
                                if (row.subDone >= row.subTotal) "#CC3FB950" else "#889AA3B2"
                            )
                        )
                    } else {
                        badge.visibility = View.GONE
                    }

                    // Trailing '+' on active rows adds a sub-todo (never leaves an empty placeholder row)
                    if (!item.done) {
                        addSubBtn.visibility = View.VISIBLE
                        val targetParentId = if (row.isSub) (item.parentId ?: item.id) else item.id
                        addSubBtn.setOnClickListener {
                            showAddSubDialog(targetParentId)
                        }
                    } else {
                        addSubBtn.visibility = View.GONE
                        addSubBtn.setOnClickListener(null)
                    }

                    // Thumbtack pin button on parent rows with sub-todos to keep group permanently expanded
                    if (!row.isSub && !item.done && row.subTotal > 0) {
                        pinBtn.visibility = View.VISIBLE
                        pinBtn.setImageResource(if (row.pinExpanded) R.drawable.ic_pin_on else R.drawable.ic_pin_off)
                        pinBtn.setOnClickListener {
                            val nowPinned = store.togglePinnedExpanded(item.id)
                            if (!nowPinned && expandedParentId == item.id) {
                                expandedParentId = null
                            }
                            render()
                            FloatingEdgeService.notifyRefresh(this@MainActivity)
                        }
                    } else {
                        pinBtn.visibility = View.GONE
                        pinBtn.setOnClickListener(null)
                    }

                    prio.setOnClickListener {
                        store.cyclePriorityLocal(item.id)
                        render()
                        FloatingEdgeService.notifyRefresh(this@MainActivity)
                        triggerSync()
                    }
                    check.setOnClickListener {
                        store.toggleDoneLocal(item.id)
                        render()
                        FloatingEdgeService.notifyRefresh(this@MainActivity)
                        triggerSync()
                    }

                    // Swipe left/right -> unified context menu; long-press drag -> priority-constrained reorder / drag-to-tab
                    val dragInfo = TodoruUiHelper.DragRowInfo(
                        id = item.id,
                        parentId = item.parentId,
                        isSub = row.isSub,
                        priority = item.priority,
                        done = item.done
                    )
                    SwipeTodoTouchHelper.attach(
                        view = view,
                        thresholdPx = dp(52),
                        onSwipeMenu = { showUnifiedRowMenu(row) },
                        onTap = {
                            if (!row.isSub && !item.done && row.subTotal > 0) {
                                if (!row.pinExpanded) {
                                    expandedParentId = if (expandedParentId == item.id) null else item.id
                                    render()
                                }
                            } else {
                                showEditDialog(item)
                            }
                        },
                        onLongPress = if (item.done) {
                            { showUnifiedRowMenu(row) }
                        } else {
                            null
                        },
                        onDragStart = if (!item.done) {
                            { dragController.start(dragInfo) }
                        } else {
                            null
                        },
                        onDragMove = if (!item.done) {
                            { rx, ry -> dragController.move(rx, ry) }
                        } else {
                            null
                        },
                        onDragEnd = if (!item.done) {
                            { _, _, cancelled -> dragController.end(cancelled) }
                        } else {
                            null
                        }
                    )
                    return view
                }
            }
        }
    }
}
