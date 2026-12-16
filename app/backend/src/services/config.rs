//! 配置存储：settings.json 读写、默认值、版本目录扫描。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::types::{Account, LauncherConfig, StoreData, VersionSummary};
use super::util::{
    default_game_dir, ensure_dir, exists, offline_uuid, read_json_opt, suggested_memory_mb,
    to_slash, user_data_dir, write_json_atomic,
};
use super::version::{
    classify_loader, guess_game_version, read_version_json, required_java_major, scan_version_dir,
};

pub fn config_path() -> PathBuf {
    user_data_dir().join("settings.json")
}

pub fn logs_dir() -> PathBuf {
    user_data_dir().join("logs")
}

pub fn runtime_dir() -> PathBuf {
    user_data_dir().join("runtime")
}

pub fn bug_reports_dir() -> PathBuf {
    user_data_dir().join("bug-reports")
}

async fn detect_game_dir() -> String {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    let candidates = vec![
        home.join(".minecraft"),
        default_game_dir(),
        home.join("Library")
            .join("Application Support")
            .join("minecraft"),
    ];
    for dir in &candidates {
        if exists(&dir.join("versions")).await {
            return to_slash(dir);
        }
    }
    to_slash(&candidates[0])
}

pub async fn default_store() -> StoreData {
    let config = LauncherConfig {
        game_dir: detect_game_dir().await,
        max_memory: suggested_memory_mb(),
        ..Default::default()
    };
    let account = Account {
        id: "offline-default".into(),
        username: "Player".into(),
        uuid: offline_uuid("Player"),
        kind: "offline".into(),
        created_at: super::util::now_ms(),
        ..Default::default()
    };
    StoreData {
        config,
        accounts: vec![account.clone()],
        current_account_id: account.id,
    }
}

/// 用户可能选中 ModrinthApp 或其 profiles；SCL 需要的是带 versions/libraries/assets 的 meta。
pub fn normalize_game_dir(game_dir: &str) -> String {
    let path = Path::new(game_dir);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if name == "profiles" {
        if let Some(base) = path.parent() {
            if base.join("app.db").exists() && base.join("meta").join("versions").exists() {
                return to_slash(&base.join("meta"));
            }
        }
    }
    if path.join("meta").join("versions").exists() && !path.join("versions").exists() {
        return to_slash(&path.join("meta"));
    }
    to_slash(path)
}

/// 读取配置：缺字段用默认值补齐，账户列表为空时回退默认离线账户。
pub async fn load_store() -> StoreData {
    let base = default_store().await;
    let saved = read_json_opt::<StoreData>(&config_path()).await;
    let mut merged = match saved {
        Some(saved) => {
            let mut accounts = saved.accounts;
            if accounts.is_empty() {
                accounts = base.accounts.clone();
            }
            StoreData {
                config: saved.config,
                accounts,
                current_account_id: saved.current_account_id,
            }
        }
        None => base,
    };
    if merged.config.game_dir.trim().is_empty() {
        merged.config.game_dir = merged_default_game_dir();
    }
    if !merged
        .accounts
        .iter()
        .any(|a| a.id == merged.current_account_id)
    {
        merged.current_account_id = merged.accounts[0].id.clone();
    }
    merged.config.game_dir = normalize_game_dir(&merged.config.game_dir);
    let _ = save_store(&merged).await;
    merged
}

fn merged_default_game_dir() -> String {
    to_slash(&default_game_dir())
}

pub async fn save_store(data: &StoreData) -> Result<(), String> {
    ensure_dir(&user_data_dir()).await.map_err(|e| e.to_string())?;
    write_json_atomic(&config_path(), data).await
}

pub async fn save_config(patch: serde_json::Value) -> Result<StoreData, String> {
    let mut data = load_store().await;
    let mut current = serde_json::to_value(&data.config).map_err(|e| e.to_string())?;
    if let (Some(obj), Some(patch_obj)) = (current.as_object_mut(), patch.as_object()) {
        for (k, v) in patch_obj {
            if !v.is_null() {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    data.config = serde_json::from_value(current).map_err(|e| e.to_string())?;
    save_store(&data).await?;
    Ok(data)
}

/// 扫描 versions 目录并汇总展示所需信息。
pub async fn list_versions(game_dir: &str, last_played: &HashMap<String, i64>) -> Vec<VersionSummary> {
    let scanned = scan_version_dir(game_dir).await;
    let mut out = Vec::new();
    for item in scanned {
        let id = item.id.clone();
        let json = item.json.clone();
        let (loader, loader_version) = classify_loader(&json);
        let game_version = json
            .inherits_from
            .clone()
            .unwrap_or_else(|| guess_game_version(&id));

        let mut java_major = json
            .java_version
            .as_ref()
            .and_then(|j| j.major_version);
        if java_major.is_none() {
            if let Some(parent_id) = &json.inherits_from {
                let parent = read_version_json(game_dir, parent_id).await;
                java_major = parent
                    .java_version
                    .as_ref()
                    .and_then(|j| j.major_version);
            }
        }

        let own_jar = Path::new(game_dir)
            .join("versions")
            .join(&id)
            .join(format!("{id}.jar"));
        let mut has_jar = exists(&own_jar).await;
        if !has_jar {
            if let Some(parent) = &json.inherits_from {
                has_jar = exists(
                    &Path::new(game_dir)
                        .join("versions")
                        .join(parent)
                        .join(format!("{parent}.jar")),
                )
                .await;
            }
        }
        if !has_jar && json.inherits_from.is_none() {
            let dir = Path::new(game_dir).join("versions").join(&id);
            if let Ok(mut rd) = tokio::fs::read_dir(&dir).await {
                while let Ok(Some(entry)) = rd.next_entry().await {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(".jar")
                    {
                        has_jar = true;
                        break;
                    }
                }
            }
        }

        let broken = item.broken.clone();
        out.push(VersionSummary {
            id: id.clone(),
            kind: json.kind.clone().unwrap_or_else(|| "release".into()),
            loader,
            loader_version,
            game_version: Some(game_version.clone()),
            installed: has_jar && broken.is_none(),
            java_major: Some(required_java_major(&game_version, java_major)),
            last_played: last_played.get(&id).copied(),
            path: to_slash(&Path::new(game_dir).join("versions").join(&id)),
            has_jar,
            broken,
            ..Default::default()
        });
    }
    out.sort_by(|a, b| {
        let la = a.last_played.unwrap_or(0);
        let lb = b.last_played.unwrap_or(0);
        if la != lb {
            return lb.cmp(&la);
        }
        b.id.cmp(&a.id)
    });
    out
}