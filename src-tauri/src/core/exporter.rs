use regex::Regex;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Sha256, Digest};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

// ============================================================================
// 数据类型
// ============================================================================

/// 导出统计
#[derive(Debug, Clone, Serialize)]
pub struct ExportStats {
    pub total_sessions: u64,
    pub exported: u64,
    pub skipped: u64,
    pub project_count: u64,
    pub elapsed_secs: f64,
    pub output_dir: String,
    pub projects: Vec<ProjectSummary>,
}

/// 项目汇总
#[derive(Debug, Clone, Serialize)]
pub struct ProjectSummary {
    pub name: String,
    pub count: u64,
}

/// 会话记录
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionRecord {
    session_id: String,
    title: String,
    project_folder: String,
    file_path: String,
    exported_at: String,
    checksum: String,
}

/// 增量导出索引
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportIndex {
    version: u32,
    last_export_at: String,
    sessions: HashMap<String, SessionRecord>,
}

impl ExportIndex {
    fn new() -> Self {
        ExportIndex {
            version: 1,
            last_export_at: String::new(),
            sessions: HashMap::new(),
        }
    }

    fn load(output_dir: &str) -> Self {
        let path = Path::new(output_dir).join(".trae-export-index.json");
        if path.exists() {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    if let Ok(index) = serde_json::from_str(&content) {
                        return index;
                    }
                }
                Err(_) => {}
            }
        }
        ExportIndex::new()
    }

    fn save(&self, output_dir: &str) -> Result<(), String> {
        let path = Path::new(output_dir).join(".trae-export-index.json");
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("序列化索引失败: {e}"))?;
        std::fs::write(&path, content)
            .map_err(|e| format!("写入索引文件失败: {e}"))?;
        Ok(())
    }

    fn contains(&self, session_id: &str) -> bool {
        self.sessions.contains_key(session_id)
    }
}

/// 对话消息
#[derive(Debug)]
struct ChatMessage {
    role: String,     // "user" | "assistant"
    content: String,
}

// ============================================================================
// 消息解析
// ============================================================================

/// 从 raw_messages 中提取用户输入
///
/// 优先查找 `<user_input>` 标签内容，如果没有则返回纯文本并过滤 system-reminder。
fn extract_user_input(raw_messages: &[serde_json::Value]) -> String {
    for msg in raw_messages {
        if msg.get("role").and_then(|r| r.as_str()) != Some("user") {
            continue;
        }

        let content = msg.get("content").and_then(|c| c.as_array());
        if content.is_none() {
            continue;
        }

        let mut text_parts = Vec::new();
        for item in content.unwrap() {
            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                    text_parts.push(text);
                }
            }
        }

        let full_text = text_parts.join("");

        // 查找 <user_input> 标签
        let re = Regex::new(r"(?s)<user_input>\s*(.*?)\s*</user_input>").unwrap();
        if let Some(cap) = re.captures(&full_text) {
            let extracted = cap.get(1).unwrap().as_str().trim().to_string();
            if !extracted.is_empty() {
                return extracted;
            }
        }

        // 没有标签，返回去除 system-reminder 的文本
        let stripped = full_text.trim();
        if !stripped.is_empty() {
            let re_reminder = Regex::new(r"(?s)<system-reminder>.*?</system-reminder>").unwrap();
            let cleaned = re_reminder.replace_all(stripped, "").trim().to_string();
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    String::new()
}

/// 从 raw_messages 中提取 assistant 文本
fn extract_assistant_text(raw_messages: &[serde_json::Value]) -> String {
    let mut texts = Vec::new();
    for msg in raw_messages {
        if msg.get("role").and_then(|r| r.as_str()) != Some("assistant") {
            continue;
        }
        let content = msg.get("content").and_then(|c| c.as_array());
        if content.is_none() {
            continue;
        }
        for item in content.unwrap() {
            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                    if !text.trim().is_empty() {
                        texts.push(text.to_string());
                    }
                }
            }
        }
    }
    texts.join("\n\n")
}

/// 从 history_v2 表获取会话对话内容
fn get_messages(conn: &Connection, session_id: &str) -> Result<Vec<ChatMessage>, String> {
    let mut stmt = conn.prepare(
        "SELECT messages, message_id, created_at FROM history_v2 \
         WHERE session_id = ?1 AND deleted_at = 0 \
         ORDER BY created_at ASC"
    ).map_err(|e| format!("查询 history_v2 失败: {e}"))?;

    // 按 message_id 收集 assistant 文本
    let mut user_inputs: Vec<(i64, String)> = Vec::new();
    let mut assistant_by_msg: HashMap<String, Vec<(i64, String)>> = HashMap::new();

    let rows = stmt.query_map(params![session_id], |row| {
        let messages_str: String = row.get(0)?;
        let message_id: String = row.get(1)?;
        let created_at: i64 = row.get(2)?;
        Ok((messages_str, message_id, created_at))
    }).map_err(|e| format!("执行查询失败: {e}"))?;

    for row in rows {
        let (messages_str, message_id, created_at) = row
            .map_err(|e| format!("读取行失败: {e}"))?;

        let data: serde_json::Value = serde_json::from_str(&messages_str)
            .map_err(|e| format!("解析 messages JSON 失败: {e}"))?;

        let raw = data.get("raw_messages")
            .and_then(|r| r.as_array())
            .map(|a| a.clone())
            .unwrap_or_default();

        let user_input = extract_user_input(&raw);
        let assistant_text = extract_assistant_text(&raw);

        if !user_input.is_empty() {
            user_inputs.push((created_at, user_input));
        }
        if !assistant_text.is_empty() {
            assistant_by_msg
                .entry(message_id)
                .or_default()
                .push((created_at, assistant_text));
        }
    }

    // 合并 assistant 文本块
    let mut assistant_blocks: Vec<(i64, String)> = assistant_by_msg
        .into_iter()
        .map(|(_, mut texts)| {
            texts.sort_by(|a, b| a.0.cmp(&b.0));
            let combined = texts.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join("\n\n");
            (texts[0].0, combined)
        })
        .collect();
    assistant_blocks.sort_by(|a, b| a.0.cmp(&b.0));
    user_inputs.sort_by(|a, b| a.0.cmp(&b.0));

    // 合并成有序对话序列
    let mut messages = Vec::new();
    let mut ui_idx = 0;
    let mut ai_idx = 0;

    while ui_idx < user_inputs.len() || ai_idx < assistant_blocks.len() {
        let take_user = ui_idx < user_inputs.len()
            && (ai_idx >= assistant_blocks.len() || user_inputs[ui_idx].0 <= assistant_blocks[ai_idx].0);

        if take_user {
            messages.push(ChatMessage {
                role: "user".to_string(),
                content: user_inputs[ui_idx].1.clone(),
            });
            ui_idx += 1;
        } else {
            messages.push(ChatMessage {
                role: "assistant".to_string(),
                content: assistant_blocks[ai_idx].1.clone(),
            });
            ai_idx += 1;
        }
    }

    Ok(messages)
}

// ============================================================================
// Markdown 生成
// ============================================================================

/// 生成 Markdown 格式的会话内容
fn generate_markdown(title: &str, workspace: &str, messages: &[ChatMessage]) -> String {
    let mut lines = Vec::new();

    lines.push(format!("# {title}"));
    lines.push(String::new());
    lines.push(format!("> **Workspace:** {workspace}"));
    lines.push(String::new());
    lines.push("---".to_string());

    for msg in messages {
        lines.push(String::new());
        let label = if msg.role == "user" { "User" } else { "Assistant" };
        lines.push(format!("**{label}**"));
        lines.push(String::new());
        lines.push(msg.content.clone());
    }

    lines.push(String::new());
    lines.push("---".to_string());
    lines.push(String::new());

    lines.join("\n")
}

// ============================================================================
// 文件名处理
// ============================================================================

/// 生成安全的文件名
fn safe_filename(title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return "untitled".to_string();
    }
    // 替换 Windows 不允许的字符
    let re = Regex::new(r#"[\\/:*?"<>|]"#).unwrap();
    let safe = re.replace_all(title, "_");
    let safe = safe.trim().to_string();
    if safe.len() > 100 {
        safe[..100].to_string()
    } else {
        safe
    }
}

/// 生成安全的文件夹名
fn safe_folder_name(name: &str) -> String {
    let re = Regex::new(r#"[\\/:*?"<>|]"#).unwrap();
    let safe = re.replace_all(name.trim(), "_");
    let safe = safe.trim_matches(' ').trim_matches('.').to_string();
    if safe.is_empty() {
        "_unknown".to_string()
    } else {
        safe
    }
}

/// 计算文件 content checksum (SHA256)
fn compute_checksum(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("{:x}", hasher.finalize())
}

// ============================================================================
// 导出核心
// ============================================================================

/// 获取项目信息
fn get_project_info(conn: &Connection, session_id: &str) -> (String, String) {
    let mut stmt = match conn.prepare(
        "SELECT p.absolute_path FROM session_project sp \
         JOIN project p ON sp.project_id = p.project_id \
         WHERE sp.session_id = ?1 LIMIT 1"
    ) {
        Ok(s) => s,
        Err(_) => return (String::new(), "_unknown".to_string()),
    };

    match stmt.query_row(params![session_id], |row| {
        let path: String = row.get(0)?;
        Ok(path)
    }) {
        Ok(path) => {
            let p = Path::new(&path);
            let folder = p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "_unknown".to_string());
            (path, folder)
        }
        Err(_) => (String::new(), "_unknown".to_string()),
    }
}

/// 导出单个会话
fn export_session(
    conn: &Connection,
    session_id: &str,
    title: &str,
    base_output_dir: &str,
    index: &mut ExportIndex,
    force: bool,
) -> Result<(String, String), String> {
    // 增量导出检查
    if !force && index.contains(session_id) {
        return Err("SKIPPED".to_string());
    }

    let (workspace, project_folder) = get_project_info(conn, session_id);
    let messages = get_messages(conn, session_id)?;

    if messages.is_empty() {
        return Err("SKIPPED_EMPTY".to_string());
    }

    let md = generate_markdown(title, &workspace, &messages);

    // 确保项目目录存在
    let project_dir = Path::new(base_output_dir).join(safe_folder_name(&project_folder));
    std::fs::create_dir_all(&project_dir)
        .map_err(|e| format!("创建目录失败 {project_dir:?}: {e}"))?;

    // 生成安全的文件名
    let base_name = safe_filename(title);
    let mut file_name = format!("{base_name}.md");
    let mut output_path = project_dir.join(&file_name);

    // 处理文件名冲突
    let mut counter = 1;
    while output_path.exists() {
        file_name = format!("{base_name}_{counter}.md");
        output_path = project_dir.join(&file_name);
        counter += 1;
    }

    // 写入文件
    let mut file = std::fs::File::create(&output_path)
        .map_err(|e| format!("创建文件失败 {output_path:?}: {e}"))?;
    file.write_all(md.as_bytes())
        .map_err(|e| format!("写入文件失败: {e}"))?;

    // 计算 checksum
    let checksum = compute_checksum(&md);

    // 更新索引
    let relative_path = format!("{}/{}", safe_folder_name(&project_folder), file_name);
    index.sessions.insert(session_id.to_string(), SessionRecord {
        session_id: session_id.to_string(),
        title: title.to_string(),
        project_folder: safe_folder_name(&project_folder),
        file_path: relative_path,
        exported_at: chrono_now(),
        checksum,
    });

    Ok((safe_folder_name(&project_folder), file_name))
}

/// 获取当前时间字符串
fn chrono_now() -> String {
    chrono::Local::now().to_rfc3339()
}

/// 执行完整导出
///
/// # 参数
/// - `decrypted_db_path`: 已解密的 SQLite 数据库路径
/// - `output_dir`: 导出输出目录
/// - `force`: 是否强制重新导出（忽略增量索引）
///
/// # 返回
/// 导出统计信息
pub fn export_all(decrypted_db_path: &str, output_dir: &str, force: bool) -> Result<ExportStats, String> {
    let start = Instant::now();

    // 确保输出目录存在
    let out_path = Path::new(output_dir);
    std::fs::create_dir_all(out_path)
        .map_err(|e| format!("创建输出目录失败: {e}"))?;

    // 打开解密后的数据库
    let conn = Connection::open(decrypted_db_path)
        .map_err(|e| format!("打开解密数据库失败: {e}"))?;

    // 读取所有会话
    let mut stmt = conn.prepare(
        "SELECT session_id, session_title FROM chat_session WHERE deleted_at = 0 ORDER BY created_at ASC"
    ).map_err(|e| format!("查询 chat_session 失败: {e}"))?;

    let sessions: Vec<(String, String)> = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let title: String = row.get(1)?;
        Ok((id, title))
    }).map_err(|e| format!("执行查询失败: {e}"))?
    .filter_map(|r| r.ok())
    .collect();

    let total = sessions.len() as u64;

    // 加载增量导出索引
    let mut index = ExportIndex::load(output_dir);

    let mut exported: u64 = 0;
    let mut skipped: u64 = 0;
    let mut project_map: HashMap<String, u64> = HashMap::new();

    for (session_id, title) in &sessions {
        match export_session(&conn, session_id, title, output_dir, &mut index, force) {
            Ok((project_folder, _)) => {
                exported += 1;
                *project_map.entry(project_folder).or_insert(0) += 1;
            }
            Err(msg) => {
                if msg == "SKIPPED" || msg == "SKIPPED_EMPTY" {
                    skipped += 1;
                } else {
                    eprintln!("导出失败 [{session_id}]: {msg}");
                    skipped += 1;
                }
            }
        }
    }

    // 更新索引时间戳
    index.last_export_at = chrono_now();

    // 保存索引
    index.save(output_dir)?;

    let elapsed = start.elapsed();

    let mut projects: Vec<ProjectSummary> = project_map
        .into_iter()
        .map(|(name, count)| ProjectSummary { name, count })
        .collect();
    projects.sort_by(|a, b| b.count.cmp(&a.count));

    Ok(ExportStats {
        total_sessions: total,
        exported,
        skipped,
        project_count: projects.len() as u64,
        elapsed_secs: elapsed.as_secs_f64(),
        output_dir: output_dir.to_string(),
        projects,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_safe_filename() {
        assert_eq!(safe_filename("hello"), "hello");
        assert_eq!(safe_filename(""), "untitled");
        assert_eq!(safe_filename("  "), "untitled");
        assert!(safe_filename("a/b:c").contains('_'));
    }

    #[test]
    fn test_safe_folder_name() {
        assert_eq!(safe_folder_name("my project"), "my project");
        assert_eq!(safe_folder_name(""), "_unknown");
        assert_eq!(safe_folder_name("  "), "_unknown");
    }

    #[test]
    fn test_extract_user_input_no_tag() {
        let raw = serde_json::json!([
            {"role": "user", "content": [{"type": "text", "text": "hello world"}]}
        ]);
        let raw_arr: Vec<serde_json::Value> = serde_json::from_value(raw).unwrap();
        assert_eq!(extract_user_input(&raw_arr), "hello world");
    }

    #[test]
    fn test_extract_user_input_with_tag() {
        let raw = serde_json::json!([
            {"role": "user", "content": [{"type": "text", "text": "<user_input>actual input</user_input> context"}]}
        ]);
        let raw_arr: Vec<serde_json::Value> = serde_json::from_value(raw).unwrap();
        assert_eq!(extract_user_input(&raw_arr), "actual input");
    }

    #[test]
    fn test_extract_assistant_text() {
        let raw = serde_json::json!([
            {"role": "assistant", "content": [{"type": "text", "text": "reply text"}]}
        ]);
        let raw_arr: Vec<serde_json::Value> = serde_json::from_value(raw).unwrap();
        assert_eq!(extract_assistant_text(&raw_arr), "reply text");
    }

    #[test]
    fn test_generate_markdown() {
        let msgs = vec![
            ChatMessage { role: "user".to_string(), content: "hello".to_string() },
            ChatMessage { role: "assistant".to_string(), content: "world".to_string() },
        ];
        let md = generate_markdown("test", "/path", &msgs);
        assert!(md.contains("# test"));
        assert!(md.contains("**Workspace:** /path"));
        assert!(md.contains("**User**"));
        assert!(md.contains("**Assistant**"));
        assert!(md.contains("hello"));
        assert!(md.contains("world"));
    }
}