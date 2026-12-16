//! 安装器：Mojang 版本 JSON → 客户端/依赖库/资源索引/资源对象。
//! 所有下载走 downloader（镜像回退 + SHA1 校验），带进度与取消。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::Value;

use super::downloader::{ensure_file, Task};
use super::manifest::{
    fetch_fabric_loaders, fetch_fabric_profile, fetch_version_json, resolve_remote_version,
};
use super::mirror::{candidates, QUILT_META};
use super::types::InstallProgress;
use super::util::{
    ensure_dir, http, map_limit, normalize_join, now_ms, write_json_atomic, Cancel,
};
use super::version::{
    collect_natives, default_features, is_native_lib, maven_path, resolve_version, rules_allow,
    Library, VersionJson,
};

pub type ProgressFn = Arc<dyn Fn(InstallProgress) + Send + Sync>;
pub type LogFn = Arc<dyn Fn(String, String) + Send + Sync>;

pub struct InstallCtx {
    pub game_dir: String,
    pub mirror: String,
    pub cancel: Option<Cancel>,
    pub emit: ProgressFn,
    pub log: LogFn,
}

impl InstallCtx {
    pub fn logln(&self, msg: impl Into<String>) {
        (self.log)(msg.into(), "info".into());
    }
    pub fn warn(&self, msg: impl Into<String>) {
        (self.log)(msg.into(), "warn".into());
    }
    pub fn error(&self, msg: impl Into<String>) {
        (self.log)(msg.into(), "error".into());
    }
}

#[derive(Clone)]
struct QueueItem {
    dest: PathBuf,
    urls: Vec<String>,
    sha1: Option<String>,
    size: Option<u64>,
    verify_hash: bool,
    label: String,
    optional: bool,
}

struct Meter {
    id: String,
    emit: ProgressFn,
    total_files: AtomicU64,
    done_files: AtomicU64,
    total_bytes: AtomicU64,
    done_bytes: AtomicU64,
    last_emit: Mutex<Instant>,
    last_bytes: Mutex<u64>,
    speed: Mutex<u64>,
    phase: Mutex<(String, String)>,
    finished: Mutex<bool>,
}

impl Meter {
    fn new(id: &str, emit: ProgressFn) -> Self {
        Self {
            id: id.to_string(),
            emit,
            total_files: AtomicU64::new(0),
            done_files: AtomicU64::new(0),
            total_bytes: AtomicU64::new(0),
            done_bytes: AtomicU64::new(0),
            last_emit: Mutex::new(Instant::now()),
            last_bytes: Mutex::new(0),
            speed: Mutex::new(0),
            phase: Mutex::new(("prepare".into(), "准备中".into())),
            finished: Mutex::new(false),
        }
    }

    fn snapshot(&self, error: Option<String>) -> InstallProgress {
        let (phase, label) = self.phase.lock().unwrap().clone();
        InstallProgress {
            id: self.id.clone(),
            phase,
            label,
            current: self.done_files.load(Ordering::Relaxed),
            total: self.total_files.load(Ordering::Relaxed),
            bytes: self.done_bytes.load(Ordering::Relaxed),
            total_bytes: self.total_bytes.load(Ordering::Relaxed),
            speed: *self.speed.lock().unwrap(),
            error,
        }
    }

    fn set_phase(&self, phase: &str, label: &str) {
        *self.phase.lock().unwrap() = (phase.to_string(), label.to_string());
        self.flush(true);
    }

    fn add_total(&self, bytes: u64) {
        self.total_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.total_files.fetch_add(1, Ordering::Relaxed);
    }

    fn add_done(&self, bytes: u64) {
        self.done_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.done_files.fetch_add(1, Ordering::Relaxed);
        self.flush(false);
    }

    fn flush(&self, force: bool) {
        if *self.finished.lock().unwrap() {
            return;
        }
        let do_emit = {
            let mut last = self.last_emit.lock().unwrap();
            let now = Instant::now();
            if force || now.duration_since(*last).as_millis() > 200 {
                *last = now;
                true
            } else {
                false
            }
        };
        if !do_emit {
            return;
        }
        let done = self.done_bytes.load(Ordering::Relaxed);
        let mut last_bytes = self.last_bytes.lock().unwrap();
        let delta = done.saturating_sub(*last_bytes);
        *last_bytes = done;
        drop(last_bytes);
        let instant = delta; // 约 200ms 窗口，速度按字节/秒近似
        {
            let mut speed = self.speed.lock().unwrap();
            *speed = if *speed == 0 {
                instant * 5
            } else {
                (*speed * 3 + instant * 2) / 5
            };
        }
        (self.emit)(self.snapshot(None));
    }

    fn finish(&self, phase: &str, label: &str, error: Option<String>) {
        *self.phase.lock().unwrap() = (phase.to_string(), label.to_string());
        *self.finished.lock().unwrap() = true;
        let mut snap = self.snapshot(error);
        snap.speed = 0;
        (self.emit)(snap);
    }
}

async fn run_queue(
    items: Vec<QueueItem>,
    meter: &Meter,
    cancel: Option<&Cancel>,
    concurrency: usize,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for item in items {
        let key = item.dest.to_string_lossy().to_string();
        if seen.insert(key) {
            unique.push(item);
        }
    }

    let meter_bytes = Arc::new(AtomicU64::new(0));
    let cancel_owned = cancel.cloned();

    let results = map_limit(unique, concurrency, cancel_owned.clone(), {
        let meter_bytes = meter_bytes.clone();
        let cancel_owned = cancel_owned.clone();
        move |item: QueueItem| {
            let meter_bytes = meter_bytes.clone();
            let cancel_owned = cancel_owned.clone();
            async move {
                let expected = item.size.unwrap_or(0);
                let mut downloaded: u64 = 0;
                let task = Task {
                    urls: item.urls.clone(),
                    dest: item.dest.clone(),
                    sha1: item.sha1.clone(),
                    size: item.size,
                    verify_hash: item.verify_hash,
                    label: Some(item.label.clone()),
                };
                let result = ensure_file(&task, cancel_owned.as_ref(), |n| {
                    downloaded += n;
                    meter_bytes.fetch_add(n, Ordering::Relaxed);
                })
                .await;
                match result {
                    Ok(outcome) => {
                        if !outcome.downloaded && expected > 0 {
                            downloaded = expected;
                            meter_bytes.fetch_add(expected, Ordering::Relaxed);
                        } else if outcome.downloaded && expected == 0 {
                            downloaded = outcome.bytes;
                        }
                        Ok(())
                    }
                    Err(e) => {
                        if item.optional || e == "已取消" {
                            if e == "已取消" {
                                return Err(e);
                            }
                            Ok(())
                        } else {
                            Err(e)
                        }
                    }
                }
            }
        }
    })
    .await;

    let total = meter_bytes.load(Ordering::Relaxed);
    if total > 0 {
        meter.add_done(total);
    } else {
        meter.add_done(0);
    }
    let _ = results?;
    Ok(())
}

fn lib_urls(url: &str, mirror: &str) -> Vec<String> {
    candidates(url, mirror)
}

pub async fn install_version(ctx: &InstallCtx, version_id: &str, official_url: Option<String>) -> Result<(), String> {
    let meter = Arc::new(Meter::new(version_id, ctx.emit.clone()));
    let with_err = |err: String| -> Result<(), String> {
        if err == "已取消" {
            meter.finish("cancelled", "已取消安装", None);
            ctx.warn("安装已取消");
            return Ok(());
        }
        meter.finish("error", "安装失败", Some(err.clone()));
        ctx.error(format!("安装失败：{err}"));
        Err(err)
    };

    match install_version_inner(ctx, version_id, official_url, &meter).await {
        Ok(()) => {
            meter.finish("done", "安装完成", None);
            ctx.logln(format!("版本 {version_id} 安装完成"));
            Ok(())
        }
        Err(e) => with_err(e),
    }
}

async fn install_version_inner(
    ctx: &InstallCtx,
    version_id: &str,
    official_url: Option<String>,
    meter: &Arc<Meter>,
) -> Result<(), String> {
    meter.set_phase("prepare", "获取版本信息");
    ctx.logln(format!("开始安装 {version_id}"));

    let mut url = official_url;
    if url.is_none() {
        url = resolve_remote_version(version_id, &ctx.mirror)
            .await
            .ok()
            .map(|v| v.url);
    }
    let json = fetch_version_json(version_id, &ctx.mirror, url.as_deref(), ctx.cancel.as_ref()).await?;
    let version_dir = Path::new(&ctx.game_dir).join("versions").join(version_id);
    ensure_dir(&version_dir).await.map_err(|e| e.to_string())?;
    write_json_atomic(&version_dir.join(format!("{version_id}.json")), &json).await?;

    // 客户端 jar
    if let Some(client) = json.downloads.as_ref().and_then(|d| d.get("client")).cloned() {
        if let Some(client_url) = client.url.clone() {
            meter.set_phase("client", "下载客户端");
            meter.add_total(client.size.unwrap_or(0));
            run_queue(
                vec![QueueItem {
                    dest: version_dir.join(format!("{version_id}.jar")),
                    urls: lib_urls(&client_url, &ctx.mirror),
                    sha1: client.sha1.clone(),
                    size: client.size,
                    verify_hash: true,
                    label: format!("{version_id}.jar"),
                    optional: false,
                }],
                meter,
                ctx.cancel.as_ref(),
                1,
            )
            .await?;
        }
    }

    // 依赖库 + 原生库
    meter.set_phase("libraries", "下载依赖库");
    let libs = json.libraries.clone().unwrap_or_default();
    let features = default_features(false);
    let mut queue: Vec<QueueItem> = Vec::new();
    for lib in &libs {
        if !rules_allow(&lib.rules, &features) || is_native_lib(lib) {
            continue;
        }
        let artifact = match lib.downloads.as_ref().and_then(|d| d.artifact.clone()) {
            Some(a) if a.url.is_some() => a,
            _ => match maven_path(&lib.name) {
                Some(path) => {
                    let base = lib
                        .url
                        .clone()
                        .unwrap_or_else(|| "https://libraries.minecraft.net/".into());
                    super::version::DownloadArtifact {
                        path: Some(path.clone()),
                        url: Some(format!("{}/{}", base.trim_end_matches('/'), path)),
                        sha1: None,
                        size: None,
                    }
                }
                None => continue,
            },
        };
        let Some(download_url) = artifact.url.clone() else {
            continue;
        };
        let rel = artifact
            .path
            .clone()
            .or_else(|| maven_path(&lib.name))
            .unwrap_or_else(|| {
                download_url
                    .rsplit('/')
                    .next()
                    .unwrap_or("library.jar")
                    .to_string()
            });
        queue.push(QueueItem {
            dest: normalize_join(&Path::new(&ctx.game_dir).join("libraries"), &rel),
            urls: lib_urls(&download_url, &ctx.mirror),
            sha1: artifact.sha1.clone(),
            size: artifact.size,
            verify_hash: true,
            label: rel,
            optional: lib.natives.is_some()
                && lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()).is_none(),
        });
    }
    for native in collect_natives(&libs, &features) {
        let art = native.artifact;
        let Some(download_url) = art.url.clone() else {
            continue;
        };
        let rel = art
            .path
            .clone()
            .or_else(|| maven_path(&native.lib.name))
            .unwrap_or_else(|| {
                download_url
                    .rsplit('/')
                    .next()
                    .unwrap_or("native.jar")
                    .to_string()
            });
        queue.push(QueueItem {
            dest: normalize_join(&Path::new(&ctx.game_dir).join("libraries"), &rel),
            urls: lib_urls(&download_url, &ctx.mirror),
            sha1: art.sha1.clone(),
            size: art.size,
            verify_hash: true,
            label: rel,
            optional: false,
        });
    }
    for item in &queue {
        meter.add_total(item.size.unwrap_or(0));
    }
    run_queue(queue, meter, ctx.cancel.as_ref(), 8).await?;

    // 日志配置
    if let Some(log_file) = json
        .logging
        .as_ref()
        .and_then(|l| l.client.as_ref())
        .map(|c| c.file.clone())
    {
        if !log_file.url.is_empty() {
            meter.set_phase("libraries", "下载日志配置");
            meter.add_total(log_file.size.unwrap_or(0));
            run_queue(
                vec![QueueItem {
                    dest: Path::new(&ctx.game_dir)
                        .join("assets")
                        .join("log_configs")
                        .join(&log_file.id),
                    urls: lib_urls(&log_file.url, &ctx.mirror),
                    sha1: log_file.sha1.clone(),
                    size: log_file.size,
                    verify_hash: true,
                    label: log_file.id.clone(),
                    optional: false,
                }],
                meter,
                ctx.cancel.as_ref(),
                1,
            )
            .await?;
        }
    }

    // 资源索引
    let index_info = json
        .asset_index
        .clone()
        .ok_or_else(|| "版本 JSON 缺少 assetIndex，无法下载游戏资源".to_string())?;
    if index_info.url.is_empty() {
        return Err("版本 JSON 缺少 assetIndex，无法下载游戏资源".into());
    }
    meter.set_phase("assets", "下载资源索引");
    meter.add_total(index_info.size.unwrap_or(0));
    let index_dest = Path::new(&ctx.game_dir)
        .join("assets")
        .join("indexes")
        .join(format!("{}.json", index_info.id));
    run_queue(
        vec![QueueItem {
            dest: index_dest.clone(),
            urls: lib_urls(&index_info.url, &ctx.mirror),
            sha1: index_info.sha1.clone(),
            size: index_info.size,
            verify_hash: true,
            label: format!("{}.json", index_info.id),
            optional: false,
        }],
        meter,
        ctx.cancel.as_ref(),
        1,
    )
    .await?;

    // 资源对象
    #[derive(Deserialize)]
    struct IndexObject {
        hash: String,
        #[serde(default)]
        size: u64,
    }
    #[derive(Deserialize)]
    struct IndexRoot {
        #[serde(default)]
        objects: serde_json::Map<String, Value>,
        #[serde(default)]
        #[serde(rename = "virtual")]
        is_virtual: bool,
    }

    let raw = tokio::fs::read_to_string(&index_dest)
        .await
        .map_err(|e| e.to_string())?;
    let index: IndexRoot = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("资源索引解析失败：{e}"))?;

    let objects: Vec<(String, IndexObject)> = index
        .objects
        .iter()
        .filter_map(|(name, value)| {
            serde_json::from_value::<IndexObject>(value.clone())
                .ok()
                .map(|o| (name.clone(), o))
        })
        .collect();

    meter.set_phase("assets", &format!("下载游戏资源（{} 个文件）", objects.len()));
    let mut asset_queue = Vec::new();
    for (name, obj) in &objects {
        let prefix = &obj.hash[0..2];
        let url = format!("https://resources.download.minecraft.net/{prefix}/{}", obj.hash);
        asset_queue.push(QueueItem {
            dest: Path::new(&ctx.game_dir)
                .join("assets")
                .join("objects")
                .join(prefix)
                .join(&obj.hash),
            urls: candidates(&url, &ctx.mirror),
            sha1: Some(obj.hash.clone()),
            size: Some(obj.size),
            verify_hash: false,
            label: name.clone(),
            optional: false,
        });
    }
    for item in &asset_queue {
        meter.add_total(item.size.unwrap_or(0));
    }
    run_queue(asset_queue, meter, ctx.cancel.as_ref(), 16).await?;

    // 1.6 以前的版本需要 assets/virtual/<index>/<原路径>
    if index.is_virtual {
        meter.set_phase("assets", "生成旧版资源目录");
        let virt_dir = Path::new(&ctx.game_dir)
            .join("assets")
            .join("virtual")
            .join(&index_info.id);
        for (name, obj) in &objects {
            let prefix = &obj.hash[0..2];
            let src = Path::new(&ctx.game_dir)
                .join("assets")
                .join("objects")
                .join(prefix)
                .join(&obj.hash);
            let dest = normalize_join(&virt_dir, name);
            if let Some(parent) = dest.parent() {
                let _ = ensure_dir(parent).await;
            }
            let _ = tokio::fs::copy(&src, &dest).await;
        }
        ctx.logln(format!("已生成旧版资源目录 {}", virt_dir.display()));
    }

    Ok(())
}

/// 修复版本：重新走一遍安装流程，已存在且校验通过的文件会被跳过。
pub async fn repair_version(ctx: &InstallCtx, version_id: &str) -> Result<(), String> {
    install_version(ctx, version_id, None).await
}

async fn vanilla_ready(game_dir: &str, version_id: &str) -> bool {
    let json = Path::new(game_dir)
        .join("versions")
        .join(version_id)
        .join(format!("{version_id}.json"));
    let jar = Path::new(game_dir)
        .join("versions")
        .join(version_id)
        .join(format!("{version_id}.jar"));
    json.exists() && jar.exists()
}

pub async fn install_fabric(
    ctx: &InstallCtx,
    version_id: &str,
    loader_version: Option<String>,
) -> Result<String, String> {
    let meter = Arc::new(Meter::new(&format!("fabric-{version_id}"), ctx.emit.clone()));
    let result = install_fabric_inner(ctx, version_id, loader_version, &meter).await;
    match result {
        Ok(id) => {
            meter.finish("done", &format!("Fabric 安装完成"), None);
            Ok(id)
        }
        Err(e) if e == "已取消" => {
            meter.finish("cancelled", "已取消安装", None);
            Ok(String::new())
        }
        Err(e) => {
            meter.finish("error", "安装失败", Some(e.clone()));
            ctx.error(format!("Fabric 安装失败：{e}"));
            Err(e)
        }
    }
}

async fn install_fabric_inner(
    ctx: &InstallCtx,
    version_id: &str,
    loader_version: Option<String>,
    meter: &Arc<Meter>,
) -> Result<String, String> {
    if !vanilla_ready(&ctx.game_dir, version_id).await {
        ctx.logln(format!("先安装原版 {version_id}"));
        install_version(ctx, version_id, None).await?;
    }
    meter.set_phase("prepare", "获取 Fabric 加载器");
    let loaders = fetch_fabric_loaders(version_id).await?;
    if loaders.is_empty() {
        return Err(format!("Fabric 暂不支持 {version_id}"));
    }
    let chosen = match &loader_version {
        Some(v) => loaders.iter().find(|l| &l.version == v).cloned(),
        None => loaders
            .iter()
            .find(|l| l.stable)
            .cloned()
            .or_else(|| loaders.first().cloned()),
    }
    .ok_or_else(|| match &loader_version {
        Some(v) => format!("找不到 Fabric 加载器 {v}"),
        None => "找不到可用的 Fabric 加载器".to_string(),
    })?;
    ctx.logln(format!("使用 Fabric Loader {}", chosen.version));

    let profile = fetch_fabric_profile(version_id, &chosen.version).await?;
    let id = profile.id.clone();
    let dir = Path::new(&ctx.game_dir).join("versions").join(&id);
    ensure_dir(&dir).await.map_err(|e| e.to_string())?;
    write_json_atomic(&dir.join(format!("{id}.json")), &profile).await?;

    meter.set_phase("libraries", "下载 Fabric 依赖");
    let mut queue = Vec::new();
    for lib in profile.libraries.clone().unwrap_or_default() {
        let rel = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .or_else(|| maven_path(&lib.name));
        let Some(rel) = rel else { continue };
        let url = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.url.clone())
            .unwrap_or_else(|| {
                format!(
                    "{}/{}",
                    lib.url
                        .clone()
                        .unwrap_or_else(|| "https://maven.fabricmc.net/".into())
                        .trim_end_matches('/'),
                    rel
                )
            });
        queue.push(QueueItem {
            dest: normalize_join(&Path::new(&ctx.game_dir).join("libraries"), &rel),
            urls: vec![url],
            sha1: lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .and_then(|a| a.sha1.clone()),
            size: lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .and_then(|a| a.size),
            verify_hash: true,
            label: rel,
            optional: false,
        });
    }
    for item in &queue {
        meter.add_total(item.size.unwrap_or(0));
    }
    run_queue(queue, meter, ctx.cancel.as_ref(), 8).await?;
    resolve_version(&ctx.game_dir, &id).await?;
    ctx.logln(format!("已安装 {id}"));
    Ok(id)
}

pub async fn install_quilt(
    ctx: &InstallCtx,
    version_id: &str,
    loader_version: Option<String>,
) -> Result<String, String> {
    let meter = Arc::new(Meter::new(&format!("quilt-{version_id}"), ctx.emit.clone()));
    let result = install_quilt_inner(ctx, version_id, loader_version, &meter).await;
    match result {
        Ok(id) => {
            meter.finish("done", "Quilt 安装完成", None);
            Ok(id)
        }
        Err(e) if e == "已取消" => {
            meter.finish("cancelled", "已取消安装", None);
            Ok(String::new())
        }
        Err(e) => {
            meter.finish("error", "安装失败", Some(e.clone()));
            ctx.error(format!("Quilt 安装失败：{e}"));
            Err(e)
        }
    }
}

async fn install_quilt_inner(
    ctx: &InstallCtx,
    version_id: &str,
    loader_version: Option<String>,
    meter: &Arc<Meter>,
) -> Result<String, String> {
    if !vanilla_ready(&ctx.game_dir, version_id).await {
        ctx.logln(format!("先安装原版 {version_id}"));
        install_version(ctx, version_id, None).await?;
    }
    meter.set_phase("prepare", "获取 Quilt 加载器");
    #[derive(Deserialize)]
    struct Item {
        loader: Loader,
    }
    #[derive(Deserialize)]
    struct Loader {
        version: String,
    }
    let list: Vec<Item> = http()
        .get(format!("{QUILT_META}/versions/loader/{version_id}"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if list.is_empty() {
        return Err(format!("Quilt 暂不支持 {version_id}"));
    }
    let chosen = loader_version.unwrap_or_else(|| list[0].loader.version.clone());
    ctx.logln(format!("使用 Quilt Loader {chosen}"));
    let profile: VersionJson = http()
        .get(format!(
            "{QUILT_META}/versions/loader/{version_id}/{chosen}/profile/json"
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let id = profile.id.clone();
    let dir = Path::new(&ctx.game_dir).join("versions").join(&id);
    ensure_dir(&dir).await.map_err(|e| e.to_string())?;
    write_json_atomic(&dir.join(format!("{id}.json")), &profile).await?;

    meter.set_phase("libraries", "下载 Quilt 依赖");
    let mut queue = Vec::new();
    for lib in profile.libraries.clone().unwrap_or_default() {
        let rel = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .or_else(|| maven_path(&lib.name));
        let Some(rel) = rel else { continue };
        let url = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.url.clone())
            .unwrap_or_else(|| {
                format!(
                    "{}/{}",
                    lib.url
                        .clone()
                        .unwrap_or_else(|| "https://maven.quiltmc.org/repository/release/".into())
                        .trim_end_matches('/'),
                    rel
                )
            });
        queue.push(QueueItem {
            dest: normalize_join(&Path::new(&ctx.game_dir).join("libraries"), &rel),
            urls: vec![url],
            sha1: lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .and_then(|a| a.sha1.clone()),
            size: lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .and_then(|a| a.size),
            verify_hash: true,
            label: rel,
            optional: false,
        });
    }
    for item in &queue {
        meter.add_total(item.size.unwrap_or(0));
    }
    run_queue(queue, meter, ctx.cancel.as_ref(), 8).await?;
    resolve_version(&ctx.game_dir, &id).await?;
    Ok(id)
}

/// 供 UI 手动推送一条进度（如 Forge 安装器运行阶段）。
pub fn push_progress(emit: &ProgressFn, id: &str, phase: &str, label: &str, current: u64, total: u64) {
    (emit)(InstallProgress {
        id: id.to_string(),
        phase: phase.to_string(),
        label: label.to_string(),
        current,
        total,
        bytes: current,
        total_bytes: total,
        speed: 0,
        error: None,
    });
}

pub fn log_line(text: impl Into<String>, level: &str) -> super::types::LogLine {
    super::types::LogLine {
        source: "launcher".into(),
        level: level.to_string(),
        text: text.into(),
        time: now_ms(),
    }
}

/// 供内嵌使用：把 Library 列表转成 classpath 需要的相对路径集合
pub fn library_relative_paths(libraries: &[Library]) -> Vec<String> {
    libraries
        .iter()
        .filter_map(|l| maven_path(&l.name))
        .collect()
}

/// 运行官方 installer jar（Forge / NeoForge）。
pub async fn run_installer_jar(
    ctx: &InstallCtx,
    id: &str,
    url: &str,
    java_path: Option<String>,
    extra_args: &[String],
) -> Result<(), String> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    ctx.logln(format!("下载安装器：{url}"));
    let tmp_dir = Path::new(&ctx.game_dir).join("versions").join(".installers");
    ensure_dir(&tmp_dir).await.map_err(|e| e.to_string())?;
    let jar = tmp_dir.join(format!("{id}-installer.jar"));
    let task = Task {
        urls: vec![url.to_string()],
        dest: jar.clone(),
        sha1: None,
        size: None,
        verify_hash: false,
        label: Some(format!("{id} installer")),
    };
    ensure_file(&task, ctx.cancel.as_ref(), |_| {}).await?;

    let java = match java_path.filter(|p| Path::new(p).exists()) {
        Some(p) => p,
        None => {
            let javas = super::java::detect_javas(None, false).await;
            super::java::pick_java(&javas, 8)
                .map(|j| j.path)
                .ok_or_else(|| "没有可用的 Java，无法运行安装器".to_string())?
        }
    };

    ctx.logln(format!("运行安装器（{}）", java));
    push_progress(&ctx.emit, id, "installer", "运行安装器", 0, 1);

    let mut cmd = tokio::process::Command::new(&java);
    cmd.arg("-jar")
        .arg(&jar)
        .arg("--installClient")
        .arg(&ctx.game_dir)
        .args(extra_args)
        .current_dir(&ctx.game_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("安装器启动失败：{e}"))?;

    if let Some(stdout) = child.stdout.take() {
        let log = ctx.log.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    (log)(line, "info".into());
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let log = ctx.log.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    (log)(line, "info".into());
                }
            }
        });
    }

    let status = child.wait().await.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "安装器返回非零退出码：{}",
            status.code().unwrap_or(-1)
        ));
    }
    let _ = tokio::fs::remove_file(&jar).await;

    let versions_dir = Path::new(&ctx.game_dir).join("versions");
    if let Ok(json) = tokio::fs::metadata(versions_dir.join(id).join(format!("{id}.json"))).await {
        if json.is_file() {
            resolve_version(&ctx.game_dir, id).await?;
            return Ok(());
        }
    }
    // 安装器可能生成了不同命名，取最新的同前缀目录
    if let Ok(mut rd) = tokio::fs::read_dir(&versions_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(id.split('-').next().unwrap_or(id))
                && entry.path().join(format!("{name}.json")).exists()
            {
                resolve_version(&ctx.game_dir, &name).await?;
                ctx.logln(format!("安装器生成版本：{name}"));
                return Ok(());
            }
        }
    }
    Err("安装器执行完成，但没有找到生成的版本 JSON".into())
}