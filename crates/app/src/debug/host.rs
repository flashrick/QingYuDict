//! 调试接口的界面线程一侧(架构文档 7.5.4),以及"设置 · 开发者"页里的那几行。

use std::time::{Duration, Instant};

use ::platform::screen;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::server::{Action, ApiError, Call, CallResult, Op, Out, Service, Target, Until, Wait, js_truthy, unwrap_result, wrap_script};
use crate::theme_ui::hsla;
use crate::window::MainWindow;
use crate::window::UpdateMain as _;

/// 退出前给回复留出的时间
const QUIT_DELAY: Duration = Duration::from_millis(100);
/// `wait` 检查条件的间隔
const POLL: Duration = Duration::from_millis(20);
/// `wait` 的 `js` 条件:执行间隔,以及每次执行最多等多久
const JS_POLL: Duration = Duration::from_millis(50);
const JS_EVAL_TIMEOUT: Duration = Duration::from_secs(2);
/// 等 `eval` 回调时检查的间隔
const EVAL_POLL: Duration = Duration::from_millis(5);
/// `wait` 成功时附带的状态里列多少个候选词
const WAIT_STATE_CANDIDATES: usize = 50;

/// 操作的回复:发起了查询时给出它的编号
fn action_reply(before: u64, after: u64) -> Out {
    Out::Json(200, json!({"ok": true, "query": (after != before).then_some(after)}))
}

fn manage_error(e: crate::manager::ManageError) -> ApiError {
    use crate::manager::ManageError;
    match e {
        ManageError::NoSuchSlot(id) => ApiError::not_found(format!("没有编号为 {id} 的词典")),
        ManageError::Bad(m) => ApiError::bad_request(m),
        ManageError::Refused(m) => ApiError::invalid_state(m),
    }
}

fn vocab_error(e: crate::vocab::VocabError) -> ApiError {
    use crate::vocab::VocabError;
    match e {
        VocabError::Bad(m) => ApiError::bad_request(m),
        VocabError::NoSuchBook(id) => ApiError::not_found(format!("没有编号为 {id} 的生词本")),
        VocabError::Refused(m) => ApiError::invalid_state(m),
    }
}

fn engine_error(e: crate::translators::EngineError) -> ApiError {
    use crate::translators::EngineError;
    match e {
        EngineError::NoSuchEngine(id) => ApiError::not_found(format!("没有这个翻译引擎: {id}")),
        EngineError::Bad(m) => ApiError::bad_request(m),
    }
}

/// 在线设置的回复(`options.online`、状态里的 `online`)
pub(crate) fn online_state(store: &crate::store::Store) -> Value {
    match store.online() {
        None => json!({"available": false}),
        Some(o) => {
            let opts = o.options();
            json!({
                "available": true,
                "overridden": opts.endpoints.is_some(),
                "endpoints": opts.endpoints.as_ref().map(|e| {
                    online::Endpoints::NAMES.iter().map(|n| (n.to_string(), json!(e.get(n)))).collect::<serde_json::Map<_, _>>()
                }),
                "block_external": opts.block_external,
                "timeout_ms": opts.timeout.map_or(online::TIMEOUT.as_millis() as u64, |t| t.as_millis() as u64),
                "inflight": o.inflight(),
                "requests": o.request_count(),
                "cache_entries": o.cache_entries(),
            })
        }
    }
}

fn closed<T>(_: T) -> ApiError {
    ApiError::window_closed()
}

/// 按键名(如 `down`、`alt-left`、`enter`)
fn parse_key(name: &str) -> Result<Keystroke, ApiError> {
    Keystroke::parse_with_os(name, OperatingSystem::Windows).map_err(|_| ApiError::bad_request(format!("认不出的按键: {name}")))
}

/// 打出一个字符的按键:`key_char` 是这个字符本身,大写字母带 Shift
fn char_keystroke(ch: char) -> Result<Keystroke, ApiError> {
    if ch.is_control() {
        return Err(ApiError::bad_request(format!("type 不能含控制字符(U+{:04X});回车等请用 key", ch as u32)));
    }
    let mut k = parse_key(if ch == ' ' { "space" } else { "a" })?;
    if ch != ' ' {
        k.key = ch.to_lowercase().to_string();
    }
    k.modifiers.shift = ch.is_uppercase();
    k.key_char = Some(ch.to_string());
    Ok(k)
}

impl MainWindow {
    /// 启动时调用一次:按本次启动的决定开调试接口,并接收它转来的命令。
    pub(crate) fn start_debug(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let startup = super::startup();
        if !startup.api {
            return;
        }
        let (tx, rx) = async_channel::unbounded::<Call>();
        match Service::start(startup.port, tx, settings::dirs().debug_endpoint(), startup.devtools_port) {
            Ok(s) => {
                if cfg!(debug_assertions) {
                    eprintln!("[调试接口] 已启动 {}", s.url());
                }
                self.debug = Some(s);
            }
            Err(e) => {
                self.debug_error = Some(e);
                return;
            }
        }

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(Call { op, reply }) = rx.recv().await {
                match op {
                    // 要等的操作单独一个任务,循环继续收下一条
                    Op::Eval { script, target, timeout } => {
                        let this = this.clone();
                        cx.spawn(async move |cx| {
                            let _ = reply.send(eval(&this, &script, target, timeout, cx).await);
                        })
                        .detach();
                    }
                    Op::Screenshot(target) => {
                        let this = this.clone();
                        cx.spawn(async move |cx| {
                            let _ = reply.send(screenshot(&this, target, cx).await);
                        })
                        .detach();
                    }
                    Op::Wait(w) => {
                        let this = this.clone();
                        cx.spawn(async move |cx| {
                            let _ = reply.send(wait(&this, w, cx).await);
                        })
                        .detach();
                    }
                    // 按键要在主窗口的更新之外派发:按键绑定和搜索框的事件会回头更新主窗口
                    // AI 弹框里的按键和按钮:在弹框自己的窗口里做
                    Op::Action(a @ (Action::AiPopupKey { .. } | Action::AiPopupOp { .. })) => {
                        let _ = reply.send(dispatch_ai(&this, a, cx).await);
                    }
                    Op::Action(a @ (Action::Type(_) | Action::Key(_) | Action::Submit | Action::PopupKey { .. })) => {
                        let r = dispatch_keys(&this, a, cx).await;
                        let gone = matches!(&r, Err(e) if e.code == "window_closed");
                        let _ = reply.send(r);
                        if gone {
                            break;
                        }
                    }
                    // 标签栏的滚轮和拖动派发真实的鼠标事件,也要在窗口的更新之外
                    Op::Action(Action::TabStrip { target, op }) => {
                        let r = dispatch_strip(&this, target, op, cx).await;
                        let _ = reply.send(r);
                    }
                    op => match this.update_main(cx, |this, window, cx| this.debug_call(op, window, cx)) {
                        Ok(r) => {
                            let _ = reply.send(r);
                        }
                        Err(_) => {
                            let _ = reply.send(Err(ApiError::window_closed()));
                            break;
                        }
                    },
                }
            }
        })
        .detach();

        // 退出时停服务、删除 debug-endpoint.json
        let sub = cx.on_app_quit(|this, _| {
            this.debug = None;
            async {}
        });
        self.debug_subscriptions.push(sub);
    }

    /// 执行一条同步的命令(读状态、按键以外的操作、退出)。
    fn debug_call(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) -> CallResult {
        match op {
            Op::State { candidates, history, vocab } => {
                // 生词表的行在绘制时才算;刚切到阅读页、还没绘制时先算好,免得读到旧的
                self.rd_refresh_rows();
                let mut v = self.debug_state(candidates, window, cx);
                v["search_history"] = self.history_debug(history);
                v["vocab"] = self.vocab_debug(vocab);
                Ok(Out::Json(200, v))
            }
            Op::Action(Action::Sync { name, args }) => Ok(Out::Json(200, self.sync_debug_action(&name, &args, cx)?)),
            Op::SetSync(v) => Ok(Out::Json(200, self.sync_configure(&v)?)),
            Op::Action(Action::VocabCreate(name)) => {
                let id = self.vocab_create(&name, cx).map_err(vocab_error)?;
                Ok(Out::Json(200, json!({"ok": true, "query": null, "id": id})))
            }
            Op::SetOnline(o) => {
                let Some(online) = self.store.online() else {
                    return Err(ApiError::invalid_state("网络线程没有启动,在线词典不可用"));
                };
                let mut opts = online.options();
                if o.reset_endpoints {
                    opts.endpoints = None;
                }
                if !o.endpoints.is_empty() {
                    let mut e = opts.endpoints.take().unwrap_or_default();
                    for (k, url) in &o.endpoints {
                        e.set(k, url);
                    }
                    opts.endpoints = Some(e);
                }
                if let Some(b) = o.block_external {
                    opts.block_external = b;
                }
                opts.timeout = o.timeout_ms.map(Duration::from_millis);
                online.set_options(opts).map_err(|e| ApiError::invalid_state(e.to_string()))?;
                Ok(Out::Json(200, online_state(&self.store)))
            }
            Op::OnlineLog(since) => {
                let Some(online) = self.store.online() else {
                    return Ok(Out::Json(200, json!({"next": since + 1, "entries": []})));
                };
                let entries: Vec<Value> = online
                    .requests_since(since)
                    .into_iter()
                    .map(|r| {
                        json!({
                            "seq": r.seq, "at_ms": r.at_ms, "service": r.service, "method": r.method,
                            "host": r.host, "path": r.path, "word": r.word, "status": r.status,
                            "ms": r.ms, "outcome": r.outcome, "window": r.window,
                        })
                    })
                    .collect();
                Ok(Out::Json(200, json!({"next": online.request_count() + 1, "entries": entries})))
            }
            Op::Action(Action::AddDicts(paths)) => {
                let before = self.last_started;
                let paths = paths.into_iter().map(std::path::PathBuf::from).collect();
                let (added, skipped) = self.add_dict_paths(paths, window, cx);
                let Out::Json(code, mut v) = action_reply(before, self.last_started) else { unreachable!() };
                v["added"] = json!(added);
                v["skipped"] = json!(skipped);
                Ok(Out::Json(code, v))
            }
            // 关开发者模式会停掉调试接口本身:先回复,稍后再关(与 quit 相同)
            Op::Action(Action::SetDeveloper(false)) => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(QUIT_DELAY).await;
                    let _ = this.update(cx, |this, cx| this.set_developer_mode(false, cx));
                })
                .detach();
                Ok(Out::Json(202, json!({"ok": true, "query": null})))
            }
            Op::Action(a) => {
                let before = self.last_started;
                self.debug_action(a, window, cx)?;
                Ok(action_reply(before, self.last_started))
            }
            Op::Quit => {
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(QUIT_DELAY).await;
                    cx.update(crate::tray::quit);
                })
                .detach();
                Ok(Out::Json(202, json!({"ok": true, "query": null})))
            }
            // 在 start_debug 的循环里另行处理
            Op::Wait(_) | Op::Eval { .. } | Op::Screenshot(_) => Err(ApiError::bad_request("这个操作不能同步执行")),
        }
    }

    /// 执行一个操作。都调用与用户操作相同的函数,不模拟鼠标(架构文档 7.5.3"操作"表)。
    fn debug_action(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) -> Result<(), ApiError> {
        use crate::window::View;
        match a {
            Action::FocusSearch => self.focus_search(window, cx),
            // replace_all 与 set_value 不同,会发出 Change,走与打字相同的联想路径
            Action::SetText(text) => self.input.update(cx, |s, cx| s.replace_all(text, window, cx)),
            Action::Select { index, click, list } if list != crate::sidebar::SideView::Candidates => {
                let count = self.side_len(list);
                if index >= count {
                    return Err(ApiError::invalid_state(format!("这个列表只有 {count} 项,没有第 {index} 项")));
                }
                self.side_select(list, index, click, window, cx);
            }
            Action::Select { index, click, .. } => {
                let count = self.nav.candidates().len();
                if index >= count {
                    return Err(ApiError::invalid_state(format!("只有 {count} 个候选词,没有第 {index} 项")));
                }
                let l = if click { self.nav.click(index) } else { self.nav.browse(index) };
                if let Some(l) = l {
                    self.list_scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                    self.start_lookup(l, window, cx);
                }
            }
            Action::Lookup { word, record } => {
                if word.trim().is_empty() {
                    return Err(ApiError::bad_request("word 不能是空的"));
                }
                self.set_view(View::Lookup, window, cx);
                self.lookup_from_page(word, record, window, cx);
            }
            Action::Back => self.go(-1, window, cx),
            Action::Forward => self.go(1, window, cx),
            Action::SetTheme(n) => self.set_theme(n, cx),
            Action::SetView(v) => self.set_view(v, window, cx),
            Action::Favorites(op) => self.favorites_op(op, window, cx).map_err(ApiError::bad_request)?,
            Action::Translate(op) => self.translate_op(op, window, cx).map_err(ApiError::bad_request)?,
            Action::Analyze(op) => self.analyze_op(op, window, cx).map_err(ApiError::bad_request)?,
            Action::Reading(op) => self.reading_op(op, window, cx).map_err(ApiError::bad_request)?,
            Action::Rail(view) => self.rail_click(view, window, cx),
            Action::ScrollToDict(key) => {
                if !self.tabs.iter().any(|t| t.key == key) {
                    return Err(ApiError::invalid_state(format!("当前页面没有编号为 {key} 的词典")));
                }
                self.scroll_to_dict(key, cx);
            }
            Action::Popup { text, at } => {
                let sel = crate::selection::clean_selection(&text)
                    .ok_or_else(|| ApiError::bad_request("text 清理之后什么都没有(不弹框)"))?;
                self.show_popup(sel, at, crate::debug::recorder::now_ms(), crate::popup::ShowOpts::CTRL_CC, cx);
            }
            Action::CaptureTrigger { text, changed, delay_ms, has_text, at } => {
                use crate::capture::{CLIPBOARD_WAIT, FakeClipboard, take_selection};
                let fake = FakeClipboard { changed, delay: Duration::from_millis(delay_ms), has_text, ..FakeClipboard::new(&text) };
                let trigger_ms = crate::debug::recorder::now_ms();
                // 与真实触发相同:后台线程上等剪贴板、读文本,再回到界面线程弹框
                cx.spawn(async move |this, cx| {
                    let outcome = cx.background_spawn(async move { take_selection(0, &fake, CLIPBOARD_WAIT) }).await;
                    let _ = this.update(cx, |this, cx| this.capture_outcome(outcome, at, trigger_ms, cx));
                })
                .detach();
            }
            Action::InPopup { id, op } => {
                let p = self
                    .popups
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的取词框")))?;
                if let crate::popup::PopupOp::Tab(key) = op
                    && !p.view.read(cx).has_tab(key)
                {
                    return Err(ApiError::invalid_state(format!("取词框 {id} 没有编号为 {key} 的标签")));
                }
                let (window, view) = (p.window, p.view.clone());
                // 在取词框自己的窗口里做,放到下一轮
                cx.spawn(async move |_, cx| {
                    let _ = cx.update_window(window, |_, window, cx| {
                        view.update(cx, |p, cx| {
                            let _ = p.debug_op(op, window, cx);
                        })
                    });
                })
                .detach();
            }
            Action::Foreground(hwnd) => self.on_foreground(hwnd, cx),
            Action::PinPopup => {
                if self.popups.is_empty() {
                    return Err(ApiError::invalid_state("没有打开的取词框"));
                }
                self.pin_last_popup(cx);
            }
            Action::EnableAllOnline => self.enable_all_online(window, cx),
            Action::AddDicts(_) => return Err(ApiError::bad_request("add_dicts 另行处理")),
            Action::RemoveDict(slot) => self.remove_dict(slot, window, cx).map_err(manage_error)?,
            Action::AskRemoveDict(slot) => self.ask_remove_dict(slot, cx),
            Action::OpenAddDialog => self.add_dicts(window, cx),
            Action::SetDictEnabled { slot, enabled } => self.set_dict_enabled(slot, enabled, window, cx).map_err(manage_error)?,
            Action::MoveDict { slot, to } => self.move_dict_to(slot, to, window, cx).map_err(manage_error)?,
            Action::SetDictInvert { slot, on } => self.set_dict_invert(slot, on, cx).map_err(manage_error)?,
            Action::LoadCustomTheme => self.load_custom(cx).map_err(ApiError::invalid_state)?,
            Action::SetDeveloper(on) => self.set_developer_mode(on, cx),
            Action::SetMcp(on) => self.set_mcp_enabled(on, cx),
            Action::McpRegenerateToken => {
                if self.mcp_server.is_none() {
                    return Err(ApiError::invalid_state("MCP 服务没有在运行"));
                }
                self.regenerate_mcp_token(cx)
            }
            Action::SetBrowser(on) => self.set_browser_enabled(on, cx),
            Action::BrowserRegenerateToken => {
                if self.browser.server.is_none() {
                    return Err(ApiError::invalid_state("浏览器扩展接口没有在运行"));
                }
                self.regenerate_browser_token(cx)
            }
            Action::ResetDictStyle(slot) => {
                let i = self
                    .slots
                    .iter()
                    .position(|s| s.id == slot)
                    .ok_or_else(|| ApiError::bad_request(format!("没有编号为 {slot} 的词典")))?;
                self.reset_style_at(i, cx).map_err(ApiError::invalid_state)?
            }
            Action::SpeechAccent(accent) => self.set_speech_accent(&accent, cx),
            Action::TtsSet { provider, fields, op } => {
                self.debug_tts_set(&provider, fields, &op, window, cx).map_err(ApiError::bad_request)?
            }
            Action::SpeechSample => self.speech_sample(cx),
            Action::AutostartSet(on) => {
                self.set_autostart(on, cx);
            }
            Action::SetCapture { enabled, interval_ms } => {
                if let Some(ms) = interval_ms {
                    self.set_capture_interval(ms, cx);
                }
                if let Some(on) = enabled {
                    self.set_capture_enabled(on, cx);
                }
            }
            Action::FakeTranslatorKeys => self.fake_translator_keys(window, cx),
            Action::TranslatorSet { id, fields, enabled } => {
                self.set_engine_fields(&id, fields, enabled, window, cx).map_err(engine_error)?
            }
            Action::TranslatorMove { id, to } => self.move_engine_to(&id, to, cx).map_err(engine_error)?,
            Action::TranslatorTest { id, fields } => self.test_engine_by_id(&id, fields, cx).map_err(engine_error)?,
            Action::TranslatorOpenKeyPage(id) => self.open_key_page(&id, cx).map_err(engine_error)?,
            Action::AddDictFolder(path) => {
                if !self.add_dict_folder(std::path::PathBuf::from(path), window, cx) {
                    return Err(ApiError::invalid_state("正在查找另一个文件夹"));
                }
            }
            Action::SetSidebar(view) => self.set_side_view(view, cx),
            Action::HistoryClear(step) => self.history_clear(&step, cx).map_err(ApiError::invalid_state)?,
            Action::VocabStar(on) => {
                let word = self.star.clone().ok_or_else(|| ApiError::invalid_state("没有可收藏的词"))?;
                self.vocab_set(&word, on, cx).map_err(vocab_error)?;
            }
            Action::VocabCreate(_) => return Err(ApiError::bad_request("vocab_create 另行处理")),
            Action::Sync { .. } => return Err(ApiError::bad_request("sync_* 另行处理")),
            Action::VocabRename { id, name } => self.vocab_rename(id, &name, cx).map_err(vocab_error)?,
            Action::VocabDelete { id, step } => self.vocab_delete(id, &step, cx).map_err(vocab_error)?,
            Action::VocabSetCurrent(id) => self.vocab_set_current(id, cx).map_err(vocab_error)?,
            Action::ShortcutSet { action, slot, keys, replace } => {
                use crate::shortcuts::SetError;
                match self.set_shortcut(action, slot, keys, replace, cx) {
                    Ok(()) => {}
                    Err(SetError::Invalid(m)) => return Err(ApiError::bad_request(m)),
                    Err(e @ SetError::Conflict { act, .. }) => {
                        let mut err = ApiError::new(409, "conflict", e.message());
                        err.extra = Some(Box::new(("conflict", json!(act.info().id))));
                        return Err(err);
                    }
                }
            }
            Action::ShortcutReset(act) => self.reset_shortcut(act, cx),
            Action::SetSelect { double, drag, sensitivity, copy_fallback, excluded } => {
                self.set_select(double, drag, sensitivity, copy_fallback, excluded, cx)
            }
            Action::SelectionTrigger { kind, at, fake } => self.begin_gesture(kind, at, 0, Some(fake), cx),
            Action::SelectIcon(op) => {
                use ::platform::select_icon::IconEvent;
                if self.select.icon_shown.is_none() {
                    return Err(ApiError::invalid_state("没有小图标"));
                }
                match op.as_str() {
                    "click" => self.on_icon_event(IconEvent::Click, cx),
                    "hover" => self.on_icon_event(IconEvent::Hover, cx),
                    "leave" => self.on_icon_event(IconEvent::Leave, cx),
                    _ => self.hide_icon(),
                }
            }
            Action::SelectInput(input) => self.select_input(input, cx),
            Action::UiaProbe(at) => {
                let u = ::platform::uia::Uia::start().map_err(ApiError::invalid_state)?;
                let detail = ::platform::uia::describe(at);
                let r = u.selection(at, std::time::Duration::from_secs(3));
                crate::select_flow::set_probe(json!({"result": format!("{r:?}"), "detail": detail}));
            }
            Action::ScrollSettings(bottom) => {
                if !matches!(self.view, crate::window::View::Settings(_)) {
                    self.set_view(crate::window::View::Settings(crate::settings_page::SettingsTab::Capture), window, cx);
                }
                if bottom {
                    self.settings_scroll.scroll_to_bottom();
                } else {
                    self.settings_scroll.set_offset(point(px(0.), px(0.)));
                }
                cx.notify();
            }
            Action::VocabPage(op) => {
                use crate::vocab_page::PageOp;
                let r = match op {
                    PageOp::Lookup(i) => self.vocab_page_lookup(i, window, cx),
                    PageOp::Remove(i) => self.vocab_page_remove(i, cx),
                    op => self.vocab_page_op(op, cx),
                };
                r.map_err(ApiError::bad_request)?;
                self.sync_page_input(window, cx);
            }
            Action::ShortcutResetAll(step) => match step.as_str() {
                "ask" => {
                    self.shortcut_ui.confirming_all = true;
                    cx.notify();
                }
                "confirm" => {
                    if !self.shortcut_ui.confirming_all {
                        return Err(ApiError::invalid_state("没有在确认全部恢复默认"));
                    }
                    self.reset_all_shortcuts(cx);
                }
                _ => {
                    self.shortcut_ui.confirming_all = false;
                    cx.notify();
                }
            },
            Action::VocabRemove { word, id } => {
                self.vocab_remove(&word, id, cx).map_err(vocab_error)?;
            }
            Action::VocabExport { id, path } => {
                // 调试接口不提供"往任意路径写文件"的能力(W-30)
                let root = settings::dirs().root().ok_or_else(|| ApiError::invalid_state("只有测试模式下可以通过调试接口导出"))?;
                let path = std::path::PathBuf::from(path);
                if !path.is_absolute() || !path.starts_with(root) || path.components().any(|c| c == std::path::Component::ParentDir) {
                    return Err(ApiError::invalid_state("path 必须在测试数据目录之下"));
                }
                self.vocab_export_result = None;
                self.vocab_export_to(id, path, cx).map_err(vocab_error)?;
            }
            Action::AiSet { provider, fields, op } => {
                self.debug_ai_set(&provider, fields, &op, window, cx).map_err(ApiError::bad_request)?
            }
            Action::AiStyle(style) => self.set_ai_style(style, cx),
            Action::AiAltCc(on) => self.set_ai_alt_cc(on, cx),
            Action::AiTrigger { text, at, own } => self.debug_ai_trigger(text, at, own, cx),
            Action::Type(_)
            | Action::Key(_)
            | Action::Submit
            | Action::PopupKey { .. }
            | Action::TabStrip { .. }
            | Action::AiPopupKey { .. }
            | Action::AiPopupOp { .. } => {
                return Err(ApiError::bad_request("按键和鼠标操作不能在主窗口的更新里执行"));
            }
        }
        Ok(())
    }

    /// `wait` 的条件现在是否成立
    fn wait_satisfied(&self, until: &Until, quiet: Duration, cx: &App) -> bool {
        match until {
            Until::PopupReady(id) => {
                self.popups.iter().chain(self.spare.iter()).find(|p| p.id == *id).is_some_and(|p| p.view.read(cx).page_ready())
            }
            Until::Idle => self.debug_busy().1 && crate::webview::ms_since_last_request() >= quiet.as_millis() as u64,
            Until::DictsReady => self.dicts_loading() == 0,
            Until::OnlineIdle => self.online_idle(cx),
            Until::SyncIdle => self.sync_idle(),
            Until::SyncRound(n) => self.sync_round_done(*n),
            Until::PageReady(None) => self.page_ready(),
            // 更晚的页面已经加载完,说明这一页也已过去
            Until::PageReady(Some(q)) => self.max_ready >= *q,
            // 要在页面里执行,由 wait 自己处理
            Until::Js(_) => false,
        }
    }

    /// 要截图的窗口句柄;窗口最小化或取词框没有显示时截不到
    fn screenshot_hwnd(&self, target: Target, cx: &App) -> Result<isize, ApiError> {
        match target {
            Target::Main if !screen::is_visible(self.own_hwnd) => Err(ApiError::invalid_state("主窗口已隐藏,截不到图")),
            Target::Main if screen::is_minimized(self.own_hwnd) => Err(ApiError::invalid_state("主窗口已最小化,截不到图")),
            Target::Main => Ok(self.own_hwnd),
            Target::Ai(id) => {
                let p = self
                    .ai
                    .popups
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的 AI 弹框")))?;
                let hwnd = p.view.read(cx).hwnd;
                if screen::is_visible(hwnd) { Ok(hwnd) } else { Err(ApiError::invalid_state(format!("AI 弹框 {id} 没有显示"))) }
            }
            Target::Popup(id) if self.spare.as_ref().is_some_and(|s| s.id == id) => {
                Err(ApiError::invalid_state(format!("取词框 {id} 是备用框,没有显示")))
            }
            Target::Popup(id) => {
                let p = self
                    .popups
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的取词框")))?;
                let v = p.view.read(cx);
                if v.shown { Ok(v.hwnd) } else { Err(ApiError::invalid_state(format!("取词框 {id} 没有显示"))) }
            }
        }
    }

    /// 某个窗口的 WebView
    fn webview_for(&self, target: Target, cx: &App) -> Result<Entity<gpui_webview::WebView>, ApiError> {
        match target {
            Target::Main => Ok(self.webview.clone()),
            Target::Ai(_) => Err(ApiError::bad_request("AI 弹框没有页面")),
            Target::Popup(id) => self
                .popups
                .iter()
                .chain(self.spare.iter())
                .find(|p| p.id == id)
                .map(|p| p.view.read(cx).webview.clone())
                .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的取词框"))),
        }
    }

    fn set_debug_api(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.debug_api = on;
        if !on {
            // 关掉时 HTTP 服务立即停;远程调试端口是 WebView2 的启动参数,要到重启才关
            self.debug = None;
        }
        self.save_settings(cx);
        cx.notify();
    }

    /// 开发者页里"调试接口"的状态文字,以及是否是出错
    fn debug_status(&self) -> (String, bool) {
        let started = super::startup().api;
        let wanted = self.settings.developer_mode && self.settings.debug_api;
        if let Some(e) = &self.debug_error {
            return (format!("启动失败:{e}"), true);
        }
        let text = match (started, self.debug.as_ref(), wanted) {
            (_, Some(s), true) => format!("正在运行:{}", s.url()),
            (_, Some(_), false) => "重启后关闭".to_string(),
            (true, None, false) => "已停止;远程调试端口重启后关闭".to_string(),
            (false, None, true) => "重启后生效".to_string(),
            _ => "未启用".to_string(),
        };
        (text, false)
    }

    /// "设置 · 开发者"页:测试模式的说明(放在页首)
    pub(crate) fn render_test_mode_note(&self) -> Option<impl IntoElement> {
        let root = settings::dirs().root()?.display().to_string();
        Some(
            div()
                .py_2()
                .text_sm()
                .text_color(hsla(render::theme::Rgb(0xD83A2E)))
                .child(format!("测试模式:数据保存在 {root}")),
        )
    }

    /// "设置 · 开发者"页:调试接口那几行(放在 MCP 那几行下面)
    pub(crate) fn render_debug_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let row = || h_flex().py_3().gap_4().items_center();
        let (status, failed) = self.debug_status();
        let note_color = if failed { hsla(render::theme::Rgb(0xD83A2E)) } else { look.paper_muted };
        let note = |text: String, color: Hsla| {
            div().text_xs().text_color(color).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text)
        };
        let running = self.debug.as_ref().map(|s| (s.url(), s.token.clone()));
        let devtools = super::startup().devtools_port;

        v_flex()
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("调试接口"))
                            .child(note(
                                "供自动化检查用。只监听本机(127.0.0.1),需要令牌;同时打开词条区的远程调试端口,\
                                 本机任何程序都能连上。重启后生效"
                                    .into(),
                                look.paper_muted,
                            ))
                            .child(note(status, note_color)),
                    )
                    .child(
                        Switch::new("debug-api")
                            .checked(self.settings.debug_api)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_debug_api(*on, cx))),
                    ),
            )
            .when_some(running, |el, (url, token)| {
                let shown = format!("{url} · 令牌 {token}");
                el.child(crate::theme_ui::rule(look)).child(
                    row()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("调试接口地址"))
                                .child(note(shown, look.paper_muted)),
                        )
                        .child(Button::new("copy-debug-url").small().label("复制地址").on_click(cx.listener(
                            move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone())),
                        )))
                        .child(Button::new("copy-debug-token").small().ghost().label("复制令牌").on_click(
                            cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(token.clone()))),
                        )),
                )
            })
            .when_some(devtools, |el, port| {
                el.child(crate::theme_ui::rule(look)).child(
                    row().child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("远程调试端口"))
                            .child(note(format!("127.0.0.1:{port} · 可在 Edge 的 edge://inspect 里连接"), look.paper_muted)),
                    ),
                )
            })
    }
}

/// `type`、`key`、`submit`:在主窗口的更新之外,用 gpui 的程序内按键派发(不经过系统,不算操控桌面)。
/// `tab_strip`:在主窗口或某个取词框里做(词典标签栏滚动.md)
async fn dispatch_strip(
    this: &WeakEntity<MainWindow>,
    target: Target,
    op: super::server::StripOp,
    cx: &mut AsyncWindowContext,
) -> CallResult {
    let r = match target {
        Target::Main => {
            let main = this.upgrade().ok_or_else(ApiError::window_closed)?;
            cx.update(|window, cx| crate::tab_strip::debug_op(&main, op, window, cx)).map_err(closed)?
        }
        Target::Ai(_) => return Err(ApiError::bad_request("AI 弹框没有标签栏")),
        Target::Popup(id) => {
            let (window, view) = this
                .update(cx, |this, _| this.popups.iter().find(|p| p.id == id).map(|p| (p.window, p.view.clone())))
                .map_err(closed)?
                .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的取词框")))?;
            cx.update_window(window, |_, window, cx| crate::tab_strip::debug_op(&view, op, window, cx))
                .map_err(|_| ApiError::not_found(format!("取词框 {id} 已关闭")))?
        }
    };
    r.map_err(ApiError::invalid_state)?;
    Ok(Out::Json(200, json!({"ok": true, "query": null})))
}

/// AI 弹框里的按键和按钮
async fn dispatch_ai(this: &WeakEntity<MainWindow>, action: Action, cx: &mut AsyncWindowContext) -> CallResult {
    let id = match &action {
        Action::AiPopupKey { id, .. } | Action::AiPopupOp { id, .. } => *id,
        _ => return Err(ApiError::bad_request("不是 AI 弹框的操作")),
    };
    let (window, view) = this
        .update(cx, |this, _| this.ai.popups.iter().find(|p| p.id == id).map(|p| (p.window, p.view.clone())))
        .map_err(closed)?
        .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的 AI 弹框")))?;
    let gone = || ApiError::not_found(format!("AI 弹框 {id} 已关闭"));
    match action {
        Action::AiPopupKey { keys, .. } => {
            let keys = keys.iter().map(|n| parse_key(n)).collect::<Result<Vec<_>, _>>()?;
            cx.update_window(window, |_, window, cx| {
                for k in keys {
                    window.dispatch_keystroke(k, cx);
                }
            })
            .map_err(|_| gone())?;
        }
        Action::AiPopupOp { op, .. } => {
            cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.debug_op(op, window, cx))).map_err(|_| gone())?;
        }
        _ => {}
    }
    Ok(Out::Json(200, json!({"ok": true, "query": null})))
}

async fn dispatch_keys(this: &WeakEntity<MainWindow>, action: Action, cx: &mut AsyncWindowContext) -> CallResult {
    // 在取词框里按键:派发到取词框自己的窗口
    if let Action::PopupKey { id, keys } = &action {
        let keys = keys.iter().map(|n| parse_key(n)).collect::<Result<Vec<_>, _>>()?;
        let window = this
            .update(cx, |this, _| this.popups.iter().find(|p| p.id == *id).map(|p| p.window))
            .map_err(closed)?
            .ok_or_else(|| ApiError::not_found(format!("没有编号为 {id} 的取词框")))?;
        cx.update_window(window, |_, window, cx| {
            for k in keys {
                window.dispatch_keystroke(k, cx);
            }
        })
        .map_err(|_| ApiError::not_found(format!("取词框 {id} 已关闭")))?;
        return Ok(Out::Json(200, json!({"ok": true, "query": null})));
    }
    let (keys, focus) = match &action {
        Action::Type(text) => (text.chars().map(char_keystroke).collect::<Result<Vec<_>, _>>()?, true),
        Action::Key(names) => (names.iter().map(|n| parse_key(n)).collect::<Result<Vec<_>, _>>()?, false),
        _ => (vec![parse_key("enter")?], false),
    };
    let before = this
        .update_main(cx, |this, window, cx| {
            if focus {
                // 翻译页上打字进翻译框(第 12 阶段),否则进搜索框
                if this.view == crate::window::View::Translate {
                    let input = this.translate.input.clone();
                    input.update(cx, |s, cx| s.focus(window, cx));
                } else if this.view == crate::window::View::Analyze {
                    let input = this.analyze.input.clone();
                    input.update(cx, |s, cx| s.focus(window, cx));
                } else {
                    this.focus_search(window, cx);
                }
            }
            this.last_started
        })
        .map_err(closed)?;
    cx.update(|window, cx| {
        for k in keys {
            window.dispatch_keystroke(k, cx);
        }
    })
    .map_err(closed)?;
    let after = this.update(cx, |this, _| this.last_started).map_err(closed)?;
    Ok(action_reply(before, after))
}

/// 在某个窗口的页面里执行脚本(`wry` 的 `evaluate_script_with_callback`,即 WebView2 的 `ExecuteScript`)。
/// 回调由 WebView2 在界面线程上调用;这里每隔几毫秒看一次结果,到 `timeout` 还没有就报超时。
async fn eval(
    this: &WeakEntity<MainWindow>,
    script: &str,
    target: Target,
    timeout: Duration,
    cx: &mut AsyncWindowContext,
) -> CallResult {
    let (tx, rx) = async_channel::bounded::<String>(1);
    let wrapped = wrap_script(script);
    this.update_main(cx, |this, _, cx| {
        let webview = this.webview_for(target, cx)?;
        webview
            .read(cx)
            .raw()
            .evaluate_script_with_callback(&wrapped, move |raw| {
                let _ = tx.try_send(raw);
            })
            .map_err(|e| ApiError::invalid_state(format!("执行脚本失败: {e}")))
    })
    .map_err(closed)??;
    let start = Instant::now();
    loop {
        if let Ok(raw) = rx.try_recv() {
            return Ok(Out::Json(200, unwrap_result(&raw)));
        }
        if start.elapsed() >= timeout {
            return Err(ApiError::timeout(format!("脚本 {} 毫秒内没有返回(脚本必须是同步的)", timeout.as_millis())));
        }
        cx.background_executor().timer(EVAL_POLL).await;
    }
}

/// 截图:在界面线程取窗口句柄,截图和编码放到后台线程。
async fn screenshot(this: &WeakEntity<MainWindow>, target: Target, cx: &mut AsyncWindowContext) -> CallResult {
    let hwnd = this.update_main(cx, |this, _, cx| this.screenshot_hwnd(target, cx)).map_err(closed)??;
    let png = cx
        .background_spawn(async move { crate::snapshot::capture_png(hwnd) })
        .await
        .map_err(ApiError::invalid_state)?;
    Ok(Out::Png { bytes: png.bytes, width: png.width, height: png.height })
}

/// `wait`:每 20 毫秒在界面线程上检查一次条件,不阻塞界面。
async fn wait(this: &WeakEntity<MainWindow>, w: Wait, cx: &mut AsyncWindowContext) -> CallResult {
    let start = Instant::now();
    loop {
        let js_ok = match &w.until {
            Until::Js(script) => {
                let left = w.timeout.saturating_sub(start.elapsed()).min(JS_EVAL_TIMEOUT);
                match eval(this, script, Target::Main, left, cx).await {
                    Ok(Out::Json(_, v)) => js_truthy(&v),
                    Err(e) if e.code == "window_closed" => return Err(e),
                    Err(_) | Ok(Out::Png { .. }) => false,
                }
            }
            _ => false,
        };
        let state: Option<Value> = this
            .update_main(cx, |this, window, cx| {
                (js_ok || this.wait_satisfied(&w.until, w.quiet, cx)).then(|| {
                    this.rd_refresh_rows();
                    let mut v = this.debug_state(WAIT_STATE_CANDIDATES, window, cx);
                    v["search_history"] = this.history_debug(WAIT_STATE_CANDIDATES);
                    v["vocab"] = this.vocab_debug(WAIT_STATE_CANDIDATES);
                    v
                })
            })
            .map_err(closed)?;
        let waited = start.elapsed();
        if let Some(state) = state {
            return Ok(Out::Json(200, json!({"ok": true, "waited_ms": waited.as_millis() as u64, "state": state})));
        }
        if waited >= w.timeout {
            let busy = this.update(cx, |this, _| this.debug_busy().0).map_err(closed)?;
            return Err(ApiError::timeout(format!("等了 {} 毫秒,条件还没满足", waited.as_millis())).with("busy", busy));
        }
        let pause = if matches!(w.until, Until::Js(_)) { JS_POLL } else { POLL };
        cx.background_executor().timer(pause).await;
    }
}
