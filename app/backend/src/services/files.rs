//! 存档、资源包、光影、日志等本地文件操作。

use std::path::{Path, PathBuf};

use super::types::{ContentEntry, SaveEntry};
use super::util::{ensure_dir, to_slash};

pub fn instance_root(game_dir: &str, memory: Option<&str>) -> PathBuf {
    match memory.filter(|m| !m.trim().is_empty()) {
        Some(m) => PathBuf::from(m),
        None => PathBuf::from(game_dir),
    }
}

pub async fn list_saves(game_dir: &str, memory: Option<&str>) -> Vec<SaveEntry> {
    let dir = instance_root(game_dir, memory).join("saves");
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        if !entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let level = entry.path().join("level.dat");
        if !level.exists() {
            continue;
        }
        let mtime = match tokio::fs::metadata(&level).await {
            Ok(meta) => meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
            Err(_) => 0,
        };
        out.push(SaveEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            mtime,
        });
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    out
}

pub async fn delete_save(game_dir: &str, memory: Option<&str>, name: &str) -> Result<(), String> {
    let dir = instance_root(game_dir, memory).join("saves").join(name);
    if !dir.exists() {
        return Err(format!("找不到存档：{name}"));
    }
    tokio::fs::remove_dir_all(&dir)
        .await
        .map_err(|e| format!("删除存档失败：{e}"))
}

pub async fn list_content(game_dir: &str, memory: Option<&str>, dir: &str) -> Vec<ContentEntry> {
    let safe: String = dir
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .collect();
    let target = instance_root(game_dir, memory).join(&safe);
    let Ok(mut rd) = tokio::fs::read_dir(&target).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let Ok(meta) = entry.metadata().await else { continue };
        if meta.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".part") || name.starts_with('.') {
            continue;
        }
        out.push(ContentEntry {
            name,
            size: meta.len(),
            mtime: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub async fn delete_content(
    game_dir: &str,
    memory: Option<&str>,
    dir: &str,
    name: &str,
) -> Result<(), String> {
    let safe: String = dir
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .collect();
    let target = instance_root(game_dir, memory).join(&safe).join(name);
    tokio::fs::remove_file(&target)
        .await
        .map_err(|e| format!("删除失败：{e}"))
}

pub async fn ensure_instance_dirs(game_dir: &str, memory: Option<&str>) -> String {
    let root = instance_root(game_dir, memory);
    for sub in ["mods", "saves", "resourcepacks", "shaderpacks", "screenshots", "logs"] {
        let _ = ensure_dir(&root.join(sub)).await;
    }
    to_slash(&root)
}

pub async fn open_dir(path: &str) -> Result<(), String> {
    ensure_dir(Path::new(path)).await.map_err(|e| e.to_string())?;
    opener(path)
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn opener(path: &str) -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开目录失败：{e}"))
}

pub fn open_url(url: &str) -> Result<(), String> {
    std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开链接失败：{e}"))
}

pub async fn list_logs(log_dir: &str) -> Vec<ContentEntry> {
    list_content(log_dir, None, "").await
}