//! 更新检查与下载。

use std::path::PathBuf;

use serde_json::json;

use super::types::UpdateInfo;
use super::util::{desktop_dir, downloads_dir, ensure_dir, http_insecure, now_ms, APP_VERSION};

pub const DEFAULT_UPDATE_URL: &str = "https://raw.githubusercontent.com/XG-cyhilu/Sky-Craft-Launcher-XGstudio-CE/main/update/latest.json";

pub async fn check(update_url: &str) -> Option<UpdateInfo> {
    let url = if update_url.trim().is_empty() {
        DEFAULT_UPDATE_URL
    } else {
        update_url.trim()
    };
    let res = http_insecure().get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let value: serde_json::Value = res.json().await.ok()?;
    let version = value["version"].as_str()?.to_string();
    if !is_newer(&version, APP_VERSION) {
        return None;
    }
    let mut urls = std::collections::HashMap::new();
    if let Some(obj) = value["urls"].as_object() {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                urls.insert(k.clone(), s.to_string());
            }
        }
    }
    Some(UpdateInfo {
        version,
        notes: value["notes"].as_str().map(|s| s.to_string()),
        pub_date: value["pub_date"].as_str().map(|s| s.to_string()),
        urls: Some(urls),
    })
}

/// 语义化比较：a 是否比 b 新。
pub fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u32> {
        v.trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect()
    };
    let (x, y) = (parse(a), parse(b));
    for i in 0..x.len().max(y.len()) {
        let l = x.get(i).copied().unwrap_or(0);
        let r = y.get(i).copied().unwrap_or(0);
        if l != r {
            return l > r;
        }
    }
    false
}

pub async fn download(
    url: &str,
    on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
) -> Result<String, String> {
    let dir = downloads_dir();
    ensure_dir(&dir).await.map_err(|e| e.to_string())?;
    let name = url
        .rsplit('/')
        .next()
        .filter(|s| s.contains('.'))
        .unwrap_or("SCL-update.exe")
        .to_string();
    let dest = dir.join(format!("{name}"));
    let task = super::downloader::Task {
        urls: vec![url.to_string()],
        dest: dest.clone(),
        sha1: None,
        size: None,
        verify_hash: false,
        label: Some(name),
    };
    let mut received = 0u64;
    super::downloader::ensure_file(&task, None, move |n| {
        received += n;
        on_progress(received, 0);
    })
    .await?;
    Ok(dest.to_string_lossy().to_string())
}

pub async fn desktop_target() -> PathBuf {
    desktop_dir()
}

pub fn payload(version: &str) -> serde_json::Value {
    json!({ "version": version, "checkedAt": now_ms() })
}