//! Modrinth 搜索与安装。

use std::path::Path;

use serde_json::json;

use super::types::ProjectHit;
use super::util::{ensure_dir, http};

const API: &str = "https://api.modrinth.com/v2";

pub fn project_type(kind: &str) -> &'static str {
    match kind {
        "resourcepack" | "resourcepacks" => "resourcepack",
        "shader" | "shaders" | "shaderpack" => "shader",
        "datapack" | "datapacks" => "datapack",
        "modpack" | "modpacks" => "modpack",
        _ => "mod",
    }
}

pub async fn search(kind: &str, query: &str, game_version: Option<&str>) -> Result<Vec<ProjectHit>, String> {
    let ptype = project_type(kind);
    let mut facets = vec![vec![format!("project_type:{ptype}")]];
    if let Some(gv) = game_version.filter(|s| !s.is_empty()) {
        facets.push(vec![format!("versions:{gv}")]);
    }
    let url = format!(
        "{API}/search?query={}&limit=20&index=relevance&facets={}",
        super::manifest::urlencoding(query),
        urlencoding(&serde_json::to_string(&facets).unwrap_or_default())
    );
    let res = http()
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("搜索失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("搜索失败：HTTP {}", res.status().as_u16()));
    }
    let value: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    let hits = value["hits"].as_array().cloned().unwrap_or_default();
    Ok(hits
        .into_iter()
        .map(|h| ProjectHit {
            id: h["project_id"].as_str().unwrap_or_default().to_string(),
            title: h["title"].as_str().unwrap_or_default().to_string(),
            description: h["description"].as_str().unwrap_or_default().to_string(),
            icon: h["icon_url"].as_str().map(|s| s.to_string()),
            downloads: h["downloads"].as_u64().unwrap_or(0),
            source: Some("modrinth".into()),
        })
        .collect())
}

fn target_dir(game_dir: &str, memory: Option<&str>, kind: &str) -> std::path::PathBuf {
    let base = match memory.filter(|m| !m.trim().is_empty()) {
        Some(m) => std::path::PathBuf::from(m),
        None => Path::new(game_dir).to_path_buf(),
    };
    let sub = match project_type(kind) {
        "resourcepack" => "resourcepacks",
        "shader" => "shaderpacks",
        "datapack" => "saves",
        "modpack" => "modpacks",
        _ => "mods",
    };
    base.join(sub)
}

pub async fn install(
    game_dir: &str,
    memory: Option<&str>,
    kind: &str,
    project_id: &str,
    game_version: Option<&str>,
    loader: Option<&str>,
) -> Result<String, String> {
    let ptype = project_type(kind);
    let mut loaders: Vec<String> = Vec::new();
    if let Some(l) = loader.filter(|l| !l.is_empty() && *l != "vanilla") {
        loaders.push(match l {
            "neoforge" => "neoforge".into(),
            "forge" => "forge".into(),
            "fabric" => "fabric".into(),
            "quilt" => "quilt".into(),
            other => other.into(),
        });
    }
    if ptype == "mod" && loaders.is_empty() {
        loaders = vec!["fabric".into(), "forge".into(), "neoforge".into(), "quilt".into()];
    }
    let mut query = vec![format!("project_id={project_id}")];
    if let Some(gv) = game_version.filter(|s| !s.is_empty()) {
        query.push(format!(
            "game_versions={}",
            urlencoding(&json!([gv]).to_string())
        ));
    }
    if !loaders.is_empty() {
        query.push(format!("loaders={}", urlencoding(&json!(loaders).to_string())));
    }
    let url = format!("{API}/project/{project_id}/version?{}", query.join("&"));
    let res = http()
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("获取版本失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!(
            "没有找到适配该游戏版本的文件（HTTP {}）",
            res.status().as_u16()
        ));
    }
    let versions: Vec<serde_json::Value> = res.json().await.map_err(|e| e.to_string())?;
    let chosen = versions
        .first()
        .ok_or_else(|| "没有找到适配的文件".to_string())?;
    let files = chosen["files"].as_array().cloned().unwrap_or_default();
    let file = files
        .iter()
        .find(|f| f["primary"].as_bool().unwrap_or(false))
        .or_else(|| files.first())
        .ok_or_else(|| "版本没有可下载的文件".to_string())?;
    let download = file["url"].as_str().unwrap_or_default().to_string();
    let filename = file["filename"]
        .as_str()
        .unwrap_or("download.jar")
        .to_string();
    let hashes = file["hashes"]["sha1"].as_str().map(|s| s.to_string());
    let size = file["size"].as_u64();

    let dir = target_dir(game_dir, memory, kind);
    ensure_dir(&dir).await.map_err(|e| e.to_string())?;
    let dest = dir.join(&filename);
    let task = super::downloader::Task {
        urls: vec![download],
        dest,
        sha1: hashes,
        size,
        verify_hash: true,
        label: Some(filename.clone()),
    };
    super::downloader::ensure_file(&task, None, |_| {}).await?;
    Ok(filename)
}

/// 分类 Modrinth 搜索结果对应的安装目录名。
pub fn sub_dir(kind: &str) -> &'static str {
    project_type(kind)
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}