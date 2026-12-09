package io.todoru.app

import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.view.View
import android.widget.RemoteViews
import android.widget.RemoteViewsService

class TodoruWidgetService : RemoteViewsService() {
    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory =
        TodoruWidgetFactory(applicationContext)
}

private data class WidgetRowData(
    val item: TodoItem,
    val subDone: Int,
    val subTotal: Int
)

private class TodoruWidgetFactory(private val context: Context) :
    RemoteViewsService.RemoteViewsFactory {

    private var items: List<WidgetRowData> = emptyList()

    override fun onCreate() {}

    override fun onDataSetChanged() {
        val all = TodoruStore(context).listAllNonDeleted()
        val counts = HashMap<String, Pair<Int, Int>>()
        for (t in all) {
            val pid = t.parentId ?: continue
            val prev = counts[pid] ?: (0 to 0)
            counts[pid] = (prev.first + if (t.done) 1 else 0) to (prev.second + 1)
        }
        items = all
            .filter { it.parentId == null && !it.done }
            .map { t ->
                val c = counts[t.id] ?: (0 to 0)
                WidgetRowData(t, c.first, c.second)
            }
    }

    override fun onDestroy() {
        items = emptyList()
    }

    override fun getCount(): Int = items.size

    override fun getViewAt(position: Int): RemoteViews {
        val rv = RemoteViews(context.packageName, R.layout.widget_todo_item)
        if (position !in items.indices) return rv
        val row = items[position]
        val item = row.item

        val preview = item.title.substringBefore('\n').let { first ->
            if (item.title.contains('\n')) "${first.trimEnd()} ···" else item.title
        }
        rv.setTextViewText(R.id.widget_item_title, preview)
        rv.setImageViewResource(R.id.widget_item_check, R.drawable.ic_checkbox_unchecked)

        val prioColor = when (item.priority) {
            2 -> Color.parseColor("#FFF25F5C")
            1 -> Color.parseColor("#FFF5A623")
            else -> Color.TRANSPARENT
        }
        rv.setInt(R.id.widget_item_prio, "setBackgroundColor", prioColor)

        if (row.subTotal > 0) {
            rv.setViewVisibility(R.id.widget_item_badge, View.VISIBLE)
            rv.setTextViewText(R.id.widget_item_badge, "${row.subDone}/${row.subTotal}")
            rv.setTextColor(
                R.id.widget_item_badge,
                if (row.subDone >= row.subTotal) Color.parseColor("#CC3FB950") else Color.parseColor("#AA9AA3B2")
            )
        } else {
            rv.setViewVisibility(R.id.widget_item_badge, View.GONE)
        }

        val fill = Intent().apply {
            putExtra(TodoruWidgetProvider.EXTRA_TODO_ID, item.id)
        }
        // Only bind toggle to the checkbox circle so tapping text / scrolling never mis-archives
        rv.setOnClickFillInIntent(R.id.widget_item_check, fill)
        return rv
    }

    override fun getLoadingView(): RemoteViews? = null
    override fun getViewTypeCount(): Int = 1
    override fun getItemId(position: Int): Long = items.getOrNull(position)?.item?.id.hashCode().toLong()
    override fun hasStableIds(): Boolean = true
}
