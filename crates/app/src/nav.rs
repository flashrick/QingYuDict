//! 主窗口的查词导航:候选词、当前词、历史记录。
//!
//! 不依赖 gpui,可以在没有窗口的情况下测试(架构文档 7.5.7)。
//! 窗口只负责把用户操作交给 [`Nav`],再按它返回的 [`Lookup`] 发起查询。

/// 查词历史。`pos` 是"当前所在的那一条之后"的位置:`items[pos - 1]` 是当前这一条,
/// `pos == 0` 表示还没有记录。
#[derive(Debug, Default)]
pub struct History {
    items: Vec<String>,
    pos: usize,
}

impl History {
    /// 记入一个词:丢掉当前位置之后的前进记录;与最后一条相同则不重复加。
    pub fn record(&mut self, word: &str) {
        self.items.truncate(self.pos);
        if self.items.last().map(String::as_str) != Some(word) {
            self.items.push(word.to_string());
        }
        self.pos = self.items.len();
    }

    fn step(&mut self, delta: isize) -> Option<String> {
        let target = self.target(delta)?;
        self.pos = target + 1;
        Some(self.items[target].clone())
    }

    fn target(&self, delta: isize) -> Option<usize> {
        let target = (self.pos as isize - 1).checked_add(delta)?;
        (target >= 0 && (target as usize) < self.items.len()).then_some(target as usize)
    }

    /// 当前这一条在 [`History::items`] 里的下标;还没有记录时为 `None`。
    /// (`index`、`items` 供调试接口的状态输出使用,架构文档 7.5.3。)
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn index(&self) -> Option<usize> {
        self.pos.checked_sub(1)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn items(&self) -> &[String] {
        &self.items
    }
}

/// 要发起的一次查询。`record` 为假表示这次查询没有记入历史
/// (方向键浏览候选词、前进后退、词典列表变化后的重查)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub word: String,
    pub record: bool,
    /// 记入持久的查词历史(第 9 阶段 A-13):用户主动去找一个词时为真;
    /// 在历史和生词本视图里回看(`revisit`)时记入后退 / 前进,但不记入查词历史(H-05、V-12)
    pub search: bool,
}

#[derive(Debug, Default)]
pub struct Nav {
    pub history: History,
    candidates: Vec<String>,
    /// 候选词列表里被选中的一项
    selected: Option<usize>,
    /// 搜索框内容变了之后,是否用方向键在候选词里移动过。移动过时回车查选中的词。
    browsed: bool,
    /// 当前显示的词,词典列表变化后据此重新查询
    current: Option<String>,
    suggest_gen: u64,
}

impl Nav {
    /// 查一个词。去掉首尾空白;空的返回 `None`。`record` 为真时记入历史。
    pub fn lookup(&mut self, word: &str, record: bool) -> Option<Lookup> {
        let word = word.trim();
        if word.is_empty() {
            return None;
        }
        if record {
            self.history.record(word);
        }
        self.current = Some(word.to_string());
        Some(Lookup { word: word.to_string(), record, search: record })
    }

    /// 在历史或生词本视图里点击或回车:查这个词,记入后退 / 前进,不记入查词历史。
    pub fn revisit(&mut self, word: &str) -> Option<Lookup> {
        self.lookup(word, true).map(|l| Lookup { search: false, ..l })
    }

    /// 搜索框内容变了,开始新一轮联想。返回这一轮的代次。
    pub fn begin_suggest(&mut self) -> u64 {
        self.browsed = false;
        self.suggest_gen += 1;
        self.suggest_gen
    }

    /// 联想结果到了。只接受最新一轮的结果(返回真),并选中第一项;过期的丢弃(返回假)。
    pub fn finish_suggest(&mut self, generation: u64, list: Vec<String>) -> bool {
        if generation != self.suggest_gen {
            return false;
        }
        self.selected = (!list.is_empty()).then_some(0);
        self.candidates = list;
        true
    }

    pub fn clear_candidates(&mut self) {
        self.candidates.clear();
        self.selected = None;
        self.browsed = false;
    }

    /// 方向键在候选词里移动:选中并显示该词,不记入历史。没有候选词时返回 `None`。
    pub fn move_selection(&mut self, delta: isize) -> Option<Lookup> {
        if self.candidates.is_empty() {
            return None;
        }
        let last = self.candidates.len() as isize - 1;
        let next = self.selected.map_or(0, |s| (s as isize).saturating_add(delta).clamp(0, last)) as usize;
        self.selected = Some(next);
        self.browsed = true;
        let word = self.candidates[next].clone();
        self.lookup(&word, false)
    }

    /// 选中第 `index` 个候选词并显示,不记入历史(与方向键移动到那一项相同)。超出范围时返回 `None`。
    pub fn browse(&mut self, index: usize) -> Option<Lookup> {
        let word = self.candidates.get(index)?.clone();
        self.selected = Some(index);
        self.browsed = true;
        self.lookup(&word, false)
    }

    /// 在搜索框里按回车:用方向键选过候选词时查选中的词(就是右边正在显示的那个),
    /// 否则查搜索框里的文字。都记入历史。
    pub fn enter(&mut self, typed: &str) -> Option<Lookup> {
        match self.selected.filter(|_| self.browsed).and_then(|i| self.candidates.get(i)).cloned() {
            Some(word) => self.lookup(&word, true),
            None => self.lookup(typed, true),
        }
    }

    /// 点击第 `index` 个候选词:选中并查询,记入历史。
    pub fn click(&mut self, index: usize) -> Option<Lookup> {
        let word = self.candidates.get(index)?.clone();
        self.selected = Some(index);
        self.lookup(&word, true)
    }

    /// 后退(`delta = -1`)或前进(`delta = 1`)。到头时返回 `None`。这次查询不再记入历史。
    pub fn go(&mut self, delta: isize) -> Option<Lookup> {
        let word = self.history.step(delta)?;
        self.lookup(&word, false)
    }

    pub fn can_go(&self, delta: isize) -> bool {
        self.history.target(delta).is_some()
    }

    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn candidates(&self) -> &[String] {
        &self.candidates
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav_with(words: &[&str]) -> Nav {
        let mut n = Nav::default();
        for w in words {
            n.lookup(w, true);
        }
        n
    }

    fn list(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    /// S-03:依次查 a、b、c,后退两次再前进一次,当前词依次为 b、a、b。
    #[test]
    fn s03_back_and_forward() {
        let mut n = nav_with(&["a", "b", "c"]);
        assert_eq!(n.current(), Some("c"));
        assert_eq!(n.history.items(), ["a", "b", "c"]);
        assert_eq!(n.history.index(), Some(2));
        assert!(n.can_go(-1) && !n.can_go(1));

        assert_eq!(n.go(-1), Some(Lookup { word: "b".into(), record: false, search: false }));
        assert_eq!(n.current(), Some("b"));
        assert!(n.can_go(-1) && n.can_go(1));
        assert_eq!(n.go(-1).map(|l| l.word).as_deref(), Some("a"));
        assert_eq!(n.current(), Some("a"));
        assert!(!n.can_go(-1) && n.can_go(1));
        assert_eq!(n.go(1).map(|l| l.word).as_deref(), Some("b"));
        assert_eq!(n.current(), Some("b"));
        assert_eq!(n.history.index(), Some(1));
        // 前进后退不改变记录本身
        assert_eq!(n.history.items(), ["a", "b", "c"]);
    }

    /// S-03:后退后查新词,前进记录被丢弃。
    #[test]
    fn s03_new_lookup_drops_forward_entries() {
        let mut n = nav_with(&["a", "b", "c"]);
        n.go(-1);
        n.go(-1);
        assert_eq!(n.current(), Some("a"));
        n.lookup("d", true);
        assert_eq!(n.history.items(), ["a", "d"]);
        assert_eq!(n.current(), Some("d"));
        assert!(n.can_go(-1) && !n.can_go(1));
        assert_eq!(n.go(1), None);
        assert_eq!(n.go(-1).map(|l| l.word).as_deref(), Some("a"));
    }

    /// S-03:在两头继续后退、前进都不出错,状态不变。
    #[test]
    fn s03_ends_are_safe() {
        let mut empty = Nav::default();
        assert!(!empty.can_go(-1) && !empty.can_go(1));
        assert_eq!((empty.go(-1), empty.go(1)), (None, None));
        assert_eq!(empty.history.index(), None);
        assert_eq!(empty.current(), None);

        let mut one = nav_with(&["a"]);
        assert_eq!((one.go(-1), one.go(1)), (None, None));
        assert_eq!(one.current(), Some("a"));

        let mut n = nav_with(&["a", "b"]);
        for _ in 0..5 {
            n.go(-1);
        }
        assert_eq!((n.current(), n.history.index()), (Some("a"), Some(0)));
        for _ in 0..5 {
            n.go(1);
        }
        assert_eq!((n.current(), n.history.index()), (Some("b"), Some(1)));
        // 离谱的步长
        for delta in [0, 2, -2, 100, -100, isize::MAX, isize::MIN] {
            let before = n.history.index();
            if n.go(delta).is_none() {
                assert_eq!(n.history.index(), before, "delta = {delta}");
            }
        }
    }

    #[test]
    fn repeated_word_is_recorded_once() {
        let mut n = nav_with(&["a", "a", "b", "b", "a"]);
        assert_eq!(n.history.items(), ["a", "b", "a"]);
        // 后退到 a 再查 a:前进部分丢弃,不重复加
        n.go(-1);
        n.go(-1);
        n.lookup("a", true);
        assert_eq!(n.history.items(), ["a"]);
    }

    #[test]
    fn lookup_trims_and_ignores_empty() {
        let mut n = Nav::default();
        assert_eq!(n.lookup("  went \t", true), Some(Lookup { word: "went".into(), record: true, search: true }));
        assert_eq!(n.history.items(), ["went"]);
        for blank in ["", " ", "\t\r\n"] {
            assert_eq!(n.lookup(blank, true), None);
        }
        assert_eq!(n.history.items(), ["went"], "空输入不记入历史");
        assert_eq!(n.current(), Some("went"), "空输入不改变当前词");
    }

    /// S-04:方向键浏览候选词时显示该词但不记入历史;回车或点击才记入。
    #[test]
    fn browse_selects_without_recording() {
        let mut n = Nav::default();
        n.lookup("start", true);
        let g = n.begin_suggest();
        assert!(n.finish_suggest(g, list(&["apple", "apply", "appoint"])));
        assert_eq!(n.browse(2), Some(Lookup { word: "appoint".into(), record: false, search: false }));
        assert_eq!((n.selected(), n.current()), (Some(2), Some("appoint")));
        assert_eq!(n.history.items(), ["start"]);
        assert_eq!(n.browse(3), None, "超出范围");
        assert_eq!(n.selected(), Some(2));
    }

    #[test]
    fn s04_arrow_keys_do_not_record() {
        let mut n = Nav::default();
        n.lookup("start", true);
        let g = n.begin_suggest();
        assert!(n.finish_suggest(g, list(&["apple", "apply", "appoint"])));
        assert_eq!(n.selected(), Some(0));

        // 向下两次
        assert_eq!(n.move_selection(1), Some(Lookup { word: "apply".into(), record: false, search: false }));
        assert_eq!(n.move_selection(1), Some(Lookup { word: "appoint".into(), record: false, search: false }));
        assert_eq!((n.selected(), n.current()), (Some(2), Some("appoint")));
        assert_eq!(n.history.items(), ["start"], "方向键浏览不记入历史");
        // 到底再向下:停在最后一项
        assert_eq!(n.move_selection(1).map(|l| l.word).as_deref(), Some("appoint"));
        assert_eq!(n.selected(), Some(2));
        // 向上越过顶部:停在第一项
        for _ in 0..5 {
            n.move_selection(-1);
        }
        assert_eq!((n.selected(), n.current()), (Some(0), Some("apple")));
        assert_eq!(n.history.items(), ["start"]);

        // 用方向键选过之后回车:查选中的词(右边正在显示的那个),记入历史
        n.move_selection(1);
        assert_eq!(n.enter("appl"), Some(Lookup { word: "apply".into(), record: true, search: true }));
        assert_eq!(n.history.items(), ["start", "apply"]);
        // 点击候选词
        assert_eq!(n.click(2), Some(Lookup { word: "appoint".into(), record: true, search: true }));
        assert_eq!(n.selected(), Some(2));
        assert_eq!(n.history.items(), ["start", "apply", "appoint"]);
        assert_eq!(n.click(99), None, "点击不存在的行");
        assert_eq!(n.history.items().len(), 3);
    }

    /// S-04:搜索框内容变了、没用方向键时,回车查搜索框里的文字(即使第一项默认选中)。
    #[test]
    fn s04_enter_without_arrows_uses_typed_text() {
        let mut n = Nav::default();
        let g = n.begin_suggest();
        assert!(n.finish_suggest(g, list(&["apple", "apply"])));
        assert_eq!(n.selected(), Some(0), "第一项默认选中");
        assert_eq!(n.enter("appl"), Some(Lookup { word: "appl".into(), record: true, search: true }));

        // 用方向键选过,再改搜索框:回到查文字
        n.move_selection(1);
        let g = n.begin_suggest();
        assert!(n.finish_suggest(g, list(&["banana"])));
        assert_eq!(n.enter("bana").map(|l| l.word).as_deref(), Some("bana"));

        // 没有候选词时也查文字;空文字不查
        n.clear_candidates();
        assert_eq!(n.enter(" qwerty ").map(|l| l.word).as_deref(), Some("qwerty"));
        assert_eq!(n.enter("  "), None);
        assert_eq!(n.history.items(), ["appl", "bana", "qwerty"]);
    }

    #[test]
    fn move_selection_without_candidates() {
        let mut n = Nav::default();
        assert_eq!(n.move_selection(1), None);
        assert_eq!(n.move_selection(-1), None);
        assert_eq!(n.selected(), None);
        // 没有选中项时,第一次移动选中第一项
        let g = n.begin_suggest();
        n.finish_suggest(g, list(&["a", "b"]));
        n.selected = None;
        assert_eq!(n.move_selection(1).map(|l| l.word).as_deref(), Some("a"));
        assert_eq!(n.move_selection(isize::MAX).map(|l| l.word).as_deref(), Some("b"));
        assert_eq!(n.move_selection(isize::MIN).map(|l| l.word).as_deref(), Some("a"));
    }

    /// 输入联想:只接受最新一轮的结果。
    #[test]
    fn stale_suggestions_are_dropped() {
        let mut n = Nav::default();
        let first = n.begin_suggest();
        let second = n.begin_suggest();
        assert!(second > first);
        // 旧的一轮后到:丢弃
        assert!(n.finish_suggest(second, list(&["new"])));
        assert!(!n.finish_suggest(first, list(&["old", "older"])));
        assert_eq!(n.candidates(), ["new"]);
        assert_eq!(n.selected(), Some(0));
        // 空结果:没有选中项
        let third = n.begin_suggest();
        assert!(n.finish_suggest(third, Vec::new()));
        assert!(n.candidates().is_empty());
        assert_eq!(n.selected(), None);
        // 清空之后,晚到的同一轮结果不该再出现:清空时窗口会先开新一轮
        let g = n.begin_suggest();
        n.finish_suggest(g, list(&["x"]));
        let _newer = n.begin_suggest();
        n.clear_candidates();
        assert!(!n.finish_suggest(g, list(&["x"])));
        assert!(n.candidates().is_empty() && n.selected().is_none());
    }

    /// 后退、前进后,窗口会把词写回搜索框并重新联想;历史位置不受联想影响。
    #[test]
    fn go_then_browse_then_go() {
        let mut n = nav_with(&["a", "b", "c"]);
        n.go(-1);
        let g = n.begin_suggest();
        n.finish_suggest(g, list(&["b", "ba", "bb"]));
        n.move_selection(1);
        assert_eq!(n.current(), Some("ba"));
        assert_eq!(n.history.index(), Some(1), "浏览候选词不移动历史位置");
        assert_eq!(n.go(1).map(|l| l.word).as_deref(), Some("c"));
        assert_eq!(n.go(-1).map(|l| l.word).as_deref(), Some("b"));
    }
}
