//! 双击和划词取词的纯逻辑(第 10 阶段 D1 ~ D3,A-05 ~ A-19)。
//!
//! 识别出手势之后:等一会儿(A-06)→ 要不要处理(`select_filter`,A-07、A-08)→ 拿选中的文字
//! (`read_selection`,A-09 ~ A-15)→ 清理和最后的判断(`after_clean`,A-16)→ 小图标或划词框。
//! UI 自动化、剪贴板、发按键都经可替换的接口,单元测试用假的实现,不碰系统剪贴板(G-05)。
//! 界面一侧(钩子、计时、小图标、弹框)在 select_flow.rs。

use std::time::{Duration, Instant};

use ::platform::clipboard::{Busy, Saved, Unsaveable};
use ::platform::uia::UiaResult;

use crate::selection::{Selection, clean_selection};

/// 识别出手势后等多久再去拿文字(C-04)
pub(crate) const WAIT: Duration = Duration::from_millis(300);
/// UI 自动化最多等多久(A-11)
pub(crate) const UIA_TIMEOUT: Duration = Duration::from_millis(300);
/// 模拟复制后等剪贴板序号变化最多多久(A-13)
pub(crate) const COPY_WAIT: Duration = Duration::from_millis(400);
/// 中档:鼠标在图标上停多久就弹框(D1)
pub(crate) const ICON_HOVER: Duration = Duration::from_millis(200);
/// 图标几秒内没被停留或点击就消失(A-18)
pub(crate) const ICON_LIFETIME: Duration = Duration::from_millis(4000);
/// 图标在松开鼠标的位置右下方多少逻辑像素(A-18)
pub(crate) const ICON_OFFSET: f32 = 8.;
/// 图标的边长,逻辑像素(D3)
pub(crate) const ICON_SIZE: f32 = 22.;
/// 排除列表最多几个(D4)
pub(crate) const MAX_EXCLUDED: usize = 50;

// ---------------- 灵敏度(A-05,D1 表) ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sensitivity {
    Low,
    Medium,
    High,
}

/// 选中之后怎样弹出
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popout {
    /// 出小图标,点它才弹框
    IconClick,
    /// 出小图标,鼠标停在上面就弹框(点击也弹)
    IconHover,
    /// 直接弹框
    Direct,
}

impl Sensitivity {
    pub const ALL: [Sensitivity; 3] = [Self::Low, Self::Medium, Self::High];

    /// 设置文件里的值;不认识的按"低"(A-05)
    pub fn from_setting(s: &str) -> Self {
        match s {
            "medium" => Self::Medium,
            "high" => Self::High,
            _ => Self::Low,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "低",
            Self::Medium => "中",
            Self::High => "高",
        }
    }

    /// 设置页上每档下面的一行说明(D1 表"选中之后"一列)
    pub fn hint(self) -> &'static str {
        match self {
            Self::Low => "选中后旁边出现一个小图标,点它才查;4 秒后自己消失",
            Self::Medium => "选中后旁边出现一个小图标,鼠标在图标上停 0.2 秒就查",
            Self::High => "选中后直接弹出取词框",
        }
    }

    pub fn popout(self) -> Popout {
        match self {
            Self::Low => Popout::IconClick,
            Self::Medium => Popout::IconHover,
            Self::High => Popout::Direct,
        }
    }

    /// 最短拖动距离,逻辑像素
    pub fn min_drag(self) -> u32 {
        match self {
            Self::Low => 20,
            Self::Medium => 10,
            Self::High => 5,
        }
    }

    pub fn wait(self) -> Duration {
        WAIT
    }
}

// ---------------- 设置 ----------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SelectConfig {
    pub double: bool,
    pub drag: bool,
    pub sensitivity: Sensitivity,
    pub copy_fallback: bool,
    pub excluded: Vec<String>,
}

impl SelectConfig {
    pub fn from_settings(s: &settings::Settings) -> Self {
        Self {
            double: s.select_double,
            drag: s.select_drag,
            sensitivity: Sensitivity::from_setting(&s.select_sensitivity),
            copy_fallback: s.select_copy_fallback,
            excluded: s.select_excluded.clone(),
        }
    }

    /// 钩子要不要装(A-07:两个都关时不装)
    pub fn hook_needed(&self) -> bool {
        self.double || self.drag
    }
}

/// 排除列表的输入(D4):去首尾空白、转小写;不以 `.exe` 结尾时补上;空的返回 None
pub(crate) fn normalize_exe(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase();
    if s.is_empty() || s.contains(['\\', '/', ':']) {
        return None;
    }
    Some(if s.ends_with(".exe") { s } else { format!("{s}.exe") })
}

/// 加进排除列表:重复的不加,最多 50 个。返回说明(不加的原因)
pub(crate) fn add_excluded(list: &mut Vec<String>, input: &str) -> Result<String, &'static str> {
    let exe = normalize_exe(input).ok_or("请输入程序文件名,如 code.exe")?;
    if list.contains(&exe) {
        return Err("已经在列表里");
    }
    if list.len() >= MAX_EXCLUDED {
        return Err("最多 50 个");
    }
    list.push(exe.clone());
    Ok(exe)
}

// ---------------- 要不要处理(A-07、A-08) ----------------

/// 手势发生时的现场情况
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scene {
    /// 本程序自己的窗口
    pub own: bool,
    /// 程序文件名(小写)
    pub exe: Option<String>,
    /// 系统处于全屏 Direct3D 或放映模式
    pub fullscreen: bool,
    pub class: String,
}

pub(crate) fn select_filter(kind: &str, scene: &Scene, cfg: &SelectConfig) -> Result<(), &'static str> {
    let on = match kind {
        "double" => cfg.double,
        "drag" => cfg.drag,
        _ => true,
    };
    if !on {
        return Err("disabled");
    }
    if scene.own {
        return Err("own");
    }
    if let Some(exe) = &scene.exe
        && cfg.excluded.iter().any(|e| e.eq_ignore_ascii_case(exe))
    {
        return Err("excluded");
    }
    if scene.fullscreen {
        return Err("fullscreen");
    }
    Ok(())
}

// ---------------- 拿选中的文字(A-09 ~ A-15) ----------------

/// UI 自动化和现场的查询
pub(crate) trait SelectionSource {
    fn uia_selection(&self, at: Option<(i32, i32)>, timeout: Duration) -> UiaResult;
    fn foreground_class(&self) -> String;
    fn modifiers_down(&self) -> bool;
}

/// 剪贴板
pub(crate) trait ClipboardStore {
    fn sequence(&self) -> u32;
    fn save_all(&self) -> Result<Saved, Unsaveable>;
    fn restore(&self, saved: &Saved) -> Result<(), String>;
    fn read_text(&self) -> Result<Option<String>, Busy>;
}

/// 发按键
pub(crate) trait KeyInput {
    fn send_copy(&self) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadOptions {
    /// 用 UI 自动化(调试选项 `select_uia` 为假时跳过)
    pub uia: bool,
    pub copy_fallback: bool,
    pub at: Option<(i32, i32)>,
    pub uia_timeout: Duration,
    pub copy_wait: Duration,
}

impl ReadOptions {
    pub fn new(uia: bool, copy_fallback: bool, at: Option<(i32, i32)>) -> Self {
        Self { uia, copy_fallback, at, uia_timeout: UIA_TIMEOUT, copy_wait: COPY_WAIT }
    }
}

/// 拿文字的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read {
    /// 拿到了;`method` 为 `uia` 或 `copy`
    Text { text: String, method: &'static str },
    /// 不处理,附原因名
    Ignored(&'static str),
}

/// 模拟复制之后恢复剪贴板的情况
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Restore {
    /// 没有模拟复制
    NotNeeded,
    Restored,
    /// 读完之后剪贴板又被别人改了,不恢复(A-14)
    Skipped,
    Failed,
}

pub(crate) fn read_selection(
    src: &dyn SelectionSource,
    clip: &dyn ClipboardStore,
    input: &dyn KeyInput,
    opts: ReadOptions,
) -> (Read, Restore) {
    let mut reason = "no_uia";
    if opts.uia {
        match src.uia_selection(opts.at, opts.uia_timeout) {
            UiaResult::Text(t) => return (Read::Text { text: t, method: "uia" }, Restore::NotNeeded),
            UiaResult::Password => return (Read::Ignored("password"), Restore::NotNeeded),
            UiaResult::Empty => return (Read::Ignored("no_selection"), Restore::NotNeeded),
            UiaResult::Timeout => reason = "uia_timeout",
            UiaResult::Unsupported | UiaResult::Error(_) => reason = "no_uia",
        }
    }
    if !opts.copy_fallback {
        return (Read::Ignored(reason), Restore::NotNeeded);
    }
    copy_and_restore(src, clip, input, opts)
}

/// 模拟复制(A-12 ~ A-15):保存 → 记序号 → 发 Ctrl+C → 等序号变化 → 读文本 → 恢复
pub(crate) fn copy_and_restore(
    src: &dyn SelectionSource,
    clip: &dyn ClipboardStore,
    input: &dyn KeyInput,
    opts: ReadOptions,
) -> (Read, Restore) {
    if ::platform::window_info::is_console_class(&src.foreground_class()) {
        return (Read::Ignored("console"), Restore::NotNeeded);
    }
    if src.modifiers_down() {
        return (Read::Ignored("modifiers"), Restore::NotNeeded);
    }
    let saved = match clip.save_all() {
        Ok(s) => s,
        Err(_) => return (Read::Ignored("clipboard_unsaveable"), Restore::NotNeeded),
    };
    let before = clip.sequence();
    if input.send_copy().is_err() {
        return (Read::Ignored("copy_failed"), Restore::NotNeeded);
    }
    let start = Instant::now();
    let copied = loop {
        let s = clip.sequence();
        if s != before {
            break s;
        }
        if start.elapsed() >= opts.copy_wait {
            // 剪贴板没被动过,不用恢复(A-13)
            return (Read::Ignored("unchanged"), Restore::NotNeeded);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let text = clip.read_text();
    // 我们复制之后、恢复之前又变了:别人(或用户)复制了新东西,不覆盖(A-14)
    let restore = if clip.sequence() != copied {
        Restore::Skipped
    } else if clip.restore(&saved).is_ok() {
        Restore::Restored
    } else {
        Restore::Failed
    };
    let read = match text {
        Ok(Some(t)) => Read::Text { text: t, method: "copy" },
        Ok(None) => Read::Ignored("no_text"),
        Err(_) => Read::Ignored("busy"),
    };
    (read, restore)
}

/// 清理之后的判断(A-16):`clean_selection`;不含任何字母 → `no_letter`;
/// 超过 3 个词而没有可用的翻译引擎 → `no_translator`
pub(crate) fn after_clean(text: &str, has_translator: bool) -> Result<Selection, &'static str> {
    // 先看原文:`---` 这种清理之后什么都不剩的,也算"不含字母"
    if !text.trim().is_empty() && !text.chars().any(char::is_alphabetic) {
        return Err("no_letter");
    }
    let s = clean_selection(text).ok_or("empty")?;
    if matches!(s, Selection::Translate(_)) && !has_translator {
        return Err("no_translator");
    }
    Ok(s)
}

// ---------------- 小图标和划词框的关闭(A-18、A-19) ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// 图标的位置(A-18):松开鼠标处右下方 8 像素,整个在可用区域内
pub(crate) fn icon_position(up: (i32, i32), size: i32, offset: i32, work: Rect) -> (i32, i32) {
    let x = (up.0 + offset).min(work.right - size).max(work.left);
    let y = (up.1 + offset).min(work.bottom - size).max(work.top);
    (x, y)
}

/// 关闭判断用到的一个取词框的情况
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenPopup {
    pub id: u64,
    pub shown: bool,
    pub pinned: bool,
    /// 划词框、还没被点过(不抢焦点的状态)
    pub waiting: bool,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UserInput {
    MouseDown((i32, i32)),
    Key,
}

/// 鼠标在所有框和图标之外按下、或按了键:关掉未固定、还没被点过的划词框(A-19)
pub(crate) fn popups_to_close_on_input(popups: &[OpenPopup], icon: Option<Rect>, input: UserInput) -> Vec<u64> {
    if let UserInput::MouseDown(at) = input
        && (popups.iter().any(|p| p.shown && p.rect.contains(at)) || icon.is_some_and(|r| r.contains(at)))
    {
        return Vec::new();
    }
    popups.iter().filter(|p| p.shown && !p.pinned && p.waiting).map(|p| p.id).collect()
}

/// 图标该不该因为这个输入消失(A-18):别处按下鼠标、滚轮、按键都消失;在图标上按下不消失
pub(crate) fn icon_dismissed_by(icon: Rect, input: UserInput) -> bool {
    match input {
        UserInput::MouseDown(at) => !icon.contains(at),
        UserInput::Key => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A-05:三档的取值
    #[test]
    fn a05_sensitivity() {
        assert_eq!(Sensitivity::from_setting("low"), Sensitivity::Low);
        assert_eq!(Sensitivity::from_setting("medium"), Sensitivity::Medium);
        assert_eq!(Sensitivity::from_setting("high"), Sensitivity::High);
        assert_eq!(Sensitivity::from_setting("crazy"), Sensitivity::Low, "不认识的按低");
        let table: Vec<_> = Sensitivity::ALL.iter().map(|s| (s.popout(), s.min_drag(), s.wait().as_millis())).collect();
        assert_eq!(table, [(Popout::IconClick, 20, 300), (Popout::IconHover, 10, 300), (Popout::Direct, 5, 300)]);
        for s in Sensitivity::ALL {
            assert_eq!(Sensitivity::from_setting(s.slug()), s);
            assert!(!s.hint().is_empty());
        }
    }

    fn cfg() -> SelectConfig {
        SelectConfig { double: true, drag: true, sensitivity: Sensitivity::Low, copy_fallback: true, excluded: vec!["notepad.exe".into()] }
    }

    /// A-07、A-08:不处理的情况
    #[test]
    fn a07_a08_filter() {
        let ok = Scene { exe: Some("chrome.exe".into()), ..Default::default() };
        assert_eq!(select_filter("double", &ok, &cfg()), Ok(()));
        let off = SelectConfig { double: false, ..cfg() };
        assert_eq!(select_filter("double", &ok, &off), Err("disabled"));
        assert_eq!(select_filter("drag", &ok, &off), Ok(()));
        let off = SelectConfig { drag: false, ..cfg() };
        assert_eq!(select_filter("drag", &ok, &off), Err("disabled"));
        assert!(!SelectConfig { double: false, drag: false, ..cfg() }.hook_needed());
        assert_eq!(select_filter("double", &Scene { own: true, ..ok.clone() }, &cfg()), Err("own"));
        assert_eq!(select_filter("double", &Scene { exe: Some("NOTEPAD.EXE".into()), ..ok.clone() }, &cfg()), Err("excluded"));
        assert_eq!(select_filter("drag", &Scene { fullscreen: true, ..ok }, &cfg()), Err("fullscreen"));
    }

    /// 排除列表的输入
    #[test]
    fn excluded_input() {
        assert_eq!(normalize_exe("  Code "), Some("code.exe".into()));
        assert_eq!(normalize_exe("EXCEL.EXE"), Some("excel.exe".into()));
        assert_eq!(normalize_exe("  "), None);
        assert_eq!(normalize_exe("C:\\x\\a.exe"), None);
        let mut l = Vec::new();
        assert_eq!(add_excluded(&mut l, "code"), Ok("code.exe".into()));
        assert_eq!(add_excluded(&mut l, "CODE.exe"), Err("已经在列表里"));
        for i in 0..49 {
            add_excluded(&mut l, &format!("p{i}")).unwrap();
        }
        assert_eq!(add_excluded(&mut l, "one-more"), Err("最多 50 个"));
    }

    // ---- 假的实现:记下每个接口被调用了几次 ----

    struct FakeSrc {
        uia: UiaResult,
        class: String,
        modifiers: bool,
        uia_calls: Cell<u32>,
    }

    impl FakeSrc {
        fn new(uia: UiaResult) -> Self {
            Self { uia, class: "Notepad".into(), modifiers: false, uia_calls: Cell::new(0) }
        }
    }

    impl SelectionSource for FakeSrc {
        fn uia_selection(&self, _: Option<(i32, i32)>, _: Duration) -> UiaResult {
            self.uia_calls.set(self.uia_calls.get() + 1);
            self.uia.clone()
        }
        fn foreground_class(&self) -> String {
            self.class.clone()
        }
        fn modifiers_down(&self) -> bool {
            self.modifiers
        }
    }

    /// 假剪贴板:`send_copy` 之后序号加 1、内容换成 `copied`;`bump_after_read` 时读完之后序号再变
    struct FakeClip {
        seq: Cell<u32>,
        content: RefCell<Saved>,
        copied: Option<String>,
        unsaveable: bool,
        bump_after_read: bool,
        reads: Cell<u32>,
        writes: Cell<u32>,
        seq_calls: Cell<u32>,
        saves: Cell<u32>,
    }

    impl FakeClip {
        fn new(content: Saved, copied: Option<&str>) -> Self {
            Self {
                seq: Cell::new(7),
                content: RefCell::new(content),
                copied: copied.map(str::to_string),
                unsaveable: false,
                bump_after_read: false,
                reads: Cell::new(0),
                writes: Cell::new(0),
                seq_calls: Cell::new(0),
                saves: Cell::new(0),
            }
        }
        fn touched(&self) -> u32 {
            self.reads.get() + self.writes.get() + self.seq_calls.get() + self.saves.get()
        }
    }

    impl ClipboardStore for FakeClip {
        fn sequence(&self) -> u32 {
            self.seq_calls.set(self.seq_calls.get() + 1);
            self.seq.get()
        }
        fn save_all(&self) -> Result<Saved, Unsaveable> {
            self.saves.set(self.saves.get() + 1);
            if self.unsaveable { Err(Unsaveable::TooBig(1 << 30)) } else { Ok(self.content.borrow().clone()) }
        }
        fn restore(&self, saved: &Saved) -> Result<(), String> {
            self.writes.set(self.writes.get() + 1);
            *self.content.borrow_mut() = saved.clone();
            Ok(())
        }
        fn read_text(&self) -> Result<Option<String>, Busy> {
            self.reads.set(self.reads.get() + 1);
            if self.bump_after_read {
                self.seq.set(self.seq.get() + 1);
            }
            Ok(self.content.borrow().formats.iter().find(|f| f.0 == 13).map(|f| String::from_utf8_lossy(&f.1).to_string()))
        }
    }

    struct FakeKeys<'a> {
        clip: &'a FakeClip,
        sent: Cell<u32>,
    }

    impl KeyInput for FakeKeys<'_> {
        fn send_copy(&self) -> Result<(), String> {
            self.sent.set(self.sent.get() + 1);
            if let Some(t) = &self.clip.copied {
                self.clip.seq.set(self.clip.seq.get() + 1);
                *self.clip.content.borrow_mut() = Saved { formats: vec![(13, t.as_bytes().to_vec())] };
            }
            Ok(())
        }
    }

    fn original() -> Saved {
        Saved { formats: vec![(13, b"ORIGINAL".to_vec()), (8, vec![1, 2, 3, 4]), (0xC0DE, vec![9; 100])] }
    }

    fn opts() -> ReadOptions {
        ReadOptions { uia: true, copy_fallback: true, at: Some((1, 2)), uia_timeout: UIA_TIMEOUT, copy_wait: Duration::from_millis(50) }
    }

    /// A-09:UI 自动化读到了:剪贴板一次都没碰,没发按键
    #[test]
    fn a09_uia_no_clipboard() {
        let src = FakeSrc::new(UiaResult::Text("serendipity".into()));
        let clip = FakeClip::new(original(), Some("x"));
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        let (r, restore) = read_selection(&src, &clip, &keys, opts());
        assert_eq!(r, Read::Text { text: "serendipity".into(), method: "uia" });
        assert_eq!(restore, Restore::NotNeeded);
        assert_eq!((clip.touched(), keys.sent.get()), (0, 0));
    }

    /// A-10、A-11:密码框;不支持、超时、没有选中
    #[test]
    fn a10_a11_uia_cases() {
        let run = |uia: UiaResult, copy: bool| {
            let src = FakeSrc::new(uia);
            let clip = FakeClip::new(original(), Some("copied"));
            let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
            let r = read_selection(&src, &clip, &keys, ReadOptions { copy_fallback: copy, ..opts() });
            (r.0, keys.sent.get())
        };
        assert_eq!(run(UiaResult::Password, true), (Read::Ignored("password"), 0));
        assert_eq!(run(UiaResult::Empty, true), (Read::Ignored("no_selection"), 0));
        assert_eq!(run(UiaResult::Unsupported, false), (Read::Ignored("no_uia"), 0));
        assert_eq!(run(UiaResult::Timeout, false), (Read::Ignored("uia_timeout"), 0));
        assert_eq!(run(UiaResult::Unsupported, true), (Read::Text { text: "copied".into(), method: "copy" }, 1));
        assert_eq!(run(UiaResult::Timeout, true), (Read::Text { text: "copied".into(), method: "copy" }, 1));
    }

    /// A-12:命令行窗口、修饰键、存不下 → 不复制
    #[test]
    fn a12_preconditions() {
        let run = |class: &str, modifiers: bool, unsaveable: bool| {
            let src = FakeSrc { class: class.into(), modifiers, ..FakeSrc::new(UiaResult::Unsupported) };
            let mut clip = FakeClip::new(original(), Some("x"));
            clip.unsaveable = unsaveable;
            let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
            let r = read_selection(&src, &clip, &keys, opts()).0;
            (r, keys.sent.get())
        };
        for c in ::platform::window_info::CONSOLE_CLASSES {
            assert_eq!(run(c, false, false), (Read::Ignored("console"), 0), "{c}");
        }
        assert_eq!(run("Notepad", true, false), (Read::Ignored("modifiers"), 0));
        assert_eq!(run("Notepad", false, true), (Read::Ignored("clipboard_unsaveable"), 0));
    }

    /// A-13、A-14、A-15:复制的过程和恢复
    #[test]
    fn a13_a15_copy_and_restore() {
        // 正常:读到文字,三种格式逐字节恢复
        let src = FakeSrc::new(UiaResult::Unsupported);
        let clip = FakeClip::new(original(), Some("serendipity"));
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        let (r, restore) = read_selection(&src, &clip, &keys, opts());
        assert_eq!(r, Read::Text { text: "serendipity".into(), method: "copy" });
        assert_eq!(restore, Restore::Restored);
        assert_eq!(*clip.content.borrow(), original());
        // 序号没变:不处理、不恢复
        let clip = FakeClip::new(original(), None);
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        let (r, restore) = read_selection(&src, &clip, &keys, opts());
        assert_eq!((r, restore, clip.writes.get()), (Read::Ignored("unchanged"), Restore::NotNeeded, 0));
        // 变了但没有文本:不处理,照样恢复
        let clip = FakeClip::new(original(), Some("x"));
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        struct NoText<'a>(FakeKeys<'a>);
        impl KeyInput for NoText<'_> {
            fn send_copy(&self) -> Result<(), String> {
                let c = self.0.clip;
                c.seq.set(c.seq.get() + 1);
                *c.content.borrow_mut() = Saved { formats: vec![(8, vec![0; 4])] };
                Ok(())
            }
        }
        let (r, restore) = read_selection(&src, &clip, &NoText(keys), opts());
        assert_eq!((r, restore), (Read::Ignored("no_text"), Restore::Restored));
        assert_eq!(*clip.content.borrow(), original());
        // 读完之后又被改了:不恢复(A-14)
        let mut clip = FakeClip::new(original(), Some("x"));
        clip.bump_after_read = true;
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        let (_, restore) = read_selection(&src, &clip, &keys, opts());
        assert_eq!((restore, clip.writes.get()), (Restore::Skipped, 0));
        // 原来是空的:恢复成空(A-15)
        let clip = FakeClip::new(Saved::default(), Some("word"));
        let keys = FakeKeys { clip: &clip, sent: Cell::new(0) };
        let (r, restore) = read_selection(&src, &clip, &keys, opts());
        assert_eq!((r, restore), (Read::Text { text: "word".into(), method: "copy" }, Restore::Restored));
        assert!(clip.content.borrow().formats.is_empty());
    }

    /// A-16:清理之后
    #[test]
    fn a16_after_clean() {
        assert_eq!(after_clean("  “Serendipity,” ", false), Ok(Selection::Lookup("Serendipity".into())));
        assert_eq!(after_clean("2026", true), Err("no_letter"));
        assert_eq!(after_clean("---", true), Err("no_letter"));
        assert_eq!(after_clean("the quick brown fox", false), Err("no_translator"));
        assert!(matches!(after_clean("the quick brown fox", true), Ok(Selection::Translate(_))));
        assert_eq!(after_clean("été", false), Ok(Selection::Lookup("été".into())), "各种文字的字母都算");
        assert_eq!(after_clean("  ", true), Err("empty"));
    }

    fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect { left: l, top: t, right: r, bottom: b }
    }

    /// A-18:图标的位置和消失
    #[test]
    fn a18_icon() {
        let work = rect(0, 0, 1920, 1040);
        assert_eq!(icon_position((100, 200), 33, 12, work), (112, 212));
        assert_eq!(icon_position((1915, 1035), 33, 12, work), (1887, 1007), "整个在可用区域内");
        let icon = rect(112, 212, 145, 245);
        assert!(!icon_dismissed_by(icon, UserInput::MouseDown((120, 220))));
        assert!(icon_dismissed_by(icon, UserInput::MouseDown((10, 10))));
        assert!(icon_dismissed_by(icon, UserInput::Key));
    }

    /// A-19:划词框的关闭
    #[test]
    fn a19_close_on_input() {
        let p = |id, pinned, waiting, r| OpenPopup { id, shown: true, pinned, waiting, rect: r };
        let list = [
            p(1, false, true, rect(0, 0, 100, 100)),
            p(2, true, true, rect(200, 0, 300, 100)),
            p(3, false, false, rect(400, 0, 500, 100)),
            p(4, false, true, rect(600, 0, 700, 100)),
        ];
        assert_eq!(popups_to_close_on_input(&list, None, UserInput::MouseDown((150, 150))), [1, 4], "框外:未固定、没被点过的关");
        assert!(popups_to_close_on_input(&list, None, UserInput::MouseDown((50, 50))).is_empty(), "在某个框里:一个都不关");
        assert!(popups_to_close_on_input(&list, Some(rect(150, 150, 170, 170)), UserInput::MouseDown((160, 160))).is_empty(), "在图标上");
        assert_eq!(popups_to_close_on_input(&list, None, UserInput::Key), [1, 4]);
        let hidden = [OpenPopup { shown: false, ..list[0] }];
        assert!(popups_to_close_on_input(&hidden, None, UserInput::Key).is_empty());
    }
}
