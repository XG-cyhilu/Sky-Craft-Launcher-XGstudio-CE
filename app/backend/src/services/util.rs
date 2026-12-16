//! 通用工具：路径、JSON、哈希、HTTP、并发与取消。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use sha1::{Digest, Sha1};

pub const USER_AGENT: &str = "SCL/2.1.0 (Minecraft Launcher; windows)";
pub const APP_NAME: &str = "SCL";
pub const APP_VERSION: &str = "2.1.0";

/// 取消令牌：替代 AbortSignal。
#[derive(Clone, Default)]
pub struct Cancel(pub Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn check(&self) -> Result<(), String> {
        if self.cancelled() {
            Err("已取消".into())
        } else {
            Ok(())
        }
    }
}

pub fn is_cancel(err: &str) -> bool {
    err == "已取消"
}

static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static INSECURE: OnceLock<reqwest::Client> = OnceLock::new();

pub fn http() -> &'static reqwest::Client {
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(20))
            .build()
            .expect("http client")
    })
}

/// 更新源使用自签名证书，只对更新相关请求放宽校验。
pub fn http_insecure() -> &'static reqwest::Client {
    INSECURE.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(60))
            .build()
            .expect("insecure http client")
    })
}

pub async fn ensure_dir(dir: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await
}

pub async fn exists(p: &Path) -> bool {
    tokio::fs::metadata(p).await.is_ok()
}

pub fn exists_sync(p: &Path) -> bool {
    p.exists()
}

pub async fn file_size(p: &Path) -> i64 {
    match tokio::fs::metadata(p).await {
        Ok(m) if m.is_file() => m.len() as i64,
        _ => -1,
    }
}

pub async fn sha1_file(p: &Path) -> Result<String, String> {
    let data = tokio::fs::read(p).await.map_err(|e| e.to_string())?;
    Ok(sha1_hex(&data))
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub async fn read_json<T: serde::de::DeserializeOwned + Default>(p: &Path) -> T {
    match tokio::fs::read(p).await {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_start_matches('\u{feff}');
            serde_json::from_str(text).unwrap_or_default()
        }
        Err(_) => T::default(),
    }
}

pub async fn read_json_opt<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    let bytes = tokio::fs::read(p).await.ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).ok()
}

pub async fn write_json_atomic(p: &Path, data: &impl serde::Serialize) -> Result<(), String> {
    if let Some(parent) = p.parent() {
        ensure_dir(parent).await.map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    tokio::fs::write(&tmp, text).await.map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, p).await.map_err(|e| e.to_string())
}

pub async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

pub fn offline_uuid(name: &str) -> String {
    let mut h = md5::Md5::new();
    h.update(format!("OfflinePlayer:{name}").as_bytes());
    let mut d = h.finalize();
    d[6] = (d[6] & 0x0f) | 0x30;
    d[8] = (d[8] & 0x3f) | 0x80;
    let hex = hex::encode(d);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub fn app_data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_NAME)
}

pub fn user_data_dir() -> PathBuf {
    app_data_dir()
}

pub fn desktop_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Desktop")
}

pub fn downloads_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Downloads")
}

pub fn default_game_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(v) => PathBuf::from(v).join(".minecraft"),
        None => PathBuf::from(".minecraft"),
    }
}

pub fn suggested_memory_mb() -> u32 {
    let sys = sysinfo::System::new();
    let mut sys = match sys {
        Ok(s) => s,
        Err(_) => return 2048,
    };
    sys.refresh_memory();
    let total_mb = (sys.total_memory() / 1024 / 1024) as u32;
    if total_mb >= 16384 {
        6144
    } else if total_mb >= 8192 {
        4096
    } else if total_mb >= 4096 {
        2048
    } else {
        1024
    }
}

pub fn total_memory_mb() -> u64 {
    let sys = sysinfo::System::new();
    match sys {
        Ok(mut s) => {
            s.refresh_memory();
            s.total_memory() / 1024 / 1024
        }
        Err(_) => 0,
    }
}

/// 有限并发 map，保持结果顺序。
pub async fn map_limit<T, R, F, Fut>(items: Vec<T>, limit: usize, cancel: Option<Cancel>, f: F) -> Result<Vec<R>, String>
where
    T: Send + 'static,
    R: Send + 'static,
    F: Fn(T) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<R, String>> + Send,
{
    use futures_util::stream::{FuturesUnordered, StreamExt};
    let f = Arc::new(f);
    let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    let mut iter = items.into_iter().enumerate();
    let mut running = FuturesUnordered::new();
    let limit = limit.max(1);

    loop {
        while running.len() < limit {
            match iter.next() {
                Some((idx, item)) => {
                    let f = f.clone();
                    let c = cancel.clone();
                    running.push(async move {
                        if let Some(c) = &c {
                            c.check()?;
                        }
                        let out = f(item).await;
                        Ok::<(usize, R), String>((idx, out?))
                    });
                }
                None => break,
            }
        }
        if running.is_empty() {
            break;
        }
        match running.next().await {
            Some(Ok((idx, value))) => results[idx] = Some(value),
            Some(Err(e)) => return Err(e),
            None => break,
        }
    }

    Ok(results.into_iter().flatten().collect())
}

pub fn normalize_join(base: &Path, rel: &str) -> PathBuf {
    let rel = rel.replace('\\', "/");
    let mut out = base.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            out.pop();
            continue;
        }
        out.push(part);
    }
    out
}

pub fn to_slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

pub fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}