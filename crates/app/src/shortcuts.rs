//! 快捷键表(第 10 阶段 D5):动作、默认组合、规则、冲突、与设置文件互转。
//!
//! 程序内的快捷键不用 gpui 的全局绑定:主窗口在按键的捕获阶段按这张表派发(小验证 X4 的退路,
//! 也避免 `clear_key_bindings` 把输入框自己的编辑键一起清掉);词条区(WebView)里的按键由页面脚本
//! 按同一张表转发(K-09)。取词组合键是全局的,由 `RegisterHotKey` 注册。

use std::collections::BTreeMap;

/// 一个组合键。`key` 用 gpui 的写法(小写,如 `d`、`4`、`left`、`f5`)。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: String,
}

const NAMED: [&str; 17] = [
    "left", "right", "up", "down", "home", "end", "pageup", "pagedown", "insert", "delete", "backspace", "enter",
    "tab", "space", "escape", "capslock", "menu",
];
const PUNCT: [&str; 11] = ["-", "=", "[", "]", "\\", ";", "'", ",", ".", "/", "`"];

fn is_fkey(k: &str) -> bool {
    k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
}

fn is_letter_or_digit(k: &str) -> bool {
    k.len() == 1 && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn known_key(k: &str) -> bool {
    is_letter_or_digit(k) || is_fkey(k) || NAMED.contains(&k) || PUNCT.contains(&k)
}

fn is_modifier_name(k: &str) -> bool {
    matches!(k, "control" | "ctrl" | "alt" | "shift" | "platform" | "win" | "super" | "cmd" | "meta")
}

impl Combo {
    /// 从设置文件里的写法读入(`ctrl-shift-4`、`alt-left`)。不认识时返回错误。
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim().to_ascii_lowercase();
        if s.is_empty() {
            return Err("空的组合键".into());
        }
        // 最后一段是键;键本身可能是 `-`(写成 `ctrl--`)
        let (mods, key) = match s.strip_suffix("--") {
            Some(rest) => (rest, "-".to_string()),
            None => match s.rsplit_once('-') {
                Some((m, k)) => (m, k.to_string()),
                None => ("", s.clone()),
            },
        };
        let mut c = Combo { ctrl: false, alt: false, shift: false, win: false, key };
        for m in mods.split('-').filter(|m| !m.is_empty()) {
            match m {
                "ctrl" | "control" => c.ctrl = true,
                "alt" => c.alt = true,
                "shift" => c.shift = true,
                "win" | "super" | "platform" | "cmd" | "meta" => c.win = true,
                _ => return Err(format!("不认识的修饰键 `{m}`")),
            }
        }
        if !known_key(&c.key) {
            return Err(format!("不认识的键 `{}`", c.key));
        }
        Ok(c)
    }

    /// 按键事件(gpui 的修饰键和键名)→ 组合键;只按了修饰键时为 None
    pub fn from_parts(ctrl: bool, alt: bool, shift: bool, win: bool, key: &str) -> Option<Self> {
        let key = key.to_ascii_lowercase();
        if key.is_empty() || is_modifier_name(&key) {
            return None;
        }
        Some(Combo { ctrl, alt, shift, win, key })
    }

    /// 设置文件里的写法:修饰键顺序固定为 Ctrl、Alt、Shift(、Win)
    pub fn to_gpui(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "ctrl-"), (self.alt, "alt-"), (self.shift, "shift-"), (self.win, "win-")] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(&self.key);
        s
    }

    /// 界面上的写法:`Ctrl+Shift+4`、`Alt+←`
    pub fn display(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.win, "Win+")] {
            if on {
                s.push_str(name);
            }
        }
        let k = self.key.as_str();
        let shown = match k {
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            "home" => "Home".to_string(),
            "end" => "End".to_string(),
            "pageup" => "PageUp".to_string(),
            "pagedown" => "PageDown".to_string(),
            "insert" => "Insert".to_string(),
            "delete" => "Delete".to_string(),
            "backspace" => "Backspace".to_string(),
            "enter" => "Enter".to_string(),
            "tab" => "Tab".to_string(),
            "space" => "Space".to_string(),
            "escape" => "Esc".to_string(),
            "capslock" => "CapsLock".to_string(),
            "menu" => "Menu".to_string(),
            _ => k.to_uppercase(),
        };
        s.push_str(&shown);
        s
    }

    fn modifier_count(&self) -> usize {
        [self.ctrl, self.alt, self.shift].into_iter().filter(|b| *b).count()
    }
}

/// 动作(顺序即设置页的顺序)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Act {
    FocusSearch,
    ToggleTranslate,
    GoBack,
    GoForward,
    ShowCandidates,
    ShowHistory,
    ShowVocab,
    OpenVocabPage,
    ToggleStar,
    CaptureHotkey,
    AiCorrect,
}

pub(crate) struct ActionInfo {
    pub act: Act,
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub defaults: [Option<&'static str>; 2],
    /// 全局的(取词组合键),只有一格
    pub global: bool,
}

pub(crate) const ACTIONS: [ActionInfo; 11] = [
    ActionInfo {
        act: Act::FocusSearch,
        id: "focus_search",
        name: "聚焦搜索框",
        desc: "把光标放进左上角的搜索框,直接打字查词",
        defaults: [Some("ctrl-k"), Some("ctrl-l")],
        global: false,
    },
    ActionInfo {
        act: Act::ToggleTranslate,
        id: "toggle_translate",
        name: "查词 / 翻译",
        desc: "在查词页和翻译页之间切换;在设置页、生词本页里按它进入翻译页",
        defaults: [Some("ctrl-t"), None],
        global: false,
    },
    ActionInfo {
        act: Act::GoBack,
        id: "go_back",
        name: "后退",
        desc: "回到上一个查过的词",
        defaults: [Some("alt-left"), None],
        global: false,
    },
    ActionInfo {
        act: Act::GoForward,
        id: "go_forward",
        name: "前进",
        desc: "后退之后,再往前走一个",
        defaults: [Some("alt-right"), None],
        global: false,
    },
    ActionInfo {
        act: Act::ShowCandidates,
        id: "show_candidates",
        name: "侧栏:候选词",
        desc: "左边列表显示和输入相近的词",
        defaults: [Some("ctrl-1"), None],
        global: false,
    },
    ActionInfo {
        act: Act::ShowHistory,
        id: "show_history",
        name: "侧栏:查词历史",
        desc: "左边列表显示查过的词",
        defaults: [Some("ctrl-2"), None],
        global: false,
    },
    ActionInfo {
        act: Act::ShowVocab,
        id: "show_vocab",
        name: "侧栏:生词本",
        desc: "左边列表显示当前生词本里的词",
        defaults: [Some("ctrl-3"), None],
        global: false,
    },
    ActionInfo {
        act: Act::OpenVocabPage,
        id: "open_vocab_page",
        name: "打开生词本页",
        desc: "打开整页的生词本,可以翻页、排序、批量删除",
        defaults: [Some("ctrl-4"), None],
        global: false,
    },
    ActionInfo {
        act: Act::ToggleStar,
        id: "toggle_star",
        name: "加入 / 移出生词本",
        desc: "把正在看的词加入当前生词本;已加入的再按一次移出(和星标按钮一样)",
        defaults: [Some("ctrl-d"), None],
        global: false,
    },
    ActionInfo {
        act: Act::CaptureHotkey,
        id: "capture_hotkey",
        name: "取词组合键",
        desc: "在任何程序里选中文字后按它,弹出取词框查这段文字",
        defaults: [None, None],
        global: true,
    },
    ActionInfo {
        act: Act::AiCorrect,
        id: "ai_correct",
        name: "AI 改句(组合键)",
        desc: "除了 Alt+C+C 之外,另设一个触发 AI 改句的组合键(可选)",
        defaults: [None, None],
        global: true,
    },
];

/// 第 10 阶段之后新加的动作(A-11)
const NEWER_ACTIONS: [Act; 1] = [Act::ToggleTranslate];

impl Act {
    pub fn info(self) -> &'static ActionInfo {
        &ACTIONS[self as usize]
    }

    pub fn from_id(id: &str) -> Option<Self> {
        ACTIONS.iter().find(|a| a.id == id).map(|a| a.act)
    }

    fn default_slots(self) -> [Option<Combo>; 2] {
        self.info().defaults.map(|d| d.map(|s| Combo::parse(s).expect("默认值写法正确")))
    }
}

/// 保留的组合(A-21):系统和搜索框里的编辑键
fn reserved(c: &Combo) -> bool {
    let k = c.key.as_str();
    let plain_ctrl = c.ctrl && !c.alt && !c.win;
    if plain_ctrl && !c.shift && matches!(k, "c" | "x" | "v" | "a" | "z" | "y" | "escape" | "insert") {
        return true;
    }
    // Ctrl+Shift+Z 是重做
    if plain_ctrl && c.shift && k == "z" {
        return true;
    }
    // 搜索框里按词移动、删除(含加 Shift 的)
    if plain_ctrl && matches!(k, "backspace" | "delete" | "left" | "right" | "home" | "end") {
        return true;
    }
    if c.alt && !c.ctrl && !c.shift && matches!(k, "f4" | "space" | "tab") {
        return true;
    }
    false
}

/// 程序内快捷键的规则;不合规时给出说明(D5 表)
pub(crate) fn validate_app(c: &Combo) -> Result<(), String> {
    if c.win {
        return Err("不能使用 Win 键".into());
    }
    if reserved(c) {
        return Err(format!("{} 是系统或编辑用的快捷键,不能占用", c.display()));
    }
    if !c.ctrl && !c.alt && !is_fkey(&c.key) {
        return Err("要包含 Ctrl 或 Alt".into());
    }
    Ok(())
}

/// 取词组合键(全局)的规则
pub(crate) fn validate_hotkey(c: &Combo) -> Result<(), String> {
    if c.win {
        return Err("不能使用 Win 键".into());
    }
    if c.modifier_count() < 2 {
        return Err("取词组合键至少要有两个修饰键,如 Ctrl+Alt+Q".into());
    }
    if !(is_letter_or_digit(&c.key) || is_fkey(&c.key) && c.key.len() <= 3 && c.key[1..].parse::<u8>().unwrap_or(99) <= 12)
    {
        return Err("取词组合键要用字母、数字或 F1 ~ F12".into());
    }
    if reserved(c) {
        return Err(format!("{} 是系统或编辑用的快捷键,不能占用", c.display()));
    }
    Ok(())
}

fn validate(act: Act, c: &Combo) -> Result<(), String> {
    if act.info().global { validate_hotkey(c) } else { validate_app(c) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetError {
    /// 不合规,附说明
    Invalid(String),
    /// 已经属于另一个动作(或同一动作的另一格)
    Conflict { act: Act, slot: usize },
}

impl SetError {
    pub fn message(&self) -> String {
        match self {
            Self::Invalid(m) => m.clone(),
            Self::Conflict { act, .. } => format!("已用于「{}」", act.info().name),
        }
    }
}

/// 全部动作当前的组合键
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shortcuts {
    slots: Vec<[Option<Combo>; 2]>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self { slots: ACTIONS.iter().map(|a| a.act.default_slots()).collect() }
    }
}

impl Shortcuts {
    /// 从设置文件读入(A-24)。返回表和"有误、已用默认值"的动作名。
    pub fn from_settings(map: &BTreeMap<String, Vec<String>>) -> (Self, Vec<&'static str>) {
        let mut me = Self::default();
        let mut bad = Vec::new();
        for info in &ACTIONS {
            let Some(list) = map.get(info.id) else { continue };
            let parsed: Result<Vec<Combo>, String> = list.iter().map(|s| Combo::parse(s)).collect();
            let ok = parsed.and_then(|v| {
                if v.len() > if info.global { 1 } else { 2 } {
                    return Err("太多".into());
                }
                for c in &v {
                    validate(info.act, c)?;
                }
                if v.len() == 2 && v[0] == v[1] {
                    return Err("主、备相同".into());
                }
                Ok(v)
            });
            match ok {
                Ok(v) => {
                    let mut it = v.into_iter();
                    me.slots[info.act as usize] = [it.next(), it.next()];
                }
                Err(_) => bad.push(info.name),
            }
        }
        // 后来新加的动作(文件里没写)用的是默认值;默认值已被文件里写明的动作占用时让给对方,
        // 不算有误(第 12 阶段 A-11:升级时新动作的默认值不抢用户自己设的组合)
        for (i, info) in ACTIONS.iter().enumerate() {
            if map.contains_key(info.id) || !NEWER_ACTIONS.contains(&info.act) {
                continue;
            }
            for slot in 0..2 {
                let Some(c) = me.slots[i][slot].clone() else { continue };
                if me.owner_excluding(&c, i, slot).is_some_and(|(j, _)| map.contains_key(ACTIONS[j].id)) {
                    me.slots[i][slot] = None;
                }
            }
        }
        // 文件里两个动作用了同一个组合:后面的那个用默认值(默认值也冲突就清空)
        for (i, info) in ACTIONS.iter().enumerate() {
            for slot in 0..2 {
                let Some(c) = me.slots[i][slot].clone() else { continue };
                if me.owner_excluding(&c, i, slot).is_some_and(|(j, _)| j < i) {
                    if !bad.contains(&info.name) {
                        bad.push(info.name);
                    }
                    let d = info.act.default_slots()[slot].clone();
                    me.slots[i][slot] = d.filter(|d| me.owner_excluding(d, i, slot).is_none());
                }
            }
        }
        (me, bad)
    }

    /// 写回设置文件:只写与默认不同的动作(K-11)
    pub fn to_settings(&self) -> BTreeMap<String, Vec<String>> {
        ACTIONS
            .iter()
            .filter(|a| !self.is_default(a.act))
            .map(|a| (a.id.to_string(), self.slots[a.act as usize].iter().flatten().map(Combo::to_gpui).collect()))
            .collect()
    }

    pub fn get(&self, act: Act) -> &[Option<Combo>; 2] {
        &self.slots[act as usize]
    }

    pub fn is_default(&self, act: Act) -> bool {
        self.slots[act as usize] == act.default_slots()
    }

    fn owner_excluding(&self, c: &Combo, act_idx: usize, slot: usize) -> Option<(usize, usize)> {
        self.slots.iter().enumerate().find_map(|(i, s)| {
            s.iter().enumerate().find_map(|(j, x)| {
                (x.as_ref() == Some(c) && !(i == act_idx && j == slot)).then_some((i, j))
            })
        })
    }

    /// 这个组合现在属于哪个动作的哪一格
    pub fn owner(&self, c: &Combo) -> Option<(Act, usize)> {
        self.owner_excluding(c, usize::MAX, usize::MAX).map(|(i, j)| (ACTIONS[i].act, j))
    }

    /// 主窗口里按下的组合对应的程序内动作
    pub fn app_action(&self, c: &Combo) -> Option<Act> {
        self.owner(c).map(|(a, _)| a).filter(|a| !a.info().global)
    }

    /// 改一格(A-23)。`keys` 为 None 表示设为未设置。冲突时不改,除非 `replace`:对方那一格变为未设置。
    pub fn set(&mut self, act: Act, slot: usize, keys: Option<Combo>, replace: bool) -> Result<(), SetError> {
        if slot > 1 || (act.info().global && slot > 0) {
            return Err(SetError::Invalid("这个动作只有一个快捷键".into()));
        }
        if let Some(c) = &keys {
            validate(act, c).map_err(SetError::Invalid)?;
            if let Some((i, j)) = self.owner_excluding(c, act as usize, slot) {
                let other = ACTIONS[i].act;
                if other == act {
                    return Err(SetError::Invalid("和这个动作的另一个快捷键相同".into()));
                }
                if !replace {
                    return Err(SetError::Conflict { act: other, slot: j });
                }
                self.slots[i][j] = None;
            }
        }
        self.slots[act as usize][slot] = keys;
        Ok(())
    }

    /// 恢复一个动作的默认值。默认值被别的动作占着时,对方那一格变为未设置。
    pub fn reset(&mut self, act: Act) {
        let d = act.default_slots();
        for c in d.iter().flatten() {
            if let Some((i, j)) = self.owner_excluding(c, act as usize, usize::MAX)
                && ACTIONS[i].act != act
            {
                self.slots[i][j] = None;
            }
        }
        self.slots[act as usize] = d;
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// 词条区页面要转发的组合(程序内的全部,gpui 写法)
    pub fn page_keys(&self) -> Vec<String> {
        ACTIONS
            .iter()
            .filter(|a| !a.global)
            .flat_map(|a| self.slots[a.act as usize].iter().flatten().map(Combo::to_gpui))
            .collect()
    }

    /// 取词组合键
    pub fn hotkey(&self) -> Option<&Combo> {
        self.global(Act::CaptureHotkey)
    }

    /// 全局动作(取词组合键、AI 改句)的组合键
    pub fn global(&self, act: Act) -> Option<&Combo> {
        self.slots[act as usize][0].as_ref()
    }
}

/// 设置文件里有误时状态栏的说明(A-24)
pub(crate) fn notice(bad: &[&str]) -> Option<String> {
    (!bad.is_empty()).then(|| format!("快捷键设置有误,已用默认值:{}", bad.join("、")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage14_a11_ai_correct_action() {
        let info = Act::AiCorrect.info();
        assert_eq!((info.id, info.defaults, info.global), ("ai_correct", [None, None], true));
        let s = Shortcuts::default();
        assert!(s.global(Act::AiCorrect).is_none());
        assert!(s.to_settings().is_empty());
    }

    #[test]
    fn stage12_a10_toggle_translate() {
        let info = Act::ToggleTranslate.info();
        assert_eq!((info.id, info.name), ("toggle_translate", "查词 / 翻译"));
        assert_eq!(info.defaults, [Some("ctrl-t"), None]);
        assert_eq!(ACTIONS[1].act, Act::ToggleTranslate, "排在聚焦搜索框之后");
        for (i, a) in ACTIONS.iter().enumerate() {
            assert_eq!(a.act as usize, i);
        }
        let s = Shortcuts::default();
        assert!(s.page_keys().contains(&"ctrl-t".to_string()));
        assert_eq!(s.app_action(&Combo::parse("ctrl-t").unwrap()), Some(Act::ToggleTranslate));
        assert!(s.to_settings().is_empty());
    }

    #[test]
    fn stage12_a11_file_wins_over_new_default() {
        let map: BTreeMap<String, Vec<String>> = [("toggle_star".to_string(), vec!["ctrl-t".to_string()])].into();
        let (s, bad) = Shortcuts::from_settings(&map);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(s.get(Act::ToggleStar)[0], Some(Combo::parse("ctrl-t").unwrap()));
        assert_eq!(s.get(Act::ToggleTranslate), &[None, None]);
        assert_eq!(s.to_settings().get("toggle_translate"), Some(&vec![]));
    }

    fn c(s: &str) -> Combo {
        Combo::parse(s).unwrap()
    }

    /// A-20:写法互转,修饰键顺序固定,不认识的返回错误
    #[test]
    fn a20_notation() {
        for (g, ui) in [
            ("ctrl-d", "Ctrl+D"),
            ("alt-left", "Alt+←"),
            ("ctrl-shift-4", "Ctrl+Shift+4"),
            ("ctrl-alt-q", "Ctrl+Alt+Q"),
            ("f5", "F5"),
            ("ctrl-pageup", "Ctrl+PageUp"),
            ("ctrl--", "Ctrl+-"),
        ] {
            assert_eq!(c(g).to_gpui(), g);
            assert_eq!(c(g).display(), ui);
        }
        assert_eq!(c("shift-alt-ctrl-q").to_gpui(), "ctrl-alt-shift-q");
        assert_eq!(c("Ctrl-D").to_gpui(), "ctrl-d");
        for bad in ["", "ctrl-", "hyper-d", "ctrl-foo", "ctrl-shift"] {
            assert!(Combo::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Combo::from_parts(true, false, false, false, "control"), None);
        assert_eq!(Combo::from_parts(true, false, false, false, "D"), Some(c("ctrl-d")));
    }

    /// A-21:程序内快捷键的规则和说明
    #[test]
    fn a21_app_rules() {
        assert_eq!(validate_app(&c("d")), Err("要包含 Ctrl 或 Alt".into()));
        assert_eq!(validate_app(&c("shift-d")), Err("要包含 Ctrl 或 Alt".into()));
        assert_eq!(validate_app(&c("f5")), Ok(()));
        assert_eq!(validate_app(&c("win-d")), Err("不能使用 Win 键".into()));
        assert_eq!(validate_app(&c("ctrl-win-d")), Err("不能使用 Win 键".into()));
        for r in [
            "ctrl-c", "ctrl-x", "ctrl-v", "ctrl-a", "ctrl-z", "ctrl-y", "ctrl-shift-z", "alt-f4", "alt-space", "alt-tab",
            "ctrl-escape", "ctrl-backspace", "ctrl-delete", "ctrl-left", "ctrl-right", "ctrl-home", "ctrl-end",
            "ctrl-shift-left", "ctrl-shift-end",
        ] {
            let combo = c(r);
            assert_eq!(validate_app(&combo), Err(format!("{} 是系统或编辑用的快捷键,不能占用", combo.display())), "{r}");
        }
        for ok in ["ctrl-d", "ctrl-b", "alt-left", "ctrl-shift-c", "ctrl-alt-v", "ctrl-1", "alt-f5"] {
            assert_eq!(validate_app(&c(ok)), Ok(()), "{ok}");
        }
    }

    /// A-22:取词组合键的规则
    #[test]
    fn a22_hotkey_rules() {
        let two = "取词组合键至少要有两个修饰键,如 Ctrl+Alt+Q";
        assert_eq!(validate_hotkey(&c("ctrl-q")), Err(two.into()));
        assert_eq!(validate_hotkey(&c("q")), Err(two.into()));
        assert_eq!(validate_hotkey(&c("ctrl-alt-win-q")), Err("不能使用 Win 键".into()));
        assert!(validate_hotkey(&c("ctrl-alt-left")).is_err());
        assert!(validate_hotkey(&c("ctrl-alt-f13")).is_err());
        for ok in ["ctrl-alt-q", "ctrl-shift-1", "alt-shift-f9", "ctrl-alt-shift-z"] {
            assert_eq!(validate_hotkey(&c(ok)), Ok(()), "{ok}");
        }
        // 与程序内的相同 → 冲突
        let mut s = Shortcuts::default();
        s.set(Act::ToggleStar, 0, Some(c("ctrl-alt-d")), false).unwrap();
        assert_eq!(
            s.set(Act::CaptureHotkey, 0, Some(c("ctrl-alt-d")), false),
            Err(SetError::Conflict { act: Act::ToggleStar, slot: 0 })
        );
        assert_eq!(SetError::Conflict { act: Act::ToggleStar, slot: 0 }.message(), "已用于「加入 / 移出生词本」");
        assert!(s.set(Act::CaptureHotkey, 1, Some(c("ctrl-alt-q")), false).is_err());
    }

    /// A-23:冲突、替换、主备相同
    #[test]
    fn a23_conflicts() {
        let mut s = Shortcuts::default();
        let before = s.clone();
        assert_eq!(
            s.set(Act::ToggleStar, 0, Some(c("ctrl-1")), false),
            Err(SetError::Conflict { act: Act::ShowCandidates, slot: 0 })
        );
        assert_eq!(s, before);
        s.set(Act::ToggleStar, 0, Some(c("ctrl-1")), true).unwrap();
        assert_eq!(s.get(Act::ShowCandidates)[0], None);
        assert_eq!(s.app_action(&c("ctrl-1")), Some(Act::ToggleStar));
        assert_eq!(s.app_action(&c("ctrl-d")), None);
        assert!(matches!(s.set(Act::FocusSearch, 1, Some(c("ctrl-k")), true), Err(SetError::Invalid(_))));
        // 设回自己原来的值不算冲突
        s.set(Act::FocusSearch, 0, Some(c("ctrl-k")), false).unwrap();
        // 清空
        s.set(Act::FocusSearch, 1, None, false).unwrap();
        assert_eq!(s.app_action(&c("ctrl-l")), None);
        // 取词组合键不由主窗口派发
        s.set(Act::CaptureHotkey, 0, Some(c("ctrl-alt-q")), false).unwrap();
        assert_eq!(s.owner(&c("ctrl-alt-q")), Some((Act::CaptureHotkey, 0)));
        assert_eq!(s.app_action(&c("ctrl-alt-q")), None);
        assert_eq!(s.hotkey(), Some(&c("ctrl-alt-q")));
        // 恢复默认:默认值被别人占着时,对方让出来
        s.reset(Act::ShowCandidates);
        assert_eq!(s.get(Act::ShowCandidates)[0], Some(c("ctrl-1")));
        assert_eq!(s.get(Act::ToggleStar)[0], None);
        s.reset_all();
        assert_eq!(s, Shortcuts::default());
    }

    /// A-24:设置文件的读写
    #[test]
    fn a24_settings_file() {
        let m = |pairs: &[(&str, &[&str])]| -> BTreeMap<String, Vec<String>> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect())).collect()
        };
        let (s, bad) = Shortcuts::from_settings(&BTreeMap::new());
        assert_eq!(s, Shortcuts::default());
        assert!(bad.is_empty() && notice(&bad).is_none());
        assert!(s.to_settings().is_empty());

        let (s, bad) = Shortcuts::from_settings(&m(&[
            ("toggle_star", &["ctrl-b"]),
            ("no_such_action", &["ctrl-q"]),
            ("go_back", &["ctrl-what"]),
            ("go_forward", &["ctrl-c"]),
            ("show_vocab", &[]),
        ]));
        assert_eq!(s.get(Act::ToggleStar)[0], Some(c("ctrl-b")));
        assert_eq!(s.get(Act::GoBack), &Act::GoBack.default_slots());
        assert_eq!(s.get(Act::GoForward), &Act::GoForward.default_slots());
        assert_eq!(s.get(Act::ShowVocab), &[None, None]);
        assert_eq!(bad, vec!["后退", "前进"]);
        assert_eq!(notice(&bad).unwrap(), "快捷键设置有误,已用默认值:后退、前进");
        let back = s.to_settings();
        assert_eq!(back, m(&[("show_vocab", &[]), ("toggle_star", &["ctrl-b"])]));

        // 两个动作用了同一个组合:后面的用默认值
        let (s, bad) = Shortcuts::from_settings(&m(&[("toggle_star", &["ctrl-1"])]));
        assert_eq!(s.get(Act::ShowCandidates)[0], Some(c("ctrl-1")));
        assert_eq!(s.get(Act::ToggleStar)[0], Some(c("ctrl-d")));
        assert_eq!(bad, vec!["加入 / 移出生词本"]);

        // 页面要转发的键:程序内的全部
        let keys = Shortcuts::default().page_keys();
        assert_eq!(keys, ["ctrl-k", "ctrl-l", "ctrl-t", "alt-left", "alt-right", "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-d"]);
    }

    #[test]
    fn every_action_has_text() {
        for (i, a) in ACTIONS.iter().enumerate() {
            assert_eq!(a.act as usize, i);
            assert!(!a.name.is_empty() && !a.desc.is_empty());
            assert_eq!(Act::from_id(a.id), Some(a.act));
        }
    }
}
