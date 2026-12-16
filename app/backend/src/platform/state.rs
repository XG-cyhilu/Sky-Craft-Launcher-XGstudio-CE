//! 运行时状态：配置快照、安装取消、日志缓冲、通知计数。

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::services::types::{LogLine, RunningState, StoreData};
use crate::services::util::Cancel;

pub struct AppState {
    pub data: RwLock<StoreData>,
    pub running: RwLock<Option<RunningState>>,
    pub install_cancel: Mutex<Option<Cancel>>,
    pub installing: AtomicBool,
    pub logs: RwLock<Vec<LogLine>>,
    pub current_log_file: RwLock<Option<String>>,
    pub dynamic_window: AtomicBool,
    pub window_animating: AtomicBool,
    pub notification_count: AtomicU32,
    pub quitting: AtomicBool,
}

impl AppState {
    pub fn new(data: StoreData) -> Arc<Self> {
        Arc::new(Self {
            dynamic_window: AtomicBool::new(data.config.dynamic_window),
            window_animating: AtomicBool::new(false),
            data: RwLock::new(data),
            running: RwLock::new(None),
            install_cancel: Mutex::new(None),
            installing: AtomicBool::new(false),
            logs: RwLock::new(Vec::new()),
            current_log_file: RwLock::new(None),
            notification_count: AtomicU32::new(0),
            quitting: AtomicBool::new(false),
        })
    }

    pub async fn config(&self) -> crate::services::types::LauncherConfig {
        self.data.read().await.config.clone()
    }

    pub async fn push_log(&self, line: LogLine) {
        let mut logs = self.logs.write().await;
        logs.push(line);
        if logs.len() > 800 {
            let drop = logs.len() - 800;
            logs.drain(0..drop);
        }
    }

    pub async fn recent_logs(&self) -> Vec<LogLine> {
        self.logs.read().await.clone()
    }
}