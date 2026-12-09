package io.todoru.app

import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.widget.RemoteViews
import android.widget.RemoteViewsService

class TodoruWidgetService : RemoteViewsService() {
    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory =
        TodoruWidgetFactory(applicationContext)
}

private class TodoruWidgetFactory(private val context: Context) :
    RemoteViewsService.RemoteViewsFactory {

    private var items: List<TodoItem> = emptyList()

    override fun onCreate() {}

    override fun onDataSetChanged() {
        items = TodoruStore(context).listActive()
    }

    override fun onDestroy() {
        items = emptyList()
    }

    override fun getCount(): Int = items.size

    override fun getViewAt(position: Int): RemoteViews {
        val rv = RemoteViews(context.packageName, R.layout.widget_todo_item)
        if (position !in items.indices) return rv
        val item = items[position]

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

        val fill = Intent().apply {
            putExtra(TodoruWidgetProvider.EXTRA_TODO_ID, item.id)
        }
        // Only bind toggle to the checkbox circle so tapping text / scrolling never mis-archives
        rv.setOnClickFillInIntent(R.id.widget_item_check, fill)
        return rv
    }

    override fun getLoadingView(): RemoteViews? = null
    override fun getViewTypeCount(): Int = 1
    override fun getItemId(position: Int): Long = items.getOrNull(position)?.id.hashCode().toLong()
    override fun hasStableIds(): Boolean = true
}
