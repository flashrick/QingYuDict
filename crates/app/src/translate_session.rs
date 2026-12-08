//! 主窗口翻译页的逻辑(第 12 阶段 A-01 ~ A-09、A-08a ~ A-08d、A-16、A-17)。
//!
//! 不依赖 gpui 和网络:"发请求"是返回给界面的 [`Request`],由界面去执行,
//! 结果回来时交给 [`TranslateSession::on_result`]。

use std::collections::{HashMap, HashSet};

use online::translate::{Direction, Target, TranslateResult, detect, has_cjk};
use render::page::NoticeButton;

use crate::store::Tab;

/// 原文最多多少个字符(D6)
pub(crate) const MAX_CHARS: usize = 5000;

/// 语言选择(D8)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Lang {
    #[default]
    Auto,
    En,
    Zh,
}

impl Lang {
    pub(crate) const ALL: [Lang; 3] = [Lang::Auto, Lang::En, Lang::Zh];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Lang::Auto => "自动识别",
            Lang::En => "英语",
            Lang::Zh => "中文",
        }
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Lang::Auto => "auto",
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }

    pub(crate) fn from_slug(s: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.slug() == s)
    }

    fn fixed(self) -> Option<Target> {
        match self {
            Lang::Auto => None,
            Lang::En => Some(Target::English),
            Lang::Zh => Some(Target::Chinese),
        }
    }
}

/// 哪一边的语言选择
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Source,
    Target,
}

pub(crate) fn lang_name(t: Target) -> &'static str {
    match t {
        Target::English => "英文",
        Target::Chinese => "中文",
    }
}

/// 实际方向(A-08a):原文自动识别时按 [`detect`],译文自动识别时取原文的另一种。
/// 发给引擎的源语言只在原文手动选了时才有。
pub(crate) fn direction(source: Lang, target: Lang, text: &str) -> Direction {
    let from = source.fixed().unwrap_or_else(|| detect(text));
    let to = target.fixed().unwrap_or(from.other());
    Direction { source: source.fixed(), target: to }
}

/// 选择后面的方向提示,如"英文 → 中文"(A-08a)。
pub(crate) fn direction_hint(source: Lang, target: Lang, text: &str) -> String {
    if source == Lang::Auto && text.trim().is_empty() {
        return Lang::Auto.label().to_string();
    }
    let from = source.fixed().unwrap_or_else(|| detect(text));
    let to = target.fixed().unwrap_or(from.other());
    format!("{} → {}", lang_name(from), lang_name(to))
}

/// Markdown 翻译的分段统计(第 13 阶段 A-17)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MdReport {
    pub segments: usize,
    pub requests: usize,
    pub batches: usize,
    pub split: usize,
    pub kept: usize,
}

impl From<&online::MdTranslated> for MdReport {
    fn from(t: &online::MdTranslated) -> Self {
        MdReport { segments: t.segments, requests: t.requests, batches: t.batches, split: t.split, kept: t.kept }
    }
}

/// 译文上方的说明行(第 13 阶段技术要点 6)
pub(crate) fn md_notes(r: &MdReport) -> Vec<String> {
    let mut v = Vec::new();
    if r.split > 0 {
        v.push(format!("有 {} 段的格式没能和译文对上,已拆开翻译", r.split));
    }
    if r.kept > 0 {
        v.push(format!("有 {} 段没有译出,保留了原文", r.kept));
    }
    v
}

/// 结果区的"正在翻译…":多于一批时带进度(第 13 阶段技术要点 6)
pub(crate) fn loading_text(progress: Option<(usize, usize)>) -> String {
    match progress {
        Some((done, total)) if total > 1 => format!("正在翻译… {done} / {total}"),
        _ => "正在翻译…".into(),
    }
}

/// 译文区的视图(第 13 阶段 D7):本次运行中记住
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ResultView {
    #[default]
    Rendered,
    Source,
}

impl ResultView {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            ResultView::Rendered => "rendered",
            ResultView::Source => "source",
        }
    }
}

/// 选中的文字能不能查词(A-16):清理后 1 ~ 3 个词、含有拉丁字母、不含汉字。
pub(crate) fn lookup_word(selected: &str) -> Option<String> {
    let word = crate::selection::clean_lookup(selected)?;
    let words = word.split_whitespace().count();
    let latin = word.chars().any(|c| c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(&c));
    // 不能用 detect:"running 跑" 按打分是英文,但不能查(第二轮 A-16)
    ((1..=3).contains(&words) && latin && !has_cjk(&word)).then_some(word)
}

/// "查询"按钮的位置(A-17):选区末尾的右下方;放不下时放到左边。
/// `sel_end` 是选区最后一个字的右下角,`area` 是框的左右边界,`button_w` 是按钮宽度。
pub(crate) fn lookup_button_pos(sel_end: (f32, f32), area: (f32, f32), button_w: f32) -> (f32, f32) {
    let (x, y) = sel_end;
    let x = if x + 4. + button_w > area.1 { (x - 4. - button_w).max(area.0) } else { x + 4. };
    (x, y + 2.)
}

/// 模式栏一项的鼠标停留提示(A-19):"翻译 · Ctrl+T 切换";"查词 / 翻译"没设快捷键时只有名字
pub(crate) fn rail_tooltip(label: &str, keys: Option<&str>) -> String {
    match keys {
        Some(k) => format!("{label} · {k} 切换"),
        None => label.to_string(),
    }
}

/// 超过字数时"翻译"按钮右边的说明(设计文档 4.2.2)
pub(crate) const OVER_LIMIT_NOTE: &str = "超过 5000 字,请分段翻译";

/// "翻译"按钮和操作行的文字(A-09a)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ButtonState {
    /// 可以点
    pub enabled: bool,
    /// 加载中:选中的引擎正在翻上次提交的原文,原文和语言都没改
    pub loading: bool,
    /// 行左端的提示:只在超过 5000 字时有,平时空(快捷键改成停在按钮上马上提示)
    pub note: &'static str,
    /// 右端的字数,如 "44 / 5000"
    pub count: String,
}

/// 一次翻译请求
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub generation: u64,
    pub key: usize,
    pub text: String,
    pub dir: Direction,
    /// 按 Markdown 翻译(第 13 阶段 D2:按提交时的原文判断)
    pub markdown: bool,
}

/// 结果区的状态(A-07)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PageState {
    Idle,
    NoEngine,
    Loading,
    Done(String),
    Failed { message: String, button: NoticeButton },
}

impl PageState {
    pub(crate) fn slug(&self) -> &'static str {
        match self {
            PageState::Idle => "idle",
            PageState::NoEngine => "no_engine",
            PageState::Loading => "loading",
            PageState::Done(_) => "done",
            PageState::Failed { .. } => "failed",
        }
    }
}

/// 原文改了还是语言改了(结果区上方的提示)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stale {
    Text,
    Lang,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Submitted {
    text: String,
    source: Lang,
    target: Lang,
    dir: Direction,
    markdown: bool,
}

#[derive(Default)]
pub(crate) struct TranslateSession {
    pub(crate) engines: Vec<Tab>,
    pub(crate) active: Option<usize>,
    pub(crate) source: Lang,
    pub(crate) target: Lang,
    submitted: Option<Submitted>,
    generation: u64,
    /// 本段原文的结果:(方向, 引擎) → 结果。换了原文就清掉(A-02)
    results: HashMap<(Direction, usize), TranslateResult>,
    pending: HashSet<(Direction, usize)>,
    /// Markdown 结果的分段统计(第 13 阶段)
    reports: HashMap<(Direction, usize), MdReport>,
    /// 正在翻译的 Markdown 的进度:(已回来的批数, 总批数)
    progress: HashMap<(Direction, usize), (usize, usize)>,
    /// 本次运行发出的请求数(调试状态)
    pub(crate) requests: u64,
}

/// 去首尾空白后的原文
fn clean(input: &str) -> &str {
    input.trim()
}

pub(crate) fn char_count(input: &str) -> usize {
    clean(input).chars().count()
}

pub(crate) fn over_limit(input: &str) -> bool {
    char_count(input) > MAX_CHARS
}

impl TranslateSession {
    pub(crate) fn submitted_text(&self) -> Option<&str> {
        self.submitted.as_ref().map(|s| s.text.as_str())
    }

    pub(crate) fn submitted_dir(&self) -> Option<Direction> {
        self.submitted.as_ref().map(|s| s.dir)
    }

    /// 上次提交是不是按 Markdown(第 13 阶段)
    pub(crate) fn submitted_markdown(&self) -> Option<bool> {
        self.submitted.as_ref().map(|s| s.markdown)
    }

    /// 选中引擎的 Markdown 结果统计
    pub(crate) fn active_report(&self) -> Option<MdReport> {
        let dir = self.submitted.as_ref()?.dir;
        self.reports.get(&(dir, self.active?)).copied()
    }

    /// 选中引擎正在翻译的进度
    pub(crate) fn active_progress(&self) -> Option<(usize, usize)> {
        let dir = self.submitted.as_ref()?.dir;
        self.progress.get(&(dir, self.active?)).copied()
    }

    /// Markdown 翻译的进度到了
    pub(crate) fn on_progress(&mut self, req: &Request, done: usize, total: usize) -> bool {
        let slot = (req.dir, req.key);
        if req.generation != self.generation || !self.pending.contains(&slot) {
            return false;
        }
        self.progress.insert(slot, (done, total));
        true
    }

    /// Markdown 的结果回来:译文照常记下,另记分段统计
    pub(crate) fn on_md_result(&mut self, req: &Request, result: Result<online::MdTranslated, online::Error>) -> bool {
        let slot = (req.dir, req.key);
        let report = result.as_ref().ok().map(MdReport::from);
        if !self.on_result(req, result.map(|t| t.markdown)) {
            return false;
        }
        self.progress.remove(&slot);
        if let Some(r) = report {
            self.reports.insert(slot, r);
        }
        true
    }

    /// "翻译"按钮可用(A-09)
    pub(crate) fn can_translate(&self, input: &str) -> bool {
        !self.engines.is_empty() && !clean(input).is_empty() && !over_limit(input)
    }

    /// "翻译"按钮的样子(A-09a)
    pub(crate) fn button(&self, input: &str) -> ButtonState {
        let loading = self.stale(input).is_none() && self.active.is_some_and(|k| self.is_loading(k));
        ButtonState {
            enabled: self.can_translate(input) && !loading,
            loading,
            note: if over_limit(input) { OVER_LIMIT_NOTE } else { "" },
            count: format!("{} / {MAX_CHARS}", char_count(input)),
        }
    }

    /// 提交(A-01、A-02)。返回要发的请求。按钮在加载中时不发(A-09a)。
    pub(crate) fn submit(&mut self, input: &str) -> Option<Request> {
        if !self.can_translate(input) || self.button(input).loading {
            return None;
        }
        let text = clean(input).to_string();
        if self.submitted.as_ref().is_none_or(|s| s.text != text) {
            self.results.clear();
            self.pending.clear();
            self.reports.clear();
            self.progress.clear();
            self.generation += 1;
        }
        let markdown = online::markdown::is_markdown(&text);
        let basis = if markdown { online::markdown::prose(&text) } else { text.clone() };
        let dir = direction(self.source, self.target, &basis);
        self.submitted = Some(Submitted { text, source: self.source, target: self.target, dir, markdown });
        let key = match self.active.filter(|k| self.engines.iter().any(|t| t.key == *k)) {
            Some(k) => k,
            None => {
                let k = self.engines.first()?.key;
                self.active = Some(k);
                k
            }
        };
        // 上次出错(任何错误)的重新请求;已有译文的直接显示
        if self.results.get(&(dir, key)).is_some_and(|r| r.is_err()) {
            self.results.remove(&(dir, key));
        }
        self.request_for(key)
    }

    /// 点引擎标签(A-03)
    pub(crate) fn pick(&mut self, key: usize) -> Option<Request> {
        if !self.engines.iter().any(|t| t.key == key) {
            return None;
        }
        self.active = Some(key);
        let dir = self.submitted.as_ref()?.dir;
        if self.results.get(&(dir, key)).is_some_and(|r| r.as_ref().is_err_and(online::Error::is_transient)) {
            self.results.remove(&(dir, key));
        }
        self.request_for(key)
    }

    /// "重试":选中的引擎重新请求
    pub(crate) fn retry(&mut self) -> Option<Request> {
        let key = self.active?;
        let dir = self.submitted.as_ref()?.dir;
        self.results.remove(&(dir, key));
        self.reports.remove(&(dir, key));
        self.request_for(key)
    }

    fn request_for(&mut self, key: usize) -> Option<Request> {
        let s = self.submitted.as_ref()?;
        let slot = (s.dir, key);
        if self.results.contains_key(&slot) || self.pending.contains(&slot) {
            return None;
        }
        self.pending.insert(slot);
        self.requests += 1;
        Some(Request { generation: self.generation, key, text: s.text.clone(), dir: s.dir, markdown: s.markdown })
    }

    /// 结果回来(A-04)。返回是否被采用。
    pub(crate) fn on_result(&mut self, req: &Request, result: TranslateResult) -> bool {
        if req.generation != self.generation {
            return false;
        }
        let slot = (req.dir, req.key);
        if !self.pending.remove(&slot) {
            return false;
        }
        self.results.insert(slot, result);
        true
    }

    /// 某个引擎正在请求(当前原文、当前方向)
    pub(crate) fn is_loading(&self, key: usize) -> bool {
        self.submitted.as_ref().is_some_and(|s| self.pending.contains(&(s.dir, key)))
    }

    /// 带加载中标记的标签
    pub(crate) fn tabs(&self) -> Vec<Tab> {
        self.engines.iter().map(|t| Tab { loading: self.is_loading(t.key), ..t.clone() }).collect()
    }

    /// 引擎变了(A-06)
    pub(crate) fn engines_changed(&mut self, tabs: Vec<Tab>) {
        self.engines = tabs;
        self.results.clear();
        self.pending.clear();
        self.reports.clear();
        self.progress.clear();
        self.generation += 1;
        self.submitted = None;
        if !self.active.is_some_and(|k| self.engines.iter().any(|t| t.key == k)) {
            self.active = self.engines.first().map(|t| t.key);
        }
    }

    /// "清空"
    pub(crate) fn clear(&mut self) {
        self.results.clear();
        self.pending.clear();
        self.reports.clear();
        self.progress.clear();
        self.generation += 1;
        self.submitted = None;
    }

    /// 改语言选择(A-08b):选成与另一边手动选的相同时,另一边回到自动识别。
    pub(crate) fn set_lang(&mut self, side: Side, lang: Lang) {
        let (this, other) = match side {
            Side::Source => (&mut self.source, &mut self.target),
            Side::Target => (&mut self.target, &mut self.source),
        };
        *this = lang;
        if lang != Lang::Auto && *other == lang {
            *other = Lang::Auto;
        }
    }

    /// 原文或语言改过(A-05、A-08d)
    pub(crate) fn stale(&self, input: &str) -> Option<Stale> {
        let s = self.submitted.as_ref()?;
        if s.text != clean(input) {
            Some(Stale::Text)
        } else if (s.source, s.target) != (self.source, self.target) {
            Some(Stale::Lang)
        } else {
            None
        }
    }

    /// 选中的引擎的译文
    pub(crate) fn active_text(&self) -> Option<&str> {
        let dir = self.submitted.as_ref()?.dir;
        match self.results.get(&(dir, self.active?)) {
            Some(Ok(t)) => Some(t),
            _ => None,
        }
    }

    /// "清空"可用
    pub(crate) fn can_clear(&self, input: &str) -> bool {
        !input.is_empty() || self.submitted.is_some()
    }

    /// 各引擎的结果:引擎编号 → "ok" 或错误类别(调试状态)
    pub(crate) fn result_kinds(&self) -> Vec<(usize, &'static str)> {
        let Some(dir) = self.submitted_dir() else { return Vec::new() };
        let mut v: Vec<_> = self
            .results
            .iter()
            .filter(|((d, _), _)| *d == dir)
            .map(|((_, k), r)| (*k, r.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind())))
            .collect();
        v.sort();
        v
    }

    /// 结果区的状态(A-07)
    pub(crate) fn view(&self) -> PageState {
        if self.engines.is_empty() {
            return PageState::NoEngine;
        }
        let (Some(s), Some(key)) = (self.submitted.as_ref(), self.active) else { return PageState::Idle };
        match self.results.get(&(s.dir, key)) {
            Some(Ok(t)) => PageState::Done(t.clone()),
            Some(Err(e)) => {
                let engine = self.engines.iter().find(|t| t.key == key).map_or("翻译引擎", |t| t.title.as_str());
                let (message, button) = crate::notices::translation_notice(engine, e, self.engines.len() > 1);
                PageState::Failed { message, button }
            }
            None if self.pending.contains(&(s.dir, key)) => PageState::Loading,
            None => PageState::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use online::Error;

    fn tab(key: usize, title: &str) -> Tab {
        Tab { key, title: title.into(), loading: false }
    }

    fn session() -> TranslateSession {
        let mut s = TranslateSession::default();
        s.engines_changed(vec![tab(1, "Azure"), tab(2, "Google"), tab(3, "DeepL")]);
        s
    }

    #[test]
    fn a01_submit() {
        let mut s = session();
        assert_eq!(s.submit("   \n "), None);
        let long: String = "a".repeat(MAX_CHARS + 1);
        assert_eq!(s.submit(&long), None);
        assert!(over_limit(&long));
        assert!(!over_limit(&"汉".repeat(MAX_CHARS)));
        let r = s.submit("  第一段\n\n第二段 ").unwrap();
        assert_eq!((r.key, r.text.as_str()), (1, "第一段\n\n第二段"));
        assert_eq!(s.requests, 1);
    }

    /// 第 13 阶段 A-17:Markdown 的提交、结果、统计、进度和文案
    #[test]
    fn a17_markdown() {
        let md = "# Title\n\n- one\n- two\n\nSee [docs](https://x.example).";
        let done = |text: &str, split, kept| online::MdTranslated {
            markdown: text.to_string(),
            segments: 4,
            requests: 1 + usize::from(split > 0),
            batches: 1,
            split,
            kept,
        };
        let mut s = session();
        // 纯文字:不按 Markdown
        let r = s.submit("hello world").unwrap();
        assert!(!r.markdown);
        assert_eq!(s.submitted_markdown(), Some(false));
        s.on_result(&r, Ok("你好".into()));
        assert_eq!(s.active_report(), None);
        // Markdown:按提交的原文判断
        let r = s.submit(md).unwrap();
        assert!(r.markdown);
        assert_eq!(s.submitted_markdown(), Some(true));
        // 进度:只在多于一批时带数字
        assert!(s.on_progress(&r, 1, 3));
        assert_eq!(s.active_progress(), Some((1, 3)));
        assert_eq!(loading_text(s.active_progress()), "正在翻译… 1 / 3");
        assert_eq!(loading_text(Some((0, 1))), "正在翻译…");
        assert_eq!(loading_text(None), "正在翻译…");
        assert!(s.on_md_result(&r, Ok(done("# 标题", 2, 1))));
        assert_eq!(s.active_progress(), None, "结果到了,进度清掉");
        let rep = s.active_report().unwrap();
        assert_eq!((rep.segments, rep.requests, rep.split, rep.kept), (4, 2, 2, 1));
        assert_eq!(md_notes(&rep), vec!["有 2 段的格式没能和译文对上,已拆开翻译".to_string(), "有 1 段没有译出,保留了原文".to_string()]);
        assert!(md_notes(&MdReport::default()).is_empty());
        // 复制的是 Markdown 源码
        assert_eq!(s.active_text(), Some("# 标题"));
        // 再提交同一段、点回已翻过的引擎:不发请求
        assert_eq!(s.submit(md), None);
        let g = s.pick(2).unwrap();
        assert!(g.markdown);
        s.on_md_result(&g, Ok(done("# G", 0, 0)));
        assert_eq!(s.pick(1), None);
        assert_eq!(s.active_text(), Some("# 标题"));
        // 旧的请求的进度不算
        let stale = Request { generation: 0, ..g.clone() };
        assert!(!s.on_progress(&stale, 1, 2));
        // 出错:没有统计
        let d = s.pick(3).unwrap();
        s.on_md_result(&d, Err(Error::TooManySegments));
        assert_eq!(s.active_report(), None);
        // 视图的名字
        assert_eq!((ResultView::default().slug(), ResultView::Source.slug()), ("rendered", "source"));
    }

    #[test]
    fn a02_resubmit() {
        let mut s = session();
        let r = s.submit("hello world").unwrap();
        assert!(s.on_result(&r, Ok("你好".into())));
        assert_eq!(s.submit("hello world"), None, "已有译文");
        assert_eq!(s.view(), PageState::Done("你好".into()));
        // 出错(非网络)后再次提交 → 重新请求
        let r = s.submit("good morning").unwrap();
        s.on_result(&r, Err(Error::InvalidKey));
        assert!(s.submit("good morning").is_some());
        // 换了原文:丢掉记下的结果
        let r = s.submit("other").unwrap();
        s.on_result(&r, Ok("x".into()));
        s.pick(2).unwrap();
        s.submit("again").unwrap();
        assert!(s.result_kinds().is_empty());
    }

    #[test]
    fn a03_pick() {
        let mut s = session();
        assert_eq!(s.pick(2), None, "还没提交过");
        assert_eq!(s.active, Some(2));
        s.pick(1);
        let r = s.submit("hello").unwrap();
        s.on_result(&r, Ok("你好".into()));
        // 改了输入框,点别的标签:翻的仍是上次提交的原文
        let g = s.pick(2).unwrap();
        assert_eq!((g.key, g.text.as_str()), (2, "hello"));
        s.on_result(&g, Err(Error::Network("x".into())));
        assert_eq!(s.pick(1), None, "翻过的不再请求");
        assert!(s.pick(2).is_some(), "网络失败的重新请求");
        let d = s.pick(3).unwrap();
        s.on_result(&d, Err(Error::QuotaExceeded));
        assert_eq!(s.pick(3), None, "非网络错误不重新请求");
        assert_eq!(s.pick(9), None);
    }

    #[test]
    fn a04_results() {
        let mut s = session();
        let r1 = s.submit("one").unwrap();
        assert!(s.is_loading(1));
        assert!(s.tabs()[0].loading);
        let r2 = s.submit("two").unwrap();
        assert!(!s.on_result(&r1, Ok("一".into())), "旧提交的结果丢弃");
        let g = s.pick(2).unwrap();
        s.pick(1);
        assert!(s.on_result(&g, Ok("二 g".into())), "不是选中的也记下");
        assert_eq!(s.view(), PageState::Loading);
        s.on_result(&r2, Ok("二".into()));
        assert!(!s.is_loading(1));
        assert_eq!(s.view(), PageState::Done("二".into()));
        assert_eq!(s.result_kinds(), vec![(1, "ok"), (2, "ok")]);
    }

    #[test]
    fn a05_stale() {
        let mut s = session();
        assert_eq!(s.stale("abc"), None);
        s.submit("abc");
        assert_eq!(s.stale(" abc \n"), None);
        assert_eq!(s.stale("abc d"), Some(Stale::Text));
        s.set_lang(Side::Target, Lang::En);
        assert_eq!(s.stale("abc"), Some(Stale::Lang));
        assert_eq!(s.stale("abcd"), Some(Stale::Text));
    }

    #[test]
    fn a06_engines_changed() {
        let mut s = session();
        s.pick(2);
        let r = s.submit("hello").unwrap();
        s.engines_changed(vec![tab(2, "Google"), tab(3, "DeepL")]);
        assert!(!s.on_result(&r, Ok("x".into())));
        assert_eq!((s.active, s.view()), (Some(2), PageState::Idle));
        s.engines_changed(vec![tab(3, "DeepL")]);
        assert_eq!(s.active, Some(3));
        s.engines_changed(vec![]);
        assert_eq!(s.view(), PageState::NoEngine);
        assert_eq!(s.submit("hello"), None);
    }

    #[test]
    fn a07_view() {
        let mut s = session();
        assert_eq!(s.view(), PageState::Idle);
        let r = s.submit("hello").unwrap();
        s.on_result(&r, Err(Error::QuotaExceeded));
        assert_eq!(
            s.view(),
            PageState::Failed { message: "Azure 的额度已用完。可以在上方换一个引擎".into(), button: NoticeButton::None }
        );
        let mut one = TranslateSession::default();
        one.engines_changed(vec![tab(1, "Azure")]);
        let r = one.submit("hello").unwrap();
        one.on_result(&r, Err(Error::QuotaExceeded));
        assert_eq!(one.view(), PageState::Failed { message: "Azure 的额度已用完".into(), button: NoticeButton::None });
        let r = one.retry().unwrap();
        one.on_result(&r, Err(Error::Network("服务器返回 503".into())));
        assert_eq!(
            one.view(),
            PageState::Failed { message: "连不上 Azure:服务器返回 503".into(), button: NoticeButton::Retry }
        );
        assert_eq!(one.view().slug(), "failed");
    }

    #[test]
    fn a08a_direction() {
        use Lang::*;
        let en = Target::English;
        let zh = Target::Chinese;
        let d = |s, t, text| direction(s, t, text);
        assert_eq!(d(Auto, Auto, "hello"), Direction { source: None, target: zh });
        assert_eq!(d(Auto, Auto, "你好"), Direction { source: None, target: en });
        // 第二轮:打分识别,夹着汉字的英文句子仍是英文
        assert_eq!(d(Auto, Auto, "I love 北京 in autumn"), Direction { source: None, target: zh });
        assert_eq!(d(Auto, Auto, "我用 Rust 写程序"), Direction { source: None, target: en });
        assert_eq!(direction_hint(Auto, Auto, "I love 北京 in autumn"), "英文 → 中文");
        assert_eq!(d(Auto, En, "hello"), Direction { source: None, target: en });
        assert_eq!(d(Auto, Zh, "你好"), Direction { source: None, target: zh });
        assert_eq!(d(En, Auto, "你好"), Direction { source: Some(en), target: zh });
        assert_eq!(d(Zh, Auto, "hello"), Direction { source: Some(zh), target: en });
        assert_eq!(d(En, Zh, "x"), Direction { source: Some(en), target: zh });
        assert_eq!(d(Zh, En, "x"), Direction { source: Some(zh), target: en });
        assert_eq!(d(En, En, "x"), Direction { source: Some(en), target: en });
        assert_eq!(direction_hint(Auto, Auto, ""), "自动识别");
        assert_eq!(direction_hint(Auto, Auto, "hello"), "英文 → 中文");
        assert_eq!(direction_hint(Auto, Auto, "你好"), "中文 → 英文");
        assert_eq!(direction_hint(En, Auto, ""), "英文 → 中文");
        assert_eq!(direction_hint(Auto, En, "hello"), "英文 → 英文");
    }

    #[test]
    fn a08b_exclusive() {
        let mut s = TranslateSession::default();
        s.set_lang(Side::Target, Lang::Zh);
        s.set_lang(Side::Source, Lang::Zh);
        assert_eq!((s.source, s.target), (Lang::Zh, Lang::Auto));
        s.set_lang(Side::Target, Lang::En);
        assert_eq!((s.source, s.target), (Lang::Zh, Lang::En));
        s.set_lang(Side::Target, Lang::Zh);
        assert_eq!((s.source, s.target), (Lang::Auto, Lang::Zh));
        s.set_lang(Side::Source, Lang::Auto);
        assert_eq!((s.source, s.target), (Lang::Auto, Lang::Zh));
    }

    #[test]
    fn a08d_lang_cache() {
        let mut s = session();
        let r = s.submit("hello").unwrap();
        assert_eq!(r.dir.target, Target::Chinese);
        s.on_result(&r, Ok("你好".into()));
        s.set_lang(Side::Target, Lang::En);
        let r2 = s.submit("hello").unwrap();
        assert_eq!(r2.dir, Direction { source: None, target: Target::English });
        s.on_result(&r2, Ok("hello".into()));
        s.set_lang(Side::Target, Lang::Auto);
        assert_eq!(s.submit("hello"), None, "改回原来的选择,不重复请求");
        assert_eq!(s.active_text(), Some("你好"));
    }

    #[test]
    fn a09_buttons() {
        let mut s = session();
        assert!(!s.can_translate("  "));
        assert!(s.can_translate("x"));
        assert!(!s.can_translate(&"a".repeat(MAX_CHARS + 1)));
        assert!(!s.can_clear(""));
        assert!(s.can_clear("x"));
        let r = s.submit("x").unwrap();
        assert!(s.can_clear(""));
        assert_eq!(s.active_text(), None);
        s.on_result(&r, Ok("叉".into()));
        assert_eq!(s.active_text(), Some("叉"));
        s.clear();
        assert!(!s.can_clear(""));
        assert_eq!(s.view(), PageState::Idle);
        let empty = TranslateSession::default();
        assert!(!empty.can_translate("x"));
    }

    /// A-09a:设计文档 4.2.2 的按钮状态表逐行核对
    #[test]
    fn a09a_button_states() {
        let b = |enabled, loading, note, count: &str| ButtonState { enabled, loading, note, count: count.into() };
        let mut s = session();
        // 可以翻译
        assert_eq!(s.button("hello"), b(true, false, "", "5 / 5000"));
        // 空、只有空白
        assert_eq!(s.button(""), b(false, false, "", "0 / 5000"));
        assert_eq!(s.button(" 
 "), b(false, false, "", "0 / 5000"));
        // 超过字数
        let long = "a".repeat(MAX_CHARS + 1);
        assert_eq!(s.button(&long), b(false, false, OVER_LIMIT_NOTE, "5001 / 5000"));
        // 没有可用引擎
        assert_eq!(TranslateSession::default().button("hello"), b(false, false, "", "5 / 5000"));
        // 正在翻这段原文:加载中,Ctrl+Enter 不重复发
        let r = s.submit("hello").unwrap();
        assert_eq!(s.button("hello"), b(false, true, "", "5 / 5000"));
        assert_eq!(s.submit("hello"), None);
        // 正在翻译时改了原文:可点,提交新的
        assert_eq!(s.button("hello!"), b(true, false, "", "6 / 5000"));
        // 改了语言也一样
        s.set_lang(Side::Target, Lang::En);
        assert!(s.button("hello").enabled && !s.button("hello").loading);
        s.set_lang(Side::Target, Lang::Auto);
        // 结果回来后恢复
        s.on_result(&r, Ok("你好".into()));
        assert_eq!(s.button("hello"), b(true, false, "", "5 / 5000"));
    }

    /// A-19:模式栏的提示文字
    #[test]
    fn a19_rail_tooltip() {
        assert_eq!(rail_tooltip("翻译", Some("Ctrl+T")), "翻译 · Ctrl+T 切换");
        assert_eq!(rail_tooltip("查词", Some("Ctrl+Shift+T")), "查词 · Ctrl+Shift+T 切换");
        assert_eq!(rail_tooltip("查词", None), "查词");
    }

    #[test]
    fn a16_lookup_word() {
        for (sel, want) in [("run", "run"), ("give up", "give up"), ("look forward to", "look forward to"), (" Apple, ", "Apple")] {
            assert_eq!(lookup_word(sel).as_deref(), Some(want), "{sel:?}");
        }
        for sel in ["the quick brown fox", "你好", "run 跑步", "running 跑", "123", "", "  "] {
            assert_eq!(lookup_word(sel), None, "{sel:?}");
        }
    }

    #[test]
    fn a17_button_pos() {
        assert_eq!(lookup_button_pos((100., 50.), (0., 500.), 48.), (104., 52.));
        assert_eq!(lookup_button_pos((480., 50.), (0., 500.), 48.), (428., 52.));
        assert_eq!(lookup_button_pos((30., 50.), (20., 60.), 48.), (20., 52.));
    }

    /// G-05:翻译页和标题栏的切换按钮(都在 `translate_page.rs`)只用主题的颜色,不写死
    #[test]
    fn g05_no_color_literals() {
        // 第 13 阶段 G-05:扫描范围加上 md_style.rs
        for (name, src) in [("translate_page.rs", include_str!("translate_page.rs")), ("md_style.rs", include_str!("md_style.rs"))] {
            for pat in ["Rgb(0x", "rgb(", "rgba(", "hsla(0", "hsla(1", "hsla(2", "hsla(3", "hsla(4", "hsla(5", "hsla(6", "hsla(7", "hsla(8", "hsla(9", "hsla(."] {
                let hits: Vec<_> = src.lines().enumerate().filter(|(_, l)| l.contains(pat)).map(|(i, _)| i + 1).collect();
                assert!(hits.is_empty(), "{name} 第 {hits:?} 行有颜色字面量 {pat}");
            }
        }
    }
}
