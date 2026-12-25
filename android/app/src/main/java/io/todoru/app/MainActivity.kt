package io.todoru.app

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.Editable
import android.text.TextWatcher
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsetsController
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

        data class DateHeader(val label: String, val isDeleted: Boolean = false) : ListRow()
    }

    private lateinit var store: TodoruStore
    private lateinit var adapter: TodoAdapter
    private lateinit var popupLayer: FrameLayout
    private lateinit var tabController: TodoruUiHelper.TabStripController
    private lateinit var dragController: TodoruUiHelper.TodoDragController
    private lateinit var theme: TodoruThemeTokens.ResolvedTheme

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var showCompleted = false
    private var settingsOpen = false
    private var clearOnImport = true
    private var uriError = false
    private var savedFlash = false
    private var copiedFlash = false
    private var expandedParentId: String? = null
    private var expandedDeletedParentId: String? = null
    private var activePageId: String = ""
    private val dateFmt = SimpleDateFormat("MM-dd", Locale.getDefault())

    private var pkgVer: String = "dev"
    private var pendingUpdateInfo: ReleaseUpdate? = null
    private var readyApkFile: File? = null
    private var readyApkVersion: String? = null
    private var updateBusy = false
    private var updateBtnLabel = "检查更新"
    private var updateBtnHighlight = false
    private var updateTopBadgeVisible = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        store = TodoruStore(this)
        theme = store.resolveTheme(applyOverlayOpacity = false)
        SyncWorker.ensurePeriodic(this)

        val listView = findViewById<ListView>(R.id.main_list)
        val listFrame = findViewById<FrameLayout>(R.id.main_list_frame)
        val tabsContainer = findViewById<LinearLayout>(R.id.main_tabs_container)
        val addPageBtn = findViewById<ImageView>(R.id.btn_main_add_page)
        popupLayer = findViewById(R.id.main_popup_layer)
        val input = findViewById<EditText>(R.id.main_input)
        val submitBtn = findViewById<ImageView>(R.id.btn_main_submit)
        val uriInput = findViewById<EditText>(R.id.input_uri)
        val updateProxyInput = findViewById<EditText>(R.id.input_update_proxy)
        val updateActionBtn = findViewById<TextView>(R.id.btn_update_action)
        val mainUpdateBtn = findViewById<ImageView>(R.id.btn_main_update)
        val toggleCompletedBtn = findViewById<View>(R.id.btn_toggle_completed)
        val copyBtn = findViewById<TextView>(R.id.btn_copy_uri)
        val saveBtn = findViewById<TextView>(R.id.btn_save_settings)

        pkgVer = try {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "dev"
        } catch (_: Exception) {
            "dev"
        }
        findViewById<TextView>(R.id.txt_version).text = "版本号：$pkgVer"

        adapter = TodoAdapter()
        listView.adapter = adapter

        activePageId = store.activePageId()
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
                    render()
                    FloatingEdgeService.notifyRefresh(this)
                    triggerSync()
                }
            }
        }

        tabController = TodoruUiHelper.TabStripController(
            ctx = this,
            tabContainer = tabsContainer,
            getTheme = { theme },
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
                            theme = theme,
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
            getTheme = { theme },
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
                settingsOpen = true
            }
        }

        // Theme & Settings controls
        findViewById<View>(R.id.btn_mode_dark).setOnClickListener {
            if (!store.isDarkTheme()) {
                store.setDarkTheme(true)
                refreshThemeAndNotify()
            }
        }
        findViewById<View>(R.id.btn_mode_light).setOnClickListener {
            if (store.isDarkTheme()) {
                store.setDarkTheme(false)
                refreshThemeAndNotify()
            }
        }
        findViewById<View>(R.id.swatch_yellow).setOnClickListener {
            if (store.accentId() != 0) {
                store.setAccentId(0)
                refreshThemeAndNotify()
            }
        }
        findViewById<View>(R.id.swatch_magenta).setOnClickListener {
            if (store.accentId() != 1) {
                store.setAccentId(1)
                refreshThemeAndNotify()
            }
        }

        val opacityBar = findViewById<EndfieldUi.SteppedOpacityBarView>(R.id.bar_overlay_opacity)
        opacityBar.onStepChanged = { step ->
            store.setOverlayOpacityPct(step)
            updateOpacityControls()
            FloatingEdgeService.notifyRefresh(this)
        }
        findViewById<View>(R.id.btn_op_minus).setOnClickListener {
            store.setOverlayOpacityPct((store.overlayOpacityPct() - 10).coerceAtLeast(0))
            updateOpacityControls()
            FloatingEdgeService.notifyRefresh(this)
        }
        findViewById<View>(R.id.btn_op_plus).setOnClickListener {
            store.setOverlayOpacityPct((store.overlayOpacityPct() + 10).coerceAtMost(100))
            updateOpacityControls()
            FloatingEdgeService.notifyRefresh(this)
        }

        findViewById<View>(R.id.row_toggle_decor).setOnClickListener {
            store.setShowDecor(!store.showDecor())
            refreshThemeAndNotify()
        }

        findViewById<View>(R.id.row_toggle_overlay).setOnClickListener {
            if (store.isOverlayEnabled()) {
                store.setOverlayEnabled(false)
                FloatingEdgeService.stop(this)
                updateOverlayToggle()
            } else {
                if (Settings.canDrawOverlays(this)) {
                    store.setOverlayEnabled(true)
                    FloatingEdgeService.start(this)
                    updateOverlayToggle()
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

        findViewById<View>(R.id.row_clear_on_import).setOnClickListener {
            clearOnImport = !clearOnImport
            updateClearOnImportCheckbox()
        }

        findViewById<View>(R.id.row_toggle_autoupdate).setOnClickListener {
            val next = !store.isAutoUpdateEnabled()
            store.setAutoUpdateEnabled(next)
            updateAutoUpdateToggle()
            if (next && pendingUpdateInfo != null && readyApkFile == null && !updateBusy) {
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
            settingsOpen = !settingsOpen
            applySettingsVisibility()
            updateSyncBanner()
            updateOverlayToggle()
        }

        findViewById<View>(R.id.btn_main_refresh).setOnClickListener {
            triggerSync(forceFull = true)
        }
        findViewById<View>(R.id.btn_settings_retry).setOnClickListener {
            triggerSync(forceFull = true)
        }

        copyBtn.setOnClickListener {
            val uri = uriInput.text?.toString()?.trim().orEmpty()
            if (uri.isNotEmpty()) {
                val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("todoru", uri))
                copiedFlash = true
                styleSettingsActionButtons()
                copyBtn.postDelayed({
                    copiedFlash = false
                    styleSettingsActionButtons()
                }, 1500)
            }
        }

        saveBtn.setOnClickListener {
            val parsed = TodoruStore.parseConnectionUri(uriInput.text?.toString().orEmpty())
            if (parsed == null) {
                uriError = true
                styleUriInput()
                return@setOnClickListener
            }
            uriError = false
            store.saveConfig(
                ConnectionConfig(
                    serverUrl = parsed.first,
                    token = parsed.second,
                    caPem = ""
                )
            )
            if (clearOnImport) {
                store.clearTodos()
            } else {
                store.requeueLocalForMerge()
            }
            savedFlash = true
            styleUriInput()
            styleSettingsActionButtons()
            saveBtn.postDelayed({
                savedFlash = false
                styleUriInput()
                styleSettingsActionButtons()
            }, 1300)
            render()
            triggerSync(forceFull = true)
        }

        toggleCompletedBtn.setOnClickListener {
            showCompleted = !showCompleted
            render()
        }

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

        applyTheme()
        applySettingsVisibility()
        render()
        updateSyncBanner()
        updateOverlayToggle()
        updateAutoUpdateToggle()
        updateOpacityControls()
        triggerSync(forceFull = true)
        startUpdateCheck(manual = false, forceDownload = false)
    }

    override fun onResume() {
        super.onResume()
        if (store.isOverlayEnabled()) {
            if (Settings.canDrawOverlays(this)) {
                FloatingEdgeService.start(this)
            } else {
                store.setOverlayEnabled(false)
            }
        }
        theme = store.resolveTheme(applyOverlayOpacity = false)
        applyTheme()
        updateOverlayToggle()
        render()
    }

    override fun onBackPressed() {
        if (popupLayer.visibility == View.VISIBLE) {
            TodoruUiHelper.dismissPopup(popupLayer)
            return
        }
        if (settingsOpen) {
            settingsOpen = false
            applySettingsVisibility()
            return
        }
        super.onBackPressed()
    }

    override fun onDestroy() {
        super.onDestroy()
        scope.cancel()
    }

    private fun dp(v: Int): Float = v * resources.displayMetrics.density
    private fun dpF(v: Float): Float = v * resources.displayMetrics.density

    private fun refreshThemeAndNotify() {
        theme = store.resolveTheme(applyOverlayOpacity = false)
        applyTheme()
        render()
        FloatingEdgeService.notifyRefresh(this)
    }

    private fun applySettingsVisibility() {
        findViewById<View>(R.id.panel_settings).visibility = if (settingsOpen) View.VISIBLE else View.GONE
        findViewById<View>(R.id.main_content_group).visibility = if (settingsOpen) View.GONE else View.VISIBLE
        findViewById<ImageView>(R.id.btn_main_settings).setColorFilter(
            if (settingsOpen) theme.accentInk else theme.textMuted,
            PorterDuff.Mode.SRC_IN
        )
    }

    private fun applySystemBars() {
        @Suppress("DEPRECATION")
        run {
            window.statusBarColor = theme.bg
            window.navigationBarColor = theme.bg
        }
        if (Build.VERSION.SDK_INT >= 30) {
            val mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (theme.isDark) 0 else mask, mask)
        } else {
            @Suppress("DEPRECATION")
            var flags = window.decorView.systemUiVisibility
            @Suppress("DEPRECATION")
            val lightFlag = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
            flags = if (theme.isDark) (flags and lightFlag.inv()) else (flags or lightFlag)
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = flags
        }
    }

    private fun applyTheme() {
        val t = theme
        applySystemBars()

        findViewById<View>(R.id.main_root).setBackgroundColor(t.bg)
        findViewById<EndfieldUi.DecorLayerView>(R.id.main_decor_layer)
            .applyTheme(t, includeDots = true, includeCorners = false)
        findViewById<EndfieldUi.DecorLayerView>(R.id.main_corners_layer)
            .applyTheme(t, includeDots = false, includeCorners = true)

        // Top utility bar
        findViewById<View>(R.id.main_top_rail).setBackgroundColor(t.borderStrong)
        findViewById<ImageView>(R.id.btn_main_update).setColorFilter(t.cyan, PorterDuff.Mode.SRC_IN)
        findViewById<ImageView>(R.id.btn_main_refresh).setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)
        findViewById<ImageView>(R.id.btn_main_settings).setColorFilter(
            if (settingsOpen) t.accentInk else t.textMuted,
            PorterDuff.Mode.SRC_IN
        )

        // Tab bar & fold bar
        findViewById<ImageView>(R.id.btn_main_add_page).setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)
        findViewById<View>(R.id.main_tab_divider).setBackgroundColor(t.border)
        findViewById<View>(R.id.fold_line_left).setBackgroundColor(t.border)
        findViewById<View>(R.id.fold_line_right).setBackgroundColor(t.border)
        findViewById<ImageView>(R.id.img_toggle_completed).setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)

        // Bottom Quick-Add Bar (exact desktop viewfinder box + ">_" prompt)
        findViewById<View>(R.id.main_quick_bar).setBackgroundColor(t.surface1)
        findViewById<View>(R.id.main_quick_divider).setBackgroundColor(t.border)
        findViewById<View>(R.id.main_quick_frame).background = EndfieldUi.ViewfinderFrameDrawable(
            fillColor = t.inputBg,
            borderColor = t.accentBorder,
            borderWidthPx = dpF(1f),
            cornerColor = t.accentBorder,
            armPx = dpF(5f),
            cornerThickPx = dpF(2f)
        )
        findViewById<TextView>(R.id.txt_main_prompt).setTextColor(t.accentInk)
        findViewById<EditText>(R.id.main_input).setTextColor(t.text)
        findViewById<ImageView>(R.id.btn_main_submit).apply {
            background = EndfieldUi.FlatBoxDrawable(fillColor = t.accent)
            setColorFilter(t.onAccent, PorterDuff.Mode.SRC_IN)
        }

        // Settings panel styling
        val modeDark = findViewById<TextView>(R.id.btn_mode_dark)
        val modeLight = findViewById<TextView>(R.id.btn_mode_light)
        modeDark.apply {
            background = EndfieldUi.FlatBoxDrawable(
                fillColor = if (t.isDark) t.accent else Color.TRANSPARENT,
                strokeColor = if (t.isDark) t.accentBorder else t.border,
                strokeWidthPx = dpF(1f)
            )
            setTextColor(if (t.isDark) t.onAccent else t.textMuted)
            setTypeface(null, if (t.isDark) Typeface.BOLD else Typeface.NORMAL)
        }
        modeLight.apply {
            background = EndfieldUi.FlatBoxDrawable(
                fillColor = if (!t.isDark) t.accent else Color.TRANSPARENT,
                strokeColor = if (!t.isDark) t.accentBorder else t.border,
                strokeWidthPx = dpF(1f)
            )
            setTextColor(if (!t.isDark) t.onAccent else t.textMuted)
            setTypeface(null, if (!t.isDark) Typeface.BOLD else Typeface.NORMAL)
        }

        val yellowSwatch = findViewById<EndfieldUi.ChamferSwatchView>(R.id.swatch_yellow)
        val magentaSwatch = findViewById<EndfieldUi.ChamferSwatchView>(R.id.swatch_magenta)
        yellowSwatch.configure(TodoruThemeTokens.ACCENTS[0].fill, t.text, t.accentId == 0)
        if (TodoruThemeTokens.ACCENTS.size > 1) {
            magentaSwatch.configure(TodoruThemeTokens.ACCENTS[1].fill, t.text, t.accentId == 1)
        }

        findViewById<TextView>(R.id.txt_opacity_label).setTextColor(t.textMuted)
        findViewById<TextView>(R.id.txt_opacity_val).setTextColor(t.text)
        for (btnId in intArrayOf(R.id.btn_op_minus, R.id.btn_op_plus)) {
            findViewById<TextView>(btnId).apply {
                background = EndfieldUi.FlatBoxDrawable(Color.TRANSPARENT, t.borderStrong, dpF(1f))
                setTextColor(t.text)
            }
        }
        findViewById<EndfieldUi.SteppedOpacityBarView>(R.id.bar_overlay_opacity).applyTheme(t)

        findViewById<TextView>(R.id.txt_decor_label).setTextColor(t.text)
        findViewById<EndfieldUi.MechToggleView>(R.id.toggle_decor).apply {
            isChecked = t.showDecor
            applyTheme(t)
        }

        findViewById<TextView>(R.id.txt_overlay_label).setTextColor(t.text)
        findViewById<EndfieldUi.MechToggleView>(R.id.toggle_overlay).applyTheme(t)

        findViewById<View>(R.id.div_settings_1).setBackgroundColor(t.border)
        findViewById<View>(R.id.div_settings_2).setBackgroundColor(t.border)
        findViewById<View>(R.id.div_settings_3).setBackgroundColor(t.border)

        findViewById<TextView>(R.id.txt_token_label).setTextColor(t.textMuted)
        findViewById<TextView>(R.id.txt_clear_label).setTextColor(t.textMuted)
        findViewById<TextView>(R.id.txt_autoupdate_label).setTextColor(t.text)
        findViewById<EndfieldUi.MechToggleView>(R.id.toggle_auto_update).applyTheme(t)
        findViewById<TextView>(R.id.txt_proxy_label).setTextColor(t.textMuted)
        findViewById<EditText>(R.id.input_update_proxy).apply {
            background = EndfieldUi.FlatBoxDrawable(t.inputBg, t.border, dpF(1f))
            setTextColor(t.text)
            setHintTextColor(t.textDim)
        }
        findViewById<TextView>(R.id.txt_version).setTextColor(t.textDim)

        styleUriInput()
        updateClearOnImportCheckbox()
        styleSettingsActionButtons()
        updateSyncBanner()
        applyUpdateButtonStyle()
        tabController.restyle()
    }

    private fun styleUriInput() {
        val t = theme
        val border = when {
            uriError -> TodoruThemeTokens.PRIO_URGENT
            savedFlash -> t.cyan
            else -> t.border
        }
        findViewById<EditText>(R.id.input_uri).apply {
            background = EndfieldUi.FlatBoxDrawable(t.inputBg, border, dpF(1f))
            setTextColor(t.text)
            setHintTextColor(t.textDim)
        }
    }

    private fun updateClearOnImportCheckbox() {
        val t = theme
        findViewById<ImageView>(R.id.img_clear_chk).setImageDrawable(
            EndfieldUi.ChamferCheckboxDrawable(
                checked = clearOnImport,
                strokeColor = if (clearOnImport) t.cyan else t.borderStrong,
                fillColor = t.cyan,
                checkColor = 0xFF141517.toInt(),
                strokeWidthPx = dpF(1.3f)
            )
        )
    }

    private fun styleSettingsActionButtons() {
        val t = theme
        findViewById<TextView>(R.id.btn_copy_uri).apply {
            text = if (copiedFlash) "已复制 ✓" else "导出 Token"
            setTextColor(if (copiedFlash) t.cyan else t.text)
            background = EndfieldUi.FlatBoxDrawable(
                fillColor = if (copiedFlash) t.cyanSoft else Color.TRANSPARENT,
                strokeColor = if (copiedFlash) t.cyanBorder else t.borderStrong,
                strokeWidthPx = dpF(1f)
            )
        }
        findViewById<TextView>(R.id.btn_save_settings).apply {
            text = if (savedFlash) "已保存 ✓" else "导入并连接"
            setTextColor(if (savedFlash) t.cyan else t.text)
            background = EndfieldUi.ChamferBoxDrawable(
                fillColor = if (savedFlash) t.cyanSoft else t.surface1,
                strokeColor = if (savedFlash) t.cyanBorder else t.borderStrong,
                strokeWidthPx = dpF(1f),
                chamferPx = dpF(6f)
            )
        }
    }

    private fun updateOpacityControls() {
        val pct = store.overlayOpacityPct()
        findViewById<EndfieldUi.SteppedOpacityBarView>(R.id.bar_overlay_opacity).opacityPct = pct
        findViewById<TextView>(R.id.txt_opacity_val).text = when {
            pct >= 100 -> "1.0"
            pct <= 0 -> "0.0"
            else -> "0.${pct / 10}"
        }
    }

    private fun updateOverlayToggle() {
        val on = store.isOverlayEnabled() && Settings.canDrawOverlays(this)
        findViewById<EndfieldUi.MechToggleView>(R.id.toggle_overlay).isChecked = on
    }

    private fun updateAutoUpdateToggle() {
        findViewById<EndfieldUi.MechToggleView>(R.id.toggle_auto_update).isChecked = store.isAutoUpdateEnabled()
    }

    private fun updateSyncBanner() {
        val t = theme
        val banner = findViewById<View>(R.id.banner_sync_status)
        val signalBar = findViewById<View>(R.id.bar_sync_signal)
        val txt = findViewById<TextView>(R.id.txt_sync_status)
        val retryBtn = findViewById<TextView>(R.id.btn_settings_retry)

        banner.setBackgroundColor(t.surface1)
        txt.setTextColor(t.text)
        retryBtn.background = EndfieldUi.FlatBoxDrawable(Color.TRANSPARENT, t.borderStrong, dpF(1f))
        retryBtn.setTextColor(t.textMuted)

        if (store.isSynced()) {
            signalBar.setBackgroundColor(t.cyan)
            txt.text = "已同步"
            retryBtn.text = "刷新"
        } else {
            signalBar.setBackgroundColor(TodoruThemeTokens.PRIO_URGENT)
            val reason = store.syncReason().ifBlank { "连接失败" }
            txt.text = "未同步 · $reason"
            retryBtn.text = "重试"
        }
    }

    private fun setUpdateUi(label: String, highlight: Boolean, showTopBadge: Boolean) {
        updateBtnLabel = label
        updateBtnHighlight = highlight
        updateTopBadgeVisible = showTopBadge
        applyUpdateButtonStyle()
    }

    private fun applyUpdateButtonStyle() {
        val t = theme
        val btn = findViewById<TextView>(R.id.btn_update_action)
        val topBadge = findViewById<ImageView>(R.id.btn_main_update)
        btn.text = updateBtnLabel
        if (updateBtnHighlight) {
            btn.background = EndfieldUi.ChamferBoxDrawable(t.accent, t.accentBorder, dpF(1f), dpF(5f))
            btn.setTextColor(t.onAccent)
            btn.setTypeface(null, Typeface.BOLD)
        } else {
            btn.background = EndfieldUi.ChamferBoxDrawable(t.surface1, t.borderStrong, dpF(1f), dpF(5f))
            btn.setTextColor(t.text)
            btn.setTypeface(null, Typeface.NORMAL)
        }
        topBadge.visibility = if (updateTopBadgeVisible) View.VISIBLE else View.GONE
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
        TodoruUiHelper.showTextInputOverlay(
            ctx = this,
            popupLayer = popupLayer,
            theme = theme,
            titleText = "编辑待办",
            hintText = "待办内容",
            initialText = item.title,
            multiline = true,
            confirmLabel = "保存"
        ) { updated ->
            if (updated != item.title) {
                store.updateTitleLocal(item.id, updated)
                render()
                FloatingEdgeService.notifyRefresh(this)
                triggerSync()
            }
        }
    }

    private fun showAddSubDialog(parentId: String) {
        TodoruUiHelper.showTextInputOverlay(
            ctx = this,
            popupLayer = popupLayer,
            theme = theme,
            titleText = "添加子待办",
            hintText = "输入子待办内容",
            multiline = true,
            confirmLabel = "添加"
        ) { text ->
            store.createLocal(text, parentId = parentId)
            expandedParentId = parentId
            render()
            FloatingEdgeService.notifyRefresh(this)
            triggerSync()
        }
    }

    private fun showUnifiedRowMenu(row: ListRow.Todo) {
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
                    rows.add(ListRow.DateHeader(d, isDeleted = false))
                    lastDate = d
                }
                val pLabel = c.parentId?.let { parentTitles[it] }
                rows.add(ListRow.Todo(item = c, parentLabel = pLabel))
            }
            var lastDelDate = ""
            for (d in deletedTopItems) {
                val ds = dateFmt.format(Date(d.updatedAt))
                if (ds != lastDelDate) {
                    rows.add(ListRow.DateHeader("已删除 · $ds", isDeleted = true))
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

        val toggleBtn = findViewById<View>(R.id.btn_toggle_completed)
        toggleBtn.visibility = if (completed.isNotEmpty() || deletedTopItems.isNotEmpty()) View.VISIBLE else View.GONE
        findViewById<ImageView>(R.id.img_toggle_completed).apply {
            setImageResource(if (showCompleted) R.drawable.ic_ef_chevron_up else R.drawable.ic_ef_chevron_down)
            setColorFilter(theme.textMuted, PorterDuff.Mode.SRC_IN)
        }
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
            val t = theme
            when (val row = rows[position]) {
                is ListRow.DateHeader -> {
                    val container = (convertView as? LinearLayout) ?: LinearLayout(this@MainActivity).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                        setPadding(dp(8).toInt(), dp(8).toInt(), dp(6).toInt(), dp(3).toInt())
                        addView(TextView(this@MainActivity).apply {
                            tag = "label"
                            textSize = 10.5f
                            typeface = Typeface.MONOSPACE
                        })
                        addView(View(this@MainActivity).apply {
                            tag = "rule"
                        }, LinearLayout.LayoutParams(0, dp(1).toInt(), 1f).apply {
                            marginStart = dp(8).toInt()
                        })
                    }
                    val tv = container.findViewWithTag<TextView>("label")
                    val rule = container.findViewWithTag<View>("rule")
                    tv.text = row.label
                    tv.setTextColor(if (row.isDeleted) TodoruThemeTokens.PRIO_URGENT else t.textDim)
                    rule.setBackgroundColor(t.borderSubtle)
                    return container
                }

                is ListRow.Todo -> {
                    val view = convertView ?: LayoutInflater.from(this@MainActivity)
                        .inflate(R.layout.widget_todo_item, parent, false)
                    view.animate().cancel()
                    view.translationX = 0f
                    view.alpha = 1f

                    val guide = view.findViewById<View>(R.id.widget_item_guide)
                    val rowInner = view.findViewById<LinearLayout>(R.id.widget_item_row)
                    val leftPad = if (row.isSub) dp(22).toInt() else dp(2).toInt()
                    val vPad = dp(2).toInt()
                    rowInner.setPadding(leftPad, vPad, dp(4).toInt(), vPad)
                    guide.visibility = if (row.isSub) View.VISIBLE else View.GONE
                    guide.setBackgroundColor(t.guideLine)

                    val item = row.item
                    val prio = view.findViewById<View>(R.id.widget_item_prio)
                    val check = view.findViewById<ImageView>(R.id.widget_item_check)
                    val title = view.findViewById<TextView>(R.id.widget_item_title)
                    val badge = view.findViewById<TextView>(R.id.widget_item_badge)
                    val addSubBtn = view.findViewById<ImageView>(R.id.widget_item_add_sub)
                    val pinBtn = view.findViewById<ImageView>(R.id.widget_item_pin)

                    if (row.isDeleted) {
                        prio.setBackgroundColor(Color.TRANSPARENT)
                        check.clearColorFilter()
                        check.background = null
                        check.setImageResource(R.drawable.ic_ef_restore)
                        check.setColorFilter(t.textMuted, PorterDuff.Mode.SRC_IN)
                        check.alpha = 0.85f
                        title.text = if (row.parentLabel != null) "${row.parentLabel} / ${item.title}" else item.title
                        title.setTextColor(t.textDeleted)
                        title.paintFlags = title.paintFlags or Paint.STRIKE_THRU_TEXT_FLAG

                        val hasDeletedSubs = !row.isSub && row.subTotal > 0
                        badge.visibility = View.VISIBLE
                        badge.text = if (hasDeletedSubs) "${row.subDone}/${row.subTotal}" else "恢复"
                        badge.setTextColor(if (hasDeletedSubs) t.textDim else t.cyan)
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
                    check.clearColorFilter()
                    badge.setOnClickListener(null)
                    prio.setBackgroundColor(
                        when (item.priority) {
                            2 -> TodoruThemeTokens.PRIO_URGENT
                            1 -> TodoruThemeTokens.PRIO_HIGH
                            else -> Color.TRANSPARENT
                        }
                    )

                    val allSubDone = !row.isSub && row.subTotal > 0 && row.subDone >= row.subTotal
                    check.setImageDrawable(
                        EndfieldUi.ChamferCheckboxDrawable(
                            checked = item.done,
                            strokeColor = when {
                                item.done -> t.borderStrong
                                allSubDone -> t.cyan
                                else -> t.borderStrong
                            },
                            fillColor = if (item.done) t.borderStrong else Color.TRANSPARENT,
                            checkColor = 0xFF141517.toInt(),
                            strokeWidthPx = dpF(1.3f)
                        )
                    )

                    title.text = if (row.parentLabel != null) "${row.parentLabel} / ${item.title}" else item.title
                    if (item.done) {
                        title.setTextColor(t.textDone)
                        title.paintFlags = title.paintFlags or Paint.STRIKE_THRU_TEXT_FLAG
                    } else {
                        title.setTextColor(t.text)
                        title.paintFlags = title.paintFlags and Paint.STRIKE_THRU_TEXT_FLAG.inv()
                    }

                    if (!row.isSub && !item.done && row.subTotal > 0) {
                        badge.visibility = View.VISIBLE
                        badge.text = "${row.subDone}/${row.subTotal}"
                        badge.setTextColor(if (allSubDone) t.cyan else t.textDim)
                    } else {
                        badge.visibility = View.GONE
                    }

                    if (!item.done) {
                        addSubBtn.visibility = View.VISIBLE
                        addSubBtn.setColorFilter(t.textDim, PorterDuff.Mode.SRC_IN)
                        val targetParentId = if (row.isSub) (item.parentId ?: item.id) else item.id
                        addSubBtn.setOnClickListener {
                            showAddSubDialog(targetParentId)
                        }
                    } else {
                        addSubBtn.visibility = View.GONE
                        addSubBtn.setOnClickListener(null)
                    }

                    if (!row.isSub && !item.done && row.subTotal > 0) {
                        pinBtn.visibility = View.VISIBLE
                        pinBtn.setImageResource(if (row.pinExpanded) R.drawable.ic_pin_on else R.drawable.ic_pin_off)
                        pinBtn.setColorFilter(
                            if (row.pinExpanded) t.accentInk else t.textMuted,
                            PorterDuff.Mode.SRC_IN
                        )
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
