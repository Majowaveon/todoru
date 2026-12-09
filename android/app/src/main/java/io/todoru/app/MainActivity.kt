package io.todoru.app

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.Paint
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.EditText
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

class MainActivity : Activity() {

    private lateinit var store: TodoruStore
    private lateinit var adapter: TodoAdapter
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var showCompleted = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        store = TodoruStore(this)
        SyncWorker.ensurePeriodic(this)

        val listView = findViewById<ListView>(R.id.main_list)
        val input = findViewById<EditText>(R.id.main_input)
        val settingsPanel = findViewById<LinearLayout>(R.id.panel_settings)
        val uriInput = findViewById<EditText>(R.id.input_uri)
        val caInput = findViewById<EditText>(R.id.input_ca_pem)
        val toggleCompletedBtn = findViewById<View>(R.id.btn_toggle_completed)

        adapter = TodoAdapter()
        listView.adapter = adapter

        store.loadConfig()?.let { cfg ->
            uriInput.setText(cfg.uri())
            caInput.setText(cfg.caPem)
        } ?: run {
            settingsPanel.visibility = View.VISIBLE
        }

        findViewById<View>(R.id.btn_main_settings).setOnClickListener {
            settingsPanel.visibility =
                if (settingsPanel.visibility == View.VISIBLE) View.GONE else View.VISIBLE
        }

        findViewById<View>(R.id.btn_main_refresh).setOnClickListener {
            triggerSync()
        }

        findViewById<View>(R.id.btn_copy_uri).setOnClickListener {
            val uri = uriInput.text?.toString()?.trim().orEmpty()
            if (uri.isNotEmpty()) {
                val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("todoru", uri))
            }
        }

        findViewById<View>(R.id.btn_save_settings).setOnClickListener {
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
                    caPem = caInput.text?.toString().orEmpty()
                )
            )
            store.clearTodos()
            settingsPanel.visibility = View.GONE
            render()
            triggerSync()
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
                    triggerSync()
                }
                true
            } else {
                false
            }
        }

        render()
        triggerSync()
    }

    override fun onDestroy() {
        super.onDestroy()
        scope.cancel()
    }

    private fun triggerSync() {
        scope.launch {
            withContext(Dispatchers.IO) {
                TodoruApi.syncAll(store)
            }
            render()
            TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
        }
    }

    private fun render() {
        val active = store.listActive()
        val completed = store.listCompleted()
        val display = if (showCompleted) active + completed else active
        adapter.submit(display)

        findViewById<View>(R.id.main_offline_dot).visibility =
            if (store.isOffline()) View.VISIBLE else View.GONE
        findViewById<View>(R.id.btn_toggle_completed).visibility =
            if (completed.isNotEmpty()) View.VISIBLE else View.GONE
    }

    private inner class TodoAdapter : BaseAdapter() {
        private var rows: List<TodoItem> = emptyList()

        fun submit(next: List<TodoItem>) {
            rows = next
            notifyDataSetChanged()
        }

        override fun getCount(): Int = rows.size
        override fun getItem(position: Int): Any = rows[position]
        override fun getItemId(position: Int): Long = rows[position].id.hashCode().toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            val view = convertView ?: LayoutInflater.from(this@MainActivity)
                .inflate(R.layout.widget_todo_item, parent, false)
            val item = rows[position]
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
            title.text = item.title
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
                triggerSync()
            }
            view.setOnClickListener {
                store.toggleDoneLocal(item.id)
                render()
                TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
                triggerSync()
            }
            view.setOnLongClickListener {
                store.deleteLocal(item.id)
                render()
                TodoruWidgetProvider.notifyAllWidgets(this@MainActivity)
                triggerSync()
                true
            }
            return view
        }
    }
}
