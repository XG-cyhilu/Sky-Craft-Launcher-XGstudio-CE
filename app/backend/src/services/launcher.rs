//! 启动核心：把 ResolvedVersion 变成一条 java 命令。
//! 负责 classpath、原生库解压、参数模板替换、旧版资源目录。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, BufReader};

use super::java::pick_java;
use super::types::{Account, JavaInfo, LauncherConfig, LogLine};
use super::util::{ensure_dir, exists, normalize_join, now_iso, now_ms, offline_uuid};
use super::version::{
    artifact_of, collect_natives, default_features, expand_args, is_native_lib, resolve_version,
    rules_allow, ResolvedVersion,
};

pub type LogFn = Arc<dyn Fn(LogLine) + Send + Sync>;
pub type ExitFn = Arc<dyn Fn(i32) + Send + Sync>;
pub type EnsureJavaFn = Arc<dyn Fn(u32) -> futures_util::future::BoxFuture<'static, Result<String, String>> + Send + Sync>;

pub struct LaunchOptions {
    pub game_dir: String,
    pub version_id: String,
    pub config: LauncherConfig,
    pub account: Account,
    pub javas: Vec<JavaInfo>,
    pub on_log: LogFn,
    pub on_exit: ExitFn,
    pub log_dir: String,
    pub server: Option<String>,
    pub data_dir: Option<String>,
    pub ensure_java: Option<EnsureJavaFn>,
}

pub struct LaunchOutput {
    pub pid: u32,
    pub log_file: String,
    pub command: Vec<String>,
}

pub fn resolve_assets_root(game_dir: &str) -> PathBuf {
    let direct = Path::new(game_dir).join("assets");
    if direct.join("indexes").exists() {
        return direct;
    }
    let meta = Path::new(game_dir).join("meta").join("assets");
    if meta.join("indexes").exists() {
        return meta;
    }
    direct
}

pub fn expand_legacy_arguments(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let re = regex::Regex::new(r#""([^"]*)"|(\S+)"#).unwrap();
    for cap in re.captures_iter(raw) {
        if let Some(m) = cap.get(1) {
            out.push(m.as_str().to_string());
        } else if let Some(m) = cap.get(2) {
            out.push(m.as_str().to_string());
        }
    }
    out
}

pub fn substitute(value: &str, vars: &HashMap<String, String>) -> String {
    let re = regex::Regex::new(r"\$\{([^}]+)\}").unwrap();
    re.replace_all(value, |caps: &regex::Captures| {
        let key = &caps[1];
        vars.get(key)
            .cloned()
            .unwrap_or_else(|| caps[0].to_string())
    })
    .to_string()
}

pub fn build_classpath(
    resolved: &ResolvedVersion,
    game_dir: &str,
    features: &HashMap<String, bool>,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut entries = Vec::new();
    let mut missing = Vec::new();
    for lib in &resolved.libraries {
        if !rules_allow(&lib.rules, features) || is_native_lib(lib) {
            continue;
        }
        let Some(artifact) = artifact_of(lib) else {
            continue;
        };
        let Some(rel) = artifact.path.clone() else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        let abs = normalize_join(&Path::new(game_dir).join("libraries"), &rel);
        if lib.natives.is_some() && !abs.exists() {
            continue;
        }
        if !abs.exists() {
            missing.push(rel);
        }
        entries.push(abs);
    }
    let jar = Path::new(game_dir)
        .join("versions")
        .join(&resolved.jar_id)
        .join(format!("{}.jar", resolved.jar_id));
    if !jar.exists() {
        missing.push(format!(
            "versions/{}/{}.jar",
            resolved.jar_id, resolved.jar_id
        ));
    }
    entries.push(jar);
    (entries, missing)
}

pub async fn prepare_natives(
    resolved: &ResolvedVersion,
    game_dir: &str,
    features: &HashMap<String, bool>,
) -> Result<PathBuf, String> {
    let natives_dir = Path::new(game_dir)
        .join("versions")
        .join(&resolved.id)
        .join("natives");
    let _ = tokio::fs::remove_dir_all(&natives_dir).await;
    ensure_dir(&natives_dir).await.map_err(|e| e.to_string())?;
    for sub in ["java", "jna", "lwjgl", "netty"] {
        ensure_dir(&natives_dir.join(sub))
            .await
            .map_err(|e| e.to_string())?;
    }

    let natives = collect_natives(&resolved.libraries, features);
    let exclude_prefixes: Vec<String> = resolved
        .libraries
        .iter()
        .filter_map(|l| l.extract.as_ref().and_then(|e| e.exclude.clone()))
        .flatten()
        .collect();

    for native in natives {
        let Some(rel) = native.artifact.path.clone() else {
            continue;
        };
        let jar_path = normalize_join(&Path::new(game_dir).join("libraries"), &rel);
        if !jar_path.exists() {
            continue;
        }
        let file = std::fs::File::open(&jar_path)
            .map_err(|e| format!("解压原生库失败：{rel}（{e}）"))?;
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|e| format!("解压原生库失败：{rel}（{e}）"))?;
        for i in 0..zip.len() {
            let mut entry = zip
                .by_index(i)
                .map_err(|e| format!("解压原生库失败：{rel}（{e}）"))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map(|n| n.replace('\\', "/")).unwrap_or_default();
            if name.to_ascii_lowercase().starts_with("meta-inf/") {
                continue;
            }
            if exclude_prefixes.iter().any(|p| name.starts_with(p)) {
                continue;
            }
            let dest = normalize_join(&natives_dir, &name);
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut buf = Vec::new();
            std::io::copy(&mut entry, &mut buf).map_err(|e| e.to_string())?;
            std::fs::write(&dest, &buf).map_err(|e| e.to_string())?;
            // 26.x 的 JVM 参数把 java.library.path 指向 natives/java，同步一份
            let java_dest = normalize_join(&natives_dir.join("java"), &name);
            if let Some(parent) = java_dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&java_dest, &buf);
        }
    }
    Ok(natives_dir)
}

pub async fn prepare_legacy_assets(
    resolved: &ResolvedVersion,
    game_dir: &str,
) -> Option<PathBuf> {
    let info = resolved.asset_index.as_ref()?;
    let root = resolve_assets_root(game_dir);
    let index_file = root.join("indexes").join(format!("{}.json", info.id));
    if !index_file.exists() {
        return None;
    }
    if !info.is_virtual && !info.map_to_resources {
        return None;
    }
    let raw = tokio::fs::read_to_string(&index_file).await.ok()?;
    let value: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let objects = value.get("objects")?.as_object()?.clone();
    let target = root.join("virtual").join(&info.id);
    ensure_dir(&target).await.ok()?;
    for (name, obj) in objects {
        let hash = obj.get("hash").and_then(|v| v.as_str()).unwrap_or_default();
        if hash.len() < 2 {
            continue;
        }
        let src = root.join("objects").join(&hash[0..2]).join(hash);
        let dest = normalize_join(&target, &name);
        if !dest.exists() && src.exists() {
            if let Some(parent) = dest.parent() {
                let _ = ensure_dir(parent).await;
            }
            let _ = tokio::fs::copy(&src, &dest).await;
        }
    }
    Some(target)
}

pub struct BuiltArgs {
    pub args: Vec<String>,
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
}

pub fn build_launch_args(
    resolved: &ResolvedVersion,
    game_dir: &str,
    natives_dir: &Path,
    classpath: &[PathBuf],
    config: &LauncherConfig,
    account: &Account,
    data_dir: &Path,
) -> BuiltArgs {
    let mut features = default_features(config.custom_resolution);
    features.insert("has_custom_resolution".into(), config.custom_resolution);
    let uuid = if account.uuid.is_empty() {
        offline_uuid(&account.username)
    } else {
        account.uuid.clone()
    };
    let assets_root = resolve_assets_root(game_dir);
    let virtual_assets = assets_root.join("virtual").join(&resolved.assets);
    let classpath_str = std::env::join_paths(classpath.iter())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let sep = if cfg!(windows) { ";" } else { ":" };

    let mut vars: HashMap<String, String> = HashMap::new();
    let set = |m: &mut HashMap<String, String>, k: &str, v: String| {
        m.insert(k.to_string(), v);
    };
    set(&mut vars, "auth_player_name", account.username.clone());
    set(&mut vars, "version_name", resolved.id.clone());
    set(&mut vars, "game_directory", data_dir.to_string_lossy().to_string());
    set(&mut vars, "assets_root", assets_root.to_string_lossy().to_string());
    set(&mut vars, "game_assets", virtual_assets.to_string_lossy().to_string());
    set(&mut vars, "assets_index_name", resolved.assets.clone());
    set(&mut vars, "auth_uuid", uuid);
    set(
        &mut vars,
        "auth_access_token",
        if account.kind == "microsoft" {
            account.access_token.clone().unwrap_or_else(|| "0".into())
        } else {
            "0".into()
        },
    );
    set(&mut vars, "auth_session", "0".into());
    set(
        &mut vars,
        "user_type",
        if account.kind == "microsoft" { "msa" } else { "legacy" }.into(),
    );
    set(
        &mut vars,
        "version_type",
        if resolved.kind.is_empty() {
            "release".into()
        } else {
            resolved.kind.clone()
        },
    );
    set(&mut vars, "natives_directory", natives_dir.to_string_lossy().to_string());
    set(&mut vars, "launcher_name", "SCL".into());
    set(&mut vars, "launcher_version", super::util::APP_VERSION.into());
    set(&mut vars, "classpath", classpath_str.clone());
    set(&mut vars, "classpath_separator", sep.into());
    set(
        &mut vars,
        "library_directory",
        Path::new(game_dir).join("libraries").to_string_lossy().to_string(),
    );
    set(
        &mut vars,
        "resolution_width",
        config.width.max(1).to_string(),
    );
    set(
        &mut vars,
        "resolution_height",
        config.height.max(1).to_string(),
    );
    set(&mut vars, "clientid", String::new());
    set(&mut vars, "auth_xuid", String::new());
    set(&mut vars, "user_properties", "{}".into());

    let mut jvm_args = expand_args(&resolved.jvm_args, &features);
    if jvm_args.is_empty() {
        jvm_args = vec![
            format!("-Djava.library.path={}", natives_dir.display()),
            "-cp".into(),
            classpath_str.clone(),
        ];
    }
    let mut game_args = if !resolved.game_args.is_empty() {
        expand_args(&resolved.game_args, &features)
    } else if let Some(raw) = &resolved.minecraft_arguments {
        expand_legacy_arguments(raw)
    } else {
        Vec::new()
    };

    if let Some(client) = &resolved.logging {
        if let Some(argument) = &client.argument {
            let config_path = assets_root.join("log_configs").join(&client.file.id);
            if config_path.exists() {
                let log_arg = argument.replace("${path}", &config_path.to_string_lossy());
                if !jvm_args.iter().any(|a| a.contains("log4j.configurationFile")) {
                    jvm_args.push(log_arg);
                }
            }
        }
    }

    jvm_args.push(format!("-Xmx{}M", config.max_memory));
    jvm_args.push(format!(
        "-Xms{}M",
        config.min_memory.min(config.max_memory).max(128)
    ));
    let custom = config.jvm_args.trim();
    if !custom.is_empty() {
        jvm_args.extend(expand_legacy_arguments(custom));
    }
    if config.fullscreen {
        game_args.push("--fullscreen".into());
    }

    let mut substituted_jvm: Vec<String> = jvm_args.iter().map(|a| substitute(a, &vars)).collect();
    let substituted_game: Vec<String> = game_args.iter().map(|a| substitute(a, &vars)).collect();

    // Forge/NeoForge: 模块路径上的 jar 不能同时出现在 classpath，否则 Bootstraplauncher 报重复模块
    let mut module_jars: HashSet<PathBuf> = HashSet::new();
    for i in 0..substituted_jvm.len().saturating_sub(1) {
        if substituted_jvm[i] == "-p" || substituted_jvm[i] == "--module-path" {
            for entry in substituted_jvm[i + 1].split(sep) {
                if !entry.is_empty() {
                    module_jars.insert(PathBuf::from(entry));
                }
            }
        }
    }
    if !module_jars.is_empty() {
        let module_roots: HashSet<PathBuf> = module_jars
            .iter()
            .filter_map(|p| p.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf()))
            .collect();
        let filtered: Vec<PathBuf> = classpath
            .iter()
            .filter(|entry| {
                if module_jars.contains(*entry) {
                    return true;
                }
                !module_roots.iter().any(|root| entry.starts_with(root))
            })
            .cloned()
            .collect();
        let new_cp = std::env::join_paths(filtered.iter())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        for arg in substituted_jvm.iter_mut() {
            if *arg == classpath_str {
                *arg = new_cp.clone();
            }
        }
    }

    let mut args = substituted_jvm.clone();
    args.push(resolved.main_class.clone());
    args.extend(substituted_game.iter().cloned());

    BuiltArgs {
        args,
        jvm_args: substituted_jvm,
        game_args: substituted_game,
    }
}

pub async fn launch_game(opts: LaunchOptions) -> Result<LaunchOutput, String> {
    let log = |text: String, level: &str| {
        (opts.on_log)(LogLine {
            source: "launcher".into(),
            level: level.to_string(),
            text,
            time: now_ms(),
        })
    };

    let data_dir = opts
        .data_dir
        .clone()
        .unwrap_or_else(|| opts.game_dir.clone());
    let resolved = resolve_version(&opts.game_dir, &opts.version_id).await?;
    let features = default_features(opts.config.custom_resolution);
    let (classpath, missing) = build_classpath(&resolved, &opts.game_dir, &features);
    if !missing.is_empty() {
        log(
            format!("缺少 {} 个依赖文件，版本可能不完整", missing.len()),
            "warn",
        );
        return Err(format!(
            "版本文件不完整，缺少 {} 个依赖（例如 {}），请先重新安装该版本",
            missing.len(),
            missing[0]
        ));
    }
    let Some(asset_index) = resolved.asset_index.clone() else {
        return Err("版本没有资源索引信息，无法启动".into());
    };
    let index_file = resolve_assets_root(&opts.game_dir)
        .join("indexes")
        .join(format!("{}.json", asset_index.id));
    if !exists(&index_file).await {
        return Err("游戏资源索引缺失，请重新安装该版本".into());
    }

    let mut java_path = String::new();
    if let Some(override_java) = opts.config.java_overrides.get(&opts.version_id) {
        if Path::new(override_java).exists() {
            java_path = override_java.clone();
        }
    }
    if java_path.is_empty() && !opts.config.java_path.is_empty() {
        java_path = opts.config.java_path.clone();
        if !exists(Path::new(&java_path)).await {
            return Err(format!("指定的 Java 不存在：{java_path}"));
        }
    }
    if java_path.is_empty() {
        if let Some(java) = pick_java(&opts.javas, resolved.java_major) {
            java_path = java.path;
        } else if let Some(ensure) = opts.ensure_java.clone() {
            log(
                format!(
                    "没有找到 Java {} 或更高版本，正在自动下载…",
                    resolved.java_major
                ),
                "info",
            );
            java_path = ensure(resolved.java_major).await?;
        } else {
            return Err(format!(
                "没有找到 Java {} 或更高版本，请在设置中手动选择 Java",
                resolved.java_major
            ));
        }
    }

    log(format!("启动 {}，Java：{}", opts.version_id, java_path), "info");

    // 游戏语言写入 options.txt
    if !opts.config.game_language.is_empty() {
        let options_file = Path::new(&data_dir).join("options.txt");
        let _ = ensure_dir(Path::new(&data_dir)).await;
        let raw = tokio::fs::read_to_string(&options_file).await.unwrap_or_default();
        let mut lines: Vec<String> = if raw.is_empty() {
            Vec::new()
        } else {
            raw.split('\n').map(|s| s.to_string()).collect()
        };
        let target = format!("lang:{}", opts.config.game_language);
        match lines.iter().position(|l| l.starts_with("lang:")) {
            Some(i) => lines[i] = target,
            None => lines.push(target),
        }
        let text = format!("{}\n", lines.join("\n"));
        let _ = tokio::fs::write(&options_file, text).await;
        log(format!("游戏语言设置为 {}", opts.config.game_language), "info");
    }

    let natives_dir = prepare_natives(&resolved, &opts.game_dir, &features).await?;
    if let Some(_virtual) = prepare_legacy_assets(&resolved, &opts.game_dir).await {
        log("已准备旧版资源目录 (virtual assets)".into(), "info");
    }

    let mut effective = opts.config.clone();
    if let Some(mem) = opts.config.memory_overrides.get(&opts.version_id) {
        effective.max_memory = *mem;
    }

    let built = build_launch_args(
        &resolved,
        &opts.game_dir,
        &natives_dir,
        &classpath,
        &effective,
        &opts.account,
        Path::new(&data_dir),
    );

    let mut args = built.args.clone();
    if let Some(server) = &opts.server {
        let mut parts = server.splitn(2, ':');
        let host = parts.next().unwrap_or_default().to_string();
        let port = parts.next().unwrap_or("25565").to_string();
        if !host.is_empty() {
            args.push("--server".into());
            args.push(host);
            args.push("--port".into());
            args.push(if port.is_empty() { "25565".into() } else { port });
        }
    }

    let logs_root = PathBuf::from(&opts.log_dir);
    let _ = ensure_dir(&logs_root).await;
    let safe_id: String = opts
        .version_id
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let stamp = chrono::Local::now().format("%Y-%m-%dT%H-%M-%S").to_string();
    let log_file = logs_root.join(format!("{safe_id}-{stamp}.log"));
    let header = format!(
        "# SCL {} 启动日志\n# {}\n# java: {}\n# 版本: {}\n\n",
        super::util::APP_VERSION,
        now_iso(),
        java_path,
        opts.version_id
    );
    let _ = tokio::fs::write(&log_file, header).await;
    let _ = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .await;

    let mut cmd = tokio::process::Command::new(&java_path);
    cmd.args(&args)
        .current_dir(&data_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动进程失败：{e}"))?;
    let pid = child.id().unwrap_or(0);

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let on_log = opts.on_log.clone();
    let log_path = log_file.clone();
    let log_path2 = log_file.clone();

    let append = |path: PathBuf, text: String| {
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            if let Ok(mut f) = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .await
            {
                let _ = f.write_all(text.as_bytes()).await;
            }
        });
    };

    if let Some(out) = stdout {
        let on_log = on_log.clone();
        let log_path = log_path.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                (on_log)(LogLine {
                    source: "game".into(),
                    level: "info".into(),
                    text: line.clone(),
                    time: now_ms(),
                });
                if let Ok(mut f) = tokio::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .await
                {
                    use tokio::io::AsyncWriteExt;
                    let _ = f.write_all(format!("{line}\n").as_bytes()).await;
                }
            }
        });
    }
    if let Some(err) = stderr {
        let on_log = on_log.clone();
        let log_path = log_path2;
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                (on_log)(LogLine {
                    source: "game".into(),
                    level: "warn".into(),
                    text: line.clone(),
                    time: now_ms(),
                });
                if let Ok(mut f) = tokio::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .await
                {
                    use tokio::io::AsyncWriteExt;
                    let _ = f.write_all(format!("{line}\n").as_bytes()).await;
                }
            }
        });
    }

    let on_exit = opts.on_exit.clone();
    tokio::spawn(async move {
        let status = child.wait().await;
        let code = match status {
            Ok(s) => s.code().unwrap_or(-1),
            Err(_) => -1,
        };
        (on_exit)(code);
    });

    log(format!("游戏进程已启动 (PID {pid})"), "info");
    let _ = append;

    Ok(LaunchOutput {
        pid,
        log_file: log_file.to_string_lossy().to_string(),
        command: std::iter::once(java_path).chain(args).collect(),
    })
}

/// 结束游戏进程（含子进程）。
pub fn kill_process(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .output();
    }
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;