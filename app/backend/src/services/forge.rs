//! Forge / NeoForge / Quilt：版本列表与安装（运行官方 installer jar）。

use std::path::Path;

use super::installer::{run_installer_jar, InstallCtx};
use super::util::http;

async fn maven_versions(url: &str) -> Result<Vec<String>, String> {
    let res = http()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("获取版本列表失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("获取版本列表失败：HTTP {}", res.status().as_u16()));
    }
    let text = res.text().await.map_err(|e| e.to_string())?;
    let re = regex::Regex::new(r"<version>([^<]+)</version>").map_err(|e| e.to_string())?;
    Ok(re
        .captures_iter(&text)
        .map(|c| c[1].trim().to_string())
        .collect())
}

pub async fn forge_versions(mc: &str) -> Result<Vec<String>, String> {
    let all = maven_versions(
        "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml",
    )
    .await?;
    let prefix = format!("{mc}-");
    let mut out: Vec<String> = all
        .into_iter()
        .filter(|v| v.starts_with(&prefix))
        .map(|v| v[prefix.len()..].to_string())
        .collect();
    out.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
    Ok(out)
}

pub async fn neoforge_versions(mc: &str) -> Result<Vec<String>, String> {
    let all = maven_versions(
        "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml",
    )
    .await?;
    // NeoForge 版本形如 21.1.80，对应 MC 1.21.1；1.20.1 时代仍叫 20.1.x
    let parts: Vec<&str> = mc.split('.').collect();
    let prefix = if parts.len() >= 3 {
        format!("{}.{}.", parts[1], parts[2])
    } else {
        format!("{}.", parts.get(1).copied().unwrap_or("21"))
    };
    let legacy_prefix = format!("{}.", parts.get(1).copied().unwrap_or("20"));
    let mut out: Vec<String> = all
        .into_iter()
        .filter(|v| v.starts_with(&prefix) || (mc == "1.20.1" && v.starts_with(&legacy_prefix)))
        .collect();
    out.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
    Ok(out)
}

fn version_key(v: &str) -> Vec<u32> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

pub async fn install_forge(
    ctx: &InstallCtx,
    mc: &str,
    forge_version: &str,
    java_path: Option<String>,
) -> Result<String, String> {
    let url = format!(
        "https://maven.minecraftforge.net/net/minecraftforge/forge/{mc}-{forge_version}/forge-{mc}-{forge_version}-installer.jar"
    );
    let id = format!("{mc}-forge-{forge_version}");
    run_installer_jar(ctx, &id, &url, java_path, &[]).await?;
    Ok(id)
}

pub async fn install_neoforge(
    ctx: &InstallCtx,
    mc: &str,
    neo_version: &str,
    java_path: Option<String>,
) -> Result<String, String> {
    let url = format!(
        "https://maven.neoforged.net/releases/net/neoforged/neoforge/{neo_version}/neoforge-{neo_version}-installer.jar"
    );
    let id = format!("{mc}-neoforge-{neo_version}");
    run_installer_jar(ctx, &id, &url, java_path, &[]).await?;
    Ok(id)
}

pub async fn quilt_versions(mc: &str) -> Result<Vec<String>, String> {
    let res = http()
        .get(format!("https://meta.quiltmc.org/v3/versions/loader/{mc}"))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("获取 Quilt 列表失败：HTTP {}", res.status().as_u16()));
    }
    let list: Vec<serde_json::Value> = res.json().await.map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .filter_map(|v| {
            v.get("loader")
                .and_then(|l| l.get("version"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .collect())
}

pub async fn ensure_vanilla_json_exists(game_dir: &str, mc: &str) -> bool {
    Path::new(game_dir)
        .join("versions")
        .join(mc)
        .join(format!("{mc}.json"))
        .exists()
}