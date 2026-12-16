//! Mod 管理：启用/禁用、删除、打开目录。

use std::path::{Path, PathBuf};

use super::types::ModEntry;
use super::util::{ensure_dir, to_slash};

pub fn mods_dir(game_dir: &str, memory: Option<&str>) -> PathBuf {
    match memory {
        Some(m) if !m.trim().is_empty() => Path::new(m).join("mods"),
        _ => Path::new(game_dir).join("mods"),
    }
}

fn read_mod_meta(path: &Path) -> Option<(String, String)> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut candidates = vec!["fabric.mod.json".to_string(), "quilt.mod.json".to_string()];
    for i in 0..zip.len().min(400) {
        if let Ok(entry) = zip.by_index(i) {
            let name = entry.name().map(|n| n.to_string()).unwrap_or_default();
            if name == "META-INF/mods.toml" || name == "META-INF/neoforge.mods.toml" {
                candidates.push(name);
            }
        }
    }
    for candidate in candidates {
        if let Ok(mut entry) = zip.by_name(&candidate) {
            let mut text = String::new();
            use std::io::Read;
            if entry.read_to_string(&mut text).is_err() {
                continue;
            }
            if candidate.ends_with(".json") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    let title = v
                        .get("name")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| v.get("id").and_then(|x| x.as_str()))
                        .unwrap_or_default()
                        .to_string();
                    let version = v
                        .get("version")
                        .and_then(|x| x.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !title.is_empty() {
                        return Some((title, version));
                    }
                }
            } else {
                let re_name = regex::Regex::new(r#"displayName\s*=\s*"([^"]*)""#).ok()?;
                let re_ver = regex::Regex::new(r#"version\s*=\s*"([^"]*)""#).ok()?;
                let title = re_name
                    .captures(&text)
                    .map(|c| c[1].to_string())
                    .unwrap_or_default();
                let version = re_ver
                    .captures(&text)
                    .map(|c| c[1].to_string())
                    .unwrap_or_default();
                if !title.is_empty() {
                    return Some((title, version));
                }
            }
        }
    }
    None
}

pub async fn list_mods(game_dir: &str, memory: Option<&str>) -> Vec<ModEntry> {
    let dir = mods_dir(game_dir, memory);
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".jar") || lower.ends_with(".jar.disabled")) {
            continue;
        }
        let Ok(meta) = entry.metadata().await else { continue };
        let enabled = lower.ends_with(".jar");
        let (title, version) = if enabled {
            read_mod_meta(&entry.path()).unwrap_or((String::new(), String::new()))
        } else {
            (String::new(), String::new())
        };
        out.push(ModEntry {
            name,
            size: meta.len(),
            mtime: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
            enabled,
            title: if title.is_empty() { None } else { Some(title) },
            version: if version.is_empty() { None } else { Some(version) },
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub async fn toggle_mod(game_dir: &str, memory: Option<&str>, name: &str) -> Result<bool, String> {
    let dir = mods_dir(game_dir, memory);
    let src = dir.join(name);
    if !src.exists() {
        return Err(format!("找不到 Mod：{name}"));
    }
    let lower = name.to_ascii_lowercase();
    let (dest_name, now_enabled) = if lower.ends_with(".disabled") {
        (name.trim_end_matches(".disabled").to_string(), true)
    } else {
        (format!("{name}.disabled"), false)
    };
    let dest = dir.join(dest_name);
    tokio::fs::rename(&src, &dest)
        .await
        .map_err(|e| format!("切换失败：{e}"))?;
    Ok(now_enabled)
}

pub async fn delete_mod(game_dir: &str, memory: Option<&str>, name: &str) -> Result<(), String> {
    let dir = mods_dir(game_dir, memory);
    tokio::fs::remove_file(dir.join(name))
        .await
        .map_err(|e| format!("删除失败：{e}"))
}

pub async fn ensure_mods_dir(game_dir: &str, memory: Option<&str>) -> String {
    let dir = mods_dir(game_dir, memory);
    let _ = ensure_dir(&dir).await;
    to_slash(&dir)
}

pub async fn mod_names(game_dir: &str) -> Vec<String> {
    list_mods(game_dir, None)
        .await
        .into_iter()
        .filter(|m| m.enabled)
        .map(|m| m.name)
        .collect()
}