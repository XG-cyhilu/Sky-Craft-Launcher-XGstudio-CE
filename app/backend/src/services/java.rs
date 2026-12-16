//! Java 探测与选择。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tokio::sync::Mutex;

use super::types::JavaInfo;
use super::util::exists;

static CACHE: OnceLock<Mutex<Option<Vec<JavaInfo>>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<Vec<JavaInfo>>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

pub async fn clear_cache() {
    *cache().lock().await = None;
}

fn major_of(version: &str) -> u32 {
    let v = version.trim();
    if let Some(rest) = v.strip_prefix("1.") {
        return rest
            .split('.')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
    }
    v.split('.').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

async fn probe(java: &Path) -> Option<JavaInfo> {
    let output = tokio::process::Command::new(java)
        .args(["-XshowSettings:properties", "-version"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&output.stderr).to_string();
    let grab = |key: &str| -> String {
        let re = regex::Regex::new(&format!(r"{key}\s*=\s*(.+)")).ok();
        re.and_then(|re| {
            re.captures(&text)
                .and_then(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        })
        .unwrap_or_default()
    };
    let mut version = grab("java.version");
    if version.is_empty() {
        let re = regex::Regex::new(r#"version "([^"]+)""#).ok()?;
        if let Some(c) = re.captures(&text) {
            version = c[1].to_string();
        }
    }
    if version.is_empty() {
        return None;
    }
    let vendor = {
        let v = grab("java.vendor");
        if v.is_empty() {
            "Unknown".to_string()
        } else {
            v
        }
    };
    let arch = {
        let a = grab("os.arch");
        if a.is_empty() {
            "x86_64".to_string()
        } else {
            a
        }
    };
    Some(JavaInfo {
        path: java.to_string_lossy().to_string(),
        major: major_of(&version),
        version,
        vendor,
        arch,
    })
}

async fn list_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            if entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
                out.push(entry.path());
            }
        }
    }
    out
}

async fn java_candidates(extra: Option<&str>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: Option<PathBuf>| {
        if let Some(p) = p {
            let s = p.to_string_lossy().to_string();
            if s.trim().is_empty() {
                return;
            }
            if !out.iter().any(|x| x == &p) {
                out.push(p);
            }
        }
    };

    push(extra.map(PathBuf::from));
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        push(Some(PathBuf::from(home).join("bin").join("java.exe")));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            push(Some(dir.join("java.exe")));
        }
    }
    let program_files = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Program Files"));
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    for root in [
        program_files.join("Java"),
        program_files.join("Eclipse Adoptium"),
        program_files.join("Microsoft"),
        program_files.join("Zulu"),
        program_files.join("BellSoft"),
        home.join(".jdks"),
        home.join("scoop").join("apps").join("openjdk"),
        PathBuf::from("C:\\Program Files\\Amazon Corretto"),
        PathBuf::from("C:\\Program Files\\Semeru"),
    ] {
        for jdk in list_dirs(&root).await {
            push(Some(jdk.join("bin").join("java.exe")));
            push(Some(jdk.join("jre").join("bin").join("java.exe")));
        }
    }

    let mut filtered = Vec::new();
    for p in out {
        if exists(&p).await {
            filtered.push(p);
        }
    }
    filtered
}

pub async fn detect_javas(extra: Option<&str>, force: bool) -> Vec<JavaInfo> {
    if !force {
        let guard = cache().lock().await;
        if let Some(list) = guard.as_ref() {
            return list.clone();
        }
    }
    let candidates = java_candidates(extra).await;
    let mut results: Vec<JavaInfo> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for candidate in candidates {
        if let Some(info) = probe(&candidate).await {
            let real = tokio::fs::canonicalize(&candidate)
                .await
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| info.path.clone());
            if seen.contains(&real) {
                continue;
            }
            seen.push(real);
            results.push(info);
        }
    }
    results.sort_by(|a, b| b.major.cmp(&a.major).then_with(|| a.path.cmp(&b.path)));
    *cache().lock().await = Some(results.clone());
    results
}

/// 按版本要求挑选 Java：8 及更早只能用 8；其余取 >= 需要版本里最低的。
pub fn pick_java(javas: &[JavaInfo], required: u32) -> Option<JavaInfo> {
    let mut compatible: Vec<JavaInfo> = if required <= 8 {
        javas.iter().filter(|j| j.major == 8).cloned().collect()
    } else {
        javas.iter().filter(|j| j.major >= required).cloned().collect()
    };
    if compatible.is_empty() {
        return None;
    }
    compatible.sort_by(|a, b| a.major.cmp(&b.major));
    compatible
        .iter()
        .find(|j| j.major == required)
        .cloned()
        .or_else(|| compatible.first().cloned())
}