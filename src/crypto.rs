use std::fs;
use std::path::Path;

use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;
use sha2::Sha256;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

const CIPHER_PREFIX: &str = "TSW2:";

/// 本地对称加密器：管理主密钥文件 `./data/master.key`，
/// 用于所有账密、2FA、Session Cookie 与代理凭据的 AES-256-GCM 加密落盘，
/// 同时提供基于主密钥的出口 IP 脱敏指纹（HMAC-SHA256）。
#[derive(Clone)]
pub struct Vault {
    key: [u8; 32],
}

impl Vault {
    /// 从指定路径加载 32 字节主密钥；若不存在则自动随机生成并持久化。
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        if path.exists() {
            let content = fs::read_to_string(path)
                .map_err(|e| format!("读取主密钥文件失败 ({}): {e}", path.display()))?;
            let bytes = hex::decode(content.trim())
                .map_err(|e| format!("解析主密钥十六进制失败: {e}"))?;
            if bytes.len() != 32 {
                return Err(format!("主密钥长度无效: 期望 32 字节，实际 {}", bytes.len()));
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return Ok(Self { key });
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建数据目录失败 ({}): {e}", parent.display()))?;
        }

        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        fs::write(path, hex::encode(key))
            .map_err(|e| format!("写入主密钥文件失败 ({}): {e}", path.display()))?;
        Ok(Self { key })
    }

    /// 供单元测试使用的内存密钥构造器。
    #[cfg(test)]
    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self { key }
    }

    /// 使用 AES-256-GCM 加密敏感字符串（带随机 96-bit Nonce）。
    pub fn seal(&self, plaintext: &str) -> Result<String, String> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| "AES-GCM 加密失败".to_string())?;

        let mut combined = Vec::with_capacity(12 + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);
        Ok(format!("{CIPHER_PREFIX}{}", BASE64.encode(combined)))
    }

    /// 解密由 `seal` 生成的密文。
    pub fn open(&self, sealed: &str) -> Result<String, String> {
        let encoded = sealed
            .strip_prefix(CIPHER_PREFIX)
            .ok_or_else(|| "密文前缀无效".to_string())?;
        let combined = BASE64
            .decode(encoded)
            .map_err(|_| "密文 Base64 解码失败".to_string())?;
        if combined.len() < 12 + 16 {
            return Err("密文长度不足".to_string());
        }
        let (nonce_bytes, ciphertext) = combined.split_at(12);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| "AES-GCM 解密校验失败（主密钥可能不匹配）".to_string())?;
        String::from_utf8(plaintext).map_err(|_| "解密结果不是合法 UTF-8".to_string())
    }

    /// 生成公网出口 IP 的确定性脱敏指纹（不暴露真实 IP，又可用于并发去重与防漂移核对）。
    pub fn exit_fingerprint(&self, public_ip: &str) -> String {
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC key accepts 32 bytes");
        mac.update(b"tsw2-exit-ip-v1\0");
        mac.update(public_ip.trim().as_bytes());
        let tag = mac.finalize().into_bytes();
        hex::encode(&tag[..8])
    }
}

/// 标准化并验证 Base32 2FA 密钥（兼容空格、横杠、小写及可选 `=` 填充）。
pub fn normalize_totp_secret(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() < 8 {
        return None;
    }
    BASE32_NOPAD.decode(cleaned.as_bytes()).ok()?;
    Some(cleaned)
}

/// 生成标准 RFC 6238 6 位 30 秒周期 TOTP 验证码（SHA-1），兼容任意长度有效 Base32 密钥。
pub fn generate_totp(secret: &str, unix_seconds: u64) -> Result<String, String> {
    let normalized = normalize_totp_secret(secret).ok_or_else(|| "2FA 密钥格式无效".to_string())?;
    let key_bytes = BASE32_NOPAD
        .decode(normalized.as_bytes())
        .map_err(|_| "2FA 密钥 Base32 解码失败".to_string())?;

    let counter = unix_seconds / 30;
    let mut mac =
        <HmacSha1 as Mac>::new_from_slice(&key_bytes).map_err(|_| "TOTP HMAC 初始化失败".to_string())?;
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();

    // RFC 4226 动态截断
    let offset = (hash[19] & 0x0f) as usize;
    let binary = ((u32::from(hash[offset]) & 0x7f) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);

    Ok(format!("{:06}", binary % 1_000_000))
}

/// 对明文密码进行 Argon2id 哈希（用于可选的远程访问密码）。
pub fn hash_remote_password(password: &str) -> Result<String, String> {
    use argon2::{
        Argon2,
        password_hash::{PasswordHasher, SaltString, rand_core::OsRng},
    };
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("密码哈希失败: {e}"))
}

/// 校验远程访问密码。
pub fn verify_remote_password(password: &str, hash: &str) -> bool {
    use argon2::{
        Argon2,
        password_hash::{PasswordHash, PasswordVerifier},
    };
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

const BACKUP_MAGIC: &[u8; 8] = b"TSWBAK01";

/// 使用用户口令（Argon2id 派生 32 字节密钥 + AES-256-GCM 随机 Nonce）加密二进制备份归档。
pub fn seal_with_passphrase(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let trimmed = passphrase.trim();
    if trimmed.len() < 4 {
        return Err("备份加密口令至少需要 4 位字符".to_string());
    }
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(trimmed.as_bytes(), &salt, &mut key)
        .map_err(|e| format!("派生备份密钥失败: {e}"))?;

    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| "加密备份包失败".to_string())?;

    let mut out = Vec::with_capacity(8 + 16 + 12 + ciphertext.len());
    out.extend_from_slice(BACKUP_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// 使用用户口令解密 `.tswbak` 加密备份包。
pub fn open_with_passphrase(passphrase: &str, blob: &[u8]) -> Result<Vec<u8>, String> {
    let trimmed = passphrase.trim();
    if trimmed.is_empty() {
        return Err("请输入备份解密口令".to_string());
    }
    if blob.len() < 8 + 16 + 12 + 16 || &blob[..8] != BACKUP_MAGIC {
        return Err("不是有效的哆啦A梦加密备份文件 (.tswbak)".to_string());
    }
    let salt = &blob[8..24];
    let nonce_bytes = &blob[24..36];
    let ciphertext = &blob[36..];

    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(trimmed.as_bytes(), salt, &mut key)
        .map_err(|e| format!("派生解密密钥失败: {e}"))?;

    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| "备份解密失败：口令错误或备份文件已损坏".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open_roundtrip() {
        let vault = Vault::from_bytes([7u8; 32]);
        let sealed = vault.seal("super-secret-password").unwrap();
        assert!(sealed.starts_with(CIPHER_PREFIX));
        assert_ne!(sealed, "super-secret-password");
        assert_eq!(vault.open(&sealed).unwrap(), "super-secret-password");
    }

    #[test]
    fn totp_matches_rfc6238_vector() {
        // RFC 6238 test secret "12345678901234567890" -> Base32: GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        // At t = 59s, RFC 6238 SHA1 8-digit is 94287082 -> 6-digit mod 1e6 is 287082
        let code = generate_totp(secret, 59).unwrap();
        assert_eq!(code, "287082");
    }

    #[test]
    fn exit_fingerprint_is_deterministic_and_redacted() {
        let vault = Vault::from_bytes([42u8; 32]);
        let fp1 = vault.exit_fingerprint("203.0.113.10");
        let fp2 = vault.exit_fingerprint("203.0.113.10");
        let fp3 = vault.exit_fingerprint("203.0.113.11");
        assert_eq!(fp1, fp2);
        assert_ne!(fp1, fp3);
        assert_eq!(fp1.len(), 16);
        assert!(!fp1.contains("203"));
    }

    #[test]
    fn passphrase_backup_seal_and_open_roundtrip() {
        let payload = b"{\"db\":\"hello\",\"key\":\"world\"}";
        let blob = seal_with_passphrase("my-backup-pass", payload).unwrap();
        assert!(blob.starts_with(BACKUP_MAGIC));
        assert_eq!(open_with_passphrase("my-backup-pass", &blob).unwrap(), payload);
        assert!(open_with_passphrase("wrong-pass", &blob).is_err());
    }
}
