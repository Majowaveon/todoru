use crate::platform::release_single_instance;
use reqwest::{Client, Proxy, Response, redirect};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use todoru_core::{
    BUILD_VERSION, GITHUB_REPO, is_newer_version, lookup_checksum, parse_release_tag_from_location,
};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub checksums_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading(String),
    ReadyToRestart { path: PathBuf, version: String },
    Error(String),
}

#[derive(Debug)]
pub enum UpdateCommand {
    CheckNow,
    ApplyNow,
    Configure { auto_update: bool, proxy: String },
}

/// Remove leftover `.old` / `.new` files left behind after a silent self-update.
pub fn cleanup_old_binary() {
    if let Ok(cur) = std::env::current_exe() {
        let old = old_exe_path(&cur);
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
        let new_tmp = new_exe_path(&cur);
        if new_tmp.exists() {
            let _ = std::fs::remove_file(new_tmp);
        }
    }
}

fn old_exe_path(cur: &Path) -> PathBuf {
    let mut s = cur.as_os_str().to_os_string();
    s.push(".old");
    PathBuf::from(s)
}

fn new_exe_path(cur: &Path) -> PathBuf {
    let mut s = cur.as_os_str().to_os_string();
    s.push(".new");
    PathBuf::from(s)
}

/// Atomically swap the running executable with `new_exe`, release the single-instance mutex,
/// and launch the updated binary with `--post-update`.
pub fn apply_in_place_and_restart(new_exe: &Path) -> Result<(), String> {
    let cur = std::env::current_exe().map_err(|e| format!("无法获取当前路径: {e}"))?;
    let old = old_exe_path(&cur);
    if old.exists() {
        let _ = std::fs::remove_file(&old);
    }

    std::fs::rename(&cur, &old).map_err(|e| format!("重命名旧版本失败: {e}"))?;
    if let Err(e) = std::fs::rename(new_exe, &cur) {
        let _ = std::fs::rename(&old, &cur);
        return Err(format!("替换新版本失败: {e}"));
    }

    release_single_instance();
    std::process::Command::new(&cur)
        .arg("--post-update")
        .spawn()
        .map_err(|e| format!("重启新版本失败: {e}"))?;
    Ok(())
}

pub fn spawn_update_worker(
    initial_auto: bool,
    initial_proxy: String,
    on_event: Arc<dyn Fn(UpdateEvent) + Send + Sync>,
) -> mpsc::UnboundedSender<UpdateCommand> {
    let (tx, mut rx) = mpsc::unbounded_channel::<UpdateCommand>();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("updater runtime");

        rt.block_on(async move {
            let mut auto_update = initial_auto;
            let mut proxy = initial_proxy;
            let mut pending_info: Option<UpdateInfo> = None;

            // Initial silent check 8 seconds after startup so startup remains instant.
            // If a check fails (e.g. offline at boot), retry in 15 min; otherwise every 6 hours.
            let mut next_check_at = tokio::time::Instant::now() + Duration::from_secs(8);

            loop {
                let trigger_check: bool;
                let trigger_apply: bool;

                tokio::select! {
                    _ = tokio::time::sleep_until(next_check_at) => {
                        trigger_check = true;
                        trigger_apply = false;
                    }
                    cmd = rx.recv() => match cmd {
                        Some(UpdateCommand::CheckNow) => {
                            trigger_check = true;
                            trigger_apply = false;
                        }
                        Some(UpdateCommand::ApplyNow) => {
                            trigger_check = pending_info.is_none();
                            trigger_apply = true;
                        }
                        Some(UpdateCommand::Configure { auto_update: a, proxy: p }) => {
                            auto_update = a;
                            proxy = p;
                            trigger_check = false;
                            trigger_apply = false;
                        }
                        None => break,
                    }
                }

                if trigger_check {
                    on_event(UpdateEvent::Checking);
                    match check_latest_release(&proxy).await {
                        Ok(Some(info)) => {
                            next_check_at = tokio::time::Instant::now() + Duration::from_secs(6 * 3600);
                            pending_info = Some(info.clone());
                            if auto_update || trigger_apply {
                                if !download_stage(&proxy, &info, &on_event).await {
                                    next_check_at = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
                                }
                            } else {
                                on_event(UpdateEvent::Available(info));
                            }
                        }
                        Ok(None) => {
                            next_check_at = tokio::time::Instant::now() + Duration::from_secs(6 * 3600);
                            pending_info = None;
                            on_event(UpdateEvent::UpToDate);
                        }
                        Err(e) => {
                            next_check_at = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
                            on_event(UpdateEvent::Error(e));
                        }
                    }
                } else if trigger_apply {
                    if let Some(info) = pending_info.clone() {
                        download_stage(&proxy, &info, &on_event).await;
                    }
                }
            }
        });
    });

    tx
}

async fn download_stage(
    proxy: &str,
    info: &UpdateInfo,
    on_event: &Arc<dyn Fn(UpdateEvent) + Send + Sync>,
) -> bool {
    on_event(UpdateEvent::Downloading(info.version.clone()));
    match download_and_verify(proxy, info).await {
        Ok(path) => {
            on_event(UpdateEvent::ReadyToRestart {
                path,
                version: info.version.clone(),
            });
            true
        }
        Err(e) => {
            on_event(UpdateEvent::Error(e));
            false
        }
    }
}

pub fn normalize_proxy_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if t.contains("://") {
        Some(t.to_string())
    } else {
        Some(format!("http://{t}"))
    }
}

/// Probe `https://github.com/<repo>/releases/latest` with redirects disabled and extract the tag
/// from the `Location` header. Completely bypasses `api.github.com` 60 req/hr IP rate limits.
async fn fetch_latest_tag_with_fallback(proxy_raw: &str) -> Result<String, String> {
    let ua = format!("todoru-desktop/{BUILD_VERSION}");
    let url = format!("https://github.com/{GITHUB_REPO}/releases/latest");

    // 1) Try configured proxy first (fast 3s connect timeout)
    if let Some(proxy_url) = normalize_proxy_url(proxy_raw) {
        if let Ok(p) = Proxy::all(&proxy_url) {
            if let Ok(proxied) = Client::builder()
                .user_agent(&ua)
                .proxy(p)
                .redirect(redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(15))
                .build()
            {
                if let Ok(resp) = proxied.get(&url).send().await {
                    if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
                        if let Some(tag) = parse_release_tag_from_location(loc) {
                            return Ok(tag);
                        }
                    }
                }
            }
        }
    }

    // 2) Fallback to direct connection
    let direct = Client::builder()
        .user_agent(&ua)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("初始化 HTTP 失败: {e}"))?;

    let resp = direct
        .get(&url)
        .send()
        .await
        .map_err(|_| "无法连接 GitHub（代理与直连均失败）".to_string())?;

    if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
        if let Some(tag) = parse_release_tag_from_location(loc) {
            return Ok(tag);
        }
    }

    Err(format!("解析最新版本失败 (HTTP {})", resp.status().as_u16()))
}

/// Try fetching `url` via configured proxy (fast 3s connect timeout) first;
/// if proxy fails or is empty, automatically fall back to direct connection.
async fn get_with_proxy_fallback(proxy_raw: &str, url: &str) -> Result<Response, String> {
    let ua = format!("todoru-desktop/{BUILD_VERSION}");

    if let Some(proxy_url) = normalize_proxy_url(proxy_raw) {
        if let Ok(p) = Proxy::all(&proxy_url) {
            if let Ok(proxied) = Client::builder()
                .user_agent(&ua)
                .proxy(p)
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(90))
                .build()
            {
                if let Ok(resp) = proxied.get(url).send().await {
                    if resp.status().is_success() {
                        return Ok(resp);
                    }
                }
            }
        }
    }

    // Fallback to direct connection
    let direct = Client::builder()
        .user_agent(&ua)
        .no_proxy()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("初始化 HTTP 失败: {e}"))?;

    let resp = direct
        .get(url)
        .send()
        .await
        .map_err(|_| "无法连接 GitHub（代理与直连均失败）".to_string())?;

    if !resp.status().is_success() {
        return Err(format!("GitHub 返回 HTTP {}", resp.status().as_u16()));
    }
    Ok(resp)
}

async fn check_latest_release(proxy: &str) -> Result<Option<UpdateInfo>, String> {
    let tag = fetch_latest_tag_with_fallback(proxy).await?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if !is_newer_version(BUILD_VERSION, &version) {
        return Ok(None);
    }

    let asset_name = format!("todoru-portable-windows-x86_64-{version}.exe");
    let download_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{asset_name}");
    let checksums_url =
        Some(format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/checksums.txt"));

    Ok(Some(UpdateInfo {
        version,
        asset_name,
        download_url,
        checksums_url,
    }))
}

async fn download_and_verify(proxy: &str, info: &UpdateInfo) -> Result<PathBuf, String> {
    let cur = std::env::current_exe().map_err(|e| format!("无法获取当前路径: {e}"))?;
    let dst = new_exe_path(&cur);

    let resp = get_with_proxy_fallback(proxy, &info.download_url).await?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|_| "下载更新包中断".to_string())?;
    if bytes.len() < 100_000 {
        return Err("下载文件大小异常".to_string());
    }

    // Verify SHA-256 against checksums.txt if present
    if let Some(cs_url) = &info.checksums_url {
        if let Ok(cs_resp) = get_with_proxy_fallback(proxy, cs_url).await {
            if let Ok(cs_text) = cs_resp.text().await {
                if let Some(expected) = lookup_checksum(&cs_text, &info.asset_name) {
                    let mut hasher = Sha256::new();
                    hasher.update(&bytes);
                    let actual = hex::encode(hasher.finalize());
                    if actual != expected {
                        return Err("更新包 SHA-256 校验失败".to_string());
                    }
                }
            }
        }
    }

    std::fs::write(&dst, &bytes).map_err(|e| format!("写入更新文件失败: {e}"))?;
    Ok(dst)
}
