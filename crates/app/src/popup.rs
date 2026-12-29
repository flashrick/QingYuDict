//! 取词框:独立的无边框窗口,自带一个 WebView 和自己的查询记录(设计文档第 5 节)。
//!
//! 取词框是隐藏着预先创建好的(现场创建要 0.25–0.5 秒,见架构文档 7.3.1),
//! 触发时由 [`Popup::present`] 放到鼠标位置并显示。
//! 是否因"点击框外"而关闭由主窗口根据系统的前台窗口变化事件决定(capture.rs),
//! 不用 gpui 的窗口激活通知。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dict_core::CancelToken;
// gpui_kit 也导出了一个叫 platform 的模块,这里要写 `::platform` 指明是我们自己的 crate
use ::platform::screen::{self, Corner, Placement, Rect};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_webview::WebView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};

use crate::selection::{Selection, clean_selection, needs_translation};
use crate::speak::{self, Part, Speaker, Speaking};
use crate::store::{QueryOutcome, Store, TRANSLATOR_KEY_BASE, Tab, WELCOME_PAGE};
use crate::theme_ui::Look;
use crate::webview::{self, PageMessage, ResourcePool};
use crate::window::MainWindow;

pub(crate) use ::platform::screen::POPUP_WIDTH;
use ::platform::screen::POPUP_BAR_HEIGHT as BAR_HEIGHT;
/// 刚弹出、内容高度还不知道时的高度
pub(crate) const INITIAL_HEIGHT: f32 = 300.;

pub(crate) fn hwnd_of(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

/// 框内的查询记录(D11):随窗口销毁。`pos` 是当前项之后的位置(当前项为 `pos - 1`)。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PopupHistory {
    items: Vec<String>,
    pos: usize,
}

impl PopupHistory {
    /// 记入一次查询:截掉前进的部分;与最后一条相同时不重复。
    pub fn record(&mut self, text: &str) {
        self.items.truncate(self.pos);
        if self.items.last().map(String::as_str) != Some(text) {
            self.items.push(text.to_string());
        }
        self.pos = self.items.len();
    }

    fn target(&self, delta: isize) -> Option<usize> {
        let t = self.pos as isize - 1 + delta;
        (t >= 0 && (t as usize) < self.items.len()).then_some(t as usize)
    }

    pub fn can_go(&self, delta: isize) -> bool {
        self.target(delta).is_some()
    }

    /// 后退(-1)或前进(1);到头时不动,返回 `None`。
    pub fn go(&mut self, delta: isize) -> Option<String> {
        let t = self.target(delta)?;
        self.pos = t + 1;
        Some(self.items[t].clone())
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn index(&self) -> Option<usize> {
        self.pos.checked_sub(1)
    }
}

/// 取词框星标的显示状态(第 9 阶段 V-06):由主窗口算好推过来
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StarInfo {
    /// 这个词在当前生词本里,或这一句已收藏
    pub on: bool,
    /// 当前生词本能用
    pub usable: bool,
    /// 当前生词本的名字(提示文字用)
    pub book: String,
    /// 这个词的查询次数(第 10 阶段 D7)
    pub count: u32,
}

/// 调试接口的框内操作(D11 的 `popup_action`)
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PopupOp {
    Back,
    Forward,
    Pin,
    Unpin,
    Close,
    Tab(usize),
    Lookup(String),
    /// 顶栏的星标(第 9 阶段 D5)
    Star(bool),
    /// 句子的"分析":到主窗口的分析页
    Analyze,
}

/// 当前页面是哪一种:词典变了时只有查询结果要重查(D6、D7)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageKind {
    /// 还没有查询(备用框)
    Blank,
    Result,
    /// 没有可用词典时的提示
    Notice,
    Translation,
}

/// 取词框是怎样弹出来的(第 10 阶段 D10 的 `origin`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    CtrlCc,
    Double,
    Drag,
    Hotkey,
    /// 主窗口翻译页里选中英文词点"查询"(第 12 阶段 D24)
    Translate,
    /// Chrome 扩展发来的查词(第 15 阶段 D5)
    Browser,
}

impl Origin {
    pub fn slug(self) -> &'static str {
        match self {
            Self::CtrlCc => "ctrl_cc",
            Self::Double => "double",
            Self::Drag => "drag",
            Self::Hotkey => "hotkey",
            Self::Translate => "translate",
            Self::Browser => "browser",
        }
    }

    pub fn from_gesture(kind: &str) -> Self {
        if kind == "double" { Self::Double } else { Self::Drag }
    }
}

/// 弹出的方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShowOpts {
    pub origin: Origin,
    /// 抢到前台(Ctrl+C+C、取词组合键);双击和划词弹出的框不抢(C-10)
    pub activate: bool,
}

impl ShowOpts {
    pub const CTRL_CC: ShowOpts = ShowOpts { origin: Origin::CtrlCc, activate: true };
}

/// 用户最后一次点图钉的结果;新弹出的取词框按它决定是否已固定。
static PIN_MEMORY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) struct Popup {
    pub id: u64,
    pub hwnd: isize,
    store: Arc<Store>,
    pub look: Look,
    pub(crate) webview: Entity<WebView>,
    main: WeakEntity<MainWindow>,

    /// 当前显示的查询内容
    pub(crate) text: String,
    pub(crate) current: u64,
    kind: PageKind,
    cancel: CancelToken,
    tabs: Vec<Tab>,
    active_tab: Option<usize>,
    /// 标签栏的滚动、拖动、展开面板(见 tab_strip.rs)
    pub(crate) strip: crate::tab_strip::TabStrip,
    history: PopupHistory,
    /// 可以收藏的词(星标,第 9 阶段 V-06);翻译、提示时为 `None`
    pub(crate) star: Option<String>,
    /// 星标的显示状态,由主窗口推送过来(见 [`StarInfo`]);还没收到时为 `None`
    pub(crate) star_info: Option<StarInfo>,
    /// 这次查询记入了历史,结果到了以后原形也要算一次(A-34)
    count_pending: bool,

    /// 翻译状态下:各引擎对当前原文的结果(引擎标签编号 → 译文或错误),切换引擎时不重复请求
    translations: std::collections::HashMap<usize, online::translate::TranslateResult>,

    /// 英文朗读
    speaking: Speaking,

    pub pinned: bool,
    /// 已经显示给用户(备用框在用上之前是隐藏的)
    pub shown: bool,
    /// 弹出时用的是预先建好的备用框
    from_spare: bool,
    /// 抢前台的结果;调试选项 `activate_popups` 为假时不抢,为 `None`
    activated: Option<bool>,
    /// 怎样弹出来的;不抢焦点地显示的、还没被点过(C-10)
    pub(crate) origin: Origin,
    pub(crate) noactivate: bool,
    pub(crate) clicked: bool,
    /// 所在显示器的缩放和可用区域,弹出时的鼠标位置
    scale: f32,
    work: Rect,
    anchor: (i32, i32),
    placement: Option<Placement>,
    /// gpui 最近知道的窗口缩放:变了的那一次大小变化不算用户拖过(跨缩放的显示器,X1)
    window_scale: f32,
    /// 页面上报的内容高度
    content_h: Option<f32>,
    /// 按内容自动调高度;用户拖边框改过大小后为假
    pub(crate) auto_height: bool,
    /// 程序最近一次设的窗口大小(物理像素,含边框),用来分辨"用户拖过"
    last_size: Option<(i32, i32)>,
    corner: Corner,
    /// 顶栏各元素的位置(窗口内的逻辑像素,绘制时记下):后退、前进、文字区、固定、关闭
    bar: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    /// 当前查询的页面已发来 `ready`
    ready_query: Option<u64>,
    /// 计时(与调试状态 `timings` 同一个起点)
    trigger_ms: Option<f64>,
    shown_ms: Option<f64>,
    ready_ms: Option<f64>,
    /// 顶层的焦点:Esc 在 gpui 的区域里也能关闭(没有别的元素有焦点时)
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Popup {
    /// 在这个框的页面里执行一段脚本(快捷键表改了时用)
    pub(crate) fn eval(&self, js: &str, cx: &App) {
        let _ = self.webview.read(cx).raw().evaluate_script(js);
    }

    pub fn new(
        id: u64,
        store: Arc<Store>,
        pool: ResourcePool,
        main: WeakEntity<MainWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let look = Look::new(&store.theme());
        let (tx, rx) = async_channel::unbounded::<PageMessage>();
        let p = &look.theme.palette.paper_bg;
        let params = webview::BuilderParams {
            store: store.clone(),
            pool,
            messages: tx,
            background: (p.r(), p.g(), p.b()),
            focused: false,
            label: format!("popup:{id}"),
        };
        let webview = cx.new(|cx| webview::build(params, window, cx).expect("创建 WebView 失败"));

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_page_message(msg, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let hwnd = hwnd_of(window);
        screen::make_resizable(hwnd);
        let corner = Corner::for_radius(look.theme.shape.window_radius);
        screen::set_corner(hwnd, corner);
        // 用户拖过边框(大小与程序上次设的不同)之后,不再按内容自动调高度
        let sub = cx.observe_window_bounds(window, |this: &mut Self, window, _| {
            let scale = window.scale_factor();
            if (scale - this.window_scale).abs() > 0.01 {
                // 移到了缩放不同的显示器:系统按新缩放改的大小,不是用户拖的
                this.window_scale = scale;
                return;
            }
            if let (Some((ew, eh)), Some(r)) = (this.last_size, screen::window_rect(this.hwnd)) {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                if (w - ew).abs() > 2 || (h - eh).abs() > 2 {
                    this.auto_height = false;
                }
            }
        });
        if cfg!(debug_assertions) {
            eprintln!("[取词框] #{id} 创建,窗口句柄 {hwnd:#x}");
        }
        Self {
            id,
            hwnd,
            store,
            look,
            webview,
            main,
            text: String::new(),
            current: WELCOME_PAGE,
            kind: PageKind::Blank,
            cancel: CancelToken::new(),
            tabs: Vec::new(),
            active_tab: None,
            strip: Default::default(),
            history: PopupHistory::default(),
            star: None,
            star_info: None,
            count_pending: false,
            translations: Default::default(),
            speaking: Speaking::default(),
            pinned: false,
            shown: false,
            from_spare: false,
            activated: None,
            origin: Origin::CtrlCc,
            noactivate: false,
            clicked: false,
            scale: 1.0,
            work: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            anchor: (0, 0),
            placement: None,
            window_scale: window.scale_factor(),
            content_h: None,
            auto_height: true,
            last_size: None,
            corner,
            bar: Rc::new(RefCell::new(Vec::new())),
            ready_query: None,
            trigger_ms: None,
            shown_ms: None,
            ready_ms: None,
            focus: cx.focus_handle(),
            _subscriptions: vec![sub],
        }
    }

    /// 放到鼠标位置(或 `at`)、显示、抢到前台,并开始查询。
    #[allow(clippy::too_many_arguments)]
    pub fn present(
        &mut self,
        selection: Selection,
        at: Option<(i32, i32)>,
        trigger_ms: Option<f64>,
        from_spare: bool,
        opts: ShowOpts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.origin = opts.origin;
        self.noactivate = !opts.activate;
        self.clicked = false;
        // 图钉是记忆的:上一次点图钉的状态带到新弹出的框
        self.pinned = PIN_MEMORY.load(std::sync::atomic::Ordering::Relaxed);
        let cursor = at.unwrap_or_else(screen::cursor_pos);
        // 大小按鼠标所在显示器的缩放算,不按创建时所在的显示器
        let mon = screen::monitor_at(cursor.0, cursor.1);
        self.scale = mon.scale;
        self.work = mon.work;
        self.anchor = cursor;
        self.from_spare = from_spare;
        self.trigger_ms = trigger_ms;
        let (fw, fh) = screen::frame_extra(self.hwnd);
        let w = screen::popup_width(mon.scale, fw, mon.work);
        let max_h = screen::popup_max_height(mon.scale, fh, mon.work);
        let h = ((INITIAL_HEIGHT * mon.scale).round() as i32 + fh).min(max_h);
        let p = screen::place_popup(cursor, (w, h), max_h, mon.work);
        self.placement = Some(p);
        self.last_size = Some((p.w, p.h));
        self.shown = true;
        let activate = opts.activate && crate::debug::log::activate_popups();
        let noactivate = !opts.activate;
        let hwnd = self.hwnd;
        // 不抢焦点:原程序仍在前台(C-10);点进框里时由子类去掉这个样式并激活(小验证 X3)
        ::platform::window_info::set_no_activate(hwnd, noactivate);
        // 移动和显示放到下一轮、在 gpui 的更新之外做(原因见 fit_height)
        cx.spawn(async move |this, cx| {
            screen::move_window(hwnd, p.x, p.y, p.w, p.h);
            // 移到缩放不同的显示器时,系统会按新缩放另给一个大小:再设一次
            if screen::window_rect(hwnd).is_some_and(|r| (r.right - r.left, r.bottom - r.top) != (p.w, p.h)) {
                screen::move_window(hwnd, p.x, p.y, p.w, p.h);
            }
            screen::show_window(hwnd, true);
            // 不用 gpui 的 activate_window:它会把窗口恢复到创建时的位置,见 screen::activate 的说明
            let activated = activate.then(|| screen::activate(hwnd));
            let _ = this.update(cx, |this, cx| {
                this.activated = activated;
                this.shown_ms = crate::debug::recorder::now_ms();
                cx.notify();
            });
        })
        .detach();
        if cfg!(debug_assertions) {
            eprintln!("[取词框] #{} 显示在 ({},{}),缩放 {:.2},{:?}", self.id, p.x, p.y, mon.scale, p.side);
        }
        window.focus(&self.focus, cx);
        self.query(selection.into_text(), true, window, cx);
    }

    /// 在本框内查询。`record` 为真时记入本框的查询记录。
    fn query(&mut self, text: String, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        speak::stop(self, None, cx);
        if record {
            self.history.record(&text);
        }
        // 进入词典查询的记入查词历史(A-13);翻译不记
        self.count_pending = record && !needs_translation(&text);
        if record && !needs_translation(&text) {
            self.with_main(cx, {
                let text = text.clone();
                move |m, cx| m.record_search(&text, cx)
            });
        }
        self.star = None;
        self.star_info = None;
        self.text = text.clone();
        self.cancel.cancel();
        let cancel = CancelToken::new();
        self.cancel = cancel.clone();
        let id = self.store.next_query_id();
        self.ready_query = None;
        self.ready_ms = None;

        self.translations.clear();
        if needs_translation(&text) {
            // 超过 3 个词:不查词典,直接翻译
            self.start_translation(id, cx);
            return;
        }

        // 没有可用的词典:显示与主窗口相同的提示,不查词典(D7)
        if let Some((notice, button)) = self.store.unavailable() {
            self.current = id;
            self.kind = PageKind::Notice;
            self.tabs.clear();
            self.active_tab = None;
            self.store.put_notice_page(id, notice, button);
            self.load_current(cx);
            cx.notify();
            return;
        }

        let store = self.store.clone();
        let task = cx.background_spawn(async move { store.run_query(id, &text, &cancel) });
        cx.spawn_in(window, async move |this, cx| {
            if let Some(outcome) = task.await {
                let _ = this.update(cx, |this, cx| this.show_result(outcome, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// 进入翻译状态:标签栏换成已启用的翻译引擎,用排在最前的引擎翻译当前的原文。
    /// 一个可用的引擎都没有时,显示原文、提示和"去设置"。
    fn start_translation(&mut self, id: u64, cx: &mut Context<Self>) {
        self.star = None;
        self.star_info = None;
        self.current = id;
        self.kind = PageKind::Translation;
        self.tabs = self.store.translator_tabs();
        self.active_tab = self.tabs.first().map(|t| t.key);
        self.request_star_info(cx);
        match self.active_tab {
            Some(key) => self.translate_with(key, cx),
            None => {
                self.store.put_no_translator_page(id, &self.text);
                self.load_current(cx);
            }
        }
        cx.notify();
    }

    fn load_current(&mut self, cx: &mut Context<Self>) {
        let url = webview::page_load_url(self.current);
        self.webview.update(cx, |w, _| w.load_url(&url));
    }

    /// 用某个引擎翻译当前的原文并显示。翻过的直接用记下的结果;
    /// 网络失败的不算翻过,点回这个引擎会重新请求(第 7 阶段 D7)。
    fn translate_with(&mut self, key: usize, cx: &mut Context<Self>) {
        // 换了引擎:译文不同了
        speak::stop(self, Some(Part::Result), cx);
        self.active_tab = Some(key);
        if self.translations.get(&key).is_some_and(|r| r.as_ref().is_err_and(online::Error::is_transient)) {
            self.translations.remove(&key);
        }
        if self.translations.contains_key(&key) {
            self.show_translation(key, cx);
            return;
        }
        self.store.put_translation_page(self.current, &self.text, render::page::Translation::Loading);
        self.load_current(cx);
        let origin = format!("popup:{}", self.id);
        let Some(rx) = self.store.translate(key, &self.text, &origin) else { return };
        let query = self.current;
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
            let _ = this.update(cx, |this, cx| {
                // 结果回来时已经换了内容:丢弃
                if this.current != query {
                    return;
                }
                this.translations.insert(key, result);
                if this.active_tab == Some(key) {
                    this.show_translation(key, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn show_translation(&mut self, key: usize, cx: &mut Context<Self>) {
        use render::page::Translation;
        let Some(result) = self.translations.get(&key) else { return };
        let message;
        let state = match result {
            Ok(text) => Translation::Done(text),
            Err(e) => {
                let engine = self.tabs.iter().find(|t| t.key == key).map_or("翻译引擎", |t| t.title.as_str());
                let button;
                (message, button) = crate::notices::translation_notice(engine, e, self.tabs.len() > 1);
                Translation::Failed { message: &message, button }
            }
        };
        self.store.put_translation_page(self.current, &self.text, state);
        self.load_current(cx);
        cx.notify();
    }

    fn show_result(&mut self, r: QueryOutcome, cx: &mut Context<Self>) {
        if r.query < self.current {
            return;
        }
        // 词典都查不到(也没有在线词典在等):有可用的翻译引擎就改为翻译
        if r.tabs.is_empty() && !self.store.translator_tabs().is_empty() {
            self.start_translation(r.query, cx);
            return;
        }
        self.current = r.query;
        self.kind = PageKind::Result;
        self.star = crate::vocab::star_word(&r.word, r.lemma.as_deref());
        self.star_info = None;
        // 记入了历史的查询:原形也算一次(A-34),然后再取星标和次数
        if std::mem::take(&mut self.count_pending)
            && let Some(star) = self.star.clone()
        {
            let word = r.word.clone();
            self.with_main(cx, move |m, cx| m.count_lemma(&word, &star, cx));
        }
        self.request_star_info(cx);
        self.active_tab = r.tabs.iter().find(|t| !t.loading).map(|t| t.key);
        self.tabs = r.tabs;
        let url = webview::page_load_url(r.query);
        self.webview.update(cx, |w, _| w.load_url(&url));
        crate::flow::start_online(self, r.query, &r.word, std::time::Duration::ZERO, cx);
        cx.notify();
    }

    fn go(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.history.go(delta) {
            self.query(text, false, window, cx);
        }
    }

    fn on_page_message(&mut self, msg: PageMessage, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            // 点击词条跳转、双击单词、选中查询按钮、点击拼写建议:清理后在本框内查
            PageMessage::Lookup(word) => {
                if let Some(s) = clean_selection(&word) {
                    self.query(s.into_text(), true, window, cx);
                }
            }
            PageMessage::Section(d) => {
                if self.active_tab != Some(d) {
                    self.active_tab = Some(d);
                    cx.notify();
                }
            }
            PageMessage::External(url) => {
                // 调试接口打开时先记下来;测试时可以只记录不打开(架构文档 7.5.3)
                if (url.starts_with("http://") || url.starts_with("https://")) && crate::debug::log::external_link(&url, &format!("popup:{}", self.id)) {
                    cx.open_url(&url);
                }
            }
            PageMessage::Size(content) => self.fit_height(content, cx),
            PageMessage::Ready(q) => {
                if q == Some(self.current) {
                    self.ready_query = q;
                    self.ready_ms = crate::debug::recorder::now_ms();
                    // 译文到了会重新加载页面:正在念原文时把按钮的状态补上
                    self.speaking_changed(cx);
                }
                crate::flow::page_ready(self, cx);
            }
            PageMessage::Copy => {
                if let Some(Ok(text)) = self.active_tab.and_then(|k| self.translations.get(&k)) {
                    crate::debug::log::write_clipboard(text, cx);
                }
            }
            PageMessage::Speak(part) => self.toggle_speak(part, cx),
            // "重试":翻译出错时重新翻译;在线词典的出错页带词典编号(第 7 阶段 D7)
            PageMessage::Retry(None) => {
                if self.kind == PageKind::Translation
                    && let Some(key) = self.active_tab
                {
                    self.translations.remove(&key);
                    self.translate_with(key, cx);
                }
            }
            PageMessage::Retry(Some(dict)) => {
                let word = self.text.clone();
                crate::flow::retry_online(self, dict, &word, cx);
            }
            PageMessage::OpenSettings(tab) => {
                if let Some(main) = self.main.upgrade() {
                    let tab = crate::settings_page::SettingsTab::from_page(tab.as_deref());
                    // 放到下一轮:主窗口可能正在更新中
                    cx.spawn(async move |_, cx| {
                        main.update(cx, |m, cx| m.open_settings(tab, cx));
                    })
                    .detach();
                }
            }
            // 焦点在页面里时按的 Ctrl+D(B-04)
            // "去翻译"只在主窗口里有(第 12 阶段 D18)
            PageMessage::Translate => {}
            PageMessage::Key(k) => {
                if crate::shortcuts::Combo::parse(&k).is_ok_and(|c| crate::shortcut_page::is_toggle_star(&c)) {
                    self.toggle_star_key(window, cx);
                }
            }
            // 页面里按了 Esc(D5);固定的框也关(待用户决定第 5 条)
            PageMessage::Close => {
                if self.shown {
                    self.close(window, cx);
                }
            }
        }
    }

    /// 可以收藏的句子:翻译状态下的原文(单个词不算,见 [`crate::sentences::is_sentence`])
    pub(crate) fn sentence(&self) -> Option<&str> {
        (self.kind == PageKind::Translation && crate::sentences::is_sentence(&self.text)).then_some(self.text.as_str())
    }

    /// 当前引擎的译文
    fn active_translation(&self) -> Option<&str> {
        self.translations.get(&self.active_tab?)?.as_ref().ok().map(String::as_str)
    }

    /// 星标能不能点:句子要等译文到了才能收藏,已收藏的随时可以取消
    fn star_enabled(&self) -> bool {
        self.star_info.as_ref().is_some_and(|i| i.usable && (i.on || self.sentence().is_none() || self.active_translation().is_some()))
    }

    /// 朗读原文或当前引擎的译文(是英文的那边)
    fn toggle_speak(&mut self, part: Part, cx: &mut Context<Self>) {
        if self.kind != PageKind::Translation {
            return;
        }
        let text = match part {
            Part::Source => Some(self.text.clone()),
            Part::Result => self.active_tab.and_then(|k| self.translations.get(&k)).and_then(|r| r.as_ref().ok()).cloned(),
            Part::Sample => None,
        };
        if let Some(text) = text.filter(|t| speak::is_english(t)) {
            speak::toggle(self, part, &text, cx);
        }
    }

    /// 高度随内容变化:最小 240,最大 560(且不超过可用区域),超出后页面内部滚动。
    /// 放在鼠标上方的框下边不动、向上长,不盖住刚选中的词(D3)。
    ///
    /// 改窗口大小要放到下一轮、在 gpui 的更新之外做:`SetWindowPos` 会同步发出 `WM_SIZE`,
    /// 在更新之中 gpui 借不到自己的状态,这次尺寸变化就被丢掉——gpui 不知道窗口变高了,
    /// WebView 停在原来的高度,下半截空白(用户实测 2026-11-14,检查见 tests/stage6_ui.rs 的 W-07)。
    fn fit_height(&mut self, content: f32, cx: &mut Context<Self>) {
        self.content_h = Some(content);
        if !self.shown || !self.auto_height {
            return;
        }
        let Some(p) = self.placement else { return };
        let (_, fh) = screen::frame_extra(self.hwnd);
        let h = screen::popup_height(content, !self.tabs.is_empty(), self.scale, fh, self.work);
        if h == p.h {
            return;
        }
        let np = screen::regrow(&p, h, self.work);
        self.placement = Some(np);
        self.last_size = Some((np.w, np.h));
        let hwnd = self.hwnd;
        cx.spawn(async move |_, _| screen::move_window(hwnd, np.x, np.y, np.w, np.h)).detach();
    }

    pub fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.pinned = pinned;
        // PopUp 类型的窗口本来就在最上层;固定与否的区别在于点击框外时关不关。
        // 这里仍然显式设置一次,不依赖窗口类型的默认行为。
        screen::set_topmost(self.hwnd, true);
        if cfg!(debug_assertions) {
            eprintln!("[取词框] #{} {}", self.id, if pinned { "固定" } else { "取消固定" });
        }
        cx.notify();
    }

    /// 主题变了:换颜色、圆角,并重新加载页面。
    pub fn theme_changed(&mut self, cx: &mut Context<Self>) {
        self.look = Look::new(&self.store.theme());
        self.corner = Corner::for_radius(self.look.theme.shape.window_radius);
        screen::set_corner(self.hwnd, self.corner);
        self.load_current(cx);
        cx.notify();
    }

    /// 词典变了(D6):已显示的查询结果以不记录的方式重查;翻译状态不重查。
    /// 提示页(没有可用的词典)也不自动重查:下一次弹框时照常。备用框重新载入空白页。
    pub fn library_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.kind {
            PageKind::Result if self.shown && !self.text.is_empty() => {
                let text = self.text.clone();
                self.query(text, false, window, cx);
            }
            PageKind::Blank => self.load_current(cx),
            _ => {}
        }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            eprintln!("[取词框] #{} 关闭", self.id);
        }
        self.cancel.cancel();
        let id = self.id;
        if let Some(main) = self.main.upgrade() {
            cx.spawn(async move |_, cx| {
                main.update(cx, |m, cx| m.popup_closed(id, cx));
            })
            .detach();
        }
        window.remove_window();
    }

    fn scroll_to_dict(&mut self, dict: usize, cx: &mut Context<Self>) {
        // 翻译状态下,标签是翻译引擎:点击切换引擎
        if dict >= TRANSLATOR_KEY_BASE {
            self.translate_with(dict, cx);
            return;
        }
        self.active_tab = Some(dict);
        let _ = self.webview.read(cx).raw().evaluate_script(&format!("window.qy && qy.scrollTo({dict})"));
        cx.notify();
    }

    /// 调试接口的框内操作,调用与顶栏按钮、标签、页面消息相同的函数。
    pub fn debug_op(&mut self, op: PopupOp, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        match op {
            PopupOp::Back => self.go(-1, window, cx),
            PopupOp::Forward => self.go(1, window, cx),
            PopupOp::Pin => self.set_pinned(true, cx),
            PopupOp::Unpin => self.set_pinned(false, cx),
            PopupOp::Close => self.close(window, cx),
            PopupOp::Tab(key) => {
                if !self.tabs.iter().any(|t| t.key == key) {
                    return Err(format!("这个取词框没有编号为 {key} 的标签"));
                }
                self.scroll_to_dict(key, cx);
            }
            PopupOp::Lookup(word) => self.on_page_message(PageMessage::Lookup(word), window, cx),
            PopupOp::Star(on) if self.sentence().is_some() => {
                let translation = self.active_translation().map(str::to_string);
                if on && translation.is_none() {
                    return Err("翻译完成后才能收藏".into());
                }
                let text = self.text.clone();
                self.with_main(cx, move |m, cx| {
                    let _ = m.sentence_set(&text, translation.as_deref(), on, cx);
                });
            }
            PopupOp::Star(on) => {
                let Some(word) = self.star.clone() else { return Err("这个取词框没有可收藏的词".into()) };
                self.with_main(cx, move |m, cx| {
                    let _ = m.vocab_set(&word, on, cx);
                });
            }
            // 没固定的框在主窗口到前面时自己关
            PopupOp::Analyze => {
                let text = self.sentence().ok_or("这个取词框里不是句子")?.to_string();
                self.with_main(cx, move |m, cx| m.analyze_from_popup(text, cx));
            }
        }
        Ok(())
    }

    /// 在主窗口上做一件事:放到下一轮(主窗口会回头重画各取词框,本框此时正在更新中)
    fn with_main(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut MainWindow, &mut Context<MainWindow>) + 'static) {
        let Some(main) = self.main.upgrade() else { return };
        cx.defer(move |cx| main.update(cx, f));
    }

    /// Ctrl+D:星标(与主窗口相同)
    fn toggle_star_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.star_enabled() {
            let on = !self.star_info.as_ref().is_some_and(|i| i.on);
            let _ = self.debug_op(PopupOp::Star(on), window, cx);
        }
    }

    /// 请主窗口把星标的状态推过来(放到下一轮,主窗口可能正在更新中)
    fn request_star_info(&self, cx: &mut Context<Self>) {
        if self.star.is_none() && self.sentence().is_none() {
            return;
        }
        let me = cx.entity();
        self.with_main(cx, move |m, cx| m.push_star_info(&me, cx));
    }

    /// 顶栏的次数文字(A-35)
    pub(crate) fn count_text(&self) -> Option<String> {
        let star = self.star.as_deref()?;
        crate::counts::count_text(star, &self.text, self.star_info.as_ref()?.count)
    }

    pub(crate) fn set_star_info(&mut self, info: Option<StarInfo>, cx: &mut Context<Self>) {
        if self.star_info != info {
            self.star_info = info;
            cx.notify();
        }
    }

    /// 顶栏的星标:词收藏到主窗口的当前生词本,句子收藏到"收藏的句子"。
    /// 只读自己的字段,不读主窗口:gpui-pre 会把画面时读到的实体记到这个窗口名下,
    /// 取词框一关,主窗口实体就"没有所属窗口"了,主窗口的 `update_in` 全部失败(2026-11-19)
    fn render_star(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sentence = self.sentence().is_some();
        if self.star.is_none() && !sentence {
            return None;
        }
        let StarInfo { on, book: name, .. } = self.star_info.clone().unwrap_or_default();
        let key = crate::shortcut_page::star_key_hint();
        let tip = match (sentence, on) {
            (true, _) => crate::translate_page::sentence_star_tip(on),
            (false, true) => format!("从「{name}」移除{key}"),
            (false, false) => format!("加入「{name}」{key}"),
        };
        Some(
            Button::new("star")
                // 比顶栏其他按钮大一档,醒目些(A-07)
                .small()
                .icon(gpui_kit::component::Icon::new(if on { gpui_kit::assets::IconName::StarFill } else { gpui_kit::assets::IconName::Star }))
                .when_else(on, |b| b.primary(), |b| b.outline())
                .when(!on, |b| b.text_color(self.look.accent))
                .disabled(!self.star_enabled())
                // 提示往左弹:往下会伸进词条区,被 WebView2 的原生窗口挡住(B-05)
                .tooltip_placement(gpui_kit::component::Placement::Left)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let _ = this.debug_op(PopupOp::Star(!on), window, cx);
                }))
                .into_any_element(),
        )
    }

    /// 句子的"分析"按钮,在星标右边;不用等译文
    fn render_analyze(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.sentence()?;
        Some(
            Button::new("analyze")
                .ghost()
                .xsmall()
                .label("分析")
                // 往左弹的原因同星标
                .tooltip_placement(gpui_kit::component::Placement::Left)
                .tooltip("到主窗口分析这句话")
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.debug_op(PopupOp::Analyze, window, cx);
                })),
        )
    }

    pub fn has_tab(&self, key: usize) -> bool {
        self.tabs.iter().any(|t| t.key == key)
    }

    /// 当前查询的页面已发来 `ready`
    pub fn page_ready(&self) -> bool {
        self.ready_query == Some(self.current)
    }

    /// 调试状态里的一项(D11)
    /// 还有"加载中"的在线词典标签
    pub fn online_loading(&self) -> bool {
        self.tabs.iter().any(|t| t.loading)
    }

    pub fn debug_state(&self) -> Value {
        let rect = |r: Rect| json!({"x": r.left, "y": r.top, "width": r.right - r.left, "height": r.bottom - r.top});
        let client = screen::client_rect_on_screen(self.hwnd);
        // 顶栏各元素:窗口内的逻辑像素换成屏幕上的物理像素
        let names: &[&str] = if self.sentence().is_some() {
            &["back", "forward", "title", "star", "analyze", "pin", "close"]
        } else if self.star.is_some() {
            &["back", "forward", "title", "star", "pin", "close"]
        } else {
            &["back", "forward", "title", "pin", "close"]
        };
        let bar: serde_json::Map<String, Value> = match client {
            Some(c) => self
                .bar
                .borrow()
                .iter()
                .zip(names.iter().copied())
                .map(|(b, name)| {
                    let s = self.window_scale;
                    let x = c.left + (f32::from(b.origin.x) * s).round() as i32;
                    let y = c.top + (f32::from(b.origin.y) * s).round() as i32;
                    let w = (f32::from(b.size.width) * s).round() as i32;
                    let h = (f32::from(b.size.height) * s).round() as i32;
                    (name.to_string(), json!({"x": x, "y": y, "width": w, "height": h}))
                })
                .collect(),
            None => Default::default(),
        };
        json!({
            "id": self.id,
            "hwnd": self.hwnd,
            "visible": self.shown,
            "pinned": self.pinned,
            "count_text": self.count_text(),
            "sentence": self.sentence().map(|_| json!({"on": self.star_info.as_ref().is_some_and(|i| i.on), "enabled": self.star_enabled()})),
            "word": self.text,
            "query": self.current,
            "page": match self.kind {
                PageKind::Blank => "blank",
                PageKind::Result => "result",
                PageKind::Notice => "notice",
                PageKind::Translation => "translation",
            },
            "page_ready": self.page_ready(),
            "auto_height": self.auto_height,
            "from_spare": self.from_spare,
            "activated": self.activated,
            "origin": self.origin.slug(),
            "focus_mode": if self.noactivate && !self.clicked { "noactivate" } else { "activate" },
            "clicked": self.clicked,
            "outer": screen::window_rect(self.hwnd).map(rect),
            "client": client.map(|c| json!({"width": c.right - c.left, "height": c.bottom - c.top})),
            "scale": self.scale,
            "window_scale": self.window_scale,
            "work": rect(self.work),
            "anchor": [self.anchor.0, self.anchor.1],
            "side": self.placement.map(|p| p.side.as_str()),
            "content_h": self.content_h,
            "tabs": self.tabs.iter().map(|t| json!({"key": t.key, "title": t.title, "loading": t.loading})).collect::<Vec<_>>(),
            "active_tab": self.active_tab,
            "tab_strip": self.strip.debug_state(&self.tabs),
            // 各引擎记下的结果类别(不含译文);网络失败不记(第 7 阶段 D7、D10)
            "translations": self
                .translations
                .iter()
                .filter(|(_, r)| !r.as_ref().is_err_and(online::Error::is_transient))
                .map(|(k, r)| (k.to_string(), json!(r.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()))))
                .collect::<serde_json::Map<String, Value>>(),
            "speaking": self.speaking.debug_state(),
            "history": {
                "items": self.history.items(),
                "index": self.history.index(),
                "can_back": self.history.can_go(-1),
                "can_forward": self.history.can_go(1),
            },
            "bar": bar,
            "corner": self.corner.as_str(),
            "trigger_ms": self.trigger_ms,
            "shown_ms": self.shown_ms,
            "ready_ms": self.ready_ms,
        })
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let bar = self.bar.clone();
        h_flex()
            .h(px(BAR_HEIGHT))
            .flex_shrink_0()
            .px_1()
            .gap_0p5()
            .items_center()
            // 记下各按钮的位置,调试状态的 `bar` 用(W-08)
            .on_children_prepainted(move |bounds, _, _| *bar.borrow_mut() = bounds)
            .child(
                Button::new("back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .disabled(!self.history.can_go(-1))
                    .on_click(cx.listener(|this, _, window, cx| this.go(-1, window, cx))),
            )
            .child(
                Button::new("forward")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronRight)
                    .disabled(!self.history.can_go(1))
                    .on_click(cx.listener(|this, _, window, cx| this.go(1, window, cx))),
            )
            .child(
                // 中间:当前查询内容,过长时省略;拖动这里可以移动整个框
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .px_1()
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        // 标题文字之后是查询次数;放不下时先省略标题(D7)
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(look.shell_text)
                                    .child(self.text.replace(['\r', '\n'], " ")),
                            )
                            .when_some(self.count_text(), |el, t| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(look.shell_muted)
                                        .child(format!("· {t}")),
                                )
                            }),
                    ),
            )
            .children(self.render_star(cx))
            .children(self.render_analyze(cx))
            .child(
                // 固定:未固定时是普通图标,固定后用强调色
                Button::new("pin")
                    .xsmall()
                    .icon(gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Pin))
                    .when_else(self.pinned, |b| b.primary(), |b| b.ghost())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let p = !this.pinned;
                        PIN_MEMORY.store(p, std::sync::atomic::Ordering::Relaxed);
                        this.set_pinned(p, cx);
                    })),
            )
            .child(
                Button::new("close")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        crate::tab_strip::render(&self.strip, &self.tabs, self.active_tab, &self.look, crate::tab_strip::Size::Popup, None, cx)
    }
}

impl Speaker for Popup {
    fn net(&self) -> Arc<Store> {
        self.store.clone()
    }

    fn speaking(&mut self) -> &mut Speaking {
        &mut self.speaking
    }

    fn speaking_changed(&mut self, cx: &mut Context<Self>) {
        let (part, error) = (json!(self.speaking.part().map(Part::slug)), json!(self.speaking.error()));
        self.eval(&format!("window.qy && qy.speaking({part}, {error})"), cx);
    }
}

impl crate::tab_strip::TabHost for Popup {
    fn strip(&self) -> &crate::tab_strip::TabStrip {
        &self.strip
    }
    fn strip_tabs(&self) -> &[Tab] {
        &self.tabs
    }
    fn strip_mut(&mut self) -> &mut crate::tab_strip::TabStrip {
        &mut self.strip
    }
    fn pick_tab(&mut self, key: usize, cx: &mut Context<Self>) {
        self.scroll_to_dict(key, cx);
    }
}

impl crate::flow::ResultHost for Popup {
    fn store(&self) -> &Arc<Store> {
        &self.store
    }
    fn current_query(&self) -> u64 {
        self.current
    }
    fn origin(&self) -> String {
        format!("popup:{}", self.id)
    }
    fn tabs_mut(&mut self) -> &mut Vec<Tab> {
        &mut self.tabs
    }
    fn active_tab_mut(&mut self) -> &mut Option<usize> {
        &mut self.active_tab
    }
    fn result_webview(&self) -> &Entity<WebView> {
        &self.webview
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_current(cx);
    }
    fn nothing_found(&mut self, query: u64, word: &str, cx: &mut Context<Self>) {
        if self.store.translator_tabs().is_empty() {
            self.store.put_not_found_page(query, word, false);
            self.reload(cx);
        } else {
            self.start_translation(query, cx);
        }
    }
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.strip.sync(self.current, &self.tabs, self.active_tab);
        let look = self.look.clone();
        v_flex()
            .size_full()
            .bg(look.shell_bg)
            .text_color(look.shell_text)
            .font_family(look.font.clone())
            .border_1()
            .border_color(look.shell_line)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    this.close(window, cx);
                } else {
                    let m = &e.keystroke.modifiers;
                    let combo = crate::shortcuts::Combo::from_parts(m.control, m.alt, m.shift, m.platform, &e.keystroke.key);
                    if combo.is_some_and(|c| crate::shortcut_page::is_toggle_star(&c)) {
                        this.toggle_star_key(window, cx);
                    }
                }
            }))
            .child(self.render_bar(cx))
            .when(!self.tabs.is_empty(), |el| el.child(self.render_tabs(cx)))
            .child(div().flex_1().min_h_0().bg(look.paper_bg).child(self.webview.clone()))
    }
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`:它会把 gpui 的 `test` 宏带进来,和标准的 #[test] 冲突
    use super::PopupHistory;

    #[test]
    fn a14_history() {
        let mut h = PopupHistory::default();
        assert!(!h.can_go(-1) && !h.can_go(1));
        assert_eq!(h.index(), None);
        h.record("went");
        h.record("went");
        assert_eq!(h.items(), ["went"], "与最后一条相同时不重复");
        h.record("go");
        assert_eq!((h.items(), h.index()), (&["went".to_string(), "go".to_string()][..], Some(1)));
        assert!(h.can_go(-1) && !h.can_go(1));
        assert_eq!(h.go(-1).as_deref(), Some("went"));
        assert_eq!(h.go(-1), None, "到头不动");
        assert_eq!(h.index(), Some(0));
        assert!(h.can_go(1));
        assert_eq!(h.go(1).as_deref(), Some("go"));
        assert_eq!(h.go(1), None);
        // 后退之后再查新词:截掉前进的部分
        h.go(-1);
        h.record("study");
        assert_eq!(h.items(), ["went", "study"]);
        assert!(!h.can_go(1));
    }
}
