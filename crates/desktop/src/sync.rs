use crate::store::{LocalStore, OutboxOp};
use futures_util::StreamExt;
use reqwest::{Certificate, Client};
use std::sync::Arc;
use std::time::Duration;
use todoru_core::{ClientConfig, CreateTodoRequest, SseEvent, SyncResponse, TodoItem};
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum SyncCommand {
    FlushAndSync,
    ReloadConfig(ClientConfig),
}

pub fn spawn_sync_worker(
    store: LocalStore,
    initial_cfg: Option<ClientConfig>,
    on_change: Arc<dyn Fn(bool) + Send + Sync>,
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

            loop {
                let Some(cfg) = cfg_opt.clone() else {
                    on_change(true);
                    match rx.recv().await {
                        Some(SyncCommand::ReloadConfig(new_cfg)) => {
                            cfg_opt = Some(new_cfg);
                            backoff_secs = 2;
                        }
                        Some(SyncCommand::FlushAndSync) => {}
                        None => break,
                    }
                    continue;
                };

                let client = match build_client(&cfg) {
                    Ok(c) => c,
                    Err(_) => {
                        on_change(true);
                        tokio::select! {
                            cmd = rx.recv() => match cmd {
                                Some(SyncCommand::ReloadConfig(new_cfg)) => cfg_opt = Some(new_cfg),
                                Some(SyncCommand::FlushAndSync) => {}
                                None => break,
                            },
                            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        }
                        continue;
                    }
                };

                // 1. Flush outbox & delta sync
                let ok = flush_outbox(&client, &cfg, &store).await
                    && delta_sync(&client, &cfg, &store).await;
                on_change(!ok);

                if !ok {
                    tokio::select! {
                        cmd = rx.recv() => match cmd {
                            Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                cfg_opt = Some(new_cfg);
                                backoff_secs = 2;
                            }
                            Some(SyncCommand::FlushAndSync) => {}
                            None => break,
                        },
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                            backoff_secs = (backoff_secs * 2).min(30);
                        }
                    }
                    continue;
                }

                backoff_secs = 2;

                // 2. Open SSE stream and concurrently handle outgoing local mutations
                let sse_resp = client
                    .get(format!("{}/api/events", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .send()
                    .await;

                let Ok(resp) = sse_resp else {
                    on_change(true);
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    continue;
                };
                if !resp.status().is_success() {
                    on_change(true);
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    continue;
                }

                on_change(false);
                let mut stream = resp.bytes_stream();
                let mut buf = String::new();

                loop {
                    tokio::select! {
                        cmd = rx.recv() => match cmd {
                            Some(SyncCommand::FlushAndSync) => {
                                let ok = flush_outbox(&client, &cfg, &store).await;
                                on_change(!ok);
                                if !ok {
                                    break;
                                }
                            }
                            Some(SyncCommand::ReloadConfig(new_cfg)) => {
                                cfg_opt = Some(new_cfg);
                                break;
                            }
                            None => return,
                        },
                        chunk = stream.next() => {
                            match chunk {
                                Some(Ok(bytes)) => {
                                    buf.push_str(&String::from_utf8_lossy(&bytes));
                                    while let Some(pos) = buf.find("\n\n") {
                                        let frame = buf[..pos].to_string();
                                        buf.drain(..pos + 2);
                                        if handle_sse_frame(&frame, &store) {
                                            on_change(false);
                                        }
                                    }
                                }
                                Some(Err(_)) | None => {
                                    // SSE disconnected -> reconnect + delta resync
                                    on_change(true);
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

fn build_client(cfg: &ClientConfig) -> Result<Client, Box<dyn std::error::Error>> {
    let mut builder = Client::builder()
        .user_agent("todoru-desktop/0.1")
        .connect_timeout(Duration::from_secs(8));
    if let Some(ca_path) = &cfg.ca_cert {
        if !ca_path.trim().is_empty() {
            let pem = std::fs::read(ca_path.trim())?;
            let cert = Certificate::from_pem(&pem)?;
            builder = builder.add_root_certificate(cert);
        }
    }
    Ok(builder.build()?)
}

async fn flush_outbox(client: &Client, cfg: &ClientConfig, store: &LocalStore) -> bool {
    let entries = store.peek_outbox();
    for entry in entries {
        let ok = match entry.op {
            OutboxOp::Create { item } => {
                let req = CreateTodoRequest {
                    id: Some(item.id.clone()),
                    title: item.title.clone(),
                    priority: item.priority,
                    sort_order: Some(item.sort_order),
                    updated_at: Some(item.updated_at),
                };
                match client
                    .post(format!("{}/api/todos", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .json(&req)
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => {
                        if let Ok(saved) = r.json::<TodoItem>().await {
                            store.upsert_todo(&saved);
                        }
                        true
                    }
                    Ok(r) if r.status().as_u16() == 400 => true, // drop permanently invalid op
                    _ => false,
                }
            }
            OutboxOp::Update { id, req } => match client
                .patch(format!("{}/api/todos/{id}", cfg.server_url))
                .bearer_auth(&cfg.token)
                .json(&req)
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => {
                    if let Ok(saved) = r.json::<TodoItem>().await {
                        store.upsert_todo(&saved);
                    }
                    true
                }
                Ok(r) if r.status().as_u16() == 404 => true,
                _ => false,
            },
            OutboxOp::Delete { id } => match client
                .delete(format!("{}/api/todos/{id}", cfg.server_url))
                .bearer_auth(&cfg.token)
                .send()
                .await
            {
                Ok(r) if r.status().is_success() || r.status().as_u16() == 404 => true,
                _ => false,
            },
        };

        if ok {
            store.pop_outbox(entry.seq);
        } else {
            return false;
        }
    }
    true
}

async fn delta_sync(client: &Client, cfg: &ClientConfig, store: &LocalStore) -> bool {
    let url = match store.last_sync_ms() {
        Some(since) => format!("{}/api/todos?since={since}&include_deleted=true", cfg.server_url),
        None => format!("{}/api/todos", cfg.server_url),
    };
    let Ok(resp) = client.get(url).bearer_auth(&cfg.token).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(sync) = resp.json::<SyncResponse>().await else {
        return false;
    };
    for item in sync.items {
        store.upsert_todo(&item);
    }
    store.set_last_sync_ms(sync.server_time);
    true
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
    }
}
