use serde::Serialize;
use sha2::Sha512;
use hmac::Hmac;
use hmac::Mac as HmacMac;
use pbkdf2::pbkdf2_hmac;

type HmacSha512 = Hmac<Sha512>;

const PAGE_SIZE: usize = 4096;
const KEY_SIZE: usize = 32;
const SALT_SIZE: usize = 16;
const HMAC_SIZE: usize = 64;
const RESERVE_SIZE: usize = 80;
const IV_SIZE: usize = 16;

/// 密钥扫描结果
#[derive(Debug, Clone, Serialize)]
pub struct KeyResult {
    pub enc_key: String,
    pub found: bool,
    pub source: String,
    pub candidates_count: u32,
}

/// 扫描进度
#[derive(Debug, Clone, Serialize)]
pub struct ScanProgress {
    pub percent: f64,
    pub scanned_mb: u64,
    pub total_mb: u64,
    pub candidates: u32,
}

/// 数据库文件信息（从加密数据库读取）
#[derive(Debug, Clone)]
pub struct DatabaseFileInfo {
    pub path: String,
    pub page1: Vec<u8>,
    pub salt: Vec<u8>,
    pub salt_hex: String,
}

impl DatabaseFileInfo {
    /// 从加密数据库文件加载第一页信息
    pub fn load(path: &str) -> Option<Self> {
        use std::io::Read;

        let p = std::path::Path::new(path);
        if !p.exists() {
            return None;
        }

        let mut file = std::fs::File::open(p).ok()?;
        let mut page1 = vec![0u8; PAGE_SIZE];
        if file.read_exact(&mut page1).is_err() {
            return None;
        }

        let salt = page1[..SALT_SIZE].to_vec();
        let salt_hex = hex::encode(&salt);

        Some(DatabaseFileInfo {
            path: path.to_string(),
            page1,
            salt,
            salt_hex,
        })
    }
}

/// 验证加密密钥是否匹配数据库
///
/// 使用 HMAC-SHA512 验证：
/// 1. 从 salt 推导 mac_salt (xor 0x3A)
/// 2. PBKDF2-HMAC-SHA512 派生 mac_key
/// 3. HMAC-SHA512 验证 page1 的 HMAC
pub fn verify_enc_key(enc_key: &[u8], db_info: &DatabaseFileInfo) -> bool {
    if enc_key.len() != KEY_SIZE {
        return false;
    }

    let salt = &db_info.salt;

    // mac_salt = salt XOR 0x3A
    let mac_salt: Vec<u8> = salt.iter().map(|b| b ^ 0x3A).collect();

    // PBKDF2-HMAC-SHA512 derive mac_key
    let mut mac_key = [0u8; KEY_SIZE];
    pbkdf2_hmac::<Sha512>(enc_key, &mac_salt, 2, &mut mac_key);

    // HMAC data: from salt end to reserved area start + IV
    let hmac_data_start = SALT_SIZE;
    let hmac_data_end = PAGE_SIZE - RESERVE_SIZE + IV_SIZE;
    let hmac_data = &db_info.page1[hmac_data_start..hmac_data_end];

    // Stored HMAC: last 64 bytes of page 1
    let stored_hmac = &db_info.page1[PAGE_SIZE - HMAC_SIZE..];

    // Compute HMAC
    let mut mac = HmacSha512::new_from_slice(&mac_key).expect("HMAC key init failed");
    mac.update(hmac_data);
    mac.update(&1u32.to_le_bytes()); // page number = 1
    let computed_hmac = mac.finalize().into_bytes();

    computed_hmac.as_slice() == stored_hmac
}

// ============================================================================
// Windows 实现：进程枚举 + 内存扫描
// 参考 https://github.com/yongqyu/trae-db-decrypt
// ============================================================================

/// 调试日志宏（发布版关闭，避免记录敏感信息）
#[cfg(debug_assertions)]
macro_rules! debug_to_file {
    ($($arg:tt)*) => {{
        let msg = format!($($arg)*);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("trae-exporter-debug.log"))
        {
            use std::io::Write;
            let _ = writeln!(f, "{}", msg);
        }
    }};
}

#[cfg(not(debug_assertions))]
macro_rules! debug_to_file {
    ($($arg:tt)*) => {{ let _ = ($($arg)*); }};
}

pub(crate) use debug_to_file;

#[cfg(target_os = "windows")]
pub mod win32 {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::process::Command;

    /// 目标进程名称列表
    const TARGET_PROCESSES: &[&str] = &["Trae CN.exe", "Trae.exe"];

    /// 可读内存保护常量
    fn is_readable_protect(p: ::windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS) -> bool {
        use ::windows::Win32::System::Memory::*;
        p == PAGE_READONLY
            || p == PAGE_READWRITE
            || p == PAGE_WRITECOPY
            || p == PAGE_EXECUTE_READ
            || p == PAGE_EXECUTE_READWRITE
            || p == PAGE_EXECUTE_WRITECOPY
    }

    /// 使用 tasklist 命令查找加载了 ai_agent.dll 的 Trae 进程
    /// 参考 Python 版本的实现，更可靠
    fn find_target_pid() -> Option<u32> {
        // 1. 获取所有 Trae CN 进程
        let output = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq Trae CN.exe", "/FO", "CSV", "/NH"])
            .output()
            .ok()?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        debug_to_file!("[DEBUG] tasklist output:\n{}", &stdout);

        let mut pids: Vec<(u32, usize)> = Vec::new();

        for line in stdout.lines() {
            let parts: Vec<&str> = line.trim().split(',').collect();
            if parts.len() >= 5 {
                if let Ok(pid) = parts[1].trim_matches('"').parse::<u32>() {
                    // 正确解析内存值：如 "798,188 K" -> 798188
                    let mem_raw = parts[4].trim_matches('"').to_string();
                    let mem_cleaned: String = mem_raw.chars().filter(|c| c.is_ascii_digit()).collect();
                    let mem_kb: usize = mem_cleaned.parse().unwrap_or(0);
                    pids.push((pid, mem_kb));
                    debug_to_file!("[DEBUG] Found Trae CN process: PID={}, Memory={}KB", pid, mem_kb);
                }
            }
        }

        if pids.is_empty() {
            debug_to_file!("[DEBUG] No Trae CN.exe processes found via tasklist");
            return None;
        }

        // 2. 按内存大小排序，选择内存最大的进程优先检查
        pids.sort_by(|a, b| b.1.cmp(&a.1));

        // 3. 检查每个进程的模块列表
        for (pid, mem) in &pids {
            debug_to_file!("[DEBUG] Checking modules for PID={}", pid);

            // 使用 tasklist /M 检查进程加载的模块
            let mod_output = Command::new("tasklist")
                .args(["/FI", &format!("PID eq {}", pid), "/M", "/FO", "CSV", "/NH"])
                .output();

            if let Ok(output) = mod_output {
                let mod_stdout = String::from_utf8_lossy(&output.stdout);
                debug_to_file!("[DEBUG] tasklist /M output for PID {}:\n{}", pid, &mod_stdout);

                if mod_stdout.to_lowercase().contains("ai_agent") {
                    debug_to_file!("[DEBUG] Found ai_agent.dll in PID {} ({}KB)", pid, mem);
                    return Some(*pid);
                }
            }
        }

        debug_to_file!("[DEBUG] No process found with ai_agent.dll module");
        None
    }

    /// 检查进程是否加载了 ai_agent.dll（ToolHelp API 备选方案）
    fn has_ai_agent_module(pid: u32) -> bool {
        use ::windows::Win32::System::Diagnostics::ToolHelp::*;

        let snapshot =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
        if let Ok(snapshot) = snapshot {
            let mut me = MODULEENTRY32W::default();
            me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;

            if unsafe { Module32FirstW(snapshot, &mut me) }.is_ok() {
                loop {
                    let module_name = OsString::from_wide(&me.szModule)
                        .to_string_lossy()
                        .to_string()
                        .to_lowercase();

                    if module_name.contains("ai_agent") {
                        let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(snapshot) };
                        return true;
                    }

                    if unsafe { Module32NextW(snapshot, &mut me) }.is_err() {
                        break;
                    }
                }
            }
            let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(snapshot) };
        }
        false
    }

    /// 获取进程内存使用量
    fn get_process_memory(pid: u32) -> usize {
        use ::windows::Win32::System::ProcessStatus::*;

        let process = unsafe {
            ::windows::Win32::System::Threading::OpenProcess(
                ::windows::Win32::System::Threading::PROCESS_QUERY_INFORMATION
                    | ::windows::Win32::System::Threading::PROCESS_VM_READ,
                false,
                pid,
            )
        };
        if let Ok(process) = process {
            let mut mem_counters = PROCESS_MEMORY_COUNTERS::default();
            if unsafe {
                GetProcessMemoryInfo(
                    process,
                    &mut mem_counters,
                    std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            }
            .is_ok()
            {
                let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(process) };
                return mem_counters.WorkingSetSize as usize;
            }
            let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(process) };
        }
        0
    }

    /// 打开进程进行内存读取
    fn open_process(pid: u32) -> Option<::windows::Win32::Foundation::HANDLE> {
        unsafe {
            ::windows::Win32::System::Threading::OpenProcess(
                ::windows::Win32::System::Threading::PROCESS_QUERY_INFORMATION
                    | ::windows::Win32::System::Threading::PROCESS_VM_READ,
                false,
                pid,
            )
        }
        .ok()
    }

    /// 枚举进程内存区域
    fn enum_regions(
        handle: ::windows::Win32::Foundation::HANDLE,
    ) -> Vec<(usize, usize)> {
        let mut regions = Vec::new();
        let mut addr: usize = 0;

        loop {
            let mut mbi = ::windows::Win32::System::Memory::MEMORY_BASIC_INFORMATION::default();
            let result = unsafe {
                ::windows::Win32::System::Memory::VirtualQueryEx(
                    handle,
                    Some(addr as *const _),
                    &mut mbi,
                    std::mem::size_of::<::windows::Win32::System::Memory::MEMORY_BASIC_INFORMATION>(),
                )
            };

            if result == 0 {
                break;
            }

            let is_committed = mbi.State == ::windows::Win32::System::Memory::MEM_COMMIT;
            let is_readable = is_readable_protect(mbi.Protect);
            let is_reasonable_size = mbi.RegionSize > 0 && mbi.RegionSize < 500 * 1024 * 1024;

            if is_committed && is_readable && is_reasonable_size {
                regions.push((mbi.BaseAddress as usize, mbi.RegionSize));
            }

            let next_addr = mbi.BaseAddress as usize + mbi.RegionSize;
            if next_addr <= addr || next_addr >= usize::MAX {
                break;
            }
            addr = next_addr;
        }

        regions
    }

    /// 读取进程内存
    fn read_mem(
        handle: ::windows::Win32::Foundation::HANDLE,
        addr: usize,
        size: usize,
    ) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; size];
        let mut bytes_read: usize = 0;

        let result = unsafe {
            ::windows::Win32::System::Diagnostics::Debug::ReadProcessMemory(
                handle,
                addr as *const _,
                buf.as_mut_ptr() as *mut _,
                size,
                Some(&mut bytes_read),
            )
        };

        if result.is_ok() {
            buf.truncate(bytes_read);
            Some(buf)
        } else {
            None
        }
    }

    /// 在原始字节中搜索 hex 字符串（类 x'...' 或 '...' 模式）
    fn find_hex_in_bytes(data: &[u8]) -> Vec<(usize, String)> {
        let mut results = Vec::new();
        let len = data.len();

        // Pattern 1: x'<hex>' 模式
        let mut i = 0;
        while i + 1 < len {
            if (data[i] == b'x' || data[i] == b'X') && i + 1 < len && data[i + 1] == b'\'' {
                let start = i + 2;
                let mut j = start;
                while j < len && data[j] != b'\'' {
                    j += 1;
                }
                if j > start && j < len {
                    let hex_bytes = &data[start..j];
                    let hex_len = hex_bytes.len();
                    if hex_len >= 64 && hex_len <= 192 && hex_bytes.iter().all(|b| b.is_ascii_hexdigit()) {
                        if let Ok(s) = std::str::from_utf8(hex_bytes) {
                            results.push((i, s.to_string()));
                        }
                    }
                }
                i = j + 1;
            } else {
                i += 1;
            }
        }

        // Pattern 2: '<64 hex>' 引号包裹模式
        i = 0;
        while i < len {
            if data[i] == b'\'' {
                let start = i + 1;
                let mut j = start;
                while j < len && data[j] != b'\'' {
                    j += 1;
                }
                if j > start && j < len {
                    let hex_bytes = &data[start..j];
                    let hex_len = hex_bytes.len();
                    if hex_len == 64 && hex_bytes.iter().all(|b| b.is_ascii_hexdigit()) {
                        if let Ok(s) = std::str::from_utf8(hex_bytes) {
                            results.push((i, s.to_string()));
                        }
                    }
                }
                i = j + 1;
            } else {
                i += 1;
            }
        }

        // Pattern 3: 裸 64+ 连续 hex 字符（无引号包裹）
        i = 0;
        while i < len {
            if data[i].is_ascii_hexdigit() {
                let start = i;
                let mut j = i;
                while j < len && data[j].is_ascii_hexdigit() {
                    j += 1;
                }
                let hex_len = j - start;
                if hex_len >= 64 {
                    // 检查前面是不是 ' 或者 x'，避免重复匹配
                    let preceded_by_quote = start > 0 && data[start - 1] == b'\'';
                    let preceded_by_x = start >= 2 && data[start - 2..start] == [b'x', b'\''];
                    if !preceded_by_quote && !preceded_by_x {
                        if let Ok(s) = std::str::from_utf8(&data[start..j]) {
                            let trimmed = &s[..64.min(s.len())];
                            results.push((i, trimmed.to_string()));
                        }
                    }
                }
                i = j;
            } else {
                i += 1;
            }
        }

        results
    }

    /// 扫描进程内存寻找密钥
    #[allow(unused_assignments)]
    fn scan_memory(
        handle: ::windows::Win32::Foundation::HANDLE,
        regions: &[(usize, usize)],
        db_info: &DatabaseFileInfo,
    ) -> (Vec<KeyResult>, u32) {
        use std::time::Instant;

        let salt_hex = &db_info.salt_hex;
        let total_bytes: usize = regions.iter().map(|(_, s)| s).sum();
        let mut scanned: usize = 0;
        let mut found_keys: Vec<KeyResult> = Vec::new();
        let mut candidate_count: u32 = 0;
        let mut regions_read = 0u32;
        let regions_skipped_utf8 = 0u32;
        let mut regions_skipped_read = 0u32;
        let total_regions = regions.len();

        debug_to_file!(
            "[DEBUG] scan_memory: {} regions, {} total bytes ({} MB), salt_hex={}",
            total_regions,
            total_bytes,
            total_bytes / 1024 / 1024,
            salt_hex
        );

        let scan_start = Instant::now();

        for (idx, (base, size)) in regions.iter().enumerate() {
            let region_start = Instant::now();
            let data = match read_mem(handle, *base, *size) {
                Some(d) => d,
                None => {
                    scanned += size;
                    regions_skipped_read += 1;
                    debug_to_file!(
                        "[DEBUG] region[{}/{}] 0x{:016X} size={}MB → ReadProcessMemory FAILED",
                        idx + 1,
                        total_regions,
                        base,
                        size / 1024 / 1024
                    );
                    continue;
                }
            };

            regions_read += 1;
            let actual_size = data.len();
            let elapsed_ms = region_start.elapsed().as_millis();

            if (idx + 1) % 100 == 0 || idx == 0 || idx == total_regions - 1 || actual_size > 0 {
                debug_to_file!(
                    "[DEBUG] region[{}/{}] 0x{:016X} sz={}MB read={}MB [{:?}]",
                    idx + 1,
                    total_regions,
                    base,
                    size / 1024 / 1024,
                    actual_size / 1024 / 1024,
                    elapsed_ms
                );
            }

            // 在原始字节中搜索 hex 模式
            let hex_matches = find_hex_in_bytes(&data);

            if !hex_matches.is_empty() {
                debug_to_file!(
                    "[DEBUG]   → found {} hex patterns in this region",
                    hex_matches.len()
                );
            }

            for (offset, hex_str) in &hex_matches {
                check_and_verify_hex(
                    hex_str,
                    *base + offset,
                    salt_hex,
                    db_info,
                    &mut found_keys,
                    &mut candidate_count,
                );
            }

            scanned += size;

            // 每扫 5% 报一次进度
            if total_bytes > 0 {
                let pct = (scanned as f64 / total_bytes as f64) * 100.0;
                if (pct * 10.0) as u32 % 5 == 0 && scanned > 0 {
                    let elapsed = scan_start.elapsed();
                    debug_to_file!(
                        "[DEBUG] [{:.0}%] scanned {:.1}MB/{} regions, {} candidates, elapsed={:?}",
                        pct,
                        scanned as f64 / 1024.0 / 1024.0,
                        idx + 1,
                        candidate_count,
                        elapsed
                    );
                }
            }
        }

        let total_elapsed = scan_start.elapsed();
        debug_to_file!(
            "[DEBUG] scan_memory DONE: {:.1}s, {} regions read, {} skip(read), {} skip(utf8), {} candidates, {} found",
            total_elapsed.as_secs_f64(),
            regions_read,
            regions_skipped_read,
            regions_skipped_utf8,
            candidate_count,
            found_keys.len()
        );

        (found_keys, candidate_count)
    }

    /// 检查 hex 字符串并验证密钥
    fn check_and_verify_hex(
        hex_str: &str,
        addr: usize,
        salt_hex: &str,
        db_info: &DatabaseFileInfo,
        found_keys: &mut Vec<KeyResult>,
        candidate_count: &mut u32,
    ) {
        let enc_key_hex: &str;
        let matched_salt: &str;

        if hex_str.len() == 96 {
            enc_key_hex = &hex_str[..64];
            matched_salt = &hex_str[64..];
        } else if hex_str.len() == 64 {
            enc_key_hex = hex_str;
            matched_salt = salt_hex;
        } else if hex_str.len() > 96 && hex_str.len() % 2 == 0 {
            enc_key_hex = &hex_str[..64];
            matched_salt = &hex_str[hex_str.len() - 32..];
        } else {
            return;
        }

        if matched_salt != salt_hex {
            if *candidate_count < 10 {
                debug_to_file!(
                    "[DEBUG]   salt mismatch: addr=0x{:016X}, got={}, expected={}",
                    addr, matched_salt, salt_hex
                );
            }
            return;
        }

        if let Ok(key_bytes) = hex::decode(enc_key_hex) {
            *candidate_count += 1;
            debug_to_file!(
                "[DEBUG]   candidate #{}: key={}, addr=0x{:016X}",
                *candidate_count,
                enc_key_hex,
                addr
            );
            if verify_enc_key(&key_bytes, db_info) {
                debug_to_file!("[DEBUG]   *** KEY VERIFIED! ***");
                found_keys.push(KeyResult {
                    enc_key: enc_key_hex.to_string(),
                    found: true,
                    source: format!("memory:0x{addr:016X}"),
                    candidates_count: *candidate_count,
                });
            } else {
                debug_to_file!("[DEBUG]   → HMAC verify FAILED, key={}", enc_key_hex);
            }
        }
    }

    /// 执行完整的密钥提取流程
    pub fn extract_key(db_path: &str) -> Result<KeyResult, String> {
        debug_to_file!("[DEBUG] extract_key: db_path={}", db_path);

        // 1. 加载数据库信息
        let db_info =
            DatabaseFileInfo::load(db_path).ok_or_else(|| "无法读取数据库文件".to_string())?;
        debug_to_file!(
            "[DEBUG] Database loaded: salt_hex={}, size={}MB",
            &db_info.salt_hex,
            std::fs::metadata(db_path).map(|m| m.len() / 1024 / 1024).unwrap_or(0)
        );

        // 2. 查找目标进程
        let pid = find_target_pid()
            .ok_or_else(|| {
                let candidates = TARGET_PROCESSES.join(", ");
                format!(
                    "未找到加载了 ai_agent.dll 的 Trae 进程。\n\
                     查找的进程名: {}\n\
                     请确保:\n\
                     1. Trae 已启动\n\
                     2. 打开了 AI 对话功能\n\
                     3. 以管理员权限运行本程序",
                    candidates
                )
            })?;
        debug_to_file!("[DEBUG] Selected PID={} for memory scan", pid);

        // 3. 打开进程
        let handle =
            open_process(pid).ok_or_else(|| {
                format!(
                    "无法打开进程 PID={pid}。\n\
                     这通常是因为权限不足。\n\
                     请尝试:\n\
                     1. 以管理员权限运行 Trae History Exporter\n\
                     2. 或手动提供数据库密钥"
                )
            })?;
        debug_to_file!("[DEBUG] Process opened successfully, handle valid=true");

        // 4. 枚举内存区域
        let regions = enum_regions(handle);
        if regions.is_empty() {
            let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(handle) };
            return Err("未找到可读内存区域".to_string());
        }

        let total_mb: usize = regions.iter().map(|(_, s)| s).sum::<usize>() / 1024 / 1024;
        debug_to_file!(
            "[DEBUG] Memory regions: {} regions, {} MB total",
            regions.len(),
            total_mb
        );

        // 5. 扫描内存
        debug_to_file!("[DEBUG] Starting memory scan...");
        let (found_keys, candidate_count) = scan_memory(handle, &regions, &db_info);

        let _ = unsafe { ::windows::Win32::Foundation::CloseHandle(handle) };

        debug_to_file!(
            "[DEBUG] Scan complete: {} keys found, {} candidates",
            found_keys.len(),
            candidate_count
        );

        if let Some(key) = found_keys.into_iter().next() {
            debug_to_file!("[DEBUG] Returning verified key: {}", &key.enc_key);
            Ok(key)
        } else {
            Err(format!(
                "内存扫描未找到有效的解密密钥。\n\
                 扫描了 {} 个候选密钥。\n\
                 请确保:\n\
                 1. Trae 正在运行且已登录\n\
                 2. 打开了 AI 对话功能\n\
                 3. 在 Trae 中发起过至少一次 AI 对话\n\
                 4. 以管理员权限运行本程序",
                candidate_count
            ))
        }
    }
}

/// 非 Windows 平台占位实现
#[cfg(not(target_os = "windows"))]
pub mod win32 {
    use super::*;

    pub fn extract_key(db_path: &str) -> Result<KeyResult, String> {
        Err(format!(
            "当前平台不支持进程内存扫描。数据库路径: {db_path}。\
             \n请在 Windows 上运行此程序，或以其他方式提供密钥。"
        ))
    }
}

/// 统一的密钥提取入口
///
/// 自动选择当前平台的实现并执行完整的密钥提取流程。
/// 返回找到的密钥或错误信息。
pub fn extract_key(db_path: &str) -> Result<KeyResult, String> {
    win32::extract_key(db_path)
}