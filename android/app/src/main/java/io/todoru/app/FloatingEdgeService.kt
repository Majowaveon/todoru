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
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.view.Gravity
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.EditText
import android.widget.ImageView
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
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private var pillView: View? = null
    private var pillParams: WindowManager.LayoutParams? = null
    private var cardView: View? = null
    private var cardAdapter: OverlayAdapter? = null
    private var expanded = false
    private var expandedParentId: String? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        store = TodoruStore(this)
        startForegroundNotification()
        if (Settings.canDrawOverlays(this)) {
            showPill()
        } else {
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_REFRESH_UI) {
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

    private fun showPill() {
        if (pillView != null) return
        val v = TextView(this).apply {
            setBackgroundResource(R.drawable.bg_edge_pill)
            text = "t\no\nd\no\nr\nu"
            textSize = 9.5f
            setLineSpacing(0f, 0.85f)
            setTextColor(Color.parseColor("#CCD8DEE9"))
            gravity = Gravity.CENTER
            setPadding(dp(2), dp(4), 0, dp(4))
        }
        val params = WindowManager.LayoutParams(
            dp(24),
            dp(88),
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.END or Gravity.TOP
            x = 0
            y = (resources.displayMetrics.heightPixels * 0.28f).toInt()
        }

        var downY = 0f
        var startParamY = 0
        var dragged = false

        v.setOnTouchListener { _, ev ->
            when (ev.action) {
                MotionEvent.ACTION_DOWN -> {
                    downY = ev.rawY
                    startParamY = params.y
                    dragged = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dy = (ev.rawY - downY).toInt()
                    if (abs(dy) > dp(6)) {
                        dragged = true
                        params.y = (startParamY + dy).coerceIn(dp(40), resources.displayMetrics.heightPixels - dp(120))
                        wm.updateViewLayout(v, params)
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!dragged) {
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

    private fun expandCard() {
        if (expanded) return
        expanded = true
        pillView?.visibility = View.GONE

        val card = LayoutInflater.from(this).inflate(R.layout.overlay_edge_card, null)
        val listView = card.findViewById<ListView>(R.id.overlay_list)
        val input = card.findViewById<EditText>(R.id.overlay_input)

        val adapter = OverlayAdapter()
        cardAdapter = adapter
        listView.adapter = adapter
        refreshOverlayRows()

        card.findViewById<View>(R.id.btn_overlay_collapse).setOnClickListener { collapseCard() }
        card.findViewById<View>(R.id.btn_overlay_refresh).setOnClickListener { triggerSync() }
        card.findViewById<View>(R.id.overlay_open_app).setOnClickListener {
            collapseCard()
            startActivity(Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
            })
        }

        input.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                val text = input.text?.toString()?.trim().orEmpty()
                if (text.isNotEmpty()) {
                    store.createLocal(text, parentId = expandedParentId)
                    input.setText("")
                    refreshOverlayRows()
                    TodoruWidgetProvider.notifyAllWidgets(this)
                    triggerSync()
                }
                true
            } else {
                false
            }
        }

        val params = WindowManager.LayoutParams(
            dp(280),
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.END or Gravity.TOP
            x = dp(6)
            y = (pillParams?.y ?: dp(140)).coerceAtMost(resources.displayMetrics.heightPixels / 3)
            softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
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
        wm.addView(card, params)
        triggerSync()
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
        cardAdapter = null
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
    }

    private fun triggerSync() {
        scope.launch {
            withContext(Dispatchers.IO) {
                TodoruApi.syncAll(this@FloatingEdgeService, store)
            }
            refreshOverlayRows()
            TodoruWidgetProvider.notifyAllWidgets(this@FloatingEdgeService)
        }
    }

    private data class OverlayRow(
        val item: TodoItem,
        val isSub: Boolean = false,
        val subDone: Int = 0,
        val subTotal: Int = 0,
        val expanded: Boolean = false
    )

    private fun refreshOverlayRows() {
        val all = store.listAllNonDeleted()
        val counts = HashMap<String, Pair<Int, Int>>()
        val activeKids = HashMap<String, MutableList<TodoItem>>()
        val topActive = mutableListOf<TodoItem>()
        for (t in all) {
            val pid = t.parentId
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
            rows.add(OverlayRow(p, isSub = false, subDone = c.first, subTotal = c.second, expanded = isExp))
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

    private inner class OverlayAdapter : BaseAdapter() {
        private var rows: List<OverlayRow> = emptyList()

        fun submit(next: List<OverlayRow>) {
            rows = next
            notifyDataSetChanged()
        }

        override fun getCount(): Int = rows.size
        override fun getItem(position: Int): Any = rows[position]
        override fun getItemId(position: Int): Long = rows[position].item.id.hashCode().toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            val view = convertView ?: LayoutInflater.from(this@FloatingEdgeService)
                .inflate(R.layout.widget_todo_item, parent, false)
            view.animate().cancel()
            view.translationX = 0f
            view.alpha = 1f

            val row = rows[position]
            val item = row.item
            view.setPadding(if (row.isSub) dp(18) else dp(2), 0, dp(4), 0)

            val prio = view.findViewById<View>(R.id.widget_item_prio)
            val check = view.findViewById<ImageView>(R.id.widget_item_check)
            val title = view.findViewById<TextView>(R.id.widget_item_title)
            val badge = view.findViewById<TextView>(R.id.widget_item_badge)

            prio.setBackgroundColor(
                when (item.priority) {
                    2 -> Color.parseColor("#FFF25F5C")
                    1 -> Color.parseColor("#FFF5A623")
                    else -> Color.TRANSPARENT
                }
            )
            check.setImageResource(R.drawable.ic_checkbox_unchecked)
            val preview = item.title.substringBefore('\n').let { first ->
                if (item.title.contains('\n')) "${first.trimEnd()} ···" else item.title
            }
            title.text = preview
            title.setTextColor(Color.parseColor("#FFE6E8EC"))

            if (!row.isSub && row.subTotal > 0) {
                badge.visibility = View.VISIBLE
                badge.text = "${row.subDone}/${row.subTotal} ${if (row.expanded) "▴" else "▾"}"
                badge.setTextColor(
                    Color.parseColor(
                        if (row.subDone >= row.subTotal) "#CC3FB950"
                        else if (row.expanded) "#DDE6E8EC"
                        else "#999AA3B2"
                    )
                )
                badge.setOnClickListener {
                    expandedParentId = if (expandedParentId == item.id) null else item.id
                    refreshOverlayRows()
                }
            } else {
                badge.visibility = View.GONE
                badge.setOnClickListener(null)
            }

            val commitArchive = {
                store.toggleDoneLocal(item.id)
                refreshOverlayRows()
                TodoruWidgetProvider.notifyAllWidgets(this@FloatingEdgeService)
                triggerSync()
            }

            prio.setOnClickListener {
                store.cyclePriorityLocal(item.id)
                refreshOverlayRows()
                TodoruWidgetProvider.notifyAllWidgets(this@FloatingEdgeService)
                triggerSync()
            }
            check.setOnClickListener { commitArchive() }

            // Swipe left/right to archive; tap parent with children to expand/collapse
            SwipeTodoTouchHelper.attach(
                view = view,
                thresholdPx = dp(68).toFloat(),
                onSwipeCommit = commitArchive,
                onTap = if (!row.isSub && row.subTotal > 0) {
                    {
                        expandedParentId = if (expandedParentId == item.id) null else item.id
                        refreshOverlayRows()
                    }
                } else {
                    null
                }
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
