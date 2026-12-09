package io.todoru.app

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.RemoteViews

class TodoruWidgetProvider : AppWidgetProvider() {

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        SyncWorker.ensurePeriodic(context)
        SyncWorker.enqueueNow(context)
        for (id in appWidgetIds) {
            updateWidget(context, appWidgetManager, id)
        }
        @Suppress("DEPRECATION")
        appWidgetManager.notifyAppWidgetViewDataChanged(appWidgetIds, R.id.widget_list)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_TOGGLE_TODO -> {
                val todoId = intent.getStringExtra(EXTRA_TODO_ID) ?: return
                val store = TodoruStore(context)
                store.toggleDoneLocal(todoId)
                notifyAllWidgets(context)
                FloatingEdgeService.notifyRefresh(context)
                SyncWorker.enqueueNow(context)
            }
            ACTION_REFRESH -> {
                SyncWorker.enqueueNow(context)
            }
        }
    }

    companion object {
        const val ACTION_TOGGLE_TODO = "io.todoru.app.ACTION_TOGGLE_TODO"
        const val ACTION_REFRESH = "io.todoru.app.ACTION_REFRESH"
        const val EXTRA_TODO_ID = "todo_id"

        fun notifyAllWidgets(context: Context) {
            val mgr = AppWidgetManager.getInstance(context)
            val ids = mgr.getAppWidgetIds(ComponentName(context, TodoruWidgetProvider::class.java))
            if (ids.isEmpty()) return
            for (id in ids) {
                updateWidget(context, mgr, id)
            }
            @Suppress("DEPRECATION")
            mgr.notifyAppWidgetViewDataChanged(ids, R.id.widget_list)
        }

        private fun updateWidget(context: Context, mgr: AppWidgetManager, widgetId: Int) {
            val views = RemoteViews(context.packageName, R.layout.widget_todoru)

            // Attach scrollable RemoteViewsService + clickable empty state
            val svcIntent = Intent(context, TodoruWidgetService::class.java).apply {
                putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widgetId)
                data = Uri.parse(toUri(Intent.URI_INTENT_SCHEME))
            }
            @Suppress("DEPRECATION")
            views.setRemoteAdapter(R.id.widget_list, svcIntent)
            views.setEmptyView(R.id.widget_list, R.id.widget_empty_tap)

            // Row click template -> toggle done immediately on home screen
            val toggleIntent = Intent(context, TodoruWidgetProvider::class.java).apply {
                action = ACTION_TOGGLE_TODO
            }
            val togglePi = PendingIntent.getBroadcast(
                context,
                1,
                toggleIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
            )
            views.setPendingIntentTemplate(R.id.widget_list, togglePi)

            // '+' button -> translucent single-line quick add dialog
            val addIntent = Intent(context, QuickAddActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val addPi = PendingIntent.getActivity(
                context,
                2,
                addIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            views.setOnClickPendingIntent(R.id.btn_widget_add, addPi)

            // Refresh icon -> immediate sync
            val refreshIntent = Intent(context, TodoruWidgetProvider::class.java).apply {
                action = ACTION_REFRESH
            }
            val refreshPi = PendingIntent.getBroadcast(
                context,
                3,
                refreshIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            views.setOnClickPendingIntent(R.id.btn_widget_refresh, refreshPi)

            // Tap root, top area, or empty center -> open MainActivity cleanly!
            val openIntent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val openPi = PendingIntent.getActivity(
                context,
                4,
                openIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            views.setOnClickPendingIntent(R.id.widget_root, openPi)
            views.setOnClickPendingIntent(R.id.widget_open_area, openPi)
            views.setOnClickPendingIntent(R.id.widget_empty_tap, openPi)

            mgr.updateAppWidget(widgetId, views)
        }
    }
}
