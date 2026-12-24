#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dock;
mod platform;
mod store;
mod sync;
mod updater;

use crate::dock::{
    DEFAULT_W, DockEdge, INNER_HOVER_OPEN_MS, LEAVE_CLOSE_MS, MAX_W, MIN_H, MIN_W,
    OUTER_HOVER_OPEN_MS, compute_drag_snap, compute_drag_slot, compute_tucked_window_rect,
    docked_monitor, is_cursor_in_expanded_keep_zone, is_cursor_in_tucked_trigger,
    is_inner_dock_edge,
};
use crate::platform::{
    acquire_single_instance, apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos,
    get_primary_work_area, is_autostart_enabled, is_lbutton_down, is_window_foreground,
    list_monitors, monitor_at_point, set_autostart_enabled,
};
use crate::store::{LocalStore, OutboxOp};
use crate::sync::{SyncCommand, SyncStatus, spawn_sync_worker};
use crate::updater::{
    UpdateCommand, UpdateEvent, apply_in_place_and_restart, cleanup_old_binary,
    spawn_update_worker,
};
use chrono::{Local, TimeZone};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use slint::{
    ComponentHandle, Model, ModelRc, PhysicalPosition, PhysicalSize, SharedString, Timer,
    TimerMode, VecModel,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use todoru_core::{
    BUILD_VERSION, ClientConfig, ConnectionUri, PageItem, TodoItem, UpdatePageRequest,
    UpdateTodoRequest, clamp_priority, compute_insert_sort_order, new_id, now_ms,
    parse_priority_prefix,
};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

slint::include_modules!();

const TAB_BAR_TOP_LOGICAL: f32 = 30.0;
const TAB_BAR_BOTTOM_LOGICAL: f32 = 58.0;
const LIST_TOP_LOGICAL: f32 = 61.0;
const DRAG_THRESHOLD_LOGICAL: f32 = 6.0;

#[derive(Debug)]
struct DragSession {
    start_cursor: (i32, i32),
    start_win_x: i32,
    start_win_y: i32,
}

#[derive(Debug)]
struct ResizeSession {
    start_cursor: (i32, i32),
    start_win_x: i32,
    start_win_w: f32,
    start_win_h: f32,
}

#[derive(Debug)]
struct ItemDragSession {
    id: String,
    is_sub: bool,
    parent_id: Option<String>,
    priority: u8,
    title_preview: String,
    start_cursor: (i32, i32),
    active: bool,
    target_tab_id: Option<Option<String>>,
    target_slot_idx: Option<usize>,
}

#[derive(Debug)]
struct TabDragSession {
    page_id: String,
    start_cursor: (i32, i32),
    active: bool,
    target_idx: Option<usize>,
}

#[derive(Debug)]
struct DockState {
    edge: DockEdge,
    win_x_phys: i32,
    win_y_phys: i32,
    width_logical: f32,
    custom_height_logical: Option<f32>,
    tucked: bool,
    pinned: bool,
    startup_hold: bool,
    hover_since: Option<Instant>,
    leave_since: Option<Instant>,
    drag: Option<DragSession>,
    resize: Option<ResizeSession>,
    item_drag: Option<ItemDragSession>,
    tab_drag: Option<TabDragSession>,
    suppress_click_until: Option<Instant>,
    row_heights: HashMap<String, f32>,
    quick_bar_h: f32,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let post_update = std::env::args().any(|a| a == "--post-update");
    if !acquire_single_instance(post_update) {
        return Ok(());
    }
    cleanup_old_binary();

    let store = LocalStore::open_default()?;
    let cfg = ClientConfig::load().ok().flatten();

    let app = AppWindow::new()?;
    let monitors = list_monitors();
    let primary = get_primary_work_area();

    let saved_edge = store
        .get_meta("dock_edge")
        .map(|s| DockEdge::from_str(&s))
        .unwrap_or_else(|| match store.get_meta("dock_right").as_deref() {
            Some("0") => DockEdge::Left,
            _ => DockEdge::Right,
        });

    let saved_w: f32 = store
        .get_meta("win_w_logical")
        .and_then(|v| v.parse().ok())
        .map(|w: f32| w.clamp(MIN_W, MAX_W))
        .unwrap_or(DEFAULT_W);

    let saved_custom_h: Option<f32> = store
        .get_meta("win_h_logical")
        .and_then(|v| v.parse().ok())
        .filter(|h: &f32| *h >= MIN_H);

    let saved_x: i32 = store
        .get_meta("win_x_phys")
        .and_then(|v| v.parse().ok())
        .unwrap_or(primary.right() - 420);

    let saved_y: i32 = store
        .get_meta("win_y_phys")
        .or_else(|| store.get_meta("dock_y_phys"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(primary.top + (primary.height as f32 * 0.18) as i32);

    // Ensure saved coordinates land on an existing monitor (in case an external screen was unplugged)
    let start_mon = monitor_at_point(saved_x, saved_y, &monitors);
    let clamped_start_y = saved_y.clamp(start_mon.top + 8, (start_mon.bottom() - 260).max(start_mon.top + 8));

    let saved_pinned = store
        .get_meta("pinned")
        .map(|v| v == "1")
        .unwrap_or(false);

    // Only open Settings automatically on launch if no token AND no built-in server to auto-bootstrap from
    let needs_setup = cfg.is_none() && todoru_core::DEFAULT_SERVER_URL.is_empty();
    if let Some(c) = &cfg {
        app.set_cfg_uri(SharedString::from(c.connection_uri()));
    }

    let dock = Rc::new(RefCell::new(DockState {
        edge: saved_edge,
        win_x_phys: saved_x,
        win_y_phys: clamped_start_y,
        width_logical: saved_w,
        custom_height_logical: saved_custom_h,
        tucked: false,
        pinned: saved_pinned,
        startup_hold: !saved_pinned && saved_edge != DockEdge::None,
        hover_since: None,
        leave_since: None,
        drag: None,
        resize: None,
        item_drag: None,
        tab_drag: None,
        suppress_click_until: None,
        row_heights: HashMap::new(),
        quick_bar_h: 42.0,
    }));

    // Restore last selected page (falls back to "" = 默认 if deleted)
    let saved_page_id = store.get_meta("active_page_id").unwrap_or_default();
    let initial_page_id = if !saved_page_id.is_empty()
        && store.list_pages().iter().any(|p| p.id == saved_page_id)
    {
        saved_page_id
    } else {
        String::new()
    };
    app.set_active_page_id(SharedString::from(&initial_page_id));

    let completing_ids: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let saved_pin_expanded: HashSet<String> = store
        .get_meta("pinned_expanded_ids")
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default();
    let pinned_expanded: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(saved_pin_expanded));

    let saved_auto_update = store
        .get_meta("auto_update")
        .map(|v| v != "0")
        .unwrap_or(true);
    let saved_update_proxy = store
        .get_meta("update_proxy")
        .unwrap_or_else(|| "127.0.0.1:7890".to_string());

    // Restore persisted Endfield UI Theme tokens (defaults: dark + Endfield yellow)
    let saved_is_dark = store
        .get_meta("ui_theme_mode")
        .map(|v| v != "light")
        .unwrap_or(true);
    let saved_accent_id: i32 = match store.get_meta("ui_theme_accent").as_deref() {
        Some("magenta") => 1,
        _ => 0,
    };
    let saved_opacity_pct: i32 = store
        .get_meta("ui_bg_opacity_pct")
        .and_then(|v| v.parse::<i32>().ok())
        .map(|v| ((v.clamp(0, 100) + 5) / 10) * 10)
        .unwrap_or(100);
    let saved_show_decor = store
        .get_meta("ui_show_decor")
        .map(|v| v == "1")
        .unwrap_or(false);
    app.global::<Theme>().set_is_dark(saved_is_dark);
    app.global::<Theme>().set_accent_id(saved_accent_id);
    app.global::<Theme>().set_bg_opacity_pct(saved_opacity_pct);
    app.global::<Theme>().set_show_decor(saved_show_decor);

    app.set_dock_right(saved_edge != DockEdge::Left);
    app.set_pinned(saved_pinned);
    app.set_settings_open(needs_setup);
    app.set_tucked(false);
    app.set_autostart(is_autostart_enabled());
    app.set_auto_update(saved_auto_update);
    app.set_update_proxy(SharedString::from(&saved_update_proxy));
    app.set_build_version(SharedString::from(BUILD_VERSION));

    // ==================== SYSTEM TRAY (状态 / Pin / Settings / Exit) ====================
    let tray_menu = Menu::new();
    let mi_status = MenuItem::new("状态：未同步", true, None);
    let mi_pin = CheckMenuItem::new("Pin", true, saved_pinned, None);
    let mi_settings = MenuItem::new("Settings", true, None);
    let mi_exit = MenuItem::new("Exit", true, None);

    let id_status = mi_status.id().clone();
    let id_pin = mi_pin.id().clone();
    let id_settings = mi_settings.id().clone();
    let id_exit = mi_exit.id().clone();

    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    let _ = tray_menu.append_items(&[&mi_status, &sep1, &mi_pin, &mi_settings, &sep2, &mi_exit]);

    let _tray = TrayIconBuilder::new()
        .with_id("io.todoru.desktop.tray")
        .with_menu(Box::new(tray_menu))
        .with_tooltip(format!("todoru {BUILD_VERSION}"))
        .with_icon(make_tray_icon())
        .build()
        .ok();

    let mi_status_rc = Rc::new(mi_status);
    let mi_pin_rc = Rc::new(mi_pin);

    refresh_ui(&app, &store, &dock, &completing_ids, &pinned_expanded);
    apply_window_geometry(&app, &dock);

    // ==================== BACKGROUND SYNC WORKER ====================
    let weak_for_sync = app.as_weak();
    let store_for_sync = store.clone();
    let comp_for_sync = completing_ids.clone();
    let pin_exp_for_sync = pinned_expanded.clone();
    let weak_for_boot = app.as_weak();
    let sync_tx = spawn_sync_worker(
        store.clone(),
        cfg,
        Arc::new(move |status| {
            let weak = weak_for_sync.clone();
            let store_c = store_for_sync.clone();
            let comp_c = comp_for_sync.clone();
            let pin_c = pin_exp_for_sync.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    match &status {
                        SyncStatus::Synced => {
                            win.set_synced(true);
                            win.set_sync_detail(SharedString::new());
                        }
                        SyncStatus::Unsynced(reason) => {
                            win.set_synced(false);
                            win.set_sync_detail(SharedString::from(reason.as_str()));
                        }
                    }
                    let guard = comp_c.lock().expect("completing lock");
                    let pguard = pin_c.lock().expect("pin_expanded lock");
                    refresh_items_only(&win, &store_c, &guard, &pguard);
                }
            });
        }),
        Arc::new(move |new_cfg| {
            let weak = weak_for_boot.clone();
            let uri = new_cfg.connection_uri();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    win.set_cfg_uri(SharedString::from(uri));
                }
            });
        }),
    );

    // ==================== BACKGROUND AUTO-UPDATE WORKER ====================
    let pending_restart: Arc<Mutex<Option<(std::path::PathBuf, bool)>>> = Arc::new(Mutex::new(None));
    let weak_for_upd = app.as_weak();
    let restart_for_upd = pending_restart.clone();
    let update_tx = spawn_update_worker(
        saved_auto_update,
        saved_update_proxy,
        Arc::new(move |ev| {
            let weak = weak_for_upd.clone();
            let restart_c = restart_for_upd.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else {
                    return;
                };
                match ev {
                    UpdateEvent::Checking => {
                        win.set_update_status(SharedString::from("检查中..."));
                        win.set_update_available(false);
                    }
                    UpdateEvent::UpToDate => {
                        win.set_update_status(SharedString::from("已是最新"));
                        win.set_update_available(false);
                    }
                    UpdateEvent::Available(info) => {
                        win.set_update_status(SharedString::from(format!("更新至 {}", info.version)));
                        win.set_update_available(true);
                    }
                    UpdateEvent::Downloading(ver) => {
                        win.set_update_status(SharedString::from(format!("下载 {ver}...")));
                        win.set_update_available(false);
                    }
                    UpdateEvent::ReadyToRestart { path, version } => {
                        win.set_update_status(SharedString::from(format!("准备升级 {version}")));
                        win.set_update_available(true);
                        *restart_c.lock().expect("restart lock") = Some((path, false));
                    }
                    UpdateEvent::Error(msg) => {
                        win.set_update_status(SharedString::from(msg));
                        win.set_update_available(false);
                    }
                }
            });
        }),
    );

    // Re-apply geometry AFTER window creation when real HiDPI scale_factor() is available!
    // This completely fixes the "half off-screen on launch" HiDPI bug.
    let weak_init = app.as_weak();
    let dock_init = dock.clone();
    let init_timer = Timer::default();
    init_timer.start(TimerMode::SingleShot, Duration::from_millis(80), move || {
        apply_tool_window_style("todoru");
        if let Some(win) = weak_init.upgrade() {
            apply_window_geometry(&win, &dock_init);
        }
    });

    // ==================== OS-CURSOR HOVER, AUTO-TUCK, DPI & ANTI-STUCK ENGINE ====================
    let weak_poll = app.as_weak();
    let dock_poll = dock.clone();
    let store_poll = store.clone();
    let comp_poll = completing_ids.clone();
    let pin_exp_poll = pinned_expanded.clone();
    let sync_poll = sync_tx.clone();
    let restart_poll = pending_restart.clone();
    let status_tray_poll = mi_status_rc;
    let last_tray_synced = Rc::new(RefCell::new(None::<bool>));
    let last_scale = Rc::new(RefCell::new(app.window().scale_factor()));
    let poll_timer = Timer::default();
    poll_timer.start(TimerMode::Repeated, Duration::from_millis(65), move || {
        let Some(win) = weak_poll.upgrade() else {
            return;
        };

        // Update tray "状态：已同步 / 未同步" when changed
        let now_synced = win.get_synced();
        if *last_tray_synced.borrow() != Some(now_synced) {
            *last_tray_synced.borrow_mut() = Some(now_synced);
            status_tray_poll.set_text(if now_synced {
                "状态：已同步"
            } else {
                "状态：未同步"
            });
        }

        // Re-apply geometry cleanly if DPI scale changed (e.g. startup or moving between mixed-DPI monitors)
        let cur_scale = win.window().scale_factor().max(1.0);
        if (cur_scale - *last_scale.borrow()).abs() > 0.01 {
            *last_scale.borrow_mut() = cur_scale;
            if dock_poll.borrow().drag.is_none() && dock_poll.borrow().resize.is_none() {
                apply_window_geometry(&win, &dock_poll);
            }
        }

        // Anti-stuck safeguard: if left mouse button is physically UP, clear any stale drag/resize/item-drag session!
        if !is_lbutton_down() {
            let mut st = dock_poll.borrow_mut();
            let mut changed = false;
            if st.drag.is_some() {
                st.drag = None;
                changed = true;
            }
            if st.resize.is_some() {
                st.resize = None;
                changed = true;
            }
            let stale_item_drag = st.item_drag.is_some();
            let stale_tab_drag = st.tab_drag.is_some();
            if changed {
                persist_dock_state(&store_poll, &st);
            }
            drop(st);
            if stale_item_drag {
                finish_item_drag(&win, &store_poll, &dock_poll, &comp_poll, &pin_exp_poll, &sync_poll);
            }
            if stale_tab_drag {
                finish_tab_drag(&win, &store_poll, &dock_poll, &comp_poll, &pin_exp_poll, &sync_poll);
            }
        } else {
            // Keep drag visuals & gentle edge auto-scroll responsive even if cursor leaves row TouchArea
            let has_item_drag = dock_poll.borrow().item_drag.is_some();
            let has_tab_drag = dock_poll.borrow().tab_drag.is_some();
            if has_item_drag {
                update_item_drag(&win, &dock_poll, true);
            } else if has_tab_drag {
                update_tab_drag(&win, &dock_poll);
            }
        }

        // Check true OS foreground focus!
        // When user clicks another app (Chrome / VS Code / Desktop), immediately commit any active
        // inline edit, close popups, clear startup_hold, and stop letting stale internal Slint focus block auto-tuck!
        let fg = is_window_foreground();
        if !fg {
            if !win.get_editing_id().is_empty() {
                let eid = win.get_editing_id().to_string();
                let etxt = win.get_editing_text().to_string();
                commit_inline_edit(&win, &store_poll, &dock_poll, &comp_poll, &pin_exp_poll, &sync_poll, &eid, &etxt);
            }
            if !win.get_adding_sub_parent_id().is_empty() || win.get_sub_input_focused() {
                dismiss_sub_input(&win, &store_poll, &dock_poll, &comp_poll, &pin_exp_poll, &sync_poll, true);
            }
            if win.get_todo_menu_open() || win.get_tab_menu_open() || win.get_adding_page() || !win.get_renaming_page_id().is_empty() {
                close_all_popups(&win, &dock_poll);
                win.set_adding_page(false);
                win.set_renaming_page_id(SharedString::new());
            }
            dock_poll.borrow_mut().startup_hold = false;
        }

        // Silent self-update handoff: apply downloaded update ONLY when user is not typing/dragging/editing!
        {
            let ready = {
                let guard = restart_poll.lock().expect("restart lock");
                guard.clone()
            };
            if let Some((new_path, force_now)) = ready {
                let st = dock_poll.borrow();
                let busy = st.drag.is_some()
                    || st.resize.is_some()
                    || st.item_drag.is_some()
                    || st.tab_drag.is_some()
                    || win.get_any_popup_open()
                    || (fg
                        && (win.get_any_input_focused()
                            || !win.get_draft_text().is_empty()
                            || !win.get_sub_draft_text().is_empty()));
                drop(st);
                if force_now || !busy {
                    *restart_poll.lock().expect("restart lock") = None;
                    match apply_in_place_and_restart(&new_path) {
                        Ok(()) => {
                            let _ = slint::quit_event_loop();
                            return;
                        }
                        Err(e) => {
                            win.set_update_status(SharedString::from(e));
                            win.set_update_available(false);
                        }
                    }
                }
            }
        }

        let Some((cx, cy)) = get_cursor_pos() else {
            return;
        };
        let pos = win.window().position();
        let sz = win.window().size();
        let scale = win.window().scale_factor().max(1.0);
        let mut st = dock_poll.borrow_mut();

        if st.edge == DockEdge::None {
            st.hover_since = None;
            st.leave_since = None;
            return;
        }

        let monitors = list_monitors();
        let expanded_w_phys = (st.width_logical * scale).round() as i32;
        let mon = docked_monitor(st.win_x_phys, st.win_y_phys, expanded_w_phys, &monitors);
        let is_inner = is_inner_dock_edge(mon, st.edge, &monitors);

        if st.tucked {
            let (expected_x, tab_y, _, _) = compute_tucked_window_rect(
                mon,
                st.edge,
                st.win_y_phys,
                scale,
                Some(sz.width),
            );
            // Keep tucked window flush against the docked edge even if WM_SIZE settled asynchronously
            if pos.x != expected_x || pos.y != tab_y {
                win.window()
                    .set_position(PhysicalPosition::new(expected_x, tab_y));
            }
            let inside =
                is_cursor_in_tucked_trigger(cx, cy, mon, st.edge, tab_y, scale, is_inner);
            let open_delay = if is_inner {
                INNER_HOVER_OPEN_MS
            } else {
                OUTER_HOVER_OPEN_MS
            };

            if inside {
                match st.hover_since {
                    None => st.hover_since = Some(Instant::now()),
                    Some(t) if t.elapsed() >= Duration::from_millis(open_delay) => {
                        st.hover_since = None;
                        st.tucked = false;
                        st.leave_since = None;
                        drop(st);
                        apply_window_geometry(&win, &dock_poll);
                        win.set_tucked(false);
                        apply_tool_window_style("todoru");
                    }
                    _ => {}
                }
            } else {
                st.hover_since = None;
            }
            return;
        }

        let inside = is_cursor_in_expanded_keep_zone(
            cx,
            cy,
            pos.x,
            pos.y,
            sz.width as i32,
            sz.height as i32,
            mon,
            st.edge,
            is_inner,
            scale,
        );

        if inside {
            st.startup_hold = false;
            st.leave_since = None;
            return;
        }

        // Block auto-tuck ONLY when pinned, dragging/resizing, or actively focused in foreground input!
        let actively_typing = fg
            && (win.get_any_input_focused()
                || !win.get_draft_text().is_empty()
                || !win.get_sub_draft_text().is_empty());
        if st.pinned
            || st.startup_hold
            || st.drag.is_some()
            || st.resize.is_some()
            || st.item_drag.is_some()
            || st.tab_drag.is_some()
            || win.get_any_popup_open()
            || actively_typing
        {
            st.leave_since = None;
            return;
        }

        match st.leave_since {
            None => st.leave_since = Some(Instant::now()),
            Some(t) if t.elapsed() >= Duration::from_millis(LEAVE_CLOSE_MS) => {
                st.leave_since = None;
                st.tucked = true;
                drop(st);
                win.set_tucked(true);
                apply_window_geometry(&win, &dock_poll);
            }
            _ => {}
        }
    });

    // ==================== GLOBAL HOTKEY (Alt+Space) & TRAY EVENTS ====================
    let _hk_manager = GlobalHotKeyManager::new().ok();
    let hotkey = HotKey::new(Some(Modifiers::ALT), Code::Space);
    if let Some(mgr) = &_hk_manager {
        let _ = mgr.register(hotkey);
    }

    let weak_ev = app.as_weak();
    let dock_ev = dock.clone();
    let store_ev = store.clone();
    let pin_item_ev = mi_pin_rc.clone();
    let event_timer = Timer::default();
    event_timer.start(TimerMode::Repeated, Duration::from_millis(75), move || {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.id == hotkey.id() {
                if let Some(win) = weak_ev.upgrade() {
                    expand_window(&win, &dock_ev, false);
                    win.invoke_focus_input();
                }
            }
        }

        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                if let Some(win) = weak_ev.upgrade() {
                    expand_window(&win, &dock_ev, true);
                }
            }
        }

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == id_exit {
                let _ = slint::quit_event_loop();
            } else if ev.id == id_status || ev.id == id_settings {
                if let Some(win) = weak_ev.upgrade() {
                    win.set_settings_open(true);
                    win.set_cfg_error(false);
                    win.set_autostart(is_autostart_enabled());
                    expand_window(&win, &dock_ev, true);
                }
            } else if ev.id == id_pin {
                if let Some(win) = weak_ev.upgrade() {
                    let mut st = dock_ev.borrow_mut();
                    st.pinned = !st.pinned;
                    let pinned = st.pinned;
                    if pinned {
                        st.tucked = false;
                        st.startup_hold = false;
                    }
                    drop(st);
                    store_ev.set_meta("pinned", if pinned { "1" } else { "0" });
                    pin_item_ev.set_checked(pinned);
                    win.set_pinned(pinned);
                    if pinned {
                        win.set_tucked(false);
                        apply_window_geometry(&win, &dock_ev);
                    }
                }
            }
        }
    });

    // ==================== UI CALLBACKS ====================
    {
        let weak = app.as_weak();
        let store = store.clone();
        app.on_set_theme_mode(move |is_dark| {
            if let Some(win) = weak.upgrade() {
                win.global::<Theme>().set_is_dark(is_dark);
                store.set_meta("ui_theme_mode", if is_dark { "dark" } else { "light" });
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        app.on_set_theme_accent(move |accent_id| {
            let clamped = accent_id.clamp(0, 1);
            if let Some(win) = weak.upgrade() {
                win.global::<Theme>().set_accent_id(clamped);
                let name = if clamped == 1 { "magenta" } else { "yellow" };
                store.set_meta("ui_theme_accent", name);
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        app.on_set_bg_opacity(move |pct| {
            let snapped = ((pct.clamp(0, 100) + 5) / 10) * 10;
            if let Some(win) = weak.upgrade() {
                win.global::<Theme>().set_bg_opacity_pct(snapped);
                store.set_meta("ui_bg_opacity_pct", &snapped.to_string());
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        app.on_toggle_show_decor(move || {
            if let Some(win) = weak.upgrade() {
                let next = !win.global::<Theme>().get_show_decor();
                win.global::<Theme>().set_show_decor(next);
                store.set_meta("ui_show_decor", if next { "1" } else { "0" });
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_capsule_clicked(move || {
            if let Some(win) = weak.upgrade() {
                expand_window(&win, &dock, false);
                win.invoke_focus_input();
            }
        });
    }

    {
        let dock = dock.clone();
        app.on_panel_pointer_moved(move || {
            let mut st = dock.borrow_mut();
            st.startup_hold = false;
            st.leave_since = None;
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_request_tuck(move || {
            if let Some(win) = weak.upgrade() {
                let mut st = dock.borrow_mut();
                st.startup_hold = false;
                if !st.pinned && st.edge != DockEdge::None {
                    st.tucked = true;
                    st.leave_since = None;
                    drop(st);
                    win.set_tucked(true);
                    apply_window_geometry(&win, &dock);
                }
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        let store = store.clone();
        let pin_item = mi_pin_rc.clone();
        app.on_toggle_pin(move || {
            if let Some(win) = weak.upgrade() {
                let mut st = dock.borrow_mut();
                st.pinned = !st.pinned;
                st.startup_hold = false;
                let pinned = st.pinned;
                drop(st);
                store.set_meta("pinned", if pinned { "1" } else { "0" });
                pin_item.set_checked(pinned);
                win.set_pinned(pinned);
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_toggle_settings(move || {
            if let Some(win) = weak.upgrade() {
                let next = !win.get_settings_open();
                win.set_settings_open(next);
                win.set_cfg_error(false);
                if next {
                    win.set_autostart(is_autostart_enabled());
                }
                apply_window_geometry(&win, &dock);
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_close_settings(move || {
            if let Some(win) = weak.upgrade() {
                win.set_settings_open(false);
                win.set_cfg_error(false);
                apply_window_geometry(&win, &dock);
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_toggle_completed(move || {
            if let Some(win) = weak.upgrade() {
                win.set_show_completed(!win.get_show_completed());
                apply_window_geometry(&win, &dock);
            }
        });
    }

    // Manual sync retry / refresh button inside Settings banner (triggers authoritative full reconcile)
    {
        let weak = app.as_weak();
        let sync_tx = sync_tx.clone();
        app.on_retry_sync(move || {
            if let Some(win) = weak.upgrade() {
                if !win.get_synced() {
                    win.set_sync_detail(SharedString::from("正在重试..."));
                }
            }
            let _ = sync_tx.send(SyncCommand::ForceFullSync);
        });
    }

    // Single-open accordion: toggle expanded parent group (does not collapse pinned-expanded groups)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        app.on_toggle_expand(move |id| {
            if let Some(win) = weak.upgrade() {
                if dock
                    .borrow()
                    .suppress_click_until
                    .is_some_and(|t| Instant::now() < t)
                {
                    return;
                }
                let is_pinned = pin_exp.lock().expect("pin_expanded lock").contains(id.as_str());
                if is_pinned {
                    return;
                }
                let cur = win.get_expanded_parent_id().to_string();
                if cur == id.as_str() {
                    win.set_expanded_parent_id(SharedString::new());
                } else {
                    win.set_expanded_parent_id(id);
                }
                win.set_adding_sub_parent_id(SharedString::new());
                win.set_adding_sub_after_id(SharedString::new());
                win.set_sub_draft_text(SharedString::new());
                win.set_sub_input_focused(false);
                win.set_auto_focus_sub_input(false);
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Toggle expanded deleted parent group inside bottom history section (inspect deleted sub-todos)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        app.on_toggle_deleted_expand(move |id| {
            if let Some(win) = weak.upgrade() {
                let cur = win.get_expanded_deleted_parent_id().to_string();
                if cur == id.as_str() {
                    win.set_expanded_deleted_parent_id(SharedString::new());
                } else {
                    win.set_expanded_deleted_parent_id(id);
                }
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Per-row thumbtack button: pin/unpin a parent group so it stays permanently expanded
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        app.on_toggle_pin_expand(move |id| {
            if let Some(win) = weak.upgrade() {
                let id_str = id.to_string();
                let now_pinned = {
                    let mut guard = pin_exp.lock().expect("pin_expanded lock");
                    if guard.contains(&id_str) {
                        guard.remove(&id_str);
                        persist_pinned_expanded(&store, &guard);
                        false
                    } else {
                        guard.insert(id_str.clone());
                        persist_pinned_expanded(&store, &guard);
                        true
                    }
                };
                if !now_pinned && win.get_expanded_parent_id().as_str() == id_str.as_str() {
                    win.set_expanded_parent_id(SharedString::new());
                }
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Hover '+' on a parent or child row: open an on-demand focused sub-todo input row
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_start_add_sub(move |parent_id, after_id| {
            if let Some(win) = weak.upgrade() {
                // Commit any existing non-empty sub-draft before moving the input row
                if !win.get_adding_sub_parent_id().is_empty()
                    && !win.get_sub_draft_text().trim().is_empty()
                {
                    let prev_pid = win.get_adding_sub_parent_id().to_string();
                    let prev_after = win.get_adding_sub_after_id().to_string();
                    let prev_draft = win.get_sub_draft_text().to_string();
                    insert_sub_todo(&store, &sync_tx, &prev_pid, &prev_after, &prev_draft);
                }
                win.set_expanded_parent_id(parent_id.clone());
                win.set_adding_sub_parent_id(parent_id);
                win.set_adding_sub_after_id(after_id);
                win.set_sub_draft_text(SharedString::new());
                win.set_auto_focus_sub_input(true);
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Dismiss on-demand temporary sub-todo input (optionally committing non-empty text first)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_dismiss_sub_input(move |commit_if_nonempty| {
            if let Some(win) = weak.upgrade() {
                dismiss_sub_input(&win, &store, &dock, &comp, &pin_exp, &sync_tx, commit_if_nonempty);
            }
        });
    }

    // Submit new top-level todo (assigned to active page)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_submit_new(move |raw| {
            let (priority, title) = parse_priority_prefix(raw.as_str());
            if title.is_empty() {
                return;
            }
            let page_id = weak
                .upgrade()
                .map(|w| w.get_active_page_id().to_string())
                .filter(|s| !s.is_empty());
            let now = now_ms();
            let item = TodoItem {
                id: new_id(),
                title,
                done: false,
                priority,
                sort_order: store.next_sort_order(),
                created_at: now,
                updated_at: now,
                completed_at: None,
                parent_id: None,
                page_id,
                deleted: false,
            };
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Create { item });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Submit new sub-todo from on-demand input (rapid-fire entry; empty Enter / Esc / click away dismisses it)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_submit_sub(move |parent_id, after_id, raw| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Some(created_id) =
                insert_sub_todo(&store, &sync_tx, parent_id.as_str(), after_id.as_str(), raw.as_str())
            else {
                dismiss_sub_input(&win, &store, &dock, &comp, &pin_exp, &sync_tx, false);
                return;
            };
            // Keep rapid-fire input right below the newly created item (empty Enter / Esc / click away closes it)
            if !after_id.is_empty() {
                win.set_adding_sub_after_id(SharedString::from(created_id));
            }
            win.set_expanded_parent_id(parent_id.clone());
            win.set_adding_sub_parent_id(parent_id);
            win.set_auto_focus_sub_input(true);
            refresh_ui(&win, &store, &dock, &comp, &pin_exp);
        });
    }

    // Complete active item immediately (instant archive, zero delay)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_complete_item(move |id| {
            let Some(mut item) = store.get_todo(id.as_str()) else {
                return;
            };
            let ts = now_ms().max(item.updated_at + 1);
            item.done = true;
            item.updated_at = ts;
            item.completed_at = Some(ts);
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Update {
                id: item.id.clone(),
                req: UpdateTodoRequest {
                    done: Some(true),
                    completed_at: Some(Some(ts)),
                    updated_at: Some(ts),
                    ..Default::default()
                },
            });
            {
                let mut guard = pin_exp.lock().expect("pin_expanded lock");
                if guard.remove(id.as_str()) {
                    persist_pinned_expanded(&store, &guard);
                }
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Restore completed item
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_restore_item(move |id| {
            let Some(mut item) = store.get_todo(id.as_str()) else {
                return;
            };
            let ts = now_ms().max(item.updated_at + 1);
            item.done = false;
            item.completed_at = None;
            item.updated_at = ts;
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Update {
                id: item.id.clone(),
                req: UpdateTodoRequest {
                    done: Some(false),
                    completed_at: Some(None),
                    updated_at: Some(ts),
                    ..Default::default()
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Cycle priority
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_cycle_priority(move |id| {
            let Some(mut item) = store.get_todo(id.as_str()) else {
                return;
            };
            item.priority = (item.priority + 1) % 3;
            item.updated_at = now_ms().max(item.updated_at + 1);
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Update {
                id: item.id.clone(),
                req: UpdateTodoRequest {
                    priority: Some(item.priority),
                    updated_at: Some(item.updated_at),
                    ..Default::default()
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Restore soft-deleted item (and its sub-todos if parent, or parent if child)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_restore_deleted_item(move |id| {
            let ts = now_ms();
            let Some(restored) = store.restore_deleted_local(id.as_str(), ts) else {
                return;
            };
            store.push_outbox(&OutboxOp::Update {
                id: restored.id,
                req: UpdateTodoRequest {
                    deleted: Some(false),
                    updated_at: Some(restored.updated_at),
                    ..Default::default()
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    // Delete item (parents with sub-todos require explicit confirmation dialog)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_delete_item(move |id| {
            if let Some(item) = store.get_todo(id.as_str()) {
                if item.parent_id.is_none() {
                    let sub_cnt = store.count_visible_children(item.id.as_str());
                    if sub_cnt > 0 {
                        if let Some(win) = weak.upgrade() {
                            win.set_todo_menu_open(false);
                            win.set_tab_menu_open(false);
                            win.set_delete_page_confirm_open(false);
                            win.set_delete_todo_id(SharedString::from(&item.id));
                            win.set_delete_todo_title(SharedString::from(format_preview(&item.title)));
                            win.set_delete_todo_sub_count(sub_cnt as i32);
                            win.set_delete_todo_confirm_open(true);
                            apply_window_geometry(&win, &dock);
                        }
                        return;
                    }
                }
            }
            store.mark_deleted(id.as_str(), now_ms());
            store.push_outbox(&OutboxOp::Delete {
                id: id.to_string(),
            });
            {
                let mut guard = pin_exp.lock().expect("pin_expanded lock");
                if guard.remove(id.as_str()) {
                    persist_pinned_expanded(&store, &guard);
                }
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_confirm_delete_todo(move |id| {
            if let Some(win) = weak.upgrade() {
                win.set_delete_todo_confirm_open(false);
            }
            store.mark_deleted(id.as_str(), now_ms());
            store.push_outbox(&OutboxOp::Delete {
                id: id.to_string(),
            });
            {
                let mut guard = pin_exp.lock().expect("pin_expanded lock");
                if guard.remove(id.as_str()) {
                    persist_pinned_expanded(&store, &guard);
                }
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_cancel_delete_todo(move || {
            if let Some(win) = weak.upgrade() {
                win.set_delete_todo_confirm_open(false);
                apply_window_geometry(&win, &dock);
            }
        });
    }

    // Inline multi-line edit (single click expands & edits; clicking another row commits previous first)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_start_edit(move |id, title| {
            if let Some(win) = weak.upgrade() {
                if dock
                    .borrow()
                    .suppress_click_until
                    .is_some_and(|t| Instant::now() < t)
                {
                    return;
                }
                let prev_id = win.get_editing_id().to_string();
                if !prev_id.is_empty() && prev_id != id.as_str() {
                    let prev_txt = win.get_editing_text().to_string();
                    commit_inline_edit(&win, &store, &dock, &comp, &pin_exp, &sync_tx, &prev_id, &prev_txt);
                }
                // If double-clicking a parent with children, keep it expanded while editing its title
                let has_children = store
                    .list_visible()
                    .iter()
                    .any(|t| t.parent_id.as_deref() == Some(id.as_str()));
                if has_children && win.get_expanded_parent_id().as_str() != id.as_str() {
                    win.set_expanded_parent_id(id.clone());
                    refresh_ui(&win, &store, &dock, &comp, &pin_exp);
                }
                win.set_editing_id(id);
                win.set_editing_text(title);
                apply_window_geometry(&win, &dock);
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_commit_active_edit(move || {
            if let Some(win) = weak.upgrade() {
                let eid = win.get_editing_id().to_string();
                if !eid.is_empty() {
                    let etxt = win.get_editing_text().to_string();
                    commit_inline_edit(&win, &store, &dock, &comp, &pin_exp, &sync_tx, &eid, &etxt);
                }
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_report_row_height(move |id, h| {
            let h = h.max(28.0);
            let should_relayout = {
                let mut st = dock.borrow_mut();
                let prev = st.row_heights.insert(id.to_string(), h).unwrap_or(0.0);
                (prev - h).abs() > 1.5
                    && st.custom_height_logical.is_none()
                    && !st.tucked
                    && st.drag.is_none()
                    && st.resize.is_none()
            };
            if should_relayout {
                if let Some(win) = weak.upgrade() {
                    apply_window_geometry(&win, &dock);
                }
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_quick_bar_height_changed(move |h| {
            let h = h.max(34.0);
            let should_relayout = {
                let mut st = dock.borrow_mut();
                let prev = st.quick_bar_h;
                st.quick_bar_h = h;
                (prev - h).abs() > 1.5
                    && st.custom_height_logical.is_none()
                    && !st.tucked
                    && st.drag.is_none()
                    && st.resize.is_none()
            };
            if should_relayout {
                if let Some(win) = weak.upgrade() {
                    apply_window_geometry(&win, &dock);
                }
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_cancel_edit(move || {
            if let Some(win) = weak.upgrade() {
                win.set_editing_id(SharedString::new());
                win.set_editing_text(SharedString::new());
                apply_window_geometry(&win, &dock);
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_commit_edit(move |id, text| {
            if let Some(win) = weak.upgrade() {
                commit_inline_edit(
                    &win,
                    &store,
                    &dock,
                    &comp,
                    &pin_exp,
                    &sync_tx,
                    id.as_str(),
                    text.as_str(),
                );
            }
        });
    }

    // Settings: Import Token (with option to clear or merge current local todos; default clear)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_save_config(move |raw_uri, clear_local| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Ok(parsed) = ConnectionUri::parse(raw_uri.as_str()) else {
                win.set_cfg_error(true);
                return;
            };
            let new_cfg = ClientConfig {
                server_url: parsed.server_url,
                token: parsed.token,
                ca_cert: None,
            };
            if new_cfg.save().is_err() {
                win.set_cfg_error(true);
                return;
            }
            if clear_local {
                store.clear_all_todos();
                let mut guard = pin_exp.lock().expect("pin_expanded lock");
                guard.clear();
                persist_pinned_expanded(&store, &guard);
            } else {
                store.requeue_local_for_merge();
            }
            let _ = sync_tx.send(SyncCommand::ReloadConfig(new_cfg));
            win.set_cfg_error(false);
            win.set_cfg_saved_flash(true);
            refresh_ui(&win, &store, &dock, &comp, &pin_exp);

            let weak_f = weak.clone();
            Timer::single_shot(Duration::from_millis(1200), move || {
                if let Some(w) = weak_f.upgrade() {
                    w.set_cfg_saved_flash(false);
                }
            });
        });
    }

    // Settings: Export Token
    {
        let weak = app.as_weak();
        app.on_copy_uri(move || {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let uri = win.get_cfg_uri().to_string();
            if uri.is_empty() {
                return;
            }
            if copy_text_to_clipboard(&uri) {
                win.set_copied_flash(true);
                let weak_f = weak.clone();
                Timer::single_shot(Duration::from_millis(1500), move || {
                    if let Some(w) = weak_f.upgrade() {
                        w.set_copied_flash(false);
                    }
                });
            }
        });
    }

    // Settings: Autostart toggle
    {
        let weak = app.as_weak();
        app.on_toggle_autostart(move || {
            if let Some(win) = weak.upgrade() {
                let target = !win.get_autostart();
                if set_autostart_enabled(target) {
                    win.set_autostart(target);
                }
            }
        });
    }

    // Settings: Auto-update toggle & proxy setting & manual check/update
    {
        let weak = app.as_weak();
        let store = store.clone();
        let update_tx = update_tx.clone();
        app.on_toggle_auto_update(move || {
            if let Some(win) = weak.upgrade() {
                let next = !win.get_auto_update();
                win.set_auto_update(next);
                store.set_meta("auto_update", if next { "1" } else { "0" });
                let _ = update_tx.send(UpdateCommand::Configure {
                    auto_update: next,
                    proxy: win.get_update_proxy().to_string(),
                });
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let update_tx = update_tx.clone();
        app.on_save_update_proxy(move |raw_proxy| {
            let trimmed = raw_proxy.trim().to_string();
            store.set_meta("update_proxy", &trimmed);
            if let Some(win) = weak.upgrade() {
                let _ = update_tx.send(UpdateCommand::Configure {
                    auto_update: win.get_auto_update(),
                    proxy: trimmed,
                });
            }
        });
    }
    {
        let weak = app.as_weak();
        let update_tx = update_tx.clone();
        let restart_c = pending_restart.clone();
        app.on_click_update_action(move || {
            if let Some(win) = weak.upgrade() {
                {
                    let mut guard = restart_c.lock().expect("restart lock");
                    if let Some((path, _)) = guard.as_ref() {
                        *guard = Some((path.clone(), true));
                        return;
                    }
                }
                if win.get_update_available() {
                    let _ = update_tx.send(UpdateCommand::ApplyNow);
                } else {
                    let _ = update_tx.send(UpdateCommand::CheckNow);
                }
            }
        });
    }

    // ==================== MULTI-MONITOR FREE DRAG + OUTER-EDGE MAGNETIC SNAP ====================
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_drag_start(move || {
            let Some(win) = weak.upgrade() else {
                return;
            };
            if let Some(cursor) = get_cursor_pos() {
                let pos = win.window().position();
                let mut st = dock.borrow_mut();
                st.startup_hold = false;
                st.drag = Some(DragSession {
                    start_cursor: cursor,
                    start_win_x: pos.x,
                    start_win_y: pos.y,
                });
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_drag_move(move || {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Some((cx, cy)) = get_cursor_pos() else {
                return;
            };
            let monitors = list_monitors();
            let scale = win.window().scale_factor().max(1.0);
            let cur_sz = win.window().size();
            let win_w = cur_sz.width as i32;
            let win_h = cur_sz.height as i32;

            let mut st = dock.borrow_mut();
            let Some(sess) = &st.drag else {
                return;
            };
            let raw_x = sess.start_win_x + (cx - sess.start_cursor.0);
            let raw_y = sess.start_win_y + (cy - sess.start_cursor.1);

            let (final_x, clamped_y, next_edge) =
                compute_drag_snap(raw_x, raw_y, win_w, win_h, cx, cy, scale, &monitors);

            st.win_x_phys = final_x;
            st.win_y_phys = clamped_y;
            st.edge = next_edge;
            let is_right = next_edge != DockEdge::Left;
            drop(st);

            win.set_dock_right(is_right);
            win.window()
                .set_position(PhysicalPosition::new(final_x, clamped_y));
        });
    }
    {
        let dock = dock.clone();
        let store = store.clone();
        app.on_drag_end(move || {
            let mut st = dock.borrow_mut();
            st.drag = None;
            persist_dock_state(&store, &st);
        });
    }

    // ==================== SMOOTH EDGE & CORNER RESIZING ====================
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_resize_start(move |_mask| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            if let Some(cursor) = get_cursor_pos() {
                let scale = win.window().scale_factor().max(1.0);
                let pos = win.window().position();
                let sz = win.window().size();
                let mut st = dock.borrow_mut();
                st.startup_hold = false;
                st.resize = Some(ResizeSession {
                    start_cursor: cursor,
                    start_win_x: pos.x,
                    start_win_w: sz.width as f32 / scale,
                    start_win_h: sz.height as f32 / scale,
                });
            }
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_resize_move(move |mask| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Some((cx, cy)) = get_cursor_pos() else {
                return;
            };
            let monitors = list_monitors();
            let mon = monitor_at_point(cx, cy, &monitors);
            let scale = win.window().scale_factor().max(1.0);
            let max_h_logical = (mon.height as f32 / scale * 0.88).max(260.0);

            let mut st = dock.borrow_mut();
            let Some(sess) = &st.resize else {
                return;
            };
            let dx_logical = (cx - sess.start_cursor.0) as f32 / scale;
            let dy_logical = (cy - sess.start_cursor.1) as f32 / scale;

            let mut new_w = sess.start_win_w;
            let mut new_x = sess.start_win_x;
            let mut new_h = sess.start_win_h;

            if (mask & 1) != 0 {
                let candidate_w = (sess.start_win_w - dx_logical).clamp(MIN_W, MAX_W);
                let delta_w_phys = ((candidate_w - sess.start_win_w) * scale).round() as i32;
                new_w = candidate_w;
                new_x = sess.start_win_x - delta_w_phys;
            }
            if (mask & 2) != 0 {
                new_w = (sess.start_win_w + dx_logical).clamp(MIN_W, MAX_W);
            }
            if (mask & 4) != 0 {
                new_h = (sess.start_win_h + dy_logical).clamp(MIN_H, max_h_logical);
                st.custom_height_logical = Some(new_h);
            }

            st.width_logical = new_w;
            st.win_x_phys = new_x;
            let y_phys = st.win_y_phys;
            drop(st);

            let w_phys = (new_w * scale).round() as u32;
            let h_phys = (new_h * scale).round() as u32;
            win.window().set_size(PhysicalSize::new(w_phys, h_phys));
            win.window()
                .set_position(PhysicalPosition::new(new_x, y_phys));
        });
    }
    {
        let dock = dock.clone();
        let store = store.clone();
        app.on_resize_end(move || {
            let mut st = dock.borrow_mut();
            st.resize = None;
            persist_dock_state(&store, &st);
        });
    }

    // ==================== SET PRIORITY / MOVE PAGE / CONTEXT MENUS ====================
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_set_priority(move |id, prio| {
            let Some(mut item) = store.get_todo(id.as_str()) else {
                return;
            };
            let next_p = clamp_priority(prio.clamp(0, 2) as u8);
            if item.priority != next_p {
                item.priority = next_p;
                item.updated_at = now_ms().max(item.updated_at + 1);
                store.upsert_todo(&item);
                store.push_outbox(&OutboxOp::Update {
                    id: item.id.clone(),
                    req: UpdateTodoRequest {
                        priority: Some(next_p),
                        updated_at: Some(item.updated_at),
                        ..Default::default()
                    },
                });
                let _ = sync_tx.send(SyncCommand::FlushAndSync);
            }
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_move_todo_to_page(move |id, target_page_id| {
            let target = if target_page_id.is_empty() {
                None
            } else {
                Some(target_page_id.as_str())
            };
            move_todo_to_page(&store, &sync_tx, id.as_str(), target);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_close_popups(move || {
            if let Some(win) = weak.upgrade() {
                close_all_popups(&win, &dock);
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let pin_exp = pinned_expanded.clone();
        app.on_open_todo_menu(move |id| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Some(item) = store.get_todo(id.as_str()) else {
                return;
            };
            let is_sub = item.parent_id.is_some();
            let has_subs = !is_sub
                && store
                    .list_visible()
                    .iter()
                    .any(|t| t.parent_id.as_deref() == Some(item.id.as_str()));
            let is_pin_exp = has_subs
                && pin_exp
                    .lock()
                    .expect("pin_expanded lock")
                    .contains(item.id.as_str());

            // Build target pages list (all pages except item's current page)
            let cur_pid = item.page_id.as_deref().unwrap_or("");
            let mut targets = Vec::new();
            let custom_pages = store.list_pages();
            if !is_sub && !custom_pages.is_empty() {
                if !cur_pid.is_empty() {
                    targets.push(UiPage {
                        id: SharedString::new(),
                        name: SharedString::from("默认"),
                        is_default: true,
                        tab_x: 0.0,
                        tab_width: 44.0,
                    });
                }
                for p in custom_pages {
                    if p.id != cur_pid {
                        targets.push(UiPage {
                            id: SharedString::from(&p.id),
                            name: SharedString::from(&p.name),
                            is_default: false,
                            tab_x: 0.0,
                            tab_width: estimate_tab_width(&p.name),
                        });
                    }
                }
            }

            let (lx, ly) = cursor_in_window_logical(&win).unwrap_or((30.0, 80.0));
            win.set_tab_menu_open(false);
            win.set_delete_page_confirm_open(false);
            win.set_todo_menu_id(SharedString::from(&item.id));
            win.set_todo_menu_parent_id(SharedString::from(
                item.parent_id.as_deref().unwrap_or(""),
            ));
            win.set_todo_menu_priority(item.priority as i32);
            win.set_todo_menu_is_sub(is_sub);
            win.set_todo_menu_has_subs(has_subs);
            win.set_todo_menu_pin_expanded(is_pin_exp);
            win.set_todo_menu_move_open(false);
            win.set_todo_menu_move_targets(ModelRc::new(VecModel::from(targets)));
            win.set_todo_menu_open(true);
            // Ensure window is tall enough before clamping menu coordinates
            apply_window_geometry(&win, &dock);

            let scale = win.window().scale_factor().max(1.0);
            let win_w = win.window().size().width as f32 / scale;
            let win_h = win.window().size().height as f32 / scale;
            let menu_w = 178.0f32;
            let est_h = 165.0f32
                + if has_subs { 28.0 } else { 0.0 }
                + if !is_sub { 28.0 } else { 0.0 };
            let mx = lx.clamp(6.0, (win_w - menu_w - 6.0).max(6.0));
            let my = ly.clamp(32.0, (win_h - est_h - 6.0).max(32.0));
            win.set_todo_menu_x(mx);
            win.set_todo_menu_y(my);
        });
    }

    // ==================== PAGE TABS CALLBACKS ====================
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        app.on_select_page(move |pid| {
            if let Some(win) = weak.upgrade() {
                if dock
                    .borrow()
                    .suppress_click_until
                    .is_some_and(|t| Instant::now() < t)
                {
                    return;
                }
                if win.get_active_page_id() == pid {
                    return;
                }
                win.set_active_page_id(pid.clone());
                store.set_meta("active_page_id", pid.as_str());
                win.set_expanded_parent_id(SharedString::new());
                win.set_expanded_deleted_parent_id(SharedString::new());
                win.set_adding_sub_parent_id(SharedString::new());
                win.set_adding_sub_after_id(SharedString::new());
                win.set_list_viewport_y(0.0);
                close_all_popups(&win, &dock);
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_start_add_page(move || {
            if let Some(win) = weak.upgrade() {
                close_all_popups(&win, &dock);
                win.set_renaming_page_id(SharedString::new());
                win.set_new_page_name(SharedString::new());
                win.set_adding_page(true);
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_commit_add_page(move |raw_name| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.set_adding_page(false);
            win.set_new_page_name(SharedString::new());
            let name: String = raw_name.trim().chars().take(20).collect();
            if name.is_empty() || name == "默认" {
                return;
            }
            // If a page with same name already exists, simply switch to it
            if let Some(existing) = store.list_pages().into_iter().find(|p| p.name == name) {
                win.set_active_page_id(SharedString::from(&existing.id));
                store.set_meta("active_page_id", &existing.id);
                refresh_ui(&win, &store, &dock, &comp, &pin_exp);
                return;
            }
            let now = now_ms();
            let page = PageItem {
                id: new_id(),
                name,
                sort_order: store.next_page_sort_order(),
                created_at: now,
                updated_at: now,
                deleted: false,
            };
            let new_pid = page.id.clone();
            store.upsert_page(&page);
            store.push_outbox(&OutboxOp::PageCreate { page });
            store.set_meta("active_page_id", &new_pid);
            win.set_active_page_id(SharedString::from(&new_pid));
            win.set_list_viewport_y(0.0);
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            refresh_ui(&win, &store, &dock, &comp, &pin_exp);
        });
    }

    {
        let weak = app.as_weak();
        app.on_cancel_add_page(move || {
            if let Some(win) = weak.upgrade() {
                win.set_adding_page(false);
                win.set_new_page_name(SharedString::new());
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_open_tab_menu(move |pid| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            if pid.is_empty() {
                return;
            }
            let (lx, ly) = cursor_in_window_logical(&win).unwrap_or((60.0, 52.0));
            let scale = win.window().scale_factor().max(1.0);
            let win_w = win.window().size().width as f32 / scale;
            win.set_todo_menu_open(false);
            win.set_delete_page_confirm_open(false);
            win.set_tab_menu_id(pid);
            win.set_tab_menu_x(lx.clamp(6.0, (win_w - 112.0).max(6.0)));
            win.set_tab_menu_y(ly.max(52.0).min(80.0));
            win.set_tab_menu_open(true);
            apply_window_geometry(&win, &dock);
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        app.on_start_rename_page(move |pid| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            close_all_popups(&win, &dock);
            if let Some(pg) = store.get_page(pid.as_str()) {
                win.set_adding_page(false);
                win.set_renaming_page_id(SharedString::from(&pg.id));
                win.set_rename_page_text(SharedString::from(&pg.name));
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_commit_rename_page(move |pid, raw_name| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.set_renaming_page_id(SharedString::new());
            win.set_rename_page_text(SharedString::new());
            let name: String = raw_name.trim().chars().take(20).collect();
            if name.is_empty() || name == "默认" {
                return;
            }
            if let Some(mut pg) = store.get_page(pid.as_str()) {
                if pg.name != name {
                    pg.name = name.clone();
                    pg.updated_at = now_ms().max(pg.updated_at + 1);
                    store.upsert_page(&pg);
                    store.push_outbox(&OutboxOp::PageUpdate {
                        id: pg.id.clone(),
                        req: UpdatePageRequest {
                            name: Some(name),
                            sort_order: None,
                            updated_at: Some(pg.updated_at),
                        },
                    });
                    let _ = sync_tx.send(SyncCommand::FlushAndSync);
                }
            }
            refresh_ui(&win, &store, &dock, &comp, &pin_exp);
        });
    }

    {
        let weak = app.as_weak();
        app.on_cancel_rename_page(move || {
            if let Some(win) = weak.upgrade() {
                win.set_renaming_page_id(SharedString::new());
                win.set_rename_page_text(SharedString::new());
            }
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        app.on_request_delete_page(move |pid| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.set_tab_menu_open(false);
            win.set_todo_menu_open(false);
            let Some(pg) = store.get_page(pid.as_str()) else {
                return;
            };
            let cnt = store.page_todo_count(&pg.id);
            win.set_delete_page_id(SharedString::from(&pg.id));
            win.set_delete_page_name(SharedString::from(&pg.name));
            win.set_delete_page_todo_count(cnt as i32);
            win.set_delete_page_confirm_open(true);
            apply_window_geometry(&win, &dock);
        });
    }

    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_confirm_delete_page(move |pid, delete_todos| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            win.set_delete_page_confirm_open(false);
            let ts = now_ms();
            store.mark_page_deleted_local(pid.as_str(), ts, delete_todos);
            store.push_outbox(&OutboxOp::PageDelete {
                id: pid.to_string(),
                delete_todos,
            });
            if win.get_active_page_id() == pid {
                win.set_active_page_id(SharedString::new());
                store.set_meta("active_page_id", "");
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            refresh_ui(&win, &store, &dock, &comp, &pin_exp);
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_cancel_delete_page(move || {
            if let Some(win) = weak.upgrade() {
                win.set_delete_page_confirm_open(false);
                apply_window_geometry(&win, &dock);
            }
        });
    }

    // ==================== TODO DRAG-TO-REORDER & DRAG-INTO-TAB ====================
    {
        let store = store.clone();
        let dock = dock.clone();
        app.on_todo_drag_down(move |id| {
            let Some(cursor) = get_cursor_pos() else {
                return;
            };
            let Some(item) = store.get_todo(id.as_str()) else {
                return;
            };
            let mut st = dock.borrow_mut();
            st.startup_hold = false;
            st.item_drag = Some(ItemDragSession {
                id: item.id,
                is_sub: item.parent_id.is_some(),
                parent_id: item.parent_id,
                priority: item.priority,
                title_preview: format_preview(&item.title),
                start_cursor: cursor,
                active: false,
                target_tab_id: None,
                target_slot_idx: None,
            });
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_todo_drag_move(move || {
            if let Some(win) = weak.upgrade() {
                update_item_drag(&win, &dock, false);
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_todo_drag_up(move || {
            if let Some(win) = weak.upgrade() {
                finish_item_drag(&win, &store, &dock, &comp, &pin_exp, &sync_tx);
            }
        });
    }

    // ==================== CUSTOM TAB DRAG-TO-REORDER ====================
    {
        let dock = dock.clone();
        app.on_tab_drag_down(move |pid| {
            if pid.is_empty() {
                return;
            }
            let Some(cursor) = get_cursor_pos() else {
                return;
            };
            let mut st = dock.borrow_mut();
            st.startup_hold = false;
            st.tab_drag = Some(TabDragSession {
                page_id: pid.to_string(),
                start_cursor: cursor,
                active: false,
                target_idx: None,
            });
        });
    }
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_tab_drag_move(move || {
            if let Some(win) = weak.upgrade() {
                update_tab_drag(&win, &dock);
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let pin_exp = pinned_expanded.clone();
        let sync_tx = sync_tx.clone();
        app.on_tab_drag_up(move || {
            if let Some(win) = weak.upgrade() {
                finish_tab_drag(&win, &store, &dock, &comp, &pin_exp, &sync_tx);
            }
        });
    }

    app.run()?;
    Ok(())
}

fn insert_sub_todo(
    store: &LocalStore,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    parent_id: &str,
    after_id: &str,
    raw: &str,
) -> Option<String> {
    let pid = parent_id.trim();
    if pid.is_empty() {
        return None;
    }
    let (priority, title) = parse_priority_prefix(raw);
    if title.is_empty() {
        return None;
    }

    let sort_order = if !after_id.trim().is_empty() {
        let kids: Vec<TodoItem> = store
            .list_visible()
            .into_iter()
            .filter(|t| !t.done && t.parent_id.as_deref() == Some(pid))
            .collect();
        if let Some(idx) = kids.iter().position(|k| k.id == after_id) {
            if idx + 1 < kids.len() {
                let a = kids[idx].sort_order;
                let b = kids[idx + 1].sort_order;
                if (b - a).abs() > 1e-6 {
                    (a + b) / 2.0
                } else {
                    a + 0.5
                }
            } else {
                kids[idx].sort_order + 1000.0
            }
        } else {
            store.next_sort_order()
        }
    } else {
        store.next_sort_order()
    };

    let parent_page_id = store.get_todo(pid).and_then(|p| p.page_id);
    let now = now_ms();
    let item_id = new_id();
    let item = TodoItem {
        id: item_id.clone(),
        title,
        done: false,
        priority,
        sort_order,
        created_at: now,
        updated_at: now,
        completed_at: None,
        parent_id: Some(pid.to_string()),
        page_id: parent_page_id,
        deleted: false,
    };
    store.upsert_todo(&item);
    store.push_outbox(&OutboxOp::Create { item });
    let _ = sync_tx.send(SyncCommand::FlushAndSync);
    Some(item_id)
}

fn persist_pinned_expanded(store: &LocalStore, set: &HashSet<String>) {
    let list: Vec<&String> = set.iter().collect();
    if let Ok(json) = serde_json::to_string(&list) {
        store.set_meta("pinned_expanded_ids", &json);
    }
}

fn dismiss_sub_input(
    win: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    comp: &Arc<Mutex<HashSet<String>>>,
    pin_exp: &Arc<Mutex<HashSet<String>>>,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    commit_if_nonempty: bool,
) {
    let adding_pid = win.get_adding_sub_parent_id().to_string();
    let adding_after = win.get_adding_sub_after_id().to_string();
    let draft = win.get_sub_draft_text().to_string();
    if adding_pid.is_empty() && !win.get_sub_input_focused() {
        return;
    }

    win.set_adding_sub_parent_id(SharedString::new());
    win.set_adding_sub_after_id(SharedString::new());
    win.set_sub_draft_text(SharedString::new());
    win.set_sub_input_focused(false);
    win.set_auto_focus_sub_input(false);

    if commit_if_nonempty && !adding_pid.is_empty() && !draft.trim().is_empty() {
        insert_sub_todo(store, sync_tx, &adding_pid, &adding_after, &draft);
    }

    // If user clicked '+' on a normal task and cancelled without adding any child, collapse it cleanly
    if !adding_pid.is_empty() && win.get_expanded_parent_id().as_str() == adding_pid.as_str() {
        let has_children = store
            .list_visible()
            .iter()
            .any(|t| t.parent_id.as_deref() == Some(adding_pid.as_str()));
        if !has_children {
            win.set_expanded_parent_id(SharedString::new());
        }
    }

    refresh_ui(win, store, dock, comp, pin_exp);
}

fn commit_inline_edit(
    win: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    comp: &Arc<Mutex<HashSet<String>>>,
    pin_exp: &Arc<Mutex<HashSet<String>>>,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    id: &str,
    text: &str,
) {
    let trimmed = text.trim().to_string();
    win.set_editing_id(SharedString::new());
    win.set_editing_text(SharedString::new());

    if trimmed.is_empty() {
        apply_window_geometry(win, dock);
        return;
    }
    if let Some(mut item) = store.get_todo(id) {
        if item.title != trimmed {
            item.title = trimmed.clone();
            item.updated_at = now_ms().max(item.updated_at + 1);
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Update {
                id: item.id,
                req: UpdateTodoRequest {
                    title: Some(trimmed),
                    updated_at: Some(item.updated_at),
                    ..Default::default()
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
        }
        refresh_ui(win, store, dock, comp, pin_exp);
    } else {
        apply_window_geometry(win, dock);
    }
}

fn persist_dock_state(store: &LocalStore, st: &DockState) {
    store.set_meta("dock_edge", st.edge.as_str());
    store.set_meta("win_x_phys", &st.win_x_phys.to_string());
    store.set_meta("win_y_phys", &st.win_y_phys.to_string());
    store.set_meta("win_w_logical", &format!("{:.0}", st.width_logical));
    if let Some(h) = st.custom_height_logical {
        store.set_meta("win_h_logical", &format!("{:.0}", h));
    }
}

fn expand_window(app: &AppWindow, dock: &Rc<RefCell<DockState>>, hold_until_hover: bool) {
    let mut st = dock.borrow_mut();
    st.tucked = false;
    st.hover_since = None;
    st.leave_since = None;
    if hold_until_hover && !st.pinned && st.edge != DockEdge::None {
        st.startup_hold = true;
    }
    drop(st);
    apply_window_geometry(app, dock);
    app.set_tucked(false);
    apply_tool_window_style("todoru");
}

fn format_date_label(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%m-%d").to_string())
        .unwrap_or_else(|| "----".to_string())
}

fn format_preview(title: &str) -> String {
    if let Some((first, _rest)) = title.split_once('\n') {
        format!("{} ···", first.trim_end())
    } else {
        title.to_string()
    }
}

fn estimate_tab_width(name: &str) -> f32 {
    let mut px = 16.0f32;
    for ch in name.chars() {
        px += if ch.is_ascii() { 7.2 } else { 12.2 };
    }
    px.clamp(44.0, 128.0)
}

fn estimate_wrapped_row_height(text: &str, avail_text_w: f32) -> f32 {
    let max_w = avail_text_w.max(60.0);
    let mut total_lines = 0usize;
    for seg in text.split('\n') {
        if seg.is_empty() {
            total_lines += 1;
            continue;
        }
        let mut line_w = 0.0f32;
        let mut lines = 1usize;
        for ch in seg.chars() {
            let cw = if ch.is_ascii() { 7.2 } else { 13.2 };
            if line_w + cw > max_w && line_w > 0.0 {
                lines += 1;
                line_w = cw;
            } else {
                line_w += cw;
            }
        }
        total_lines += lines;
    }
    let lines = total_lines.max(1) as f32;
    (lines * 18.5 + 12.0).max(32.0)
}

fn cursor_in_window_logical(win: &AppWindow) -> Option<(f32, f32)> {
    let (cx, cy) = get_cursor_pos()?;
    let pos = win.window().position();
    let scale = win.window().scale_factor().max(1.0);
    Some(((cx - pos.x) as f32 / scale, (cy - pos.y) as f32 / scale))
}

fn close_all_popups(win: &AppWindow, dock: &Rc<RefCell<DockState>>) {
    let was_open = win.get_todo_menu_open()
        || win.get_tab_menu_open()
        || win.get_delete_page_confirm_open()
        || win.get_delete_todo_confirm_open();
    win.set_todo_menu_open(false);
    win.set_todo_menu_move_open(false);
    win.set_tab_menu_open(false);
    win.set_delete_page_confirm_open(false);
    win.set_delete_todo_confirm_open(false);
    if was_open {
        apply_window_geometry(win, dock);
    }
}

fn move_todo_to_page(
    store: &LocalStore,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    todo_id: &str,
    target_page: Option<&str>,
) {
    let Some(mut item) = store.get_todo(todo_id) else {
        return;
    };
    // Sub-todos cannot move independently across pages
    if item.parent_id.is_some() {
        return;
    }
    let next_page = target_page
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if item.page_id == next_page {
        return;
    }
    let ts = now_ms().max(item.updated_at + 1);
    item.page_id = next_page.clone();
    item.updated_at = ts;
    store.upsert_todo(&item);
    store.update_children_page_local(&item.id, next_page.as_deref(), ts);
    store.push_outbox(&OutboxOp::Update {
        id: item.id,
        req: UpdateTodoRequest {
            page_id: Some(next_page),
            updated_at: Some(ts),
            ..Default::default()
        },
    });
    let _ = sync_tx.send(SyncCommand::FlushAndSync);
}

fn update_item_drag(win: &AppWindow, dock: &Rc<RefCell<DockState>>, allow_autoscroll: bool) {
    let Some((cx, cy)) = get_cursor_pos() else {
        return;
    };
    let pos = win.window().position();
    let sz = win.window().size();
    let scale = win.window().scale_factor().max(1.0);
    let lx = (cx - pos.x) as f32 / scale;
    let ly = (cy - pos.y) as f32 / scale;
    let win_h = sz.height as f32 / scale;

    let mut st = dock.borrow_mut();
    let DockState {
        item_drag,
        quick_bar_h,
        width_logical,
        row_heights,
        ..
    } = &mut *st;
    let Some(sess) = item_drag.as_mut() else {
        return;
    };

    if !sess.active {
        let dx = (cx - sess.start_cursor.0) as f32 / scale;
        let dy = (cy - sess.start_cursor.1) as f32 / scale;
        if (dx * dx + dy * dy).sqrt() < DRAG_THRESHOLD_LOGICAL {
            return;
        }
        sess.active = true;
        if !win.get_editing_id().is_empty() {
            win.set_editing_id(SharedString::new());
            win.set_editing_text(SharedString::new());
        }
        win.set_dragging_todo_id(SharedString::from(&sess.id));
        win.set_drag_ghost_text(SharedString::from(&sess.title_preview));
    }

    win.set_drag_ghost_y(ly);

    // 1. Check drop onto tab bar (ONLY for top-level todos)
    let active_pid = win.get_active_page_id().to_string();
    if !sess.is_sub && ly >= TAB_BAR_TOP_LOGICAL - 6.0 && ly <= TAB_BAR_BOTTOM_LOGICAL + 4.0 {
        let tab_vx = win.get_tab_viewport_x();
        let tab_local_x = lx - 8.0 - tab_vx;
        let pages_model = win.get_pages();
        let mut hovered: Option<(Option<String>, String)> = None;
        for i in 0..pages_model.row_count() {
            if let Some(pg) = pages_model.row_data(i) {
                if tab_local_x >= pg.tab_x && tab_local_x <= pg.tab_x + pg.tab_width {
                    let pg_id = pg.id.to_string();
                    if pg_id != active_pid {
                        let key = if pg.is_default {
                            "__default__".to_string()
                        } else {
                            pg_id.clone()
                        };
                        let target = if pg.is_default { None } else { Some(pg_id) };
                        hovered = Some((target, key));
                    }
                    break;
                }
            }
        }
        if let Some((target, key)) = hovered {
            sess.target_tab_id = Some(target);
            sess.target_slot_idx = None;
            win.set_drag_hover_tab_id(SharedString::from(key));
            win.set_drag_insert_y(-100.0);
            return;
        }
    }

    sess.target_tab_id = None;
    win.set_drag_hover_tab_id(SharedString::new());

    // 2. Gentle list auto-scroll when dragging near top/bottom edge of list area (strictly clamped!)
    let list_bottom = (win_h - *quick_bar_h - 8.0).max(LIST_TOP_LOGICAL + 40.0);
    if allow_autoscroll {
        let min_vy = (win.get_list_view_height() - win.get_list_content_height()).min(0.0);
        let cur_vy = win.get_list_viewport_y().clamp(min_vy, 0.0);
        if ly < LIST_TOP_LOGICAL + 20.0 && ly > TAB_BAR_BOTTOM_LOGICAL {
            win.set_list_viewport_y((cur_vy + 10.0).min(0.0));
        } else if ly > list_bottom - 20.0 && ly < win_h {
            win.set_list_viewport_y((cur_vy - 10.0).max(min_vy));
        }
    }

    // 3. Priority-constrained list insertion slot computation (uses true measured multi-line row heights)
    let list_vy = win.get_list_viewport_y();
    let content_y = (ly - LIST_TOP_LOGICAL) - list_vy;
    let items_model = win.get_active_items();
    let count = items_model.row_count();
    let win_w = *width_logical;

    struct RowSpan {
        id: String,
        parent_id: String,
        is_sub: bool,
        is_sub_input: bool,
        priority: u8,
        top: f32,
        bottom: f32,
    }
    let mut rows = Vec::with_capacity(count);
    let mut y_acc = 0.0f32;
    for i in 0..count {
        if let Some(r) = items_model.row_data(i) {
            let h = row_heights.get(r.id.as_str()).copied().unwrap_or_else(|| {
                if r.is_sub_input {
                    30.0
                } else {
                    let overhead = if r.is_sub { 126.0 } else if r.sub_total > 0 { 150.0 } else { 110.0 };
                    estimate_wrapped_row_height(r.title.as_str(), win_w - overhead)
                }
            });
            rows.push(RowSpan {
                id: r.id.to_string(),
                parent_id: r.parent_id.to_string(),
                is_sub: r.is_sub,
                is_sub_input: r.is_sub_input,
                priority: r.priority.clamp(0, 2) as u8,
                top: y_acc,
                bottom: y_acc + h,
            });
            y_acc += h + 1.0;
        }
    }

    let mut other_spans: Vec<(f32, f32)> = Vec::new();
    if !sess.is_sub {
        // Group top-level rows with their expanded children into atomic blocks
        let mut blocks: Vec<(String, u8, f32, f32)> = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            if !rows[i].is_sub && !rows[i].is_sub_input {
                let top = rows[i].top;
                let mut bottom = rows[i].bottom;
                let id = rows[i].id.clone();
                let prio = rows[i].priority;
                let mut j = i + 1;
                while j < rows.len() && rows[j].is_sub {
                    bottom = rows[j].bottom;
                    j += 1;
                }
                blocks.push((id, prio, top, bottom));
                i = j;
            } else {
                i += 1;
            }
        }
        for (id, prio, top, bottom) in &blocks {
            if *prio == sess.priority && *id != sess.id {
                other_spans.push((*top, *bottom));
            }
        }
    } else {
        let pid = sess.parent_id.as_deref().unwrap_or("");
        for r in &rows {
            if !r.is_sub_input
                && r.is_sub
                && r.parent_id == pid
                && r.priority == sess.priority
                && r.id != sess.id
            {
                other_spans.push((r.top, r.bottom));
            }
        }
    }

    let Some((best_idx, insert_y)) = compute_drag_slot(&other_spans, content_y) else {
        sess.target_slot_idx = None;
        win.set_drag_insert_y(-100.0);
        return;
    };
    sess.target_slot_idx = Some(best_idx);
    win.set_drag_insert_y(insert_y);
}

fn finish_item_drag(
    win: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    comp: &Arc<Mutex<HashSet<String>>>,
    pin_exp: &Arc<Mutex<HashSet<String>>>,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
) {
    let sess_opt = {
        let mut st = dock.borrow_mut();
        st.item_drag.take()
    };
    win.set_dragging_todo_id(SharedString::new());
    win.set_drag_ghost_text(SharedString::new());
    win.set_drag_ghost_y(-100.0);
    win.set_drag_insert_y(-100.0);
    win.set_drag_hover_tab_id(SharedString::new());

    let Some(sess) = sess_opt else {
        return;
    };
    if !sess.active {
        return;
    }

    dock.borrow_mut().suppress_click_until = Some(Instant::now() + Duration::from_millis(180));

    if let Some(target_page) = sess.target_tab_id {
        move_todo_to_page(store, sync_tx, &sess.id, target_page.as_deref());
        refresh_ui(win, store, dock, comp, pin_exp);
        return;
    }

    let Some(slot_idx) = sess.target_slot_idx else {
        return;
    };
    let Some(dragged) = store.get_todo(&sess.id) else {
        return;
    };
    let active_pid = win.get_active_page_id().to_string();
    let all = store.list_visible();

    // Collect exact same-bucket OTHER items in current display order
    let others: Vec<TodoItem> = if !sess.is_sub {
        all.into_iter()
            .filter(|t| {
                !t.done
                    && t.parent_id.is_none()
                    && t.page_id.as_deref().unwrap_or("") == active_pid
                    && t.priority == sess.priority
                    && t.id != sess.id
            })
            .collect()
    } else {
        let pid = sess.parent_id.as_deref().unwrap_or("");
        all.into_iter()
            .filter(|t| {
                !t.done
                    && t.parent_id.as_deref() == Some(pid)
                    && t.priority == sess.priority
                    && t.id != sess.id
            })
            .collect()
    };

    let other_orders: Vec<f64> = others.iter().map(|t| t.sort_order).collect();
    let ts = now_ms();
    match compute_insert_sort_order(&other_orders, slot_idx) {
        Ok(new_sort) => {
            if (dragged.sort_order - new_sort).abs() > 1e-9 {
                let mut updated = dragged;
                updated.sort_order = new_sort;
                updated.updated_at = ts.max(updated.updated_at + 1);
                store.upsert_todo(&updated);
                store.push_outbox(&OutboxOp::Update {
                    id: updated.id,
                    req: UpdateTodoRequest {
                        sort_order: Some(new_sort),
                        updated_at: Some(updated.updated_at),
                        ..Default::default()
                    },
                });
                let _ = sync_tx.send(SyncCommand::FlushAndSync);
            }
        }
        Err(normalized) => {
            let mut reordered = others;
            let insert_at = slot_idx.min(reordered.len());
            reordered.insert(insert_at, dragged);
            for (mut it, new_sort) in reordered.into_iter().zip(normalized.into_iter()) {
                it.sort_order = new_sort;
                it.updated_at = ts.max(it.updated_at + 1);
                store.upsert_todo(&it);
                store.push_outbox(&OutboxOp::Update {
                    id: it.id,
                    req: UpdateTodoRequest {
                        sort_order: Some(new_sort),
                        updated_at: Some(it.updated_at),
                        ..Default::default()
                    },
                });
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
        }
    }

    refresh_ui(win, store, dock, comp, pin_exp);
}

fn update_tab_drag(win: &AppWindow, dock: &Rc<RefCell<DockState>>) {
    let Some((cx, cy)) = get_cursor_pos() else {
        return;
    };
    let pos = win.window().position();
    let scale = win.window().scale_factor().max(1.0);
    let lx = (cx - pos.x) as f32 / scale;

    let mut st = dock.borrow_mut();
    let Some(sess) = st.tab_drag.as_mut() else {
        return;
    };

    if !sess.active {
        let dx = (cx - sess.start_cursor.0) as f32 / scale;
        let dy = (cy - sess.start_cursor.1) as f32 / scale;
        if (dx * dx + dy * dy).sqrt() < DRAG_THRESHOLD_LOGICAL {
            return;
        }
        sess.active = true;
        win.set_dragging_tab_id(SharedString::from(&sess.page_id));
    }

    let tab_vx = win.get_tab_viewport_x();
    let tab_local_x = lx - 8.0 - tab_vx;
    let pages_model = win.get_pages();
    let mut others: Vec<(f32, f32)> = Vec::new();
    for i in 0..pages_model.row_count() {
        if let Some(pg) = pages_model.row_data(i) {
            if !pg.is_default && pg.id.as_str() != sess.page_id.as_str() {
                others.push((pg.tab_x, pg.tab_x + pg.tab_width));
            }
        }
    }
    if others.is_empty() {
        sess.target_idx = None;
        win.set_tab_drop_x(-100.0);
        return;
    }

    let mut slot_xs = Vec::with_capacity(others.len() + 1);
    for (x0, _) in &others {
        slot_xs.push(*x0 - 2.0);
    }
    slot_xs.push(others.last().unwrap().1 + 2.0);

    let mut best_idx = 0usize;
    let mut best_dist = f32::MAX;
    for (idx, sx) in slot_xs.iter().enumerate() {
        let d = (sx - tab_local_x).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = idx;
        }
    }
    sess.target_idx = Some(best_idx);
    win.set_tab_drop_x(slot_xs[best_idx]);
}

fn finish_tab_drag(
    win: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    comp: &Arc<Mutex<HashSet<String>>>,
    pin_exp: &Arc<Mutex<HashSet<String>>>,
    sync_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
) {
    let sess_opt = {
        let mut st = dock.borrow_mut();
        st.tab_drag.take()
    };
    win.set_dragging_tab_id(SharedString::new());
    win.set_tab_drop_x(-100.0);

    let Some(sess) = sess_opt else {
        return;
    };
    if !sess.active {
        return;
    }
    dock.borrow_mut().suppress_click_until = Some(Instant::now() + Duration::from_millis(180));

    let Some(slot_idx) = sess.target_idx else {
        return;
    };
    let Some(dragged) = store.get_page(&sess.page_id) else {
        return;
    };
    let others: Vec<PageItem> = store
        .list_pages()
        .into_iter()
        .filter(|p| p.id != sess.page_id)
        .collect();
    let other_orders: Vec<f64> = others.iter().map(|p| p.sort_order).collect();
    let ts = now_ms();
    match compute_insert_sort_order(&other_orders, slot_idx) {
        Ok(new_sort) => {
            let mut updated = dragged;
            updated.sort_order = new_sort;
            updated.updated_at = ts.max(updated.updated_at + 1);
            store.upsert_page(&updated);
            store.push_outbox(&OutboxOp::PageUpdate {
                id: updated.id,
                req: UpdatePageRequest {
                    name: None,
                    sort_order: Some(new_sort),
                    updated_at: Some(updated.updated_at),
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
        }
        Err(normalized) => {
            let mut reordered = others;
            let insert_at = slot_idx.min(reordered.len());
            reordered.insert(insert_at, dragged);
            for (mut pg, new_sort) in reordered.into_iter().zip(normalized.into_iter()) {
                pg.sort_order = new_sort;
                pg.updated_at = ts.max(pg.updated_at + 1);
                store.upsert_page(&pg);
                store.push_outbox(&OutboxOp::PageUpdate {
                    id: pg.id,
                    req: UpdatePageRequest {
                        name: None,
                        sort_order: Some(new_sort),
                        updated_at: Some(pg.updated_at),
                    },
                });
            }
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
        }
    }
    refresh_ui(win, store, dock, comp, pin_exp);
}

fn refresh_items_only(
    app: &AppWindow,
    store: &LocalStore,
    completing: &HashSet<String>,
    pinned_expanded: &HashSet<String>,
) {
    // 1. Rebuild page tabs ([默认] + custom pages)
    let custom_pages = store.list_pages();
    let mut ui_pages: Vec<UiPage> = Vec::with_capacity(custom_pages.len() + 1);
    let mut cur_x = 0.0f32;
    let def_w = estimate_tab_width("默认");
    ui_pages.push(UiPage {
        id: SharedString::new(),
        name: SharedString::from("默认"),
        is_default: true,
        tab_x: cur_x,
        tab_width: def_w,
    });
    cur_x += def_w + 4.0;
    for p in &custom_pages {
        let w = estimate_tab_width(&p.name);
        ui_pages.push(UiPage {
            id: SharedString::from(&p.id),
            name: SharedString::from(&p.name),
            is_default: false,
            tab_x: cur_x,
            tab_width: w,
        });
        cur_x += w + 4.0;
    }
    app.set_pages(ModelRc::new(VecModel::from(ui_pages)));
    app.set_tab_strip_width(cur_x.max(44.0));

    // If active page was deleted from another device, gracefully fall back to 默认 ("")
    let mut active_page_id = app.get_active_page_id().to_string();
    if !active_page_id.is_empty() && !custom_pages.iter().any(|p| p.id == active_page_id) {
        active_page_id.clear();
        app.set_active_page_id(SharedString::new());
        store.set_meta("active_page_id", "");
    }

    let items = store.list_visible();

    // Index parent titles & parent pages across all non-deleted items
    let mut parent_titles: HashMap<String, String> = HashMap::new();
    let mut parent_pages: HashMap<String, String> = HashMap::new();
    let mut sub_counts: HashMap<String, (i32, i32)> = HashMap::new();
    let mut active_children: HashMap<String, Vec<TodoItem>> = HashMap::new();
    let mut top_active: Vec<TodoItem> = Vec::new();
    let mut completed_raw: Vec<TodoItem> = Vec::new();

    for t in &items {
        if t.parent_id.is_none() {
            parent_titles.insert(t.id.clone(), format_preview(&t.title));
            parent_pages.insert(t.id.clone(), t.page_id.clone().unwrap_or_default());
        }
    }

    for t in items {
        let effective_page = if let Some(pid) = &t.parent_id {
            parent_pages
                .get(pid)
                .cloned()
                .unwrap_or_else(|| t.page_id.clone().unwrap_or_default())
        } else {
            t.page_id.clone().unwrap_or_default()
        };
        if effective_page != active_page_id {
            continue;
        }
        if let Some(pid) = &t.parent_id {
            let e = sub_counts.entry(pid.clone()).or_insert((0, 0));
            e.1 += 1;
            if t.done {
                e.0 += 1;
                completed_raw.push(t);
            } else {
                active_children.entry(pid.clone()).or_default().push(t);
            }
        } else if t.done {
            completed_raw.push(t);
        } else {
            top_active.push(t);
        }
    }

    let expanded_id = app.get_expanded_parent_id().to_string();
    let adding_pid = app.get_adding_sub_parent_id().to_string();
    let adding_after = app.get_adding_sub_after_id().to_string();
    let mut expanded_still_exists = false;
    let mut active: Vec<UiTodo> = Vec::new();

    let make_sub_input_row = |pid: &str| UiTodo {
        id: SharedString::from(format!("__sub_input_{pid}")),
        parent_id: SharedString::from(pid),
        title: SharedString::new(),
        preview: SharedString::new(),
        done: false,
        completing: false,
        priority: 0,
        is_sub: true,
        is_sub_input: true,
        sub_done: 0,
        sub_total: 0,
        expanded: false,
        pin_expanded: false,
    };

    for t in top_active {
        let (sub_done, sub_total) = sub_counts.get(&t.id).copied().unwrap_or((0, 0));
        let is_pin_expanded = sub_total > 0 && pinned_expanded.contains(&t.id);
        let is_adding_here = !adding_pid.is_empty() && adding_pid == t.id;
        let is_selected_expanded = !expanded_id.is_empty() && expanded_id == t.id;
        let is_expanded = is_pin_expanded || is_selected_expanded || is_adding_here;
        if is_selected_expanded || is_adding_here {
            expanded_still_exists = true;
        }
        let is_comp = completing.contains(&t.id);
        let preview = format_preview(&t.title);
        let pid = t.id.clone();

        active.push(UiTodo {
            id: SharedString::from(&t.id),
            parent_id: SharedString::new(),
            title: SharedString::from(&t.title),
            preview: SharedString::from(preview),
            done: false,
            completing: is_comp,
            priority: t.priority as i32,
            is_sub: false,
            is_sub_input: false,
            sub_done,
            sub_total,
            expanded: is_expanded,
            pin_expanded: is_pin_expanded,
        });

        if is_expanded {
            let mut inserted_input = false;
            if let Some(kids) = active_children.remove(&pid) {
                for c in kids {
                    let cid = c.id.clone();
                    let c_comp = completing.contains(&c.id);
                    let c_preview = format_preview(&c.title);
                    active.push(UiTodo {
                        id: SharedString::from(&c.id),
                        parent_id: SharedString::from(&pid),
                        title: SharedString::from(&c.title),
                        preview: SharedString::from(c_preview),
                        done: false,
                        completing: c_comp,
                        priority: c.priority as i32,
                        is_sub: true,
                        is_sub_input: false,
                        sub_done: 0,
                        sub_total: 0,
                        expanded: false,
                        pin_expanded: false,
                    });
                    // Insert on-demand sub-input right after the specific child whose '+' was clicked
                    if is_adding_here && !adding_after.is_empty() && adding_after == cid {
                        active.push(make_sub_input_row(&pid));
                        inserted_input = true;
                    }
                }
            }
            // Only render temporary sub-input row when '+' was explicitly clicked!
            if is_adding_here && !inserted_input {
                active.push(make_sub_input_row(&pid));
            }
        }
    }

    if (!expanded_id.is_empty() || !adding_pid.is_empty()) && !expanded_still_exists {
        app.set_expanded_parent_id(SharedString::new());
        app.set_adding_sub_parent_id(SharedString::new());
        app.set_adding_sub_after_id(SharedString::new());
        app.set_sub_input_focused(false);
        app.set_sub_draft_text(SharedString::new());
    }

    completed_raw.sort_by(|a, b| {
        let ta = a.completed_at.unwrap_or(a.updated_at);
        let tb = b.completed_at.unwrap_or(b.updated_at);
        tb.cmp(&ta)
    });

    let mut completed_rows = Vec::new();
    let mut last_date = String::new();
    for t in &completed_raw {
        let ts = t.completed_at.unwrap_or(t.updated_at);
        let d = format_date_label(ts);
        if d != last_date {
            completed_rows.push(UiCompletedRow {
                is_header: true,
                is_deleted: false,
                is_sub: false,
                sub_done: 0,
                sub_total: 0,
                expanded: false,
                date_label: SharedString::from(&d),
                id: SharedString::new(),
                preview: SharedString::new(),
            });
            last_date = d;
        }
        let display = match t
            .parent_id
            .as_ref()
            .and_then(|pid| parent_titles.get(pid))
        {
            Some(pname) => format!("{pname} / {}", t.title),
            None => t.title.clone(),
        };
        completed_rows.push(UiCompletedRow {
            is_header: false,
            is_deleted: false,
            is_sub: false,
            sub_done: 0,
            sub_total: 0,
            expanded: false,
            date_label: SharedString::new(),
            id: SharedString::from(&t.id),
            preview: SharedString::from(display),
        });
    }

    // Append soft-deleted history grouped by deletion date ("已删除 · MM-dd"),
    // using the exact same expandable parent + indented sub-todo tree format as active items!
    let valid_page_ids: HashSet<String> = custom_pages.iter().map(|p| p.id.clone()).collect();
    let all_deleted = store.list_deleted();
    let deleted_parent_ids: HashSet<String> = all_deleted
        .iter()
        .filter(|t| t.parent_id.is_none())
        .map(|t| t.id.clone())
        .collect();
    let mut deleted_children_map: HashMap<String, Vec<&TodoItem>> = HashMap::new();
    for t in &all_deleted {
        if let Some(ref pid) = t.parent_id {
            if deleted_parent_ids.contains(pid) {
                deleted_children_map.entry(pid.clone()).or_default().push(t);
            }
        }
    }
    for kids in deleted_children_map.values_mut() {
        kids.sort_by(|a, b| {
            a.done
                .cmp(&b.done)
                .then_with(|| b.priority.cmp(&a.priority))
                .then_with(|| a.sort_order.total_cmp(&b.sort_order))
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
    }

    let expanded_del_pid = app.get_expanded_deleted_parent_id().to_string();
    let mut expanded_del_exists = false;
    let mut deleted_top_entries: Vec<&TodoItem> = Vec::new();
    for t in &all_deleted {
        if let Some(ref pid) = t.parent_id {
            if deleted_parent_ids.contains(pid) {
                continue;
            }
        }
        let eff_page = match t.parent_id.as_ref().and_then(|pid| parent_pages.get(pid)) {
            Some(p) if valid_page_ids.contains(p) => p.as_str(),
            _ => match t.page_id.as_deref() {
                Some(p) if valid_page_ids.contains(p) => p,
                _ => "",
            },
        };
        if eff_page != active_page_id {
            continue;
        }
        deleted_top_entries.push(t);
        if deleted_top_entries.len() >= 30 {
            break;
        }
    }

    let deleted_display_cnt = deleted_top_entries.len();
    let mut last_del_date = String::new();
    for t in deleted_top_entries {
        let d = format_date_label(t.updated_at);
        if d != last_del_date {
            completed_rows.push(UiCompletedRow {
                is_header: true,
                is_deleted: true,
                is_sub: false,
                sub_done: 0,
                sub_total: 0,
                expanded: false,
                date_label: SharedString::from(format!("已删除 · {d}")),
                id: SharedString::new(),
                preview: SharedString::new(),
            });
            last_del_date = d;
        }
        if let Some(ref pid) = t.parent_id {
            let display = match parent_titles.get(pid) {
                Some(pname) => format!("{pname} / {}", t.title),
                None => t.title.clone(),
            };
            completed_rows.push(UiCompletedRow {
                is_header: false,
                is_deleted: true,
                is_sub: false,
                sub_done: 0,
                sub_total: 0,
                expanded: false,
                date_label: SharedString::new(),
                id: SharedString::from(&t.id),
                preview: SharedString::from(display),
            });
        } else {
            let kids = deleted_children_map.get(&t.id);
            let sub_total = kids.map(|v| v.len() as i32).unwrap_or(0);
            let sub_done = kids
                .map(|v| v.iter().filter(|c| c.done).count() as i32)
                .unwrap_or(0);
            let is_exp = sub_total > 0 && expanded_del_pid == t.id;
            if is_exp {
                expanded_del_exists = true;
            }
            completed_rows.push(UiCompletedRow {
                is_header: false,
                is_deleted: true,
                is_sub: false,
                sub_done,
                sub_total,
                expanded: is_exp,
                date_label: SharedString::new(),
                id: SharedString::from(&t.id),
                preview: SharedString::from(&t.title),
            });
            if is_exp {
                if let Some(children) = kids {
                    for c in children {
                        completed_rows.push(UiCompletedRow {
                            is_header: false,
                            is_deleted: true,
                            is_sub: true,
                            sub_done: 0,
                            sub_total: 0,
                            expanded: false,
                            date_label: SharedString::new(),
                            id: SharedString::from(&c.id),
                            preview: SharedString::from(&c.title),
                        });
                    }
                }
            }
        }
    }
    if !expanded_del_pid.is_empty() && !expanded_del_exists {
        app.set_expanded_deleted_parent_id(SharedString::new());
    }

    app.set_completed_count((completed_raw.len() + deleted_display_cnt) as i32);
    app.set_active_items(ModelRc::new(VecModel::from(active)));
    app.set_completed_rows(ModelRc::new(VecModel::from(completed_rows)));
}

fn refresh_ui(
    app: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    completing: &Arc<Mutex<HashSet<String>>>,
    pinned_expanded: &Arc<Mutex<HashSet<String>>>,
) {
    {
        let guard = completing.lock().expect("completing lock");
        let pguard = pinned_expanded.lock().expect("pin_expanded lock");
        refresh_items_only(app, store, &guard, &pguard);
    }
    apply_window_geometry(app, dock);
}

fn apply_window_geometry(app: &AppWindow, dock: &Rc<RefCell<DockState>>) {
    let scale = app.window().scale_factor().max(1.0);
    let monitors = list_monitors();
    let mut st = dock.borrow_mut();
    let expanded_w_phys = (st.width_logical * scale).round() as i32;
    let mon = docked_monitor(st.win_x_phys, st.win_y_phys, expanded_w_phys, &monitors);

    if st.tucked && st.edge != DockEdge::None {
        let edge = st.edge;
        let win_y = st.win_y_phys;
        let (_, _, target_w, target_h) =
            compute_tucked_window_rect(mon, edge, win_y, scale, None);
        drop(st);

        let cur_sz = app.window().size();
        if cur_sz.width != target_w || cur_sz.height != target_h {
            app.window().set_size(PhysicalSize::new(target_w, target_h));
        }
        // Read back actual OS window width in case Windows enforces a minimum width,
        // ensuring ZERO pixels ever spill across an inner dual-monitor seam.
        let actual_w = app.window().size().width.max(target_w);
        let (x_phys, y_phys, _, _) =
            compute_tucked_window_rect(mon, edge, win_y, scale, Some(actual_w));
        let cur_pos = app.window().position();
        if cur_pos.x != x_phys || cur_pos.y != y_phys {
            app.window()
                .set_position(PhysicalPosition::new(x_phys, y_phys));
        }
        return;
    }

    let mon_h_logical = mon.height as f32 / scale;
    let auto_max_h = (mon_h_logical * 0.50).max(220.0);

    let h_logical: f32 = if app.get_settings_open() {
        408.0
    } else if let Some(custom_h) = st.custom_height_logical {
        custom_h.clamp(MIN_H, (mon_h_logical * 0.88).max(260.0))
    } else {
        let win_w = st.width_logical;
        let active_model = app.get_active_items();
        let mut active_h = 0.0f32;
        for i in 0..active_model.row_count() {
            if let Some(r) = active_model.row_data(i) {
                let rh = st.row_heights.get(r.id.as_str()).copied().unwrap_or_else(|| {
                    if r.is_sub_input {
                        30.0
                    } else {
                        let overhead = if r.is_sub { 126.0 } else if r.sub_total > 0 { 150.0 } else { 110.0 };
                        estimate_wrapped_row_height(r.title.as_str(), win_w - overhead)
                    }
                });
                active_h += rh + 1.0;
            }
        }
        let fold_h = if app.get_completed_count() > 0 {
            20.0
        } else {
            0.0
        };
        let mut comp_h = 0.0f32;
        if app.get_show_completed() {
            let model = app.get_completed_rows();
            for i in 0..model.row_count() {
                if let Some(r) = model.row_data(i) {
                    comp_h += if r.is_header {
                        19.0
                    } else {
                        estimate_wrapped_row_height(r.preview.as_str(), win_w - 86.0) + 1.0
                    };
                }
            }
        }
        let raw = 70.0 + st.quick_bar_h.max(34.0) + active_h + fold_h + comp_h;
        raw.clamp(126.0, auto_max_h)
    };
    let h_logical = if app.get_todo_menu_open()
        || app.get_delete_page_confirm_open()
        || app.get_delete_todo_confirm_open()
    {
        h_logical.max(244.0)
    } else if app.get_tab_menu_open() {
        h_logical.max(144.0)
    } else {
        h_logical
    };

    let w_phys = (st.width_logical * scale).round() as u32;
    let h_phys = (h_logical * scale).round() as u32;
    let margin_phys = (6.0 * scale).round() as i32;

    let x_phys = match st.edge {
        DockEdge::Right => (mon.right() - w_phys as i32 - margin_phys).max(mon.left + margin_phys),
        DockEdge::Left => mon.left + margin_phys,
        DockEdge::None => st.win_x_phys.clamp(
            mon.left + margin_phys,
            (mon.right() - w_phys as i32 - margin_phys).max(mon.left + margin_phys),
        ),
    };
    let y_phys = st.win_y_phys.clamp(
        mon.top + 8,
        (mon.bottom() - h_phys as i32 - 8).max(mon.top + 8),
    );
    st.win_x_phys = x_phys;
    st.win_y_phys = y_phys;
    drop(st);

    let cur_sz = app.window().size();
    let cur_pos = app.window().position();
    if cur_sz.width != w_phys || cur_sz.height != h_phys {
        app.window().set_size(PhysicalSize::new(w_phys, h_phys));
    }
    if cur_pos.x != x_phys || cur_pos.y != y_phys {
        app.window()
            .set_position(PhysicalPosition::new(x_phys, y_phys));
    }
}

fn make_tray_icon() -> Icon {
    const TRAY_RGBA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tray_icon.rgba"));
    Icon::from_rgba(TRAY_RGBA.to_vec(), 32, 32).expect("tray icon")
}
