//! 主窗口:标题栏、侧栏(搜索框 + 候选词)、词典标签、词条区(WebView)。
//! 布局见设计文档第 4 节。

use std::ops::Range;
use std::sync::Arc;

use dict_core::CancelToken;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_webview::WebView;
use render::theme::Selection;

use crate::manager::Slot;
use crate::settings_page::SettingsTab;
use crate::store::{QueryOutcome, Store, Tab, WELCOME_PAGE};
use crate::nav::{Lookup, Nav};
use crate::theme_ui::Look;
use crate::webview::{self, PageMessage, ResourcePool};

pub(crate) const SIDEBAR_WIDTH: f32 = 240.;
pub(crate) const ROW_HEIGHT: f32 = 28.;
/// 联想最多列出多少个候选词
const SUGGEST_LIMIT: usize = 200;

/// 标题栏里的按钮要包一层。gpui-kit 的 `TitleBar` 把整条栏标成拖动区,Windows 上命中测试
/// 返回 `HTCAPTION`,系统把按钮上的左键当成拖动窗口,按钮收不到点击(用户实测:要左键再右键才生效)。
/// `occlude` 让命中测试停在按钮这一层,拖动区不再算在内,其余空白处仍可拖动。
fn no_drag(el: impl IntoElement) -> Div {
    div().occlude().child(el)
}

/// 主窗口当前显示的是查词界面还是设置页(设置页整页切换,不另开窗口)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Lookup,
    /// 翻译页(第 12 阶段)
    Translate,
    /// 分析页:AI 改句并讲解(第 14 阶段)
    Analyze,
    /// 阅读页:用生词让 AI 写文章(第 16 阶段)
    Reading,
    Settings(SettingsTab),
    /// 收藏页的"收藏的句子"(见 favorites_page.rs)
    Favorites,
    /// 收藏页的生词本(第 10 阶段 D8 的生词本页)
    Vocab,
}

impl View {
    /// 左边有模式栏的页:除设置页外都是
    pub(crate) fn on_rail(self) -> bool {
        !matches!(self, View::Settings(_))
    }

    /// 模式栏里的一项:生词本属于"收藏"
    pub(crate) fn rail_item(self) -> Option<View> {
        match self {
            View::Settings(_) => None,
            View::Vocab => Some(View::Favorites),
            v => Some(v),
        }
    }
}

pub struct MainWindow {
    pub(crate) store: Arc<Store>,
    pub(crate) look: Look,
    pub(crate) view: View,
    pub(crate) input: Entity<InputState>,
    pub(crate) webview: Entity<WebView>,

    // 词典管理(见 manager.rs)
    pub(crate) settings: settings::Settings,
    /// 是否把改动写回 settings.toml(用命令行参数指定词典时不写)
    pub(crate) persist: bool,
    pub(crate) slots: Vec<Slot>,
    pub(crate) next_slot: u64,
    /// 设置文件的情况(调试状态的 `settings`)
    pub(crate) settings_info: crate::manager::SettingsInfo,
    pub(crate) block_cache: Arc<mdx::BlockCache>,

    // 快捷取词(见 capture.rs)
    pub(crate) pool: ResourcePool,
    pub(crate) own_window: Option<AnyWindowHandle>,
    pub(crate) watcher: Option<::platform::KeyboardWatcher>,
    /// 前台窗口变化的订阅,与快捷取词的开关无关(第 6 阶段 G-06)
    pub(crate) fg_watcher: Option<::platform::ForegroundWatcher>,
    pub(crate) capture_stats: crate::capture::CaptureStats,
    pub(crate) capture_channels:
        Option<(async_channel::Sender<::platform::Trigger>, async_channel::Sender<isize>)>,
    pub(crate) popups: Vec<crate::capture::PopupRef>,
    /// 预创建好、还没用上的取词框
    pub(crate) spare: Option<crate::capture::PopupRef>,
    pub(crate) next_popup: u64,

    /// 各词典的用户覆盖样式:样式标识 → 样式(见 styling.rs)
    pub(crate) user_styles: std::collections::HashMap<String, String>,
    /// 启动时读到、但校验不过的覆盖样式:样式标识 → 原因(没有使用,文件留在原处)
    pub(crate) rejected_styles: std::collections::BTreeMap<String, String>,
    /// 外观页的"自定义"卡片:自定义主题文件读出来的主题,或读不出来的原因;文件不存在时为 `None`
    pub(crate) custom_card: Option<Result<render::Theme, String>>,

    // MCP 服务(见 mcp_host.rs)
    pub(crate) own_hwnd: isize,
    pub(crate) mcp_calls: Option<async_channel::Sender<crate::mcp_host::Call>>,
    pub(crate) mcp_server: Option<mcp::Server>,
    pub(crate) mcp_token: Option<String>,
    pub(crate) mcp_error: Option<String>,
    pub(crate) mcp_stats: crate::mcp_host::Stats,

    // 浏览器扩展接口(第 15 阶段,见 browser_host.rs)
    pub(crate) browser: crate::browser_host::BrowserState,
    /// 上一个弹出的取词框:文字、来源、时刻(第 15 阶段 D7 的去重)
    pub(crate) last_shown: Option<(String, crate::popup::Origin, std::time::Instant)>,

    // 托盘与单实例(见 tray.rs)
    pub(crate) tray: Option<::platform::tray::Tray>,
    pub(crate) tray_error: Option<String>,
    pub(crate) hint: crate::tray::Hint,
    pub(crate) instance: crate::tray::InstanceInfo,
    /// 自动更新(见 update.rs)
    pub(crate) update: crate::self_update::UpdateUi,
    /// 开机自启动(见 autostart_ui.rs)
    pub(crate) autostart: crate::autostart_ui::AutostartUi,
    /// 这台电脑上有的英语口音(见 speech_ui.rs);`None` 表示还没查完
    pub(crate) accents: Option<Vec<String>>,

    // 调试接口(见 debug/)
    pub(crate) debug: Option<crate::debug::server::Service>,
    pub(crate) debug_error: Option<String>,
    pub(crate) debug_subscriptions: Vec<Subscription>,

    // 翻译引擎(见 translators.rs)
    pub(crate) engines: Vec<crate::translators::EngineSlot>,
    /// 设置里程序不认识的翻译引擎和在线词典条目,连同它们在设置里的位置;保存时原样写回(第 7 阶段 D11)
    pub(crate) unknown_translators: Vec<(usize, settings::TranslatorEntry)>,
    pub(crate) unknown_dicts: Vec<(usize, settings::DictEntry)>,
    /// 这次查询来自方向键浏览候选词、前进后退等:在线词典的请求要等一小会儿再发
    browsing: bool,
    pub(crate) list_scroll: UniformListScrollHandle,

    /// 候选词、当前词、历史记录(见 nav.rs)
    pub(crate) nav: Nav,

    // 第 9 阶段:侧栏视图、查词历史、生词本、添加文件夹(见 sidebar.rs)
    pub(crate) sidebar: crate::sidebar::Sidebar,
    pub(crate) search_history: crate::sidebar::SearchHistory,
    pub(crate) vocab: crate::vocab::Vocab,
    pub(crate) folder_scan: crate::sidebar::FolderScan,
    /// 写入线程写完一条时的通知
    pub(crate) words_changed: Option<async_channel::Sender<()>>,
    /// 当前显示的结果可以收藏的词(星标);提示页没有
    pub(crate) star: Option<String>,
    /// 星标按钮在窗口里的位置(调试状态的 `star_bounds` 用,检查鼠标停留的提示)
    pub(crate) star_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) vocab_star_us: Option<f64>,
    /// 删除生词本的确认行:(编号, 词数)
    pub(crate) vocab_confirming: Option<(u64, usize)>,
    /// 正在确认移除的词典(A-05)
    pub(crate) remove_confirming: Option<u64>,
    /// 鼠标停在哪个拖动手柄上(A-04):(是不是翻译引擎, 编号)
    pub(crate) grip_hover: Option<(bool, u64)>,
    /// 第一本词典的拖动手柄在窗口里的位置(调试状态的 `grip_bounds` 用,检查抓手光标)
    pub(crate) grip_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) vocab_export_result: Option<Result<(), String>>,
    pub(crate) name_edit: Option<crate::sidebar::NameEdit>,

    /// 双击和划词取词、取词组合键(见 select_flow.rs)
    pub(crate) select: crate::select_flow::SelectRuntime,
    /// AI 改句:各家的密钥、快捷键、弹框
    pub(crate) ai: crate::ai_correct::AiState,
    /// 在线语音的各家(见 tts_ui.rs)
    pub(crate) tts: Vec<crate::tts_ui::TtsSlot>,
    /// 设置页内容的滚动(旧地址 settings/capture 滚到取词一节,W-23)
    pub(crate) settings_scroll: ScrollHandle,
    /// 生词本页(见 vocab_page.rs)
    pub(crate) vocab_page: crate::vocab_page::VocabPage,
    /// 收藏的句子和收藏页(见 sentences.rs、favorites_page.rs)
    pub(crate) sentences: crate::sentences::Sentences,
    pub(crate) favorites: crate::favorites_page::FavoritesPage,
    // 第 10 阶段:数据库(见 words_db.rs)、查询次数(见 counts.rs)
    pub(crate) words_db: Option<crate::words_db::Db>,
    pub(crate) words_db_info: crate::sidebar::WordsDbInfo,
    pub(crate) counts: crate::counts::Counts,
    /// 第 11 阶段:同步(见 sync_ui.rs)
    pub(crate) sync_ui: crate::sync_ui::SyncUi,
    /// 这次查询记入了历史:结果到了以后原形也算一次(A-34)
    count_lemma_for: Option<u64>,
    // 第 10 阶段:快捷键表和设置页上的录制状态(见 shortcuts.rs、shortcut_page.rs)
    pub(crate) shortcuts: crate::shortcuts::Shortcuts,
    pub(crate) shortcut_ui: crate::shortcut_page::ShortcutUi,

    /// 当前显示的查询编号
    pub(crate) current: u64,
    /// 最近一次让 WebView 加载的页面编号,和最近一次收到 `ready` 的页面编号
    pub(crate) shown_page: u64,
    pub(crate) ready_page: Option<u64>,
    /// 收到过 `ready` 的最大页面编号(查询编号只增不减)
    pub(crate) max_ready: u64,
    /// 还没回来的联想(代次)、还没出结果的查询(编号);调试接口的 `busy` 用
    pub(crate) suggest_pending: Option<u64>,
    pub(crate) query_pending: Option<u64>,
    /// 最近一次发起的查询编号
    pub(crate) last_started: u64,
    cancel: CancelToken,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active_tab: Option<usize>,
    /// 标签栏的滚动、拖动、展开面板(见 tab_strip.rs)
    pub(crate) strip: crate::tab_strip::TabStrip,

    pub(crate) status: SharedString,
    /// 第 12 阶段:翻译页(见 translate_page.rs);最近显示的查词页或翻译页(D19)
    pub(crate) translate: crate::translate_page::TranslateUi,
    /// 第 14 阶段:分析页(见 analyze_page.rs)
    pub(crate) analyze: crate::analyze_page::AnalyzeUi,
    /// 第 16 阶段:阅读页(见 reading_page.rs)
    pub(crate) reading: crate::reading_page::ReadingUi,
    pub(crate) main_mode: View,
    /// 上一帧的窗口宽度和缩放(翻译页"查询"按钮的位置、取词框的位置)
    pub(crate) window_width: Pixels,
    pub(crate) scale_factor: f32,
    /// 主窗口自己的焦点:设置页、生词本页上没有输入框获得焦点时用它,
    /// 让按键经过根元素的捕获阶段(快捷键)
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl MainWindow {
    pub fn new(
        store: Arc<Store>,
        boot: crate::startup::Boot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let look = Look::new(&store.theme());
        let (tx, rx) = async_channel::unbounded::<PageMessage>();

        let p = &look.theme.palette.paper_bg;
        let pool = ResourcePool::new(4);
        let params = webview::BuilderParams {
            store: store.clone(),
            pool: pool.clone(),
            messages: tx,
            background: (p.r(), p.g(), p.b()),
            focused: true,
            label: "main".into(),
        };
        let webview = cx.new(|cx| webview::build(params, window, cx).expect("创建 WebView 失败"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("查词"));

        let sub = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let text = state.read(cx).value().to_string();
                // 在历史或生词本视图里打字:切回候选(H-06);清空搜索框不切换
                if !text.trim().is_empty() && this.sidebar.view != crate::sidebar::SideView::Candidates {
                    this.set_side_view(crate::sidebar::SideView::Candidates, cx);
                }
                crate::debug::recorder::suggest_input(&text);
                this.suggest(text, cx);
            }
            InputEvent::PressEnter { .. } => {
                // 历史或生词本视图里有选中项:查它(不改查词历史,A-14)
                if this.side_enter(window, cx) {
                    return;
                }
                // 用方向键选过候选词时查选中的词,否则查搜索框里的文字
                let text = state.read(cx).value().to_string();
                if let Some(l) = this.nav.enter(&text) {
                    this.start_lookup(l, window, cx);
                }
            }
            _ => {}
        });

        // 页面消息经通道回到界面线程处理
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this.update_main(cx, |this, window, cx| this.on_page_message(msg, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        input.update(cx, |s, cx| s.focus(window, cx));
        let translate = crate::translate_page::TranslateUi::new(window, cx);
        let analyze = crate::analyze_page::AnalyzeUi::new(store.clone(), online::ai::Style::Normal, window, cx);
        let reading = crate::reading_page::ReadingUi::new(boot.settings.reading.vocab.is_some(), window, cx);

        let mut this = Self {
            store,
            look,
            view: View::Lookup,
            input,
            webview,
            persist: boot.persist,
            settings_info: crate::manager::SettingsInfo {
                notices: boot.status().into_iter().collect(),
                load_error: boot.load_error,
                notice: boot.notice,
                ..Default::default()
            },
            settings: boot.settings,
            slots: Vec::new(),
            next_slot: 1,
            block_cache: mdx::BlockCache::new(crate::BLOCK_CACHE_BYTES),
            pool,
            own_window: None,
            watcher: None,
            fg_watcher: None,
            capture_stats: Default::default(),
            capture_channels: None,
            popups: Vec::new(),
            spare: None,
            next_popup: 1,
            user_styles: Default::default(),
            rejected_styles: Default::default(),
            custom_card: None,
            own_hwnd: crate::popup::hwnd_of(window),
            mcp_calls: None,
            mcp_server: None,
            mcp_token: None,
            mcp_error: None,
            mcp_stats: Default::default(),
            browser: Default::default(),
            last_shown: None,
            tray: None,
            tray_error: None,
            hint: Default::default(),
            instance: Default::default(),
            update: Default::default(),
            autostart: Default::default(),
            debug: None,
            debug_error: None,
            debug_subscriptions: Vec::new(),
            engines: Vec::new(),
            unknown_translators: Vec::new(),
            unknown_dicts: Vec::new(),
            browsing: false,
            list_scroll: UniformListScrollHandle::new(),
            nav: Nav::default(),
            sidebar: Default::default(),
            search_history: Default::default(),
            vocab: crate::vocab::Vocab::loading(),
            folder_scan: Default::default(),
            words_changed: None,
            star: None,
            star_bounds: Default::default(),
            vocab_star_us: None,
            vocab_confirming: None,
            remove_confirming: None,
            grip_hover: None,
            grip_bounds: Default::default(),
            vocab_export_result: None,
            name_edit: None,
            select: Default::default(),
            ai: Default::default(),
            tts: Vec::new(),
            settings_scroll: ScrollHandle::new(),
            vocab_page: Default::default(),
            sentences: crate::sentences::Sentences::loading(),
            favorites: Default::default(),
            words_db: None,
            words_db_info: Default::default(),
            sync_ui: Default::default(),
            counts: Default::default(),
            count_lemma_for: None,
            shortcuts: Default::default(),
            shortcut_ui: Default::default(),
            accents: None,
            current: WELCOME_PAGE,
            shown_page: WELCOME_PAGE,
            ready_page: None,
            max_ready: 0,
            suggest_pending: None,
            query_pending: None,
            last_started: WELCOME_PAGE,
            cancel: CancelToken::new(),
            tabs: Vec::new(),
            active_tab: None,
            strip: Default::default(),
            status: SharedString::default(),
            translate,
            analyze,
            reading,
            main_mode: View::Lookup,
            window_width: window.viewport_size().width,
            scale_factor: window.scale_factor(),
            focus: cx.focus_handle(),
            _subscriptions: vec![sub],
        };
        let sub = this.subscribe_translate(window, cx);
        this._subscriptions.push(sub);
        let sub = this.subscribe_analyze(window, cx);
        this._subscriptions.push(sub);
        this.init_shortcuts();
        this.load_user_styles();
        this.refresh_custom_card();
        this.start_words(window, cx);
        this.load_all_dicts(window, cx);
        this.load_translators(window, cx);
        this.start_capture(window, cx);
        this.start_select(window, cx);
        this.start_ai(window, cx);
        this.start_tts(window, cx);
        this.start_mcp_bridge(window, cx);
        this.start_browser_bridge(window, cx);
        this.start_debug(window, cx);
        this.start_tray(window, cx);
        this.start_update(window, cx);
        this.refresh_autostart();
        // 抓手光标(A-04):gpui 在 Windows 上没有抓手光标,自己换
        ::platform::cursor::install(this.own_hwnd);
        crate::debug::recorder::window_shown();
        this
    }

    pub(crate) fn set_status(&mut self, status: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = status.into();
        cx.notify();
    }

    /// 可用词典变化后:刷新提示页和候选词,并重新查询当前的词。
    pub(crate) fn library_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dicts_loading() == 0 {
            crate::debug::recorder::dicts_ready();
        }
        let text = self.input.read(cx).value().to_string();
        self.suggest(text, cx);
        match self.nav.current().map(str::to_string) {
            Some(word) => self.lookup(word, false, window, cx),
            None => {
                self.star = None;
                self.show_page(WELCOME_PAGE, cx)
            }
        }
    }

    /// 切换整页:查词页、翻译页、收藏页、设置页等。除查词页外都是 gpui 原生界面,
    /// 期间把 WebView 藏起来(不重新加载,第 12 阶段 D4)。
    pub(crate) fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.view;
        self.view = view;
        if view == View::Settings(SettingsTab::About) && from != view {
            self.refresh_autostart();
        }
        if view.on_rail() {
            self.main_mode = view;
        }
        self.translate.lookup = None;
        // 离开翻译页、设置里的试听都停
        if view != View::Translate || from != view {
            crate::speak::stop(self, None, cx);
        }
        if view == View::Settings(SettingsTab::Speech) && from != view {
            self.refresh_accents(cx);
        }
        let lookup = view == View::Lookup;
        self.webview.update(cx, |w, _| if lookup { w.show() } else { w.hide() });
        if lookup {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        } else if view == View::Translate {
            if from != View::Translate {
                self.focus_translate(window, cx);
            }
        } else if view == View::Analyze {
            if from != View::Analyze {
                // 还没分析过时,风格跟设置里的默认风格
                if matches!(self.analyze.analysis.outcome, crate::ai_analysis::Outcome::Idle) {
                    self.analyze.analysis.style = self.ai_style();
                }
                self.focus_analyze(window, cx);
            }
        } else if from != view {
            // 设置页、收藏页:焦点不能留在不再显示的搜索框、翻译框上,否则按键
            // 只到窗口的根节点,经过不了下面的捕获阶段,快捷键全部失效
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// 设置页的返回箭头:回到进入之前的那一页(D19)
    pub(crate) fn leave_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.main_mode == View::Vocab {
            // 在设置里可能删了这一本:重新读一遍,页码也跟着
            self.open_vocab_book(self.vocab_page.book, window, cx);
        } else {
            self.set_view(self.main_mode, window, cx);
        }
    }

    /// 主题变化后重新加载当前页面,让 `/theme.css` 生效。
    pub(crate) fn reload_page(&mut self, cx: &mut Context<Self>) {
        self.show_page(self.current, cx);
    }

    fn show_page(&mut self, id: u64, cx: &mut Context<Self>) {
        self.shown_page = id;
        // 同一编号重新加载(换主题)时也要等新的 ready
        self.ready_page = None;
        let url = webview::page_load_url(id);
        self.webview.update(cx, |w, _| w.load_url(&url));
    }

    // ---------------- 联想 ----------------

    pub(crate) fn suggest(&mut self, text: String, cx: &mut Context<Self>) {
        let generation = self.nav.begin_suggest();
        if text.trim().is_empty() {
            self.suggest_pending = None;
            self.nav.clear_candidates();
            crate::debug::recorder::suggest_updated(&text, 0);
            cx.notify();
            return;
        }
        self.suggest_pending = Some(generation);
        let lib = self.store.library();
        let task = cx.background_spawn({
            let text = text.clone();
            async move { lib.suggest(&text, SUGGEST_LIMIT) }
        });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let count = list.len();
            let _ = this.update(cx, |this, cx| {
                if this.suggest_pending == Some(generation) {
                    this.suggest_pending = None;
                }
                // 只接受最新一次输入的结果
                if this.nav.finish_suggest(generation, list) {
                    crate::debug::recorder::suggest_updated(&text, count);
                    this.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn move_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        // 方向键移动时直接显示该词,不记入历史
        let Some(l) = self.nav.move_selection(delta) else { return };
        if let Some(i) = self.nav.selected() {
            self.list_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        self.start_lookup(l, window, cx);
    }

    // ---------------- 查词 ----------------

    pub fn lookup(&mut self, word: String, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(l) = self.nav.lookup(&word, record) {
            self.start_lookup(l, window, cx);
        }
    }

    /// 代理的预览和查看结构:查一个词,不记进历史,在线词典也不推迟(与方向键浏览不同)。
    /// 返回这次查询的编号;词是空的返回 `None`。
    pub(crate) fn lookup_unrecorded(&mut self, word: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        let l = self.nav.lookup(word, false)?;
        self.start_lookup(l, window, cx);
        self.browsing = false;
        Some(self.last_started)
    }

    /// 执行 [`Nav`] 给出的一次查询。
    pub(crate) fn start_lookup(&mut self, l: Lookup, window: &mut Window, cx: &mut Context<Self>) {
        let Lookup { word, record, search } = l;
        self.browsing = !record;
        if search {
            self.record_search(&word, cx);
        }

        // 新的查询到来,取消还在进行的旧查询
        self.cancel.cancel();
        let cancel = CancelToken::new();
        self.cancel = cancel.clone();
        let id = self.store.next_query_id();
        self.query_pending = Some(id);
        self.last_started = id;
        self.count_lemma_for = search.then_some(id);
        crate::debug::recorder::query_started(id, &word, record);

        let store = self.store.clone();
        let task = cx.background_spawn(async move { store.run_query_with(id, &word, &cancel, true) });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.query_pending == Some(id) {
                    this.query_pending = None;
                }
                match outcome {
                    Some(outcome) => this.show_result(outcome, cx),
                    None => cx.notify(),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn show_result(&mut self, r: QueryOutcome, cx: &mut Context<Self>) {
        // 晚到的旧结果不显示
        if r.query < self.current {
            return;
        }
        self.current = r.query;
        self.star = crate::vocab::star_word(&r.word, r.lemma.as_deref());
        if self.count_lemma_for.take() == Some(r.query)
            && let Some(star) = self.star.clone()
        {
            self.count_lemma(&r.word, &star, cx);
        }
        crate::debug::recorder::query_result(r.query);
        self.active_tab = r.tabs.iter().find(|t| !t.loading).map(|t| t.key);
        self.tabs = r.tabs;
        self.show_page(r.query, cx);
        // 用方向键在候选词里移动时,每经过一个词都会查一次本地词典(很快),
        // 但在线词典要等停下来再查,不给对方服务器发一串用不上的请求
        let delay = if self.browsing { crate::flow::BROWSE_DELAY } else { std::time::Duration::ZERO };
        crate::flow::start_online(self, r.query, &r.word, delay, cx);
        cx.notify();
    }

    pub(crate) fn go(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.nav.go(delta) else { return };
        let word = l.word.clone();
        self.input.update(cx, |s, cx| s.set_value(word.clone(), window, cx));
        self.suggest(word, cx);
        self.start_lookup(l, window, cx);
    }

    fn can_go(&self, delta: isize) -> bool {
        self.nav.can_go(delta)
    }

    fn on_page_message(&mut self, msg: PageMessage, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            // 双击、选中查询按钮、词条链接:与取词用同一套清理(第 6 阶段 D1)
            PageMessage::Lookup(word) => {
                if let Some(word) = crate::selection::clean_lookup(&word) {
                    self.lookup_from_page(word, true, window, cx);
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
                if (url.starts_with("http://") || url.starts_with("https://")) && crate::debug::log::external_link(&url, "main") {
                    cx.open_url(&url);
                }
            }
            PageMessage::OpenSettings(tab) => {
                self.set_view(View::Settings(SettingsTab::from_page(tab.as_deref())), window, cx);
            }
            PageMessage::Size(_) => {}
            PageMessage::Ready(q) => {
                if let Some(q) = q {
                    self.ready_page = Some(q);
                    self.max_ready = self.max_ready.max(q);
                    if self.dicts_loading() == 0 {
                        crate::debug::recorder::dicts_ready();
                    }
                    crate::debug::recorder::page_ready(q);
                }
                crate::flow::page_ready(self, cx);
            }
            PageMessage::Retry(Some(dict)) => {
                if let Some(word) = self.nav.current().map(str::to_string) {
                    crate::flow::retry_online(self, dict, &word, cx);
                }
            }
            // 焦点在词条区时按的快捷键,页面按当前的快捷键表转发(K-09)
            PageMessage::Key(k) => self.on_page_key(&k, window, cx),
            // "没有找到"页上的"去翻译"(D18):把这次查的文字带到翻译页
            PageMessage::Translate => {
                if let Some(text) = self.nav.current().map(str::to_string) {
                    self.translate_text(&text, window, cx);
                }
            }
            PageMessage::Copy | PageMessage::Speak(_) | PageMessage::Close | PageMessage::Retry(None) => {}
        }
    }

    /// 与页面里点词条跳转相同:设搜索框、联想、查词。
    pub(crate) fn lookup_from_page(&mut self, word: String, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value(word.clone(), window, cx));
        self.suggest(word.clone(), cx);
        self.lookup(word, record, window, cx);
    }

    /// 与 `Ctrl+K` 相同:聚焦搜索框并全选
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    }

    pub(crate) fn scroll_to_dict(&mut self, dict: usize, cx: &mut Context<Self>) {
        self.active_tab = Some(dict);
        let _ = self.webview.read(cx).raw().evaluate_script(&format!("window.qy && qy.scrollTo({dict})"));
        cx.notify();
    }

    // ---------------- 界面 ----------------

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        // 查词页以外后退、前进不可用,留在原位(D12)
        let off_lookup = self.view != View::Lookup;
        if !self.view.on_rail() {
            return TitleBar::new().bg(look.shell_bg).border_color(look.shell_bg).child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(no_drag(
                        Button::new("leave-settings")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .on_click(cx.listener(|this, _, window, cx| this.leave_page(window, cx))),
                    ))
                    .child(
                        h_flex()
                            .pl_2()
                            .gap_1p5()
                            .items_center()
                            .children(title_decoration(look))
                            .child(
                                div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(look.shell_text).child("设置"),
                            ),
                    ),
            );
        }
        let settings_button = Button::new("open-settings")
            .ghost()
            .small()
            .icon(IconName::Settings)
            .on_click(cx.listener(|this, _, window, cx| {
                this.set_view(View::Settings(SettingsTab::Dicts), window, cx)
            }));
        TitleBar::new().bg(look.shell_bg).border_color(look.shell_bg).child(
            h_flex()
                .gap_1()
                .items_center()
                .child(no_drag(
                    Button::new("back")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronLeft)
                        .disabled(off_lookup || !self.can_go(-1))
                        .on_click(cx.listener(|this, _, window, cx| this.go(-1, window, cx))),
                ))
                .child(no_drag(
                    Button::new("forward")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronRight)
                        .disabled(off_lookup || !self.can_go(1))
                        .on_click(cx.listener(|this, _, window, cx| this.go(1, window, cx))),
                ))
                .child(
                    h_flex().pl_2().gap_1p5().items_center().children(title_decoration(look)).child(
                        div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(look.shell_text).child(
                            if settings::dirs().is_test() { "轻语词典(测试模式)" } else { "轻语词典" },
                        ),
                    ),
                )
                .when(!self.status.is_empty(), |el| {
                    el.child(div().pl_3().text_xs().text_color(look.shell_muted).child(self.status.clone()))
                }),
        )
        .child(div().pr_1().child(no_drag(settings_button)))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let count = self.nav.candidates().len();
        let rows_look = look.clone();
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        match e.keystroke.key.as_str() {
                            "down" => this.side_move(1, window, cx),
                            "up" => this.side_move(-1, window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    }))
                    .child(Input::new(&self.input).small().cleanable(true)),
            )
            .child(self.render_side_switch(cx))
            .when(self.sidebar.view != crate::sidebar::SideView::Candidates, |el| el.child(self.render_side_list(cx)))
            .when(self.sidebar.view == crate::sidebar::SideView::Candidates, |el| el.child(
                uniform_list(
                    "suggestions",
                    count,
                    cx.processor(move |this, range: Range<usize>, _window, cx| {
                        range
                            .map(|i| this.render_row(i, &rows_look, cx).into_any_element())
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.list_scroll)
                .flex_1()
                .w_full()
                .px_2(),
            ))
    }

    fn render_row(&self, i: usize, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let word = self.nav.candidates().get(i).cloned().unwrap_or_default();
        let selected = self.nav.selected() == Some(i);
        let style = look.theme.shape.selection;
        let mut row = h_flex()
            .id(("row", i))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .gap_2()
            .items_center()
            .rounded(look.radius)
            .text_sm()
            .text_color(if selected { look.shell_text } else { look.shell_muted })
            .cursor_pointer()
            .hover(|s| s.bg(look.hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(l) = this.nav.click(i) {
                    this.start_lookup(l, window, cx);
                }
            }));
        if selected {
            row = match style {
                Selection::Fill => row.rounded(px(0.)).bg(look.accent).text_color(look.accent_on),
                Selection::SoftPill => row.bg(look.accent_soft).text_color(look.accent),
                Selection::SolidPill => row
                    .rounded_full()
                    .bg(look.accent)
                    .text_color(look.accent_on)
                    .font_weight(FontWeight::BOLD),
                Selection::Dot => row.child(div().size(px(5.)).rounded_full().bg(look.accent)),
                Selection::BoldTrailingDot => row.font_weight(FontWeight::BOLD),
            };
        }
        row = row.child(div().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().child(word));
        if selected && style == Selection::BoldTrailingDot {
            row = row.child(div().size(px(6.)).rounded_full().bg(look.accent));
        }
        row
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let star = self.render_star(cx).map(IntoElement::into_any_element);
        crate::tab_strip::render(&self.strip, &self.tabs, self.active_tab, &self.look, crate::tab_strip::Size::Main, star, cx)
    }

    fn render_paper(&self) -> impl IntoElement {
        let look = &self.look;
        let paper = div().size_full().bg(look.paper_bg).child(self.webview.clone());
        match look.theme.shape.paper_card {
            // 内嵌卡片:四周留白 + 描边。WebView 是原生子窗口,圆角裁剪不了,只画描边。
            Some((inset, border)) => div()
                .flex_1()
                .min_h_0()
                .pr(px(inset))
                .pb(px(inset))
                .child(div().size_full().border(px(border)).border_color(look.paper_line).child(paper)),
            None => div().flex_1().min_h_0().border_l(look.line).border_color(look.shell_line).child(paper),
        }
    }
}

/// 在任务里更新主窗口:用任务绑定的窗口(`spawn_in` 的那个),不用 `WeakEntity::update_in`。
///
/// gpui-pre 的 `update_in` 按"实体当前属于哪个窗口"找窗口,而这个记录会被别的窗口改写:
/// 别的窗口在画面时读了主窗口实体,主窗口就记到了那个窗口名下;那个窗口一关,
/// 主窗口的 `update_in` 就全部失败,直到主窗口自己再画一帧(2026-11-19,取词框的星标)。
/// 这里的循环失败一次就退出,所以必须用不受它影响的写法。
pub(crate) trait UpdateMain {
    fn update_main<R>(
        &self,
        cx: &mut AsyncWindowContext,
        f: impl FnOnce(&mut MainWindow, &mut Window, &mut Context<MainWindow>) -> R,
    ) -> gpui_kit::Result<R>;
}

impl UpdateMain for WeakEntity<MainWindow> {
    fn update_main<R>(
        &self,
        cx: &mut AsyncWindowContext,
        f: impl FnOnce(&mut MainWindow, &mut Window, &mut Context<MainWindow>) -> R,
    ) -> gpui_kit::Result<R> {
        cx.update(|window, cx| self.update(cx, |m, cx| f(m, window, cx))).and_then(|r| r)
    }
}

impl crate::tab_strip::TabHost for MainWindow {
    // 翻译页有自己的一条引擎标签栏(第 12 阶段 X2 的退路:按当前页面取哪一条)
    fn strip(&self) -> &crate::tab_strip::TabStrip {
        if self.view == View::Translate { &self.translate.strip } else { &self.strip }
    }
    fn strip_tabs(&self) -> &[Tab] {
        if self.view == View::Translate { &self.translate.tabs } else { &self.tabs }
    }
    fn strip_mut(&mut self) -> &mut crate::tab_strip::TabStrip {
        if self.view == View::Translate { &mut self.translate.strip } else { &mut self.strip }
    }
    fn pick_tab(&mut self, key: usize, cx: &mut Context<Self>) {
        if self.view == View::Translate {
            self.translate_pick(key, cx);
        } else {
            self.scroll_to_dict(key, cx);
        }
    }
}

impl crate::flow::ResultHost for MainWindow {
    fn store(&self) -> &Arc<Store> {
        &self.store
    }
    fn current_query(&self) -> u64 {
        self.current
    }
    fn latest_query(&self) -> u64 {
        self.last_started.max(self.current)
    }
    fn origin(&self) -> String {
        "main".into()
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
        self.show_page(self.current, cx);
    }
    fn offers_translate(&self) -> bool {
        true
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 查词页 ↔ 翻译页、翻译框里打字的耗时(第 12 阶段 T-01、T-02)
        self.translate.timing.on_render(window);
        // 切换侧栏视图的耗时:到下一帧画完(T-06)
        if let Some(t) = self.sidebar.switch_started.take() {
            let cell = self.sidebar.switch_ms.clone();
            window.on_next_frame(move |_, _| cell.set(Some(t.elapsed().as_secs_f64() * 1000.)));
        }
        self.strip.sync(self.current, &self.tabs, self.active_tab);
        self.sync_hand_cursor(cx);
        self.window_width = window.viewport_size().width;
        self.scale_factor = window.scale_factor();
        if self.view == View::Vocab {
            // 内容区宽度:窄的时候不显示"最近查询"一列(A-39)
            self.vocab_page.content_width = f32::from(window.viewport_size().width) - crate::translate_page::RAIL_W - SIDEBAR_WIDTH;
            self.refresh_vocab_rows();
        }
        let look = self.look.clone();
        v_flex()
            .size_full()
            .bg(look.shell_bg)
            .text_color(look.shell_text)
            .font_family(look.font.clone())
            // 快捷键:捕获阶段按快捷键表派发,在搜索框之前(第 10 阶段 D5)
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.on_key_capture(e, window, cx)))
            .child(self.render_title_bar(cx))
            .when(look.theme.shape.titlebar_rule > 0., |el| {
                el.child(div().h(px(look.theme.shape.titlebar_rule)).bg(look.shell_line))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .map(|el| match self.view {
                        View::Lookup => el.child(self.render_mode_rail(cx)).child(self.render_sidebar(cx)).child(
                            v_flex()
                                .flex_1()
                                .h_full()
                                .min_w_0()
                                .child(self.render_tabs(cx))
                                .child(self.render_paper()),
                        ),
                        View::Settings(tab) => el
                            .child(self.render_settings_nav(tab, cx))
                            .child(self.render_settings_content(tab, cx)),
                        View::Favorites => {
                            el.child(self.render_mode_rail(cx)).child(self.render_favorites_nav(cx)).child(self.render_sentences(cx))
                        }
                        View::Vocab => el
                            .child(self.render_mode_rail(cx))
                            .child(self.render_favorites_nav(cx))
                            .child(self.render_vocab_content(window, cx)),
                        View::Translate => el.child(self.render_mode_rail(cx)).child(self.render_translate_page(window, cx)),
                        View::Analyze => el
                            .child(self.render_mode_rail(cx))
                            .child(self.render_analyze_history(cx))
                            .child(self.render_analyze_page(window, cx)),
                        View::Reading => el.child(self.render_mode_rail(cx)).child(self.render_reading_page(cx)),
                    }),
            )
    }
}

/// 标题栏里产品名前的装饰(设计 3.4;第 8 阶段 D4):德式功能主义是一个信号圆点,可爱风是一朵强调色的小花。
fn title_decoration(look: &crate::theme_ui::Look) -> Option<AnyElement> {
    use render::theme::Decoration;
    match look.theme.shape.decoration {
        Decoration::None => None,
        Decoration::SignalDot => Some(div().size(px(6.)).rounded_full().bg(look.accent).into_any_element()),
        Decoration::Flower => Some(div().text_size(px(13.)).text_color(look.accent).child("✿").into_any_element()),
    }
}
