//! `GET /debug/state` 的内容(架构文档 7.5.3"状态"表)。
//!
//! 只读界面上的数据,不改任何东西。后退 / 前进的可用状态用的是标题栏按钮的同一对函数。

use ::platform::screen;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::manager::{SlotState, dict_keys};
use crate::window::{MainWindow, View};

impl MainWindow {
    /// 正在打开的(启用的)词典数
    pub(crate) fn dicts_loading(&self) -> usize {
        self.slots.iter().filter(|s| s.enabled && matches!(s.state, SlotState::Loading(_))).count()
    }

    /// 最近一次加载的页面是否已发来 `ready`
    pub(crate) fn page_ready(&self) -> bool {
        self.ready_page == Some(self.shown_page)
    }

    /// 在线词典都查完了(主窗口和所有取词框)。调试接口的 `wait` 和 MCP 的预览共用。
    pub(crate) fn online_idle(&self, cx: &App) -> bool {
        self.store.online().is_none_or(|o| o.inflight() == 0)
            && !self.tabs.iter().any(|t| t.loading)
            && !self.popups.iter().any(|p| p.view.read(cx).online_loading())
    }

    /// 各项后台工作是否还在进行,以及它们是否全部空闲(不含"安静一段时间"的要求)
    pub(crate) fn debug_busy(&self) -> (Value, bool) {
        let dicts_loading = self.dicts_loading();
        // 在途的在线请求和翻译(含取词框),加上主窗口里还没发出请求的"加载中"标签(浏览时推迟)
        let inflight_online = self.store.online().map_or(0, |o| o.inflight());
        let online_pending = inflight_online + self.tabs.iter().filter(|t| t.loading).count();
        let online_pending_main = self.tabs.iter().any(|t| t.loading);
        let inflight = crate::webview::protocol_inflight();
        let (words, words_idle) = self.words_busy();
        let idle = dicts_loading == 0
            && words_idle
            && self.suggest_pending.is_none()
            && self.query_pending.is_none()
            && self.page_ready()
            && !online_pending_main
            && inflight == 0;
        let busy = json!({
            "dicts_loading": dicts_loading,
            "suggest_pending": self.suggest_pending.is_some(),
            "query_pending": self.query_pending.is_some(),
            "page_loading": !self.page_ready(),
            "online_pending": online_pending,
            "protocol_inflight": inflight,
            "folder_scan": words["folder_scan"],
            "history_loading": words["history_loading"],
            "vocab_loading": words["vocab_loading"],
            "wordlog_writing": words["wordlog_writing"],
        });
        (busy, idle)
    }

    /// 调试状态的 `tray`(托盘与图标验收 T5)。
    fn tray_state(&self) -> Value {
        let hint = json!({"count": self.hint.count, "displayed": self.hint.displayed});
        match &self.tray {
            Some(t) => json!({
                "present": t.present(),
                "hwnd": t.hwnd(),
                "uid": ::platform::tray::ICON_UID,
                "tooltip": t.tooltip(),
                "icon": t.icon_kind(),
                "added": t.added_count(),
                "menu": t.menu().iter().map(|i| json!({
                    "id": i.id, "label": i.label, "checked": i.checked, "default": i.default,
                })).collect::<Vec<_>>(),
                "hint": hint,
                "error": null,
            }),
            None => json!({"present": false, "hint": hint, "error": self.tray_error}),
        }
    }

    /// 调试状态的 `settings`(第 5 阶段 D6)。单独成函数:整个状态写在一个 `json!` 里时编译器的栈不够用。
    fn settings_state(&self) -> Value {
        let i = &self.settings_info;
        json!({
            "path": settings::dirs().settings_path(),
            "persist": self.persist,
            "load_error": i.load_error,
            "notice": i.notice,
            "saves": i.saves,
            "last_save_error": i.last_save_error,
        })
    }

    /// `timings` 加上第 9 阶段的几项
    fn timings_with_words(&self) -> Value {
        let mut t = super::recorder::snapshot();
        if let (Value::Object(m), Value::Object(w)) = (&mut t, self.words_timings()) {
            m.extend(w);
        }
        t
    }

    pub(crate) fn debug_state(&self, candidates: usize, window: &Window, cx: &App) -> Value {
        let dirs = settings::dirs();
        let startup = super::startup();
        let b = window.bounds();
        let outer = screen::window_rect(self.own_hwnd).map(|r| {
            json!({"x": r.left, "y": r.top, "width": r.right - r.left, "height": r.bottom - r.top})
        });
        let view = match self.view {
            View::Lookup => "lookup".to_string(),
            View::Translate => "translate".to_string(),
            View::Analyze => "analyze".to_string(),
            View::Reading => "reading".to_string(),
            View::Settings(tab) => format!("settings/{}", tab.slug()),
            View::Favorites => "favorites".to_string(),
            View::Vocab => "vocab".to_string(),
        };

        let list = self.nav.candidates();
        let keys = dict_keys(&self.slots);
        let style_ids = self.online_ids();
        let dicts: Vec<Value> = self
            .slots
            .iter()
            .zip(keys)
            .map(|(s, key)| {
                let (state, progress, entries, has_mdd) = match &s.state {
                    SlotState::Loading(p) => ("loading", *p, None, false),
                    SlotState::Ready(d) => ("ready", None, Some(d.entry_count()), d.mdd_paths().next().is_some()),
                    SlotState::Failed(_) => ("failed", None, None, false),
                    SlotState::Online { .. } => ("ready", None, None, false),
                };
                let f = s.failure();
                json!({
                    "slot": s.id,
                    "key": key,
                    "style_id": s.style_id(&style_ids),
                    "has_style": self.user_styles.contains_key(&s.style_id(&style_ids)),
                    "name": s.name(),
                    "path": if s.is_online() { Value::Null } else { json!(s.path) },
                    "kind": if s.is_online() { "online" } else { "local" },
                    "enabled": s.enabled,
                    "can_enable": s.is_usable(),
                    "invert_dark": s.invert_dark,
                    "state": state,
                    "description": s.description(),
                    "progress": progress,
                    "progress_updates": s.progress_updates,
                    "started_ms": s.started_ms,
                    "ready_ms": s.ready_ms,
                    "error": f.map(|f| f.text.clone()),
                    "error_kind": f.map(|f| f.kind),
                    "error_detail": f.map(|f| f.detail.clone()),
                    "entries": entries,
                    "has_mdd": has_mdd,
                })
            })
            .collect();

        let popups: Vec<Value> = self
            .popups
            .iter()
            .map(|p| {
                let v = p.view.read(cx);
                let mut s = v.debug_state();
                s["star"] = crate::sidebar::star_json(&self.vocab, v.star.as_deref());
                // 取词框实际显示的星标(主窗口推过去的,见 Popup::render_star);还没收到时为 null
                s["star"]["shown"] = v.star_info.as_ref().map_or(Value::Null, |i| json!({"on": i.on, "enabled": i.usable, "book": i.book}));
                s
            })
            .collect();
        let spare = self.spare.as_ref().map(|p| {
            let v = p.view.read(cx);
            json!({"id": p.id, "hwnd": v.hwnd, "ready": v.page_ready()})
        });
        let capture = self.capture_state();
        let options = json!({
            "open_external": super::log::open_external(),
            "activate_popups": super::log::activate_popups(),
        });

        let history = &self.nav.history;
        let (busy, idle) = self.debug_busy();

        let theme = json!({
            "number": self.look.theme.number,
            "name": self.look.theme.display_name(),
            "custom": self.look.theme.number == 0,
            "dark": self.look.theme.is_dark(),
            "base": self.look.theme.base,
            "style": self.look.theme.shape.id,
            "file": crate::styling::custom_theme_exists(),
            "ui_font": self.look.font.to_string(),
        });
        let mut style_files: Vec<Value> =
            self.user_styles.iter().map(|(id, css)| json!({"id": id, "bytes": css.len()})).collect();
        style_files.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let rejected: Vec<Value> =
            self.rejected_styles.iter().map(|(id, reason)| json!({"id": id, "reason": reason})).collect();
        let styles = json!({"files": style_files, "rejected": rejected});
        let stats = self.mcp_stats.json();
        let mcp = json!({
            "running": self.mcp_server.is_some(),
            "url": self.mcp_server.as_ref().map(|s| s.url()),
            "port": self.mcp_server.as_ref().map(|s| s.port()),
            "token": self.mcp_token.as_ref().filter(|_| self.mcp_server.is_some()),
            "error": self.mcp_error,
            "calls": stats["calls"],
            "last": stats["last"],
            "recent": stats["recent"],
        });

        let mut v = json!({
            "api": super::API_VERSION,
            "pid": std::process::id(),
            "test_mode": dirs.is_test(),
            "data_dirs": {
                "config": dirs.config,
                "cache": dirs.cache,
                "index": dirs.index(),
                "webview": crate::webview::env().data_dir,
            },
            "devtools": {"port": startup.devtools_port},
            "window": {
                "hwnd": self.own_hwnd,
                "outer": outer,
                "content": {
                    "x": f32::from(b.origin.x),
                    "y": f32::from(b.origin.y),
                    "width": f32::from(b.size.width),
                    "height": f32::from(b.size.height),
                },
                "scale": window.scale_factor(),
                "client": screen::client_rect_on_screen(self.own_hwnd).map(|r| json!({"x": r.left, "y": r.top})),
                "star_bounds": self.star_bounds.get().map(|b| json!({
                    "x": f32::from(b.origin.x), "y": f32::from(b.origin.y),
                    "width": f32::from(b.size.width), "height": f32::from(b.size.height),
                })),
                "grip_bounds": self.grip_bounds.get().map(|b| json!({
                    "x": f32::from(b.origin.x), "y": f32::from(b.origin.y),
                    "width": f32::from(b.size.width), "height": f32::from(b.size.height),
                })),
                "hand_cursor": ::platform::cursor::current().map(|h| format!("{h:?}")),
                "visible": screen::is_visible(self.own_hwnd),
                "minimized": screen::is_minimized(self.own_hwnd),
                "maximized": window.is_maximized(),
                "active": window.is_window_active(),
            },
            "view": view,
            "status": self.status.to_string(),
            "search": {"text": self.input.read(cx).value().to_string()},
            "candidates": {
                "count": list.len(),
                "selected": self.nav.selected(),
                "items": &list[..list.len().min(candidates)],
            },
            "current": {
                "word": self.nav.current(),
                "query": self.current,
                "page_url": crate::webview::page_url(self.current),
                "page_ready": self.page_ready(),
                "tabs": self.tabs.iter().map(|t| json!({"key": t.key, "title": t.title, "loading": t.loading})).collect::<Vec<_>>(),
                "active_tab": self.active_tab,
                "tab_strip": self.strip.debug_state(&self.tabs),
            },
            "history": {
                "items": history.items(),
                "index": history.index(),
                "can_back": self.nav.can_go(-1),
                "can_forward": self.nav.can_go(1),
            },
            "dicts": dicts,
            "theme": theme,
            "fonts": {"bundled": crate::theme_ui::bundled_fonts()},
            "styles": styles,
            "settings": self.settings_state(),
            "block_cache": {
                "limit_bytes": self.block_cache.limit_bytes(),
                "used_bytes": self.block_cache.used_bytes(),
            },
            "capture": capture,
            "ai": self.ai_state(cx),
            "busy": busy,
            "idle": idle,
            "popups": popups,
            "spare": spare,
            "tray": self.tray_state(),
            "autostart": self.autostart_state(),
            "instance": {
                "key": crate::tray::instance_key(),
                "activations": self.instance.activations,
                "last_args": self.instance.last_args,
            },
            "online": super::host::online_state(&self.store),
            "translators": self.translators_state(),
            "clipboard": super::log::clipboard_state(),
            "external_links": super::log::external_links(),
            "external_link_windows": super::log::external_link_records(),
            "options": options,
            "timings": self.timings_with_words(),
            "sidebar": self.sidebar_debug(),
            "folder_scan": self.folder_debug(),
            "memory": ::platform::process::memory().map(|m| json!({"working_set": m.working_set, "private_bytes": m.private_bytes})),
            "mcp": mcp,
        });
        // 第 10 阶段新增的几项:单独放进去(都写在上面一个 `json!` 里,编译器展开宏时会栈溢出)
        v["current"]["lookup_count"] = json!(self.star.as_deref().map(|w| self.counts.get(w)));
        v["current"]["count_text"] = json!(self.count_text());
        v["speech"] = self.speech_state();
        v["words_db"] = self.words_db_debug();
        v["sync"] = self.sync_debug();
        v["select"] = self.select_state();
        v["browser"] = self.browser_state();
        v["vocab_page"] = self.vocab_page_state();
        v["favorites"] = self.favorites_state();
        v["shortcuts"] = self.shortcuts_state();
        v["shortcuts_confirming"] = json!(self.shortcut_ui.confirming_all);
        v["shortcut_page"] = self.shortcut_page_state();
        // 第 12 阶段(要点 5)
        let mode = |v: View| match v {
            View::Translate => "translate",
            View::Analyze => "analyze",
            View::Reading => "reading",
            View::Favorites => "favorites",
            View::Vocab => "vocab",
            View::Lookup | View::Settings(_) => "lookup",
        };
        v["main_mode"] = json!(mode(self.main_mode));
        let on_lookup = self.view == View::Lookup;
        // 第二轮:切换在模式栏里,标题栏没有了 mode
        v["rail"] = json!({
            "visible": self.view.on_rail(),
            "active": self.view.rail_item().map(mode),
            "items": [
                {"item": "lookup", "bounds": crate::translate_page::bounds_json(&self.translate.layout.rail[0])},
                {"item": "translate", "bounds": crate::translate_page::bounds_json(&self.translate.layout.rail[1])},
                {"item": "analyze", "bounds": crate::translate_page::bounds_json(&self.translate.layout.rail[2])},
                {"item": "reading", "bounds": crate::translate_page::bounds_json(&self.translate.layout.rail[3])},
                {"item": "favorites", "bounds": crate::translate_page::bounds_json(&self.translate.layout.rail[4])},
            ],
        });
        v["titlebar"] = json!({
            "back_enabled": on_lookup && self.nav.can_go(-1),
            "forward_enabled": on_lookup && self.nav.can_go(1),
        });
        v["translate"] = self.translate_state(window, cx);
        v["analyze"] = self.analyze_state(cx);
        v["reading"] = self.reading_state(cx);
        v["webview_visible"] = json!(self.view == View::Lookup);
        v
    }
}
