//! 镜像站映射：BMCLAPI 优先，失败回落官方地址。

pub const OFFICIAL_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const BMCLAPI_MANIFEST: &str = "https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json";
pub const FABRIC_META: &str = "https://meta.fabricmc.net";
pub const QUILT_META: &str = "https://meta.quiltmc.org/v3";

pub fn bmclapi_version_json(id: &str) -> String {
    format!("https://bmclapi2.bangbang93.com/version/{id}/json")
}

fn host_map(host: &str) -> Option<&'static str> {
    match host {
        "https://piston-meta.mojang.com" => Some("https://bmclapi2.bangbang93.com"),
        "https://piston-data.mojang.com" => Some("https://bmclapi2.bangbang93.com"),
        "https://launchermeta.mojang.com" => Some("https://bmclapi2.bangbang93.com"),
        "https://launcher.mojang.com" => Some("https://bmclapi2.bangbang93.com"),
        "https://libraries.minecraft.net" => Some("https://bmclapi2.bangbang93.com/maven"),
        "https://resources.download.minecraft.net" => Some("https://bmclapi2.bangbang93.com/assets"),
        _ => None,
    }
}

/// 把官方地址替换为镜像地址；不认识的域名原样返回。
pub fn mirror_url(raw: &str) -> String {
    let Some(rest) = raw.split_once("://") else {
        return raw.to_string();
    };
    let (scheme, tail) = rest;
    let (host, path) = match tail.find('/') {
        Some(i) => (&tail[..i], &tail[i..]),
        None => (tail, ""),
    };
    let base = format!("{scheme}://{host}");
    match host_map(&base) {
        Some(mapped) => format!("{mapped}{path}"),
        None => raw.to_string(),
    }
}

/// 候选地址：镜像模式下镜像优先，失败后回落官方。
pub fn candidates(raw: &str, mirror: &str) -> Vec<String> {
    if mirror == "official" {
        return vec![raw.to_string()];
    }
    let m = mirror_url(raw);
    if m == raw {
        vec![raw.to_string()]
    } else {
        vec![m, raw.to_string()]
    }
}