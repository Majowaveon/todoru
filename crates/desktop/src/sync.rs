use crate::store::{LocalStore, OutboxOp};
use futures_util::StreamExt;
use reqwest::{Certificate, Client};
use std::sync::Arc;
use std::time::Duration;
use todoru_core::{
    BootstrapRequest, BootstrapResponse, ClientConfig, CreatePageRequest, CreateTodoRequest,
    DEFAULT_SERVER_URL, PageItem, SseEvent, SyncResponse, TodoItem,
};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum SyncStatus {
    Synced,
    Unsynced(String),
}

#[derive(Debug)]
pub enum SyncCommand {
    FlushAndSync,
    ForceFullSync,
    ReloadConfig(ClientConfig),
}

pub fn spawn_sync_worker(
    store: LocalStore,
    initial_cfg: Option<ClientConfig>,
    on_change: Arc<dyn Fn(SyncStatus) + Send + Sync>,
    on_bootstrapped: Arc<dyn Fn(ClientConfig) + Send + Sync>,
) -> mpsc::UnboundedSender<SyncCommand> {
    let (tx, mut rx) = mpsc::unbounded_channel::<SyncCommand>();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");

        rt.block_on(async move {
            let mut cfg_opt = initial_cfg;
            let mut backoff_secs = 2u64;
            let mut need_full_reconcile = true;

            loop {
                let Some(cfg) = cfg_opt.clone() else {
                    if !DEFAULT_SERVER_URL.is_empty() {
                        on_change(SyncStatus::Unsynced("正在自动申请初始 Token...".into()));
                        match bootstrap_account(DEFAULT_SERVER_URL).await {
                            Ok(new_cfg) => {
                                let _ = new_cfg.save();
                                on_bootstrapped(new_cfg.clone());
                                cfg_opt = Some(new_cfg);
                                backoff_secs = 2;
                                need_full_reconcile = true;
                                continue;
                            }
                            Err(reason) => {
                                on_change(SyncStatus::Unsynced(reason));
                                tokio::select! {
                                    cmd = rx.recv() => match cmd {
                                        Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                            cfg_opt = Some(new_cfg);
                                            backoff_secs = 2;
                                            need_full_reconcile = true;
                                        }
                                        Some(SyncCommand::FlushAndSync) | Some(SyncCommand::ForceFullSync) => {
                                            backoff_secs = 2;
                                        }
                                        None => break,
                                    },
                                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                                        backoff_secs = (backoff_secs * 2).min(30);
                                    }
                                }
                                continue;
                            }
                        }
                    }

                    on_change(SyncStatus::Unsynced("未配置 Token".into()));
                    match rx.recv().await {
                        Some(SyncCommand::ReloadConfig(new_cfg)) => {
                            cfg_opt = Some(new_cfg);
                            backoff_secs = 2;
                            need_full_reconcile = true;
                        }
                        Some(SyncCommand::FlushAndSync) | Some(SyncCommand::ForceFullSync) => {}
                        None => break,
                    }
                    continue;
                };

                let client = match build_client(&cfg) {
                    Ok(c) => c,
                    Err(e) => {
                        on_change(SyncStatus::Unsynced(format!("CA证书/客户端错误: {e}")));
                        tokio::select! {
                            cmd = rx.recv() => match cmd {
                                Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                    cfg_opt = Some(new_cfg);
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::FlushAndSync) | Some(SyncCommand::ForceFullSync) => {}
                                None => break,
                            },
                            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        }
                        continue;
                    }
                };

                // 1. Flush outbox & reconcile (full on startup/schema-upgrade/manual refresh; 60s-overlap delta otherwise)
                let sync_res = async {
                    flush_outbox(&client, &cfg, &store).await?;
                    delta_sync(&client, &cfg, &store, need_full_reconcile).await
                }
                .await;

                if let Err(reason) = sync_res {
                    on_change(SyncStatus::Unsynced(reason));
                    tokio::select! {
                        cmd = rx.recv() => match cmd {
                            Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                cfg_opt = Some(new_cfg);
                                backoff_secs = 2;
                                need_full_reconcile = true;
                            }
                            Some(SyncCommand::ForceFullSync) => {
                                backoff_secs = 2;
                                need_full_reconcile = true;
                            }
                            Some(SyncCommand::FlushAndSync) => {
                                backoff_secs = 2;
                            }
                            None => break,
                        },
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                            backoff_secs = (backoff_secs * 2).min(30);
                        }
                    }
                    continue;
                }

                need_full_reconcile = false;
                backoff_secs = 2;
                on_change(SyncStatus::Synced);

                // 2. Open SSE stream (15s handshake timeout, no total stream timeout, plus 70s idle watchdog)
                let sse_fut = client
                    .get(format!("{}/api/events", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .send();
                let sse_resp = tokio::time::timeout(Duration::from_secs(15), sse_fut).await;

                let resp = match sse_resp {
                    Ok(Ok(r)) if r.status().is_success() => r,
                    Ok(Ok(r)) => {
                        on_change(SyncStatus::Unsynced(http_err_reason(r.status().as_u16())));
                        tokio::select! {
                            cmd = rx.recv() => match cmd {
                                Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                    cfg_opt = Some(new_cfg);
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::ForceFullSync) => {
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::FlushAndSync) => {
                                    backoff_secs = 2;
                                }
                                None => break,
                            },
                            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                                backoff_secs = (backoff_secs * 2).min(30);
                            }
                        }
                        continue;
                    }
                    Ok(Err(e)) => {
                        on_change(SyncStatus::Unsynced(net_err_reason(&e)));
                        tokio::select! {
                            cmd = rx.recv() => match cmd {
                                Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                    cfg_opt = Some(new_cfg);
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::ForceFullSync) => {
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::FlushAndSync) => {
                                    backoff_secs = 2;
                                }
                                None => break,
                            },
                            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                                backoff_secs = (backoff_secs * 2).min(30);
                            }
                        }
                        continue;
                    }
                    Err(_) => {
                        on_change(SyncStatus::Unsynced("长连接握手超时，正在重试".into()));
                        tokio::select! {
                            cmd = rx.recv() => match cmd {
                                Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                    cfg_opt = Some(new_cfg);
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::ForceFullSync) => {
                                    backoff_secs = 2;
                                    need_full_reconcile = true;
                                }
                                Some(SyncCommand::FlushAndSync) => {
                                    backoff_secs = 2;
                                }
                                None => break,
                            },
                            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                                backoff_secs = (backoff_secs * 2).min(30);
                            }
                        }
                        continue;
                    }
                };

                on_change(SyncStatus::Synced);
                let mut stream = resp.bytes_stream();
                let mut buf = String::new();

                loop {
                    tokio::select! {
                        cmd = rx.recv() => match cmd {
                            Some(SyncCommand::FlushAndSync) => {
                                let res = async {
                                    flush_outbox(&client, &cfg, &store).await?;
                                    delta_sync(&client, &cfg, &store, false).await
                                }
                                .await;
                                match res {
                                    Ok(()) => on_change(SyncStatus::Synced),
                                    Err(reason) => {
                                        on_change(SyncStatus::Unsynced(reason));
                                        break;
                                    }
                                }
                            }
                            Some(SyncCommand::ForceFullSync) => {
                                let res = async {
                                    flush_outbox(&client, &cfg, &store).await?;
                                    delta_sync(&client, &cfg, &store, true).await
                                }
                                .await;
                                match res {
                                    Ok(()) => on_change(SyncStatus::Synced),
                                    Err(reason) => {
                                        on_change(SyncStatus::Unsynced(reason));
                                        break;
                                    }
                                }
                            }
                            Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                cfg_opt = Some(new_cfg);
                                need_full_reconcile = true;
                                break;
                            }
                            None => return,
                        },
                        // Server sends `: ping` every 25s; if 70s pass with 0 bytes, treat connection as half-open & reconnect
                        chunk_res = tokio::time::timeout(Duration::from_secs(70), stream.next()) => {
                            match chunk_res {
                                Ok(Some(Ok(bytes))) => {
                                    buf.push_str(&String::from_utf8_lossy(&bytes));
                                    while let Some(pos) = buf.find("\n\n") {
                                        let frame = buf[..pos].to_string();
                                        buf.drain(..pos + 2);
                                        if handle_sse_frame(&frame, &store) {
                                            on_change(SyncStatus::Synced);
                                        }
                                    }
                                }
                                Ok(Some(Err(_))) | Ok(None) | Err(_) => {
                                    on_change(SyncStatus::Unsynced("连接断开，正在重连".into()));
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        });
    });

    tx
}

async fn bootstrap_account(server_url: &str) -> Result<ClientConfig, String> {
    let dummy = ClientConfig {
        server_url: server_url.to_string(),
        token: String::new(),
        ca_cert: None,
    };
    let client = build_client(&dummy)?;
    let resp = client
        .post(format!("{}/api/bootstrap", server_url.trim_end_matches('/')))
        .timeout(Duration::from_secs(15))
        .json(&BootstrapRequest {
            label: Some("desktop".to_string()),
        })
        .send()
        .await
        .map_err(|e| net_err_reason(&e))?;
    if !resp.status().is_success() {
        return Err(http_err_reason(resp.status().as_u16()));
    }
    let data = resp
        .json::<BootstrapResponse>()
        .await
        .map_err(|_| "服务器返回数据格式异常".to_string())?;
    Ok(ClientConfig {
        server_url: server_url.trim_end_matches('/').to_string(),
        token: data.token,
        ca_cert: None,
    })
}

fn build_client(cfg: &ClientConfig) -> Result<Client, String> {
    let mut builder = Client::builder()
        .user_agent(format!("todoru-desktop/{}", todoru_core::BUILD_VERSION))
        .connect_timeout(Duration::from_secs(8));
    if !todoru_core::EMBEDDED_CA_PEM.trim().is_empty() {
        if let Ok(cert) = Certificate::from_pem(todoru_core::EMBEDDED_CA_PEM.as_bytes()) {
            builder = builder.add_root_certificate(cert);
        }
    }
    if let Some(ca_path) = &cfg.ca_cert {
        if !ca_path.trim().is_empty() {
            let pem = std::fs::read(ca_path.trim()).map_err(|_| "找不到 CA 证书文件".to_string())?;
            let cert = Certificate::from_pem(&pem).map_err(|_| "CA 证书格式无效".to_string())?;
            builder = builder.add_root_certificate(cert);
        }
    }
    builder.build().map_err(|e| e.to_string())
}

fn http_err_reason(code: u16) -> String {
    match code {
        401 | 403 => format!("Token 无效或已失效 (HTTP {code})"),
        404 => "服务器路径错误 (HTTP 404)".into(),
        500..=599 => format!("服务端异常 (HTTP {code})"),
        _ => format!("请求失败 (HTTP {code})"),
    }
}

fn net_err_reason(e: &reqwest::Error) -> String {
    let s = e.to_string().to_lowercase();
    if s.contains("certificate") || s.contains("tls") || s.contains("ssl") || s.contains("unknownissuer") {
        "TLS 证书校验失败（请检查 CA 证书路径）".into()
    } else if e.is_timeout() {
        "连接超时".into()
    } else if e.is_connect() {
        "无法连接服务器（请检查网络/地址）".into()
    } else {
        "网络请求失败".into()
    }
}

async fn flush_outbox(client: &Client, cfg: &ClientConfig, store: &LocalStore) -> Result<(), String> {
    let entries = store.peek_outbox();
    for entry in entries {
        match entry.op {
            OutboxOp::Create { item } => {
                let req = CreateTodoRequest {
                    id: Some(item.id.clone()),
                    title: item.title.clone(),
                    priority: item.priority,
                    sort_order: Some(item.sort_order),
                    parent_id: item.parent_id.clone(),
                    page_id: item.page_id.clone(),
                    updated_at: Some(item.updated_at),
                };
                let resp = client
                    .post(format!("{}/api/todos", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .json(&req)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() {
                    if let Ok(saved) = resp.json::<TodoItem>().await {
                        store.upsert_todo(&saved);
                    }
                    store.pop_outbox(entry.seq);
                } else if resp.status().as_u16() == 400 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
            OutboxOp::Update { id, req } => {
                let resp = client
                    .patch(format!("{}/api/todos/{id}", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .json(&req)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() {
                    if let Ok(saved) = resp.json::<TodoItem>().await {
                        store.upsert_todo(&saved);
                    }
                    store.pop_outbox(entry.seq);
                } else if resp.status().as_u16() == 404 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
            OutboxOp::Delete { id } => {
                let resp = client
                    .delete(format!("{}/api/todos/{id}", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() || resp.status().as_u16() == 404 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
            OutboxOp::PageCreate { page } => {
                let req = CreatePageRequest {
                    id: Some(page.id.clone()),
                    name: page.name.clone(),
                    sort_order: Some(page.sort_order),
                    updated_at: Some(page.updated_at),
                };
                let resp = client
                    .post(format!("{}/api/pages", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .json(&req)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() {
                    if let Ok(saved) = resp.json::<PageItem>().await {
                        store.upsert_page(&saved);
                    }
                    store.pop_outbox(entry.seq);
                } else if resp.status().as_u16() == 400 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
            OutboxOp::PageUpdate { id, req } => {
                let resp = client
                    .patch(format!("{}/api/pages/{id}", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .json(&req)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() {
                    if let Ok(saved) = resp.json::<PageItem>().await {
                        store.upsert_page(&saved);
                    }
                    store.pop_outbox(entry.seq);
                } else if resp.status().as_u16() == 404 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
            OutboxOp::PageDelete { id, delete_todos } => {
                let mode = if delete_todos {
                    "delete_todos"
                } else {
                    "move_to_default"
                };
                let resp = client
                    .delete(format!("{}/api/pages/{id}?mode={mode}", cfg.server_url))
                    .timeout(Duration::from_secs(15))
                    .bearer_auth(&cfg.token)
                    .send()
                    .await
                    .map_err(|e| net_err_reason(&e))?;
                if resp.status().is_success() || resp.status().as_u16() == 404 {
                    store.pop_outbox(entry.seq);
                } else {
                    return Err(http_err_reason(resp.status().as_u16()));
                }
            }
        }
    }
    Ok(())
}

async fn delta_sync(
    client: &Client,
    cfg: &ClientConfig,
    store: &LocalStore,
    force_full: bool,
) -> Result<(), String> {
    let url = if force_full {
        format!("{}/api/todos?include_deleted=true", cfg.server_url)
    } else {
        match store.last_sync_ms() {
            Some(since) => {
                // Subtract 60s safety overlap window so minor device clock skew never skips items
                let safe_since = since.saturating_sub(60_000);
                format!(
                    "{}/api/todos?since={safe_since}&include_deleted=true",
                    cfg.server_url
                )
            }
            None => format!("{}/api/todos?include_deleted=true", cfg.server_url),
        }
    };
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(15))
        .bearer_auth(&cfg.token)
        .send()
        .await
        .map_err(|e| net_err_reason(&e))?;
    if !resp.status().is_success() {
        return Err(http_err_reason(resp.status().as_u16()));
    }
    let sync = resp
        .json::<SyncResponse>()
        .await
        .map_err(|_| "服务器返回数据格式异常".to_string())?;
    for page in sync.pages {
        store.upsert_page(&page);
    }
    for item in sync.items {
        store.upsert_todo(&item);
    }
    store.set_last_sync_ms(sync.server_time);
    Ok(())
}

fn handle_sse_frame(frame: &str, store: &LocalStore) -> bool {
    let mut data_lines = Vec::new();
    for line in frame.lines() {
        if let Some(d) = line.strip_prefix("data:") {
            data_lines.push(d.trim());
        }
    }
    if data_lines.is_empty() {
        return false;
    }
    let payload = data_lines.join("\n");
    let Ok(evt) = serde_json::from_str::<SseEvent>(&payload) else {
        return false;
    };
    match evt {
        SseEvent::Upsert { item } => {
            store.upsert_todo(&item);
            store.set_last_sync_ms(item.updated_at);
            true
        }
        SseEvent::Delete { id, updated_at } => {
            store.mark_deleted(&id, updated_at);
            store.set_last_sync_ms(updated_at);
            true
        }
        SseEvent::PageUpsert { page } => {
            let ts = page.updated_at;
            store.upsert_page(&page);
            store.set_last_sync_ms(ts);
            true
        }
        SseEvent::PageDelete { id, updated_at } => {
            store.mark_page_deleted_only(&id, updated_at);
            store.set_last_sync_ms(updated_at);
            true
        }
    }
}
