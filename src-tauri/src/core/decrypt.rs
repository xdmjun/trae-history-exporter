use serde::Serialize;
use sha2::Sha512;
use hmac::Hmac;
use hmac::Mac as HmacMac;
use pbkdf2::pbkdf2_hmac;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Instant;

type HmacSha512 = Hmac<Sha512>;

const PAGE_SIZE: usize = 4096;
const KEY_SIZE: usize = 32;
const SALT_SIZE: usize = 16;
const HMAC_SIZE: usize = 64;
const RESERVE_SIZE: usize = 80;
const IV_SIZE: usize = 16;

const SQLITE_HEADER: &[u8] = b"SQLite format 3\x00";

/// 解密统计
#[derive(Debug, Clone, Serialize)]
pub struct DecryptStats {
    pub total_pages: u64,
    pub decrypted_bytes: u64,
    pub elapsed_secs: f64,
    pub output_path: String,
}

/// 验证页面 HMAC
///
/// SQLCipher 4: 每个页面都有 HMAC 保护。
/// HMAC key 由 encryption_key + salt 派生。
/// 第一页的 HMAC 数据从 SALT_SIZE 开始（跳过前 16 字节 salt）。
pub fn verify_page_hmac(enc_key: &[u8], salt: &[u8], page_data: &[u8], pgno: u32) -> bool {
    if page_data.len() < PAGE_SIZE {
        return false;
    }

    // mac_salt = salt XOR 0x3A
    let mac_salt: Vec<u8> = salt.iter().map(|b| b ^ 0x3A).collect();

    // PBKDF2-HMAC-SHA512 derive mac_key
    let mut mac_key = [0u8; KEY_SIZE];
    pbkdf2_hmac::<Sha512>(enc_key, &mac_salt, 2, &mut mac_key);

    // 第一页的 HMAC 数据跳过前 16 字节 salt（见 Python 版参考实现）
    let data_start = if pgno == 1 { SALT_SIZE } else { 0 };
    let hmac_data_end = PAGE_SIZE - RESERVE_SIZE + IV_SIZE;
    let hmac_data = &page_data[data_start..hmac_data_end];
    let stored_hmac = &page_data[PAGE_SIZE - HMAC_SIZE..];

    let mut mac = HmacSha512::new_from_slice(&mac_key).expect("HMAC key init");
    mac.update(hmac_data);
    mac.update(&pgno.to_le_bytes());
    let computed = mac.finalize().into_bytes();

    computed.as_slice() == stored_hmac
}

/// 解密单个页面
///
/// 对于第 1 页，前 16 字节是 salt，解密后需要补 SQLite header。
/// 对于其他页，直接解密前 PAGE_SIZE - RESERVE_SIZE 字节。
pub fn decrypt_page(enc_key: &[u8], page_data: &[u8], pgno: u32) -> Option<Vec<u8>> {
    if page_data.len() < PAGE_SIZE {
        return None;
    }

    // IV 位置：PAGE_SIZE - RESERVE_SIZE 开始的前 16 字节
    let iv_start = PAGE_SIZE - RESERVE_SIZE;
    let iv = &page_data[iv_start..iv_start + IV_SIZE];

    let encrypted: &[u8] = if pgno == 1 {
        // 第一页：跳过 16 字节 salt，加密数据到 reserved 开始
        &page_data[SALT_SIZE..iv_start]
    } else {
        &page_data[..iv_start]
    };

    // AES-256-CBC 解密
    use aes::Aes256;
    use cbc::Decryptor;
    use cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding};

    let cipher = Decryptor::<Aes256>::new_from_slices(enc_key, iv).ok()?;

    let mut buf = encrypted.to_vec();
    let decrypted = cipher.decrypt_padded_mut::<NoPadding>(&mut buf).ok()?;

    let result = if pgno == 1 {
        // 第一页：补 SQLite header + 80 字节保留区
        let mut out = Vec::with_capacity(PAGE_SIZE);
        out.extend_from_slice(SQLITE_HEADER);
        out.extend_from_slice(decrypted);
        out.resize(PAGE_SIZE, 0);
        out
    } else {
        // 其他页：补 80 字节保留区
        let mut out = Vec::with_capacity(PAGE_SIZE);
        out.extend_from_slice(decrypted);
        out.resize(PAGE_SIZE, 0);
        out
    };

    Some(result)
}

/// 解密完整数据库
///
/// 流程：
/// 1. 读取加密文件所有页面
/// 2. 逐页解密
/// 3. 写入解密后的文件
/// 4. 返回统计信息
pub fn decrypt_database(enc_key_hex: &str, encrypted_path: &str, output_path: &str) -> Result<DecryptStats, String> {
    let enc_key = hex::decode(enc_key_hex).map_err(|e| format!("密钥 hex 解码失败: {e}"))?;
    if enc_key.len() != KEY_SIZE {
        return Err(format!("密钥长度错误: 期望 {KEY_SIZE} 字节，实际 {}", enc_key.len()));
    }

    let src = Path::new(encrypted_path);
    if !src.exists() {
        return Err(format!("加密数据库不存在: {encrypted_path}"));
    }

    let file_size = std::fs::metadata(src)
        .map_err(|e| format!("读取文件信息失败: {e}"))?
        .len();

    if file_size < PAGE_SIZE as u64 {
        return Err("文件太小，不是有效的 SQLCipher 数据库".to_string());
    }

    let total_pages = file_size / PAGE_SIZE as u64;
    let remainder = file_size as usize % PAGE_SIZE;
    let has_partial = remainder > 0;

    let start = Instant::now();

    let mut src_file = std::fs::File::open(src)
        .map_err(|e| format!("打开加密数据库失败: {e}"))?;

    let mut dst_file = std::fs::File::create(output_path)
        .map_err(|e| format!("创建输出文件失败: {e}"))?;

    // 读取第一页获取 salt
    let mut page1_buf = vec![0u8; PAGE_SIZE];
    src_file.read_exact(&mut page1_buf)
        .map_err(|e| format!("读取第一页失败: {e}"))?;

    let salt = &page1_buf[..SALT_SIZE];

    // 验证第一页 HMAC
    if !verify_page_hmac(&enc_key, salt, &page1_buf, 1) {
        return Err("第一页 HMAC 验证失败，密钥可能不正确".to_string());
    }

    // 解密第一页并写入
    let decrypted_p1 = decrypt_page(&enc_key, &page1_buf, 1)
        .ok_or("第一页解密失败")?;
    dst_file.write_all(&decrypted_p1)
        .map_err(|e| format!("写入第一页失败: {e}"))?;

    let mut decrypted_bytes = PAGE_SIZE as u64;

    // 逐页解密剩余部分
    for pgno in 2..=total_pages {
        let mut page_buf = vec![0u8; PAGE_SIZE];
        src_file.read_exact(&mut page_buf)
            .map_err(|e| format!("读取第 {pgno} 页失败: {e}"))?;

        let decrypted = decrypt_page(&enc_key, &page_buf, pgno as u32)
            .ok_or_else(|| format!("第 {pgno} 页解密失败"))?;

        dst_file.write_all(&decrypted)
            .map_err(|e| format!("写入第 {pgno} 页失败: {e}"))?;

        decrypted_bytes += PAGE_SIZE as u64;
    }

    // 处理最后一页（可能不足 PAGE_SIZE）
    if has_partial {
        let mut remaining = vec![0u8; remainder];
        src_file.read_exact(&mut remaining)
            .map_err(|e| format!("读取尾部数据失败: {e}"))?;
        // 直接写入尾部明文数据（未加密的尾部）
        dst_file.write_all(&remaining)
            .map_err(|e| format!("写入尾部数据失败: {e}"))?;
        decrypted_bytes += remaining.len() as u64;
    }

    let elapsed = start.elapsed();

    Ok(DecryptStats {
        total_pages,
        decrypted_bytes,
        elapsed_secs: elapsed.as_secs_f64(),
        output_path: output_path.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decrypt_page_invalid_size() {
        let small = vec![0u8; 100];
        assert_eq!(decrypt_page(&[0u8; 32], &small, 1), None);
    }

    #[test]
    fn test_verify_page_hmac_invalid_key() {
        let page = vec![0u8; PAGE_SIZE];
        assert!(!verify_page_hmac(&[0u8; 32], &[0u8; 16], &page, 1));
    }
}