use crate::core::{db_path, key_extractor};
use crate::commands::AppState;
use serde::Serialize;
use tauri::State;

/// 探测结果
#[derive(Debug, Clone, Serialize)]
pub struct DetectResult {
    pub db_path: db_path::DatabaseInfo,
    pub key: Option<String>,
    pub error: Option<String>,
}

/// 自动检测数据库路径
#[tauri::command]
pub fn detect_database() -> db_path::DatabaseInfo {
    db_path::detect()
}

/// 验证数据库文件
#[tauri::command]
pub fn validate_database(path: String) -> bool {
    db_path::validate(&path)
}

/// 扫描进程内存提取密钥
#[tauri::command]
pub async fn extract_key(path: String) -> Result<DetectResult, String> {
    if !db_path::validate(&path) {
        return Err("无效的数据库文件路径".to_string());
    }

    match key_extractor::extract_key(&path) {
        Ok(key_result) => {
            let db_info = db_path::DatabaseInfo {
                path: path.clone(),
                exists: true,
                edition: "Trae CN".to_string(),
            };
            Ok(DetectResult {
                db_path: db_info,
                key: Some(key_result.enc_key),
                error: None,
            })
        }
        Err(e) => {
            let db_info = db_path::DatabaseInfo {
                path,
                exists: true,
                edition: "Trae CN".to_string(),
            };
            Ok(DetectResult {
                db_path: db_info,
                key: None,
                error: Some(e),
            })
        }
    }
}

/// 保存密钥到应用缓存
#[tauri::command]
pub fn save_key(state: State<AppState>, key: String) {
    if let Ok(mut cached_key) = state.enc_key.lock() {
        *cached_key = Some(key);
    }
}

/// 获取缓存的密钥
#[tauri::command]
pub fn get_cached_key(state: State<AppState>) -> Option<String> {
    state.enc_key.lock().ok().and_then(|k| k.clone())
}

/// 清除缓存的密钥
#[tauri::command]
pub fn clear_cached_key(state: State<AppState>) {
    if let Ok(mut cached_key) = state.enc_key.lock() {
        *cached_key = None;
    }
}

/// 保存数据库路径到缓存
#[tauri::command]
pub fn save_db_path(state: State<AppState>, path: String) {
    if let Ok(mut cached_path) = state.db_path.lock() {
        *cached_path = Some(path);
    }
}

/// 获取缓存的数据库路径
#[tauri::command]
pub fn get_cached_db_path(state: State<AppState>) -> Option<String> {
    state.db_path.lock().ok().and_then(|p| p.clone())
}