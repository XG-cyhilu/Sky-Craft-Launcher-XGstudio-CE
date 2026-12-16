//! 自动下载 Java 运行时（Adoptium Temurin JRE）。

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::util::{ensure_dir, http, http_insecure};

fn runtime_root() -> PathBuf {
    super::config::runtime_dir()
}

#[derive(Deserialize)]
struct Asset {
    #[serde(default)]
    binary: Option<Binary>,
}

#[derive(Deserialize)]
struct Binary {
    #[serde(default)]
    package: Option<Package>,
}

#[derive(Deserialize)]
struct Package {
    #[serde(default)]
    link: String,
    #[serde(default)]
    checksum: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

pub async fn ensure_java_runtime(major: u32, on_log: impl Fn(String)) -> Result<String, String> {
    let root = runtime_root().join(format!("jre-{major}"));
    let java_exe = find_java(&root);
    if let Some(p) = java_exe {
        return Ok(p.to_string_lossy().to_string());
    }

    on_log(format!("正在获取 Java {major} 运行时列表…"));
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };
    let url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type=jre&os=windows&vendor=eclipse"
    );
    let client = http_insecure();
    let res = client.get(&url).send().await.map_err(|e| format!("获取 Java 列表失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("获取 Java 列表失败：HTTP {}", res.status().as_u16()));
    }
    let assets: Vec<Asset> = res.json().await.map_err(|e| e.to_string())?;
    let package = assets
        .into_iter()
        .find_map(|a| a.binary.and_then(|b| b.package))
        .ok_or_else(|| format!("找不到适用于本机的 Java {major}"))?;
    if package.link.is_empty() {
        return Err(format!("Java {major} 下载地址无效"));
    }

    ensure_dir(&root).await.map_err(|e| e.to_string())?;
    let zip_path = root.join("jre.zip");
    on_log(format!("正在下载 Java {major}…"));
    let task = super::downloader::Task {
        urls: vec![package.link.clone()],
        dest: zip_path.clone(),
        sha1: package.checksum.clone(),
        size: package.size,
        verify_hash: false,
        label: Some(format!("Java {major}")),
    };
    super::downloader::ensure_file(&task, None, |_| {}).await?;

    on_log(format!("正在解压 Java {major}…"));
    let zip_file = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(zip_file).map_err(|e| format!("解压失败：{e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let dest = root.join(&name);
        if entry.is_dir() {
            let _ = std::fs::create_dir_all(&dest);
            continue;
        }
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut out = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = entry.unix_mode() {
                let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode));
            }
        }
    }
    let _ = std::fs::remove_file(&zip_path);

    find_java(&root)
        .map(|p| p.to_string_lossy().to_string())
        .ok_or_else(|| format!("Java {major} 解压完成但未找到 java.exe"))
}

fn find_java(root: &Path) -> Option<PathBuf> {
    let direct = root.join("bin").join("java.exe");
    if direct.exists() {
        return Some(direct);
    }
    let direct_sh = root.join("bin").join("java");
    if direct_sh.exists() {
        return Some(direct_sh);
    }
    let dirs = std::fs::read_dir(root).ok()?;
    for entry in dirs.flatten() {
        if entry.path().is_dir() {
            let candidate = entry.path().join("bin").join("java.exe");
            if candidate.exists() {
                return Some(candidate);
            }
            let candidate = entry.path().join("bin").join("java");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

pub async fn ping() -> bool {
    http().get("https://api.adoptium.net/v3/info/available_releases")
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}