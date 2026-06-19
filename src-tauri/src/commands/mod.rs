pub mod detect;
pub mod export_cmd;

use std::sync::Mutex;

/// 共享的应用状态
pub struct AppState {
    pub db_path: Mutex<Option<String>>,
    pub enc_key: Mutex<Option<String>>,
    pub output_dir: Mutex<Option<String>>,
    pub decrypted_db_path: Mutex<Option<String>>,
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            db_path: Mutex::new(None),
            enc_key: Mutex::new(None),
            output_dir: Mutex::new(None),
            decrypted_db_path: Mutex::new(None),
        }
    }
}