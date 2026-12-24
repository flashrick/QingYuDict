//! 配置读写:`%APPDATA%\QingYuDict\settings.toml`,以及所有可写数据的位置([`DataDirs`])。
//!
//! 目前保存:主题编号、词典列表(路径、是否启用;列表顺序即显示顺序)。
//! 密钥不放在这里(架构文档第 9 节)。

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读写配置文件失败: {0}")]
    Io(#[from] std::io::Error),
    #[error("配置文件格式错误: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("生成配置文件失败: {0}")]
    Write(#[from] toml::ser::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

fn default_theme() -> u8 {
    9
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_empty_path(p: &Path) -> bool {
    p.as_os_str().is_empty()
}

fn default_capture_interval() -> u32 {
    500
}

fn default_mcp_port() -> u16 {
    47821
}

/// 浏览器扩展接口的默认端口(第 15 阶段)
pub const DEFAULT_BROWSER_PORT: u16 = 47822;

fn default_browser_port() -> u16 {
    DEFAULT_BROWSER_PORT
}

fn default_sensitivity() -> String {
    "low".into()
}

fn is_low(s: &str) -> bool {
    s == "low"
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// 预设主题编号(1..=20)
    #[serde(default = "default_theme")]
    pub theme: u8,
    /// 是否启用 Ctrl+C+C 快捷取词
    #[serde(default = "yes")]
    pub capture_enabled: bool,
    /// 两次按 C 的最长间隔,毫秒
    #[serde(default = "default_capture_interval")]
    pub capture_interval_ms: u32,
    /// 开发者模式。关闭时 MCP 服务一定是停的。
    #[serde(default)]
    pub developer_mode: bool,
    /// 是否启用 MCP 服务(只在开发者模式下有效)
    #[serde(default)]
    pub mcp_enabled: bool,
    /// MCP 服务监听的本机端口。访问令牌不在这里,在系统的凭据管理器里。
    #[serde(default = "default_mcp_port")]
    pub mcp_port: u16,
    /// 是否允许浏览器扩展连接(第 15 阶段);与开发者模式无关,默认关。连接码在凭据管理器里。
    #[serde(default)]
    pub browser_enabled: bool,
    /// 浏览器扩展接口的本机端口;0 表示由系统分配(只为测试)
    #[serde(default = "default_browser_port")]
    pub browser_port: u16,
    /// 调试接口(架构文档 7.5)。只在开发者模式下有效;启动时决定,改动重启后生效。
    #[serde(default)]
    pub debug_api: bool,
    /// 调试接口的本机端口;0 表示由系统分配空闲端口
    #[serde(default)]
    pub debug_port: u16,
    /// WebView2 远程调试端口;0 表示启动时由程序选一个空闲端口
    #[serde(default)]
    pub devtools_port: u16,
    /// 是否已经提示过"关闭主窗口后程序仍在托盘运行"(只提示一次)
    #[serde(default)]
    pub tray_hint_shown: bool,
    /// 自动检查更新(自动更新验收 U-20):启动 1 分钟后一次,之后每 24 小时一次
    #[serde(default = "yes")]
    pub auto_check_update: bool,
    /// 双击取词(第 10 阶段 D4)
    #[serde(default)]
    pub select_double: bool,
    /// 划词取词
    #[serde(default)]
    pub select_drag: bool,
    /// 双击和划词的灵敏度:`low` / `medium` / `high`;不认识的值按 `low`
    #[serde(default = "default_sensitivity", skip_serializing_if = "is_low")]
    pub select_sensitivity: String,
    /// UI 自动化读不到选中的文字时,模拟一次复制
    #[serde(default = "yes")]
    pub select_copy_fallback: bool,
    /// 不取词的程序文件名(小写,如 `code.exe`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub select_excluded: Vec<String>,
    /// 朗读英文的口音,如 `en-GB`;空表示自动
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub speech_accent: String,
    /// 本地词典,顺序即显示顺序
    #[serde(default, rename = "dict")]
    pub dicts: Vec<DictEntry>,
    /// 翻译引擎,顺序即取词框里引擎标签的顺序。密钥不在这里,在系统的凭据管理器里。
    #[serde(default, rename = "translator")]
    pub translators: Vec<TranslatorEntry>,
    /// 快捷键(第 10 阶段 D5):动作 id → 组合键列表(主、备用;gpui 的写法如 `ctrl-d`)。
    /// 只存与默认不同的动作;空列表表示未设置。规则和默认值在程序的 `shortcuts.rs` 里。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shortcuts: std::collections::BTreeMap<String, Vec<String>>,
    /// AI 改句:用哪一家、各家的模型和地址、默认风格。密钥不在这里,在系统的凭据管理器里。
    #[serde(default, skip_serializing_if = "AiSettings::is_default")]
    pub ai: AiSettings,
    /// 在线语音:用哪一家念英文、各家的声音和区域。密钥不在这里,在系统的凭据管理器里。
    #[serde(default, skip_serializing_if = "TtsSettings::is_default")]
    pub tts: TtsSettings,
    /// 阅读页(第 16 阶段):词汇量测试的结果和生成文章的设置。
    /// 存在同目录的 `reading.toml`(见 [`Settings::save`]),不写进 settings.toml:
    /// 还不认识阅读页的旧版本存设置时会把这一节丢掉。读的时候仍认 settings.toml 里早先写的 `[reading]`
    #[serde(default, skip_serializing)]
    pub reading: ReadingSettings,
    /// 这个版本不认识的项(别的版本加的):原样读进来、原样写回去,存设置时不丢
    #[serde(flatten, default)]
    pub extra: toml::Table,
}

/// 阅读页的设置(`[reading]`)。0 和空串表示用默认值,不写进文件
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReadingSettings {
    /// 生词百分比(1 ~ 10)
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub percent: u8,
    /// 字数
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub length: u32,
    /// 文章风格(`online::article::Genre::id`)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
    /// 附中文翻译
    #[serde(default, skip_serializing_if = "is_false")]
    pub with_zh: bool,
    /// 生词表按哪一列排(`rank`、`used`、`added`、`word`;空为 `rank`)和是否倒序
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sort: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub desc: bool,
    /// 词汇量测试的结果;没测过为 `None`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocab: Option<VocabRecord>,
}

/// 词汇量测试的结果(`[reading.vocab]`)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VocabRecord {
    pub size: u32,
    /// 测试时间(毫秒时间戳)
    #[serde(default)]
    pub tested: i64,
    #[serde(default)]
    pub fake_ticked: u32,
    #[serde(default)]
    pub fake_total: u32,
}

impl ReadingSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// 在线语音的设置(`[tts]`)。各项没写时用那一家的默认值
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TtsSettings {
    /// 用哪一家(如 `azure`);空表示用 Windows 自带的语音
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub voices: std::collections::BTreeMap<String, String>,
    /// 语音服务所在的区域(只有 Azure 要填)
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub regions: std::collections::BTreeMap<String, String>,
}

impl TtsSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// AI 改句的设置(`[ai]`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiSettings {
    /// 选中文字后按住 Alt 连按两下 C(Alt+C+C)触发;默认打开,打开时不写进文件
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub alt_cc: bool,
    /// 正在用的服务(如 `openai`);空表示还没选
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// 默认的改句风格:`casual` / `normal` / `formal` / `technical`;不认识的值按 `normal`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// 各家的模型名;没写时用那一家的默认模型
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub models: std::collections::BTreeMap<String, String>,
    /// 各家的接口根地址;没写时用那一家的默认地址。"自定义"必须写
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub base_urls: std::collections::BTreeMap<String, String>,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            alt_cc: true,
            provider: String::new(),
            style: String::new(),
            models: Default::default(),
            base_urls: Default::default(),
        }
    }
}

impl AiSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslatorEntry {
    /// 引擎标识,如 `azure`
    pub id: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictEntry {
    /// `.mdx` 文件的路径。词典文件留在原处,程序不复制、不修改。在线词典没有路径。
    #[serde(default, skip_serializing_if = "is_empty_path")]
    pub path: PathBuf,
    /// 在线词典的标识(如 `bing`)。本地词典没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 深色主题下反转这本词典的颜色(设计文档第 7 节)。只对本地词典有效。
    /// 第 10 阶段 I-01 起默认打开:没写时读成真,为真时不写进文件,只写 `invert_dark = false`。
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub invert_dark: bool,
}

impl DictEntry {
    /// 一本本地词典(启用,深色主题下反色)
    pub fn local(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), online: None, enabled: true, invert_dark: true }
    }

    /// 一个在线词典(标识如 `bing`)
    pub fn online(id: &str, enabled: bool) -> Self {
        // 在线词典不看这一项;取默认值,文件里就不会写出来
        Self { path: PathBuf::new(), online: Some(id.to_string()), enabled, invert_dark: true }
    }
}

/// 主题编号的上限:0 是自定义主题,1..=20 是预设
pub const THEME_MAX: u8 = 20;
/// 两次按 C 的最长间隔的范围,毫秒
pub const CAPTURE_INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 300..=1000;

/// 比较两个词典路径时用的形式:能取到真实路径时用真实路径;`/` 统一为 `\`、
/// 去掉 `\\?\` 前缀、不分大小写(Windows 的文件名不分大小写)。
pub fn path_key(p: &Path) -> String {
    let real = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = real.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
}

/// 两个路径是否指同一本词典(见 [`path_key`])
pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            capture_enabled: true,
            capture_interval_ms: default_capture_interval(),
            developer_mode: false,
            mcp_enabled: false,
            mcp_port: default_mcp_port(),
            browser_enabled: false,
            browser_port: default_browser_port(),
            debug_api: false,
            debug_port: 0,
            devtools_port: 0,
            tray_hint_shown: false,
            auto_check_update: true,
            select_double: false,
            select_drag: false,
            select_sensitivity: default_sensitivity(),
            select_copy_fallback: true,
            select_excluded: Vec::new(),
            speech_accent: String::new(),
            dicts: Vec::new(),
            translators: Vec::new(),
            shortcuts: Default::default(),
            ai: AiSettings::default(),
            tts: TtsSettings::default(),
            reading: ReadingSettings::default(),
            extra: toml::Table::new(),
        }
    }
}

/// 正常模式,还是测试模式(设了 `QINGYU_DATA_DIR`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Test,
}

/// 测试模式的环境变量
pub const DATA_DIR_VAR: &str = "QINGYU_DATA_DIR";

/// 所有可写数据的位置(架构文档 7.5.2)。
///
/// 正常模式:配置在 `%APPDATA%\QingYuDict`,缓存在 `%LOCALAPPDATA%\QingYuDict`;
/// 测试模式:都在 `QINGYU_DATA_DIR` 指定的目录下(`config\`、`cache\`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub mode: Mode,
}

impl DataDirs {
    /// 纯函数:三个参数分别是 `QINGYU_DATA_DIR`、`APPDATA`、`LOCALAPPDATA` 的值。
    ///
    /// 设了 `QINGYU_DATA_DIR` 时它必须是非空的绝对路径,否则返回错误;**不退回用户的真实目录**,
    /// 免得一个写错的变量让测试改到用户数据。`APPDATA`、`LOCALAPPDATA` 缺失时退回当前目录(旧行为)。
    pub fn resolve(data_dir: Option<&OsStr>, appdata: Option<&OsStr>, local: Option<&OsStr>) -> std::result::Result<Self, String> {
        if let Some(d) = data_dir {
            if d.is_empty() {
                return Err(format!("环境变量 {DATA_DIR_VAR} 是空值"));
            }
            let d = Path::new(d);
            // `\foo`、`C:foo` 在 Windows 上都不是绝对路径,一并拒绝
            if !d.is_absolute() {
                return Err(format!("环境变量 {DATA_DIR_VAR} 必须是绝对路径: {}", d.display()));
            }
            return Ok(Self { config: d.join("config"), cache: d.join("cache"), mode: Mode::Test });
        }
        let base = |v: Option<&OsStr>| match v {
            Some(v) if !v.is_empty() => Path::new(v).join("QingYuDict"),
            _ => Path::new(".").join("QingYuDict"),
        };
        Ok(Self { config: base(appdata), cache: base(local), mode: Mode::Normal })
    }

    /// 按当前进程的环境变量计算。测试模式下会创建 `config`、`cache` 两个目录,创建失败也算错误。
    pub fn from_env() -> std::result::Result<Self, String> {
        let var = std::env::var_os;
        let d = Self::resolve(var(DATA_DIR_VAR).as_deref(), var("APPDATA").as_deref(), var("LOCALAPPDATA").as_deref())?;
        if d.is_test() {
            for dir in [&d.config, &d.cache] {
                fs::create_dir_all(dir).map_err(|e| format!("无法创建测试数据目录 {}: {e}", dir.display()))?;
            }
        }
        Ok(d)
    }

    pub fn is_test(&self) -> bool {
        self.mode == Mode::Test
    }

    /// 测试模式下的根目录(即 `QINGYU_DATA_DIR`)
    pub fn root(&self) -> Option<&Path> {
        if self.is_test() { self.config.parent() } else { None }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.config.join("settings.toml")
    }
    pub fn themes(&self) -> PathBuf {
        self.config.join("themes")
    }
    pub fn styles(&self) -> PathBuf {
        self.config.join("styles")
    }
    pub fn index(&self) -> PathBuf {
        self.cache.join("index")
    }
    pub fn webview(&self) -> PathBuf {
        self.cache.join("webview")
    }
    /// 查词历史(第 9 阶段 D1)
    pub fn history(&self) -> PathBuf {
        self.config.join("history.txt")
    }
    /// 生词本目录:`books.toml` 和每本一个 `<编号>.txt`
    pub fn vocab(&self) -> PathBuf {
        self.config.join("vocab")
    }
    /// 自动更新的下载、暂存、备份和日志(自动更新验收)
    pub fn updates(&self) -> PathBuf {
        self.cache.join("updates")
    }
    pub fn debug_endpoint(&self) -> PathBuf {
        self.cache.join("debug-endpoint.json")
    }
}

static DIRS: OnceLock<DataDirs> = OnceLock::new();

/// 设定进程内的数据目录。`main` 里最先调用;重复调用时保留第一次的值。
pub fn init_dirs(d: DataDirs) {
    let _ = DIRS.set(d);
}

/// 进程内的数据目录。没有调用过 [`init_dirs`] 时(单元测试、开发工具)按正常模式计算,
/// 不看 `QINGYU_DATA_DIR`。
pub fn dirs() -> &'static DataDirs {
    DIRS.get_or_init(|| {
        let var = std::env::var_os;
        DataDirs::resolve(None, var("APPDATA").as_deref(), var("LOCALAPPDATA").as_deref())
            .expect("正常模式的数据目录总能算出")
    })
}

/// 配置目录:正常模式是 `%APPDATA%\QingYuDict`
pub fn config_dir() -> PathBuf {
    dirs().config.clone()
}

/// 缓存目录:正常模式是 `%LOCALAPPDATA%\QingYuDict`
pub fn cache_dir() -> PathBuf {
    dirs().cache.clone()
}

/// 索引缓存目录
pub fn index_dir() -> PathBuf {
    dirs().index()
}

pub fn settings_path() -> PathBuf {
    dirs().settings_path()
}

/// 阅读页的设置文件:和 `settings` 同目录的 `reading.toml`
pub fn reading_path(settings: &Path) -> PathBuf {
    settings.with_file_name("reading.toml")
}

/// 读 `reading.toml`;没有这个文件时为 `None`;读坏了当作没有(下次保存时重写)
fn load_reading(settings: &Path) -> Option<ReadingSettings> {
    let text = fs::read_to_string(reading_path(settings)).ok()?;
    toml::from_str(&text).ok()
}

/// 先写临时文件再改名
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Settings {
    /// 读取配置。文件不存在时返回默认配置;同目录下有早期的 `dicts.txt`
    /// (每行一个词典路径)时把它当作初始词典列表。
    pub fn load(path: &Path) -> Result<Self> {
        let mut s = Self::load_main(path)?;
        // 阅读页的设置以 reading.toml 为准;没有时用 settings.toml 里早先的 `[reading]`(下次保存时搬过去)
        if let Some(r) = load_reading(path) {
            s.reading = r;
        }
        Ok(s)
    }

    fn load_main(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(toml::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut s = Self::default();
                if let Some(dir) = path.parent()
                    && let Ok(list) = fs::read_to_string(dir.join("dicts.txt"))
                {
                    // Windows 的编辑器常在文件开头加 BOM,先去掉
                    s.dicts = list
                        .trim_start_matches('\u{feff}')
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .map(DictEntry::local)
                        .collect();
                }
                Ok(s)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// 改正读进来的无效值(第 5 阶段 G-05),返回每处修改的中文说明;没有改动时返回空列表。
    ///
    /// - 主题编号大于 20 时改为默认的 9;
    /// - 两次按 C 的间隔不在 300 ~ 1000 毫秒时改为最近的边界;
    /// - 同一本词典(见 [`same_path`])或同一个在线词典写了多次,只留第一条。
    pub fn normalize(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.theme > THEME_MAX {
            notes.push(format!("主题编号 {} 不存在,已换成默认主题", self.theme));
            self.theme = default_theme();
        }
        if !CAPTURE_INTERVAL_RANGE.contains(&self.capture_interval_ms) {
            let fixed = self.capture_interval_ms.clamp(*CAPTURE_INTERVAL_RANGE.start(), *CAPTURE_INTERVAL_RANGE.end());
            notes.push(format!("两次按 C 的间隔 {} 毫秒超出范围,已改为 {fixed} 毫秒", self.capture_interval_ms));
            self.capture_interval_ms = fixed;
        }
        let mut seen: Vec<String> = Vec::new();
        let before = self.dicts.len();
        self.dicts.retain(|d| {
            let key = match &d.online {
                Some(id) => format!("online:{id}"),
                None => path_key(&d.path),
            };
            let dup = seen.contains(&key);
            if !dup {
                seen.push(key);
            }
            !dup
        });
        if self.dicts.len() < before {
            notes.push(format!("词典列表里有 {} 条重复,已去掉", before - self.dicts.len()));
        }
        notes
    }

    /// 保存配置:先写临时文件再改名,避免中途退出留下半截文件。
    /// 阅读页的设置另存 `reading.toml`(全是默认值时删掉这个文件)。
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        write_atomic(path, &toml::to_string_pretty(self)?)?;
        let reading = reading_path(path);
        if self.reading.is_default() {
            match fs::remove_file(&reading) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            write_atomic(&reading, &toml::to_string_pretty(&self.reading)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qy-settings-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn stage14_a10_ai_section() {
        let s = Settings::default();
        assert!(s.ai.alt_cc);
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(!text.contains("[ai]"), "{text}");
        let mut s = Settings::default();
        s.ai.provider = "openai".into();
        s.ai.models.insert("openai".into(), "gpt-x".into());
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("[ai]") && text.contains("provider = \"openai\"") && !text.contains("alt_cc"), "{text}");
        assert!(!text.lines().any(|l| l.trim_start().starts_with("key")), "{text}");
        let mut s = Settings::default();
        s.ai.alt_cc = false;
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("alt_cc = false"), "{text}");
        let back: Settings = toml::from_str(&text).unwrap();
        assert!(!back.ai.alt_cc);
        let back: Settings = toml::from_str("").unwrap();
        assert!(back.ai.alt_cc);
    }

    fn reading_sample() -> ReadingSettings {
        ReadingSettings {
            percent: 3,
            genre: "xianxia".into(),
            sort: "used".into(),
            desc: true,
            vocab: Some(VocabRecord { size: 4250, tested: 1_700_000_000_000, fake_ticked: 1, fake_total: 14 }),
            ..Default::default()
        }
    }

    #[test]
    fn stage16_a11_reading_section() {
        let s = Settings::default();
        assert!(s.reading.is_default() && s.reading.vocab.is_none());
        let s = Settings { reading: reading_sample(), ..Settings::default() };
        // 不写进 settings.toml(D30)
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(!text.contains("reading") && !text.contains("vocab"), "{text}");
        // reading.toml 的内容:默认值不写
        let text = toml::to_string_pretty(&s.reading).unwrap();
        assert!(text.contains("percent = 3") && text.contains("[vocab]") && text.contains("size = 4250"), "{text}");
        assert!(text.contains("sort = \"used\"") && text.contains("desc = true"), "{text}");
        assert!(!text.contains("length") && !text.contains("with_zh"), "默认值不写:{text}");
        let back: ReadingSettings = toml::from_str(&text).unwrap();
        assert_eq!(back, s.reading);
        // 早先写在 settings.toml 里的 `[reading]` 照样认
        let back: Settings = toml::from_str("[reading]
with_zh = true
").unwrap();
        assert!(back.reading.with_zh && back.reading.vocab.is_none() && back.extra.is_empty());
    }

    /// D30:阅读页的设置单独存 reading.toml;不认识阅读页的旧版本重写 settings.toml 后还在;
    /// settings.toml 里早先的 `[reading]` 搬到 reading.toml
    #[test]
    fn stage16_a19_reading_file() {
        let dir = temp("reading");
        let path = dir.join("settings.toml");
        let rpath = reading_path(&path);
        assert_eq!(rpath, dir.join("reading.toml"));
        let s = Settings { theme: 4, reading: reading_sample(), ..Settings::default() };
        s.save(&path).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("reading"));
        assert!(fs::read_to_string(&rpath).unwrap().contains("size = 4250"));
        // 旧版本:读进来不认识阅读页,写回去的 settings.toml 里没有它
        fs::write(&path, "theme = 5\n").unwrap();
        let back = Settings::load(&path).unwrap();
        assert_eq!((back.theme, back.reading.clone()), (5, reading_sample()));
        // 搬家:只有 settings.toml 里的 `[reading]`
        fs::remove_file(&rpath).unwrap();
        fs::write(&path, "theme = 6\n[reading]\npercent = 5\n[reading.vocab]\nsize = 3000\n").unwrap();
        let back = Settings::load(&path).unwrap();
        assert_eq!((back.reading.percent, back.reading.vocab.as_ref().map(|v| v.size)), (5, Some(3000)));
        back.save(&path).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("reading"));
        assert!(fs::read_to_string(&rpath).unwrap().contains("size = 3000"));
        // 两边都有时以 reading.toml 为准
        fs::write(&path, "[reading]\npercent = 1\n").unwrap();
        assert_eq!(Settings::load(&path).unwrap().reading.percent, 5);
        // reading.toml 坏了:当作没有,用 settings.toml 里的
        fs::write(&rpath, "percent = [").unwrap();
        assert_eq!(Settings::load(&path).unwrap().reading.percent, 1);
        // 全是默认值:删掉 reading.toml
        Settings::default().save(&path).unwrap();
        assert!(!rpath.exists());
        let _ = fs::remove_dir_all(dir);
    }

    /// D30:这个版本不认识的项原样写回去
    #[test]
    fn stage16_a20_unknown_kept() {
        let dir = temp("unknown");
        let path = dir.join("settings.toml");
        fs::write(&path, "theme = 3\nfuture_flag = true\n[[dict]]\npath = 'C:\\x.mdx'\n[future]\nlevel = 2\nnames = [\"a\", \"b\"]\n")
            .unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert_eq!((s.theme, s.dicts.len()), (3, 1));
        assert_eq!(s.extra.get("future_flag").and_then(|v| v.as_bool()), Some(true));
        s.theme = 7;
        s.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("theme = 7") && text.contains("future_flag = true") && text.contains("[future]"), "{text}");
        let back = Settings::load(&path).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.extra["future"]["level"].as_integer(), Some(2));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn round_trip() {
        let dir = temp("rt");
        let path = dir.join("settings.toml");
        let s = Settings {
            theme: 12,
            capture_enabled: false,
            capture_interval_ms: 700,
            developer_mode: true,
            mcp_enabled: true,
            mcp_port: 5000,
            browser_enabled: true,
            browser_port: 5001,
            debug_api: true,
            debug_port: 6001,
            devtools_port: 6002,
            tray_hint_shown: true,
            auto_check_update: false,
            select_double: true,
            select_drag: false,
            select_sensitivity: "high".into(),
            select_copy_fallback: false,
            select_excluded: vec!["code.exe".into(), "excel.exe".into()],
            speech_accent: "en-GB".into(),
            shortcuts: [("toggle_star".to_string(), vec!["ctrl-b".to_string()]), ("show_vocab".into(), vec![])]
                .into_iter()
                .collect(),
            dicts: vec![
                DictEntry { invert_dark: false, ..DictEntry::local(r"D:\词典\牛津.mdx") },
                DictEntry::online("bing", true),
                DictEntry { enabled: false, ..DictEntry::local(r"D:\a b\x.mdx") },
            ],
            translators: vec![
                TranslatorEntry { id: "deepl".into(), enabled: true },
                TranslatorEntry { id: "azure".into(), enabled: false },
            ],
            ai: AiSettings {
                alt_cc: false,
                provider: "deepseek".into(),
                style: "technical".into(),
                models: [("openai".to_string(), "gpt-x".to_string())].into_iter().collect(),
                base_urls: [("custom".to_string(), "https://example.com/v1".to_string())].into_iter().collect(),
            },
            tts: TtsSettings {
                provider: "azure".into(),
                voices: [("google".to_string(), "en-GB-Neural2-A".to_string())].into_iter().collect(),
                regions: [("azure".to_string(), "eastasia".to_string())].into_iter().collect(),
            },
            reading: ReadingSettings {
                percent: 5,
                length: 800,
                genre: "news".into(),
                with_zh: true,
                sort: "added".into(),
                desc: true,
                vocab: Some(VocabRecord { size: 3000, tested: 1, fake_ticked: 0, fake_total: 14 }),
            },
            extra: [("future".to_string(), toml::Value::Boolean(true))].into_iter().collect(),
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        let _ = fs::remove_dir_all(dir);
    }

    /// 第 10 阶段 A-40:没有 `invert_dark` 的旧文件读成真(反色);为真时不写进文件,只写 `invert_dark = false`;
    /// 新加的本地词典为真;在线词典的条目也不写这一项。
    #[test]
    fn a05_invert_dark_field() {
        let dir = temp("invert");
        let path = dir.join("settings.toml");
        fs::write(&path, "[[dict]]\npath = 'C:\\x.mdx'\n[[dict]]\npath = 'C:\\y.mdx'\ninvert_dark = true\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(s.dicts[0].invert_dark && s.dicts[1].invert_dark);
        s.save(&path).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("invert_dark"));
        s.dicts[0].invert_dark = false;
        s.save(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().matches("invert_dark = false").count(), 1);
        let mut s = Settings::load(&path).unwrap();
        assert!(!s.dicts[0].invert_dark && s.dicts[1].invert_dark);
        assert!(DictEntry::local("C:\\z.mdx").invert_dark);
        s.dicts.push(DictEntry::online("bing", true));
        s.save(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().matches("invert_dark").count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    /// 自动更新 U-20:旧文件没有这一项时为真;关掉后写回,读出来仍是关
    #[test]
    fn u20_auto_check_update() {
        let dir = temp("autoupd");
        let path = dir.join("settings.toml");
        fs::write(&path, "theme = 1
").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(s.auto_check_update);
        assert!(Settings::default().auto_check_update);
        s.auto_check_update = false;
        s.save(&path).unwrap();
        assert!(!Settings::load(&path).unwrap().auto_check_update);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-06:旧的 `.tmp` 不影响保存;目标是文件夹时返回错误、不 panic,文件夹里的东西不动。
    #[test]
    fn a06_atomic_save() {
        let dir = temp("atomic");
        let path = dir.join("settings.toml");
        fs::write(dir.join("settings.toml.tmp"), "半截").unwrap();
        let s = Settings { theme: 4, ..Settings::default() };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().theme, 4);
        assert!(!dir.join("settings.toml.tmp").exists());

        let blocked = dir.join("blocked").join("settings.toml");
        fs::create_dir_all(&blocked).unwrap();
        fs::write(blocked.join("keep.txt"), "x").unwrap();
        assert!(s.save(&blocked).is_err());
        assert_eq!(fs::read_to_string(blocked.join("keep.txt")).unwrap(), "x");
        let _ = fs::remove_dir_all(dir);
    }

    /// A-09:无效值的纠正
    #[test]
    fn a09_normalize() {
        let mut ok = Settings { dicts: vec![DictEntry::local(r"C:\a.mdx"), DictEntry::local(r"C:\b.mdx")], ..Settings::default() };
        let before = ok.clone();
        assert!(ok.normalize().is_empty());
        assert_eq!(ok, before);

        let mut s = Settings {
            theme: 25,
            capture_interval_ms: 50,
            dicts: vec![
                DictEntry::local(r"C:\词典\A.mdx"),
                DictEntry::online("bing", true),
                DictEntry { enabled: false, ..DictEntry::local("c:/词典/a.MDX") },
                DictEntry::online("bing", false),
                DictEntry::local(r"C:\词典\B.mdx"),
            ],
            ..Settings::default()
        };
        let notes = s.normalize();
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert_eq!((s.theme, s.capture_interval_ms), (9, 300));
        assert_eq!(s.dicts.len(), 3);
        assert_eq!(s.dicts[0].path, PathBuf::from(r"C:\词典\A.mdx"));
        assert!(s.dicts[1].enabled, "留下的是第一条");
        assert_eq!(s.dicts[2].path, PathBuf::from(r"C:\词典\B.mdx"));

        let mut high = Settings { capture_interval_ms: 5000, theme: 0, ..Settings::default() };
        assert_eq!(high.normalize().len(), 1);
        assert_eq!((high.capture_interval_ms, high.theme), (1000, 0));
        for (ms, n) in [(300, 0), (1000, 0), (299, 1), (1001, 1)] {
            assert_eq!(Settings { capture_interval_ms: ms, ..Settings::default() }.normalize().len(), n, "{ms}");
        }
        for (t, n) in [(0u8, 0), (20, 0), (21, 1), (255, 1)] {
            assert_eq!(Settings { theme: t, ..Settings::default() }.normalize().len(), n, "{t}");
        }
    }

    #[test]
    fn same_path_ignores_case_and_slashes() {
        assert!(same_path(Path::new(r"C:\X\a.mdx"), Path::new("c:/x/A.MDX")));
        assert!(!same_path(Path::new(r"C:\X\a.mdx"), Path::new(r"C:\X\b.mdx")));
    }

    /// A-16:`mcp_port = 0`(由系统分配,只为测试)读入后保持 0,`normalize` 不改它,写回时原样。
    #[test]
    fn a16_mcp_port_zero() {
        let dir = temp("mcp-port-zero");
        let path = dir.join("settings.toml");
        fs::write(&path, "developer_mode = true
mcp_enabled = true
mcp_port = 0
").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert_eq!(s.mcp_port, 0);
        s.normalize();
        assert_eq!(s.mcp_port, 0);
        s.save(&path).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("mcp_port = 0"));
        assert_eq!(Settings::load(&path).unwrap().mcp_port, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_file_and_defaults() {
        let dir = temp("missing");
        assert_eq!(Settings::load(&dir.join("settings.toml")).unwrap(), Settings::default());
        fs::write(dir.join("settings.toml"), "[[dict]]\npath = 'C:\\x.mdx'\n").unwrap();
        let s = Settings::load(&dir.join("settings.toml")).unwrap();
        assert_eq!(s.theme, 9);
        assert!(s.capture_enabled);
        assert_eq!(s.capture_interval_ms, 500);
        assert!(!s.developer_mode && !s.mcp_enabled);
        assert_eq!(s.mcp_port, 47821);
        // 第 15 阶段 A-04:旧设置文件没有浏览器扩展的两项时取默认值
        assert!(!s.browser_enabled);
        assert_eq!(s.browser_port, 47822);
        assert!(!s.debug_api);
        assert_eq!((s.debug_port, s.devtools_port), (0, 0));
        assert!(s.dicts[0].enabled);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_dicts_txt() {
        let dir = temp("migrate");
        fs::write(dir.join("dicts.txt"), "\u{feff}# 注释\nC:\\a.mdx\n\nC:\\b.mdx\n").unwrap();
        let s = Settings::load(&dir.join("settings.toml")).unwrap();
        assert_eq!(s.dicts.len(), 2);
        assert_eq!(s.dicts[1].path, PathBuf::from(r"C:\b.mdx"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bad_file_is_an_error() {
        let dir = temp("bad");
        fs::write(dir.join("settings.toml"), "theme = [").unwrap();
        assert!(Settings::load(&dir.join("settings.toml")).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    fn os(s: &str) -> Option<&OsStr> {
        Some(OsStr::new(s))
    }

    #[test]
    fn data_dirs_normal() {
        let d = DataDirs::resolve(None, os(r"C:\U\Roaming"), os(r"C:\U\Local")).unwrap();
        assert_eq!(d.mode, Mode::Normal);
        assert_eq!(d.root(), None);
        assert_eq!(d.settings_path(), PathBuf::from(r"C:\U\Roaming\QingYuDict\settings.toml"));
        assert_eq!(d.themes(), PathBuf::from(r"C:\U\Roaming\QingYuDict\themes"));
        assert_eq!(d.styles(), PathBuf::from(r"C:\U\Roaming\QingYuDict\styles"));
        assert_eq!(d.index(), PathBuf::from(r"C:\U\Local\QingYuDict\index"));
        assert_eq!(d.webview(), PathBuf::from(r"C:\U\Local\QingYuDict\webview"));
        assert_eq!(d.debug_endpoint(), PathBuf::from(r"C:\U\Local\QingYuDict\debug-endpoint.json"));
        // 缺失或为空时退回当前目录
        let d = DataDirs::resolve(None, None, os("")).unwrap();
        assert_eq!(d.config, Path::new(".").join("QingYuDict"));
        assert_eq!(d.cache, Path::new(".").join("QingYuDict"));
    }

    #[test]
    fn data_dirs_test_mode() {
        let d = DataDirs::resolve(os(r"E:\t\qy"), os(r"C:\A"), os(r"C:\L")).unwrap();
        assert!(d.is_test());
        assert_eq!(d.root(), Some(Path::new(r"E:\t\qy")));
        assert_eq!(d.settings_path(), PathBuf::from(r"E:\t\qy\config\settings.toml"));
        assert_eq!(d.themes(), PathBuf::from(r"E:\t\qy\config\themes"));
        assert_eq!(d.index(), PathBuf::from(r"E:\t\qy\cache\index"));
        assert_eq!(d.webview(), PathBuf::from(r"E:\t\qy\cache\webview"));
        assert_eq!(d.debug_endpoint(), PathBuf::from(r"E:\t\qy\cache\debug-endpoint.json"));
    }

    #[test]
    fn data_dirs_rejects_bad_test_dir() {
        for bad in ["", r"rel\dir", r"\no-drive", "C:no-slash"] {
            assert!(DataDirs::resolve(os(bad), os(r"C:\A"), os(r"C:\L")).is_err(), "{bad:?}");
        }
    }
}
