use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

pub const PRIORITY_NORMAL: u8 = 0;
pub const PRIORITY_HIGH: u8 = 1;
pub const PRIORITY_URGENT: u8 = 2;

pub const BUILD_VERSION: &str = env!("TODORU_VERSION");
pub const DEFAULT_SERVER_URL: &str = env!("TODORU_DEFAULT_SERVER_URL");
pub const EMBEDDED_CA_PEM: &str = include_str!(concat!(env!("OUT_DIR"), "/embedded_ca.pem"));
pub const GITHUB_REPO: &str = "Majowaveon/todoru";
pub const DEFAULT_PROXY_URL: &str = "http://127.0.0.1:7890";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TodoItem {
    pub id: String,
    pub title: String,
    pub done: bool,
    pub priority: u8,
    pub sort_order: f64,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PageItem {
    pub id: String,
    pub name: String,
    pub sort_order: f64,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePageRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<f64>,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdatePageRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTodoRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub priority: u8,
    #[serde(default)]
    pub sort_order: Option<f64>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateTodoRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncResponse {
    pub items: Vec<TodoItem>,
    #[serde(default)]
    pub pages: Vec<PageItem>,
    pub server_time: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: String,
    pub name: String,
    pub token_label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BootstrapRequest {
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapResponse {
    pub user_id: String,
    pub name: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SseEvent {
    Upsert { item: TodoItem },
    Delete { id: String, updated_at: i64 },
    PageUpsert { page: PageItem },
    PageDelete { id: String, updated_at: i64 },
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid todoru URI: expected todoru://<http(s)://host...>#<token>")]
    InvalidUri,
    #[error("invalid server URL: must start with http:// or https://")]
    InvalidServerUrl,
    #[error("token cannot be empty")]
    EmptyToken,
    #[error("config IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("config JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionUri {
    pub server_url: String,
    pub token: String,
}

impl ConnectionUri {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        let rest = trimmed
            .strip_prefix("todoru://")
            .ok_or(CoreError::InvalidUri)?;
        let (url_part, token_part) = rest.rsplit_once('#').ok_or(CoreError::InvalidUri)?;
        let server_url = normalize_server_url(url_part)?;
        let token = token_part.trim().to_string();
        if token.is_empty() {
            return Err(CoreError::EmptyToken);
        }
        Ok(Self { server_url, token })
    }

    pub fn format(&self) -> String {
        format!(
            "todoru://{}#{}",
            self.server_url.trim_end_matches('/'),
            self.token
        )
    }
}

pub fn normalize_server_url(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(CoreError::InvalidServerUrl);
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientConfig {
    pub server_url: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<String>,
}

impl ClientConfig {
    pub fn default_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("todoru")
    }

    pub fn default_path() -> PathBuf {
        Self::default_dir().join("config.json")
    }

    pub fn load() -> Result<Option<Self>, CoreError> {
        let path = Self::default_path();
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(path)?;
        let cfg: Self = serde_json::from_str(&text)?;
        Ok(Some(cfg))
    }

    pub fn save(&self) -> Result<PathBuf, CoreError> {
        let dir = Self::default_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("config.json");
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, text)?;
        Ok(path)
    }

    pub fn connection_uri(&self) -> String {
        ConnectionUri {
            server_url: self.server_url.clone(),
            token: self.token.clone(),
        }
        .format()
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn new_id() -> String {
    Uuid::now_v7().to_string()
}

pub fn clamp_priority(p: u8) -> u8 {
    p.min(PRIORITY_URGENT)
}

/// Computes the new `sort_order` when inserting a dragged item at `target_idx` (`0..=others.len()`)
/// among `others` (already ordered ascending by `sort_order`).
/// Returns `Ok(new_sort)` for a single-row midpoint update, or `Err(full_orders)` (len = `others.len() + 1`)
/// when neighbors have collapsed/tied and the bucket needs spacing re-normalization (`1000.0, 2000.0, ...`).
pub fn compute_insert_sort_order(others: &[f64], target_idx: usize) -> Result<f64, Vec<f64>> {
    let idx = target_idx.min(others.len());
    if others.is_empty() {
        return Ok(1000.0);
    }
    if idx == 0 {
        return Ok(others[0] - 1000.0);
    }
    if idx == others.len() {
        return Ok(others[others.len() - 1] + 1000.0);
    }
    let lo = others[idx - 1];
    let hi = others[idx];
    if hi > lo && (hi - lo) > 1e-6 {
        Ok((lo + hi) * 0.5)
    } else {
        let total = others.len() + 1;
        Err((0..total).map(|i| (i as f64 + 1.0) * 1000.0).collect())
    }
}

/// Parses optional leading `!` (high) or `!!` (urgent) prefixes from quick input.
pub fn parse_priority_prefix(input: &str) -> (u8, String) {
    let trimmed = input.trim();
    if let Some(rest) = trimmed.strip_prefix("!!") {
        let cleaned = rest.trim();
        if !cleaned.is_empty() {
            return (PRIORITY_URGENT, cleaned.to_string());
        }
    }
    if let Some(rest) = trimmed.strip_prefix('!') {
        let cleaned = rest.trim();
        if !cleaned.is_empty() {
            return (PRIORITY_HIGH, cleaned.to_string());
        }
    }
    (PRIORITY_NORMAL, trimmed.to_string())
}

/// Parses `yymmdd-id` or `vYYMMDD-id` into a sortable `(yymmdd, id)` tuple.
pub fn parse_daily_version(raw: &str) -> Option<(u32, u32)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let (date_str, id_str) = s.split_once('-')?;
    if date_str.len() != 6 {
        return None;
    }
    let date: u32 = date_str.parse().ok()?;
    let id: u32 = id_str.parse().ok()?;
    Some((date, id))
}

/// Returns true iff `remote` is strictly newer than `local`.
pub fn is_newer_version(local: &str, remote: &str) -> bool {
    match (parse_daily_version(local), parse_daily_version(remote)) {
        (Some(l), Some(r)) => r > l,
        _ => false,
    }
}

/// Extracts the release tag (e.g. `v261210-2`) from a GitHub `/releases/latest` 302 `Location` header.
pub fn parse_release_tag_from_location(location: &str) -> Option<String> {
    let trimmed = location.trim();
    let (_, after) = trimmed.rsplit_once("/releases/tag/")?;
    let tag = after
        .split(['?', '#', '/'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(tag.to_string())
}

/// Finds the expected SHA-256 hex digest for `filename` in a standard `sha256sum` file.
pub fn lookup_checksum(checksums_text: &str, filename: &str) -> Option<String> {
    for line in checksums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == filename && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_daily_versions_numerically() {
        assert!(is_newer_version("261209-9", "v261209-10"));
        assert!(is_newer_version("261209-10", "261210-1"));
        assert!(!is_newer_version("261209-10", "v261209-10"));
        assert!(!is_newer_version("261209-10", "v261209-9"));
        assert!(!is_newer_version("dev", "v261209-10"));
    }

    #[test]
    fn parses_release_tag_from_location_header() {
        assert_eq!(
            parse_release_tag_from_location(
                "https://github.com/Majowaveon/todoru/releases/tag/v261210-2"
            ),
            Some("v261210-2".to_string())
        );
        assert_eq!(
            parse_release_tag_from_location("/Majowaveon/todoru/releases/tag/v261210-3?foo=1"),
            Some("v261210-3".to_string())
        );
        assert_eq!(
            parse_release_tag_from_location("https://github.com/Majowaveon/todoru/releases"),
            None
        );
    }

    #[test]
    fn parses_checksums_file() {
        let hash = "a".repeat(64);
        let text = format!("{hash}  todoru-desktop-windows-x86_64-261209-10.exe\n");
        assert_eq!(
            lookup_checksum(&text, "todoru-desktop-windows-x86_64-261209-10.exe"),
            Some(hash)
        );
        assert_eq!(lookup_checksum(&text, "other.exe"), None);
    }

    #[test]
    fn parses_connection_uri_with_subpath() {
        let uri = ConnectionUri::parse("todoru://https://todo.example.com:8443/todoru/#abc123")
            .expect("valid uri");
        assert_eq!(uri.server_url, "https://todo.example.com:8443/todoru");
        assert_eq!(uri.token, "abc123");
        assert_eq!(
            uri.format(),
            "todoru://https://todo.example.com:8443/todoru#abc123"
        );
    }

    #[test]
    fn parses_priority_prefixes() {
        assert_eq!(
            parse_priority_prefix("!! fix prod"),
            (PRIORITY_URGENT, "fix prod".to_string())
        );
        assert_eq!(
            parse_priority_prefix("! buy milk"),
            (PRIORITY_HIGH, "buy milk".to_string())
        );
        assert_eq!(
            parse_priority_prefix("read paper"),
            (PRIORITY_NORMAL, "read paper".to_string())
        );
    }

    #[test]
    fn computes_insert_sort_order_with_renormalization_fallback() {
        assert_eq!(compute_insert_sort_order(&[], 0), Ok(1000.0));
        assert_eq!(compute_insert_sort_order(&[1000.0, 2000.0], 0), Ok(0.0));
        assert_eq!(compute_insert_sort_order(&[1000.0, 2000.0], 1), Ok(1500.0));
        assert_eq!(compute_insert_sort_order(&[1000.0, 2000.0], 2), Ok(3000.0));
        assert_eq!(
            compute_insert_sort_order(&[1000.0, 1000.0], 1),
            Err(vec![1000.0, 2000.0, 3000.0])
        );
    }
}
