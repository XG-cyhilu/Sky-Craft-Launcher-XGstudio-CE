//! 命令层：前端 invoke 的入口，只做参数转换、状态读写与事件转发。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use base64::Engine;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::platform::state::AppState as RtState;
use crate::platform::window;
use crate::services::types::AppState as UiState;
use crate::services::types::*;
use crate::services::util::{ensure_dir, now_ms, offline_uuid, to_slash};
use crate::services::{
    bugreport, config, crash, files, forge, installer, java, java_download, launcher, manifest,
    microsoft, modpack, modrinth, mods, servers, update, version,
};

type App = AppHandle;
type St<'a> = State<'a, Arc<RtState>>;

fn memory_of(cfg: &LauncherConfig, version_id: Option<&str>) -> Option<String> {
    let id = version_id?;
    if cfg.isolated_versions.get(id).copied().unwrap_or(false) {
        Some(format!("{}/versions/{}", cfg.game_dir, id))
    } else {
        None
    }
}

async fn build_state(st: &Arc<RtState>, refresh_java: bool) -> UiState {
    let data = st.data.read().await.clone();
    let versions = config::list_versions(&data.config.game_dir, &data.config.last_played).await;
    let javas = java::detect_javas(Some(&data.config.java_path), refresh_java).await;
    let running = st.running.read().await.clone();
    UiState {
        config: data.config,
        accounts: data.accounts,
        current_account_id: data.current_account_id,
        versions,
        javas,
        running,
        app_version: crate::services::util::APP_VERSION.to_string(),
        platform: "win32".into(),
        total_mem_mb: crate::services::util::total_memory_mb(),
    }
}

#[tauri::command]
pub async fn app_state(st: St<'_>) -> Result<AppState, String> {
    Ok(build_state(&st, false).await)
}

#[tauri::command]
pub async fn app_refresh(st: St<'_>) -> Result<AppState, String> {
    java::clear_cache().await;
    Ok(build_state(&st, true).await)
}

#[tauri::command]
pub async fn fetch_versions(st: St<'_>) -> Result<VersionList, String> {
    let mirror = st.config().await.mirror;
    manifest::fetch_remote_versions(&mirror).await
}

#[tauri::command]
pub async fn fetch_fabric_loaders(game_version: String) -> Result<Vec<FabricLoader>, String> {
    manifest::fetch_fabric_loaders(&game_version).await
}

// ---------------------------------------------------------------------------
// 安装
// ---------------------------------------------------------------------------

fn install_ctx(app: &AppHandle, st: &Arc<RtState>, cfg: &LauncherConfig, id: &str, cancel: crate::services::util::Cancel) -> installer::InstallCtx {
    let app2 = app.clone();
    let st2 = st.clone();
    let emit: installer::ProgressFn = Arc::new(move |p| {
        let _ = app2.emit("install:progress", p);
    });
    let app3 = app.clone();
    let st3 = st2.clone();
    let log: installer::LogFn = Arc::new(move |text, level| {
        let line = LogLine {
            source: "launcher".into(),
            level,
            text,
            time: now_ms(),
        };
        let _ = app3.emit("log:line", line.clone());
        let st4 = st3.clone();
        tauri::async_runtime::spawn(async move {
            st4.push_log(line).await;
        });
    });
    let _ = id;
    installer::InstallCtx {
        game_dir: cfg.game_dir.clone(),
        mirror: cfg.mirror.clone(),
        cancel: Some(cancel),
        emit,
        log,
    }
}

async fn finish_install(app: &AppHandle, st: &Arc<RtState>) {
    st.installing.store(false, Ordering::SeqCst);
    *st.install_cancel.lock().await = None;
    let _ = app.emit("state:changed", ());
}

#[tauri::command]
pub async fn install(app: AppHandle, st: St<'_>, version_id: String) -> Result<InstallResult, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(InstallResult {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let ctx = install_ctx(&app, &st, &cfg, &version_id, cancel);
    let result = installer::install_version(&ctx, &version_id, None).await;
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(()) => InstallResult {
            ok: true,
            version_id: Some(version_id),
            error: None,
        },
        Err(e) => InstallResult {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FabricReq {
    pub game_version: String,
    #[serde(default)]
    pub loader_version: Option<String>,
}

#[tauri::command]
pub async fn install_fabric(app: AppHandle, st: St<'_>, req: FabricReq) -> Result<InstallResult, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(InstallResult {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let ctx = install_ctx(&app, &st, &cfg, &req.game_version, cancel);
    let result = installer::install_fabric(&ctx, &req.game_version, req.loader_version).await;
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(id) => InstallResult {
            ok: true,
            version_id: Some(id),
            error: None,
        },
        Err(e) => InstallResult {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

#[tauri::command]
pub async fn abort_install(st: St<'_>) -> Result<(), String> {
    if let Some(c) = st.install_cancel.lock().await.clone() {
        c.cancel();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 启动
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn launch(app: AppHandle, st: St<'_>, version_id: String, server: Option<String>) -> Result<LaunchResult, String> {
    let st = st.inner().clone();
    if st.running.read().await.is_some() {
        return Ok(LaunchResult {
            ok: false,
            error: Some("游戏已经在运行中".into()),
            ..Default::default()
        });
    }
    let data = st.data.read().await.clone();
    let account = data
        .accounts
        .iter()
        .find(|a| a.id == data.current_account_id)
        .or_else(|| data.accounts.first())
        .cloned()
        .unwrap_or_else(|| Account {
            id: "offline".into(),
            username: "Player".into(),
            uuid: offline_uuid("Player"),
            kind: "offline".into(),
            created_at: now_ms(),
            ..Default::default()
        });
    let javas = java::detect_javas(Some(&data.config.java_path), false).await;

    let app_log = app.clone();
    let st_log = st.clone();
    let on_log: launcher::LogFn = Arc::new(move |line: LogLine| {
        let _ = app_log.emit("log:line", line.clone());
        let st2 = st_log.clone();
        tauri::async_runtime::spawn(async move {
            st2.push_log(line).await;
        });
    });

    let app_exit = app.clone();
    let st_exit = st.clone();
    let version_for_exit = version_id.clone();
    let on_exit: launcher::ExitFn = Arc::new(move |code: i32| {
        let app = app_exit.clone();
        let st = st_exit.clone();
        let vid = version_for_exit.clone();
        tauri::async_runtime::spawn(async move {
            *st.running.write().await = None;
            let _ = app.emit("launch:exit", json!({ "code": code }));
            let logs = st.recent_logs().await;
            let log_file = st.current_log_file.read().await.clone();
            if let Some(report) = crash::analyze(Some(code), &logs, Some(vid), log_file) {
                let _ = app.emit("crash:report", report);
            }
            let _ = app.emit("state:changed", ());
        });
    });

    let app_java = app.clone();
    let ensure_java: launcher::EnsureJavaFn = Arc::new(move |major: u32| {
        let app = app_java.clone();
        Box::pin(async move {
            let path = java_download::ensure_java_runtime(major, |msg| {
                let _ = app.emit(
                    "log:line",
                    LogLine {
                        source: "launcher".into(),
                        level: "info".into(),
                        text: msg,
                        time: now_ms(),
                    },
                );
            })
            .await?;
            java::clear_cache().await;
            Ok(path)
        })
    });

    let log_dir = to_slash(&config::logs_dir());
    let memory = memory_of(&data.config, Some(&version_id));
    let data_dir = memory.unwrap_or_else(|| data.config.game_dir.clone());

    let opts = launcher::LaunchOptions {
        game_dir: data.config.game_dir.clone(),
        version_id: version_id.clone(),
        config: data.config.clone(),
        account,
        javas,
        on_log,
        on_exit,
        log_dir,
        server,
        data_dir: Some(data_dir),
        ensure_java: Some(ensure_java),
    };

    match launcher::launch_game(opts).await {
        Ok(out) => {
            *st.running.write().await = Some(RunningState {
                version_id: version_id.clone(),
                pid: out.pid,
                started_at: now_ms(),
            });
            *st.current_log_file.write().await = Some(out.log_file.clone());
            {
                let mut data = st.data.write().await;
                data.config.last_played.insert(version_id, now_ms());
                let _ = config::save_store(&data).await;
            }
            let _ = app.emit("state:changed", ());
            Ok(LaunchResult {
                ok: true,
                pid: Some(out.pid),
                error: None,
                log_file: Some(out.log_file),
            })
        }
        Err(e) => Ok(LaunchResult {
            ok: false,
            error: Some(e),
            ..Default::default()
        }),
    }
}

#[tauri::command]
pub async fn kill_game(st: St<'_>) -> Result<(), String> {
    if let Some(run) = st.running.read().await.clone() {
        launcher::kill_process(run.pid);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 配置与账户
// ---------------------------------------------------------------------------

async fn persist(st: &Arc<RtState>, data: &StoreData) -> Result<(), String> {
    config::save_store(data).await
}

async fn emit_config_changed(app: &AppHandle, cfg: &LauncherConfig) {
    let _ = app.emit(
        "config:changed",
        json!({ "tiltStrength": cfg.tilt_strength, "theme": cfg.theme }),
    );
}

#[tauri::command]
pub async fn save_config(app: AppHandle, st: St<'_>, patch: Value) -> Result<AppState, String> {
    let st = st.inner().clone();
    let mut data = st.data.read().await.clone();
    let mut current = serde_json::to_value(&data.config).map_err(|e| e.to_string())?;
    if let (Some(obj), Some(patch_obj)) = (current.as_object_mut(), patch.as_object()) {
        for (k, v) in patch_obj {
            if !v.is_null() {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    data.config = serde_json::from_value(current).map_err(|e| e.to_string())?;
    data.config.game_dir = config::normalize_game_dir(&data.config.game_dir);
    persist(&st, &data).await?;
    st.dynamic_window
        .store(data.config.dynamic_window, Ordering::SeqCst);
    *st.data.write().await = data.clone();
    emit_config_changed(&app, &data.config).await;
    if let Some(c) = st.install_cancel.lock().await.clone() {
        let _ = c;
    }
    let _ = app.emit("state:changed", ());
    Ok(build_state(&st, false).await)
}

#[tauri::command]
pub async fn save_account(app: AppHandle, st: St<'_>, username: String) -> Result<AppState, String> {
    let st = st.inner().clone();
    let name = username.trim().to_string();
    if name.len() < 3 || name.len() > 16 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("用户名只能包含字母、数字和下划线，长度 3-16".into());
    }
    let mut data = st.data.write().await;
    let current_id = data.current_account_id.clone();
    if let Some(acc) = data.accounts.iter_mut().find(|a| a.id == current_id) {
        acc.username = name.clone();
        if acc.kind == "offline" {
            acc.uuid = offline_uuid(&name);
        }
    }
    let snapshot = data.clone();
    drop(data);
    persist(&st, &snapshot).await?;
    let _ = app.emit("state:changed", ());
    Ok(build_state(&st, false).await)
}

#[tauri::command]
pub async fn add_account(app: AppHandle, st: St<'_>, username: String) -> Result<AppState, String> {
    let st = st.inner().clone();
    let name = username.trim().to_string();
    if name.len() < 3 || name.len() > 16 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("用户名只能包含字母、数字和下划线，长度 3-16".into());
    }
    let mut data = st.data.write().await;
    let account = Account {
        id: format!("offline-{}", uuid::Uuid::new_v4()),
        username: name.clone(),
        uuid: offline_uuid(&name),
        kind: "offline".into(),
        created_at: now_ms(),
        ..Default::default()
    };
    data.accounts.push(account.clone());
    data.current_account_id = account.id;
    let snapshot = data.clone();
    drop(data);
    persist(&st, &snapshot).await?;
    let _ = app.emit("state:changed", ());
    Ok(build_state(&st, false).await)
}

#[tauri::command]
pub async fn open_account(app: AppHandle) -> Result<(), String> {
    let _ = app.emit("account:open", json!({ "returnHome": false }));
    Ok(())
}

#[tauri::command]
pub async fn switch_account(app: AppHandle, st: St<'_>, id: String) -> Result<AppState, String> {
    let st = st.inner().clone();
    let mut data = st.data.write().await;
    if !data.accounts.iter().any(|a| a.id == id) {
        return Err("账户不存在".into());
    }
    data.current_account_id = id;
    let snapshot = data.clone();
    drop(data);
    persist(&st, &snapshot).await?;
    let _ = app.emit("state:changed", ());
    Ok(build_state(&st, false).await)
}

#[tauri::command]
pub async fn delete_account(app: AppHandle, st: St<'_>, id: String) -> Result<AppState, String> {
    let st = st.inner().clone();
    let mut data = st.data.write().await;
    if data.accounts.len() <= 1 {
        return Err("至少需要保留一个账户".into());
    }
    data.accounts.retain(|a| a.id != id);
    if data.current_account_id == id {
        data.current_account_id = data.accounts[0].id.clone();
    }
    let snapshot = data.clone();
    drop(data);
    persist(&st, &snapshot).await?;
    let _ = app.emit("state:changed", ());
    Ok(build_state(&st, false).await)
}

// ---------------------------------------------------------------------------
// 对话框
// ---------------------------------------------------------------------------

fn file_path_string(p: tauri_plugin_dialog::FilePath) -> String {
    p.into_path()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[tauri::command]
pub async fn pick_java(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let picked = app2
            .dialog()
            .file()
            .add_filter("Java", &["exe"])
            .blocking_pick_file();
        let _ = tx.send(picked.map(file_path_string));
    });
    Ok(rx.await.unwrap_or(None))
}

#[tauri::command]
pub async fn pick_dir(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let picked = app2.dialog().file().blocking_pick_folder();
        let _ = tx.send(picked.map(file_path_string));
    });
    Ok(rx.await.unwrap_or(None))
}

#[tauri::command]
pub async fn pick_modpack(app: AppHandle) -> Result<String, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let picked = app2
            .dialog()
            .file()
            .add_filter("整合包", &["mrpack", "zip"])
            .blocking_pick_file();
        let _ = tx.send(picked.map(file_path_string).unwrap_or_default());
    });
    Ok(rx.await.unwrap_or_default())
}

#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mods_installed: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[tauri::command]
pub async fn import_modpack(app: AppHandle, st: St<'_>, file: String) -> Result<ImportResult, String> {
    let st = st.inner().clone();
    let cfg = st.config().await;
    match modpack::import(&cfg.game_dir, &file).await {
        Ok(id) => {
            let _ = app.emit("state:changed", ());
            Ok(ImportResult {
                ok: true,
                instance_id: Some(id),
                base_version: None,
                loader: None,
                mods_installed: None,
                error: None,
            })
        }
        Err(e) => Ok(ImportResult {
            ok: false,
            error: Some(e),
            ..Default::default()
        }),
    }
}

// ---------------------------------------------------------------------------
// 系统
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn open_path(target: String) -> Result<(), String> {
    let p = std::path::Path::new(&target);
    if p.is_file() {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    files::opener(&target)
}

#[tauri::command]
pub async fn open_external(url: String) -> Result<(), String> {
    files::open_url(&url)
}

#[tauri::command]
pub async fn open_logs() -> Result<(), String> {
    let dir = to_slash(&config::logs_dir());
    files::open_dir(&dir).await
}

// ---------------------------------------------------------------------------
// 更新与 Java
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub available: bool,
    pub current: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<UpdateInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[tauri::command]
pub async fn check_update(app: AppHandle, st: St<'_>) -> Result<UpdateCheckResult, String> {
    let cfg = st.config().await;
    match update::check(&cfg.update_url).await {
        Some(info) => {
            let _ = app.emit("update:available", info.clone());
            Ok(UpdateCheckResult {
                available: true,
                current: crate::services::util::APP_VERSION.into(),
                info: Some(info),
                error: None,
            })
        }
        None => Ok(UpdateCheckResult {
            available: false,
            current: crate::services::util::APP_VERSION.into(),
            info: None,
            error: None,
        }),
    }
}

#[derive(serde::Serialize)]
pub struct OkPath {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[tauri::command]
pub async fn download_update(app: AppHandle, url: String) -> Result<OkPath, String> {
    let app2 = app.clone();
    match update::download(&url, move |received, total| {
        let _ = app2.emit("update:download-progress", json!({ "received": received, "total": total }));
    })
    .await
    {
        Ok(path) => Ok(OkPath {
            ok: true,
            path: Some(path),
            error: None,
        }),
        Err(e) => Ok(OkPath {
            ok: false,
            path: None,
            error: Some(e),
        }),
    }
}

#[tauri::command]
pub async fn download_java(app: AppHandle, major: u32) -> Result<OkPath, String> {
    let app2 = app.clone();
    let result = java_download::ensure_java_runtime(major, move |msg| {
        let _ = app2.emit(
            "log:line",
            LogLine {
                source: "launcher".into(),
                level: "info".into(),
                text: msg,
                time: now_ms(),
            },
        );
    })
    .await;
    java::clear_cache().await;
    let _ = app.emit("state:changed", ());
    match result {
        Ok(path) => Ok(OkPath {
            ok: true,
            path: Some(path),
            error: None,
        }),
        Err(e) => Ok(OkPath {
            ok: false,
            path: None,
            error: Some(e),
        }),
    }
}

// ---------------------------------------------------------------------------
// 问题反馈
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn bug_context(st: St<'_>) -> Result<BugContext, String> {
    let st = st.inner().clone();
    let data = st.data.read().await.clone();
    let logs = st
        .recent_logs()
        .await
        .iter()
        .rev()
        .take(120)
        .map(|l| l.text.clone())
        .collect::<Vec<_>>();
    let versions = config::list_versions(&data.config.game_dir, &data.config.last_played)
        .await
        .into_iter()
        .map(|v| v.id)
        .collect();
    let mods = mods::mod_names(&data.config.game_dir).await;
    let javas = java::detect_javas(Some(&data.config.java_path), false).await;
    let current = javas.first().cloned();
    let selected = if data.config.selected_version.is_empty() {
        None
    } else {
        Some(data.config.selected_version.clone())
    };
    Ok(bugreport::collect_context(
        &data.config.game_dir,
        selected,
        current.as_ref().map(|j| j.path.clone()),
        current.as_ref().map(|j| j.major),
        versions,
        mods,
        logs,
    )
    .await)
}

#[tauri::command]
pub async fn submit_bug(st: St<'_>, submit: BugSubmit) -> Result<BugSubmitResult, String> {
    let ctx = bug_context(st).await?;
    Ok(bugreport::submit(&submit, &ctx, "").await)
}

#[tauri::command]
pub async fn export_bug(submit: BugSubmit, st: St<'_>) -> Result<OkPath, String> {
    let ctx = bug_context(st).await?;
    match bugreport::export(&submit, &ctx).await {
        Ok(path) => Ok(OkPath {
            ok: true,
            path: Some(path),
            error: None,
        }),
        Err(e) => Ok(OkPath {
            ok: false,
            path: None,
            error: Some(e),
        }),
    }
}

#[tauri::command]
pub async fn pick_bug_screenshot(app: AppHandle) -> Result<Option<Screenshot>, String> {
    let Some(path) = pick_image(app).await else {
        return Ok(None);
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("读取截图失败：{e}"))?;
    let ext = std::path::Path::new(&path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "png".into());
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    let data_url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    Ok(Some(Screenshot {
        name: crate::services::util::basename(&path),
        data_url,
    }))
}

async fn pick_image(app: AppHandle) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif"])
            .blocking_pick_file();
        let _ = tx.send(picked.map(file_path_string));
    });
    rx.await.unwrap_or(None)
}

// ---------------------------------------------------------------------------
// 窗口与通知
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn egg_bounce(app: AppHandle) -> Result<(), String> {
    window::bounce(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn egg_fall(app: AppHandle, st: St<'_>) -> Result<(), String> {
    let st = st.inner().clone();
    window::egg_fall(&app, &st).await;
    Ok(())
}

#[tauri::command]
pub async fn egg_clang() -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub async fn open_manager(app: AppHandle, st: St<'_>, view: String) -> Result<(), String> {
    let st = st.inner().clone();
    window::switch_view(&app, &st, false, Some(view)).await;
    Ok(())
}

#[tauri::command]
pub async fn focus_home(app: AppHandle, st: St<'_>) -> Result<(), String> {
    let st = st.inner().clone();
    window::switch_view(&app, &st, true, None).await;
    Ok(())
}

#[tauri::command]
pub async fn minimize_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = window::main_window(&app) {
        let _ = win.minimize();
    }
    Ok(())
}

#[tauri::command]
pub async fn close_window(app: AppHandle) -> Result<(), String> {
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn fit_window(app: AppHandle, st: St<'_>, height: f64) -> Result<(), String> {
    let st = st.inner().clone();
    window::fit_height(&app, &st, height).await;
    Ok(())
}

#[tauri::command]
pub async fn resize_window(app: AppHandle, st: St<'_>, width: f64, height: f64) -> Result<(), String> {
    let st = st.inner().clone();
    window::resize_window(&app, &st, width, height).await;
    Ok(())
}

#[tauri::command]
pub async fn notify(app: AppHandle, st: St<'_>, kind: String, text: String) -> Result<(), String> {
    let st = st.inner().clone();
    window::show_notification(&app, &st, &kind, &text).await
}

#[tauri::command]
pub async fn dismiss_notification(app: AppHandle) -> Result<(), String> {
    window::dismiss_notifications(&app);
    Ok(())
}

// ---------------------------------------------------------------------------
// 版本管理
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, Default)]
pub struct OkError {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repaired: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

#[tauri::command]
pub async fn delete_version(app: AppHandle, st: St<'_>, id: String) -> Result<OkError, String> {
    let st = st.inner().clone();
    let cfg = st.config().await;
    let dir = std::path::Path::new(&cfg.game_dir).join("versions").join(&id);
    if !dir.exists() {
        return Ok(OkError {
            ok: false,
            error: Some("版本不存在".into()),
            ..Default::default()
        });
    }
    match tokio::fs::remove_dir_all(&dir).await {
        Ok(()) => {
            let _ = app.emit("state:changed", ());
            Ok(OkError {
                ok: true,
                ..Default::default()
            })
        }
        Err(e) => Ok(OkError {
            ok: false,
            error: Some(format!("删除失败：{e}")),
            ..Default::default()
        }),
    }
}

#[tauri::command]
pub async fn check_version(app: AppHandle, st: St<'_>, id: String) -> Result<OkError, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(OkError {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let resolved = match version::resolve_version(&cfg.game_dir, &id).await {
        Ok(r) => r,
        Err(e) => {
            finish_install(&app, &st).await;
            return Ok(OkError {
                ok: false,
                error: Some(e),
                ..Default::default()
            });
        }
    };
    let features = version::default_features(false);
    let (_, missing) = launcher::build_classpath(&resolved, &cfg.game_dir, &features);
    let missing_count = missing.len() as u32;
    let result = if missing_count == 0 {
        Ok(())
    } else {
        let ctx = install_ctx(&app, &st, &cfg, &id, cancel);
        installer::repair_version(&ctx, &id).await
    };
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(()) => OkError {
            ok: true,
            missing: Some(missing_count),
            repaired: Some(missing_count > 0),
            cancelled: Some(false),
            error: None,
        },
        Err(e) if e == "已取消" => OkError {
            ok: false,
            cancelled: Some(true),
            ..Default::default()
        },
        Err(e) => OkError {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

// ---------------------------------------------------------------------------
// Mod / 存档 / 资源包 / 服务器
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_mods(st: St<'_>, version_id: Option<String>) -> Result<Vec<ModEntry>, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(mods::list_mods(&cfg.game_dir, mem.as_deref()).await)
}

#[tauri::command]
pub async fn toggle_mod(st: St<'_>, name: String, version_id: Option<String>) -> Result<bool, String> {
    let st = st.inner().clone();
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    mods::toggle_mod(&cfg.game_dir, mem.as_deref(), &name).await
}

#[tauri::command]
pub async fn delete_mod(st: St<'_>, name: String, version_id: Option<String>) -> Result<bool, String> {
    let st = st.inner().clone();
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(mods::delete_mod(&cfg.game_dir, mem.as_deref(), &name).await.is_ok())
}

#[tauri::command]
pub async fn list_saves(st: St<'_>, version_id: Option<String>) -> Result<Vec<SaveEntry>, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(files::list_saves(&cfg.game_dir, mem.as_deref()).await)
}

#[tauri::command]
pub async fn delete_save(st: St<'_>, name: String, version_id: Option<String>) -> Result<bool, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(files::delete_save(&cfg.game_dir, mem.as_deref(), &name).await.is_ok())
}

#[tauri::command]
pub async fn list_content(st: St<'_>, dir: String, version_id: Option<String>) -> Result<Vec<ContentEntry>, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(files::list_content(&cfg.game_dir, mem.as_deref(), &dir).await)
}

#[tauri::command]
pub async fn search_content(kind: String, query: String, game_version: Option<String>) -> Result<Vec<ProjectHit>, String> {
    modrinth::search(&kind, &query, game_version.as_deref()).await
}

#[derive(serde::Serialize)]
pub struct OkFile {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[tauri::command]
pub async fn install_content(st: St<'_>, kind: String, id: String, game_version: Option<String>, version_id: Option<String>) -> Result<OkFile, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    match modrinth::install(&cfg.game_dir, mem.as_deref(), &kind, &id, game_version.as_deref(), None).await {
        Ok(file) => Ok(OkFile {
            ok: true,
            file: Some(file.clone()),
            files: Some(vec![file]),
            error: None,
        }),
        Err(e) => Ok(OkFile {
            ok: false,
            file: None,
            files: None,
            error: Some(e),
        }),
    }
}

#[tauri::command]
pub async fn delete_content(st: St<'_>, dir: String, name: String, version_id: Option<String>) -> Result<bool, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, version_id.as_deref());
    Ok(files::delete_content(&cfg.game_dir, mem.as_deref(), &dir, &name).await.is_ok())
}

#[derive(serde::Serialize)]
pub struct ForgeVersions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
}

#[tauri::command]
pub async fn forge_versions(mc: String) -> Result<ForgeVersions, String> {
    let list = forge::forge_versions(&mc).await?;
    Ok(ForgeVersions {
        recommended: list.first().cloned(),
        latest: list.first().cloned(),
    })
}

#[tauri::command]
pub async fn install_forge(app: AppHandle, st: St<'_>, mc: String, forge_version: String) -> Result<OkError, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(OkError {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let ctx = install_ctx(&app, &st, &cfg, &mc, cancel);
    let javas = java::detect_javas(None, false).await;
    let java_path = java::pick_java(&javas, 8).map(|j| j.path);
    let result = forge::install_forge(&ctx, &mc, &forge_version, java_path).await;
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(id) => OkError {
            ok: true,
            error: None,
            ..Default::default()
        },
        Err(e) => OkError {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

#[derive(serde::Serialize)]
pub struct LoaderVer {
    pub version: String,
}

#[tauri::command]
pub async fn quilt_loaders(mc: String) -> Result<Vec<LoaderVer>, String> {
    let list = forge::quilt_versions(&mc).await?;
    Ok(list.into_iter().map(|version| LoaderVer { version }).collect())
}

#[tauri::command]
pub async fn install_quilt(app: AppHandle, st: St<'_>, mc: String, loader: String) -> Result<OkError, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(OkError {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let ctx = install_ctx(&app, &st, &cfg, &mc, cancel);
    let result = installer::install_quilt(&ctx, &mc, Some(loader)).await;
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(id) if !id.is_empty() => OkError {
            ok: true,
            error: None,
            ..Default::default()
        },
        Ok(_) => OkError {
            ok: false,
            cancelled: Some(true),
            ..Default::default()
        },
        Err(e) => OkError {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

#[tauri::command]
pub async fn neo_versions(mc: String) -> Result<Vec<String>, String> {
    forge::neoforge_versions(&mc).await
}

#[tauri::command]
pub async fn install_neoforge(app: AppHandle, st: St<'_>, mc: String, version: String) -> Result<OkError, String> {
    let st = st.inner().clone();
    if st.installing.swap(true, Ordering::SeqCst) {
        return Ok(OkError {
            ok: false,
            error: Some("已有安装任务正在进行".into()),
            ..Default::default()
        });
    }
    let cancel = crate::services::util::Cancel::new();
    *st.install_cancel.lock().await = Some(cancel.clone());
    let cfg = st.config().await;
    let ctx = install_ctx(&app, &st, &cfg, &mc, cancel);
    let javas = java::detect_javas(None, false).await;
    let java_path = java::pick_java(&javas, 8).map(|j| j.path);
    let result = forge::install_neoforge(&ctx, &mc, &version, java_path).await;
    finish_install(&app, &st).await;
    Ok(match result {
        Ok(_) => OkError {
            ok: true,
            ..Default::default()
        },
        Err(e) => OkError {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
    })
}

#[tauri::command]
pub async fn list_servers(st: St<'_>, version_id: Option<String>) -> Result<Vec<ServerEntry>, String> {
    let cfg = st.config().await;
    let root = files::instance_root(&cfg.game_dir, memory_of(&cfg, version_id.as_deref()).as_deref());
    Ok(servers::read_servers(&root.to_string_lossy()).await)
}

#[tauri::command]
pub async fn save_servers(st: St<'_>, entries: Vec<ServerEntry>, version_id: Option<String>) -> Result<bool, String> {
    let cfg = st.config().await;
    let root = files::instance_root(&cfg.game_dir, memory_of(&cfg, version_id.as_deref()).as_deref());
    Ok(servers::write_servers(&root.to_string_lossy(), &entries).await.is_ok())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchModsReq {
    pub query: String,
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
}

#[tauri::command]
pub async fn search_mods(req: SearchModsReq) -> Result<Vec<ProjectHit>, String> {
    modrinth::search("mod", &req.query, req.game_version.as_deref()).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallModReq {
    pub id: String,
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
}

#[tauri::command]
pub async fn install_mod(st: St<'_>, req: InstallModReq) -> Result<OkFile, String> {
    let cfg = st.config().await;
    let mem = memory_of(&cfg, req.version_id.as_deref());
    match modrinth::install(
        &cfg.game_dir,
        mem.as_deref(),
        "mod",
        &req.id,
        req.game_version.as_deref(),
        req.loader.as_deref(),
    )
    .await
    {
        Ok(file) => Ok(OkFile {
            ok: true,
            file: Some(file.clone()),
            files: Some(vec![file]),
            error: None,
        }),
        Err(e) => Ok(OkFile {
            ok: false,
            file: None,
            files: None,
            error: Some(e),
        }),
    }
}

// ---------------------------------------------------------------------------
// 微软登录
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCodeOut {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: i64,
}

#[tauri::command]
pub async fn ms_start(st: St<'_>) -> Result<DeviceCodeOut, String> {
    let cfg = st.config().await;
    let dc = microsoft::start_device_code(&cfg.ms_client_id).await?;
    Ok(DeviceCodeOut {
        device_code: dc.device_code,
        user_code: dc.user_code,
        verification_uri: dc.verification_uri,
        interval: dc.interval,
    })
}

#[derive(serde::Serialize)]
pub struct MsPollOut {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<AppState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

async fn store_ms_account(app: &AppHandle, st: &Arc<RtState>, account: Account) -> Result<AppState, String> {
    {
        let mut data = st.data.write().await;
        match data.accounts.iter_mut().find(|a| a.id == account.id) {
            Some(existing) => *existing = account.clone(),
            None => data.accounts.push(account.clone()),
        }
        data.current_account_id = account.id.clone();
        let snapshot = data.clone();
        drop(data);
        persist(st, &snapshot).await?;
    }
    let _ = app.emit("state:changed", ());
    Ok(build_state(st, false).await)
}

#[tauri::command]
pub async fn ms_poll(app: AppHandle, st: St<'_>, device_code: String) -> Result<MsPollOut, String> {
    let st_arc = st.inner().clone();
    let cfg = st_arc.config().await;
    match microsoft::poll_device_code(&cfg.ms_client_id, &device_code).await {
        Ok(res) if res.pending == Some(true) => Ok(MsPollOut {
            status: "pending".into(),
            state: None,
            error: None,
        }),
        Ok(res) => {
            let account = res.account.ok_or_else(|| "登录未返回账户".to_string())?;
            let state = store_ms_account(&app, &st_arc, account).await?;
            Ok(MsPollOut {
                status: "done".into(),
                state: Some(state),
                error: None,
            })
        }
        Err(e) => Ok(MsPollOut {
            status: "error".into(),
            state: None,
            error: Some(e),
        }),
    }
}

#[tauri::command]
pub async fn ms_complete(app: AppHandle, st: St<'_>, code: String) -> Result<MsPollOut, String> {
    let st_arc = st.inner().clone();
    let cfg = st_arc.config().await;
    match microsoft::complete_live_code(&code).await {
        Ok(account) => {
            let state = store_ms_account(&app, &st_arc, account).await?;
            Ok(MsPollOut {
                status: "done".into(),
                state: Some(state),
                error: None,
            })
        }
        Err(e) => Ok(MsPollOut {
            status: "error".into(),
            state: None,
            error: Some(e),
        }),
    }
}

#[tauri::command]
pub async fn ms_web_login(app: AppHandle, st: St<'_>) -> Result<(), String> {
    let st_arc = st.inner().clone();
    // 打开内置登录窗，加载 Live 授权页
    let win = tauri::WebviewWindowBuilder::new(
        &app,
        window::LOGIN,
        tauri::WebviewUrl::External(
            "https://login.live.com/oauth20_authorize.srf?client_id=00000000402b5328&response_type=code&scope=service%3A%3Auser.auth.xboxlive.com%3A%3AMBI_SSL&redirect_uri=https%3A%2F%2Flogin.live.com%2Foauth20_desktop.srf&prompt=select_account"
                .parse()
                .map_err(|e| format!("{e}"))?,
        ),
    )
    .title("SCL 微软登录")
    .inner_size(520.0, 680.0)
    .center()
    .build()
    .map_err(|e| format!("创建登录窗口失败：{e}"))?;

    let app2 = app.clone();
    let st2 = st_arc.clone();
    tauri::async_runtime::spawn(async move {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        loop {
            if std::time::Instant::now() > deadline {
                let _ = app2.emit("ms:result", json!({ "ok": false, "error": "登录超时，请重试" }));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            let url = match app2.get_webview_window(window::LOGIN) {
                Some(w) => w.url().map(|u| u.to_string()).unwrap_or_default(),
                None => break,
            };
            if let Some(code) = extract_code(&url) {
                match microsoft::complete_live_code(&code).await {
                    Ok(account) => match store_ms_account(&app2, &st2, account).await {
                        Ok(state) => {
                            let _ = app2.emit("ms:result", json!({ "ok": true, "state": state }));
                        }
                        Err(e) => {
                            let _ = app2.emit("ms:result", json!({ "ok": false, "error": e }));
                        }
                    },
                    Err(e) => {
                        let _ = app2.emit("ms:result", json!({ "ok": false, "error": e }));
                    }
                }
                break;
            }
            if url.contains("oauth20_desktop.srf") && url.contains("error=") {
                let _ = app2.emit("ms:result", json!({ "ok": false, "error": "微软授权被取消或拒绝" }));
                break;
            }
        }
        if let Some(w) = app2.get_webview_window(window::LOGIN) {
            let _ = w.close();
        }
    });
    let _ = win;
    Ok(())
}

fn extract_code(url: &str) -> Option<String> {
    if !url.contains("oauth20_desktop.srf") || !url.contains("code=") {
        return None;
    }
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some(v) = pair.strip_prefix("code=") {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

#[tauri::command]
pub async fn open_login_window(app: AppHandle, info: Value) -> Result<(), String> {
    window::open_login_window(&app, &info)
}

#[tauri::command]
pub async fn close_login_window(app: AppHandle) -> Result<(), String> {
    window::close_login_window(&app);
    Ok(())
}

// ---------------------------------------------------------------------------
// 日志
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn recent_logs(st: St<'_>) -> Result<Vec<LogLine>, String> {
    Ok(st.recent_logs().await)
}