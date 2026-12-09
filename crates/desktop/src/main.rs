#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod platform;
mod store;
mod sync;

use crate::platform::{
    apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos, get_work_area,
    is_autostart_enabled, set_autostart_enabled,
};
use crate::store::{LocalStore, OutboxOp};
use crate::sync::{SyncCommand, SyncStatus, spawn_sync_worker};
use chrono::{Local, TimeZone};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use slint::{
    ComponentHandle, Model, ModelRc, PhysicalPosition, PhysicalSize, SharedString, Timer,
    TimerMode, VecModel,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use todoru_core::{
    BUILD_VERSION, ClientConfig, ConnectionUri, TodoItem, UpdateTodoRequest, new_id, now_ms,
    parse_priority_prefix,
};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

slint::include_modules!();

const TUCKED_W: f32 = 14.0;
const TUCKED_H: f32 = 96.0;
const EXPANDED_W: f32 = 286.0;
const HOVER_OPEN_MS: u64 = 120;
const LEAVE_CLOSE_MS: u64 = 350;
const COMPLETE_ANIM_MS: u64 = 650;

#[derive(Debug)]
struct DockState {
    dock_right: bool,
    dock_y_phys: i32,
    tucked: bool,
    pinned: bool,
    /// Keeps the window visible on startup until the user first interacts or presses Esc.
    startup_hold: bool,
    hover_since: Option<Instant>,
    leave_since: Option<Instant>,
    dragging: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let store = LocalStore::open_default()?;
    let cfg = ClientConfig::load().ok().flatten();

    let app = AppWindow::new()?;
    let work = get_work_area();

    let saved_right = store
        .get_meta("dock_right")
        .map(|v| v != "0")
        .unwrap_or(true);
    let saved_y_phys: i32 = store
        .get_meta("dock_y_phys")
        .and_then(|v| v.parse().ok())
        .unwrap_or(work.top + (work.height as f32 * 0.20) as i32);
    let saved_pinned = store
        .get_meta("pinned")
        .map(|v| v == "1")
        .unwrap_or(false);

    let needs_setup = cfg.is_none();
    if let Some(c) = &cfg {
        app.set_cfg_uri(SharedString::from(c.connection_uri()));
        app.set_cfg_ca_cert(SharedString::from(c.ca_cert.clone().unwrap_or_default()));
    }

    // Always start VISIBLE (expanded) so the user immediately sees todoru on launch.
    let dock = Rc::new(RefCell::new(DockState {
        dock_right: saved_right,
        dock_y_phys: saved_y_phys,
        tucked: false,
        pinned: saved_pinned,
        startup_hold: !saved_pinned,
        hover_since: None,
        leave_since: None,
        dragging: false,
    }));

    let completing_ids: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));

    app.set_dock_right(saved_right);
    app.set_pinned(saved_pinned);
    app.set_settings_open(needs_setup);
    app.set_tucked(false);
    app.set_autostart(is_autostart_enabled());
    app.set_build_version(SharedString::from(BUILD_VERSION));

    // ==================== SYSTEM TRAY (Status / Pin / Settings / Exit) ====================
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

    refresh_ui(&app, &store, &dock, &completing_ids);
    apply_window_geometry(&app, &dock);

    // ==================== BACKGROUND SYNC WORKER ====================
    let weak_for_sync = app.as_weak();
    let store_for_sync = store.clone();
    let dock_for_sync = dock.clone();
    let comp_for_sync = completing_ids.clone();
    let status_item_for_sync = mi_status_rc.clone();
    let sync_tx = spawn_sync_worker(
        store.clone(),
        cfg,
        Arc::new(move |status| {
            let weak = weak_for_sync.clone();
            let store_c = store_for_sync.clone();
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
                    // Keep tray status text synced via a tiny shared state read in timer
                    refresh_items_only(&win, &store_c, &HashSet::new());
                }
            });
        }),
    );
    let _ = (dock_for_sync, comp_for_sync);

    // Apply Win32 WS_EX_TOOLWINDOW & TOPMOST right after window creation
    let init_timer = Timer::default();
    init_timer.start(TimerMode::SingleShot, Duration::from_millis(60), move || {
        apply_tool_window_style("todoru");
    });

    // ==================== RELIABLE OS-CURSOR EDGE HOVER & LEAVE ENGINE ====================
    let weak_poll = app.as_weak();
    let dock_poll = dock.clone();
    let status_tray_poll = status_item_for_sync;
    let last_tray_synced = Rc::new(RefCell::new(None::<bool>));
    let poll_timer = Timer::default();
    poll_timer.start(TimerMode::Repeated, Duration::from_millis(65), move || {
        let Some(win) = weak_poll.upgrade() else {
            return;
        };

        // Update tray "状态：已同步 / 未同步" only when changed
        let now_synced = win.get_synced();
        if *last_tray_synced.borrow() != Some(now_synced) {
            *last_tray_synced.borrow_mut() = Some(now_synced);
            status_tray_poll.set_text(if now_synced {
                "状态：已同步"
            } else {
                "状态：未同步"
            });
        }

        let Some((cx, cy)) = get_cursor_pos() else {
            return;
        };
        let pos = win.window().position();
        let sz = win.window().size();
        let mut st = dock_poll.borrow_mut();

        if st.tucked {
            // Generous hit zone right against the physical screen edge (works even when unfocused!)
            let work = get_work_area();
            let edge_left = if st.dock_right {
                pos.x - 10
            } else {
                work.left
            };
            let edge_right = if st.dock_right {
                work.left + work.width
            } else {
                pos.x + sz.width as i32 + 10
            };
            let inside = cx >= edge_left
                && cx <= edge_right
                && cy >= pos.y - 8
                && cy <= pos.y + sz.height as i32 + 8;

            if inside {
                match st.hover_since {
                    None => st.hover_since = Some(Instant::now()),
                    Some(t) if t.elapsed() >= Duration::from_millis(HOVER_OPEN_MS) => {
                        st.hover_since = None;
                        st.tucked = false;
                        st.leave_since = None;
                        drop(st);
                        win.set_tucked(false);
                        apply_window_geometry(&win, &dock_poll);
                        apply_tool_window_style("todoru");
                    }
                    _ => {}
                }
            } else {
                st.hover_since = None;
            }
            return;
        }

        // Expanded state
        let pad = 10;
        let inside = cx >= pos.x - pad
            && cx <= pos.x + sz.width as i32 + pad
            && cy >= pos.y - pad
            && cy <= pos.y + sz.height as i32 + pad;

        if inside {
            // Once user moves cursor onto the window after launch, release startup_hold
            st.startup_hold = false;
            st.leave_since = None;
            return;
        }

        if st.pinned
            || st.startup_hold
            || st.dragging
            || win.get_settings_open()
            || !win.get_editing_id().is_empty()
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
                if !st.pinned {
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

    // Submit new todo
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let sync_tx = sync_tx.clone();
        app.on_submit_new(move |raw| {
            let (priority, title) = parse_priority_prefix(raw.as_str());
            if title.is_empty() {
                return;
            }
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
                deleted: false,
            };
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Create { item });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp);
            }
        });
    }

    // Complete active item (650ms green checkmark transition -> moves to completed date group)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let sync_tx = sync_tx.clone();
        app.on_complete_item(move |id| {
            let id_str = id.to_string();
            if comp.borrow().contains(&id_str) {
                return;
            }
            comp.borrow_mut().insert(id_str.clone());
            if let Some(win) = weak.upgrade() {
                refresh_items_only(&win, &store, &comp.borrow());
            }

            let weak_t = weak.clone();
            let store_t = store.clone();
            let dock_t = dock.clone();
            let comp_t = comp.clone();
            let sync_t = sync_tx.clone();
            Timer::single_shot(Duration::from_millis(COMPLETE_ANIM_MS), move || {
                comp_t.borrow_mut().remove(&id_str);
                if let Some(mut item) = store_t.get_todo(&id_str) {
                    let ts = now_ms().max(item.updated_at + 1);
                    item.done = true;
                    item.updated_at = ts;
                    item.completed_at = Some(ts);
                    store_t.upsert_todo(&item);
                    store_t.push_outbox(&OutboxOp::Update {
                        id: item.id.clone(),
                        req: UpdateTodoRequest {
                            done: Some(true),
                            completed_at: Some(Some(ts)),
                            updated_at: Some(ts),
                            ..Default::default()
                        },
                    });
                    let _ = sync_t.send(SyncCommand::FlushAndSync);
                }
                if let Some(win) = weak_t.upgrade() {
                    refresh_ui(&win, &store_t, &dock_t, &comp_t);
                }
            });
        });
    }

    // Restore completed item back to active
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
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
                refresh_ui(&win, &store, &dock, &comp);
            }
        });
    }

    // Cycle priority 0 -> 1 -> 2 -> 0
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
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
                refresh_ui(&win, &store, &dock, &comp);
            }
        });
    }

    // Delete item (trash can)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let sync_tx = sync_tx.clone();
        app.on_delete_item(move |id| {
            store.mark_deleted(id.as_str(), now_ms());
            store.push_outbox(&OutboxOp::Delete {
                id: id.to_string(),
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock, &comp);
            }
        });
    }

    // Inline edit
    {
        let weak = app.as_weak();
        app.on_start_edit(move |id, title| {
            if let Some(win) = weak.upgrade() {
                win.set_editing_id(id);
                win.set_editing_text(title);
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_cancel_edit(move || {
            if let Some(win) = weak.upgrade() {
                win.set_editing_id(SharedString::new());
                win.set_editing_text(SharedString::new());
            }
        });
    }
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let sync_tx = sync_tx.clone();
        app.on_commit_edit(move |id, text| {
            let trimmed = text.trim().to_string();
            if let Some(win) = weak.upgrade() {
                win.set_editing_id(SharedString::new());
                win.set_editing_text(SharedString::new());
            }
            if trimmed.is_empty() {
                return;
            }
            if let Some(mut item) = store.get_todo(id.as_str()) {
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
                if let Some(win) = weak.upgrade() {
                    refresh_ui(&win, &store, &dock, &comp);
                }
            }
        });
    }

    // Settings: Import Token
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let comp = completing_ids.clone();
        let sync_tx = sync_tx.clone();
        app.on_save_config(move |raw_uri, raw_ca| {
            let Some(win) = weak.upgrade() else {
                return;
            };
            let Ok(parsed) = ConnectionUri::parse(raw_uri.as_str()) else {
                win.set_cfg_error(true);
                return;
            };
            let ca_cert = {
                let t = raw_ca.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            };
            let new_cfg = ClientConfig {
                server_url: parsed.server_url,
                token: parsed.token,
                ca_cert,
            };
            if new_cfg.save().is_err() {
                win.set_cfg_error(true);
                return;
            }
            store.clear_all_todos();
            let _ = sync_tx.send(SyncCommand::ReloadConfig(new_cfg));
            win.set_cfg_error(false);
            win.set_cfg_saved_flash(true);
            refresh_ui(&win, &store, &dock, &comp);

            let weak_f = weak.clone();
            Timer::single_shot(Duration::from_millis(1200), move || {
                if let Some(w) = weak_f.upgrade() {
                    w.set_cfg_saved_flash(false);
                }
            });
        });
    }

    // Settings: Export Token (native clipboard + visual confirmation)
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

    // Entire top bar drag (physical coordinates — smooth on any DPI!)
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_drag_delta(move |_dx, dy| {
            if let Some(win) = weak.upgrade() {
                let work = get_work_area();
                let scale = win.window().scale_factor().max(1.0);
                let mut st = dock.borrow_mut();
                st.dragging = true;
                st.startup_hold = false;
                let dy_phys = (dy * scale).round() as i32;
                st.dock_y_phys = (st.dock_y_phys + dy_phys)
                    .clamp(work.top + 12, work.top + work.height - 140);
                if let Some((cx, _)) = get_cursor_pos() {
                    st.dock_right = cx >= work.left + work.width / 2;
                }
                let right = st.dock_right;
                drop(st);
                win.set_dock_right(right);
                apply_window_geometry(&win, &dock);
            }
        });
    }
    {
        let dock = dock.clone();
        let store = store.clone();
        app.on_drag_end(move || {
            let mut st = dock.borrow_mut();
            st.dragging = false;
            store.set_meta("dock_right", if st.dock_right { "1" } else { "0" });
            store.set_meta("dock_y_phys", &st.dock_y_phys.to_string());
        });
    }

    app.run()?;
    Ok(())
}

fn expand_window(app: &AppWindow, dock: &Rc<RefCell<DockState>>, hold_until_hover: bool) {
    let mut st = dock.borrow_mut();
    st.tucked = false;
    st.hover_since = None;
    st.leave_since = None;
    if hold_until_hover && !st.pinned {
        st.startup_hold = true;
    }
    drop(st);
    app.set_tucked(false);
    apply_window_geometry(app, dock);
    apply_tool_window_style("todoru");
}

fn format_date_label(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%m-%d").to_string())
        .unwrap_or_else(|| "----".to_string())
}

fn refresh_items_only(app: &AppWindow, store: &LocalStore, completing: &HashSet<String>) {
    let items = store.list_visible();
    let mut active = Vec::new();
    let mut completed_raw: Vec<TodoItem> = Vec::new();

    for t in items {
        if t.done {
            completed_raw.push(t);
        } else {
            let is_comp = completing.contains(&t.id);
            active.push(UiTodo {
                id: SharedString::from(t.id),
                title: SharedString::from(t.title),
                done: false,
                completing: is_comp,
                priority: t.priority as i32,
            });
        }
    }

    // Group completed todos by local completion date (newest first)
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
                date_label: SharedString::from(&d),
                id: SharedString::new(),
                title: SharedString::new(),
            });
            last_date = d;
        }
        completed_rows.push(UiCompletedRow {
            is_header: false,
            date_label: SharedString::new(),
            id: SharedString::from(&t.id),
            title: SharedString::from(&t.title),
        });
    }

    app.set_completed_count(completed_raw.len() as i32);
    app.set_active_items(ModelRc::new(VecModel::from(active)));
    app.set_completed_rows(ModelRc::new(VecModel::from(completed_rows)));
}

fn refresh_ui(
    app: &AppWindow,
    store: &LocalStore,
    dock: &Rc<RefCell<DockState>>,
    completing: &Rc<RefCell<HashSet<String>>>,
) {
    refresh_items_only(app, store, &completing.borrow());
    apply_window_geometry(app, dock);
}

fn apply_window_geometry(app: &AppWindow, dock: &Rc<RefCell<DockState>>) {
    let work = get_work_area();
    let scale = app.window().scale_factor().max(1.0);
    let st = dock.borrow();

    if st.tucked {
        let w_phys = (TUCKED_W * scale).round() as u32;
        let h_phys = (TUCKED_H * scale).round() as u32;
        let x_phys = if st.dock_right {
            work.left + work.width - w_phys as i32
        } else {
            work.left
        };
        let y_phys = st
            .dock_y_phys
            .clamp(work.top + 12, (work.top + work.height - h_phys as i32 - 12).max(work.top + 12));
        app.window().set_size(PhysicalSize::new(w_phys, h_phys));
        app.window()
            .set_position(PhysicalPosition::new(x_phys, y_phys));
    } else {
        let work_h_logical = work.height as f32 / scale;
        // Cap expanded card height at 50% of screen work-area height (scrolls internally beyond that)
        let max_h_logical = (work_h_logical * 0.50).max(220.0);

        let h_logical: f32 = if app.get_settings_open() {
            246.0
        } else {
            let active_n = app.get_active_items().row_count() as f32;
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
                        comp_h += if r.is_header { 19.0 } else { 27.0 };
                    }
                }
            }
            let raw = 76.0 + active_n * 33.0 + fold_h + comp_h;
            raw.clamp(98.0, max_h_logical)
        };

        let w_phys = (EXPANDED_W * scale).round() as u32;
        let h_phys = (h_logical * scale).round() as u32;
        let margin_phys = (6.0 * scale).round() as i32;
        let x_phys = if st.dock_right {
            work.left + work.width - w_phys as i32 - margin_phys
        } else {
            work.left + margin_phys
        };
        let y_phys = st.dock_y_phys.clamp(
            work.top + 8,
            (work.top + work.height - h_phys as i32 - 8).max(work.top + 8),
        );
        app.window().set_size(PhysicalSize::new(w_phys, h_phys));
        app.window()
            .set_position(PhysicalPosition::new(x_phys, y_phys));
    }
}

fn make_tray_icon() -> Icon {
    let size = 16u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let r = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if r <= 6.5 {
                if r >= 4.7 {
                    rgba[idx..idx + 4].copy_from_slice(&[230, 232, 236, 235]);
                } else {
                    rgba[idx..idx + 4].copy_from_slice(&[20, 22, 26, 220]);
                }
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("tray icon")
}
