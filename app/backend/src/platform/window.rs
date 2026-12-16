//! 窗口管理：主窗 / 登录窗 / 通知窗 / 彩蛋覆盖窗，以及尺寸动画。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, LogicalPosition, LogicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use super::state::AppState;

pub const MAIN: &str = "main";
pub const LOGIN: &str = "login";
pub const NOTIFICATION: &str = "notification";
pub const EGG_FALL: &str = "egg-fall";

const HOME_W: f64 = 640.0;
const HOME_H: f64 = 480.0;
const MANAGER_W: f64 = 880.0;
const MANAGER_H: f64 = 620.0;
const NOTIF_W: f64 = 380.0;
const NOTIF_H: f64 = 120.0;
const NOTIF_GAP: f64 = 12.0;

pub fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(MAIN)
}

pub fn create_main(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let win = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("SCL")
        .inner_size(HOME_W, HOME_H)
        .min_inner_size(560.0, 360.0)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .visible(false)
        .center()
        .build()?;
    Ok(win)
}

fn aux(app: &AppHandle, label: &str, view: &str, width: f64, height: f64) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("index.html?view={view}").into()))
        .title("SCL")
        .inner_size(width, height)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .focused(false)
        .visible(false)
        .build()
}

/// 通知窗口：右下角向上堆叠。
pub async fn show_notification(
    app: &AppHandle,
    state: &Arc<AppState>,
    kind: &str,
    text: &str,
) -> Result<(), String> {
    let index = state.notification_count.fetch_add(1, Ordering::SeqCst);
    let label = format!("{NOTIFICATION}-{index}");
    let win = aux(app, &label, "notification", NOTIF_W, NOTIF_H)
        .map_err(|e| format!("创建通知窗口失败：{e}"))?;

    if let Ok(Some(monitor)) = win.current_monitor() {
        let scale = monitor.scale_factor();
        let work = monitor.work_area();
        let x = work.position.x as f64 / scale + work.size.width as f64 / scale - NOTIF_W - 16.0;
        let y = work.position.y as f64 / scale + work.size.height as f64 / scale
            - NOTIF_H
            - 16.0
            - index as f64 * (NOTIF_H + NOTIF_GAP);
        let _ = win.set_position(LogicalPosition::new(x, y));
    }

    let _ = win.show();
    let payload = serde_json::json!({ "kind": kind, "text": text });
    let _ = app.emit_to(&label, "notify:init", payload.clone());
    let _ = app.emit("notify:init", payload);

    let app2 = app.clone();
    let label2 = label.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(3600)).await;
        if let Some(win) = app2.get_webview_window(&label2) {
            let _ = app2.emit_to(&label2, "notif:fall", serde_json::json!({ "angle": 8.0 }));
            tokio::time::sleep(Duration::from_millis(220)).await;
            let _ = win.close();
        }
    });
    Ok(())
}

pub fn dismiss_notifications(app: &AppHandle) {
    for (label, win) in app.webview_windows() {
        if label.starts_with(NOTIFICATION) {
            let _ = win.close();
        }
    }
}

/// 登录窗口（微软登录页）。
pub fn open_login_window(app: &AppHandle, info: &serde_json::Value) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(LOGIN) {
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit_to(LOGIN, "login:init", info.clone());
        return Ok(());
    }
    let win = aux(app, LOGIN, "login", 520.0, 640.0).map_err(|e| format!("创建登录窗口失败：{e}"))?;
    let _ = win.center();
    let _ = win.show();
    let _ = win.set_focus();
    let payload = info.clone();
    let handle = app.clone();
    let label = LOGIN.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(320));
        let _ = handle.emit_to(&label, "login:init", payload);
    });
    Ok(())
}

pub fn close_login_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LOGIN) {
        let _ = win.close();
    }
}

/// 彩蛋：窗口抖动。
pub async fn bounce(app: &AppHandle) {
    let Some(win) = main_window(app) else { return };
    let Ok(start) = win.outer_position() else { return };
    let sequence = [(-6.0, 0.0), (6.0, -2.0), (-4.0, 0.0), (4.0, 2.0), (-2.0, 0.0)];
    for (dx, dy) in sequence {
        let _ = win.set_position(LogicalPosition::new(start.x as f64 + dx, start.y as f64 + dy));
        tokio::time::sleep(Duration::from_millis(28)).await;
    }
    let _ = win.set_position(LogicalPosition::new(start.x as f64, start.y as f64));
}

/// 让窗口高度贴合内容（保持顶部不动）。
pub async fn fit_height(app: &AppHandle, state: &Arc<AppState>, height: f64) {
    if !state.dynamic_window.load(Ordering::SeqCst) {
        return;
    }
    let Some(win) = main_window(app) else { return };
    let Ok(size) = win.inner_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let w = size.width as f64 / scale;
    let h = size.height as f64 / scale;
    // 目标高度与当前几乎一致时跳过，防止前端重排与动画互相触发形成回环。
    if (h - height).abs() < 2.0 {
        return;
    }
    animate_size(app, &win, w, h, w, height).await;
}

/// 切换首页/管理页的窗口尺寸。
pub async fn resize_window(app: &AppHandle, state: &Arc<AppState>, width: f64, height: f64) {
    if !state.dynamic_window.load(Ordering::SeqCst) {
        return;
    }
    let Some(win) = main_window(app) else { return };
    let Ok(size) = win.inner_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    animate_size(app, &win, size.width as f64 / scale, size.height as f64 / scale, width, height).await;
}

async fn animate_size(app: &AppHandle, win: &WebviewWindow, from_w: f64, from_h: f64, to_w: f64, to_h: f64) {
    let state = win.app_handle().state::<crate::platform::state::AppState>();
    // 若有动画进行中：不排队逐帧动画，直接把窗口设到目标尺寸并立即解除动画态，
    // 保证任何请求都不丢、事件标志不会卡在 true。
    if state.window_animating.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let _ = win.set_size(LogicalSize::new(to_w, to_h));
        state
            .window_animating
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = app.emit("window:animating", false);
        return;
    }
    let _ = app.emit("window:animating", true);
    let steps = 10;
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let ease = 1.0 - (1.0 - t).powi(3);
        let w = from_w + (to_w - from_w) * ease;
        let h = from_h + (to_h - from_h) * ease;
        let _ = win.set_size(LogicalSize::new(w, h));
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    let _ = win.set_size(LogicalSize::new(to_w, to_h));
    win.app_handle()
        .state::<crate::platform::state::AppState>()
        .window_animating
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let _ = app.emit("window:animating", false);
}

/// 彩蛋：整窗内容掉落（覆盖层 + 主窗隐藏）。
pub async fn egg_fall(app: &AppHandle, _state: &Arc<AppState>) {
    let Some(main) = main_window(app) else { return };
    let Ok(Some(monitor)) = main.current_monitor() else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let w = area.size.width as f64 / scale;
    let h = area.size.height as f64 / scale;
    let x = area.position.x as f64 / scale;
    let y = area.position.y as f64 / scale;

    let win = match WebviewWindowBuilder::new(app, EGG_FALL, WebviewUrl::App("index.html?view=eggFall".into()))
        .title("SCL")
        .inner_size(w, h)
        .position(x, y)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .build()
    {
        Ok(w) => w,
        Err(_) => return,
    };
    let _ = win.show();
    let _ = main.hide();

    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(220));
        let _ = app2.emit_to(EGG_FALL, "eggFall:image", serde_json::json!({ "items": [] }));
    });

    let app3 = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(4200)).await;
        if let Some(w) = app3.get_webview_window(EGG_FALL) {
            let _ = w.close();
        }
        if let Some(m) = app3.get_webview_window(MAIN) {
            let _ = m.show();
            let _ = m.set_focus();
        }
    });
}

pub async fn focus_main(app: &AppHandle) {
    if let Some(win) = main_window(app) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

pub async fn switch_view(app: &AppHandle, state: &Arc<AppState>, home: bool, tab: Option<String>) {
    let (w, h) = if home { (HOME_W, HOME_H) } else { (MANAGER_W, MANAGER_H) };
    resize_window(app, state, w, h).await;
    let _ = app.emit("view:change", if home { "home" } else { "manager" });
    if let Some(tab) = tab {
        let _ = app.emit("manager:navigate", tab);
    }
    focus_main(app).await;
}