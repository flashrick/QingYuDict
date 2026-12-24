//! 界面线程与协议处理线程共享的数据:当前词典、主题、最近若干次查询生成的页面。
//!
//! 协议处理函数从这里取页面(只是查表);查询在后台线程完成后把页面写进来。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use dict_core::{CancelToken, Library, Outcome, Via};
use render::page::{self, LemmaHint, Section};
use render::protocol::Provider;
use render::{StyleSheet, Theme};

/// 页面编号 0 留给"没有查询"时的提示页。
pub const WELCOME_PAGE: u64 = 0;
/// 在线词典的编号从这里开始:编号 = 这个基数 + 它在预设列表里的位置。
/// 本地词典的编号是它在词典库里的位置,不会到这么大。
pub const ONLINE_KEY_BASE: usize = 1000;
/// 翻译引擎在取词框标签栏上的编号从这里开始。
pub const TRANSLATOR_KEY_BASE: usize = 2000;
/// 保留最近多少次查询的页面(前进后退时直接复用)。
const KEEP_PAGES: usize = 64;

/// 最近若干次查询生成的页面:查询编号 → 外壳页和各词典的词条页。
///
/// 纯数据结构,不依赖窗口和网络。超过 [`KEEP_PAGES`] 条时丢掉最早的;
/// 编号 0(提示页)不计入上限,也不会被丢掉。
#[derive(Default)]
pub struct PageCache {
    order: VecDeque<u64>,
    map: HashMap<u64, PageData>,
}

struct PageData {
    shell: String,
    entries: HashMap<usize, String>,
}

impl PageCache {
    /// 放入一次查询的页面。编号已存在时替换内容,不改变它在淘汰顺序里的位置。
    pub fn insert(&mut self, id: u64, shell: String, entries: HashMap<usize, String>) {
        if self.map.insert(id, PageData { shell, entries }).is_none() && id != WELCOME_PAGE {
            self.order.push_back(id);
            while self.order.len() > KEEP_PAGES {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
    }

    pub fn page(&self, id: u64) -> Option<String> {
        self.map.get(&id).map(|p| p.shell.clone())
    }

    pub fn entry(&self, id: u64, dict: usize) -> Option<String> {
        self.map.get(&id)?.entries.get(&dict).cloned()
    }

    /// 给已有的一次查询补一个词条页(在线词典的结果后到)。这次查询的页面已被淘汰时什么都不做。
    pub fn put_entry(&mut self, id: u64, dict: usize, html: String) {
        if let Some(p) = self.map.get_mut(&id) {
            p.entries.insert(dict, html);
        }
    }

    /// 缓存的查询次数(不含提示页)。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.order.len()
    }
}

pub struct Store {
    library: RwLock<Arc<Library>>,
    /// 启用的词典的编号,按显示顺序(本地和在线混排)
    order: RwLock<Vec<usize>>,
    /// 在线查询的入口;网络线程起不来时为 `None`,在线词典不可用
    online: Option<online::Online>,
    /// 可用的翻译引擎(已启用且填了密钥),按用户设定的顺序
    translators: RwLock<Vec<ActiveTranslator>>,
    /// 各词典的用户覆盖样式:词典编号 → 样式
    user_styles: RwLock<HashMap<usize, String>>,
    /// 开了"深色主题下反色"的词典编号(第 5 阶段 D2)
    inverted: RwLock<HashSet<usize>>,
    /// 页面要转发的快捷键(`/qy/keys.js`,第 10 阶段 K-09)
    page_keys: RwLock<Vec<String>>,
    stylesheets: RwLock<Vec<Option<StyleSheet>>>,
    theme: RwLock<Theme>,
    pages: Mutex<PageCache>,
    /// 没有可用的词典时取词框显示的提示(文字, 按钮);有可用的词典时为 `None`(第 6 阶段 D7)
    unavailable: RwLock<Option<(&'static str, Option<&'static str>)>>,
    next_query: AtomicU64,
}

/// 一个可用的翻译引擎:预设列表里的第几个、名称、用户填的各项。
#[derive(Clone)]
pub struct ActiveTranslator {
    pub index: usize,
    pub name: String,
    pub creds: online::translate::Credentials,
}

/// 一次查询的结果摘要,交给界面线程更新标签栏等。
pub struct QueryOutcome {
    pub query: u64,
    pub word: String,
    /// 标签栏:本地有结果的词典,加上还在等结果的在线词典,按显示顺序
    pub tabs: Vec<Tab>,
    /// 有本地词典是经词形还原查到的:按显示顺序第一个这样的词典给出的原形(星标收藏它,第 9 阶段 A-21)
    pub lemma: Option<String>,
}

/// 标签栏上的一个词典。
#[derive(Debug, Clone)]
pub struct Tab {
    /// 词典编号(见 [`ONLINE_KEY_BASE`])
    pub key: usize,
    pub title: String,
    /// 在线词典的结果还没到
    pub loading: bool,
}

impl Store {
    pub fn new(theme: Theme) -> Arc<Self> {
        Self::new_with(theme, online::Online::new().ok())
    }

    /// `online` 为 `None` 时不创建在线查询的入口(不起网络线程),测试用。
    pub fn new_with(theme: Theme, online: Option<online::Online>) -> Arc<Self> {
        let s = Arc::new(Self {
            library: RwLock::new(Arc::new(Library::default())),
            order: RwLock::new(Vec::new()),
            online,
            translators: RwLock::new(Vec::new()),
            user_styles: RwLock::new(HashMap::new()),
            inverted: RwLock::new(HashSet::new()),
            page_keys: RwLock::new(Vec::new()),
            stylesheets: RwLock::new(Vec::new()),
            theme: RwLock::new(theme),
            pages: Mutex::new(PageCache::default()),
            unavailable: RwLock::new(Some(("正在加载词典…", None))),
            next_query: AtomicU64::new(WELCOME_PAGE + 1),
        });
        s.set_welcome("正在加载词典…", None);
        s
    }

    /// 分配一个新的查询编号。主窗口和各取词框共用一套编号,页面互不覆盖。
    pub fn next_query_id(&self) -> u64 {
        self.next_query.fetch_add(1, Ordering::Relaxed)
    }

    /// 生成"需要翻译但没有可用引擎"的页面(取词框里选中内容超过 3 个词时)。
    pub fn put_no_translator_page(&self, id: u64, text: &str) {
        self.insert(id, page::no_translator_page(text, crate::speak::is_english(text)), HashMap::new());
    }

    pub fn library(&self) -> Arc<Library> {
        self.library.read().unwrap().clone()
    }

    pub fn set_user_styles(&self, styles: HashMap<usize, String>) {
        *self.user_styles.write().unwrap() = styles;
    }

    /// 开了"深色主题下反色"的词典编号。只对本地词典有效。
    pub fn set_inverted(&self, keys: HashSet<usize>) {
        *self.inverted.write().unwrap() = keys;
    }

    pub fn set_page_keys(&self, keys: Vec<String>) {
        *self.page_keys.write().unwrap() = keys;
    }

    /// 预设的翻译引擎。
    pub fn translator_presets(&self) -> Vec<Arc<dyn online::translate::Translator>> {
        self.online.as_ref().map_or_else(Vec::new, |o| o.translators().to_vec())
    }

    pub fn set_translators(&self, list: Vec<ActiveTranslator>) {
        *self.translators.write().unwrap() = list;
    }

    /// 可用的翻译引擎,作为取词框的引擎标签。
    pub fn translator_tabs(&self) -> Vec<Tab> {
        self.translators
            .read()
            .unwrap()
            .iter()
            .map(|t| Tab { key: TRANSLATOR_KEY_BASE + t.index, title: t.name.clone(), loading: false })
            .collect()
    }

    /// 用标签编号为 `key` 的引擎翻译。结果通过返回的通道送回。
    pub fn translate(
        &self,
        key: usize,
        text: &str,
        origin: &str,
    ) -> Option<async_channel::Receiver<online::translate::TranslateResult>> {
        let index = key.checked_sub(TRANSLATOR_KEY_BASE)?;
        let creds = self.translators.read().unwrap().iter().find(|t| t.index == index)?.creds.clone();
        Some(self.online.as_ref()?.translate(index, creds, text, origin))
    }

    /// 同 [`Self::translate`],指定方向(主窗口翻译页,第 12 阶段 D8)。
    pub fn translate_dir(
        &self,
        key: usize,
        text: &str,
        origin: &str,
        dir: online::translate::Direction,
    ) -> Option<async_channel::Receiver<online::translate::TranslateResult>> {
        let index = key.checked_sub(TRANSLATOR_KEY_BASE)?;
        let creds = self.translators.read().unwrap().iter().find(|t| t.index == index)?.creds.clone();
        Some(self.online.as_ref()?.translate_dir(index, creds, text, origin, Some(dir)))
    }

    /// 按 Markdown 翻译(第 13 阶段):通道里先是进度,最后是结果。
    pub fn translate_markdown(
        &self,
        key: usize,
        text: &str,
        origin: &str,
        dir: online::translate::Direction,
    ) -> Option<async_channel::Receiver<online::MdEvent>> {
        let index = key.checked_sub(TRANSLATOR_KEY_BASE)?;
        let creds = self.translators.read().unwrap().iter().find(|t| t.index == index)?.creds.clone();
        Some(self.online.as_ref()?.translate_markdown(index, creds, text, origin, Some(dir)))
    }

    /// 用任意一组凭据试一次翻译(设置页的"测试密钥")。
    pub fn translate_with(
        &self,
        index: usize,
        creds: online::translate::Credentials,
        text: &str,
    ) -> Option<async_channel::Receiver<online::translate::TranslateResult>> {
        Some(self.online.as_ref()?.translate(index, creds, text, "settings"))
    }

    /// AI 改句并讲解,一次请求(弹框 `Quick`、分析页 `Full`)
    pub fn ai_lesson(
        &self,
        config: online::ai::AiConfig,
        text: &str,
        style: online::ai::Style,
        depth: online::ai::Depth,
    ) -> Option<async_channel::Receiver<online::ai::LessonResult>> {
        let origin = match depth {
            online::ai::Depth::Quick => "ai",
            online::ai::Depth::Full => "main",
        };
        Some(self.online.as_ref()?.ai_lesson(config, text, style, depth, origin))
    }

    /// 阅读页(第 16 阶段):写文章,或把 `base` 里的超纲词换简单
    pub fn ai_article(
        &self,
        config: online::ai::AiConfig,
        req: online::article::Request,
        base: Option<(online::article::Article, Vec<String>)>,
    ) -> Option<async_channel::Receiver<online::article::ArticleResult>> {
        Some(self.online.as_ref()?.ai_article(config, req, base, "main"))
    }

    /// 设置页的"测试密钥"
    pub fn ai_test(
        &self,
        config: online::ai::AiConfig,
    ) -> Option<async_channel::Receiver<online::ai::CorrectResult>> {
        Some(self.online.as_ref()?.ai_correct(
            config,
            "i has went to school yesterday",
            online::ai::Style::Normal,
            "settings",
        ))
    }

    /// 在线语音:合成一段
    pub fn tts(&self, config: online::tts::TtsConfig, text: &str, origin: &str) -> Option<async_channel::Receiver<online::tts::TtsResult>> {
        Some(self.online.as_ref()?.tts(config, text, origin))
    }

    /// 取词框翻译状态的页面。
    pub fn put_translation_page(&self, id: u64, text: &str, state: page::Translation) {
        let speak = page::Speak {
            source: crate::speak::is_english(text),
            result: matches!(state, page::Translation::Done(t) if crate::speak::is_english(t)),
        };
        self.insert(id, page::translation_page(text, state, speak), HashMap::new());
    }

    /// 预设的在线词典:(标识, 名称, 说明)。
    pub fn online_dicts(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        self.online.as_ref().map_or_else(Vec::new, |o| o.dicts().iter().map(|d| (d.id(), d.name(), d.note())).collect())
    }

    /// 向编号为 `key` 的在线词典发起查询;结果通过返回的通道送回。
    pub fn online_lookup(
        &self,
        key: usize,
        word: &str,
        origin: &str,
    ) -> Option<async_channel::Receiver<online::LookupResult>> {
        Some(self.online.as_ref()?.lookup(key.checked_sub(ONLINE_KEY_BASE)?, word, origin))
    }

    /// 在线查询的入口;网络线程起不来时为 `None`。
    pub fn online(&self) -> Option<&online::Online> {
        self.online.as_ref()
    }

    /// 在线结果到了:把它的词条页放进这次查询的页面里。
    pub fn put_entry(&self, query: u64, key: usize, html: String) {
        self.pages.lock().unwrap().put_entry(query, key, html);
    }

    /// 本地和在线都没有结果:把这次查询的页面换成"没有找到"加拼写建议。
    /// `offer_translate`:主窗口里查一句话时给"去翻译"(第 12 阶段 D18)。
    pub fn put_not_found_page(&self, query: u64, word: &str, offer_translate: bool) {
        let translate = offer_translate && crate::selection::needs_translation(word);
        let sugg = if translate { Vec::new() } else { self.library().spelling(word, 12) };
        self.insert(query, page::not_found_page_with(word, &sugg, translate), HashMap::new());
    }

    /// 设置可用的词典。`order` 是启用的词典编号,按显示顺序;
    /// 本地词典的编号是它在 `lib` 里的位置。
    pub fn set_sources(&self, lib: Library, order: Vec<usize>) {
        *self.order.write().unwrap() = order;
        self.set_library(lib);
    }

    fn set_library(&self, lib: Library) {
        let sheets = lib
            .dicts()
            .iter()
            .map(|d| d.stylesheet().map(StyleSheet::parse).filter(|s| !s.is_empty()))
            .collect();
        *self.stylesheets.write().unwrap() = sheets;
        *self.library.write().unwrap() = Arc::new(lib);
    }

    pub fn theme(&self) -> Theme {
        self.theme.read().unwrap().clone()
    }

    pub fn set_theme(&self, theme: Theme) {
        *self.theme.write().unwrap() = theme;
    }

    /// 没有查询时的提示页(第 5 阶段 D4):一句话,可带一个进入 设置 · 词典 的按钮。
    pub fn set_welcome(&self, text: &str, button: Option<&str>) {
        self.insert(WELCOME_PAGE, page::welcome_page(text, button), HashMap::new());
    }

    /// 取词框在没有可用词典时显示什么(第 6 阶段 D7);`None` 表示有可用的词典,照常查询。
    pub fn set_unavailable(&self, notice: Option<(&'static str, Option<&'static str>)>) {
        *self.unavailable.write().unwrap() = notice;
    }

    pub fn unavailable(&self) -> Option<(&'static str, Option<&'static str>)> {
        *self.unavailable.read().unwrap()
    }

    /// 把一张提示页(与主窗口的提示页同样的文字和按钮)放进某次查询的编号。
    pub fn put_notice_page(&self, id: u64, text: &str, button: Option<&str>) {
        self.insert(id, page::welcome_page(text, button), HashMap::new());
    }

    fn insert(&self, id: u64, shell: String, entries: HashMap<usize, String>) {
        self.pages.lock().unwrap().insert(id, shell, entries);
    }

    /// 查询一个词并生成页面(在后台线程调用)。取消时返回 `None`。
    pub fn run_query(&self, id: u64, word: &str, cancel: &CancelToken) -> Option<QueryOutcome> {
        self.run_query_with(id, word, cancel, false)
    }

    /// 星标会收藏的原形(同 [`QueryOutcome::lemma`]):按显示顺序,第一个经词形还原查到的本地词典给出的原形。
    /// 只查本地词典,不生成页面。浏览器扩展"加入生词本"用(第 15 阶段 D13)。在后台线程调用。
    pub fn lemma_of(&self, word: &str) -> Option<String> {
        let lib = self.library();
        let mut hints: HashMap<usize, String> = HashMap::new();
        for r in lib.query_all(word, &CancelToken::new()) {
            if let Outcome::Found(found) = r.outcome
                && let Via::Lemma { to, .. } = found.via
            {
                hints.insert(r.dict, to);
            }
        }
        self.order.read().unwrap().iter().filter(|&&k| k < ONLINE_KEY_BASE).find_map(|k| hints.remove(k))
    }

    /// 同 [`Self::run_query`];`offer_translate` 见 [`Self::put_not_found_page`]。
    pub fn run_query_with(
        &self,
        id: u64,
        word: &str,
        cancel: &CancelToken,
        offer_translate: bool,
    ) -> Option<QueryOutcome> {
        let lib = self.library();
        let results = lib.query_all(word, cancel);
        if cancel.is_cancelled() {
            return None;
        }
        let sheets = self.stylesheets.read().unwrap();

        let mut local: HashMap<usize, String> = HashMap::new();
        let mut entries = HashMap::new();
        // 词形还原提示按词典记:同一个词在各本词典里查到的方式可能不同
        let mut hints: HashMap<usize, (String, String)> = HashMap::new();
        for r in results {
            let Outcome::Found(found) = r.outcome else { continue };
            let d = &lib.dicts()[r.dict];
            if let Via::Lemma { from, to, .. } = &found.via {
                hints.insert(r.dict, (from.clone(), to.clone()));
            }
            let sheet = sheets.get(r.dict).and_then(Option::as_ref);
            let articles: Vec<String> = found
                .articles
                .iter()
                .map(|a| match sheet {
                    Some(s) => s.apply(&a.text),
                    None => a.text.clone(),
                })
                .collect();
            entries.insert(r.dict, page::entry_page(r.dict, &articles));
            local.insert(r.dict, d.title().to_string());
        }

        // 按用户设定的顺序排:本地词典只列有结果的,在线词典先占位
        let online_names = if crate::selection::wants_online(word) { self.online_dicts() } else { Vec::new() };
        let mut tabs = Vec::new();
        for &key in self.order.read().unwrap().iter() {
            if key >= ONLINE_KEY_BASE {
                if let Some((_, name, _)) = online_names.get(key - ONLINE_KEY_BASE) {
                    tabs.push(Tab { key, title: name.to_string(), loading: true });
                }
            } else if let Some(title) = local.remove(&key) {
                tabs.push(Tab { key, title, loading: false });
            }
        }

        let shell = if tabs.is_empty() {
            let translate = offer_translate && crate::selection::needs_translation(word);
            let sugg = if translate { Vec::new() } else { lib.spelling(word, 12) };
            page::not_found_page_with(word, &sugg, translate)
        } else {
            let sections: Vec<Section> = tabs
                .iter()
                .map(|t| Section {
                    dict: t.key,
                    title: &t.title,
                    pending: t.loading,
                    local: t.key < ONLINE_KEY_BASE,
                    hint: hints.get(&t.key).map(|(f, to)| LemmaHint { from: f, to }),
                })
                .collect();
            page::result_page(id, word, &sections)
        };
        if cancel.is_cancelled() {
            return None;
        }
        // 按显示顺序,第一个经词形还原查到的本地词典给出的原形(有的词典把 went 单列为词条,不能只看第一本)
        let lemma = tabs.iter().filter(|t| t.key < ONLINE_KEY_BASE).find_map(|t| hints.get(&t.key)).map(|(_, to)| to.clone());
        self.insert(id, shell, entries);
        Some(QueryOutcome { query: id, word: word.to_string(), tabs, lemma })
    }
}

impl Provider for Store {
    fn page(&self, query: u64) -> Option<String> {
        self.pages.lock().unwrap().page(query)
    }

    fn entry(&self, query: u64, dict: usize) -> Option<String> {
        self.pages.lock().unwrap().entry(query, dict)
    }

    fn resource(&self, dict: usize, path: &str) -> Option<Vec<u8>> {
        let lib = self.library();
        lib.dicts().get(dict)?.resource(path).ok().flatten()
    }

    /// 主题变量;深色主题时后面接上本地词典的"纸"(第 8 阶段 D1),开了反色的词典不加。
    fn theme_css(&self) -> String {
        let theme = self.theme.read().unwrap();
        let mut css = theme.css();
        if theme.is_dark() {
            let mut inverted: Vec<usize> = self.inverted.read().unwrap().iter().copied().filter(|&d| d < ONLINE_KEY_BASE).collect();
            inverted.sort_unstable();
            css.push_str(&render::theme::paper_css(theme.shape.control_radius, &inverted));
        }
        css
    }

    fn page_keys(&self) -> Vec<String> {
        self.page_keys.read().unwrap().clone()
    }

    /// 用户覆盖样式;深色主题下、这本词典开了反色时,前面加上反色规则(第 5 阶段 D2)。
    fn user_style(&self, dict: usize) -> String {
        let user = self.user_styles.read().unwrap().get(&dict).cloned().unwrap_or_default();
        let invert = dict < ONLINE_KEY_BASE && self.inverted.read().unwrap().contains(&dict) && self.theme.read().unwrap().is_dark();
        if invert { format!("{}
{user}", render::INVERT_CSS) } else { user }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use render::protocol::route;

    use super::*;

    fn store() -> Arc<Store> {
        Store::new_with(Theme::default(), None)
    }

    fn status(s: &Store, path: &str) -> u16 {
        route(s, path).status
    }

    /// S-01:保留最近 64 次查询的页面,第 65 次之后最早的一次取不到。
    #[test]
    fn s01_keeps_last_64_queries() {
        let s = store();
        let ids: Vec<u64> = (0..KEEP_PAGES as u64 + 1).map(|_| s.next_query_id()).collect();
        for &id in &ids[..KEEP_PAGES] {
            s.insert(id, format!("page {id}"), HashMap::from([(0, format!("entry {id}"))]));
        }
        // 64 次:全部都在
        for &id in &ids[..KEEP_PAGES] {
            assert_eq!(route(&*s, &format!("/page/{id}")).body, format!("page {id}").into_bytes());
            assert_eq!(route(&*s, &format!("/entry/{id}/0")).body, format!("entry {id}").into_bytes());
        }
        assert_eq!(s.pages.lock().unwrap().len(), KEEP_PAGES);

        // 第 65 次:最早的一次被丢掉,其余都在
        let last = ids[KEEP_PAGES];
        s.insert(last, "page last".into(), HashMap::new());
        assert_eq!(status(&s, &format!("/page/{}", ids[0])), 404);
        assert_eq!(status(&s, &format!("/entry/{}/0", ids[0])), 404);
        for &id in &ids[1..] {
            assert_eq!(status(&s, &format!("/page/{id}")), 200, "查询 {id}");
        }
        assert_eq!(s.pages.lock().unwrap().len(), KEEP_PAGES);

        // 提示页不计入上限,一直都在
        assert_eq!(status(&s, &format!("/page/{WELCOME_PAGE}")), 200);
        // 没查过的编号、不存在的词典
        assert_eq!(status(&s, "/page/999999"), 404);
        assert_eq!(status(&s, &format!("/entry/{last}/0")), 404);
    }

    /// 重复写同一个编号(如"查不到"页替换占位页)只替换内容,不多占位置;
    /// 在线词典后到的词条页补进已有的查询里,补给已淘汰的查询时不出错。
    #[test]
    fn replace_and_late_entries() {
        let mut c = PageCache::default();
        c.insert(1, "a".into(), HashMap::new());
        c.insert(1, "b".into(), HashMap::new());
        assert_eq!((c.len(), c.page(1).as_deref()), (1, Some("b")));

        c.put_entry(1, 1000, "online".into());
        assert_eq!(c.entry(1, 1000).as_deref(), Some("online"));
        assert_eq!(c.entry(1, 0), None);
        c.put_entry(77, 1000, "late".into());
        assert_eq!((c.page(77), c.entry(77, 1000)), (None, None));

        // 提示页可以反复改写,不计数
        for text in ["正在加载词典…", "输入单词开始查询"] {
            c.insert(WELCOME_PAGE, text.into(), HashMap::new());
        }
        assert_eq!((c.len(), c.page(WELCOME_PAGE).as_deref()), (1, Some("输入单词开始查询")));
        for id in 2..=200u64 {
            c.insert(id, id.to_string(), HashMap::new());
        }
        assert_eq!(c.len(), KEEP_PAGES);
        assert!(c.page(WELCOME_PAGE).is_some(), "提示页不会被淘汰");
        assert!(c.page(200).is_some() && c.page(137).is_some() && c.page(136).is_none());
    }

    /// S-02:查询编号递增不重复;一个线程写、四个线程读,不死锁。
    #[test]
    fn s02_ids_and_concurrent_access() {
        let s = store();
        let a = s.next_query_id();
        assert!(a > WELCOME_PAGE);
        let mut prev = a;
        for _ in 0..1000 {
            let id = s.next_query_id();
            assert!(id > prev, "编号应严格递增");
            prev = id;
        }

        // 多个线程同时取编号:不重复
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let (s, tx) = (s.clone(), tx.clone());
                scope.spawn(move || {
                    for _ in 0..2000 {
                        tx.send(s.next_query_id()).unwrap();
                    }
                });
            }
        });
        drop(tx);
        let mut ids: Vec<u64> = rx.iter().collect();
        assert_eq!(ids.len(), 16_000);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 16_000, "并发取到了重复的编号");

        // 一个线程不断写页面,四个线程同时经协议路由读。
        // 工作线程全部结束后发消息;限定时间内收不到就是卡死了。
        const WRITES: u64 = 20_000;
        let first = *ids.last().unwrap() + 1;
        let (done_tx, done_rx) = mpsc::channel();
        let writer_store = s.clone();
        let mut handles = vec![std::thread::spawn({
            let done = done_tx.clone();
            move || {
                for _ in 0..WRITES {
                    let id = writer_store.next_query_id();
                    writer_store.insert(id, format!("page {id}"), HashMap::from([(0, format!("entry {id}"))]));
                    writer_store.put_entry(id, 1000, format!("online {id}"));
                }
                done.send(0usize).unwrap();
            }
        })];
        for _ in 0..4 {
            let (s, done) = (s.clone(), done_tx.clone());
            handles.push(std::thread::spawn(move || {
                let mut hits = 0usize;
                for i in 0..WRITES {
                    let id = first + i;
                    let r = route(&*s, &format!("/page/{id}"));
                    if r.status == 200 {
                        hits += 1;
                        // 读到的内容一定是这个编号自己的页面
                        assert_eq!(r.body, format!("page {id}").into_bytes());
                    }
                    let e = route(&*s, &format!("/entry/{id}/0"));
                    if e.status == 200 {
                        assert_eq!(e.body, format!("entry {id}").into_bytes());
                    }
                    assert_eq!(route(&*s, "/theme.css").status, 200);
                    assert_eq!(route(&*s, &format!("/page/{WELCOME_PAGE}")).status, 200);
                }
                done.send(hits).unwrap();
            }));
        }
        drop(done_tx);
        for _ in 0..5 {
            done_rx.recv_timeout(Duration::from_secs(60)).expect("60 秒内没有结束,可能死锁");
        }
        for h in handles {
            h.join().expect("工作线程 panic");
        }
        assert_eq!(s.pages.lock().unwrap().len(), KEEP_PAGES);
    }

    /// A-14(反色样式):深色主题且开了反色 → 反色规则在前、用户样式在后;浅色主题、没开的、在线词典 → 只有用户样式。
    #[test]
    fn a14_invert_style() {
        let s = store();
        s.set_user_styles(HashMap::from([(0, ".u0{}".to_string()), (1, ".u1{}".to_string())]));
        s.set_inverted(HashSet::from([0, ONLINE_KEY_BASE]));
        let css = |d: usize| String::from_utf8(route(&*s, &format!("/style/{d}/user.css")).body).unwrap();

        // 默认主题 09 是浅色
        assert_eq!(css(0), ".u0{}");
        s.set_theme(Theme::preset(4).unwrap());
        let c = css(0);
        assert!(c.starts_with(render::INVERT_CSS), "{c}");
        assert!(c.ends_with(".u0{}"));
        assert!(c.contains("filter: invert(1) hue-rotate(180deg)"));
        assert_eq!(css(1), ".u1{}", "没开反色");
        assert_eq!(css(2), "", "没有用户样式也没开反色");
        assert_eq!(css(ONLINE_KEY_BASE), "", "在线词典永远不反色");
        s.set_theme(Theme::preset(9).unwrap());
        assert_eq!(css(0), ".u0{}");
    }

    /// A-08(纸):深色主题才有"纸"的规则,开了反色的本地词典被排除;圆角是控件圆角。
    /// 第 10 阶段 K-09:页面从 `/qy/keys.js` 拿当前的快捷键表,不缓存
    #[test]
    fn keys_js_follows_the_table() {
        let s = store();
        let js = || route(&*s, "/qy/keys.js");
        assert_eq!(String::from_utf8(js().body).unwrap(), "window.QY_KEYS = [];");
        assert!(!js().cacheable);
        s.set_page_keys(vec!["ctrl-b".into(), "alt-left".into()]);
        assert_eq!(String::from_utf8(js().body).unwrap(), r#"window.QY_KEYS = ["ctrl-b","alt-left"];"#);
    }

    #[test]
    fn a08_paper_rules() {
        let s = store();
        let theme_css = || String::from_utf8(route(&*s, "/theme.css").body).unwrap();
        assert!(!theme_css().contains("data-local"), "浅色主题没有纸");
        s.set_inverted(HashSet::from([3, 1, ONLINE_KEY_BASE]));
        for (n, radius) in [(4, "0px"), (8, "2px"), (10, "6px")] {
            s.set_theme(Theme::preset(n).unwrap());
            let c = theme_css();
            assert!(c.contains("section.qy-dict[data-local] { display: flow-root; }"), "{n}");
            assert!(c.contains("section.qy-dict[data-local]:not([data-dict=\"1\"]):not([data-dict=\"3\"]) iframe"), "{n}: {c}");
            assert!(c.contains(&format!("border-radius: {radius};")), "{n}");
        }
        let base = Theme::default();
        let black = Theme {
            number: 0,
            palette: render::theme::Palette { paper_bg: render::theme::Rgb(0), ..base.palette.clone() },
            ..base
        };
        s.set_theme(black);
        assert!(theme_css().contains("data-local"), "词条区为纯黑的自定义主题也是深色");
    }

    /// R-11:用 3 本真实词典走程序的完整流程(查询、生成页面、协议回复),记录每页的长度和 SHA-256。
    #[test]
    #[cfg_attr(not(has_test_dicts), ignore = "需要测试词典目录(QINGYU_TEST_DICTS)")]
    fn r11_real_dict_pages() {
        use std::fmt::Write as _;

        let tmp = realdict::TempDir::new("store-r11");
        let cache = realdict::cache();
        let files = [realdict::dicts::LDOCE.to_string(), realdict::find_dict("牛津高阶", ".mdx"), realdict::dicts::C21.to_string()];
        let dicts = files.iter().map(|f| Arc::new(realdict::open_local(&realdict::dict_path(f), &tmp, &cache))).collect();
        let s = store();
        s.set_sources(Library::new(dicts), vec![0, 1, 2]);

        let mut out = String::new();
        for word in ["went", "studies", "hello", "qwertyzxcv"] {
            let id = s.next_query_id();
            let outcome = s.run_query(id, word, &CancelToken::new()).expect("没有取消");
            let page = route(&*s, &format!("/page/{id}"));
            assert_eq!(page.status, 200, "{word} 的结果页");
            let _ = writeln!(out, "{word} /page:{} {}", page.body.len(), realdict::sha256_hex(&page.body));
            for t in &outcome.tabs {
                let e = route(&*s, &format!("/entry/{id}/{}", t.key));
                assert_eq!(e.status, 200, "{word} 的 {} 号词条页", t.key);
                assert_eq!(e.mime, "text/html; charset=utf-8");
                let _ = writeln!(out, "{word} /entry/{}:{} {}", t.key, e.body.len(), realdict::sha256_hex(&e.body));
            }
            if word == "qwertyzxcv" {
                assert!(outcome.tabs.is_empty(), "乱打的字母应查不到");
            }
        }
        realdict::assert_snapshot("render_real_pages", &out);

        // 资源:经协议取到的与直接从 MDD 读出的相同
        let css = route(&*s, "/res/0/LM5style.css");
        assert_eq!((css.status, css.mime), (200, "text/css; charset=utf-8"));
        let direct = s.library().dicts()[0].resource("LM5style.css").unwrap().expect("MDD 里应有 LM5style.css");
        assert_eq!(css.body, direct);
    }
}
