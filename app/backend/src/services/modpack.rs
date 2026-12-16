//! 整合包导入：支持 Modrinth (.mrpack) 与普通压缩包 overrides 结构。

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::util::{ensure_dir, normalize_join, read_json_opt, write_json_atomic};

#[derive(Deserialize, Debug, Default)]
struct MrpackIndex {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version_id: String,
    #[serde(default)]
    dependencies: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    files: Vec<MrpackFile>,
}

#[derive(Deserialize, Debug, Default)]
struct MrpackFile {
    #[serde(default)]
    path: String,
    #[serde(default)]
    hashes: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
}

pub async fn import(game_dir: &str, file: &str) -> Result<String, String> {
    let path = Path::new(file);
    if !path.exists() {
        return Err(format!("文件不存在：{file}"));
    }
    let is_mrpack = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase() == "mrpack")
        .unwrap_or(false);

    let instance_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "imported".into());
    let safe_name: String = instance_name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '-' })
        .collect();
    let target = Path::new(game_dir).join("versions").join(&safe_name);
    ensure_dir(&target).await.map_err(|e| e.to_string())?;

    let zip_file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(zip_file).map_err(|e| format!("无法读取压缩包：{e}"))?;

    if is_mrpack {
        let index_text = {
            let mut entry = archive
                .by_name("modrinth.index.json")
                .map_err(|_| "压缩包内缺少 modrinth.index.json".to_string())?;
            let mut text = String::new();
            entry.read_to_string(&mut text).map_err(|e| e.to_string())?;
            text
        };
        let index: MrpackIndex = serde_json::from_str(&index_text)
            .map_err(|e| format!("modrinth.index.json 解析失败：{e}"))?;

        // 下载依赖文件
        let mut queue = Vec::new();
        for f in &index.files {
            let Some(url) = f.downloads.first() else { continue };
            let rel = f.path.trim_start_matches('/');
            if rel.is_empty() {
                continue;
            }
            let sha1 = f.hashes.get("sha1").and_then(|v| v.as_str()).map(|s| s.to_string());
            queue.push(super::downloader::Task {
                urls: vec![url.clone()],
                dest: normalize_join(&target, rel),
                sha1,
                size: if f.file_size > 0 { Some(f.file_size) } else { None },
                verify_hash: true,
                label: Some(rel.to_string()),
            });
        }
        for task in queue {
            super::downloader::ensure_file(&task, None, |_| {}).await?;
        }

        // overrides / client-overrides
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().map(|n| n.replace('\\', "/")).unwrap_or_default();
            let rel = if let Some(r) = name.strip_prefix("overrides/") {
                r.to_string()
            } else if let Some(r) = name.strip_prefix("client-overrides/") {
                r.to_string()
            } else {
                continue;
            };
            if rel.is_empty() || entry.is_dir() {
                continue;
            }
            let dest = normalize_join(&target, &rel);
            if let Some(parent) = dest.parent() {
                let _ = ensure_dir(parent).await;
            }
            let mut buf = Vec::new();
            std::io::copy(&mut entry, &mut buf).map_err(|e| e.to_string())?;
            std::fs::write(&dest, buf).map_err(|e| e.to_string())?;
        }

        let game_version = index
            .dependencies
            .get("minecraft")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let loader = if index.dependencies.contains_key("fabric-loader") {
            "fabric"
        } else if index.dependencies.contains_key("quilt-loader") {
            "quilt"
        } else if index.dependencies.contains_key("neoforge") {
            "neoforge"
        } else if index.dependencies.contains_key("forge") {
            "forge"
        } else {
            "vanilla"
        };

        let mut json = serde_json::json!({
            "id": safe_name,
            "type": "release",
            "inheritsFrom": game_version,
            "mainClass": "",
            "libraries": [],
            "arguments": {"game": [], "jvm": []},
            "sclMeta": {"loader": loader, "imported": true, "name": index.name, "versionId": index.version_id}
        });
        // 继承原版的主类：由 resolve 阶段合并，这里留空即可
        if let Some(obj) = json.as_object_mut() {
            obj.remove("mainClass");
        }
        let json_path = target.join(format!("{safe_name}.json"));
        let text = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
        tokio::fs::write(&json_path, text).await.map_err(|e| e.to_string())?;
        return Ok(safe_name);
    }

    // 普通整合包：解压到实例目录，尊重 .minecraft 前缀
    ensure_dir(&target).await.map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map(|n| n.replace('\\', "/")).unwrap_or_default();
        if entry.is_dir() {
            continue;
        }
        let rel = name
            .strip_prefix(".minecraft/")
            .or_else(|| name.strip_prefix("minecraft/"))
            .unwrap_or(&name)
            .to_string();
        if rel.is_empty() {
            continue;
        }
        let dest = normalize_join(&target, &rel);
        if let Some(parent) = dest.parent() {
            let _ = ensure_dir(parent).await;
        }
        let mut buf = Vec::new();
        std::io::copy(&mut entry, &mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&dest, buf).map_err(|e| e.to_string())?;
    }

    // 若包内已带 version.json 则沿用，否则生成一个继承版
    let existing = read_json_opt::<serde_json::Value>(&target.join("version.json")).await;
    let game_version = existing
        .as_ref()
        .and_then(|v| v.get("inheritsFrom"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut json = serde_json::json!({
        "id": safe_name,
        "type": "release",
        "libraries": [],
        "arguments": {"game": [], "jvm": []}
    });
    if !game_version.is_empty() {
        json["inheritsFrom"] = serde_json::Value::String(game_version);
    }
    write_json_atomic(&target.join(format!("{safe_name}.json")), &json).await?;
    Ok(safe_name)
}

pub fn is_modpack(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".mrpack") || lower.ends_with(".zip")
}

fn _unused(_p: PathBuf) {}