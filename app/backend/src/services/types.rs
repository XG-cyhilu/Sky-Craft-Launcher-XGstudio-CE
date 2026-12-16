//! 前后端共享的数据结构（JSON 字段全部 camelCase，与原 Electron 版保持一致）。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct LauncherConfig {
    pub game_dir: String,
    pub java_path: String,
    pub max_memory: u32,
    pub min_memory: u32,
    pub jvm_args: String,
    pub width: u32,
    pub height: u32,
    pub custom_resolution: bool,
    pub fullscreen: bool,
    pub mirror: String,
    pub selected_version: String,
    pub close_on_launch: bool,
    pub last_played: HashMap<String, i64>,
    pub memory_overrides: HashMap<String, u32>,
    pub java_overrides: HashMap<String, String>,
    pub ms_client_id: String,
    pub language: String,
    pub dynamic_window: bool,
    pub isolated_versions: HashMap<String, bool>,
    pub auto_download_java: bool,
    pub theme: String,
    pub update_url: String,
    pub tilt_strength: u32,
    pub game_language: String,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            game_dir: String::new(),
            java_path: String::new(),
            max_memory: 2048,
            min_memory: 512,
            jvm_args: String::new(),
            width: 854,
            height: 480,
            custom_resolution: false,
            fullscreen: false,
            mirror: "bmclapi".into(),
            selected_version: String::new(),
            close_on_launch: false,
            last_played: HashMap::new(),
            memory_overrides: HashMap::new(),
            java_overrides: HashMap::new(),
            ms_client_id: String::new(),
            language: "zh-CN".into(),
            dynamic_window: true,
            isolated_versions: HashMap::new(),
            auto_download_java: true,
            theme: "system".into(),
            update_url: String::new(),
            tilt_strength: 100,
            game_language: "zh_cn".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub username: String,
    pub uuid: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub live: Option<bool>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreData {
    pub config: LauncherConfig,
    pub accounts: Vec<Account>,
    pub current_account_id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct VersionSummary {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub loader: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_version: Option<String>,
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_major: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played: Option<i64>,
    pub path: String,
    pub has_jar: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct JavaInfo {
    pub path: String,
    pub version: String,
    pub major: u32,
    pub vendor: String,
    pub arch: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub release_time: String,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct FabricLoader {
    pub version: String,
    pub stable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub id: String,
    pub phase: String,
    pub label: String,
    pub current: u64,
    pub total: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub speed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub source: String,
    pub level: String,
    pub text: String,
    pub time: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunningState {
    pub version_id: String,
    pub pid: u32,
    pub started_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub config: LauncherConfig,
    pub accounts: Vec<Account>,
    pub current_account_id: String,
    pub versions: Vec<VersionSummary>,
    pub javas: Vec<JavaInfo>,
    pub running: Option<RunningState>,
    pub app_version: String,
    pub platform: String,
    pub total_mem_mb: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_file: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub urls: Option<HashMap<String, String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    pub title: String,
    pub detail: String,
    pub suggestions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_file: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct BugContext {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub locale: String,
    pub total_mem: u64,
    pub game_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_major: Option<u32>,
    pub versions: Vec<String>,
    pub mods: Vec<String>,
    pub logs: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub name: String,
    #[serde(rename = "dataUrl")]
    pub data_url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct BugSubmit {
    pub title: String,
    #[serde(default)]
    pub category: String,
    pub description: String,
    #[serde(default)]
    pub steps: Option<String>,
    #[serde(default)]
    pub contact: Option<String>,
    #[serde(default)]
    pub include_logs: bool,
    #[serde(default)]
    pub include_system: bool,
    #[serde(default)]
    pub include_mods: bool,
    #[serde(default)]
    pub screenshots: Option<Vec<Screenshot>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct BugSubmitResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerEntry {
    pub name: String,
    pub ip: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContentEntry {
    pub name: String,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SaveEntry {
    pub name: String,
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProjectHit {
    pub id: String,
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub downloads: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct VersionList {
    pub releases: Vec<RemoteVersion>,
    pub snapshots: Vec<RemoteVersion>,
    pub latest: LatestVersions,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}