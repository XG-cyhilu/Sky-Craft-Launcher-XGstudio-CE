//! 版本模型：解析 versions/<id>/<id>.json、处理 inheritsFrom 继承链、
//! 合并 libraries/arguments，并按 OS + 架构挑选原生库。只做纯数据变换。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::util::{exists, normalize_join, to_slash};

pub const OS_NAME: &str = "windows";

pub fn os_arch() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64"
    }
    #[cfg(target_arch = "x86")]
    {
        "x86"
    }
    #[cfg(target_arch = "aarch64")]
    {
        "arm64"
    }
}

pub fn os_version() -> String {
    // 老版本 JSON 会用 os.version 规则区分 Windows 版本，这里返回内核版本号字符串。
    std::env::var("OS").unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct OsRule {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Rule {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum ArgValue {
    Str(String),
    Obj {
        #[serde(default)]
        rules: Option<Vec<Rule>>,
        value: Value,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Arguments {
    #[serde(default)]
    pub game: Option<Vec<ArgValue>>,
    #[serde(default)]
    pub jvm: Option<Vec<ArgValue>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct DownloadArtifact {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<DownloadArtifact>,
    #[serde(default)]
    pub classifiers: Option<HashMap<String, DownloadArtifact>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Extract {
    #[serde(default)]
    pub exclude: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Library {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default)]
    pub rules: Option<Vec<Rule>>,
    #[serde(default)]
    pub extract: Option<Extract>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub total_size: Option<u64>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub virtual_assets: Option<bool>,
    #[serde(rename = "virtual", default)]
    pub is_virtual: bool,
    #[serde(default)]
    pub map_to_resources: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LoggingFile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LoggingClient {
    #[serde(default)]
    pub argument: Option<String>,
    #[serde(default)]
    pub file: LoggingFile,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Logging {
    #[serde(default)]
    pub client: Option<LoggingClient>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct JavaVersion {
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default)]
    pub major_version: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub inherits_from: Option<String>,
    #[serde(default)]
    pub main_class: Option<String>,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexInfo>,
    #[serde(default)]
    pub downloads: Option<HashMap<String, DownloadArtifact>>,
    #[serde(default)]
    pub libraries: Option<Vec<Library>>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub logging: Option<Logging>,
    #[serde(default)]
    pub java_version: Option<JavaVersion>,
    #[serde(default)]
    pub release_time: Option<String>,
    #[serde(default)]
    pub time: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ResolvedVersion {
    pub id: String,
    pub kind: String,
    pub game_version: String,
    pub main_class: String,
    pub libraries: Vec<Library>,
    pub jvm_args: Vec<ArgValue>,
    pub game_args: Vec<ArgValue>,
    pub minecraft_arguments: Option<String>,
    pub asset_index: Option<AssetIndexInfo>,
    pub assets: String,
    pub logging: Option<LoggingClient>,
    pub java_major: u32,
    pub downloads: HashMap<String, DownloadArtifact>,
    pub version_dir: PathBuf,
    pub json_path: PathBuf,
    pub chain: Vec<String>,
    pub jar_id: String,
}

pub fn rule_applies(rule: &Rule, features: &HashMap<String, bool>) -> bool {
    if let Some(os) = &rule.os {
        if let Some(name) = &os.name {
            if name != OS_NAME {
                return false;
            }
        }
        if let Some(arch) = &os.arch {
            if arch != os_arch() {
                return false;
            }
        }
        if let Some(version) = &os.version {
            if let Ok(re) = regex::Regex::new(version) {
                if !re.is_match(&os_version()) {
                    return false;
                }
            }
        }
    }
    if let Some(wanted) = &rule.features {
        for (key, want) in wanted {
            let actual = features.get(key).copied().unwrap_or(false);
            if actual != *want {
                return false;
            }
        }
    }
    true
}

pub fn rules_allow(rules: &Option<Vec<Rule>>, features: &HashMap<String, bool>) -> bool {
    let Some(rules) = rules else { return true };
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        if rule_applies(rule, features) {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

pub fn expand_args(entries: &[ArgValue], features: &HashMap<String, bool>) -> Vec<String> {
    let entries: &[ArgValue] = entries;
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            ArgValue::Str(s) => out.push(s.clone()),
            ArgValue::Obj { rules, value } => {
                if rules_allow(rules, features) {
                    match value {
                        Value::String(s) => out.push(s.clone()),
                        Value::Array(items) => {
                            for item in items {
                                if let Some(s) = item.as_str() {
                                    out.push(s.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

pub fn default_features(custom_resolution: bool) -> HashMap<String, bool> {
    let mut m = HashMap::new();
    m.insert("is_demo_user".into(), false);
    m.insert("has_custom_resolution".into(), custom_resolution);
    m.insert("has_quick_plays_support".into(), false);
    m
}

#[derive(Clone, Debug)]
pub struct NameParts {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub ext: String,
}

pub fn library_name_parts(name: &str) -> Option<NameParts> {
    let (coords, ext) = match name.split_once('@') {
        Some((a, b)) => (a, b),
        None => (name, "jar"),
    };
    let parts: Vec<&str> = coords.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    Some(NameParts {
        group: parts[0].to_string(),
        artifact: parts[1].to_string(),
        version: parts[2].to_string(),
        classifier: parts.get(3).filter(|s| !s.is_empty()).map(|s| s.to_string()),
        ext: ext.to_string(),
    })
}

pub fn maven_path(name: &str) -> Option<String> {
    let p = library_name_parts(name)?;
    let file = format!(
        "{}-{}{}.{}",
        p.artifact,
        p.version,
        p.classifier
            .as_ref()
            .map(|c| format!("-{c}"))
            .unwrap_or_default(),
        p.ext
    );
    Some(format!(
        "{}/{}/{}/{}",
        p.group.replace('.', "/"),
        p.artifact,
        p.version,
        file
    ))
}

pub fn lib_key(name: &str) -> String {
    match library_name_parts(name) {
        Some(p) => format!(
            "{}:{}{}",
            p.group,
            p.artifact,
            p.classifier
                .map(|c| format!(":{c}"))
                .unwrap_or_default()
        ),
        None => name.to_string(),
    }
}

fn is_native_classifier(classifier: &str) -> bool {
    classifier.starts_with("natives") || classifier.starts_with("native-")
}

pub fn is_native_lib(lib: &Library) -> bool {
    match library_name_parts(&lib.name) {
        Some(p) => p
            .classifier
            .map(|c| is_native_classifier(&c))
            .unwrap_or(false),
        None => false,
    }
}

pub fn artifact_of(lib: &Library) -> Option<DownloadArtifact> {
    if let Some(dl) = &lib.downloads {
        if let Some(art) = &dl.artifact {
            if art.url.is_some() {
                return Some(art.clone());
            }
        }
    }
    let mp = maven_path(&lib.name)?;
    let base = lib
        .url
        .clone()
        .unwrap_or_else(|| "https://libraries.minecraft.net/".into());
    let base = base.trim_end_matches('/');
    Some(DownloadArtifact {
        path: Some(mp.clone()),
        url: Some(format!("{base}/{mp}")),
        sha1: None,
        size: None,
    })
}

fn arch_token_of(classifier: &str) -> Option<&'static str> {
    let c = classifier.to_ascii_lowercase();
    if c.contains("arm64") || c.contains("aarch64") {
        return Some("arm64");
    }
    if c.contains("arm32") {
        return Some("arm32");
    }
    if c.contains("x86_64") || c.contains("amd64") {
        return Some("x86_64");
    }
    if c.contains("x86") || c.contains("32") {
        return Some("x86");
    }
    None
}

fn native_score(classifier: &str) -> i32 {
    match arch_token_of(classifier) {
        None => 5,
        Some(token) if token == os_arch() => 10,
        Some(_) => -1,
    }
}

#[derive(Clone, Debug)]
pub struct NativeSelection {
    pub lib: Library,
    pub classifier: String,
    pub artifact: DownloadArtifact,
}

pub fn collect_natives(libraries: &[Library], features: &HashMap<String, bool>) -> Vec<NativeSelection> {
    let mut groups: HashMap<String, Vec<NativeSelection>> = HashMap::new();
    for lib in libraries {
        if !rules_allow(&lib.rules, features) {
            continue;
        }
        let Some(p) = library_name_parts(&lib.name) else {
            continue;
        };
        let mut classifier: Option<String> = None;
        if let Some(natives) = &lib.natives {
            if let Some(key) = natives.get(OS_NAME) {
                let arch = if os_arch() == "x86" { "32" } else { "64" };
                classifier = Some(key.replace("${arch}", arch));
            }
        } else if let Some(c) = &p.classifier {
            if is_native_classifier(c) {
                classifier = Some(c.clone());
            }
        }
        let Some(classifier) = classifier else { continue };
        let artifact = lib
            .downloads
            .as_ref()
            .and_then(|d| d.classifiers.as_ref())
            .and_then(|c| c.get(&classifier))
            .cloned()
            .or_else(|| {
                if p.classifier.as_deref() == Some(classifier.as_str()) {
                    lib.downloads.as_ref().and_then(|d| d.artifact.clone())
                } else {
                    None
                }
            });
        let Some(artifact) = artifact else { continue };
        if artifact.url.is_none() {
            continue;
        }
        let key = format!("{}:{}", p.group, p.artifact);
        groups.entry(key).or_default().push(NativeSelection {
            lib: lib.clone(),
            classifier,
            artifact,
        });
    }
    let mut out = Vec::new();
    for list in groups.into_values() {
        let mut scored: Vec<(i32, NativeSelection)> = list
            .into_iter()
            .map(|s| (native_score(&s.classifier), s))
            .filter(|(score, _)| *score >= 0)
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, best)) = scored.into_iter().next() {
            out.push(best);
        }
    }
    out
}

/// 按库名判断加载器类型。
pub fn classify_loader(json: &VersionJson) -> (String, Option<String>) {
    let libs = json.libraries.clone().unwrap_or_default();
    let find = |prefix: &str| {
        libs.iter()
            .find(|l| l.name.starts_with(prefix))
            .and_then(|l| library_name_parts(&l.name).map(|p| p.version))
    };
    if let Some(v) = find("net.fabricmc:fabric-loader") {
        return ("fabric".into(), Some(v));
    }
    if let Some(v) = find("org.quiltmc:quilt-loader") {
        return ("quilt".into(), Some(v));
    }
    if let Some(v) = find("net.neoforged:neoforge") {
        return ("neoforge".into(), Some(v));
    }
    if let Some(v) = find("net.minecraftforge:forge") {
        return ("forge".into(), Some(v));
    }
    if let Some(v) = find("net.minecraftforge:fmlloader") {
        return ("forge".into(), Some(v));
    }
    if let Some(v) = find("optifine:OptiFine") {
        return ("optifine".into(), Some(v));
    }
    let lower = json.id.to_ascii_lowercase();
    if lower.contains("forge") {
        return ("forge".into(), None);
    }
    if lower.contains("fabric") {
        return ("fabric".into(), None);
    }
    ("vanilla".into(), None)
}

pub fn guess_game_version(id: &str) -> String {
    let re = regex::Regex::new(r"^fabric-loader-[^-]+-(.+)$").unwrap();
    if let Some(c) = re.captures(id) {
        return c[1].to_string();
    }
    let re = regex::Regex::new(r"^quilt-loader-[^-]+-(.+)$").unwrap();
    if let Some(c) = re.captures(id) {
        return c[1].to_string();
    }
    let re = regex::Regex::new(r"(\d+\.\d+(?:\.\d+)?)").unwrap();
    if let Some(c) = re.captures(id) {
        return c[1].to_string();
    }
    id.to_string()
}

pub fn required_java_major(game_version: &str, explicit: Option<u32>) -> u32 {
    if let Some(v) = explicit {
        if v > 0 {
            return v;
        }
    }
    let re = regex::Regex::new(r"^(\d+)\.(\d+)(?:\.(\d+))?").unwrap();
    let Some(caps) = re.captures(game_version) else {
        return 8;
    };
    let major: u32 = caps[1].parse().unwrap_or(0);
    let minor: u32 = caps[2].parse().unwrap_or(0);
    let patch: u32 = caps
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    if major > 1 {
        return 21;
    }
    if minor >= 20 && patch >= 5 {
        return 21;
    }
    if minor >= 18 {
        return 17;
    }
    if minor >= 17 {
        return 16;
    }
    8
}

pub async fn read_version_json(game_dir: &str, id: &str) -> VersionJson {
    let p = Path::new(game_dir)
        .join("versions")
        .join(id)
        .join(format!("{id}.json"));
    let mut json: VersionJson = super::util::read_json(&p).await;
    if json.id.is_empty() {
        json.id = id.to_string();
    }
    json
}

pub async fn load_version_chain(game_dir: &str, id: &str) -> Result<Vec<VersionJson>, String> {
    let mut chain: Vec<VersionJson> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut current = Some(id.to_string());
    while let Some(cur) = current {
        if seen.contains(&cur) || chain.len() >= 12 {
            break;
        }
        seen.push(cur.clone());
        let json = read_version_json(game_dir, &cur).await;
        if json.id.is_empty() {
            return Err(format!("版本 {cur} 的 JSON 不存在或已损坏"));
        }
        current = json.inherits_from.clone();
        chain.insert(0, json);
    }
    if chain.is_empty() {
        return Err(format!("版本 {id} 的 JSON 不存在或已损坏"));
    }
    Ok(chain)
}

pub fn merge_versions(chain: &[VersionJson], game_dir: &str, id: &str) -> ResolvedVersion {
    let leaf = chain.last().cloned().unwrap_or_default();
    let mut libs: Vec<Library> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for json in chain {
        for lib in json.libraries.clone().unwrap_or_default() {
            let has_os_version_rule = lib
                .rules
                .as_ref()
                .map(|rules| rules.iter().any(|r| r.os.as_ref().and_then(|o| o.version.as_ref()).is_some()))
                .unwrap_or(false);
            let mut key = lib_key(&lib.name);
            if has_os_version_rule {
                if let Some(p) = library_name_parts(&lib.name) {
                    key = format!("{key}@{}", p.version);
                }
            }
            match index.get(&key) {
                Some(&i) => libs[i] = lib,
                None => {
                    index.insert(key, libs.len());
                    libs.push(lib);
                }
            }
        }
    }

    let mut game: Vec<ArgValue> = Vec::new();
    let mut jvm: Vec<ArgValue> = Vec::new();
    for json in chain {
        if let Some(args) = &json.arguments {
            if let Some(g) = &args.game {
                game.extend(g.clone());
            }
            if let Some(j) = &args.jvm {
                jvm.extend(j.clone());
            }
        }
    }

    let mut downloads: HashMap<String, DownloadArtifact> = HashMap::new();
    let mut main_class = String::new();
    let mut assets = "legacy".to_string();
    let mut asset_index = None;
    let mut logging = None;
    let mut java_major = 0u32;
    let mut kind = leaf.kind.clone().unwrap_or_else(|| "release".into());
    let mut minecraft_arguments = None;

    for json in chain {
        if let Some(d) = &json.downloads {
            for (k, v) in d {
                downloads.insert(k.clone(), v.clone());
            }
        }
        if let Some(m) = &json.main_class {
            main_class = m.clone();
        }
        if let Some(a) = &json.assets {
            assets = a.clone();
        }
        if let Some(ai) = &json.asset_index {
            asset_index = Some(ai.clone());
        }
        if let Some(l) = &json.logging {
            if let Some(c) = &l.client {
                logging = Some(c.clone());
            }
        }
        if let Some(jv) = &json.java_version {
            if let Some(m) = jv.major_version {
                if m > 0 {
                    java_major = m;
                }
            }
        }
        if let Some(k) = &json.kind {
            kind = k.clone();
        }
        if let Some(m) = &json.minecraft_arguments {
            minecraft_arguments = Some(m.clone());
        }
    }

    let root_id = chain.first().map(|c| c.id.clone()).unwrap_or_default();
    let game_version = if chain.len() > 1 {
        root_id
    } else {
        guess_game_version(&root_id)
    };

    let mut jar_id = id.to_string();
    for json in chain.iter().rev() {
        let candidate = Path::new(game_dir)
            .join("versions")
            .join(&json.id)
            .join(format!("{}.jar", json.id));
        if candidate.exists() {
            jar_id = json.id.clone();
            break;
        }
    }

    ResolvedVersion {
        id: id.to_string(),
        kind,
        game_version: game_version.clone(),
        main_class,
        libraries: libs,
        jvm_args: jvm,
        game_args: game,
        minecraft_arguments,
        asset_index,
        assets,
        logging,
        java_major: required_java_major(&game_version, Some(java_major)),
        downloads,
        version_dir: Path::new(game_dir).join("versions").join(id),
        json_path: Path::new(game_dir)
            .join("versions")
            .join(id)
            .join(format!("{id}.json")),
        chain: chain.iter().map(|c| c.id.clone()).collect(),
        jar_id,
    }
}

pub async fn resolve_version(game_dir: &str, id: &str) -> Result<ResolvedVersion, String> {
    let chain = load_version_chain(game_dir, id).await?;
    Ok(merge_versions(&chain, game_dir, id))
}

#[derive(Clone, Debug)]
pub struct ScannedVersion {
    pub id: String,
    pub json: VersionJson,
    pub broken: Option<String>,
}

pub async fn scan_version_dir(game_dir: &str) -> Vec<ScannedVersion> {
    let dir = Path::new(game_dir).join("versions");
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        if entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            names.push(entry.file_name().to_string_lossy().to_string());
        }
    }

    let mut out = Vec::new();
    for name in names {
        let base = dir.join(&name);
        let mut files: Vec<String> = Vec::new();
        if let Ok(mut frd) = tokio::fs::read_dir(&base).await {
            while let Ok(Some(entry)) = frd.next_entry().await {
                files.push(entry.file_name().to_string_lossy().to_string());
            }
        }
        let mut candidates = vec![format!("{name}.json"), "version.json".to_string()];
        for f in &files {
            if f.ends_with(".json") && f != &format!("{name}.json") && f != "version.json" {
                candidates.push(f.clone());
            }
        }
        let mut parsed: Option<VersionJson> = None;
        let mut last_error = String::new();
        for file in candidates {
            let p = base.join(&file);
            match tokio::fs::read(&p).await {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string();
                    match serde_json::from_str::<VersionJson>(&text) {
                        Ok(mut json) => {
                            if json.id.is_empty() {
                                json.id = name.clone();
                            }
                            parsed = Some(json);
                            break;
                        }
                        Err(e) => last_error = e.to_string(),
                    }
                }
                Err(e) => last_error = e.to_string(),
            }
        }
        match parsed {
            Some(json) => out.push(ScannedVersion {
                id: name,
                json,
                broken: None,
            }),
            None => out.push(ScannedVersion {
                id: name.clone(),
                json: VersionJson {
                    id: name,
                    ..Default::default()
                },
                broken: Some(if last_error.is_empty() {
                    "缺少版本 JSON".into()
                } else {
                    last_error
                }),
            }),
        }
    }
    out
}

pub fn version_json_path(game_dir: &str, id: &str) -> PathBuf {
    normalize_join(
        Path::new(game_dir),
        &format!("versions/{id}/{id}.json"),
    )
}

pub fn jar_exists(game_dir: &str, id: &str) -> bool {
    super::util::exists_sync(
        &Path::new(game_dir)
            .join("versions")
            .join(id)
            .join(format!("{id}.jar")),
    )
}

pub fn display_path(p: &Path) -> String {
    to_slash(p)
}