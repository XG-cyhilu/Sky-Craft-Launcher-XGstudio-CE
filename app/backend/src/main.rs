#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod platform;
mod services;

use std::sync::Arc;

use tauri::{Emitter, Manager};

use platform::state::AppState;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();

            let store = tauri::async_runtime::block_on(services::config::load_store());
            let state = AppState::new(store);
            app.manage(state.clone());

            let main_win = platform::window::create_main(&handle)?;
            let _ = main_win.set_focus();
            let _ = main_win.show();

            let show_handle = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                if let Some(w) = show_handle.get_webview_window(platform::window::MAIN) {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                let _ = show_handle.emit("state:changed", ());
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                if window.label() == platform::window::MAIN {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_state,
            commands::app_refresh,
            commands::fetch_versions,
            commands::fetch_fabric_loaders,
            commands::install,
            commands::install_fabric,
            commands::abort_install,
            commands::launch,
            commands::kill_game,
            commands::save_config,
            commands::save_account,
            commands::add_account,
            commands::open_account,
            commands::switch_account,
            commands::delete_account,
            commands::pick_java,
            commands::pick_dir,
            commands::pick_modpack,
            commands::import_modpack,
            commands::open_path,
            commands::open_external,
            commands::check_update,
            commands::download_update,
            commands::download_java,
            commands::bug_context,
            commands::submit_bug,
            commands::export_bug,
            commands::pick_bug_screenshot,
            commands::egg_bounce,
            commands::egg_fall,
            commands::egg_clang,
            commands::open_manager,
            commands::focus_home,
            commands::minimize_window,
            commands::close_window,
            commands::fit_window,
            commands::resize_window,
            commands::notify,
            commands::dismiss_notification,
            commands::delete_version,
            commands::check_version,
            commands::list_mods,
            commands::toggle_mod,
            commands::delete_mod,
            commands::list_saves,
            commands::delete_save,
            commands::list_content,
            commands::search_content,
            commands::install_content,
            commands::delete_content,
            commands::forge_versions,
            commands::install_forge,
            commands::quilt_loaders,
            commands::install_quilt,
            commands::neo_versions,
            commands::install_neoforge,
            commands::list_servers,
            commands::save_servers,
            commands::search_mods,
            commands::install_mod,
            commands::ms_start,
            commands::ms_poll,
            commands::ms_web_login,
            commands::ms_complete,
            commands::open_login_window,
            commands::close_login_window,
            commands::recent_logs,
            commands::open_logs,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    state.quitting.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
}