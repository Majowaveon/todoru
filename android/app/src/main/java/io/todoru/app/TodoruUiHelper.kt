package io.todoru.app

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.ScrollView
import android.widget.TextView
import kotlin.math.abs

/**
 * Shared Endfield industrial UI helpers used by BOTH [MainActivity] and [FloatingEdgeService]:
 * Swiss underline tab strip, priority-constrained drag controller, and 45° chamfered overlays.
 */
object TodoruUiHelper {

    fun dp(ctx: Context, v: Int): Int = EndfieldUi.dpInt(ctx, v)
    fun dpF(ctx: Context, v: Float): Float = EndfieldUi.dp(ctx, v)

    data class DragRowInfo(
        val id: String,
        val parentId: String?,
        val isSub: Boolean,
        val priority: Int,
        val done: Boolean
    )

    class TabStripController(
        private val ctx: Context,
        private val tabContainer: LinearLayout,
        private val getTheme: () -> TodoruThemeTokens.ResolvedTheme,
        private val onSelectPage: (pageId: String) -> Unit,
        private val onOpenTabMenu: (page: PageItem) -> Unit,
        private val onReorderPage: (pageId: String, targetIdx: Int) -> Unit
    ) {
        private data class ChipEntry(
            val id: String, // "" = 默认
            val isDefault: Boolean,
            val view: TextView
        )

        private val entries = mutableListOf<ChipEntry>()
        private var currentActiveId: String = ""
        private var dropHighlightId: String? = null // null = none, "" = 默认, else custom pageId

        fun render(pages: List<PageItem>, activePageId: String) {
            currentActiveId = activePageId
            dropHighlightId = null
            tabContainer.removeAllViews()
            entries.clear()

            val allTabs = listOf("" to "默认") + pages.map { it.id to it.name }
            for ((idx, pair) in allTabs.withIndex()) {
                val (pid, name) = pair
                val isDefault = pid.isEmpty()
                val tv = TextView(ctx).apply {
                    text = name
                    textSize = 12.5f
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                    maxWidth = dp(ctx, 128)
                    gravity = Gravity.CENTER
                    setPadding(dp(ctx, 11), dp(ctx, 2), dp(ctx, 11), dp(ctx, 4))
                }
                val lp = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.MATCH_PARENT
                ).apply {
                    if (idx > 0) marginStart = dp(ctx, 2)
                    gravity = Gravity.CENTER_VERTICAL
                }
                val entry = ChipEntry(pid, isDefault, tv)
                entries.add(entry)
                styleChip(entry)

                if (isDefault) {
                    tv.setOnClickListener { onSelectPage("") }
                } else {
                    val pageObj = pages.first { it.id == pid }
                    attachCustomTabTouch(tv, pageObj)
                }
                tabContainer.addView(tv, lp)
            }
        }

        fun restyle() {
            entries.forEach { styleChip(it) }
        }

        private fun attachCustomTabTouch(view: TextView, page: PageItem) {
            val touchSlop = ViewConfiguration.get(ctx).scaledTouchSlop.toFloat()
            val longPressTimeout = ViewConfiguration.getLongPressTimeout().toLong()
            var downX = 0f
            var downY = 0f
            var longPressed = false
            var draggingTab = false
            var movedBeyondSlop = false
            var targetCustomIdx = -1

            val lpRunnable = Runnable {
                if (!movedBeyondSlop) {
                    longPressed = true
                    view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                    view.parent?.requestDisallowInterceptTouchEvent(true)
                    view.alpha = 0.48f
                }
            }

            view.setOnTouchListener { v, ev ->
                when (ev.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        downX = ev.rawX
                        downY = ev.rawY
                        longPressed = false
                        draggingTab = false
                        movedBeyondSlop = false
                        targetCustomIdx = -1
                        v.removeCallbacks(lpRunnable)
                        v.postDelayed(lpRunnable, longPressTimeout)
                        true
                    }

                    MotionEvent.ACTION_MOVE -> {
                        val dx = ev.rawX - downX
                        val dy = ev.rawY - downY
                        if (!longPressed) {
                            if (abs(dx) > touchSlop || abs(dy) > touchSlop) {
                                movedBeyondSlop = true
                                v.removeCallbacks(lpRunnable)
                                return@setOnTouchListener false
                            }
                            return@setOnTouchListener true
                        }
                        if (!draggingTab && abs(dx) > dp(ctx, 10)) {
                            draggingTab = true
                        }
                        if (draggingTab) {
                            v.translationX = dx * 0.35f
                            val customOthers = entries.filter { !it.isDefault && it.id != page.id }
                            if (customOthers.isNotEmpty()) {
                                val loc = IntArray(2)
                                val centers = customOthers.map { e ->
                                    e.view.getLocationOnScreen(loc)
                                    loc[0] + e.view.width / 2f
                                }
                                var slot = centers.size
                                for (i in centers.indices) {
                                    if (ev.rawX < centers[i]) {
                                        slot = i
                                        break
                                    }
                                }
                                targetCustomIdx = slot
                            }
                        }
                        true
                    }

                    MotionEvent.ACTION_UP -> {
                        v.removeCallbacks(lpRunnable)
                        v.parent?.requestDisallowInterceptTouchEvent(false)
                        v.alpha = 1f
                        v.translationX = 0f
                        if (draggingTab) {
                            if (targetCustomIdx >= 0) {
                                onReorderPage(page.id, targetCustomIdx)
                            }
                        } else if (longPressed) {
                            onOpenTabMenu(page)
                        } else if (!movedBeyondSlop) {
                            onSelectPage(page.id)
                        }
                        true
                    }

                    MotionEvent.ACTION_CANCEL -> {
                        v.removeCallbacks(lpRunnable)
                        v.parent?.requestDisallowInterceptTouchEvent(false)
                        v.alpha = 1f
                        v.translationX = 0f
                        false
                    }

                    else -> false
                }
            }
        }

        fun updateDropHighlight(rawX: Float, rawY: Float, currentPageId: String): String? {
            val loc = IntArray(2)
            var found: String? = null
            for (e in entries) {
                e.view.getLocationOnScreen(loc)
                val x0 = loc[0] - dp(ctx, 2)
                val x1 = loc[0] + e.view.width + dp(ctx, 2)
                val y0 = loc[1] - dp(ctx, 8)
                val y1 = loc[1] + e.view.height + dp(ctx, 8)
                if (rawX >= x0 && rawX <= x1 && rawY >= y0 && rawY <= y1) {
                    if (e.id != currentPageId) {
                        found = e.id
                    }
                    break
                }
            }
            if (found != dropHighlightId) {
                dropHighlightId = found
                entries.forEach { styleChip(it) }
            }
            return found
        }

        fun clearDropHighlight() {
            if (dropHighlightId != null) {
                dropHighlightId = null
                entries.forEach { styleChip(it) }
            }
        }

        private fun styleChip(entry: ChipEntry) {
            val t = getTheme()
            val isDrop = dropHighlightId != null && dropHighlightId == entry.id
            val isActive = currentActiveId == entry.id
            val lineH = dpF(ctx, 2f)
            when {
                isDrop -> {
                    entry.view.background = EndfieldUi.TabUnderlineDrawable(t.accentSoft, t.accentBorder, lineH)
                    entry.view.setTextColor(t.accentInk)
                    entry.view.setTypeface(null, Typeface.BOLD)
                }

                isActive -> {
                    entry.view.background = EndfieldUi.TabUnderlineDrawable(Color.TRANSPARENT, t.accentBorder, lineH)
                    entry.view.setTextColor(t.text)
                    entry.view.setTypeface(null, Typeface.BOLD)
                }

                else -> {
                    entry.view.background = null
                    entry.view.setTextColor(t.textMuted)
                    entry.view.setTypeface(null, Typeface.NORMAL)
                }
            }
        }
    }

    /**
     * Coordinates priority-constrained ListView drag-to-reorder + top-level drag-to-tab.
     */
    class TodoDragController(
        private val ctx: Context,
        private val listView: ListView,
        private val listFrame: FrameLayout,
        private val tabController: TabStripController,
        private val getTheme: () -> TodoruThemeTokens.ResolvedTheme,
        private val getRows: () -> List<DragRowInfo?>,
        private val getActivePageId: () -> String,
        private val onMoveToPage: (todoId: String, targetPageId: String) -> Unit,
        private val onReorder: (todoId: String, targetSlotIdx: Int) -> Unit
    ) {
        private var insertLine: View? = null
        private var draggedItem: DragRowInfo? = null
        private var targetTabId: String? = null
        private var targetSlotIdx: Int? = null

        fun start(item: DragRowInfo) {
            draggedItem = item
            targetTabId = null
            targetSlotIdx = null
            ensureInsertLine().apply {
                setBackgroundColor(getTheme().accent)
                visibility = View.GONE
            }
        }

        fun move(rawX: Float, rawY: Float) {
            val item = draggedItem ?: return
            val activePid = getActivePageId()

            if (!item.isSub) {
                val tabHit = tabController.updateDropHighlight(rawX, rawY, activePid)
                if (tabHit != null) {
                    targetTabId = tabHit
                    targetSlotIdx = null
                    ensureInsertLine().visibility = View.GONE
                    return
                }
            }
            tabController.clearDropHighlight()
            targetTabId = null

            val rows = getRows()
            val frameLoc = IntArray(2)
            listFrame.getLocationOnScreen(frameLoc)
            val frameTopScreen = frameLoc[1].toFloat()

            val firstVis = listView.firstVisiblePosition
            val childCount = listView.childCount
            if (childCount <= 0) {
                ensureInsertLine().visibility = View.GONE
                return
            }

            data class VisRow(val info: DragRowInfo, val topScreen: Float, val bottomScreen: Float)
            val vis = mutableListOf<VisRow>()
            val loc = IntArray(2)
            for (ci in 0 until childCount) {
                val pos = firstVis + ci
                val info = rows.getOrNull(pos) ?: continue
                if (info.done) continue
                val child = listView.getChildAt(ci) ?: continue
                child.getLocationOnScreen(loc)
                vis.add(VisRow(info, loc[1].toFloat(), (loc[1] + child.height).toFloat()))
            }

            val allBucketOtherIds = if (!item.isSub) {
                rows.filterNotNull()
                    .filter { !it.done && !it.isSub && it.priority == item.priority && it.id != item.id }
                    .map { it.id }
            } else {
                rows.filterNotNull()
                    .filter { !it.done && it.isSub && it.parentId == item.parentId && it.priority == item.priority && it.id != item.id }
                    .map { it.id }
            }
            if (allBucketOtherIds.isEmpty()) {
                targetSlotIdx = null
                ensureInsertLine().visibility = View.GONE
                return
            }
            val bucketIndexById = allBucketOtherIds.withIndex().associate { (i, id) -> id to i }

            val candidates = mutableListOf<Pair<Int, Float>>()
            if (!item.isSub) {
                var i = 0
                while (i < vis.size) {
                    val v = vis[i]
                    if (!v.info.isSub) {
                        var blockBottom = v.bottomScreen
                        var j = i + 1
                        while (j < vis.size && vis[j].info.isSub) {
                            blockBottom = vis[j].bottomScreen
                            j++
                        }
                        val bIdx = bucketIndexById[v.info.id]
                        if (bIdx != null) {
                            candidates.add(bIdx to v.topScreen)
                            candidates.add((bIdx + 1) to blockBottom)
                        }
                        i = j
                    } else {
                        i++
                    }
                }
            } else {
                for (v in vis) {
                    if (v.info.isSub && v.info.parentId == item.parentId && v.info.priority == item.priority) {
                        val bIdx = bucketIndexById[v.info.id]
                        if (bIdx != null) {
                            candidates.add(bIdx to v.topScreen)
                            candidates.add((bIdx + 1) to v.bottomScreen)
                        }
                    }
                }
            }

            if (candidates.isEmpty()) {
                targetSlotIdx = null
                ensureInsertLine().visibility = View.GONE
                return
            }

            val best = candidates.minByOrNull { abs(it.second - rawY) } ?: return
            targetSlotIdx = best.first
            val lineY = (best.second - frameTopScreen).coerceIn(0f, (listFrame.height - dp(ctx, 2)).toFloat())
            val line = ensureInsertLine()
            line.setBackgroundColor(getTheme().accent)
            line.translationY = lineY
            line.visibility = View.VISIBLE
        }

        fun end(cancelled: Boolean) {
            val item = draggedItem
            val tabTarget = targetTabId
            val slotTarget = targetSlotIdx
            draggedItem = null
            targetTabId = null
            targetSlotIdx = null
            tabController.clearDropHighlight()
            insertLine?.visibility = View.GONE

            if (cancelled || item == null) return
            if (tabTarget != null) {
                onMoveToPage(item.id, tabTarget)
            } else if (slotTarget != null) {
                onReorder(item.id, slotTarget)
            }
        }

        private fun ensureInsertLine(): View {
            insertLine?.let { return it }
            val v = View(ctx).apply {
                setBackgroundColor(getTheme().accent)
                visibility = View.GONE
            }
            val lp = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(ctx, 2)
            ).apply {
                marginStart = dp(ctx, 4)
                marginEnd = dp(ctx, 4)
            }
            listFrame.addView(v, lp)
            insertLine = v
            return v
        }
    }

    fun dismissPopup(popupLayer: FrameLayout) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.GONE
    }

    private fun makeChamferCard(ctx: Context, theme: TodoruThemeTokens.ResolvedTheme, padDp: Int = 8): LinearLayout {
        return LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = EndfieldUi.ChamferBoxDrawable(
                fillColor = theme.menuBg,
                strokeColor = theme.borderStrong,
                strokeWidthPx = dpF(ctx, 1f),
                chamferPx = dpF(ctx, TodoruThemeTokens.CHAMFER_MD_DP)
            )
            val pad = dp(ctx, padDp)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }
    }

    /**
     * Unified Endfield Todo Context Menu (exact match to PC right-click menu):
     * 1. Priority (Urgent / High / Normal crisp rectangular cells)
     * 2. Archive / Restore
     * 3. Pin Expand (active parents with sub-todos)
     * 4. Add sub-todo (active items)
     * 5. Move to Page (active top-level items when custom pages exist)
     * 6. Delete
     */
    fun showUnifiedTodoMenu(
        ctx: Context,
        popupLayer: FrameLayout,
        theme: TodoruThemeTokens.ResolvedTheme,
        item: TodoItem,
        isSub: Boolean,
        subTotal: Int,
        pinExpanded: Boolean,
        pages: List<PageItem>,
        onSetPriority: (Int) -> Unit,
        onToggleArchive: () -> Unit,
        onTogglePinExpand: () -> Unit,
        onAddSub: () -> Unit,
        onMoveToPage: (String) -> Unit,
        onDelete: () -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(TodoruThemeTokens.SCRIM)
            setOnClickListener { dismissPopup(popupLayer) }
        }

        val card = makeChamferCard(ctx, theme, padDp = 8)

        // 1. Priority 3-cell row (matches desktop solid active / wireframe idle)
        val prioRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val darkInk = 0xFF141517.toInt()
        data class PrioSpec(
            val value: Int,
            val label: String,
            val activeBg: Int,
            val activeFg: Int,
            val activeBorder: Int,
            val idleFg: Int
        )
        val prioSpecs = listOf(
            PrioSpec(2, "紧急", TodoruThemeTokens.PRIO_URGENT, darkInk, TodoruThemeTokens.PRIO_URGENT, TodoruThemeTokens.PRIO_URGENT),
            PrioSpec(1, "重要", TodoruThemeTokens.PRIO_HIGH, darkInk, TodoruThemeTokens.PRIO_HIGH, TodoruThemeTokens.PRIO_HIGH),
            PrioSpec(0, "普通", theme.accent, theme.onAccent, theme.accentBorder, theme.textMuted)
        )
        prioSpecs.forEachIndexed { idx, spec ->
            val selected = item.priority == spec.value
            val btn = TextView(ctx).apply {
                text = spec.label
                textSize = 12f
                gravity = Gravity.CENTER
                setTextColor(if (selected) spec.activeFg else spec.idleFg)
                setTypeface(null, if (selected) Typeface.BOLD else Typeface.NORMAL)
                background = EndfieldUi.FlatBoxDrawable(
                    fillColor = if (selected) spec.activeBg else Color.TRANSPARENT,
                    strokeColor = if (selected) spec.activeBorder else theme.border,
                    strokeWidthPx = dpF(ctx, 1f)
                )
                setOnClickListener {
                    dismissPopup(popupLayer)
                    onSetPriority(spec.value)
                }
            }
            val lp = LinearLayout.LayoutParams(0, dp(ctx, 32), 1f).apply {
                if (idx > 0) marginStart = dp(ctx, 5)
            }
            prioRow.addView(btn, lp)
        }
        card.addView(prioRow, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        card.addView(makeDivider(ctx, theme))

        // 2. Archive / Restore
        card.addView(makeMenuRow(ctx, if (item.done) "恢复为待办" else "归档", theme.text) {
            dismissPopup(popupLayer)
            onToggleArchive()
        })

        // 3. Pin Expand
        if (!isSub && !item.done && subTotal > 0) {
            card.addView(makeMenuRow(ctx, if (pinExpanded) "取消固定展开" else "固定展开", theme.text) {
                dismissPopup(popupLayer)
                onTogglePinExpand()
            })
        }

        // 4. Add sub-todo
        if (!item.done) {
            card.addView(makeMenuRow(ctx, "增加子待办", theme.text) {
                dismissPopup(popupLayer)
                onAddSub()
            })
        }

        // 5. Move to Page
        val curPid = item.pageId.orEmpty()
        val moveTargets = mutableListOf<Pair<String, String>>()
        if (!isSub && !item.done && pages.isNotEmpty()) {
            if (curPid.isNotEmpty()) moveTargets.add("" to "默认")
            for (p in pages) {
                if (p.id != curPid) moveTargets.add(p.id to p.name)
            }
        }
        if (moveTargets.isNotEmpty()) {
            val subContainer = LinearLayout(ctx).apply {
                orientation = LinearLayout.VERTICAL
                visibility = View.GONE
                setPadding(dp(ctx, 10), 0, 0, dp(ctx, 2))
            }
            val moveHeader = makeMenuRow(ctx, "移动到分页 ▸", theme.text) {}
            moveHeader.setOnClickListener {
                val show = subContainer.visibility != View.VISIBLE
                subContainer.visibility = if (show) View.VISIBLE else View.GONE
                moveHeader.text = if (show) "移动到分页 ▾" else "移动到分页 ▸"
            }
            for ((tid, tname) in moveTargets) {
                val row = makeMenuRow(ctx, tname, theme.textMuted, heightDp = 32) {
                    dismissPopup(popupLayer)
                    onMoveToPage(tid)
                }
                subContainer.addView(row)
            }
            card.addView(moveHeader)
            card.addView(subContainer)
        }

        card.addView(makeDivider(ctx, theme))

        // 6. Delete
        card.addView(makeMenuRow(ctx, "删除", TodoruThemeTokens.PRIO_URGENT) {
            dismissPopup(popupLayer)
            onDelete()
        })

        val scrollWrap = ScrollView(ctx).apply { addView(card) }
        backdrop.addView(
            scrollWrap,
            FrameLayout.LayoutParams(dp(ctx, 224), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showTabMenuOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        theme: TodoruThemeTokens.ResolvedTheme,
        page: PageItem,
        onRename: () -> Unit,
        onDelete: () -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(TodoruThemeTokens.SCRIM)
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = makeChamferCard(ctx, theme, padDp = 8)
        val header = TextView(ctx).apply {
            text = "分页「${page.name}」"
            textSize = 12f
            setTextColor(theme.textMuted)
            setPadding(dp(ctx, 8), dp(ctx, 4), dp(ctx, 8), dp(ctx, 6))
        }
        card.addView(header)
        card.addView(makeDivider(ctx, theme))
        card.addView(makeMenuRow(ctx, "重命名", theme.text) {
            dismissPopup(popupLayer)
            onRename()
        })
        card.addView(makeMenuRow(ctx, "删除分页", TodoruThemeTokens.PRIO_URGENT) {
            dismissPopup(popupLayer)
            onDelete()
        })

        backdrop.addView(
            card,
            FrameLayout.LayoutParams(dp(ctx, 196), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showDeletePageConfirmOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        theme: TodoruThemeTokens.ResolvedTheme,
        page: PageItem,
        todoCount: Int,
        onConfirm: (deleteTodos: Boolean) -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(TodoruThemeTokens.SCRIM)
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = makeChamferCard(ctx, theme, padDp = 12)
        val title = TextView(ctx).apply {
            text = "删除分页「${page.name}」"
            textSize = 13.5f
            setTypeface(null, Typeface.BOLD)
            setTextColor(theme.text)
        }
        card.addView(title)

        if (todoCount > 0) {
            val sub = TextView(ctx).apply {
                text = "该分页包含 $todoCount 条待办，请选择处理方式："
                textSize = 11.5f
                setTextColor(theme.textMuted)
                setPadding(0, dp(ctx, 6), 0, dp(ctx, 10))
            }
            card.addView(sub)

            card.addView(makeChamferButton(ctx, "确认并移回默认", theme.accent, theme.onAccent, theme.accentBorder, bold = true) {
                dismissPopup(popupLayer)
                onConfirm(false)
            })
            card.addView(
                makeChamferButton(
                    ctx,
                    "确认并删除待办",
                    TodoruThemeTokens.PRIO_URGENT_HOVER,
                    TodoruThemeTokens.PRIO_URGENT,
                    TodoruThemeTokens.PRIO_URGENT_BORDER,
                    topMarginDp = 6
                ) {
                    dismissPopup(popupLayer)
                    onConfirm(true)
                }
            )
            card.addView(
                makeChamferButton(ctx, "取消", theme.surface1, theme.textMuted, theme.borderStrong, topMarginDp = 6) {
                    dismissPopup(popupLayer)
                }
            )
        } else {
            val row = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(ctx, 12), 0, 0)
            }
            val cancelBtn = makeChamferButton(ctx, "取消", theme.surface1, theme.text, theme.borderStrong) {
                dismissPopup(popupLayer)
            }
            val okBtn = makeChamferButton(
                ctx,
                "确认删除",
                TodoruThemeTokens.PRIO_URGENT_HOVER,
                TodoruThemeTokens.PRIO_URGENT,
                TodoruThemeTokens.PRIO_URGENT_BORDER
            ) {
                dismissPopup(popupLayer)
                onConfirm(false)
            }
            row.addView(cancelBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f))
            row.addView(okBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f).apply { marginStart = dp(ctx, 8) })
            card.addView(row)
        }

        backdrop.addView(
            card,
            FrameLayout.LayoutParams(dp(ctx, 244), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showDeleteTodoConfirmOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        theme: TodoruThemeTokens.ResolvedTheme,
        titleText: String,
        subCount: Int,
        onConfirm: () -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(TodoruThemeTokens.SCRIM)
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = makeChamferCard(ctx, theme, padDp = 12)
        val shortTitle = titleText.substringBefore('\n').take(24)
        val title = TextView(ctx).apply {
            text = "删除「$shortTitle」？"
            textSize = 13.5f
            setTypeface(null, Typeface.BOLD)
            setTextColor(theme.text)
        }
        val sub = TextView(ctx).apply {
            text = "将连同旗下 $subCount 条子待办一起移入底部已删除历史（可随时恢复）。"
            textSize = 11.5f
            setTextColor(theme.textMuted)
            setPadding(0, dp(ctx, 6), 0, dp(ctx, 10))
        }
        val row = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
        }
        val cancelBtn = makeChamferButton(ctx, "取消", theme.surface1, theme.text, theme.borderStrong) {
            dismissPopup(popupLayer)
        }
        val okBtn = makeChamferButton(
            ctx,
            "确认删除",
            TodoruThemeTokens.PRIO_URGENT_HOVER,
            TodoruThemeTokens.PRIO_URGENT,
            TodoruThemeTokens.PRIO_URGENT_BORDER
        ) {
            dismissPopup(popupLayer)
            onConfirm()
        }
        row.addView(cancelBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f))
        row.addView(okBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f).apply { marginStart = dp(ctx, 8) })

        card.addView(title)
        card.addView(sub)
        card.addView(row)

        backdrop.addView(
            card,
            FrameLayout.LayoutParams(dp(ctx, 244), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showTextInputOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        theme: TodoruThemeTokens.ResolvedTheme,
        titleText: String,
        hintText: String,
        initialText: String = "",
        multiline: Boolean = false,
        confirmLabel: String = "确定",
        onSubmit: (String) -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(TodoruThemeTokens.SCRIM)
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = makeChamferCard(ctx, theme, padDp = 12)
        val title = TextView(ctx).apply {
            text = titleText
            textSize = 13f
            setTypeface(null, Typeface.BOLD)
            setTextColor(theme.text)
        }
        val edit = EditText(ctx).apply {
            hint = hintText
            setText(initialText)
            setSelection(initialText.length)
            setTextColor(theme.text)
            setHintTextColor(theme.textDim)
            background = EndfieldUi.FlatBoxDrawable(
                fillColor = theme.inputBg,
                strokeColor = theme.accentBorder,
                strokeWidthPx = dpF(ctx, 1f)
            )
            textSize = 13.5f
            val p = dp(ctx, 9)
            setPadding(p, p, p, p)
            if (multiline) {
                inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
                gravity = Gravity.TOP or Gravity.START
                isVerticalScrollBarEnabled = true
                minLines = 2
                maxLines = 8
            } else {
                inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                isSingleLine = true
                imeOptions = EditorInfo.IME_ACTION_DONE
            }
        }
        val doCommit = {
            val txt = edit.text?.toString()?.trim().orEmpty()
            dismissPopup(popupLayer)
            if (txt.isNotEmpty()) onSubmit(txt)
        }
        if (!multiline) {
            edit.setOnEditorActionListener { _, actionId, _ ->
                if (actionId == EditorInfo.IME_ACTION_DONE) {
                    doCommit()
                    true
                } else {
                    false
                }
            }
        }

        val btnRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(ctx, 10), 0, 0)
        }
        val cancelBtn = makeChamferButton(ctx, "取消", theme.surface1, theme.text, theme.borderStrong) {
            dismissPopup(popupLayer)
        }
        val okBtn = makeChamferButton(ctx, confirmLabel, theme.accent, theme.onAccent, theme.accentBorder, bold = true) {
            doCommit()
        }
        btnRow.addView(cancelBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f))
        btnRow.addView(okBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f).apply { marginStart = dp(ctx, 8) })

        card.addView(title)
        card.addView(
            edit,
            LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                topMargin = dp(ctx, 8)
            }
        )
        card.addView(btnRow)

        backdrop.addView(
            card,
            FrameLayout.LayoutParams(dp(ctx, 256), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
        edit.post {
            edit.requestFocus()
            val imm = ctx.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
            imm?.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT)
        }
    }

    private fun makeDivider(ctx: Context, theme: TodoruThemeTokens.ResolvedTheme): View = View(ctx).apply {
        setBackgroundColor(theme.border)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, 1)).apply {
            topMargin = dp(ctx, 5)
            bottomMargin = dp(ctx, 5)
        }
    }

    private fun makeMenuRow(
        ctx: Context,
        label: String,
        textColor: Int,
        heightDp: Int = 36,
        onClick: () -> Unit
    ): TextView = TextView(ctx).apply {
        text = label
        textSize = 13f
        setTextColor(textColor)
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(ctx, 8), 0, dp(ctx, 8), 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, heightDp))
        setOnClickListener { onClick() }
    }

    private fun makeChamferButton(
        ctx: Context,
        label: String,
        fillColor: Int,
        textColor: Int,
        strokeColor: Int,
        bold: Boolean = false,
        topMarginDp: Int = 0,
        onClick: () -> Unit
    ): TextView = TextView(ctx).apply {
        text = label
        textSize = 12f
        setTextColor(textColor)
        setTypeface(null, if (bold) Typeface.BOLD else Typeface.NORMAL)
        gravity = Gravity.CENTER
        background = EndfieldUi.ChamferBoxDrawable(
            fillColor = fillColor,
            strokeColor = strokeColor,
            strokeWidthPx = dpF(ctx, 1f),
            chamferPx = dpF(ctx, TodoruThemeTokens.CHAMFER_SM_DP)
        )
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, 34)).apply {
            if (topMarginDp > 0) topMargin = dp(ctx, topMarginDp)
        }
        setOnClickListener { onClick() }
    }
}
