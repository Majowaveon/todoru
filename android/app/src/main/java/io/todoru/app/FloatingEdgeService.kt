package io.todoru.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.PorterDuff
import android.graphics.Rect
import android.graphics.Typeface
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.text.Editable
import android.text.TextWatcher
import android.view.Gravity
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs

class FloatingEdgeService : Service() {

    private lateinit var wm: WindowManager
    private lateinit var store: TodoruStore
    private lateinit var theme: TodoruThemeTokens.ResolvedTheme
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private var pillView: TextView? = null
    private var pillParams: WindowManager.LayoutParams? = null
    private var cardView: View? = null
    private var cardParams: WindowManager.LayoutParams? = null
    private var cardAdapter: OverlayAdapter? = null
    private var overlayPopupLayer: FrameLayout? = null
    private var overlayTabController: TodoruUiHelper.TabStripController? = null
    private var overlayDragController: TodoruUiHelper.TodoDragController? = null
    private var expanded = false
    private var expandedParentId: String? = null
    private var activePageId: String = ""
    private var dockRight = true

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        store = TodoruStore(this)
        theme = store.resolveTheme(applyOverlayOpacity = true)
        dockRight = store.isOverlayDockRight()
        startForegroundNotification()
        if (Settings.canDrawOverlays(this)) {
            showPill()
        } else {
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_REFRESH_UI) {
            theme = store.resolveTheme(applyOverlayOpacity = true)
            pillView?.let { applyPillSideStyle(it) }
            cardView?.let { applyCardTheme(it) }
            refreshOverlayRows()
        }
        return START_STICKY
    }

    override fun onDestroy() {
        super.onDestroy()
        removeViews()
        scope.cancel()
    }

    private fun startForegroundNotification() {
        val channelId = "todoru_edge_overlay"
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (nm.getNotificationChannel(channelId) == null) {
            val ch = NotificationChannel(channelId, "todoru", NotificationManager.IMPORTANCE_MIN).apply {
                setShowBadge(false)
            }
            nm.createNotificationChannel(ch)
        }
        val openPi = PendingIntent.getActivity(
            this,
            10,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val notif = Notification.Builder(this, channelId)
            .setSmallIcon(R.drawable.ic_launcher)
            .setContentTitle("todoru")
            .setContentIntent(openPi)
            .setOngoing(true)
            .build()

        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1001, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(1001, notif)
        }
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()
    private fun dpF(v: Float): Float = v * resources.displayMetrics.density
    private fun screenW(): Int = resources.displayMetrics.widthPixels
    private fun screenH(): Int = resources.displayMetrics.heightPixels

    private fun applyPillSideStyle(v: TextView) {
        val t = theme
        v.background = EndfieldUi.EdgeTabDrawable(
            dockRight = dockRight,
            fillColor = t.bgSolid,
            strokeColor = t.borderStrong,
            accentColor = t.accent,
            strokeWidthPx = dpF(1f),
            chamferPx = dpF(6.5f),
            accentBarPx = dpF(2.5f)
        )
        v.setTextColor(t.text)
        if (dockRight) {
            v.setPadding(dp(1), dp(4), dp(3), dp(4))
        } else {
            v.setPadding(dp(3), dp(4), dp(1), dp(4))
        }
    }

    private fun showPill() {
        if (pillView != null) return
        val pillW = dp(26)
        val pillH = dp(94)
        val sw = screenW()
        val sh = screenH()

        val v = TextView(this).apply {
            text = "t\no\nd\no\nr\nu"
            textSize = 9.5f
            setTypeface(Typeface.MONOSPACE, Typeface.BOLD)
            setLineSpacing(0f, 0.86f)
            gravity = Gravity.CENTER
        }
        applyPillSideStyle(v)

        if (Build.VERSION.SDK_INT >= 29) {
            v.addOnLayoutChangeListener { view, _, _, _, _, _, _, _, _ ->
                if (view.width > 0 && view.height > 0) {
                    view.systemGestureExclusionRects = listOf(Rect(0, 0, view.width, view.height))
                }
            }
        }

        val savedY = (sh * store.overlayYRatio()).toInt().coerceIn(dp(36), (sh - pillH - dp(36)).coerceAtLeast(dp(36)))
        val params = WindowManager.LayoutParams(
            pillW,
            pillH,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.START or Gravity.TOP
            x = if (dockRight) (sw - pillW).coerceAtLeast(0) else 0
            y = savedY
        }

        var downRawX = 0f
        var downRawY = 0f
        var startX = 0
        var startY = 0
        var dragged = false

        v.setOnTouchListener { _, ev ->
            val curSw = screenW()
            val curSh = screenH()
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downRawX = ev.rawX
                    downRawY = ev.rawY
                    startX = params.x
                    startY = params.y
                    dragged = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (ev.rawX - downRawX).toInt()
                    val dy = (ev.rawY - downRawY).toInt()
                    if (!dragged && (abs(dx) > dp(8) || abs(dy) > dp(8))) {
                        dragged = true
                        v.alpha = 0.78f
                    }
                    if (dragged) {
                        params.x = (startX + dx).coerceIn(0, (curSw - pillW).coerceAtLeast(0))
                        params.y = (startY + dy).coerceIn(dp(36), (curSh - pillH - dp(36)).coerceAtLeast(dp(36)))
                        try {
                            wm.updateViewLayout(v, params)
                        } catch (_: Exception) {
                        }
                    }
                    true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    v.alpha = 1f
                    if (dragged) {
                        val centerX = params.x + pillW / 2
                        dockRight = centerX >= curSw / 2
                        params.x = if (dockRight) (curSw - pillW).coerceAtLeast(0) else 0
                        applyPillSideStyle(v)
                        try {
                            wm.updateViewLayout(v, params)
                        } catch (_: Exception) {
                        }
                        store.setOverlayDockRight(dockRight)
                        if (curSh > 0) {
                            store.setOverlayYRatio(params.y.toFloat() / curSh.toFloat())
                        }
                    } else if (ev.actionMasked == MotionEvent.ACTION_UP) {
                        expandCard()
                    }
                    true
                }
                else -> false
            }
        }

        pillView = v
        pillParams = params
        wm.addView(v, params)
    }

    private fun applyCardTheme(card: View) {
        val t = theme
        card.background = EndfieldUi.FlatBoxDrawable(
            fillColor = t.bg,
            strokeColor = t.borderStrong,
            strokeWidthPx = dpF(1f)
        )
        card.findViewById<EndfieldUi.DecorLayerView>(R.id.overlay_decor_layer)
            .applyTheme(t, includeDots = true, includeCorners = false)
        card.findViewById<EndfieldUi.DecorLayerView>(R.id.overlay_corners_layer)
            .applyTheme(t, includeDots = false, includeCorners = true)
        card.findViewById<View>(R.id.overlay_drag_rail).setBackgroundColor(t.borderStrong)
        card.findViewById<ImageView>(R.id.btn_overlay_refresh).setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)
        card.findViewById<ImageView>(R.id.btn_overlay_collapse).apply {
            setImageResource(if (dockRight) R.drawable.ic_ef_collapse_right else R.drawable.ic_ef_collapse_left)
            setColorFilter(t.text, PorterDuff.Mode.SRC_IN)
        }
        card.findViewById<ImageView>(R.id.btn_overlay_add_page).setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)
        card.findViewById<View>(R.id.overlay_tab_divider).setBackgroundColor(t.border)

        card.findViewById<View>(R.id.overlay_quick_bar).setBackgroundColor(t.surface1)
        card.findViewById<View>(R.id.overlay_quick_divider).setBackgroundColor(t.border)
        card.findViewById<View>(R.id.overlay_quick_frame).background = EndfieldUi.ViewfinderFrameDrawable(
            fillColor = t.inputBg,
            borderColor = t.accentBorder,
            borderWidthPx = dpF(1f),
            cornerColor = t.accentBorder,
            armPx = dpF(4.5f),
            cornerThickPx = dpF(2f)
        )
        card.findViewById<TextView>(R.id.txt_overlay_prompt).setTextColor(t.accentInk)
        card.findViewById<EditText>(R.id.overlay_input).setTextColor(t.text)
        card.findViewById<ImageView>(R.id.btn_overlay_submit).apply {
            background = EndfieldUi.FlatBoxDrawable(fillColor = t.accent)
            setColorFilter(t.onAccent, PorterDuff.Mode.SRC_IN)
        }
        overlayTabController?.restyle()
    }

    private fun expandCard() {
        if (expanded) return
        expanded = true
        theme = store.resolveTheme(applyOverlayOpacity = true)
        pillView?.visibility = View.GONE

        val card = LayoutInflater.from(this).inflate(R.layout.overlay_edge_card, null)
        val listView = card.findViewById<ListView>(R.id.overlay_list)
        val listFrame = card.findViewById<FrameLayout>(R.id.overlay_list_frame)
        val tabsContainer = card.findViewById<LinearLayout>(R.id.overlay_tabs_container)
        val addPageBtn = card.findViewById<ImageView>(R.id.btn_overlay_add_page)
        val popupLayer = card.findViewById<FrameLayout>(R.id.overlay_popup_layer)
        val input = card.findViewById<EditText>(R.id.overlay_input)
        val submitBtn = card.findViewById<ImageView>(R.id.btn_overlay_submit)
        val collapseBtn = card.findViewById<ImageView>(R.id.btn_overlay_collapse)
        val dragStrip = card.findViewById<View>(R.id.overlay_open_app)

        overlayPopupLayer = popupLayer
        activePageId = store.activePageId()

        val adapter = OverlayAdapter()
        cardAdapter = adapter
        listView.adapter = adapter

        addPageBtn.setOnClickListener {
            TodoruUiHelper.showTextInputOverlay(
                ctx = this,
                popupLayer = popupLayer,
                theme = theme,
                titleText = "新建分页",
                hintText = "例如：工作",
                confirmLabel = "创建"
            ) { name ->
                val created = store.createPageLocal(name)
                if (created != null) {
                    activePageId = created.id
                    store.setActivePageId(activePageId)
                    expandedParentId = null
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
            }
        }

        val tabCtrl = TodoruUiHelper.TabStripController(
            ctx = this,
            tabContainer = tabsContainer,
            getTheme = { theme },
            onSelectPage = { pid ->
                if (activePageId != pid) {
                    activePageId = pid
                    store.setActivePageId(pid)
                    expandedParentId = null
                    refreshOverlayRows()
                }
            },
            onOpenTabMenu = { page ->
                TodoruUiHelper.showTabMenuOverlay(
                    ctx = this,
                    popupLayer = popupLayer,
                    theme = theme,
                    page = page,
                    onRename = {
                        TodoruUiHelper.showTextInputOverlay(
                            ctx = this,
                            popupLayer = popupLayer,
                            theme = theme,
                            titleText = "重命名分页",
                            hintText = "输入新名称",
                            initialText = page.name,
                            confirmLabel = "保存"
                        ) { newName ->
                            store.renamePageLocal(page.id, newName)
                            refreshOverlayRows()
                            triggerSync(forceFull = false)
                        }
                    },
                    onDelete = {
                        val cnt = store.pageTodoCount(page.id)
                        TodoruUiHelper.showDeletePageConfirmOverlay(
                            ctx = this,
                            popupLayer = popupLayer,
                            theme = theme,
                            page = page,
                            todoCount = cnt
                        ) { deleteTodos ->
                            store.deletePageLocal(page.id, deleteTodos)
                            if (activePageId == page.id) {
                                activePageId = ""
                                store.setActivePageId("")
                            }
                            refreshOverlayRows()
                            triggerSync(forceFull = false)
                        }
                    }
                )
            },
            onReorderPage = { pageId, targetIdx ->
                store.reorderPageLocal(pageId, targetIdx)
                refreshOverlayRows()
                triggerSync(forceFull = false)
            }
        )
        overlayTabController = tabCtrl

        overlayDragController = TodoruUiHelper.TodoDragController(
            ctx = this,
            listView = listView,
            listFrame = listFrame,
            tabController = tabCtrl,
            getTheme = { theme },
            getRows = { adapter.currentDragRows() },
            getActivePageId = { activePageId },
            onMoveToPage = { todoId, targetPageId ->
                if (store.moveTodoToPageLocal(todoId, targetPageId.takeIf { it.isNotEmpty() })) {
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
            },
            onReorder = { todoId, targetSlotIdx ->
                if (store.reorderTodoLocal(todoId, activePageId, targetSlotIdx)) {
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
            }
        )

        applyCardTheme(card)
        refreshOverlayRows()

        collapseBtn.setOnClickListener { collapseCard() }
        card.findViewById<View>(R.id.btn_overlay_refresh).setOnClickListener { triggerSync(forceFull = true) }

        val curSh = screenH()
        val params = WindowManager.LayoutParams(
            dp(284),
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = (if (dockRight) Gravity.END else Gravity.START) or Gravity.TOP
            x = dp(6)
            y = (pillParams?.y ?: (curSh * store.overlayYRatio()).toInt())
                .coerceIn(dp(36), (curSh / 2).coerceAtLeast(dp(60)))
            softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
        }

        var stripDownY = 0f
        var stripStartY = 0
        var stripDragged = false
        dragStrip.setOnTouchListener { _, ev ->
            val shNow = screenH()
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    stripDownY = ev.rawY
                    stripStartY = params.y
                    stripDragged = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dy = (ev.rawY - stripDownY).toInt()
                    if (!stripDragged && abs(dy) > dp(8)) {
                        stripDragged = true
                    }
                    if (stripDragged) {
                        params.y = (stripStartY + dy).coerceIn(dp(24), (shNow - dp(160)).coerceAtLeast(dp(40)))
                        try {
                            wm.updateViewLayout(card, params)
                        } catch (_: Exception) {
                        }
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (stripDragged) {
                        pillParams?.let { pp ->
                            pp.y = params.y.coerceIn(dp(36), (shNow - dp(124)).coerceAtLeast(dp(36)))
                            pillView?.let { pv ->
                                try {
                                    wm.updateViewLayout(pv, pp)
                                } catch (_: Exception) {
                                }
                            }
                            if (shNow > 0) {
                                store.setOverlayYRatio(pp.y.toFloat() / shNow.toFloat())
                            }
                        }
                    } else {
                        collapseCard()
                        startActivity(Intent(this, MainActivity::class.java).apply {
                            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
                        })
                    }
                    true
                }
                else -> false
            }
        }

        val commitOverlayTodo = {
            val text = input.text?.toString()?.trim().orEmpty()
            if (text.isNotEmpty()) {
                store.createLocal(
                    text,
                    parentId = expandedParentId,
                    pageId = activePageId.takeIf { it.isNotEmpty() }
                )
                input.setText("")
                refreshOverlayRows()
                triggerSync(forceFull = false)
            }
        }
        submitBtn.setOnClickListener { commitOverlayTodo() }
        input.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                submitBtn.visibility = if (s?.toString()?.trim().isNullOrEmpty()) View.GONE else View.VISIBLE
            }
        })
        input.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE || actionId == EditorInfo.IME_ACTION_SEND) {
                commitOverlayTodo()
                true
            } else {
                false
            }
        }

        card.setOnTouchListener { _, ev ->
            if (ev.action == MotionEvent.ACTION_OUTSIDE) {
                collapseCard()
                true
            } else {
                false
            }
        }

        cardView = card
        cardParams = params
        wm.addView(card, params)
        triggerSync(forceFull = false)
    }

    private fun collapseCard() {
        if (!expanded) return
        expanded = false
        cardView?.let {
            try {
                wm.removeView(it)
            } catch (_: Exception) {
            }
        }
        cardView = null
        cardParams = null
        cardAdapter = null
        overlayPopupLayer = null
        overlayTabController = null
        overlayDragController = null
        pillView?.visibility = View.VISIBLE
    }

    private fun removeViews() {
        collapseCard()
        pillView?.let {
            try {
                wm.removeView(it)
            } catch (_: Exception) {
            }
        }
        pillView = null
        pillParams = null
    }

    private fun triggerSync(forceFull: Boolean = false) {
        scope.launch {
            withContext(Dispatchers.IO) {
                TodoruApi.syncAll(this@FloatingEdgeService, store, forceFull = forceFull)
            }
            refreshOverlayRows()
        }
    }

    private data class OverlayRow(
        val item: TodoItem,
        val isSub: Boolean = false,
        val subDone: Int = 0,
        val subTotal: Int = 0,
        val expanded: Boolean = false,
        val pinExpanded: Boolean = false
    )

    private fun refreshOverlayRows() {
        val pages = store.listPages()
        activePageId = store.activePageId()
        if (activePageId.isNotEmpty() && pages.none { it.id == activePageId }) {
            activePageId = ""
            store.setActivePageId("")
        }
        overlayTabController?.render(pages, activePageId)

        val all = store.listAllNonDeleted()
        val parentPages = HashMap<String, String>()
        val counts = HashMap<String, Pair<Int, Int>>()
        val activeKids = HashMap<String, MutableList<TodoItem>>()
        val topActive = mutableListOf<TodoItem>()
        for (t in all) {
            if (t.parentId == null) {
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
                val prev = counts[pid] ?: (0 to 0)
                counts[pid] = (prev.first + if (t.done) 1 else 0) to (prev.second + 1)
                if (!t.done) {
                    activeKids.getOrPut(pid) { mutableListOf() }.add(t)
                }
            } else if (!t.done) {
                topActive.add(t)
            }
        }
        val pinnedSet = store.pinnedExpandedIds()
        val rows = mutableListOf<OverlayRow>()
        var expandedExists = false
        for (p in topActive) {
            val c = counts[p.id] ?: (0 to 0)
            val isPinExp = c.second > 0 && pinnedSet.contains(p.id)
            val isSelectedExp = expandedParentId == p.id
            val isExp = isPinExp || isSelectedExp
            if (isSelectedExp) expandedExists = true
            rows.add(
                OverlayRow(
                    item = p,
                    isSub = false,
                    subDone = c.first,
                    subTotal = c.second,
                    expanded = isExp,
                    pinExpanded = isPinExp
                )
            )
            if (isExp) {
                activeKids[p.id]?.forEach { kid ->
                    rows.add(OverlayRow(kid, isSub = true))
                }
            }
        }
        if (expandedParentId != null && !expandedExists) {
            expandedParentId = null
        }
        cardAdapter?.submit(rows)
    }

    private fun showOverlayRowMenu(row: OverlayRow) {
        val popupLayer = overlayPopupLayer ?: return
        val item = row.item
        val targetParentId = if (row.isSub) (item.parentId ?: item.id) else item.id
        TodoruUiHelper.showUnifiedTodoMenu(
            ctx = this,
            popupLayer = popupLayer,
            theme = theme,
            item = item,
            isSub = row.isSub,
            subTotal = row.subTotal,
            pinExpanded = row.pinExpanded,
            pages = store.listPages(),
            onSetPriority = { p ->
                store.setPriorityLocal(item.id, p)
                refreshOverlayRows()
                triggerSync(forceFull = false)
            },
            onToggleArchive = {
                store.toggleDoneLocal(item.id)
                refreshOverlayRows()
                triggerSync(forceFull = false)
            },
            onTogglePinExpand = {
                val nowPinned = store.togglePinnedExpanded(item.id)
                if (!nowPinned && expandedParentId == item.id) {
                    expandedParentId = null
                }
                refreshOverlayRows()
            },
            onAddSub = {
                TodoruUiHelper.showTextInputOverlay(
                    ctx = this,
                    popupLayer = popupLayer,
                    theme = theme,
                    titleText = "添加子待办",
                    hintText = "输入子待办内容",
                    multiline = true,
                    confirmLabel = "添加"
                ) { text ->
                    store.createLocal(text, parentId = targetParentId)
                    expandedParentId = targetParentId
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
            },
            onMoveToPage = { targetPid ->
                if (store.moveTodoToPageLocal(item.id, targetPid.takeIf { it.isNotEmpty() })) {
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
            },
            onDelete = {
                val subCnt = if (item.parentId == null) store.countVisibleChildren(item.id) else 0
                val doDelete = {
                    store.deleteLocal(item.id)
                    refreshOverlayRows()
                    triggerSync(forceFull = false)
                }
                if (subCnt > 0) {
                    TodoruUiHelper.showDeleteTodoConfirmOverlay(
                        ctx = this,
                        popupLayer = popupLayer,
                        theme = theme,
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

    private inner class OverlayAdapter : BaseAdapter() {
        private var rows: List<OverlayRow> = emptyList()

        fun submit(next: List<OverlayRow>) {
            rows = next
            notifyDataSetChanged()
        }

        fun currentDragRows(): List<TodoruUiHelper.DragRowInfo?> = rows.map { r ->
            TodoruUiHelper.DragRowInfo(
                id = r.item.id,
                parentId = r.item.parentId,
                isSub = r.isSub,
                priority = r.item.priority,
                done = r.item.done
            )
        }

        override fun getCount(): Int = rows.size
        override fun getItem(position: Int): Any = rows[position]
        override fun getItemId(position: Int): Long = rows[position].item.id.hashCode().toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            val t = theme
            val view = convertView ?: LayoutInflater.from(this@FloatingEdgeService)
                .inflate(R.layout.widget_todo_item, parent, false)
            view.animate().cancel()
            view.translationX = 0f
            view.alpha = 1f

            val row = rows[position]
            val item = row.item
            val guide = view.findViewById<View>(R.id.widget_item_guide)
            val rowInner = view.findViewById<LinearLayout>(R.id.widget_item_row)
            rowInner.setPadding(if (row.isSub) dp(18) else dp(2), dp(2), dp(4), dp(2))
            guide.visibility = if (row.isSub) View.VISIBLE else View.GONE
            guide.setBackgroundColor(t.guideLine)

            val prio = view.findViewById<View>(R.id.widget_item_prio)
            val check = view.findViewById<ImageView>(R.id.widget_item_check)
            val title = view.findViewById<TextView>(R.id.widget_item_title)
            val badge = view.findViewById<TextView>(R.id.widget_item_badge)

            prio.setBackgroundColor(
                when (item.priority) {
                    2 -> TodoruThemeTokens.PRIO_URGENT
                    1 -> TodoruThemeTokens.PRIO_HIGH
                    else -> Color.TRANSPARENT
                }
            )
            val allSubDone = !row.isSub && row.subTotal > 0 && row.subDone >= row.subTotal
            check.clearColorFilter()
            check.setImageDrawable(
                EndfieldUi.ChamferCheckboxDrawable(
                    checked = false,
                    strokeColor = if (allSubDone) t.cyan else t.borderStrong,
                    fillColor = Color.TRANSPARENT,
                    checkColor = 0xFF141517.toInt(),
                    strokeWidthPx = dpF(1.3f)
                )
            )
            title.text = item.title
            title.setTextColor(t.text)

            if (!row.isSub && row.subTotal > 0) {
                badge.visibility = View.VISIBLE
                badge.text = "${row.subDone}/${row.subTotal}"
                badge.setTextColor(if (allSubDone) t.cyan else t.textDim)
            } else {
                badge.visibility = View.GONE
            }

            val commitArchive = {
                store.toggleDoneLocal(item.id)
                refreshOverlayRows()
                triggerSync(forceFull = false)
            }

            prio.setOnClickListener {
                store.cyclePriorityLocal(item.id)
                refreshOverlayRows()
                triggerSync(forceFull = false)
            }
            check.setOnClickListener { commitArchive() }

            val dragInfo = TodoruUiHelper.DragRowInfo(
                id = item.id,
                parentId = item.parentId,
                isSub = row.isSub,
                priority = item.priority,
                done = item.done
            )
            SwipeTodoTouchHelper.attach(
                view = view,
                thresholdPx = dp(46).toFloat(),
                onSwipeMenu = { showOverlayRowMenu(row) },
                onTap = {
                    if (!row.isSub && row.subTotal > 0) {
                        if (!row.pinExpanded) {
                            expandedParentId = if (expandedParentId == item.id) null else item.id
                            refreshOverlayRows()
                        }
                    } else {
                        overlayPopupLayer?.let { layer ->
                            TodoruUiHelper.showTextInputOverlay(
                                ctx = this@FloatingEdgeService,
                                popupLayer = layer,
                                theme = theme,
                                titleText = "编辑待办",
                                hintText = "待办内容",
                                initialText = item.title,
                                multiline = true,
                                confirmLabel = "保存"
                            ) { updated ->
                                store.updateTitleLocal(item.id, updated)
                                refreshOverlayRows()
                                triggerSync(forceFull = false)
                            }
                        }
                    }
                },
                onDragStart = { overlayDragController?.start(dragInfo) },
                onDragMove = { rx, ry -> overlayDragController?.move(rx, ry) },
                onDragEnd = { _, _, cancelled -> overlayDragController?.end(cancelled) }
            )
            return view
        }
    }

    companion object {
        private const val ACTION_REFRESH_UI = "io.todoru.app.OVERLAY_REFRESH"

        fun start(context: Context) {
            val intent = Intent(context, FloatingEdgeService::class.java)
            context.startForegroundService(intent)
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, FloatingEdgeService::class.java))
        }

        fun notifyRefresh(context: Context) {
            if (!TodoruStore(context).isOverlayEnabled()) return
            if (!Settings.canDrawOverlays(context)) return
            val intent = Intent(context, FloatingEdgeService::class.java).apply {
                action = ACTION_REFRESH_UI
            }
            try {
                context.startService(intent)
            } catch (_: Exception) {
            }
        }
    }
}
