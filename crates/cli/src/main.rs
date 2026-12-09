use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use reqwest::{Certificate, Client};
use std::path::PathBuf;
use todoru_core::{
    ClientConfig, ConnectionUri, CreateTodoRequest, SyncResponse, TodoItem, UpdateTodoRequest,
    UserProfile, clamp_priority, normalize_server_url, now_ms, parse_priority_prefix,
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
    },
    /// Mark a todo as done (or undone with --undo)
    #[command(alias = "d")]
    Done {
        /// Short index from `todoru list` or full todo UUID
        target: String,
        #[arg(long)]
        undo: bool,
    },
    /// Edit a todo's title or priority
    Edit {
        /// Short index from `todoru list` or full todo UUID
        target: String,
        title: Vec<String>,
        #[arg(short, long)]
        priority: Option<u8>,
    },
    /// Delete a todo
    #[command(alias = "rm")]
    Delete {
        /// Short index from `todoru list` or full todo UUID
        target: String,
    },
    /// Stream real-time SSE events from the server
    Watch,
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
    match cli.command.unwrap_or(Command::List { all: false }) {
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
        Command::List { all } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let sync = fetch_todos(&client, &cfg).await?;
            let visible: Vec<TodoItem> = sync
                .items
                .into_iter()
                .filter(|t| !t.deleted && (all || !t.done))
                .collect();
            save_index_cache(&visible);

            if json {
                println!("{}", serde_json::to_string_pretty(&visible)?);
            } else if visible.is_empty() {
                println!("(empty)");
            } else {
                for (i, item) in visible.iter().enumerate() {
                    let check = if item.done { "x" } else { " " };
                    let prio = match item.priority {
                        2 => "!! ",
                        1 => "!  ",
                        _ => "   ",
                    };
                    println!("{:>2}. [{}] {}{}", i + 1, check, prio, item.title);
                }
            }
        }
        Command::Add { title, priority } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let raw = title.join(" ");
            let (parsed_prio, parsed_title) = parse_priority_prefix(&raw);
            let final_prio = priority.map(clamp_priority).unwrap_or(parsed_prio);
            let req = CreateTodoRequest {
                id: None,
                title: parsed_title,
                priority: final_prio,
                sort_order: None,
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
        } => {
            let cfg = load_cfg()?;
            let client = build_client(&cfg)?;
            let id = resolve_target(&client, &cfg, &target).await?;
            let new_title = if title.is_empty() {
                None
            } else {
                Some(title.join(" "))
            };
            if new_title.is_none() && priority.is_none() {
                return Err("provide a new title or --priority".into());
            }
            let req = UpdateTodoRequest {
                title: new_title,
                priority: priority.map(clamp_priority),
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
