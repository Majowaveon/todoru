#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod platform;
mod store;
mod sync;

use crate::platform::{
    apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos, get_work_area,
};
use crate::store::{LocalStore, OutboxOp};
use crate::sync::{SyncCommand, spawn_sync_worker};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use slint::{
    ComponentHandle, LogicalPosition, LogicalSize, Model, ModelRc, SharedString, Timer, TimerMode,
    VecModel,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use todoru_core::{
    ClientConfig, ConnectionUri, TodoItem, UpdateTodoRequest, new_id, now_ms,
    parse_priority_prefix,
};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIconBuilder};

slint::include_modules!();

const TUCKED_W: f32 = 10.0;
const TUCKED_H: f32 = 84.0;
const EXPANDED_W: f32 = 276.0;
const HOVER_OPEN_MS: u64 = 120;
const LEAVE_CLOSE_MS: u64 = 350;

#[derive(Debug)]
struct DockState {
    dock_right: bool,
    dock_y: f32,
    tucked: bool,
    pinned: bool,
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
    let saved_y: f32 = store
        .get_meta("dock_y")
        .and_then(|v| v.parse().ok())
        .unwrap_or(work.top as f32 + work.height as f32 * 0.22);
    let saved_pinned = store
        .get_meta("pinned")
        .map(|v| v == "1")
        .unwrap_or(false);

    let needs_setup = cfg.is_none();
    if let Some(c) = &cfg {
        app.set_cfg_uri(SharedString::from(c.connection_uri()));
        app.set_cfg_ca_cert(SharedString::from(c.ca_cert.clone().unwrap_or_default()));
    }

    let dock = Rc::new(RefCell::new(DockState {
        dock_right: saved_right,
        dock_y: saved_y,
        tucked: !saved_pinned && !needs_setup,
        pinned: saved_pinned,
        hover_since: None,
        leave_since: None,
        dragging: false,
    }));

    app.set_dock_right(saved_right);
    app.set_pinned(saved_pinned);
    app.set_settings_open(needs_setup);
    app.set_tucked(dock.borrow().tucked);

    refresh_ui(&app, &store, &dock);
    apply_window_geometry(&app, &dock);

    // Sync worker
    let weak_for_sync = app.as_weak();
    let store_for_sync = store.clone();
    let dock_for_sync_flag = Rc::new(RefCell::new(()));
    let _ = dock_for_sync_flag;
    let sync_tx = spawn_sync_worker(
        store.clone(),
        cfg,
        Arc::new(move |is_offline| {
            let weak = weak_for_sync.clone();
            let store_c = store_for_sync.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    win.set_offline(is_offline);
                    refresh_items_only(&win, &store_c);
                }
            });
        }),
    );

    // Apply Win32 WS_EX_TOOLWINDOW & TOPMOST right after window creation
    let init_timer = Timer::default();
    init_timer.start(TimerMode::SingleShot, Duration::from_millis(60), move || {
        apply_tool_window_style("todoru");
    });

    // Edge hover/leave poll timer (lightweight 60ms ONLY while hovering/expanded; zero work when idle tucked!)
    let weak_poll = app.as_weak();
    let dock_poll = dock.clone();
    let poll_timer = Timer::default();
    poll_timer.start(TimerMode::Repeated, Duration::from_millis(60), move || {
        let Some(win) = weak_poll.upgrade() else {
            return;
        };
        let mut st = dock_poll.borrow_mut();

        // When tucked and not hovering, do nothing (zero work)
        if st.tucked {
            if let Some(since) = st.hover_since {
                let scale = win.window().scale_factor();
                if let Some((cx, cy)) = get_cursor_pos() {
                    let pos = win.window().position();
                    let sz = win.window().size();
                    let inside = cx >= pos.x - 4
                        && cx <= pos.x + sz.width as i32 + 4
                        && cy >= pos.y - 4
                        && cy <= pos.y + sz.height as i32 + 4;
                    if !inside {
                        st.hover_since = None;
                        return;
                    }
                }
                let _ = scale;
                if since.elapsed() >= Duration::from_millis(HOVER_OPEN_MS) {
                    st.hover_since = None;
                    st.tucked = false;
                    st.leave_since = None;
                    drop(st);
                    win.set_tucked(false);
                    apply_window_geometry(&win, &dock_poll);
                    apply_tool_window_style("todoru");
                }
            }
            return;
        }

        // Expanded: auto-tuck when cursor leaves window (unless pinned/editing/settings/dragging)
        if st.pinned || st.dragging || win.get_settings_open() || !win.get_editing_id().is_empty() {
            st.leave_since = None;
            return;
        }

        if let Some((cx, cy)) = get_cursor_pos() {
            let pos = win.window().position();
            let sz = win.window().size();
            let pad = 8;
            let inside = cx >= pos.x - pad
                && cx <= pos.x + sz.width as i32 + pad
                && cy >= pos.y - pad
                && cy <= pos.y + sz.height as i32 + pad;
            if inside {
                st.leave_since = None;
            } else {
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
            }
        }
    });

    // Global hotkey Alt+Space to pop open and focus input
    let _hk_manager = GlobalHotKeyManager::new().ok();
    let hotkey = HotKey::new(Some(Modifiers::ALT), Code::Space);
    if let Some(mgr) = &_hk_manager {
        let _ = mgr.register(hotkey);
    }

    // Minimal system tray (Toggle / Pin / Quit)
    let tray_menu = Menu::new();
    let mi_toggle = MenuItem::new("Toggle", true, None);
    let mi_pin = MenuItem::new("Pin", true, None);
    let mi_quit = MenuItem::new("Quit", true, None);
    let id_toggle = mi_toggle.id().clone();
    let id_pin = mi_pin.id().clone();
    let id_quit = mi_quit.id().clone();
    let _ = tray_menu.append_items(&[&mi_toggle, &mi_pin, &mi_quit]);

    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("todoru")
        .with_icon(make_tray_icon())
        .build()
        .ok();

    let weak_hk = app.as_weak();
    let dock_hk = dock.clone();
    let store_hk = store.clone();
    let event_timer = Timer::default();
    event_timer.start(TimerMode::Repeated, Duration::from_millis(80), move || {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.id == hotkey.id() {
                if let Some(win) = weak_hk.upgrade() {
                    let mut st = dock_hk.borrow_mut();
                    st.tucked = false;
                    st.hover_since = None;
                    st.leave_since = None;
                    drop(st);
                    win.set_tucked(false);
                    apply_window_geometry(&win, &dock_hk);
                    win.invoke_focus_input();
                }
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == id_quit {
                let _ = slint::quit_event_loop();
            } else if ev.id == id_toggle {
                if let Some(win) = weak_hk.upgrade() {
                    let mut st = dock_hk.borrow_mut();
                    st.tucked = !st.tucked;
                    let now_tucked = st.tucked;
                    drop(st);
                    win.set_tucked(now_tucked);
                    apply_window_geometry(&win, &dock_hk);
                    if !now_tucked {
                        win.invoke_focus_input();
                    }
                }
            } else if ev.id == id_pin {
                if let Some(win) = weak_hk.upgrade() {
                    let mut st = dock_hk.borrow_mut();
                    st.pinned = !st.pinned;
                    let pinned = st.pinned;
                    if pinned {
                        st.tucked = false;
                    }
                    drop(st);
                    store_hk.set_meta("pinned", if pinned { "1" } else { "0" });
                    win.set_pinned(pinned);
                    win.set_tucked(false);
                    apply_window_geometry(&win, &dock_hk);
                }
            }
        }
    });

    // ==================== UI CALLBACKS ====================

    {
        let dock = dock.clone();
        app.on_capsule_hovered(move || {
            let mut st = dock.borrow_mut();
            if st.tucked && st.hover_since.is_none() {
                st.hover_since = Some(Instant::now());
            }
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_capsule_clicked(move || {
            if let Some(win) = weak.upgrade() {
                let mut st = dock.borrow_mut();
                st.tucked = false;
                st.hover_since = None;
                st.leave_since = None;
                drop(st);
                win.set_tucked(false);
                apply_window_geometry(&win, &dock);
                win.invoke_focus_input();
            }
        });
    }

    {
        let dock = dock.clone();
        app.on_panel_pointer_moved(move || {
            dock.borrow_mut().leave_since = None;
        });
    }

    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_request_tuck(move || {
            if let Some(win) = weak.upgrade() {
                let mut st = dock.borrow_mut();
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
        app.on_toggle_pin(move || {
            if let Some(win) = weak.upgrade() {
                let mut st = dock.borrow_mut();
                st.pinned = !st.pinned;
                let pinned = st.pinned;
                drop(st);
                store.set_meta("pinned", if pinned { "1" } else { "0" });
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

    // Submit new todo (optimistic local insert + async server push)
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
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
                deleted: false,
            };
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Create { item });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock);
            }
        });
    }

    // Toggle done
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let sync_tx = sync_tx.clone();
        app.on_toggle_done(move |id| {
            let Some(mut item) = store.get_todo(id.as_str()) else {
                return;
            };
            item.done = !item.done;
            item.updated_at = now_ms().max(item.updated_at + 1);
            store.upsert_todo(&item);
            store.push_outbox(&OutboxOp::Update {
                id: item.id.clone(),
                req: UpdateTodoRequest {
                    done: Some(item.done),
                    updated_at: Some(item.updated_at),
                    ..Default::default()
                },
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock);
            }
        });
    }

    // Cycle priority 0 -> 1 -> 2 -> 0
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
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
                refresh_ui(&win, &store, &dock);
            }
        });
    }

    // Delete
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
        let sync_tx = sync_tx.clone();
        app.on_delete_item(move |id| {
            store.mark_deleted(id.as_str(), now_ms());
            store.push_outbox(&OutboxOp::Delete {
                id: id.to_string(),
            });
            let _ = sync_tx.send(SyncCommand::FlushAndSync);
            if let Some(win) = weak.upgrade() {
                refresh_ui(&win, &store, &dock);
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
                    refresh_ui(&win, &store, &dock);
                }
            }
        });
    }

    // Save config
    {
        let weak = app.as_weak();
        let store = store.clone();
        let dock = dock.clone();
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
            win.set_settings_open(false);
            refresh_ui(&win, &store, &dock);
        });
    }

    // Copy current URI to clipboard
    {
        let weak = app.as_weak();
        app.on_copy_uri(move || {
            if let Some(win) = weak.upgrade() {
                let uri = win.get_cfg_uri().to_string();
                if !uri.is_empty() {
                    copy_text_to_clipboard(&uri);
                }
            }
        });
    }

    // Drag vertically along edge / flip screen edge
    {
        let weak = app.as_weak();
        let dock = dock.clone();
        app.on_drag_delta(move |_dx, dy| {
            if let Some(win) = weak.upgrade() {
                let work = get_work_area();
                let mut st = dock.borrow_mut();
                st.dragging = true;
                st.dock_y = (st.dock_y + dy).clamp(
                    work.top as f32 + 16.0,
                    (work.top + work.height) as f32 - 140.0,
                );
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
            store.set_meta("dock_y", &format!("{:.0}", st.dock_y));
        });
    }

    app.run()?;
    Ok(())
}

fn refresh_items_only(app: &AppWindow, store: &LocalStore) {
    let items = store.list_visible();
    let mut active = Vec::new();
    let mut completed = Vec::new();
    let mut has_urgent = false;

    for t in items {
        let ui = UiTodo {
            id: SharedString::from(t.id),
            title: SharedString::from(t.title),
            done: t.done,
            priority: t.priority as i32,
        };
        if t.done {
            completed.push(ui);
        } else {
            if t.priority >= 2 {
                has_urgent = true;
            }
            active.push(ui);
        }
    }

    app.set_has_active(!active.is_empty());
    app.set_has_urgent(has_urgent);
    app.set_completed_count(completed.len() as i32);
    app.set_active_items(ModelRc::new(VecModel::from(active)));
    app.set_completed_items(ModelRc::new(VecModel::from(completed)));
}

fn refresh_ui(app: &AppWindow, store: &LocalStore, dock: &Rc<RefCell<DockState>>) {
    refresh_items_only(app, store);
    apply_window_geometry(app, dock);
}

fn apply_window_geometry(app: &AppWindow, dock: &Rc<RefCell<DockState>>) {
    let work = get_work_area();
    let scale = app.window().scale_factor().max(1.0);
    let work_left = work.left as f32 / scale;
    let work_top = work.top as f32 / scale;
    let work_w = work.width as f32 / scale;
    let work_h = work.height as f32 / scale;

    let st = dock.borrow();
    if st.tucked {
        let x = if st.dock_right {
            work_left + work_w - TUCKED_W
        } else {
            work_left
        };
        let y = st
            .dock_y
            .clamp(work_top + 12.0, work_top + work_h - TUCKED_H - 12.0);
        app.window()
            .set_size(LogicalSize::new(TUCKED_W, TUCKED_H));
        app.window().set_position(LogicalPosition::new(x, y));
    } else {
        let h = if app.get_settings_open() {
            136.0
        } else {
            let active_n = app.get_active_items().row_count() as f32;
            let comp_n = if app.get_show_completed() {
                app.get_completed_items().row_count() as f32
            } else {
                0.0
            };
            let fold_h = if app.get_completed_count() > 0 {
                12.0
            } else {
                0.0
            };
            let raw: f32 = 74.0 + active_n * 31.0 + comp_n * 27.0 + fold_h;
            raw.clamp(92.0, (work_h * 0.62).max(200.0))
        };

        let margin = 6.0;
        let x = if st.dock_right {
            work_left + work_w - EXPANDED_W - margin
        } else {
            work_left + margin
        };
        let y = st
            .dock_y
            .clamp(work_top + 8.0, (work_top + work_h - h - 8.0).max(work_top + 8.0));
        app.window().set_size(LogicalSize::new(EXPANDED_W, h));
        app.window().set_position(LogicalPosition::new(x, y));
    }
}

fn make_tray_icon() -> Icon {
    // 16x16 minimal dark translucent circle with soft highlight (no external asset files needed)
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
