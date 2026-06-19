mod core;
mod commands;

use commands::AppState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new())
        .setup(|app| {
            // 设置系统托盘
            setup_tray(app)?;
            // 窗口关闭时隐藏到托盘
            setup_window_handler(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::detect::detect_database,
            commands::detect::validate_database,
            commands::detect::extract_key,
            commands::detect::save_key,
            commands::detect::get_cached_key,
            commands::detect::clear_cached_key,
            commands::detect::save_db_path,
            commands::detect::get_cached_db_path,
            commands::export_cmd::decrypt_database_cmd,
            commands::export_cmd::export_all_cmd,
            commands::export_cmd::save_output_dir,
            commands::export_cmd::get_output_dir,
            commands::export_cmd::get_decrypted_db_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn setup_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
    use tauri::image::Image;
    use tauri::menu::{MenuBuilder, MenuItemBuilder};

    // 托盘菜单
    let show_item = MenuItemBuilder::with_id("show", "显示窗口")
        .accelerator("CmdOrCtrl+Shift+H")
        .build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "退出")
        .accelerator("CmdOrCtrl+Q")
        .build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&show_item)
        .separator()
        .item(&quit_item)
        .build()?;

    // 托盘图标
    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;

    let tray = TrayIconBuilder::new()
        .icon(icon)
        .tooltip("Trae History Exporter")
        .menu(&menu)
        .on_menu_event(move |app, event| {
            match event.id().as_ref() {
                "show" => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "quit" => {
                    app.exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            // 左键单击显示窗口
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        })
        .build(app)?;

    // 防止 TrayIcon 被 drop（drop 会导致托盘图标从系统中移除）
    // 使用 Box::leak 使其在整个应用生命周期内有效
    let _ = Box::leak(Box::new(tray));

    Ok(())
}

/// 配置窗口事件：关闭时隐藏到托盘而非退出
fn setup_window_handler(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;
    use std::sync::Mutex;

    if let Some(window) = app.get_webview_window("main") {
        let window_arc = Arc::new(Mutex::new(window.clone()));
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // 阻止实际关闭，改为隐藏到托盘
                api.prevent_close();
                if let Ok(win) = window_arc.lock() {
                    let _ = win.hide();
                }
            }
        });
    }
    Ok(())
}