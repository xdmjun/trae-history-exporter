use serde::Serialize;
use std::path::{Path, PathBuf};

/// 数据库路径发现结果
#[derive(Debug, Clone, Serialize)]
pub struct DatabaseInfo {
    pub path: String,
    pub exists: bool,
    pub edition: String, // "Trae CN" 或 "Trae" 或 "unknown"
}

/// 所有可能的 Trae 数据库路径（按优先级排序）
fn candidate_paths() -> Vec<(String, PathBuf)> {
    let mut candidates = Vec::new();

    // Windows: %APPDATA%\Trae CN\ModularData\ai-agent\database.db
    if let Some(appdata) = dirs::data_dir() {
        // `dirs::data_dir()` on Windows returns C:\Users\<user>\AppData\Roaming
        candidates.push((
            "Trae CN".to_string(),
            appdata.join("Trae CN").join("ModularData").join("ai-agent").join("database.db"),
        ));
        candidates.push((
            "Trae".to_string(),
            appdata.join("Trae").join("ModularData").join("ai-agent").join("database.db"),
        ));
    }

    // macOS: ~/Library/Application Support/Trae CN/ModularData/ai-agent/database.db
    if let Some(home) = std::env::var_os("HOME") {
        let home_path = PathBuf::from(home);
        candidates.push((
            "Trae CN".to_string(),
            home_path
                .join("Library")
                .join("Application Support")
                .join("Trae CN")
                .join("ModularData")
                .join("ai-agent")
                .join("database.db"),
        ));
        candidates.push((
            "Trae".to_string(),
            home_path
                .join("Library")
                .join("Application Support")
                .join("Trae")
                .join("ModularData")
                .join("ai-agent")
                .join("database.db"),
        ));
    }

    candidates
}

/// 自动检测 Trae 数据库路径
///
/// 按以下顺序检测：
/// 1. 标准路径自动检测
/// 2. 手动指定路径
/// 3. 用户浏览选择（由前端处理）
pub fn detect() -> DatabaseInfo {
    // 先尝试标准路径
    for (edition, path) in candidate_paths() {
        if path.exists() {
            return DatabaseInfo {
                path: path.to_string_lossy().to_string(),
                exists: true,
                edition,
            };
        }
    }

    // 未找到，返回第一个候选路径作为默认建议
    let first = candidate_paths().into_iter().next();
    match first {
        Some((edition, path)) => DatabaseInfo {
            path: path.to_string_lossy().to_string(),
            exists: false,
            edition,
        },
        None => DatabaseInfo {
            path: String::new(),
            exists: false,
            edition: "unknown".to_string(),
        },
    }
}

/// 验证指定路径是否为有效的 Trae 数据库文件
pub fn validate(path: &str) -> bool {
    let p = Path::new(path);
    if !p.exists() || !p.is_file() {
        return false;
    }

    // 检查文件大小（至少一个页面 4096 字节）
    if let Ok(meta) = p.metadata() {
        if meta.len() < 4096 {
            return false;
        }
    } else {
        return false;
    }

    // SQLCipher 加密数据库的第一个字节通常是 salt（非 ASCII）
    // 简单的检查：读取前 16 字节，确认不是明文 SQLite
    if let Ok(data) = std::fs::read(p) {
        if data.len() >= 16 {
            // 明文 SQLite header: "SQLite format 3\0"
            // 加密数据库前 16 字节应该是 salt（乱码）
            let sqlite_header = b"SQLite format 3\x00";
            if &data[..16] == sqlite_header {
                return false; // 是明文 SQLite，不是加密数据库
            }
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_candidate_paths_not_empty() {
        let paths = candidate_paths();
        assert!(!paths.is_empty(), "Should have at least one candidate path");
    }

    #[test]
    fn test_validate_nonexistent_path() {
        assert!(!validate("C:\\nonexistent\\path\\database.db"));
    }

    #[test]
    fn test_detect_returns_info() {
        let info = detect();
        // Should always return something (either found or default)
        assert!(!info.edition.is_empty());
    }
}