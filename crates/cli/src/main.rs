use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use reqwest::{Certificate, Client, Proxy, redirect};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;
use todoru_core::{
    BUILD_VERSION, ClientConfig, ConnectionUri, CreatePageRequest, CreateTodoRequest,
    DEFAULT_PROXY_URL, GITHUB_REPO, PageItem, SyncResponse, TodoItem, UpdatePageRequest,
    UpdateTodoRequest, UserProfile, clamp_priority, is_newer_version, lookup_checksum,
    normalize_server_url, now_ms, parse_priority_prefix, parse_release_tag_from_location,
};

#[derive(Debug, Parser)]
#[command(name = "todoru", version = todoru_core::BUILD_VERSION, about = "Minimalist multi-device todo CLI (AI & human friendly)")]
struct Cli {
    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Save server connection credentials (todoru://... or --server & --token)
    Login {
        /// Connection URI in format todoru://https://host#token
        uri: Option<String>,
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        token: Option<String>,
        /// Optional custom CA certificate PEM file for private HTTPS
        #[arg(long)]
        ca_cert: Option<PathBuf>,
    },
    /// Verify connection and print current user
    Whoami,
    /// Print current todoru:// connection URI (for copying to another device)
    Uri,
    /// List todos (default when no subcommand is given)
    #[command(alias = "ls")]
    List {
        /// Include completed todos
        #[arg(short, long)]
        all: bool,
        /// Optional page name (or "默认"/"default") to filter by
        #[arg(long)]
        page: Option<String>,
    },
    /// Manage pages/tabs (list, add, rename, delete)
    #[command(alias = "pages")]
    Page {
        #[command(subcommand)]
        action: Option<PageAction>,
    },
    /// Add a new todo (prefix with ! for high or !! for urgent)
    #[command(alias = "a")]
    Add {
        /// Todo text
        #[arg(required = true)]
        title: Vec<String>,
        /// Explicit priority: 0 (normal), 1 (high), 2 (urgent)
        #[arg(short, long)]
        priority: Option<u8>,
        /// Optional parent todo index (from `todoru list`) or UUID to add as a sub-todo
        #[arg(short = 'P', long)]
        parent: Option<String>,
        /// Optional page name (or UUID)
        #[arg(long)]
        page: Option<String>,
    },
    /// Mark a todo as done (or undone with --undo)
    #[command(alias = "d")]
    Done {
        /// Short index from `todoru list` or full todo UUID
        target: String,
        #[arg(long)]
        undo: bool,
    },
    /// Edit a todo's title, priority, or page
    Edit {
        /// Short index from `todoru list` or full todo UUID
        target: String,
        title: Vec<String>,
        #[arg(short, long)]
        priority: Option<u8>,
        /// Move top-level todo to another page (name, UUID, or "默认"/"default")
        #[arg(long)]
        page: Option<String>,
    },
    /// Delete a todo
    #[command(alias = "rm")]
    Delete {
        /// Short index from `todoru list` or full todo UUID
        target: String,
    },
    /// List recently soft-deleted todos (trash history)
    Trash,
    /// Restore a soft-deleted todo (and its sub-todos if parent) by index from `todoru trash` or UUID prefix
    Restore {
        /// Short index from `todoru trash` or UUID prefix
        target: String,
    },
    /// Stream real-time SSE events from the server
    Watch,
    /// Check GitHub Releases and self-update the todoru CLI binary
    Update {
        /// Only check if a newer version is available without installing
        #[arg(long)]
        check: bool,
        /// Optional HTTP/SOCKS proxy (tries proxy first, automatically falls back to direct)
        #[arg(long, default_value = DEFAULT_PROXY_URL)]
        proxy: String,
    },
}

#[derive(Debug, Subcommand)]
enum PageAction {
    /// List pages
    #[command(alias = "ls")]
    List,
    /// Create a new page
    Add { name: String },
    /// Rename an existing page
    Rename { target: String, name: String },
    /// Delete a page (default moves todos to 默认; pass --delete-todos to delete them too)
    #[command(alias = "rm")]
    Delete {
        target: String,
        #[arg(long)]
        delete_todos: bool,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli).await {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let json = cli.json;
    match cli.command.unwrap_or(Command::List {
        all: false,
        page: None,
    }) {
        Command::Login {
            uri,
            server,
            token,
            ca_cert,
        } => {
            let (server_url, token) = if let Some(raw_uri) = uri {
                let parsed = ConnectionUri::parse(&raw_uri)?;
                (parsed.server_url, parsed.token)
            } else {
                let s = server.ok_or("provide either a todoru:// URI or --server and --token")?;
                let t = token.ok_or("provide --token")?;
                (normalize_server_url(&s)?, t.trim().to_string())
            };

            let ca_cert_str = ca_cert.map(|p| {
                std::fs::canonicalize(&p)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .to_string()
            });

            let cfg = ClientConfig {
                server_url,
                token,
                ca_cert: ca_cert_str,
            };

            let client = build_client(&cfg)?;
            let profile = fetch_me(&client, &cfg).await?;
            let path = cfg.save()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "saved_to": path,
                        "profile": profile,
                    }))?
                );
            } else {
                println!(
                    "Logged in as {} (token: {}) -> {}",
                    profile.name,
                    profile.token_label,
                    path.display()
                );
            }
        }
        Command::Whoami => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let profile = fetch_me(&client, &cfg).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "{} (id={}, token={}, server={})",
                    profile.name, profile.user_id, profile.token_label, cfg.server_url
                );
            }
        }
        Command::Uri => {
            let cfg = load_cfg()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "uri": cfg.connection_uri(),
                        "ca_cert": cfg.ca_cert
                    }))?
                );
            } else {
                println!("{}", cfg.connection_uri());
            }
        }
        Command::List { all, page } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let sync = fetch_todos(&client, &cfg).await?;
            let page_filter: Option<Option<String>> = match page {
                Some(ref p) => Some(resolve_page_ref(&sync.pages, p)?),
                None => None,
            };
            let page_names: std::collections::HashMap<String, String> = sync
                .pages
                .iter()
                .filter(|p| !p.deleted)
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect();
            let all_non_deleted: Vec<TodoItem> = sync
                .items
                .into_iter()
                .filter(|t| !t.deleted)
                .filter(|t| match &page_filter {
                    Some(target_pid) => &t.page_id == target_pid,
                    None => true,
                })
                .collect();

            // Count children per parent (done, total) across all non-deleted items
            let mut sub_counts: std::collections::HashMap<String, (usize, usize)> =
                std::collections::HashMap::new();
            let mut children_by_parent: std::collections::HashMap<String, Vec<TodoItem>> =
                std::collections::HashMap::new();
            let mut top_level: Vec<TodoItem> = Vec::new();
            for item in &all_non_deleted {
                if let Some(pid) = &item.parent_id {
                    let e = sub_counts.entry(pid.clone()).or_insert((0, 0));
                    e.1 += 1;
                    if item.done {
                        e.0 += 1;
                    }
                    if all || !item.done {
                        children_by_parent
                            .entry(pid.clone())
                            .or_default()
                            .push(item.clone());
                    }
                } else if all || !item.done {
                    top_level.push(item.clone());
                }
            }

            // Build ordered display list (parent immediately followed by its children)
            let mut ordered: Vec<(bool, TodoItem)> = Vec::new();
            for p in top_level {
                let pid = p.id.clone();
                ordered.push((false, p));
                if let Some(kids) = children_by_parent.remove(&pid) {
                    for k in kids {
                        ordered.push((true, k));
                    }
                }
            }
            // Any remaining children whose parent is archived (shown when --all is used)
            for (_, kids) in children_by_parent {
                for k in kids {
                    ordered.push((true, k));
                }
            }

            let ordered_items: Vec<TodoItem> = ordered.iter().map(|(_, t)| t.clone()).collect();
            save_index_cache(&ordered_items);

            if json {
                println!("{}", serde_json::to_string_pretty(&ordered_items)?);
            } else if ordered.is_empty() {
                println!("(empty)");
            } else {
                for (i, (is_sub, item)) in ordered.iter().enumerate() {
                    let check = if item.done { "x" } else { " " };
                    let prio = match item.priority {
                        2 => "!! ",
                        1 => "!  ",
                        _ => "   ",
                    };
                    let indent = if *is_sub { "   └─ " } else { "" };
                    let progress = if !*is_sub {
                        sub_counts
                            .get(&item.id)
                            .map(|(d, t)| format!(" [{d}/{t}]"))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let page_tag = if !*is_sub && page_filter.is_none() {
                        item.page_id
                            .as_ref()
                            .and_then(|pid| page_names.get(pid))
                            .map(|name| format!(" ({name})"))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    println!(
                        "{:>2}. {}[{}] {}{}{}{}",
                        i + 1,
                        indent,
                        check,
                        prio,
                        item.title,
                        progress,
                        page_tag
                    );
                }
            }
        }
        Command::Page { action } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            match action.unwrap_or(PageAction::List) {
                PageAction::List => {
                    let sync = fetch_todos(&client, &cfg).await?;
                    let pages: Vec<PageItem> =
                        sync.pages.into_iter().filter(|p| !p.deleted).collect();
                    if json {
                        println!("{}", serde_json::to_string_pretty(&pages)?);
                    } else {
                        println!(" 0. 默认 (built-in)");
                        for (i, p) in pages.iter().enumerate() {
                            println!("{:>2}. {} ({})", i + 1, p.name, p.id);
                        }
                    }
                }
                PageAction::Add { name } => {
                    let req = CreatePageRequest {
                        id: None,
                        name,
                        sort_order: None,
                        updated_at: Some(now_ms()),
                    };
                    let page: PageItem = send_json(
                        client
                            .post(format!("{}/api/pages", cfg.server_url))
                            .bearer_auth(&cfg.token)
                            .json(&req),
                    )
                    .await?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&page)?);
                    } else {
                        println!("+ page {} ({})", page.name, page.id);
                    }
                }
                PageAction::Rename { target, name } => {
                    let sync = fetch_todos(&client, &cfg).await?;
                    let pid = resolve_page_ref(&sync.pages, &target)?
                        .ok_or("cannot rename built-in 默认 page")?;
                    let req = UpdatePageRequest {
                        name: Some(name),
                        sort_order: None,
                        updated_at: Some(now_ms()),
                    };
                    let page: PageItem = send_json(
                        client
                            .patch(format!("{}/api/pages/{pid}", cfg.server_url))
                            .bearer_auth(&cfg.token)
                            .json(&req),
                    )
                    .await?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&page)?);
                    } else {
                        println!("~ page {} ({})", page.name, page.id);
                    }
                }
                PageAction::Delete {
                    target,
                    delete_todos,
                } => {
                    let sync = fetch_todos(&client, &cfg).await?;
                    let pid = resolve_page_ref(&sync.pages, &target)?
                        .ok_or("cannot delete built-in 默认 page")?;
                    let mode = if delete_todos {
                        "delete_todos"
                    } else {
                        "move_to_default"
                    };
                    let resp: serde_json::Value = send_json(
                        client
                            .delete(format!("{}/api/pages/{pid}?mode={mode}", cfg.server_url))
                            .bearer_auth(&cfg.token),
                    )
                    .await?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&resp)?);
                    } else {
                        println!("- page {pid} ({mode})");
                    }
                }
            }
        }
        Command::Add {
            title,
            priority,
            parent,
            page,
        } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let parent_id = match parent {
                Some(p) => Some(resolve_target(&client, &cfg, &p).await?),
                None => None,
            };
            let page_id = match page {
                Some(ref p) => {
                    let sync = fetch_todos(&client, &cfg).await?;
                    resolve_page_ref(&sync.pages, p)?
                }
                None => None,
            };
            let raw = title.join(" ");
            let (parsed_prio, parsed_title) = parse_priority_prefix(&raw);
            let final_prio = priority.map(clamp_priority).unwrap_or(parsed_prio);
            let req = CreateTodoRequest {
                id: None,
                title: parsed_title,
                priority: final_prio,
                sort_order: None,
                parent_id,
                page_id,
                updated_at: Some(now_ms()),
            };
            let item: TodoItem = send_json(
                client
                    .post(format!("{}/api/todos", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .json(&req),
            )
            .await?;

            if json {
                println!("{}", serde_json::to_string_pretty(&item)?);
            } else {
                println!("+ {} ({})", item.title, item.id);
            }
        }
        Command::Done { target, undo } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let id = resolve_target(&client, &cfg, &target).await?;
            let req = UpdateTodoRequest {
                done: Some(!undo),
                updated_at: Some(now_ms()),
                ..Default::default()
            };
            let item: TodoItem = send_json(
                client
                    .patch(format!("{}/api/todos/{id}", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .json(&req),
            )
            .await?;

            if json {
                println!("{}", serde_json::to_string_pretty(&item)?);
            } else {
                let mark = if item.done { "x" } else { " " };
                println!("[{mark}] {}", item.title);
            }
        }
        Command::Edit {
            target,
            title,
            priority,
            page,
        } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let id = resolve_target(&client, &cfg, &target).await?;
            let new_title = if title.is_empty() {
                None
            } else {
                Some(title.join(" "))
            };
            let new_page = match page {
                Some(ref p) => {
                    let sync = fetch_todos(&client, &cfg).await?;
                    Some(resolve_page_ref(&sync.pages, p)?)
                }
                None => None,
            };
            if new_title.is_none() && priority.is_none() && new_page.is_none() {
                return Err("provide a new title, --priority, or --page".into());
            }
            let req = UpdateTodoRequest {
                title: new_title,
                priority: priority.map(clamp_priority),
                page_id: new_page,
                updated_at: Some(now_ms()),
                ..Default::default()
            };
            let item: TodoItem = send_json(
                client
                    .patch(format!("{}/api/todos/{id}", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .json(&req),
            )
            .await?;

            if json {
                println!("{}", serde_json::to_string_pretty(&item)?);
            } else {
                println!("~ {}", item.title);
            }
        }
        Command::Delete { target } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let id = resolve_target(&client, &cfg, &target).await?;
            let resp: serde_json::Value = send_json(
                client
                    .delete(format!("{}/api/todos/{id}", cfg.server_url))
                    .bearer_auth(&cfg.token),
            )
            .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("- {id}");
            }
        }
        Command::Trash => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let sync: SyncResponse = send_json(
                client
                    .get(format!("{}/api/todos?include_deleted=true", cfg.server_url))
                    .bearer_auth(&cfg.token),
            )
            .await?;
            let mut deleted: Vec<TodoItem> =
                sync.items.into_iter().filter(|t| t.deleted).collect();
            deleted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            if json {
                println!("{}", serde_json::to_string_pretty(&deleted)?);
            } else if deleted.is_empty() {
                println!("(trash is empty)");
            } else {
                for (i, t) in deleted.iter().take(30).enumerate() {
                    let sub_tag = if t.parent_id.is_some() { " [sub]" } else { "" };
                    let first = t.title.lines().next().unwrap_or(&t.title);
                    println!("{:>2}. {} {}{}", i + 1, &t.id[..8.min(t.id.len())], first, sub_tag);
                }
            }
        }
        Command::Restore { target } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let sync: SyncResponse = send_json(
                client
                    .get(format!("{}/api/todos?include_deleted=true", cfg.server_url))
                    .bearer_auth(&cfg.token),
            )
            .await?;
            let mut deleted: Vec<TodoItem> =
                sync.items.into_iter().filter(|t| t.deleted).collect();
            deleted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            let id = if let Ok(idx) = target.parse::<usize>() {
                deleted
                    .get(idx.saturating_sub(1))
                    .map(|t| t.id.clone())
                    .ok_or_else(|| format!("trash index {idx} out of range"))?
            } else {
                deleted
                    .iter()
                    .find(|t| t.id == target || t.id.starts_with(&target))
                    .map(|t| t.id.clone())
                    .ok_or_else(|| format!("deleted todo '{target}' not found"))?
            };
            let req = UpdateTodoRequest {
                deleted: Some(false),
                updated_at: Some(now_ms()),
                ..Default::default()
            };
            let item: TodoItem = send_json(
                client
                    .patch(format!("{}/api/todos/{id}", cfg.server_url))
                    .bearer_auth(&cfg.token)
                    .json(&req),
            )
            .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&item)?);
            } else {
                println!("↩ restored: {} ({})", item.title, item.id);
            }
        }
        Command::Watch => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let resp = client
                .get(format!("{}/api/events", cfg.server_url))
                .bearer_auth(&cfg.token)
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(format!("SSE failed with HTTP {}", resp.status()).into());
            }
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let bytes = chunk?;
                let text = String::from_utf8_lossy(&bytes);
                for line in text.lines() {
                    if let Some(data) = line.strip_prefix("data:") {
                        println!("{}", data.trim());
                    }
                }
            }
        }
        Command::Update { check, proxy } => {
            run_self_update(&proxy, check, json).await?;
        }
    }
    Ok(())
}

/// Probe `https://github.com/<repo>/releases/latest` with redirects disabled and extract the tag
/// from the `Location` header (bypasses `api.github.com` 60 req/hr unauthenticated IP rate limit).
async fn github_latest_tag_with_fallback(
    proxy_raw: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let ua = format!("todoru-cli/{BUILD_VERSION}");
    let url = format!("https://github.com/{GITHUB_REPO}/releases/latest");
    let proxy_clean = proxy_raw.trim();
    if !proxy_clean.is_empty() {
        let proxy_url = if proxy_clean.contains("://") {
            proxy_clean.to_string()
        } else {
            format!("http://{proxy_clean}")
        };
        if let Ok(p) = Proxy::all(&proxy_url) {
            if let Ok(c) = Client::builder()
                .user_agent(&ua)
                .proxy(p)
                .redirect(redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(15))
                .build()
            {
                if let Ok(r) = c.get(&url).send().await {
                    if let Some(loc) = r.headers().get("location").and_then(|v| v.to_str().ok()) {
                        if let Some(tag) = parse_release_tag_from_location(loc) {
                            return Ok(tag);
                        }
                    }
                }
            }
        }
    }

    let direct = Client::builder()
        .user_agent(&ua)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .build()?;
    let resp = direct.get(&url).send().await?;
    if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
        if let Some(tag) = parse_release_tag_from_location(loc) {
            return Ok(tag);
        }
    }
    Err(format!("GitHub HTTP {} (missing release redirect)", resp.status()).into())
}

async fn github_get_with_fallback(
    proxy_raw: &str,
    url: &str,
) -> Result<reqwest::Response, Box<dyn std::error::Error>> {
    let ua = format!("todoru-cli/{BUILD_VERSION}");
    let proxy_clean = proxy_raw.trim();
    if !proxy_clean.is_empty() {
        let proxy_url = if proxy_clean.contains("://") {
            proxy_clean.to_string()
        } else {
            format!("http://{proxy_clean}")
        };
        if let Ok(p) = Proxy::all(&proxy_url) {
            if let Ok(c) = Client::builder()
                .user_agent(&ua)
                .proxy(p)
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(90))
                .build()
            {
                if let Ok(r) = c.get(url).send().await {
                    if r.status().is_success() {
                        return Ok(r);
                    }
                }
            }
        }
    }

    let direct = Client::builder()
        .user_agent(&ua)
        .no_proxy()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(90))
        .build()?;
    let resp = direct.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(format!("GitHub HTTP {}", resp.status()).into());
    }
    Ok(resp)
}

async fn run_self_update(
    proxy: &str,
    check_only: bool,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let tag = github_latest_tag_with_fallback(proxy).await?;
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let newer = is_newer_version(BUILD_VERSION, &latest);

    if check_only || !newer {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "current": BUILD_VERSION,
                    "latest": latest,
                    "update_available": newer
                }))?
            );
        } else if newer {
            println!("Update available: {BUILD_VERSION} -> {latest}");
        } else {
            println!("Up to date ({BUILD_VERSION}, latest: {latest})");
        }
        return Ok(());
    }

    let asset_name = format!("todoru-cli-windows-x86_64-{latest}.exe");
    let download_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{asset_name}");
    let checksums_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/checksums.txt");

    let bytes = github_get_with_fallback(proxy, &download_url)
        .await?
        .bytes()
        .await?;

    if let Ok(cs_resp) = github_get_with_fallback(proxy, &checksums_url).await {
        if let Ok(cs_text) = cs_resp.text().await {
            if let Some(expected) = lookup_checksum(&cs_text, &asset_name) {
                let mut hasher = Sha256::new();
                hasher.update(&bytes);
                let actual = hex::encode(hasher.finalize());
                if actual != expected {
                    return Err("SHA-256 checksum mismatch".into());
                }
            }
        }
    }

    let cur = std::env::current_exe()?;
    let mut old_s = cur.as_os_str().to_os_string();
    old_s.push(".old");
    let old = PathBuf::from(old_s);
    let mut new_s = cur.as_os_str().to_os_string();
    new_s.push(".new");
    let new_p = PathBuf::from(new_s);

    std::fs::write(&new_p, &bytes)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&cur, &old)?;
    if let Err(e) = std::fs::rename(&new_p, &cur) {
        let _ = std::fs::rename(&old, &cur);
        return Err(e.into());
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "updated": true,
                "from": BUILD_VERSION,
                "to": latest
            }))?
        );
    } else {
        println!("Updated todoru CLI: {BUILD_VERSION} -> {latest}");
    }
    Ok(())
}

fn load_cfg() -> Result<ClientConfig, Box<dyn std::error::Error>> {
    ClientConfig::load()?.ok_or_else(|| {
        "not logged in; run `todoru login todoru://<server>#<token>` first".into()
    })
}

fn build_client(cfg: &ClientConfig) -> Result<Client, Box<dyn std::error::Error>> {
    let mut builder = Client::builder().user_agent(format!("todoru-cli/{}", todoru_core::BUILD_VERSION));
    if !todoru_core::EMBEDDED_CA_PEM.trim().is_empty() {
        if let Ok(cert) = Certificate::from_pem(todoru_core::EMBEDDED_CA_PEM.as_bytes()) {
            builder = builder.add_root_certificate(cert);
        }
    }
    if let Some(ca_path) = &cfg.ca_cert {
        if !ca_path.trim().is_empty() {
            let pem = std::fs::read(ca_path)?;
            let cert = Certificate::from_pem(&pem)?;
            builder = builder.add_root_certificate(cert);
        }
    }
    Ok(builder.build()?)
}

async fn send_json<T: serde::de::DeserializeOwned>(
    req: reqwest::RequestBuilder,
) -> Result<T, Box<dyn std::error::Error>> {
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("HTTP {status}: {text}").into());
    }
    Ok(resp.json::<T>().await?)
}

async fn fetch_me(
    client: &Client,
    cfg: &ClientConfig,
) -> Result<UserProfile, Box<dyn std::error::Error>> {
    send_json(
        client
            .get(format!("{}/api/me", cfg.server_url))
            .bearer_auth(&cfg.token),
    )
    .await
}

async fn fetch_todos(
    client: &Client,
    cfg: &ClientConfig,
) -> Result<SyncResponse, Box<dyn std::error::Error>> {
    send_json(
        client
            .get(format!("{}/api/todos", cfg.server_url))
            .bearer_auth(&cfg.token),
    )
    .await
}

fn index_cache_path() -> PathBuf {
    ClientConfig::default_dir().join("last_index.json")
}

fn save_index_cache(items: &[TodoItem]) {
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let dir = ClientConfig::default_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string(&ids) {
        let _ = std::fs::write(index_cache_path(), json);
    }
}

fn resolve_page_ref(
    pages: &[PageItem],
    raw: &str,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "默认" || trimmed.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    if let Some(p) = pages
        .iter()
        .find(|p| !p.deleted && (p.id == trimmed || p.name == trimmed))
    {
        return Ok(Some(p.id.clone()));
    }
    Err(format!("page not found: {trimmed}").into())
}

async fn resolve_target(
    client: &Client,
    cfg: &ClientConfig,
    target: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(idx) = target.parse::<usize>() {
        if idx == 0 {
            return Err("index starts at 1".into());
        }
        if let Ok(text) = std::fs::read_to_string(index_cache_path()) {
            if let Ok(ids) = serde_json::from_str::<Vec<String>>(&text) {
                if let Some(id) = ids.get(idx - 1) {
                    return Ok(id.clone());
                }
            }
        }
        // Fallback: fetch active list and resolve index
        let sync = fetch_todos(client, cfg).await?;
        let active: Vec<TodoItem> = sync
            .items
            .into_iter()
            .filter(|t| !t.deleted && !t.done)
            .collect();
        save_index_cache(&active);
        return active
            .get(idx - 1)
            .map(|t| t.id.clone())
            .ok_or_else(|| format!("no todo at index {idx}").into());
    }
    Ok(target.to_string())
}
