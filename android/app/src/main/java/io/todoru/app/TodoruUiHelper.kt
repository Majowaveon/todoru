package io.todoru.app

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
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
 * Shared dark translucent UI helpers used by BOTH [MainActivity] and [FloatingEdgeService]
 * (in-container FrameLayout overlays avoid Android 12+ / OriginOS overlay AlertDialog restrictions
 * while matching the PC Slint Zero-Chrome aesthetic).
 */
object TodoruUiHelper {

    fun dp(ctx: Context, v: Int): Int = (v * ctx.resources.displayMetrics.density).toInt()

    fun roundedBg(fillHex: String, radiusPx: Float, strokeHex: String? = null, strokeWidthPx: Int = 0): GradientDrawable {
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusPx
            setColor(Color.parseColor(fillHex))
            if (strokeHex != null && strokeWidthPx > 0) {
                setStroke(strokeWidthPx, Color.parseColor(strokeHex))
            }
        }
    }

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

            val allTabs = listOf<Pair<String, String>>("" to "默认") + pages.map { it.id to it.name }
            for ((idx, pair) in allTabs.withIndex()) {
                val (pid, name) = pair
                val isDefault = pid.isEmpty()
                val tv = TextView(ctx).apply {
                    text = name
                    textSize = 12f
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                    maxWidth = dp(ctx, 120)
                    gravity = Gravity.CENTER
                    setPadding(dp(ctx, 10), dp(ctx, 4), dp(ctx, 10), dp(ctx, 4))
                }
                val lp = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    dp(ctx, 26)
                ).apply {
                    if (idx > 0) marginStart = dp(ctx, 4)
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
                    view.alpha = 0.5f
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

        /**
         * Hit-tests `(rawX, rawY)` against all tab chips during a top-level todo drag.
         * Returns `""` for 默认, custom `pageId` for a custom tab, or `null` if not hovering a different tab.
         */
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
            val isDrop = dropHighlightId != null && dropHighlightId == entry.id
            val isActive = currentActiveId == entry.id
            val r = dp(ctx, 6).toFloat()
            when {
                isDrop -> {
                    entry.view.background = roundedBg("#443FB950", r, "#CC3FB950", dp(ctx, 1))
                    entry.view.setTextColor(Color.WHITE)
                    entry.view.setTypeface(null, Typeface.BOLD)
                }

                isActive -> {
                    entry.view.background = roundedBg("#22FFFFFF", r, "#30FFFFFF", dp(ctx, 1))
                    entry.view.setTextColor(Color.WHITE)
                    entry.view.setTypeface(null, Typeface.BOLD)
                }

                else -> {
                    entry.view.background = roundedBg("#00000000", r)
                    entry.view.setTextColor(Color.parseColor("#FF8A93A2"))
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
            ensureInsertLine().visibility = View.GONE
        }

        fun move(rawX: Float, rawY: Float) {
            val item = draggedItem ?: return
            val activePid = getActivePageId()

            // 1. Top-level todos can drop onto another tab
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

            // 2. Compute priority-constrained insertion slots among currently laid-out ListView rows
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

            // Build screen Y spans for visible active rows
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

            // Full ordered list of OTHER same-bucket items (to map visible position -> global bucket index)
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

            // Collect (bucketSlotIdx, screenY) candidates strictly within same priority tier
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
                setBackgroundColor(Color.parseColor("#FF3FB950"))
                visibility = View.GONE
            }
            val lp = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(ctx, 2)
            ).apply {
                marginStart = dp(ctx, 6)
                marginEnd = dp(ctx, 6)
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

    /**
     * Unified Todo Context Menu (matching PC right-click menu):
     * 1. Priority (Urgent / High / Normal pills)
     * 2. Archive / Restore
     * 3. Pin Expand (only for active parents with sub-todos)
     * 4. Add sub-todo (active items)
     * 5. Move to Page (active top-level items when custom pages exist)
     * 6. Delete
     */
    fun showUnifiedTodoMenu(
        ctx: Context,
        popupLayer: FrameLayout,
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
            setBackgroundColor(Color.parseColor("#77000000"))
            setOnClickListener { dismissPopup(popupLayer) }
        }

        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#F81C2028", dp(ctx, 10).toFloat(), "#30FFFFFF", dp(ctx, 1))
            val pad = dp(ctx, 8)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }

        // 1. Priority 3-pill row
        val prioRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val prioSpecs = listOf(
            Triple(2, "紧急", "#FFF25F5C" to "#38F25F5C"),
            Triple(1, "重要", "#FFF5A623" to "#38F5A623"),
            Triple(0, "普通", "#FFD2D7E0" to "#26FFFFFF")
        )
        prioSpecs.forEachIndexed { idx, (pVal, label, colors) ->
            val selected = item.priority == pVal
            val btn = TextView(ctx).apply {
                text = label
                textSize = 12f
                gravity = Gravity.CENTER
                setTextColor(Color.parseColor(colors.first))
                if (selected) setTypeface(null, Typeface.BOLD)
                background = roundedBg(
                    if (selected) colors.second else "#10FFFFFF",
                    dp(ctx, 6).toFloat(),
                    if (selected) colors.first else null,
                    if (selected) dp(ctx, 1) else 0
                )
                setOnClickListener {
                    dismissPopup(popupLayer)
                    onSetPriority(pVal)
                }
            }
            val lp = LinearLayout.LayoutParams(0, dp(ctx, 32), 1f).apply {
                if (idx > 0) marginStart = dp(ctx, 5)
            }
            prioRow.addView(btn, lp)
        }
        card.addView(prioRow, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        card.addView(makeDivider(ctx))

        // 2. Archive / Restore
        card.addView(makeMenuRow(ctx, if (item.done) "恢复为待办" else "归档", "#FFE6E8EC") {
            dismissPopup(popupLayer)
            onToggleArchive()
        })

        // 3. Pin Expand (only for active parents with sub-todos)
        if (!isSub && !item.done && subTotal > 0) {
            card.addView(makeMenuRow(ctx, if (pinExpanded) "取消固定展开" else "固定展开", "#FFE6E8EC") {
                dismissPopup(popupLayer)
                onTogglePinExpand()
            })
        }

        // 4. Add sub-todo (active rows only)
        if (!item.done) {
            card.addView(makeMenuRow(ctx, "增加子待办", "#FFE6E8EC") {
                dismissPopup(popupLayer)
                onAddSub()
            })
        }

        // 5. Move to Page (active top-level rows when custom pages exist)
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
            val moveHeader = makeMenuRow(ctx, "移动到分页 ▸", "#FFE6E8EC") {}
            moveHeader.setOnClickListener {
                val show = subContainer.visibility != View.VISIBLE
                subContainer.visibility = if (show) View.VISIBLE else View.GONE
                moveHeader.text = if (show) "移动到分页 ▾" else "移动到分页 ▸"
            }
            for ((tid, tname) in moveTargets) {
                val row = makeMenuRow(ctx, tname, "#FFB8C0CC", heightDp = 32) {
                    dismissPopup(popupLayer)
                    onMoveToPage(tid)
                }
                subContainer.addView(row)
            }
            card.addView(moveHeader)
            card.addView(subContainer)
        }

        card.addView(makeDivider(ctx))

        // 6. Delete
        card.addView(makeMenuRow(ctx, "删除", "#FFF25F5C") {
            dismissPopup(popupLayer)
            onDelete()
        })

        val scrollWrap = ScrollView(ctx).apply {
            addView(card)
        }
        val cardLp = FrameLayout.LayoutParams(
            dp(ctx, 224),
            ViewGroup.LayoutParams.WRAP_CONTENT,
            Gravity.CENTER
        )
        backdrop.addView(scrollWrap, cardLp)
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showTabMenuOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        page: PageItem,
        onRename: () -> Unit,
        onDelete: () -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(Color.parseColor("#77000000"))
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#F81C2028", dp(ctx, 10).toFloat(), "#30FFFFFF", dp(ctx, 1))
            val pad = dp(ctx, 8)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }
        val header = TextView(ctx).apply {
            text = "分页「${page.name}」"
            textSize = 12f
            setTextColor(Color.parseColor("#FF9AA3B2"))
            setPadding(dp(ctx, 8), dp(ctx, 4), dp(ctx, 8), dp(ctx, 6))
        }
        card.addView(header)
        card.addView(makeDivider(ctx))
        card.addView(makeMenuRow(ctx, "重命名", "#FFE6E8EC") {
            dismissPopup(popupLayer)
            onRename()
        })
        card.addView(makeMenuRow(ctx, "删除分页", "#FFF25F5C") {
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
        page: PageItem,
        todoCount: Int,
        onConfirm: (deleteTodos: Boolean) -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(Color.parseColor("#88000000"))
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#FA1C2028", dp(ctx, 10).toFloat(), "#33FFFFFF", dp(ctx, 1))
            val pad = dp(ctx, 12)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }
        val title = TextView(ctx).apply {
            text = "删除分页「${page.name}」"
            textSize = 13.5f
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.WHITE)
        }
        card.addView(title)

        if (todoCount > 0) {
            val sub = TextView(ctx).apply {
                text = "该分页包含 $todoCount 条待办，请选择处理方式："
                textSize = 11.5f
                setTextColor(Color.parseColor("#FF9AA3B2"))
                setPadding(0, dp(ctx, 6), 0, dp(ctx, 10))
            }
            card.addView(sub)

            card.addView(makeActionButton(ctx, "确认并移回默认", "#443FB950", "#FFFFFFFF", "#663FB950") {
                dismissPopup(popupLayer)
                onConfirm(false)
            })
            card.addView(makeActionButton(ctx, "确认并删除待办", "#44F25F5C", "#FFFFFFFF", "#66F25F5C", topMarginDp = 6) {
                dismissPopup(popupLayer)
                onConfirm(true)
            })
            card.addView(makeActionButton(ctx, "取消", "#14FFFFFF", "#FFB8C0CC", null, topMarginDp = 6) {
                dismissPopup(popupLayer)
            })
        } else {
            val row = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(ctx, 12), 0, 0)
            }
            val cancelBtn = makeActionButton(ctx, "取消", "#18FFFFFF", "#FFD2D7E0", null) {
                dismissPopup(popupLayer)
            }
            val okBtn = makeActionButton(ctx, "确认删除", "#44F25F5C", "#FFFFFFFF", "#66F25F5C") {
                dismissPopup(popupLayer)
                onConfirm(false)
            }
            row.addView(cancelBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f))
            row.addView(okBtn, LinearLayout.LayoutParams(0, dp(ctx, 34), 1f).apply { marginStart = dp(ctx, 8) })
            card.addView(row)
        }

        backdrop.addView(
            card,
            FrameLayout.LayoutParams(dp(ctx, 240), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showDeleteTodoConfirmOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
        titleText: String,
        subCount: Int,
        onConfirm: () -> Unit
    ) {
        popupLayer.removeAllViews()
        popupLayer.visibility = View.VISIBLE

        val backdrop = FrameLayout(ctx).apply {
            setBackgroundColor(Color.parseColor("#88000000"))
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#FA1C2028", dp(ctx, 10).toFloat(), "#33FFFFFF", dp(ctx, 1))
            val pad = dp(ctx, 12)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }
        val shortTitle = titleText.substringBefore('\n').take(24)
        val title = TextView(ctx).apply {
            text = "删除「$shortTitle」？"
            textSize = 13.5f
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.WHITE)
        }
        val sub = TextView(ctx).apply {
            text = "将连同旗下 $subCount 条子待办一起移入底部已删除历史（可随时恢复）。"
            textSize = 11.5f
            setTextColor(Color.parseColor("#FF9AA3B2"))
            setPadding(0, dp(ctx, 6), 0, dp(ctx, 10))
        }
        val row = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
        }
        val cancelBtn = makeActionButton(ctx, "取消", "#18FFFFFF", "#FFD2D7E0", null) {
            dismissPopup(popupLayer)
        }
        val okBtn = makeActionButton(ctx, "确认删除", "#44F25F5C", "#FFFFFFFF", "#66F25F5C") {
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
            FrameLayout.LayoutParams(dp(ctx, 240), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
        )
        popupLayer.addView(
            backdrop,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    fun showTextInputOverlay(
        ctx: Context,
        popupLayer: FrameLayout,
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
            setBackgroundColor(Color.parseColor("#88000000"))
            setOnClickListener { dismissPopup(popupLayer) }
        }
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#FA1C2028", dp(ctx, 10).toFloat(), "#33FFFFFF", dp(ctx, 1))
            val pad = dp(ctx, 12)
            setPadding(pad, pad, pad, pad)
            isClickable = true
        }
        val title = TextView(ctx).apply {
            text = titleText
            textSize = 13f
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.WHITE)
        }
        val edit = EditText(ctx).apply {
            hint = hintText
            setText(initialText)
            setSelection(initialText.length)
            setTextColor(Color.WHITE)
            setHintTextColor(Color.parseColor("#55E6E8EC"))
            background = roundedBg("#18FFFFFF", dp(ctx, 6).toFloat(), "#28FFFFFF", dp(ctx, 1))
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
        val cancelBtn = makeActionButton(ctx, "取消", "#18FFFFFF", "#FFD2D7E0", null) {
            dismissPopup(popupLayer)
        }
        val okBtn = makeActionButton(ctx, confirmLabel, "#443FB950", "#FFFFFFFF", "#663FB950") {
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
            FrameLayout.LayoutParams(dp(ctx, 248), ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER)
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

    private fun makeDivider(ctx: Context): View = View(ctx).apply {
        setBackgroundColor(Color.parseColor("#1AFFFFFF"))
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, 1)).apply {
            topMargin = dp(ctx, 5)
            bottomMargin = dp(ctx, 5)
        }
    }

    private fun makeMenuRow(
        ctx: Context,
        label: String,
        colorHex: String,
        heightDp: Int = 36,
        onClick: () -> Unit
    ): TextView = TextView(ctx).apply {
        text = label
        textSize = 13f
        setTextColor(Color.parseColor(colorHex))
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(ctx, 8), 0, dp(ctx, 8), 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, heightDp))
        setOnClickListener { onClick() }
    }

    private fun makeActionButton(
        ctx: Context,
        label: String,
        fillHex: String,
        textHex: String,
        strokeHex: String?,
        topMarginDp: Int = 0,
        onClick: () -> Unit
    ): TextView = TextView(ctx).apply {
        text = label
        textSize = 12f
        setTextColor(Color.parseColor(textHex))
        gravity = Gravity.CENTER
        background = roundedBg(fillHex, dp(ctx, 6).toFloat(), strokeHex, if (strokeHex != null) dp(ctx, 1) else 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ctx, 34)).apply {
            if (topMarginDp > 0) topMargin = dp(ctx, topMarginDp)
        }
        setOnClickListener { onClick() }
    }
}
