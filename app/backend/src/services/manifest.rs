//! Mojang 版本清单、版本 JSON、Fabric 元数据。

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::downloader::fetch_bytes;
use super::mirror::{
    bmclapi_version_json, BMCLAPI_MANIFEST, FABRIC_META, OFFICIAL_MANIFEST,
};
use super::types::{FabricLoader, LatestVersions, RemoteVersion, VersionList};
use super::util::{ensure_dir, http, write_json_atomic, Cancel};
use super::version::VersionJson;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ManifestEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ManifestJson {
    #[serde(default)]
    pub latest: LatestVersions,
    #[serde(default)]
    pub versions: Vec<ManifestEntry>,
}

struct Cached {
    at: i64,
    mirror: String,
    data: ManifestJson,
}

static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<Cached>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub async fn fetch_manifest(mirror: &str, cancel: Option<&Cancel>) -> Result<ManifestJson, String> {
    {
        let guard = cache().lock().await;
        if let Some(c) = guard.as_ref() {
            if c.mirror == mirror && now_ms() - c.at < 5 * 60_000 {
                return Ok(c.data.clone());
            }
        }
    }
    let urls: Vec<&str> = if mirror == "bmclapi" {
        vec![BMCLAPI_MANIFEST, OFFICIAL_MANIFEST]
    } else {
        vec![OFFICIAL_MANIFEST]
    };
    let mut last_err = String::from("未知错误");
    for url in urls {
        if let Some(c) = cancel {
            c.check()?;
        }
        match http().get(url).send().await {
            Ok(res) if res.status().is_success() => match res.json::<ManifestJson>().await {
                Ok(data) if !data.versions.is_empty() => {
                    let mut guard = cache().lock().await;
                    *guard = Some(Cached {
                        at: now_ms(),
                        mirror: mirror.to_string(),
                        data: data.clone(),
                    });
                    return Ok(data);
                }
                Ok(_) => last_err = "版本列表为空".into(),
                Err(e) => last_err = e.to_string(),
            },
            Ok(res) => last_err = format!("HTTP {}", res.status().as_u16()),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("无法获取 Minecraft 版本列表：{last_err}"))
}

pub async fn fetch_remote_versions(mirror: &str) -> Result<VersionList, String> {
    let data = fetch_manifest(mirror, None).await?;
    let map = |v: &ManifestEntry| RemoteVersion {
        id: v.id.clone(),
        kind: v.kind.clone(),
        release_time: v.release_time.clone(),
        url: v.url.clone(),
    };
    let releases: Vec<RemoteVersion> = data
        .versions
        .iter()
        .filter(|v| v.kind == "release")
        .map(map)
        .collect();
    let snapshots: Vec<RemoteVersion> = data
        .versions
        .iter()
        .filter(|v| v.kind == "snapshot")
        .map(map)
        .collect();
    Ok(VersionList {
        releases,
        snapshots,
        latest: data.latest,
    })
}

pub async fn resolve_remote_version(id: &str, mirror: &str) -> Result<RemoteVersion, String> {
    let list = fetch_remote_versions(mirror).await?;
    list.releases
        .into_iter()
        .chain(list.snapshots)
        .find(|v| v.id == id)
        .ok_or_else(|| format!("官方版本列表中找不到 {id}"))
}

pub async fn fetch_version_json(
    id: &str,
    mirror: &str,
    official_url: Option<&str>,
    cancel: Option<&Cancel>,
) -> Result<VersionJson, String> {
    let mut urls: Vec<String> = Vec::new();
    if mirror == "bmclapi" {
        urls.push(bmclapi_version_json(id));
    }
    if let Some(u) = official_url {
        urls.push(u.to_string());
    }
    if urls.is_empty() {
        urls.push(format!("https://piston-meta.mojang.com/v1/packages/x/{id}.json"));
    }

    let mut last_err = String::from("未知错误");
    for url in &urls {
        if let Some(c) = cancel {
            c.check()?;
        }
        match http().get(url).send().await {
            Ok(res) if res.status().is_success() => match res.json::<VersionJson>().await {
                Ok(json) if !json.id.is_empty() => return Ok(json),
                Ok(_) => last_err = "版本 JSON 格式错误".into(),
                Err(e) => last_err = e.to_string(),
            },
            Ok(res) => last_err = format!("HTTP {}", res.status().as_u16()),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("无法获取版本 {id} 的 JSON：{last_err}"))
}

pub async fn fetch_fabric_loaders(game_version: &str) -> Result<Vec<FabricLoader>, String> {
    let url = format!(
        "{FABRIC_META}/v2/versions/loader/{}",
        urlencoding(game_version)
    );
    #[derive(Deserialize)]
    struct Item {
        loader: Loader,
    }
    #[derive(Deserialize)]
    struct Loader {
        version: String,
        #[serde(default)]
        stable: bool,
    }
    let res = http().get(&url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!(
            "Fabric 加载器列表获取失败：HTTP {}",
            res.status().as_u16()
        ));
    }
    let list: Vec<Item> = res.json().await.map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .map(|i| FabricLoader {
            version: i.loader.version,
            stable: i.loader.stable,
        })
        .collect())
}

pub async fn fetch_fabric_profile(
    game_version: &str,
    loader_version: &str,
) -> Result<VersionJson, String> {
    let url = format!(
        "{FABRIC_META}/v2/versions/loader/{}/{}/profile/json",
        urlencoding(game_version),
        urlencoding(loader_version)
    );
    let res = http().get(&url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    res.json::<VersionJson>().await.map_err(|e| e.to_string())
}

/// 保存版本 JSON 到 versions/<id>/<id>.json
pub async fn save_version_json(game_dir: &str, id: &str, json: &VersionJson) -> Result<(), String> {
    let dir = Path::new(game_dir).join("versions").join(id);
    ensure_dir(&dir).await.map_err(|e| e.to_string())?;
    write_json_atomic(&dir.join(format!("{id}.json")), json).await
}

pub async fn fetch_bytes_public(url: &str) -> Result<Vec<u8>, String> {
    fetch_bytes(url, false).await
}

/// 极简 percent-encoding，仅用于版本号/加载器版本这类安全字符。
pub fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}