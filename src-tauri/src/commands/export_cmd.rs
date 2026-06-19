use crate::commands::AppState;
use crate::core::{decrypt, exporter};
use tauri::State;

/// 解密数据库并缓存到临时文件
#[tauri::command]
pub fn decrypt_database_cmd(
    state: State<AppState>,
    enc_key_hex: String,
    encrypted_path: String,
    output_path: String,
) -> Result<decrypt::DecryptStats, String> {
    let stats = decrypt::decrypt_database(&enc_key_hex, &encrypted_path, &output_path)?;

    if let Ok(mut cached) = state.decrypted_db_path.lock() {
        *cached = Some(output_path);
    }

    Ok(stats)
}

/// 执行导出
#[tauri::command]
pub fn export_all_cmd(
    state: State<AppState>,
    decrypted_db_path: String,
    output_dir: String,
    force: bool,
) -> Result<exporter::ExportStats, String> {
    let stats = exporter::export_all(&decrypted_db_path, &output_dir, force)?;

    if let Ok(mut cached) = state.output_dir.lock() {
        *cached = Some(output_dir);
    }

    Ok(stats)
}

/// 保存输出目录
#[tauri::command]
pub fn save_output_dir(state: State<AppState>, dir: String) {
    if let Ok(mut cached) = state.output_dir.lock() {
        *cached = Some(dir);
    }
}

/// 获取缓存输出目录
#[tauri::command]
pub fn get_output_dir(state: State<AppState>) -> Option<String> {
    state.output_dir.lock().ok().and_then(|d| d.clone())
}

/// 获取解密后的数据库路径
#[tauri::command]
pub fn get_decrypted_db_path(state: State<AppState>) -> Option<String> {
    state.decrypted_db_path.lock().ok().and_then(|p| p.clone())
}