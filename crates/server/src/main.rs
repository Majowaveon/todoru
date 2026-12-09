mod api;
mod db;
mod hub;

use crate::api::AppState;
use crate::db::Database;
use crate::hub::EventHub;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;
use todoru_core::ConnectionUri;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "todoru-server", version = todoru_core::BUILD_VERSION, about = "Ultra-lightweight todoru sync server")]
struct Cli {
    /// Path to SQLite database file
    #[arg(long, env = "TODORU_DB", default_value = "todoru.db", global = true)]
    db: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start HTTP + SSE server
    Serve {
        #[arg(long, env = "TODORU_BIND", default_value = "127.0.0.1:18787")]
        bind: String,
    },
    /// Manage users
    User {
        #[command(subcommand)]
        action: UserAction,
    },
    /// Manage per-user device tokens
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
}

#[derive(Debug, Subcommand)]
enum UserAction {
    /// Create a user and issue an initial token
    Add {
        name: String,
        #[arg(long)]
        email: Option<String>,
        #[arg(long, default_value = "default")]
        label: String,
        /// Optional public server URL to also print a ready-to-paste todoru:// URI
        #[arg(long, env = "TODORU_PUBLIC_URL")]
        public_url: Option<String>,
    },
    /// List all users
    List,
    /// Delete a user and all their todos/tokens
    Del { name: String },
}

#[derive(Debug, Subcommand)]
enum TokenAction {
    /// Issue an extra device token for an existing user
    Add {
        username: String,
        #[arg(long, default_value = "device")]
        label: String,
        #[arg(long, env = "TODORU_PUBLIC_URL")]
        public_url: Option<String>,
    },
    /// List tokens for a user
    List { username: String },
    /// Revoke a token by its ID
    Revoke { token_id: String },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let db = Database::open(&cli.db)?;

    match cli.command {
        Command::Serve { bind } => {
            let addr: SocketAddr = bind.parse()?;
            let state = AppState {
                db,
                hub: EventHub::new(),
                bootstrap_limiter: std::sync::Arc::new(std::sync::Mutex::new(
                    std::collections::HashMap::new(),
                )),
            };
            let app = api::router(state);
            let listener = tokio::net::TcpListener::bind(addr).await?;
            tracing::info!("todoru-server listening on http://{addr} (db: {})", cli.db.display());
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown_signal())
                .await?;
        }
        Command::User { action } => match action {
            UserAction::Add {
                name,
                email,
                label,
                public_url,
            } => {
                let (user_id, token_id, raw_token) =
                    db.create_user(&name, email.as_deref(), &label)?;
                println!("User created: {name} ({user_id})");
                println!("Token ID:     {token_id}");
                println!("Token:        {raw_token}");
                if let Some(url) = public_url {
                    let uri = ConnectionUri {
                        server_url: url,
                        token: raw_token,
                    }
                    .format();
                    println!("URI:          {uri}");
                }
                println!("(Save this token now; only its SHA-256 hash is stored.)");
            }
            UserAction::List => {
                let users = db.list_users()?;
                if users.is_empty() {
                    println!("(no users)");
                } else {
                    for u in users {
                        let email = u.email.as_deref().unwrap_or("-");
                        println!(
                            "{}\tid={}\ttokens={}\tactive_todos={}\temail={}",
                            u.name, u.id, u.token_count, u.active_todos, email
                        );
                    }
                }
            }
            UserAction::Del { name } => {
                db.delete_user(&name)?;
                println!("Deleted user: {name}");
            }
        },
        Command::Token { action } => match action {
            TokenAction::Add {
                username,
                label,
                public_url,
            } => {
                let (token_id, raw_token) = db.add_token(&username, &label)?;
                println!("Token created for {username} [{label}]");
                println!("Token ID: {token_id}");
                println!("Token:    {raw_token}");
                if let Some(url) = public_url {
                    let uri = ConnectionUri {
                        server_url: url,
                        token: raw_token,
                    }
                    .format();
                    println!("URI:      {uri}");
                }
            }
            TokenAction::List { username } => {
                let tokens = db.list_tokens(&username)?;
                for t in tokens {
                    let last = t
                        .last_used_at
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "never".into());
                    println!("{}\tlabel={}\tlast_used_ms={}", t.id, t.label, last);
                }
            }
            TokenAction::Revoke { token_id } => {
                db.revoke_token(&token_id)?;
                println!("Revoked token: {token_id}");
            }
        },
    }

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down todoru-server");
}
