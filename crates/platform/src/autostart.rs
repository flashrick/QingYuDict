//! 开机自启动(开机自启动验收):`HKCU\...\CurrentVersion\Run` 下名为 `QingYuDict` 的值。
//!
//! 注册表是唯一的真实来源,设置文件里不存。任务管理器"启动应用"页禁用时,系统在
//! `...\Explorer\StartupApproved\Run` 下写同名的二进制值(启用标记),这里只读它、打开开关时删掉它。
//!
//! 判断和拼写都是纯函数(有单元测试);读写经 [`Backend`],测试模式用进程内的表,不碰真实的 Run 键。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Run 键(相对 HKCU)
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 启用标记所在的键(相对 HKCU)
pub const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// 值名
pub const VALUE_NAME: &str = "QingYuDict";
/// 自启动时带的参数
pub const FLAG: &str = "--autostart";

/// 测试模式下让写入一律失败的环境变量(只对进程内的表生效,用来检查出错时的界面)
pub const TEST_FAIL_ENV: &str = "QINGYU_AUTOSTART_TEST_FAIL";

// ---------------- 纯函数 ----------------

/// Run 值的内容:`"<路径>" --autostart`(路径一律加引号)
pub fn format_value(exe: &Path) -> String {
    format!("\"{}\" {FLAG}", exe.display())
}

/// 从 Run 值里取出 exe 路径。认:带引号的路径;不带引号时取到第一个 `.exe` 为止(路径可含空格),
/// 没有 `.exe` 时取第一段。空串、引号不配对 → `None`。
pub fn parse_value(value: &str) -> Option<PathBuf> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    if let Some(rest) = v.strip_prefix('"') {
        let end = rest.find('"')?;
        let p = rest[..end].trim();
        return (!p.is_empty()).then(|| PathBuf::from(p));
    }
    if v.contains('"') {
        return None;
    }
    let lower = v.to_ascii_lowercase();
    let end = match lower.find(".exe") {
        Some(i) => i + 4,
        None => v.find(char::is_whitespace).unwrap_or(v.len()),
    };
    Some(PathBuf::from(v[..end].trim()))
}

/// 启用标记是否表示"已禁用":第一个字节最低位为 1(`03`、`07`)。没有值、空值 → 未禁用。
pub fn approved_disabled(bytes: Option<&[u8]>) -> bool {
    bytes.and_then(|b| b.first()).is_some_and(|b| b & 1 == 1)
}

/// 比较路径用的形式:不分大小写,`/` 当 `\`,去掉 `\\?\` 前缀和首尾空白
fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().trim().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
}

/// 两个路径是否相同(见 [`path_key`])
pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// 注册表里读到的原始内容
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Raw {
    pub run: Option<String>,
    pub approved: Option<Vec<u8>>,
}

/// 开关的状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// 没有 Run 值
    Off,
    /// 指向当前 exe,未被禁用
    On,
    /// 指向当前 exe,但在任务管理器或"设置 · 应用 · 启动"里被禁用了
    DisabledBySystem,
    /// 指向另一份存在的程序
    OtherCopy(PathBuf),
    /// 指向的文件不存在,或解析不出路径
    Stale,
}

impl State {
    /// 开关是否显示为开
    pub fn is_on(&self) -> bool {
        matches!(self, State::On)
    }

    /// 调试状态里用的名字
    pub fn as_str(&self) -> &'static str {
        match self {
            State::Off => "Off",
            State::On => "On",
            State::DisabledBySystem => "DisabledBySystem",
            State::OtherCopy(_) => "OtherCopy",
            State::Stale => "Stale",
        }
    }
}

/// 由注册表内容和当前 exe 判断状态;`exists` 判断文件是否存在(测试时替换)。
pub fn decide(raw: &Raw, exe: &Path, exists: impl Fn(&Path) -> bool) -> State {
    let Some(run) = &raw.run else { return State::Off };
    let Some(path) = parse_value(run) else { return State::Stale };
    if same_path(&path, exe) {
        if approved_disabled(raw.approved.as_deref()) { State::DisabledBySystem } else { State::On }
    } else if exists(&path) {
        State::OtherCopy(path)
    } else {
        State::Stale
    }
}

/// 启动时要不要把 Run 值改成当前 exe:只在旧路径失效、且没有被系统禁用时(A-06)
pub fn should_fix(raw: &Raw, state: &State) -> bool {
    *state == State::Stale && !approved_disabled(raw.approved.as_deref())
}

// ---------------- 读写 ----------------

/// 读写 Run 值和启用标记。删除不存在的值算成功。
pub trait Backend {
    fn read(&self) -> Result<Raw, String>;
    fn write_run(&mut self, value: &str) -> Result<(), String>;
    fn delete_run(&mut self) -> Result<(), String>;
    fn delete_approved(&mut self) -> Result<(), String>;
}

/// 打开或关闭(A-07):打开 = 写 Run 值 + 删启用标记;关闭 = 两个都删。
pub fn apply(b: &mut dyn Backend, on: bool, exe: &Path) -> Result<(), String> {
    if on {
        b.write_run(&format_value(exe))?;
    } else {
        b.delete_run()?;
    }
    b.delete_approved()
}

/// 启动时的路径修正。返回是否改写了。
pub fn fix_stale(b: &mut dyn Backend, exe: &Path, exists: impl Fn(&Path) -> bool) -> Result<bool, String> {
    let raw = b.read()?;
    let state = decide(&raw, exe, exists);
    if should_fix(&raw, &state) {
        b.write_run(&format_value(exe))?;
        return Ok(true);
    }
    Ok(false)
}

/// 进程内的表(测试模式,A-09)
#[derive(Debug, Default)]
pub struct MemoryBackend {
    pub raw: Raw,
    /// 写入一律失败(W-06)
    pub fail: bool,
}

impl Backend for MemoryBackend {
    fn read(&self) -> Result<Raw, String> {
        Ok(self.raw.clone())
    }
    fn write_run(&mut self, value: &str) -> Result<(), String> {
        if self.fail {
            return Err("写入注册表失败(测试:QINGYU_AUTOSTART_TEST_FAIL)".into());
        }
        self.raw.run = Some(value.to_string());
        Ok(())
    }
    fn delete_run(&mut self) -> Result<(), String> {
        if self.fail {
            return Err("写入注册表失败(测试:QINGYU_AUTOSTART_TEST_FAIL)".into());
        }
        self.raw.run = None;
        Ok(())
    }
    fn delete_approved(&mut self) -> Result<(), String> {
        if self.fail {
            return Err("写入注册表失败(测试:QINGYU_AUTOSTART_TEST_FAIL)".into());
        }
        self.raw.approved = None;
        Ok(())
    }
}

/// 真实注册表(HKCU 下的两个键;测试时换成临时键)
#[derive(Debug, Clone)]
pub struct RegistryBackend {
    pub run_key: String,
    pub approved_key: String,
    pub name: String,
}

impl RegistryBackend {
    /// 真正的 Run 键
    pub fn real() -> Self {
        Self { run_key: RUN_KEY.into(), approved_key: APPROVED_KEY.into(), name: VALUE_NAME.into() }
    }
}

impl Backend for RegistryBackend {
    fn read(&self) -> Result<Raw, String> {
        Ok(Raw { run: reg::get_string(&self.run_key, &self.name)?, approved: reg::get_binary(&self.approved_key, &self.name)? })
    }
    fn write_run(&mut self, value: &str) -> Result<(), String> {
        reg::set_string(&self.run_key, &self.name, value)
    }
    fn delete_run(&mut self) -> Result<(), String> {
        reg::delete_value(&self.run_key, &self.name)
    }
    fn delete_approved(&mut self) -> Result<(), String> {
        reg::delete_value(&self.approved_key, &self.name)
    }
}

static MEMORY: OnceLock<Mutex<MemoryBackend>> = OnceLock::new();

/// 改用进程内的表,本进程之后不再读写真实的 Run 键。不能撤销。
/// 设了 [`TEST_FAIL_ENV`] = `1` 时,这张表的写入一律失败。
pub fn use_memory_store() {
    let fail = std::env::var(TEST_FAIL_ENV).is_ok_and(|v| v == "1");
    let _ = MEMORY.set(Mutex::new(MemoryBackend { raw: Raw::default(), fail }));
}

/// 是否在用进程内的表
pub fn is_memory_store() -> bool {
    MEMORY.get().is_some()
}

fn with_backend<T>(f: impl FnOnce(&mut dyn Backend) -> T) -> T {
    match MEMORY.get() {
        Some(m) => f(&mut *m.lock().unwrap_or_else(|e| e.into_inner())),
        None => f(&mut RegistryBackend::real()),
    }
}

/// 读当前状态
pub fn status(exe: &Path) -> Result<(Raw, State), String> {
    with_backend(|b| {
        let raw = b.read()?;
        let state = decide(&raw, exe, |p| p.is_file());
        Ok((raw, state))
    })
}

/// 打开或关闭
pub fn set(on: bool, exe: &Path) -> Result<(), String> {
    with_backend(|b| apply(b, on, exe))
}

/// 启动时的路径修正(只在旧路径失效时改)
pub fn fix_on_startup(exe: &Path) -> Result<bool, String> {
    with_backend(|b| fix_stale(b, exe, |p| p.is_file()))
}

/// HKCU 下的注册表读写薄封装
pub mod reg {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_BINARY,
        RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn missing(e: WIN32_ERROR) -> bool {
        e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND
    }

    fn err(what: &str, key: &str, e: WIN32_ERROR) -> String {
        format!("{what}注册表 HKCU\\{key} 失败:{}", windows::core::Error::from(e.to_hresult()).message())
    }

    /// 读值的原始字节;没有这个键或值时 `None`
    fn get_raw(key: &str, name: &str, flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS) -> Result<Option<Vec<u8>>, String> {
        let (k, n) = (wide(key), wide(name));
        loop {
            let mut size = 0u32;
            // SAFETY: 只取大小,不传缓冲区。
            let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), flags, None, None, Some(&mut size)) };
            if missing(r) {
                return Ok(None);
            }
            if r.is_err() {
                return Err(err("读取", key, r));
            }
            let mut buf = vec![0u8; size as usize];
            let mut got = size;
            // SAFETY: 缓冲区大小如实传入。
            let r = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    PCWSTR(k.as_ptr()),
                    PCWSTR(n.as_ptr()),
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut _),
                    Some(&mut got),
                )
            };
            match r {
                // 两次调用之间值变大了,重来
                windows::Win32::Foundation::ERROR_MORE_DATA => continue,
                r if missing(r) => return Ok(None),
                r if r.is_err() => return Err(err("读取", key, r)),
                _ => {
                    buf.truncate(got as usize);
                    return Ok(Some(buf));
                }
            }
        }
    }

    /// 读字符串值
    pub fn get_string(key: &str, name: &str) -> Result<Option<String>, String> {
        Ok(get_raw(key, name, RRF_RT_REG_SZ)?.map(|b| {
            let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
            String::from_utf16_lossy(&w[..end])
        }))
    }

    /// 读二进制值
    pub fn get_binary(key: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        get_raw(key, name, RRF_RT_REG_BINARY)
    }

    fn set_raw(key: &str, name: &str, ty: windows::Win32::System::Registry::REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
        let (k, n) = (wide(key), wide(name));
        let mut h = HKEY::default();
        // SAFETY: 输出句柄有效;成功后用 RegCloseKey 关闭。
        unsafe {
            let r = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(k.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut h,
                None,
            );
            if r.is_err() {
                return Err(err("打开", key, r));
            }
            let r = RegSetValueExW(h, PCWSTR(n.as_ptr()), None, ty, Some(data));
            let _ = RegCloseKey(h);
            if r.is_err() {
                return Err(err("写入", key, r));
            }
        }
        Ok(())
    }

    /// 写字符串值(键不存在时建上)
    pub fn set_string(key: &str, name: &str, value: &str) -> Result<(), String> {
        let bytes: Vec<u8> = wide(value).iter().flat_map(|c| c.to_le_bytes()).collect();
        set_raw(key, name, REG_SZ, &bytes)
    }

    /// 写二进制值(键不存在时建上)
    pub fn set_binary(key: &str, name: &str, data: &[u8]) -> Result<(), String> {
        set_raw(key, name, REG_BINARY, data)
    }

    /// 删除一个值;键或值不存在时算成功
    pub fn delete_value(key: &str, name: &str) -> Result<(), String> {
        let (k, n) = (wide(key), wide(name));
        // SAFETY: 字符串以 0 结尾。
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr())) };
        if r.is_ok() || missing(r) { Ok(()) } else { Err(err("删除", key, r)) }
    }

    /// 删除整个键(测试清理用);不存在时算成功
    pub fn delete_tree(key: &str) -> Result<(), String> {
        let k = wide(key);
        // SAFETY: 字符串以 0 结尾。
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr())) };
        if r.is_ok() || missing(r) {
            // 删掉子树后键本身还在,再删一次
            let r = unsafe { windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr())) };
            if r.is_ok() || missing(r) { Ok(()) } else { Err(err("删除", key, r)) }
        } else {
            Err(err("删除", key, r))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-03:拼写与解析
    #[test]
    fn a03_format_and_parse() {
        for p in [r"C:\a\qingyu.exe", r"C:\Program Files (x86)\轻语 词典\qingyu.exe", r"D:\R&D\x\qingyu.exe"] {
            let v = format_value(Path::new(p));
            assert_eq!(v, format!("\"{p}\" --autostart"));
            assert_eq!(parse_value(&v).as_deref(), Some(Path::new(p)), "{v}");
        }
        assert_eq!(parse_value(r"C:\a\qingyu.exe --autostart").as_deref(), Some(Path::new(r"C:\a\qingyu.exe")));
        assert_eq!(
            parse_value(r"C:\Program Files\轻语\qingyu.exe").as_deref(),
            Some(Path::new(r"C:\Program Files\轻语\qingyu.exe"))
        );
        assert_eq!(
            parse_value(r"C:\Program Files\轻语\QingYu.EXE --autostart").as_deref(),
            Some(Path::new(r"C:\Program Files\轻语\QingYu.EXE"))
        );
        assert_eq!(parse_value(r#""C:\a b\qingyu.exe""#).as_deref(), Some(Path::new(r"C:\a b\qingyu.exe")));
        for bad in ["", "   ", r#""C:\a\qingyu.exe --autostart"#, r#""""#, r#"C:\a"b.exe"#] {
            assert_eq!(parse_value(bad), None, "{bad:?}");
        }
    }

    /// A-04:启用标记
    #[test]
    fn a04_approved() {
        assert!(!approved_disabled(None));
        assert!(!approved_disabled(Some(&[])));
        assert!(!approved_disabled(Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!approved_disabled(Some(&[6, 0])));
        assert!(approved_disabled(Some(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])));
        assert!(approved_disabled(Some(&[7, 0])));
        assert!(approved_disabled(Some(&[3])));
        assert!(!approved_disabled(Some(&[2])));
    }

    /// A-05:状态判断
    #[test]
    fn a05_decide() {
        let exe = Path::new(r"C:\Apps\QingYu\qingyu.exe");
        let other = PathBuf::from(r"D:\Other\qingyu.exe");
        let exists = |p: &Path| same_path(p, Path::new(r"D:\Other\qingyu.exe"));
        let raw = |run: Option<&str>, approved: Option<&[u8]>| Raw { run: run.map(String::from), approved: approved.map(<[u8]>::to_vec) };
        assert_eq!(decide(&raw(None, None), exe, exists), State::Off);
        assert_eq!(decide(&raw(None, Some(&[3])), exe, exists), State::Off);
        assert_eq!(decide(&raw(Some(&format_value(exe)), None), exe, exists), State::On);
        assert_eq!(decide(&raw(Some(&format_value(exe)), Some(&[2, 0])), exe, exists), State::On);
        assert_eq!(decide(&raw(Some(&format_value(exe)), Some(&[3, 0])), exe, exists), State::DisabledBySystem);
        // 大小写、斜杠、\\?\ 前缀、末尾空白
        for v in [r#""c:\apps\qingyu\QINGYU.exe" --autostart"#, r#""C:/Apps/QingYu/qingyu.exe""#, r#""\\?\C:\Apps\QingYu\qingyu.exe ""#] {
            assert_eq!(decide(&raw(Some(v), None), exe, exists), State::On, "{v}");
        }
        assert_eq!(decide(&raw(Some(&format_value(&other)), None), exe, exists), State::OtherCopy(other.clone()));
        assert_eq!(decide(&raw(Some(r#""C:\gone\qingyu.exe" --autostart"#), None), exe, exists), State::Stale);
        assert_eq!(decide(&raw(Some(""), None), exe, exists), State::Stale);
        assert_eq!(decide(&raw(Some("\"unterminated"), None), exe, exists), State::Stale);
    }

    /// A-06:启动时的路径修正
    #[test]
    fn a06_fix_stale() {
        let exe = Path::new(r"C:\New\qingyu.exe");
        let other = Path::new(r"D:\Other\qingyu.exe");
        let exists = |p: &Path| same_path(p, other);
        let run = |s: String| MemoryBackend { raw: Raw { run: Some(s), approved: None }, fail: false };

        let mut b = run(r#""C:\gone\qingyu.exe" --autostart"#.into());
        assert!(fix_stale(&mut b, exe, exists).unwrap());
        assert_eq!(b.raw.run, Some(format_value(exe)));

        let mut b = run(r#""C:\gone\qingyu.exe" --autostart"#.into());
        b.raw.approved = Some(vec![3, 0]);
        assert!(!fix_stale(&mut b, exe, exists).unwrap(), "被系统禁用时不改");
        assert_eq!(b.raw.run.as_deref(), Some(r#""C:\gone\qingyu.exe" --autostart"#));

        for keep in [format_value(other), format_value(exe)] {
            let mut b = run(keep.clone());
            assert!(!fix_stale(&mut b, exe, exists).unwrap());
            assert_eq!(b.raw.run, Some(keep));
        }
        let mut b = MemoryBackend::default();
        assert!(!fix_stale(&mut b, exe, exists).unwrap());
        assert_eq!(b.raw, Raw::default(), "关着时不动");
    }

    /// A-07:开关的操作
    #[test]
    fn a07_apply() {
        let exe = Path::new(r"C:\A\qingyu.exe");
        let mut b = MemoryBackend { raw: Raw { run: None, approved: Some(vec![3, 0]) }, fail: false };
        apply(&mut b, true, exe).unwrap();
        assert_eq!(b.raw, Raw { run: Some(format_value(exe)), approved: None });
        apply(&mut b, false, exe).unwrap();
        assert_eq!(b.raw, Raw::default());
        apply(&mut b, false, exe).unwrap();
        assert_eq!(b.raw, Raw::default(), "删除不存在的值算成功");

        let mut b = MemoryBackend { fail: true, ..Default::default() };
        assert!(apply(&mut b, true, exe).is_err());
        assert_eq!(b.raw, Raw::default());
    }

    /// 测试结束时(含 panic)删掉临时键
    struct TempKey(String);
    impl Drop for TempKey {
        fn drop(&mut self) {
            let _ = reg::delete_tree(&self.0);
            // 父键空了就一起删掉(有别的测试的子键时删不掉,不要紧)
            let k: Vec<u16> = r"Software\QingYuDict-test".encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: 字符串以 0 结尾;有子键时只是失败。
            unsafe {
                let _ = windows::Win32::System::Registry::RegDeleteKeyW(
                    windows::Win32::System::Registry::HKEY_CURRENT_USER,
                    windows::core::PCWSTR(k.as_ptr()),
                );
            }
        }
    }

    /// A-08:注册表读写走一遍临时键,不碰真实的 Run 键
    #[test]
    fn a08_registry_roundtrip() {
        let root = format!(r"Software\QingYuDict-test\autostart-{}", std::process::id());
        let _guard = TempKey(root.clone());
        let mut b = RegistryBackend { run_key: format!(r"{root}\Run"), approved_key: format!(r"{root}\StartupApproved\Run"), name: VALUE_NAME.into() };
        assert_eq!(b.read().unwrap(), Raw::default());
        let exe = Path::new(r"C:\Program Files\轻语 词典\qingyu.exe");
        apply(&mut b, true, exe).unwrap();
        assert_eq!(b.read().unwrap(), Raw { run: Some(format_value(exe)), approved: None });
        reg::set_binary(&b.approved_key, VALUE_NAME, &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let raw = b.read().unwrap();
        assert_eq!(decide(&raw, exe, |_| true), State::DisabledBySystem);
        apply(&mut b, true, exe).unwrap();
        assert_eq!(b.read().unwrap().approved, None);
        apply(&mut b, false, exe).unwrap();
        assert_eq!(b.read().unwrap(), Raw::default());
        b.delete_run().unwrap();
        b.delete_approved().unwrap();
        drop(_guard);
        assert_eq!(reg::get_string(&b.run_key, VALUE_NAME).unwrap(), None);
    }
}
