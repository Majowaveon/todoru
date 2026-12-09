package io.todoru.app

import android.app.Activity
import android.appwidget.AppWidgetManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Paint
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.CheckBox
import android.widget.EditText
import android.widget.ImageView
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class MainActivity : Activity() {

    private sealed class ListRow {
        data class Todo(val item: TodoItem) : ListRow()
        data class DateHeader(val label: String) : ListRow()
    }

    private lateinit var store: TodoruStore
    private lateinit var adapter: TodoAdapter
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var showCompleted = false
    private val dateFmt = SimpleDateFormat("MM-dd", Locale.getDefault())

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        store = TodoruStore(this)
        SyncWorker.ensurePeriodic(this)

        val listView = findViewById<ListView>(R.id.main_list)
        val input = findViewById<EditText>(R.id.main_input)
        val settingsPanel = findViewById<View>(R.id.panel_settings)
        val uriInput = findViewById<EditText>(R.id.input_uri)
        val clearOnImportChk = findViewById<CheckBox>(R.id.chk_clear_on_import)
        val toggleCompletedBtn = findViewById<TextView>(R.id.btn_toggle_completed)
        val copyBtn = findViewById<TextView>(R.id.btn_copy_uri)
        val saveBtn = findViewById<TextView>(R.id.btn_save_settings)
        val pinWidgetBtn = findViewById<TextView>(R.id.btn_pin_widget)
        val overlayBtn = findViewById<TextView>(R.id.btn_toggle_overlay)

        val pkgVer = try {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "dev"
        } catch (_: Exception) {
            "dev"
        }
        findViewById<TextView>(R.id.txt_version).text = "todoru $pkgVer"

        adapter = TodoAdapter()
        listView.adapter = adapter

        store.loadConfig()?.let { cfg ->
            uriInput.setText(cfg.uri())
        } ?: run {
            if (TodoruApi.defaultServerUrl(this).isEmpty()) {
                settingsPanel.visibility = View.VISIBLE
            }
        }

        findViewById<View>(R.id.btn_main_settings).setOnClickListener {
            settingsPanel.visibility =
                if (settingsPanel.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            updateSyncBanner()
            updateOverlayButton()
        }

        findViewById<View>(R.id.btn_main_refresh).setOnClickListener {
            triggerSync()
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
            triggerSync()
        }

        pinWidgetBtn.setOnClickListener {
            val mgr = AppWidgetManager.getInstance(this)
            val provider = ComponentName(this, TodoruWidgetProvider::class.java)
            if (mgr.isRequestPinAppWidgetSupported) {
                mgr.requestPinAppWidget(provider, null, null)
            } else {
                Toast.makeText(this, "请在桌面长按空白处添加 todoru 小组件", Toast.LENGTH_SHORT).show()
            }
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

        input.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                val text = input.text?.toString()?.trim().orEmpty()
                if (text.isNotEmpty()) {
                    store.createLocal(text)
                    input.setText("")
                    render()
                    TodoruWidgetProvider.notifyAllWidgets(this)
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
                true
            } else {
                false
            }
        }

        render()
        updateSyncBanner()
        updateOverlayButton()
        triggerSync()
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

    override fun onDestroy() {
        super.onDestroy()
        scope.cancel()
    }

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

    private fun triggerSync() {
        scope.launch {
            withContext(Dispatchers.IO) {
                TodoruApi.syncAll(this@MainActivity, store)
            }
            store.loadConfig()?.let { cfg ->
                val uriInput = findViewById<EditText>(R.id.input_uri)
                if (uriInput.text.isNullOrBlank()) {
                    uriInput.setText(cfg.uri())
                }
            }
            updateSyncBanner()
            render()
            TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
            FloatingEdgeService.notifyRefresh(this@MainActivity)
        }
    }

    private fun render() {
        val active = store.listActive()
        val completed = store.listCompleted()
        val rows = mutableListOf<ListRow>()
        for (a in active) rows.add(ListRow.Todo(a))
        if (showCompleted) {
            var lastDate = ""
            for (c in completed) {
                val d = dateFmt.format(Date(c.completedAt ?: c.updatedAt))
                if (d != lastDate) {
                    rows.add(ListRow.DateHeader(d))
                    lastDate = d
                }
                rows.add(ListRow.Todo(c))
            }
        }
        adapter.submit(rows)

        val toggleBtn = findViewById<TextView>(R.id.btn_toggle_completed)
        toggleBtn.visibility = if (completed.isNotEmpty()) View.VISIBLE else View.GONE
        toggleBtn.text = if (showCompleted) "▴" else "▾"
    }

    private inner class TodoAdapter : BaseAdapter() {
        private var rows: List<ListRow> = emptyList()

        fun submit(next: List<ListRow>) {
            rows = next
            notifyDataSetChanged()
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
                    val item = row.item
                    val prio = view.findViewById<View>(R.id.widget_item_prio)
                    val check = view.findViewById<ImageView>(R.id.widget_item_check)
                    val title = view.findViewById<TextView>(R.id.widget_item_title)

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
                    val preview = item.title.substringBefore('\n').let { first ->
                        if (item.title.contains('\n')) "${first.trimEnd()} ···" else item.title
                    }
                    title.text = preview
                    if (item.done) {
                        title.setTextColor(Color.parseColor("#55E6E8EC"))
                        title.paintFlags = title.paintFlags or Paint.STRIKE_THRU_TEXT_FLAG
                    } else {
                        title.setTextColor(Color.parseColor("#FFE6E8EC"))
                        title.paintFlags = title.paintFlags and Paint.STRIKE_THRU_TEXT_FLAG.inv()
                    }

                    prio.setOnClickListener {
                        store.cyclePriorityLocal(item.id)
                        render()
                        TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
                        FloatingEdgeService.notifyRefresh(this@MainActivity)
                        triggerSync()
                    }
                    view.setOnClickListener {
                        store.toggleDoneLocal(item.id)
                        render()
                        TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
                        FloatingEdgeService.notifyRefresh(this@MainActivity)
                        triggerSync()
                    }
                    view.setOnLongClickListener {
                        store.deleteLocal(item.id)
                        render()
                        TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
                        FloatingEdgeService.notifyRefresh(this@MainActivity)
                        triggerSync()
                        true
                    }
                    return view
                }
            }
        }
    }
}
