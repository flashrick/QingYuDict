//! 主窗口的"阅读"页(第 16 阶段):先测词汇量,再从生词本里选生词,让 AI 按风格、字数和生词百分比
//! 写一篇英文文章;读文章学生词。验收标准见 `docs/验收/第16阶段-生词阅读.md`。
//!
//! - 没测过词汇量时只有测试的说明和"开始测试"(D2);测试见 `reading::quiz`。
//! - 测完分两页(D21):**设置页**左边是生成设置,右边是生词表(可按词频排名、用过几次等排序,
//!   像文件管理器那样点选、Ctrl 多选、Shift 连选,D22 ~ D24);**阅读页**左边是写过的文章,右边是文章。
//! - 文章写好后按词频表逐词核对(`reading::check`):目标生词黄底,超纲词红底,上面一行是实际的
//!   生词占比;超纲词可以让 AI 换简单(D14)。
//! - 文章用 Markdown 文字控件显示(同分析页),可以划选、复制;选中一个英文词旁边出现"查询"。
//! - 最近 30 篇存在本机(`reading_history`)。

use std::collections::HashSet;

use gpui_kit::base::text::{TextView, TextViewState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::article::{Article, GENRES, Request};
use reading::check::{Checked, Kind};
use reading::plan::{self, LENGTHS, MAX_PICK, PERCENTS};
use reading::quiz::{Estimate, Quiz};
use serde_json::{Value, json};
use settings::VocabRecord;

use crate::analyze_page::esc;
use crate::reading_history::{History, Saved, Usage};
use crate::settings_page::SettingsTab;
use crate::theme_ui::Look;
use crate::translate_page::{BoundsCell, LOOKUP_H, LOOKUP_W, LookupButton, PREVIEW_SCROLLBAR_GAP, TextBox, bounds_json, track};
use crate::translate_session::{lookup_button_pos, lookup_word};
use crate::window::{MainWindow, View};

/// 设置页左边设置区的宽度
const SIDE_W: f32 = 330.;
/// 阅读页左边文章列表的宽度
const HIST_W: f32 = 250.;
/// 生词表一行的高度
const ROW_H: f32 = 30.;
/// 目标生词的底色、超纲词的底色
const TARGET_RGB: u32 = 0xE8A317;
const OFF_RGB: u32 = 0xD83A2E;
const NO_SERVICE: &str = "还没有可用的 AI 服务。请在设置 · AI 改句里填写密钥并选用一家";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// 没测过词汇量:说明和"开始测试"
    Intro,
    Testing,
    /// 刚测完:显示结果
    Result,
    /// 设置页:生成设置和生词表
    Setup,
    /// 阅读页:写过的文章和文章
    Read,
}

impl Phase {
    fn id(self) -> &'static str {
        match self {
            Phase::Intro => "intro",
            Phase::Testing => "testing",
            Phase::Result => "result",
            Phase::Setup => "setup",
            Phase::Read => "read",
        }
    }
}

/// 生词表按哪一列排(D22)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortKey {
    /// 词频排名:常用的在前
    Rank,
    /// 用来写过几篇文章
    Used,
    /// 加入生词本的时间
    Added,
    Word,
}

impl SortKey {
    pub(crate) const ALL: [SortKey; 4] = [SortKey::Word, SortKey::Rank, SortKey::Used, SortKey::Added];

    pub(crate) fn slug(self) -> &'static str {
        match self {
            SortKey::Rank => "rank",
            SortKey::Used => "used",
            SortKey::Added => "added",
            SortKey::Word => "word",
        }
    }

    pub(crate) fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.slug() == s)
    }

    fn label(self) -> &'static str {
        match self {
            SortKey::Rank => "词频排名",
            SortKey::Used => "用过",
            SortKey::Added => "加入时间",
            SortKey::Word => "词",
        }
    }

    /// 第一次点这一列时的方向:加入时间新的在前,其余从小到大
    fn default_desc(self) -> bool {
        self == SortKey::Added
    }
}

/// 生词表的一行
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WordRow {
    pub word: String,
    /// 不在词频表里为 `None`(词组、生僻词),排名时总在最后
    pub rank: Option<u32>,
    pub used: u32,
    pub added_ms: i64,
}

/// 排序(D22):相同时依次按排名、加入时间(新的在前)、字母;没有排名的总在最后(不论升降)
pub(crate) fn sort_word_rows(rows: &mut [WordRow], key: SortKey, desc: bool) {
    use std::cmp::Ordering;
    let rank = |a: &WordRow, b: &WordRow| match (a.rank, b.rank) {
        (Some(x), Some(y)) => x.cmp(&y),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => Ordering::Equal,
    };
    let tie = |a: &WordRow, b: &WordRow| {
        rank(a, b).then_with(|| b.added_ms.cmp(&a.added_ms)).then_with(|| a.word.to_lowercase().cmp(&b.word.to_lowercase()))
    };
    rows.sort_by(|a, b| {
        let primary = match key {
            SortKey::Rank => {
                if a.rank.is_none() != b.rank.is_none() {
                    return rank(a, b);
                }
                rank(a, b)
            }
            SortKey::Used => a.used.cmp(&b.used),
            SortKey::Added => a.added_ms.cmp(&b.added_ms),
            SortKey::Word => a.word.to_lowercase().cmp(&b.word.to_lowercase()),
        };
        let primary = if desc { primary.reverse() } else { primary };
        primary.then_with(|| tie(a, b))
    });
}

/// 像文件管理器那样点选(D23)。`rows` 是表里的词(按显示的顺序),`picked` 是已选的词;
/// 点第 `index` 行:单击只选这一个,Ctrl 加上或去掉这一个,Shift 从上次点的那一行连选到这一行
/// (同时按 Ctrl 时加到已选的里面)。返回新的已选(原来的顺序在前)和新的起点
pub(crate) fn click_select(
    rows: &[String],
    picked: &[String],
    anchor: Option<usize>,
    index: usize,
    ctrl: bool,
    shift: bool,
) -> (Vec<String>, Option<usize>) {
    let Some(word) = rows.get(index) else { return (picked.to_vec(), anchor) };
    let same = |a: &String, b: &String| a.eq_ignore_ascii_case(b);
    if shift {
        let a = anchor.filter(|a| *a < rows.len()).unwrap_or(index);
        let range = &rows[a.min(index)..=a.max(index)];
        let mut out: Vec<String> = if ctrl { picked.to_vec() } else { Vec::new() };
        for w in range {
            if !out.iter().any(|p| same(p, w)) {
                out.push(w.clone());
            }
        }
        return (out, Some(a));
    }
    if ctrl {
        let mut out = picked.to_vec();
        match out.iter().position(|p| same(p, word)) {
            Some(i) => {
                out.remove(i);
            }
            None => out.push(word.clone()),
        }
        return (out, Some(index));
    }
    (vec![word.clone()], Some(index))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Busy {
    Generate,
    Simplify,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
    Idle,
    Loading(Busy),
    Failed { message: String, settings: bool, retry: bool, what: Busy },
}

/// 调试接口的阅读页操作:都调用与界面相同的函数
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadingOp {
    StartTest,
    /// 勾 / 取消当前页的一个词
    Toggle(String),
    Next,
    Prev,
    ExitTest,
    /// 模拟认识前 N 名的人做完剩下的题
    AnswerUntil(u32),
    /// 结果页的"开始选生词"
    Continue,
    Retest,
    Pick(String, bool),
    AutoPick,
    ClearPicks,
    Book(u64),
    Percent(u8),
    Length(u32),
    Genre(String),
    Topic(String),
    WithZh(bool),
    Generate,
    Simplify,
    Retry,
    Copy,
    /// 打开历史里的一篇(编号),到阅读页
    Open(i64),
    /// 到设置页或阅读页
    Goto(Phase),
    /// 生词表按某一列排;`None` 时同界面上点表头(再点一次反过来)
    Sort(SortKey, Option<bool>),
    /// 点生词表第 `index` 行(按显示的顺序)
    Click { index: usize, ctrl: bool, shift: bool },
    OpenSettings,
    SelectAll,
    /// 把"查询"按钮放在这个词上(相当于在文章里选中它)
    SelectWord(String),
    Lookup,
}

pub(crate) struct ReadingUi {
    pub phase: Phase,
    pub quiz: Option<Quiz>,
    pub estimate: Option<Estimate>,
    /// 选中的生词,按选的先后
    pub picked: Vec<String>,
    /// 从哪本生词本选;`None` 为当前生词本
    pub book: Option<u64>,
    /// Shift 连选的起点(生词表里的词)
    pub anchor: Option<String>,
    /// 生词用来写过几篇文章
    pub usage: Usage,
    /// 生词表(排好序的);`rows_key` 变了才重算
    pub rows: Vec<WordRow>,
    rows_key: u64,
    pub word_scroll: UniformListScrollHandle,
    pub topic: Entity<InputState>,
    pub state: State,
    pub history: History,
    /// 正在显示的文章(历史里的编号)和它的核对结果
    pub current: Option<i64>,
    pub checked: Option<Checked>,
    /// 等待中的请求的编号:换了文章或重新请求后,旧的结果丢掉
    ticket: u64,
    /// 上一次写文章的要求(重试用)
    last_req: Option<Request>,
    pub view: Entity<TextViewState>,
    pub shown: Option<String>,
    pub lookup: Option<LookupButton>,
    pub copied: bool,
    pub result_bounds: BoundsCell,
    pub generate_bounds: BoundsCell,
    /// 生词本下拉按钮(沙盒检查里真的点开它)
    pub book_bounds: BoundsCell,
}

impl ReadingUi {
    pub(crate) fn new(has_vocab: bool, window: &mut Window, cx: &mut Context<MainWindow>) -> Self {
        let topic = cx.new(|cx| InputState::new(window, cx).placeholder("情节提示(可选):比如 主角是一个厨师"));
        let view = cx.new(|cx| TextViewState::markdown("", cx).selectable(true).scrollable(true));
        let history = History::load(&History::default_path());
        let usage = Usage::load(&Usage::default_path(), &history);
        Self {
            phase: if has_vocab { Phase::Setup } else { Phase::Intro },
            quiz: None,
            estimate: None,
            picked: Vec::new(),
            book: None,
            anchor: None,
            usage,
            rows: Vec::new(),
            rows_key: 0,
            word_scroll: UniformListScrollHandle::new(),
            topic,
            state: State::Idle,
            history,
            current: None,
            checked: None,
            ticket: 0,
            last_req: None,
            view,
            shown: None,
            lookup: None,
            copied: false,
            result_bounds: BoundsCell::default(),
            generate_bounds: BoundsCell::default(),
            book_bounds: BoundsCell::default(),
        }
    }

    fn saved(&self) -> Option<&Saved> {
        self.history.get(self.current?)
    }
}

/// 毫秒时间戳(已加上本地时区的偏移)→ `2026-12-09`
fn day_of(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    // 公历换算(Howard Hinnant 的 civil_from_days)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 生词表"词频排名"一列:名次;不在词频表里的写"词组"或"表外"
fn rank_tag(word: &str, rank: Option<u32>) -> String {
    match rank {
        Some(r) => r.to_string(),
        None if word.trim().contains(' ') => "词组".into(),
        None => "表外".into(),
    }
}

/// 一个词按词包上颜色(每个词单独包,空白留在外面)
fn mark(word: &str, rgb: u32, alpha: u8) -> String {
    format!("<mark style=\"background-color: #{rgb:06X}{alpha:02X}\">{}</mark>", esc(word))
}

/// 文章的 Markdown(D15):标题、正文(目标生词黄底、超纲词红底)、生词表、超纲词、中文翻译
pub(crate) fn article_markdown(s: &Saved, c: &Checked) -> String {
    let a = &s.article;
    let mut md = String::new();
    if !a.title.is_empty() {
        md.push_str(&format!("## {}\n\n", esc(&a.title)));
    }
    for (text, tokens) in a.paragraphs.iter().zip(&c.paragraphs) {
        let mut at = 0;
        let mut line = String::new();
        for t in tokens {
            line.push_str(&esc(&text[at..t.start]));
            let w = &text[t.start..t.end];
            match t.kind {
                Kind::Target(_) => line.push_str(&mark(w, TARGET_RGB, 0x66)),
                Kind::Off => line.push_str(&mark(w, OFF_RGB, 0x2E)),
                _ => line.push_str(&esc(w)),
            }
            at = t.end;
        }
        line.push_str(&esc(&text[at..]));
        md.push_str(&line);
        md.push_str("\n\n");
    }
    md.push_str("### 生词表\n\n| 生词 | 文中出现 | 意思 | 用法 |\n|---|---|---|---|\n");
    for (i, t) in s.targets.iter().enumerate() {
        let g = a.glossary.iter().find(|g| g.word.eq_ignore_ascii_case(t));
        let hits = c.target_hits.get(i).copied().unwrap_or(0);
        let hits = if hits == 0 { "没用上".to_string() } else { format!("{hits} 次") };
        md.push_str(&format!(
            "| **{}** | {} | {} | {} |\n",
            esc(t),
            hits,
            esc(g.map_or("", |g| g.zh.as_str())),
            esc(g.map_or("", |g| g.note.as_str()))
        ));
    }
    md.push('\n');
    if !c.off.is_empty() {
        md.push_str("### 超纲词\n\n");
        let list: Vec<String> =
            c.off.iter().map(|(w, n)| if *n > 1 { format!("{} ×{n}", esc(w)) } else { esc(w) }).collect();
        md.push_str(&list.join(" · "));
        md.push_str("\n\n");
    }
    if !a.zh.is_empty() {
        md.push_str("### 中文翻译\n\n");
        for z in &a.zh {
            md.push_str(&esc(z));
            md.push_str("\n\n");
        }
    }
    md.trim_end().to_string()
}

/// 复制用的纯文字:标题和正文
fn article_text(a: &Article) -> String {
    let mut t = String::new();
    if !a.title.is_empty() {
        t.push_str(&a.title);
        t.push_str("\n\n");
    }
    t.push_str(&a.paragraphs.join("\n\n"));
    t
}

impl MainWindow {
    // ---------------- 设置 ----------------

    fn rd_percent(&self) -> u8 {
        match self.settings.reading.percent {
            0 => plan::DEFAULT_PERCENT,
            p => p,
        }
    }

    fn rd_length(&self) -> u32 {
        match self.settings.reading.length {
            0 => plan::DEFAULT_LENGTH,
            l => l,
        }
    }

    fn rd_genre(&self) -> &'static online::article::Genre {
        online::article::genre(&self.settings.reading.genre)
    }

    fn rd_vocab(&self) -> Option<u32> {
        self.settings.reading.vocab.as_ref().map(|v| v.size)
    }

    fn rd_plan(&self) -> plan::Plan {
        plan::plan(self.rd_length(), self.rd_percent(), self.reading.picked.len())
    }

    /// 选词用的生词本
    fn rd_book(&self) -> Option<&crate::vocab::Book> {
        match self.reading.book {
            Some(id) => self.vocab.book(id).or_else(|| self.vocab.current_book()),
            None => self.vocab.current_book(),
        }
    }

    /// 所有生词本里的词(小写):没被选中的在文章里算超纲(D3)
    fn rd_book_words(&self) -> HashSet<String> {
        self.vocab.books.iter().flat_map(|b| b.words.iter().map(|e| crate::history::key_of(&e.word))).collect()
    }

    // ---------------- 测试 ----------------

    fn rd_start_test(&mut self, cx: &mut Context<Self>) {
        let seed = crate::wordlog::now_ms() as u64 ^ 0x5EED;
        self.reading.quiz = Some(Quiz::new(seed));
        self.reading.estimate = None;
        self.reading.phase = Phase::Testing;
        cx.notify();
    }

    /// 测试结束:记下结果(写进设置文件),显示结果页
    fn rd_finish_test(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.reading.quiz.take() else { return };
        let e = q.estimate();
        self.settings.reading.vocab = Some(VocabRecord {
            size: e.size,
            tested: crate::wordlog::now_ms(),
            fake_ticked: e.fake_ticked,
            fake_total: e.fake_total,
        });
        self.save_settings(cx);
        self.reading.estimate = Some(e);
        self.reading.phase = Phase::Result;
        // 词汇量变了:正在看的文章按新的词汇量?不,核对按写文章时的词汇量,不用重算
        cx.notify();
    }

    fn rd_next(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let q = self.reading.quiz.as_mut().ok_or("没有在测试")?;
        if q.next_page() {
            self.rd_finish_test(cx);
        }
        cx.notify();
        Ok(())
    }

    fn rd_exit_test(&mut self, cx: &mut Context<Self>) {
        self.reading.quiz = None;
        self.reading.phase = if self.rd_vocab().is_some() { Phase::Setup } else { Phase::Intro };
        cx.notify();
    }

    /// 到设置页或阅读页(D21)
    fn rd_goto(&mut self, phase: Phase, cx: &mut Context<Self>) -> Result<(), String> {
        if self.rd_vocab().is_none() {
            return Err("先测词汇量".into());
        }
        match phase {
            Phase::Setup => {}
            Phase::Read => {
                if self.reading.history.items.is_empty() && self.reading.state == State::Idle {
                    return Err("还没有文章".into());
                }
                if self.reading.current.is_none()
                    && let Some(id) = self.reading.history.items.first().map(|s| s.id)
                {
                    self.rd_show(id);
                }
            }
            _ => return Err("只能到设置页或阅读页".into()),
        }
        self.reading.quiz = None;
        self.reading.lookup = None;
        self.reading.phase = phase;
        cx.notify();
        Ok(())
    }

    // ---------------- 生词表 ----------------

    fn rd_sort(&self) -> (SortKey, bool) {
        (SortKey::from_slug(&self.settings.reading.sort).unwrap_or(SortKey::Rank), self.settings.reading.desc)
    }

    /// 生词本、使用次数、排序变了时重排生词表
    pub(crate) fn rd_refresh_rows(&mut self) {
        use std::hash::{Hash, Hasher};
        let (key, desc) = self.rd_sort();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key.slug(), desc, self.reading.usage.version).hash(&mut h);
        match self.rd_book() {
            Some(b) => {
                b.meta.id.hash(&mut h);
                b.words.len().hash(&mut h);
                for e in b.words.iter() {
                    e.at_ms.hash(&mut h);
                }
            }
            None => 0u64.hash(&mut h),
        }
        let k = h.finish();
        if k == self.reading.rows_key && self.reading.rows_key != 0 {
            return;
        }
        let usage = &self.reading.usage;
        let mut rows: Vec<WordRow> = self
            .rd_book()
            .map(|b| {
                b.words
                    .iter()
                    .map(|e| WordRow {
                        word: e.word.clone(),
                        rank: reading::words::word_rank(&e.word),
                        used: usage.get(&e.word).count,
                        added_ms: e.at_ms,
                    })
                    .collect()
            })
            .unwrap_or_default();
        sort_word_rows(&mut rows, key, desc);
        self.reading.rows = rows;
        self.reading.rows_key = k.max(1);
    }

    /// 点表头:换一列按它排;再点同一列反过来
    fn rd_set_sort(&mut self, key: SortKey, desc: Option<bool>, cx: &mut Context<Self>) {
        let (cur, cur_desc) = self.rd_sort();
        let desc = desc.unwrap_or(if cur == key { !cur_desc } else { key.default_desc() });
        self.rd_set(
            |r| {
                r.sort = if key == SortKey::Rank { String::new() } else { key.slug().to_string() };
                r.desc = desc;
            },
            cx,
        );
        self.rd_refresh_rows();
    }

    /// 点生词表的一行(D23)
    fn rd_click(&mut self, index: usize, ctrl: bool, shift: bool, cx: &mut Context<Self>) -> Result<(), String> {
        self.rd_refresh_rows();
        let words: Vec<String> = self.reading.rows.iter().map(|r| r.word.clone()).collect();
        if index >= words.len() {
            return Err(format!("生词表只有 {} 行", words.len()));
        }
        let anchor = self.reading.anchor.as_ref().and_then(|a| words.iter().position(|w| w.eq_ignore_ascii_case(a)));
        let (mut picked, anchor) = click_select(&words, &self.reading.picked, anchor, index, ctrl, shift);
        let mut note = None;
        if picked.len() > MAX_PICK {
            picked.truncate(MAX_PICK);
            note = Some(format!("最多选 {MAX_PICK} 个生词,只选了前 {MAX_PICK} 个"));
        }
        self.reading.picked = picked;
        self.reading.anchor = anchor.and_then(|i| words.get(i).cloned());
        cx.notify();
        match note {
            Some(n) => Err(n),
            None => Ok(()),
        }
    }

    // ---------------- 选词 ----------------

    fn rd_pick(&mut self, word: &str, on: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let w = word.trim();
        if w.is_empty() {
            return Err("词是空的".into());
        }
        let pos = self.reading.picked.iter().position(|p| p.eq_ignore_ascii_case(w));
        match (on, pos) {
            (true, None) => {
                if self.reading.picked.len() >= MAX_PICK {
                    return Err(format!("最多选 {MAX_PICK} 个生词"));
                }
                self.reading.picked.push(w.to_string());
            }
            (false, Some(i)) => {
                self.reading.picked.remove(i);
            }
            _ => {}
        }
        cx.notify();
        Ok(())
    }

    /// "按推荐数选"(D11、D24):按生词表现在的顺序选前面的几个(默认按词频排名,即最常用的)
    fn rd_auto_pick(&mut self, cx: &mut Context<Self>) {
        self.rd_refresh_rows();
        let n = self.rd_plan().recommended;
        self.reading.picked = self.reading.rows.iter().take(n).map(|r| r.word.clone()).collect();
        self.reading.anchor = None;
        cx.notify();
    }

    fn rd_set_book(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        if self.vocab.book(id).is_none() {
            return Err(format!("没有编号为 {id} 的生词本"));
        }
        self.reading.book = Some(id);
        self.reading.anchor = None;
        self.rd_refresh_rows();
        self.reading.word_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
        Ok(())
    }

    fn rd_set(&mut self, f: impl FnOnce(&mut settings::ReadingSettings), cx: &mut Context<Self>) {
        let before = self.settings.reading.clone();
        f(&mut self.settings.reading);
        if self.settings.reading != before {
            self.save_settings(cx);
        }
        cx.notify();
    }

    // ---------------- 生成 ----------------

    fn rd_request(&self, cx: &App) -> Result<Request, String> {
        let vocab = self.rd_vocab().ok_or("先测词汇量")?;
        if self.reading.picked.is_empty() {
            return Err("先选生词".into());
        }
        let p = self.rd_plan();
        Ok(Request {
            genre: self.rd_genre().id.to_string(),
            topic: self.reading.topic.read(cx).value().trim().to_string(),
            length: self.rd_length(),
            vocab,
            cefr: reading::cefr(vocab).to_string(),
            targets: self.reading.picked.clone(),
            reps: p.reps,
            percent: self.rd_percent(),
            with_zh: self.settings.reading.with_zh,
        })
    }

    /// "生成文章"
    pub(crate) fn rd_generate(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if matches!(self.reading.state, State::Loading(_)) {
            return Err("正在生成".into());
        }
        let req = self.rd_request(cx)?;
        self.rd_send(req, None, cx);
        Ok(())
    }

    /// "把超纲词换简单"
    fn rd_simplify(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if matches!(self.reading.state, State::Loading(_)) {
            return Err("正在生成".into());
        }
        let s = self.reading.saved().ok_or("还没有文章")?.clone();
        let hard: Vec<String> = self.reading.checked.as_ref().map(|c| c.off.iter().map(|(w, _)| w.clone()).collect()).unwrap_or_default();
        if hard.is_empty() {
            return Err("没有超纲词".into());
        }
        let p = plan::plan(s.length, s.percent, s.targets.len());
        let req = Request {
            genre: s.genre.clone(),
            topic: s.topic.clone(),
            length: s.length,
            vocab: s.vocab,
            cefr: reading::cefr(s.vocab).to_string(),
            targets: s.targets.clone(),
            reps: p.reps,
            percent: s.percent,
            with_zh: s.with_zh,
        };
        self.rd_send(req, Some((s.id, s.article, hard)), cx);
        Ok(())
    }

    fn rd_retry(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        match &self.reading.state {
            State::Failed { what: Busy::Simplify, .. } => {
                self.reading.state = State::Idle;
                self.rd_simplify(cx)
            }
            State::Failed { what: Busy::Generate, .. } => {
                let req = self.reading.last_req.clone().ok_or("没有可以重试的请求")?;
                self.rd_send(req, None, cx);
                Ok(())
            }
            _ => Err("没有出错".into()),
        }
    }

    fn rd_send(&mut self, req: Request, base: Option<(i64, Article, Vec<String>)>, cx: &mut Context<Self>) {
        let what = if base.is_some() { Busy::Simplify } else { Busy::Generate };
        self.reading.ticket += 1;
        let ticket = self.reading.ticket;
        self.reading.lookup = None;
        if base.is_none() {
            self.reading.last_req = Some(req.clone());
        }
        // 写新文章:到阅读页等(D22);出错的说明也只在文章区显示,所以先切页
        if what == Busy::Generate {
            self.reading.phase = Phase::Read;
        }
        let (config, provider) = self.ai_current();
        let Some(config) = config else {
            self.reading.state = State::Failed { message: NO_SERVICE.into(), settings: true, retry: false, what };
            cx.notify();
            return;
        };
        let base_id = base.as_ref().map(|b| b.0);
        let Some(rx) = self.store.ai_article(config, req.clone(), base.map(|(_, a, h)| (a, h))) else {
            self.reading.state =
                State::Failed { message: "网络线程没有启动".into(), settings: false, retry: false, what };
            cx.notify();
            return;
        };
        self.reading.state = State::Loading(what);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
            let _ = this.update(cx, |this: &mut MainWindow, cx| {
                if this.reading.ticket != ticket {
                    return;
                }
                match result {
                    Ok(article) => {
                        let saved = match base_id {
                            Some(id) => this.reading.history.replace(id, article).map(|_| id),
                            None => this.reading.history.add(Saved {
                                id: crate::wordlog::now_ms(),
                                article,
                                targets: req.targets.clone(),
                                percent: req.percent,
                                genre: req.genre.clone(),
                                length: req.length,
                                vocab: req.vocab,
                                with_zh: req.with_zh,
                                topic: req.topic.clone(),
                            }),
                        };
                        if base_id.is_none() {
                            let now = crate::wordlog::now_ms();
                            if let Err(e) = this.reading.usage.add(&req.targets, now) {
                                this.set_status(format!("阅读:使用次数没能存下:{e}"), cx);
                            }
                        }
                        match saved {
                            Ok(id) => this.rd_show(id),
                            // 写不进文件:内存里已经有了,照样显示
                            Err(e) => {
                                this.set_status(format!("阅读:文章没能存进历史:{e}"), cx);
                                if let Some(first) = this.reading.history.items.first().map(|s| s.id) {
                                    this.rd_show(base_id.unwrap_or(first));
                                }
                            }
                        }
                        this.reading.state = State::Idle;
                    }
                    Err(e) => {
                        let (message, settings, retry) = crate::ai_analysis::failure(&provider, &e);
                        this.reading.state = State::Failed { message, settings, retry, what };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 显示历史里的一篇:按它写成时的词汇量核对
    fn rd_show(&mut self, id: i64) {
        let book = self.rd_book_words();
        let Some(s) = self.reading.history.get(id) else { return };
        let checked = reading::check::check(&s.article.paragraphs, &s.targets, s.vocab, &book);
        self.reading.current = Some(id);
        self.reading.checked = Some(checked);
        self.reading.copied = false;
        self.reading.lookup = None;
    }

    fn rd_open(&mut self, id: i64, cx: &mut Context<Self>) -> Result<(), String> {
        if self.reading.history.get(id).is_none() {
            return Err(format!("历史里没有编号为 {id} 的文章"));
        }
        if matches!(self.reading.state, State::Failed { .. }) {
            self.reading.state = State::Idle;
        }
        self.rd_show(id);
        self.reading.phase = Phase::Read;
        cx.notify();
        Ok(())
    }

    fn rd_copy(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let t = article_text(&self.reading.saved().ok_or("还没有文章")?.article);
        crate::debug::log::write_clipboard(&t, cx);
        self.reading.copied = true;
        cx.notify();
        Ok(())
    }

    // ---------------- 查询 ----------------

    fn rd_selection_changed(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let word = lookup_word(&self.reading.view.read(cx).selected_text());
        self.rd_place_lookup(word, at, cx);
    }

    fn rd_place_lookup(&mut self, word: Option<String>, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(word) = word else {
            if self.reading.lookup.take().is_some() {
                cx.notify();
            }
            return;
        };
        let area = self.reading.result_bounds.get();
        let pos = at
            .map(|p| (f32::from(p.x), f32::from(p.y)))
            .or_else(|| area.map(|b| (f32::from(b.origin.x) + 8., f32::from(b.origin.y) + 8.)));
        let Some((x, y)) = pos else { return };
        let left = area.map_or(0., |b| f32::from(b.origin.x));
        let right = f32::from(self.window_width) - 12.;
        let (x, y) = if at.is_some() { lookup_button_pos((x, y), (left, right), LOOKUP_W) } else { (x, y) };
        self.reading.lookup = Some(LookupButton { word, x, y, from: TextBox::Result });
        cx.notify();
    }

    fn rd_lookup(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let b = self.reading.lookup.take().ok_or("没有查询按钮")?;
        let at = ::platform::screen::client_rect_on_screen(self.own_hwnd).map(|r| {
            let s = self.scale_factor;
            (r.left + ((b.x + LOOKUP_W / 2.) * s) as i32, r.top + ((b.y + LOOKUP_H) * s) as i32)
        });
        let opts = crate::popup::ShowOpts { origin: crate::popup::Origin::Translate, activate: true };
        self.show_popup(crate::selection::Selection::Lookup(b.word), at, None, opts, cx);
        cx.notify();
        Ok(())
    }

    // ---------------- 调试 ----------------

    pub(crate) fn reading_op(&mut self, op: ReadingOp, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let testing = |this: &mut Self| -> Result<(), String> {
            if this.reading.phase == Phase::Testing { Ok(()) } else { Err("没有在测试".into()) }
        };
        match op {
            ReadingOp::StartTest | ReadingOp::Retest => self.rd_start_test(cx),
            ReadingOp::Toggle(w) => {
                testing(self)?;
                let q = self.reading.quiz.as_mut().ok_or("没有在测试")?;
                if !q.toggle_word(&w) {
                    return Err(format!("这一页没有 {w}"));
                }
                cx.notify();
            }
            ReadingOp::Next => {
                testing(self)?;
                self.rd_next(cx)?;
            }
            ReadingOp::Prev => {
                testing(self)?;
                self.reading.quiz.as_mut().ok_or("没有在测试")?.prev_page();
                cx.notify();
            }
            ReadingOp::ExitTest => {
                testing(self)?;
                self.rd_exit_test(cx);
            }
            ReadingOp::AnswerUntil(n) => {
                testing(self)?;
                self.reading.quiz.as_mut().ok_or("没有在测试")?.answer_until(n);
                self.rd_finish_test(cx);
            }
            ReadingOp::Continue => {
                if self.reading.phase != Phase::Result {
                    return Err("不在结果页".into());
                }
                self.reading.phase = Phase::Setup;
                cx.notify();
            }
            ReadingOp::Pick(w, on) => self.rd_pick(&w, on, cx)?,
            ReadingOp::AutoPick => self.rd_auto_pick(cx),
            ReadingOp::ClearPicks => {
                self.reading.picked.clear();
                self.reading.anchor = None;
                cx.notify();
            }
            ReadingOp::Book(id) => self.rd_set_book(id, cx)?,
            ReadingOp::Percent(p) => {
                if !PERCENTS.contains(&p) {
                    return Err(format!("百分比应为 {PERCENTS:?} 之一"));
                }
                self.rd_set(|r| r.percent = p, cx);
            }
            ReadingOp::Length(l) => {
                if !LENGTHS.contains(&l) {
                    return Err(format!("字数应为 {LENGTHS:?} 之一"));
                }
                self.rd_set(|r| r.length = l, cx);
            }
            ReadingOp::Genre(g) => {
                if !GENRES.iter().any(|x| x.id == g) {
                    return Err(format!("没有这个风格: {g}"));
                }
                self.rd_set(|r| r.genre = g, cx);
            }
            ReadingOp::Topic(t) => {
                self.reading.topic.update(cx, |s, cx| s.set_value(t, window, cx));
                cx.notify();
            }
            ReadingOp::WithZh(on) => self.rd_set(|r| r.with_zh = on, cx),
            ReadingOp::Generate => {
                if !matches!(self.reading.phase, Phase::Setup | Phase::Read) {
                    return Err("先测词汇量".into());
                }
                self.rd_generate(cx)?;
            }
            ReadingOp::Goto(p) => self.rd_goto(p, cx)?,
            ReadingOp::Sort(key, desc) => self.rd_set_sort(key, desc, cx),
            ReadingOp::Click { index, ctrl, shift } => self.rd_click(index, ctrl, shift, cx)?,
            ReadingOp::Simplify => self.rd_simplify(cx)?,
            ReadingOp::Retry => self.rd_retry(cx)?,
            ReadingOp::Copy => self.rd_copy(cx)?,
            ReadingOp::Open(id) => self.rd_open(id, cx)?,
            ReadingOp::OpenSettings => self.set_view(View::Settings(SettingsTab::Ai), window, cx),
            ReadingOp::SelectAll => {
                if self.reading.shown.is_none() {
                    return Err("还没有文章".into());
                }
                self.reading.view.update(cx, |s, cx| s.select_all(cx));
                self.rd_selection_changed(None, cx);
            }
            ReadingOp::SelectWord(w) => {
                if self.reading.shown.is_none() {
                    return Err("还没有文章".into());
                }
                self.rd_place_lookup(lookup_word(&w), None, cx);
            }
            ReadingOp::Lookup => self.rd_lookup(cx)?,
        }
        Ok(())
    }

    /// 调试状态的 `reading`
    pub(crate) fn reading_state(&self, cx: &App) -> Value {
        let r = &self.reading;
        let vocab = self.settings.reading.vocab.as_ref().map(|v| {
            json!({
                "size": v.size, "cefr": reading::cefr(v.size), "tested": v.tested,
                "fake_ticked": v.fake_ticked, "fake_total": v.fake_total,
            })
        });
        let quiz = r.quiz.as_ref().map(|q| {
            json!({
                "page": q.page, "pages": q.pages.len(), "last": q.is_last(),
                "words": q.current().iter().map(|i| i.word).collect::<Vec<_>>(),
                "ticked": q.ticked[q.page],
            })
        });
        let estimate = r.estimate.as_ref().map(|e| {
            json!({"size": e.size, "doubtful": e.doubtful(), "fake_ticked": e.fake_ticked, "fake_total": e.fake_total})
        });
        let p = self.rd_plan();
        let (state, busy, message, settings, retry) = match &r.state {
            State::Idle => ("idle", None, None, false, false),
            State::Loading(b) => ("loading", Some(*b), None, false, false),
            State::Failed { message, settings, retry, what } => ("failed", Some(*what), Some(message.clone()), *settings, *retry),
        };
        let busy = busy.map(|b| match b {
            Busy::Generate => "generate",
            Busy::Simplify => "simplify",
        });
        let article = r.saved().map(|s| {
            json!({
                "id": s.id, "title": s.article.title, "paragraphs": s.article.paragraphs,
                "glossary": s.article.glossary.len(), "zh": s.article.zh.len(), "targets": s.targets,
                "percent": s.percent, "genre": s.genre, "length": s.length, "vocab": s.vocab,
            })
        });
        let stats = r.checked.as_ref().map(|c| {
            json!({
                "total": c.total, "unknown_pct": c.unknown_pct, "target_hits": c.target_hits,
                "targets_used": c.targets_used(), "off": c.off.iter().map(|(w, n)| json!([w, n])).collect::<Vec<_>>(),
            })
        });
        let book = self.rd_book();
        // 分几块拼:一个 json! 里键太多会碰到宏的递归上限
        let mut v = json!({
            "phase": r.phase.id(),
            "vocab": vocab,
            "quiz": quiz,
            "estimate": estimate,
            "book": book.map(|b| b.meta.id),
            "book_words": book.map_or(0, |b| b.words.len()),
            "picked": r.picked,
        });
        v["plan"] = json!({
            "recommended": p.recommended, "reps": p.reps, "expected_pct": p.expected_pct,
            "too_many": p.too_many.map(|(n, l)| json!({"max": n, "length": l})),
        });
        v["percent"] = json!(self.rd_percent());
        v["length"] = json!(self.rd_length());
        v["genre"] = json!(self.rd_genre().id);
        v["with_zh"] = json!(self.settings.reading.with_zh);
        v["topic"] = json!(r.topic.read(cx).value().to_string());
        v["state"] = json!(state);
        v["busy"] = json!(busy);
        v["message"] = json!(message);
        v["settings_button"] = json!(settings);
        v["retry_button"] = json!(retry);
        v["article"] = json!(article);
        v["stats"] = json!(stats);
        v["copied"] = json!(r.copied);
        let (sort, desc) = self.rd_sort();
        v["sort"] = json!({"key": sort.slug(), "desc": desc});
        v["anchor"] = json!(r.anchor);
        v["rows"] = json!(r.rows.iter().map(|w| json!({"word": w.word, "rank": w.rank, "used": w.used})).collect::<Vec<_>>());
        v["history"] = json!(r.history.items.iter().map(|s| json!({"id": s.id, "title": s.article.title})).collect::<Vec<_>>());
        v["markdown"] = json!(r.shown);
        v["selected"] = json!(r.view.read(cx).selected_text());
        v["lookup"] = json!(r.lookup.as_ref().map(|b| json!({"word": b.word, "x": b.x, "y": b.y})));
        v["layout"] = json!({
            "result": bounds_json(&r.result_bounds),
            "generate": bounds_json(&r.generate_bounds),
            "book": bounds_json(&r.book_bounds),
        });
        v
    }

    // ---------------- 界面 ----------------

    pub(crate) fn render_reading_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.rd_refresh_rows();
        // 文章的 Markdown 变了才放进文字控件(放进去会清掉选区)
        let md = match (self.reading.saved(), &self.reading.checked) {
            (Some(s), Some(c)) => Some(article_markdown(s, c)),
            _ => None,
        };
        if md != self.reading.shown {
            let t = md.clone().unwrap_or_default();
            self.reading.view.update(cx, |s, cx| s.set_text(&t, cx));
            self.reading.shown = md;
            self.reading.lookup = None;
        }
        let look = self.look.clone();
        let pad = match look.theme.shape.paper_card {
            Some((inset, _)) => px(inset.max(6.)),
            None => px(12.),
        };
        let body: AnyElement = match self.reading.phase {
            Phase::Intro => self.render_rd_intro(&look, cx).into_any_element(),
            Phase::Testing => self.render_rd_quiz(&look, cx).into_any_element(),
            Phase::Result => self.render_rd_result(&look, cx).into_any_element(),
            Phase::Setup => h_flex()
                .size_full()
                .items_start()
                .gap(pad)
                .child(self.render_rd_side(&look, cx))
                .child(self.render_rd_words(&look, cx))
                .into_any_element(),
            Phase::Read => h_flex()
                .size_full()
                .items_start()
                .gap(pad)
                .child(self.render_rd_history(&look, cx))
                .child(self.render_rd_article(&look, cx))
                .into_any_element(),
        };
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .px(pad)
            .py(pad)
            .child(body)
            .children(self.render_rd_lookup(cx))
    }

    /// 纸面卡片(同分析页的结果区)
    fn rd_card(look: &Look) -> Div {
        let card = v_flex().bg(look.paper_bg).text_color(look.paper_text);
        match look.theme.shape.paper_card {
            Some((_, border)) => card.border(px(border)).border_color(look.paper_line).rounded(look.radius),
            None => card.border_t(look.line).border_color(look.shell_line),
        }
    }

    fn render_rd_intro(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let p = |t: &'static str| div().text_sm().text_color(look.paper_muted).line_height(relative(1.6)).child(t);
        div().size_full().flex().justify_center().pt_8().child(
            Self::rd_card(look)
                .w(px(560.))
                .p_6()
                .gap_3()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("先测一下词汇量"))
                .child(p("阅读页会用你生词本里的词,让 AI 按你的水平写一篇英文文章:除了你要学的生词,其他的词都尽量是你认识的。研究表明,一篇文章里约 98% 的词认识时,读起来不费力,又能从上下文记住新词。"))
                .child(p("为此要先知道你认识多少词。测试分 7 页,每页勾出你认识的词(看到能想起意思就算认识),大约 2 ~ 3 分钟。"))
                .child(p("有些词是编造的假词,不认识就别勾;勾了假词,结果会被扣掉。"))
                .child(
                    h_flex().pt_2().child(
                        Button::new("rd-start-test")
                            .primary()
                            .label("开始测试")
                            .on_click(cx.listener(|this, _, _, cx| this.rd_start_test(cx))),
                    ),
                ),
        )
    }

    fn render_rd_quiz(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(q) = &self.reading.quiz else { return div().into_any_element() };
        let page = q.page;
        let chips = q.current().iter().zip(&q.ticked[page]).enumerate().map(|(i, (it, on))| {
            Button::new(("rd-quiz", i))
                .label(it.word)
                .min_w(px(120.))
                .h(px(36.))
                .when_else(*on, |b| b.primary(), |b| b.outline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(q) = this.reading.quiz.as_mut() {
                        q.toggle(i);
                        cx.notify();
                    }
                }))
        });
        let ticked = q.ticked[page].iter().filter(|t| **t).count();
        div()
            .size_full()
            .flex()
            .justify_center()
            .pt_6()
            .child(
                Self::rd_card(look)
                    .w(px(680.))
                    .p_6()
                    .gap_4()
                    .child(
                        h_flex()
                            .items_center()
                            .child(div().flex_1().text_lg().font_weight(FontWeight::SEMIBOLD).child("词汇量测试"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(look.paper_muted)
                                    .child(format!("第 {} / {} 页", page + 1, q.pages.len())),
                            ),
                    )
                    .child(div().text_sm().text_color(look.paper_muted).child(
                        "点一下勾出你认识的词(看到能想起意思)。有些是编造的假词,不认识就别勾。越往后越难,认识的少会提前结束。",
                    ))
                    .child(h_flex().flex_wrap().gap_2().children(chips))
                    .child(
                        h_flex()
                            .pt_2()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("rd-quiz-exit")
                                    .ghost()
                                    .label("退出测试")
                                    .on_click(cx.listener(|this, _, _, cx| this.rd_exit_test(cx))),
                            )
                            .child(div().flex_1().text_xs().text_color(look.paper_muted).child(format!("这一页勾了 {ticked} 个")))
                            .child(
                                Button::new("rd-quiz-prev")
                                    .ghost()
                                    .label("上一页")
                                    .disabled(page == 0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(q) = this.reading.quiz.as_mut() {
                                            q.prev_page();
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("rd-quiz-next")
                                    .primary()
                                    .min_w(px(100.))
                                    .label(if q.is_last() { "完成" } else { "下一页" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let _ = this.rd_next(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_rd_result(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(e) = &self.reading.estimate else { return div().into_any_element() };
        let warn = e.doubtful().then(|| {
            div()
                .text_sm()
                .text_color(crate::theme_ui::hsla(render::theme::Rgb(OFF_RGB)))
                .child(format!("你勾了 {} 个假词(共 {} 个),结果可能偏高,建议重测。", e.fake_ticked, e.fake_total))
        });
        div()
            .size_full()
            .flex()
            .justify_center()
            .pt_8()
            .child(
                Self::rd_card(look)
                    .w(px(560.))
                    .p_6()
                    .gap_3()
                    .child(div().text_sm().text_color(look.paper_muted).child("你的词汇量大约是"))
                    .child(
                        h_flex()
                            .gap_3()
                            .items_end()
                            .child(div().text_3xl().font_weight(FontWeight::BOLD).text_color(look.accent).child(format!("{} 词", e.size)))
                            .child(div().pb_1().text_base().text_color(look.paper_muted).child(format!("约 CEFR {}", reading::cefr(e.size)))),
                    )
                    .children(warn)
                    .child(div().text_sm().text_color(look.paper_muted).line_height(relative(1.6)).child(
                        "这是按词频估的:你认识的大致是最常用的这么多个词。写文章时,除了你选的生词,AI 会尽量只用这个范围里的词。随时可以重测。",
                    ))
                    .child(
                        h_flex()
                            .pt_2()
                            .gap_2()
                            .child(
                                Button::new("rd-continue")
                                    .primary()
                                    .label("开始选生词")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reading.phase = Phase::Setup;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rd-retest")
                                    .ghost()
                                    .label("重新测试")
                                    .on_click(cx.listener(|this, _, _, cx| this.rd_start_test(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 小标题
    fn rd_label(look: &Look, t: impl Into<SharedString>) -> Div {
        div().text_xs().font_weight(FontWeight::MEDIUM).text_color(look.shell_muted).child(t.into())
    }

    /// 左边:词汇量、生词、百分比、字数、风格、情节提示、中文翻译、"生成文章"
    fn render_rd_side(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.reading;
        let vocab = self.settings.reading.vocab.clone().unwrap_or_default();
        let percent = self.rd_percent();
        let length = self.rd_length();
        let genre = self.rd_genre().id;
        let p = self.rd_plan();
        let loading = matches!(r.state, State::Loading(Busy::Generate));
        let doubtful = vocab.fake_total > 0 && vocab.fake_ticked as f32 / vocab.fake_total as f32 > reading::quiz::FAKE_WARN;

        // 词汇量
        let vocab_row = v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("词汇量 约 {} 词", vocab.size)))
                    .child(div().text_xs().text_color(look.shell_muted).child(format!("CEFR {}", reading::cefr(vocab.size))))
                    .child(div().flex_1())
                    .child(
                        Button::new("rd-side-retest")
                            .ghost()
                            .xsmall()
                            .label("重新测试")
                            .on_click(cx.listener(|this, _, _, cx| this.rd_start_test(cx))),
                    ),
            )
            .child(div().text_xs().text_color(look.shell_muted).child(if doubtful {
                format!("测于 {} · 勾了假词,可能偏高", day_of(vocab.tested + ::platform::time::utc_offset_ms()))
            } else {
                format!("测于 {}", day_of(vocab.tested + ::platform::time::utc_offset_ms()))
            }));

        // 选好的生词(在右边的生词表里选)
        let chips = h_flex().flex_wrap().gap_1().children(r.picked.iter().enumerate().map(|(i, w)| {
            let word = w.clone();
            Button::new(("rd-chip", i)).xsmall().outline().label(format!("{w} ×")).on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.rd_pick(&word, false, cx);
            }))
        }));
        let words_section = v_flex()
            .gap_1()
            .child(Self::rd_label(look, format!("要学的生词({} / 推荐 {})", r.picked.len(), p.recommended)))
            .child(if r.picked.is_empty() {
                div().text_xs().text_color(look.shell_muted).child("在右边的生词表里选,或点\"按推荐数选\"").into_any_element()
            } else {
                chips.into_any_element()
            });
        // 写过的文章:一张显眼的卡片,点了去阅读页(D28)
        let n_hist = r.history.items.len();
        let can_read = n_hist > 0 || r.state != State::Idle;
        let latest = if loading {
            "正在写新文章…".to_string()
        } else if let Some(s) = r.history.items.first() {
            let title = if s.article.title.is_empty() { "(无题)" } else { s.article.title.as_str() };
            let now = crate::wordlog::now_ms();
            format!("最新:{title} · {}", crate::vocab_page::time_text(s.id, now, ::platform::time::utc_offset_ms()))
        } else {
            "还没有。写好的文章都存在这里,可以随时回来读".to_string()
        };
        let history_link = h_flex()
            .id("rd-to-read")
            .w_full()
            .px_3()
            .py_2p5()
            .gap_3()
            .items_center()
            .rounded(look.radius)
            .border_1()
            .border_color(if can_read { look.accent } else { look.shell_line })
            .bg(if can_read { look.accent_soft } else { look.paper_bg })
            .when(can_read, |el| {
                el.cursor_pointer().hover(|st| st.bg(look.hover)).on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.rd_goto(Phase::Read, cx);
                }))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(36.))
                    .rounded(look.radius)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if can_read { look.accent } else { look.shell_line })
                    .child(Icon::new(Lucide::BookOpenText).text_color(look.accent_on)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("写过的文章"))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if can_read { look.accent } else { look.shell_muted })
                                    .child(format!("{n_hist} 篇")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(look.shell_muted)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(latest),
                    ),
            )
            .when(can_read, |el| {
                el.child(Icon::new(Lucide::ChevronRight).text_color(look.accent).flex_shrink_0())
            });

        // 百分比、字数、风格
        let percents = h_flex().gap_1().children(PERCENTS.into_iter().map(|v| {
            Button::new(("rd-pct", v as usize))
                .small()
                .label(format!("{v}%"))
                .when_else(v == percent, |b| b.primary(), |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| this.rd_set(|r| r.percent = v, cx)))
        }));
        let lengths = h_flex().gap_1().children(LENGTHS.into_iter().map(|v| {
            Button::new(("rd-len", v as usize))
                .small()
                .label(format!("{v}"))
                .when_else(v == length, |b| b.primary(), |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| this.rd_set(|r| r.length = v, cx)))
        }));
        let genres = h_flex().flex_wrap().gap_1().children(GENRES.iter().enumerate().map(|(i, g)| {
            let id = g.id;
            Button::new(("rd-genre", i))
                .xsmall()
                .label(g.label)
                .when_else(id == genre, |b| b.primary(), |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| this.rd_set(|r| r.genre = id.to_string(), cx)))
        }));

        // 计划与提示
        let plan_line = if r.picked.is_empty() {
            format!("按设定,这篇可以放约 {} 个生词,每个出现 2 次", p.recommended)
        } else {
            format!(
                "{} 个生词 × 每个约 {} 次,预计生词约 {:.1}%",
                r.picked.len(),
                p.reps,
                p.expected_pct
            )
        };
        let too_many = p.too_many.map(|(max, len)| {
            let more = match len {
                Some(l) => format!(",或把字数加到 {l}"),
                None => String::new(),
            };
            div()
                .text_xs()
                .text_color(crate::theme_ui::hsla(render::theme::Rgb(OFF_RGB)))
                .child(format!("选的生词偏多,文章会比设定的难;建议减到 {max} 个{more}"))
        });
        let with_zh = self.settings.reading.with_zh;
        let can = !r.picked.is_empty() && !loading;

        v_flex()
            .id("rd-side")
            .w(px(SIDE_W))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(vocab_row)
            .child(history_link)
            .child(words_section)
            .child(v_flex().gap_1().child(Self::rd_label(look, "生词百分比")).child(percents).child(
                div().text_xs().text_color(look.shell_muted).child(plan::percent_note(percent)),
            ))
            .child(v_flex().gap_1().child(Self::rd_label(look, "字数(英文词)")).child(lengths))
            .child(v_flex().gap_1().child(Self::rd_label(look, "风格")).child(genres))
            .child(Input::new(&r.topic).small())
            .child(
                Checkbox::new("rd-zh")
                    .small()
                    .checked(with_zh)
                    .label("附中文翻译(回复会长一倍,慢一些)")
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        let on = *on;
                        this.rd_set(|r| r.with_zh = on, cx)
                    })),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(look.shell_muted).child(plan_line))
                    .children(too_many),
            )
            .child(
                div().relative().pb_2().child(track(r.generate_bounds.clone())).child(
                    Button::new("rd-generate")
                        .primary()
                        .w_full()
                        .h(px(38.))
                        .font_weight(FontWeight::MEDIUM)
                        .label(if loading { "正在写…" } else if r.picked.is_empty() { "先选生词" } else { "生成文章" })
                        .loading(loading)
                        .disabled(!can)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(e) = this.rd_generate(cx) {
                                this.set_status(e, cx);
                            }
                        })),
                ),
            )
    }

    /// 设置页右边:生词表(D22 ~ D24)
    fn render_rd_words(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.reading;
        let p = self.rd_plan();
        let (sort, desc) = self.rd_sort();
        let book = self.rd_book();
        let book_name = book.map_or("生词本".to_string(), |b| b.meta.name.clone());
        let book_id = book.map(|b| b.meta.id);
        let books: Vec<(u64, String)> = self.vocab.books.iter().map(|b| (b.meta.id, b.meta.name.clone())).collect();
        let this = cx.entity().downgrade();
        let book_menu = Button::new("rd-book").ghost().small().label(book_name).dropdown_caret(true).dropdown_menu(
            move |mut menu, _, _| {
                for (id, name) in &books {
                    let this = this.clone();
                    let id = *id;
                    menu = menu.item(crate::theme_ui::menu_item(name.clone(), Some(id) == book_id).on_click(
                        move |_, _, cx| {
                            let _ = this.update(cx, |m, cx| m.rd_set_book(id, cx));
                        },
                    ));
                }
                menu
            },
        );
        let total = r.rows.len();
        let toolbar = h_flex()
            .h(px(42.))
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .items_center()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("生词"))
            .child(div().relative().child(track(r.book_bounds.clone())).child(book_menu))
            .child(div().text_xs().text_color(look.paper_muted).child(format!("共 {total} 个 · 已选 {}", r.picked.len())))
            .child(div().flex_1())
            .child(
                Button::new("rd-auto")
                    .ghost()
                    .small()
                    .label(format!("按推荐数选({})", p.recommended))
                    .disabled(total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.rd_auto_pick(cx))),
            )
            .child(
                Button::new("rd-clear")
                    .ghost()
                    .small()
                    .label("清空")
                    .disabled(r.picked.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reading.picked.clear();
                        this.reading.anchor = None;
                        cx.notify();
                    })),
            );
        let header_cell = |key: SortKey, w: Option<f32>, cx: &mut Context<Self>| {
            let arrow = if sort == key { if desc { " ↓" } else { " ↑" } } else { "" };
            div()
                .id(SharedString::from(format!("rd-sort-{}", key.slug())))
                .map(|el| match w {
                    Some(w) => el.w(px(w)).flex_shrink_0(),
                    None => el.flex_1().min_w_0(),
                })
                .cursor_pointer()
                .hover(|s| s.text_color(look.paper_text))
                .when(sort == key, |el| el.text_color(look.paper_text).font_weight(FontWeight::MEDIUM))
                .child(format!("{}{arrow}", key.label()))
                .on_click(cx.listener(move |this, _, _, cx| this.rd_set_sort(key, None, cx)))
        };
        let header = h_flex()
            .h(px(30.))
            .flex_shrink_0()
            .px_3()
            .gap_3()
            .items_center()
            .text_xs()
            .text_color(look.paper_muted)
            .border_t(look.line)
            .border_b(look.line)
            .border_color(look.paper_line)
            .child(div().w(px(16.)).flex_shrink_0())
            .child(header_cell(SortKey::Word, None, cx))
            .child(header_cell(SortKey::Rank, Some(72.), cx))
            .child(header_cell(SortKey::Used, Some(56.), cx))
            .child(header_cell(SortKey::Added, Some(80.), cx));
        let body: AnyElement = if total == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_sm()
                .text_color(look.paper_muted)
                .child(format!(
                    "这本生词本里还没有词。查词时点标签栏右边的星标{}加入。",
                    crate::shortcut_page::star_key_hint()
                ))
                .into_any_element()
        } else {
            let rows_look = look.clone();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    uniform_list(
                        "rd-word-list",
                        total,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            range.map(|i| this.render_rd_word_row(i, &rows_look, cx).into_any_element()).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&r.word_scroll)
                    .size_full(),
                )
                .child(gpui_kit::component::scroll::Scrollbar::vertical(&r.word_scroll))
                .into_any_element()
        };
        let hint = div()
            .flex_shrink_0()
            .px_3()
            .py_1p5()
            .border_t(look.line)
            .border_color(look.paper_line)
            .text_xs()
            .text_color(look.paper_muted)
            .child("单击选一个 · Ctrl+单击 加选或取消 · Shift+单击 连选 · 点表头排序 · 用过:用来写过几篇文章");
        Self::rd_card(look).flex_1().h_full().min_w_0().child(toolbar).child(header).child(body).child(hint)
    }

    /// 生词表的一行
    fn render_rd_word_row(&self, i: usize, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(row) = self.reading.rows.get(i) else { return div().into_any_element() };
        let on = self.reading.picked.iter().any(|p| p.eq_ignore_ascii_case(&row.word));
        let now = crate::wordlog::now_ms();
        let offset = ::platform::time::utc_offset_ms();
        h_flex()
            .id(("rd-row", i))
            .w_full()
            .h(px(ROW_H))
            .px_3()
            .gap_3()
            .items_center()
            .text_sm()
            .cursor_pointer()
            .hover(|s| s.bg(look.hover))
            .when(on, |el| el.bg(look.accent_soft))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                let m = e.modifiers();
                if let Err(msg) = this.rd_click(i, m.control, m.shift, cx) {
                    this.set_status(msg, cx);
                }
            }))
            .child(self.checkbox(("rd-check", i), on, false).on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                // 复选框:加上或去掉这一个(同 Ctrl+单击);按着 Shift 时连选
                if let Err(msg) = this.rd_click(i, true, e.modifiers().shift, cx) {
                    this.set_status(msg, cx);
                }
            })))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(row.word.clone()))
            .child(div().w(px(72.)).flex_shrink_0().text_color(look.paper_muted).child(rank_tag(&row.word, row.rank)))
            .child(
                div()
                    .w(px(56.))
                    .flex_shrink_0()
                    .when_else(row.used > 0, |d| d.text_color(look.paper_text), |d| d.text_color(look.paper_muted))
                    .child(if row.used == 0 { "—".to_string() } else { format!("{} 次", row.used) }),
            )
            .child(
                div()
                    .w(px(80.))
                    .flex_shrink_0()
                    .text_color(look.paper_muted)
                    .child(crate::vocab_page::time_text(row.added_ms, now, offset)),
            )
            .into_any_element()
    }

    /// 阅读页左边:写过的文章(D26)
    fn render_rd_history(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.reading;
        let now = crate::wordlog::now_ms();
        let offset = ::platform::time::utc_offset_ms();
        let writing = matches!(r.state, State::Loading(Busy::Generate)).then(|| {
            h_flex()
                .px_2()
                .py_1p5()
                .gap_2()
                .items_center()
                .rounded(look.radius)
                .bg(look.accent_soft)
                .text_sm()
                .child(gpui_kit::component::spinner::Spinner::new().small().color(look.paper_muted))
                .child("正在写新文章…")
        });
        let list = v_flex()
            .id("rd-hist-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_1()
            .pb_1()
            .gap_0p5()
            .children(writing)
            .children(r.history.items.iter().enumerate().map(|(i, s)| {
                let id = s.id;
                let on = r.current == Some(id);
                let title = if s.article.title.is_empty() { "(无题)".to_string() } else { s.article.title.clone() };
                let meta = format!(
                    "{} · {} 词 · {} 个生词 · {}",
                    online::article::genre(&s.genre).label,
                    s.length,
                    s.targets.len(),
                    crate::vocab_page::time_text(s.id, now, offset)
                );
                v_flex()
                    .id(("rd-hist", i))
                    .px_2()
                    .py_1p5()
                    .gap_0p5()
                    .rounded(look.radius)
                    .cursor_pointer()
                    .hover(|st| st.bg(look.hover))
                    .when(on, |el| el.bg(look.accent_soft))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.rd_open(id, cx);
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(div().text_xs().text_color(look.paper_muted).child(meta))
            }));
        Self::rd_card(look)
            .w(px(HIST_W))
            .h_full()
            .flex_shrink_0()
            .child(
                h_flex().h(px(42.)).flex_shrink_0().px_2().items_center().child(
                    Button::new("rd-to-setup")
                        .ghost()
                        .small()
                        .icon(Icon::new(Lucide::ChevronLeft))
                        .label("写新文章")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.rd_goto(Phase::Setup, cx);
                        })),
                ),
            )
            .child(div().px_3().pb_1().text_xs().text_color(look.paper_muted).child(format!(
                "写过的文章({} 篇,最多存 {} 篇)",
                r.history.items.len(),
                crate::reading_history::CAP
            )))
            .child(list)
    }

    /// 右边:操作行、核对行、文章
    fn render_rd_article(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.reading;
        let danger = crate::theme_ui::hsla(render::theme::Rgb(OFF_RGB));
        let saved = r.saved();
        let simplifying = matches!(r.state, State::Loading(Busy::Simplify));
        let off = r.checked.as_ref().map_or(0, |c| c.off.len());

        let actions = h_flex()
            .h(px(36.))
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(div().flex_1())
            .when(saved.is_some(), |el| {
                el.child(
                    Button::new("rd-simplify")
                        .ghost()
                        .small()
                        .label(if simplifying { "正在换…".to_string() } else { format!("把超纲词换简单({off})") })
                        .loading(simplifying)
                        .disabled(off == 0 || matches!(r.state, State::Loading(_)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(e) = this.rd_simplify(cx) {
                                this.set_status(e, cx);
                            }
                        })),
                )
                .child(
                    Button::new("rd-copy")
                        .ghost()
                        .small()
                        .label(if r.copied { "已复制" } else { "复制正文" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.rd_copy(cx);
                        })),
                )
            });

        // 等待和出错
        let waiting: Option<AnyElement> = match &r.state {
            State::Idle => None,
            State::Loading(b) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .text_color(look.paper_muted)
                    .child(gpui_kit::component::spinner::Spinner::new().small().color(look.paper_muted))
                    .child(match b {
                        Busy::Generate => "AI 正在写文章,长文章要一两分钟…",
                        Busy::Simplify => "正在把超纲词换简单…",
                    })
                    .into_any_element(),
            ),
            State::Failed { message, settings, retry, .. } => Some(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().text_color(danger).child(message.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .when(*settings, |el| {
                                el.child(Button::new("rd-settings").small().label("去设置").on_click(cx.listener(
                                    |this, _, window, cx| this.set_view(View::Settings(SettingsTab::Ai), window, cx),
                                )))
                            })
                            .when(*retry, |el| {
                                el.child(Button::new("rd-retry").small().label("重试").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let _ = this.rd_retry(cx);
                                    },
                                )))
                            }),
                    )
                    .into_any_element(),
            ),
        };

        // 核对行(D16)
        let stats = match (saved, &r.checked) {
            (Some(s), Some(c)) => {
                let high = c.unknown_pct > s.percent as f32 * 1.5;
                Some(
                    v_flex()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_1()
                                .text_sm()
                                .child(div().when(high, |d| d.text_color(danger)).child(format!(
                                    "生词 {:.1}%(设定 {}%)",
                                    c.unknown_pct, s.percent
                                )))
                                .child(div().text_color(look.paper_muted).child(format!(
                                    "· 目标词 {}/{} 用上 · 超纲词 {} 个 · 共 {} 词 · 词汇量 {}",
                                    c.targets_used(),
                                    s.targets.len(),
                                    c.off.len(),
                                    c.total,
                                    s.vocab
                                ))),
                        )
                        .child(div().text_xs().text_color(look.paper_muted).child("黄底:要学的生词 · 红底:超出你词汇量的词 · 选中一个词可以查词")),
                )
            }
            _ => None,
        };

        let body: AnyElement = if r.shown.is_some() {
            div()
                .flex_1()
                .min_h_0()
                .pl_3()
                .pb_2()
                .text_size(px(16.))
                .line_height(relative(1.7))
                .text_color(look.paper_text)
                .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| {
                    this.rd_selection_changed(Some(e.position), cx)
                }))
                .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                    if e.keystroke.modifiers.shift || e.keystroke.modifiers.control {
                        this.rd_selection_changed(None, cx)
                    }
                }))
                .child(
                    TextView::new(&r.view)
                        .selectable(true)
                        .scrollable(true)
                        .pr(px(PREVIEW_SCROLLBAR_GAP))
                        .style(crate::md_style::text_view_style(look)),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_sm()
                .text_color(look.paper_muted)
                .child("在左边选一篇文章,或点\"写新文章\"。")
                .into_any_element()
        };
        let card = Self::rd_card(look)
            .flex_1()
            .min_h_0()
            .relative()
            .child(track(r.result_bounds.clone()))
            .when(waiting.is_some() || stats.is_some(), |el| {
                el.child(v_flex().flex_shrink_0().px_3().pt_2().pb_1().gap_2().children(waiting).children(stats))
            })
            .child(body)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.reading.lookup.take().is_some() {
                    cx.notify();
                }
            }));
        v_flex().flex_1().h_full().min_w_0().child(actions).child(card)
    }

    fn render_rd_lookup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let b = self.reading.lookup.as_ref()?;
        Some(deferred(
            anchored().position(point(px(b.x), px(b.y))).child(
                Button::new("rd-lookup")
                    .small()
                    .label("查询")
                    .w(px(LOOKUP_W))
                    .h(px(LOOKUP_H))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.rd_lookup(cx);
                    })),
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    // 不用 `super::*`:gpui 的 `test` 属性宏会盖掉标准的 `#[test]`
    use super::{
        Article, HashSet, OFF_RGB, Saved, SortKey, TARGET_RGB, WordRow, article_markdown, article_text, click_select, day_of,
        rank_tag, sort_word_rows,
    };

    fn row(word: &str, rank: Option<u32>, used: u32, added_ms: i64) -> WordRow {
        WordRow { word: word.into(), rank, used, added_ms }
    }

    fn words(rows: &[WordRow]) -> Vec<&str> {
        rows.iter().map(|r| r.word.as_str()).collect()
    }

    #[test]
    fn stage16_a16_sort_rows() {
        let base = vec![
            row("serene", Some(11977), 0, 300),
            row("give up", None, 2, 100),
            row("abandon", Some(2186), 3, 200),
            row("harbor", Some(3939), 0, 400),
            row("zzyzx", None, 0, 500),
        ];
        let sorted = |k, d| {
            let mut r = base.clone();
            sort_word_rows(&mut r, k, d);
            r
        };
        // 排名:常用的在前;没有排名的总在最后(倒序也是),之间按加入时间新的在前
        assert_eq!(words(&sorted(SortKey::Rank, false)), ["abandon", "harbor", "serene", "zzyzx", "give up"]);
        assert_eq!(words(&sorted(SortKey::Rank, true)), ["serene", "harbor", "abandon", "zzyzx", "give up"]);
        // 用过:次数相同按排名
        assert_eq!(words(&sorted(SortKey::Used, false)), ["harbor", "serene", "zzyzx", "give up", "abandon"]);
        assert_eq!(words(&sorted(SortKey::Used, true)), ["abandon", "give up", "harbor", "serene", "zzyzx"]);
        assert_eq!(words(&sorted(SortKey::Added, true)), ["zzyzx", "harbor", "serene", "abandon", "give up"]);
        assert_eq!(words(&sorted(SortKey::Word, false)), ["abandon", "give up", "harbor", "serene", "zzyzx"]);
        assert_eq!(SortKey::from_slug("used"), Some(SortKey::Used));
        assert_eq!(SortKey::from_slug("coca"), None);
    }

    #[test]
    fn stage16_a17_click_select() {
        let rows: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 单击:只选这一个
        assert_eq!(click_select(&rows, &v(&["a", "c"]), None, 1, false, false), (v(&["b"]), Some(1)));
        // Ctrl:加上 / 去掉(不分大小写)
        assert_eq!(click_select(&rows, &v(&["a"]), Some(0), 3, true, false), (v(&["a", "d"]), Some(3)));
        assert_eq!(click_select(&rows, &v(&["A", "d"]), Some(3), 0, true, false), (v(&["d"]), Some(0)));
        // Shift:从起点连到这一行,换掉原来的;起点不变
        assert_eq!(click_select(&rows, &v(&["a"]), Some(1), 3, false, true), (v(&["b", "c", "d"]), Some(1)));
        assert_eq!(click_select(&rows, &v(&["a"]), Some(3), 1, false, true), (v(&["b", "c", "d"]), Some(3)));
        // Ctrl+Shift:连选的加到已选的后面
        assert_eq!(click_select(&rows, &v(&["e", "c"]), Some(1), 2, true, true), (v(&["e", "c", "b"]), Some(1)));
        // 没有起点时 Shift 只选这一个;超出范围不变
        assert_eq!(click_select(&rows, &[], None, 4, false, true), (v(&["e"]), Some(4)));
        assert_eq!(click_select(&rows, &v(&["a"]), Some(0), 9, false, false), (v(&["a"]), Some(0)));
    }

    #[test]
    fn days() {
        assert_eq!(day_of(0), "1970-01-01");
        assert_eq!(day_of(1_765_238_400_000), "2025-12-09");
        assert_eq!(day_of(951_782_400_000), "2000-02-29");
    }

    #[test]
    fn stage16_a13_markdown() {
        let s = Saved {
            id: 1,
            article: Article {
                title: "The *Cook*".into(),
                paragraphs: vec!["Then Lily saw a serene lake. It was ubiquitous <here>.".into(), "She gave up.".into()],
                glossary: vec![online::article::Gloss { word: "serene".into(), zh: "平静的".into(), note: "形容湖 | 人".into() }],
                zh: vec!["莉莉看见…".into()],
            },
            targets: vec!["serene".into(), "give up".into(), "absent".into()],
            percent: 2,
            genre: "news".into(),
            length: 300,
            vocab: 3000,
            with_zh: true,
            topic: String::new(),
        };
        let c = reading::check::check(&s.article.paragraphs, &s.targets, s.vocab, &HashSet::new());
        let md = article_markdown(&s, &c);
        assert!(md.starts_with("## The \\*Cook\\*\n\n"), "{md}");
        let t = format!("<mark style=\"background-color: #{TARGET_RGB:06X}66\">");
        assert!(md.contains(&format!("{t}serene</mark> lake")), "{md}");
        // 词组的每个词单独包,空白在外面
        assert!(md.contains(&format!("{t}gave</mark> {t}up</mark>.")), "{md}");
        assert!(md.contains(&format!("<mark style=\"background-color: #{OFF_RGB:06X}2E\">ubiquitous</mark> &lt;here&gt;")), "{md}");
        assert!(md.contains("| **serene** | 1 次 | 平静的 | 形容湖 \\| 人 |"), "{md}");
        assert!(md.contains("| **give up** | 1 次 |") && md.contains("| **absent** | 没用上 |"), "{md}");
        assert!(md.contains("### 超纲词\n\nubiquitous"), "{md}");
        assert!(md.contains("### 中文翻译\n\n莉莉看见…"));
        assert_eq!(article_text(&s.article), "The *Cook*\n\nThen Lily saw a serene lake. It was ubiquitous <here>.\n\nShe gave up.");
        assert_eq!(rank_tag("the", Some(1)), "1");
        assert_eq!(rank_tag("give up", None), "词组");
        assert_eq!(rank_tag("qwzx", None), "表外");
    }
}
