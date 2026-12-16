//! 问题反馈：收集环境信息、提交或导出到本地。

use std::path::{Path, PathBuf};

use serde_json::json;

use super::types::{BugContext, BugSubmit, BugSubmitResult};
use super::util::{ensure_dir, http_insecure, now_iso, total_memory_mb, APP_VERSION};

pub const DEFAULT_BUG_ENDPOINT: &str = "";

pub async fn collect_context(
    game_dir: &str,
    selected_version: Option<String>,
    java: Option<String>,
    java_major: Option<u32>,
    versions: Vec<String>,
    mods: Vec<String>,
    log_lines: Vec<String>,
) -> BugContext {
    BugContext {
        app_version: APP_VERSION.to_string(),
        os: format!("{} {}", "Windows", os_version()),
        arch: std::env::consts::ARCH.to_string(),
        locale: std::env::var("LANG").unwrap_or_else(|_| "zh-CN".into()),
        total_mem: total_memory_mb(),
        game_dir: game_dir.to_string(),
        selected_version,
        java,
        java_major,
        versions,
        mods,
        logs: log_lines,
    }
}

fn os_version() -> String {
    std::env::var("OS").unwrap_or_else(|_| "unknown".into())
}

fn report_dir() -> PathBuf {
    super::config::bug_reports_dir()
}

pub async fn submit(payload: &BugSubmit, context: &BugContext, endpoint: &str) -> BugSubmitResult {
    let body = json!({
        "title": payload.title,
        "category": payload.category,
        "description": payload.description,
        "steps": payload.steps,
        "contact": payload.contact,
        "logs": if payload.include_logs { json!(context.logs) } else { json!([]) },
        "system": if payload.include_system { json!({
            "appVersion": context.app_version,
            "os": context.os,
            "arch": context.arch,
            "totalMem": context.total_mem,
            "java": context.java,
            "javaMajor": context.java_major,
        })} else { json!(null) },
        "mods": if payload.include_mods { json!(context.mods) } else { json!([]) },
        "screenshots": payload.screenshots.clone().unwrap_or_default(),
        "context": context,
        "createdAt": now_iso(),
    });

    if !endpoint.trim().is_empty() {
        match http_insecure()
            .post(endpoint)
            .json(&body)
            .send()
            .await
        {
            Ok(res) if res.status().is_success() => {
                let value: serde_json::Value = res.json().await.unwrap_or(json!({}));
                return BugSubmitResult {
                    ok: true,
                    id: value["id"].as_str().map(|s| s.to_string()),
                    ..Default::default()
                };
            }
            Ok(res) => {
                let local = write_local(&body).await;
                return BugSubmitResult {
                    ok: false,
                    error: Some(format!("服务器返回 HTTP {}", res.status().as_u16())),
                    local_path: local,
                    ..Default::default()
                };
            }
            Err(e) => {
                let local = write_local(&body).await;
                return BugSubmitResult {
                    ok: false,
                    error: Some(format!("提交失败：{e}")),
                    local_path: local,
                    ..Default::default()
                };
            }
        }
    }

    let local = write_local(&body).await;
    BugSubmitResult {
        ok: local.is_some(),
        id: Some(format!("local-{}", chrono::Local::now().format("%Y%m%d%H%M%S"))),
        local_path: local,
        ..Default::default()
    }
}

async fn write_local(body: &serde_json::Value) -> Option<String> {
    let dir = report_dir();
    ensure_dir(&dir).await.ok()?;
    let name = format!("bug-report-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let path = dir.join(&name);
    let text = serde_json::to_string_pretty(body).ok()?;
    tokio::fs::write(&path, text).await.ok()?;
    Some(path.to_string_lossy().to_string())
}

pub async fn export(payload: &BugSubmit, context: &BugContext) -> Result<String, String> {
    let body = json!({
        "title": payload.title,
        "category": payload.category,
        "description": payload.description,
        "steps": payload.steps,
        "logs": if payload.include_logs { json!(context.logs) } else { json!([]) },
        "context": context,
        "screenshots": payload.screenshots.clone().unwrap_or_default(),
        "createdAt": now_iso(),
    });
    let desk = super::util::desktop_dir();
    let dir = Path::new(&desk);
    ensure_dir(dir).await.map_err(|e| e.to_string())?;
    let name = format!("SCL-反馈-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let path = dir.join(name);
    let text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
    tokio::fs::write(&path, text)
        .await
        .map_err(|e| format!("导出失败：{e}"))?;
    Ok(path.to_string_lossy().to_string())
}