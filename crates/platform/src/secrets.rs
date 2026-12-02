//! 密钥存取:Windows 凭据管理器("通用凭据")。
//!
//! 接口密钥不写进明文配置文件(功能文档 2.6)。每一项存成一条凭据,
//! 名字形如 `QingYuDict/translator/azure/key`,在"控制面板 → 凭据管理器 → Windows 凭据"里能看到、能删除。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
use windows::Win32::Security::Credentials::{
    CRED_ENUMERATE_FLAGS, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW,
    CredEnumerateW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

const PREFIX: &str = "QingYuDict/";

/// 测试模式用的进程内存储(架构文档 7.5.2)。设置后 get/set/delete 只读写它,不碰凭据管理器。
static MEMORY: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// 改用进程内的表保存密钥,本进程之后不再读写凭据管理器。不能撤销。
pub fn use_memory_store() {
    let _ = MEMORY.set(Mutex::new(HashMap::new()));
}

/// 是否在用进程内的表
pub fn is_memory_store() -> bool {
    MEMORY.get().is_some()
}

fn memory() -> Option<std::sync::MutexGuard<'static, HashMap<String, String>>> {
    MEMORY.get().map(|m| m.lock().unwrap_or_else(|e| e.into_inner()))
}

fn target(name: &str) -> Vec<u16> {
    format!("{PREFIX}{name}").encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读取一项。不存在时返回 `Ok(None)`。
pub fn get(name: &str) -> Result<Option<String>, String> {
    if let Some(m) = memory() {
        return Ok(m.get(name).cloned());
    }
    let t = target(name);
    let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: 目标名以 0 结尾;成功时系统分配 `cred`,读完后用 CredFree 释放。
    // 内容按写入时的 UTF-8 字节读回,长度取自凭据本身。
    unsafe {
        match CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut cred) {
            Ok(()) => {
                let c = &*cred;
                let bytes = if c.CredentialBlob.is_null() {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                };
                let value = String::from_utf8_lossy(bytes).into_owned();
                CredFree(cred as *const core::ffi::c_void);
                Ok(Some(value))
            }
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
            Err(e) => Err(format!("读取凭据失败: {e}")),
        }
    }
}

/// 写入一项;`value` 为空时删除它。
pub fn set(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return delete(name);
    }
    if let Some(mut m) = memory() {
        m.insert(name.to_string(), value.to_string());
        return Ok(());
    }
    let mut t = target(name);
    let mut user: Vec<u16> = "QingYuDict".encode_utf16().chain(std::iter::once(0)).collect();
    let mut blob = value.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(t.as_mut_ptr()),
        Comment: PWSTR::null(),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        // 只保存在这台电脑上,不随漫游账户同步
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(user.as_mut_ptr()),
    };
    // SAFETY: 结构体里的指针都指向本函数内仍然存活的缓冲区。
    unsafe { CredWriteW(&cred, 0).map_err(|e| format!("保存凭据失败: {e}")) }
}

/// 删除一项。本来就不存在也算成功。
pub fn delete(name: &str) -> Result<(), String> {
    if let Some(mut m) = memory() {
        m.remove(name);
        return Ok(());
    }
    let t = target(name);
    // SAFETY: 目标名以 0 结尾。
    unsafe {
        match CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            Err(e) => Err(format!("删除凭据失败: {e}")),
        }
    }
}

/// 凭据管理器里本程序的凭据的名字和最后修改时间(只读,检查程序比对前后用,第 8 阶段 A-04)。
/// 名字不含前缀 `QingYuDict/`;内容不读出来。不受进程内存储的影响,总是看凭据管理器。
pub fn list_stored() -> Result<Vec<(String, u64)>, String> {
    let filter: Vec<u16> = format!("{PREFIX}*").encode_utf16().chain(std::iter::once(0)).collect();
    let mut count = 0u32;
    let mut creds: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: 过滤串以 0 结尾;成功时系统分配数组,读完名字和时间后用 CredFree 释放。
    unsafe {
        match CredEnumerateW(PCWSTR(filter.as_ptr()), Some(CRED_ENUMERATE_FLAGS(0)), &mut count, &mut creds) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(Vec::new()),
            Err(e) => return Err(format!("列出凭据失败: {e}")),
        }
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            let c = &**creds.add(i);
            let name = c.TargetName.to_string().unwrap_or_default();
            let t = c.LastWritten;
            let written = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
            out.push((name.strip_prefix(PREFIX).unwrap_or(&name).to_string(), written));
        }
        CredFree(creds as *const core::ffi::c_void);
        out.sort();
        Ok(out)
    }
}

/// 生成一个随机的访问令牌:32 字节,来自系统的密码学随机数源,写成 64 位十六进制。
pub fn random_token() -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut bytes = [0u8; 32];
    // SAFETY: 传入长度正确的缓冲区。
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err("生成访问令牌失败".into());
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random() {
        let (a, b) = (random_token().unwrap(), random_token().unwrap());
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    /// 在凭据管理器里写入、读回、删除一条测试用的凭据(名字里带进程号),不碰任何真实的密钥。
    #[test]
    fn round_trip() {
        let name = format!("selftest/{}", std::process::id());
        assert_eq!(get(&name), Ok(None));
        set(&name, "密钥 abc-123").unwrap();
        assert_eq!(get(&name), Ok(Some("密钥 abc-123".into())));
        set(&name, "second").unwrap();
        assert_eq!(get(&name), Ok(Some("second".into())));
        // 写入空值等于删除
        set(&name, "").unwrap();
        assert_eq!(get(&name), Ok(None));
        delete(&name).unwrap();
    }
}
