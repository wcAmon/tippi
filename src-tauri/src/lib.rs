use std::sync::Arc;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};
use tracing_subscriber::EnvFilter;

mod chat;
mod checkpoints;
mod config;
mod delegate;
mod events;
mod files;
mod mlx;
mod notes;
mod pty;
mod search;
pub mod serve;
mod shell;
mod state;
mod tippi;
mod workspace;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("tippi=info")))
        .init();

    let state = Arc::new(AppState::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(state.clone())
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            {
                // Tippi is a regular desktop app with a tray companion. Keep it
                // visible in the Dock so users can switch back to it normally.
                app.set_dock_visibility(true);
            }

            // Tray icon so closing the window doesn't kill the app.
            let quit_item = MenuItem::with_id(app, "quit", "Quit Tippi", true, None::<&str>)?;
            let show_item = MenuItem::with_id(app, "show", "Show Tippi", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let _tray = TrayIconBuilder::with_id("main")
                .menu(&menu)
                .icon(app.default_window_icon().unwrap().clone())
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "quit" => app.exit(0),
                    "show" => show_main_window(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            // Hide-on-close: window closing only hides, app stays alive.
            if let Some(window) = app.get_webview_window("main") {
                let window_clone = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        let _ = window_clone.hide();
                        api.prevent_close();
                    }
                });
            }

            // Boot MLX server in background.
            let handle = app.handle().clone();
            let state_for_boot = state.clone();
            tauri::async_runtime::spawn(async move {
                state_for_boot
                    .set_events(std::sync::Arc::new(crate::events::TauriSink(handle)))
                    .await;
                state_for_boot.boot().await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // PTY
            pty::pty_list,
            pty::pty_open,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_close,
            pty::pty_rename,
            pty::pty_replay,
            // Files
            files::fs_list,
            files::fs_read_text,
            files::fs_write_text,
            files::fs_home,
            // Shell
            shell::shell_run,
            // Chat
            chat::chat_send,
            chat::chat_history,
            chat::chat_clear,
            chat::mlx_status,
            // Checkpoints
            checkpoints::checkpoint_save_from_session,
            checkpoints::checkpoint_list,
            checkpoints::checkpoint_read,
            checkpoints::checkpoint_delete,
            // Notes
            notes::notes_list,
            notes::notes_read,
            notes::notes_save,
            notes::notes_delete,
            // Config + capabilities
            config::config_get,
            config::config_set,
            workspace::workspace_startup,
            chat::capabilities_get,
            chat::capabilities_refresh,
            chat::screenshot_response,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}
