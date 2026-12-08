//! 翻译引擎的管理和"设置 · 翻译引擎"页。
//!
//! 引擎的启用状态和顺序存在 `settings.toml`;密钥存在系统的凭据管理器里
//! (`QingYuDict/translator/<引擎>/<项>`),不写进配置文件。测试模式下凭据管理器换成
//! 内存表(`secrets::use_memory_store`),密钥只在内存里(第 7 阶段 D9)。
//! 已启用且必填项都填了的引擎,按顺序交给 `Store`,取词框翻译时用。

use ::platform::secrets;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::translate::{Credentials, Field, is_configured};
use settings::TranslatorEntry;

use crate::store::ActiveTranslator;
use crate::theme_ui::hsla;
use crate::window::MainWindow;

/// "测试密钥"的状态。
pub(crate) enum TestState {
    Idle,
    Running,
    Passed(String),
    /// 失败的说明(D7 的文字,不含"不能使用:")
    Failed(String),
}

impl TestState {
    /// 调试状态里的 (`state`, `message`)
    pub fn debug(&self) -> (&'static str, Option<String>) {
        match self {
            TestState::Idle => ("idle", None),
            TestState::Running => ("running", None),
            TestState::Passed(m) => ("passed", Some(m.clone())),
            TestState::Failed(m) => ("failed", Some(format!("不能使用:{m}"))),
        }
    }
}

pub(crate) struct EngineSlot {
    /// 预设列表里的第几个
    pub index: usize,
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub key_url: &'static str,
    pub fields: &'static [Field],
    pub enabled: bool,
    /// 已保存的各项
    pub creds: Credentials,
    /// 设置页里各项的输入框,与 `fields` 一一对应
    pub inputs: Vec<Entity<InputState>>,
    pub test: TestState,
}

/// 拖动中的引擎(设置 · 翻译引擎的拖动排序,第 7 阶段 D9)
#[derive(Debug, Clone, Copy)]
struct DraggedEngine {
    id: &'static str,
}

fn secret_name(engine: &str, field: &str) -> String {
    format!("translator/{engine}/{field}")
}

// ---------------- 纯函数(A-19) ----------------

/// (预设序号, 是否启用) 的顺序,以及不认识的条目和它们在配置里的位置
pub(crate) type EngineOrder = (Vec<(usize, bool)>, Vec<(usize, TranslatorEntry)>);

/// 按配置排出引擎的顺序:配置里认识的按配置的顺序和启用状态;配置里没有的预设排在后面、不启用。
/// 配置里不认识的条目连同它在配置里的位置一起返回,保存时原样写回(D11)。
pub(crate) fn engine_order(entries: &[TranslatorEntry], presets: &[&str]) -> EngineOrder {
    let mut order: Vec<(usize, bool)> = Vec::new();
    let mut unknown = Vec::new();
    for (pos, e) in entries.iter().enumerate() {
        match presets.iter().position(|p| *p == e.id) {
            Some(i) if !order.iter().any(|(j, _)| *j == i) => order.push((i, e.enabled)),
            Some(_) => {}
            None => unknown.push((pos, e.clone())),
        }
    }
    for i in 0..presets.len() {
        if !order.iter().any(|(j, _)| *j == i) {
            order.push((i, false));
        }
    }
    (order, unknown)
}

/// 把第 `from` 项移到第 `to` 位。返回是否有变化;越界时报错。
pub(crate) fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) -> Result<bool, String> {
    if from >= v.len() || to >= v.len() {
        return Err(format!("位置应为 0 到 {}", v.len().saturating_sub(1)));
    }
    if from == to {
        return Ok(false);
    }
    let item = v.remove(from);
    v.insert(to, item);
    Ok(true)
}

/// 启用的结果:必填项没填时打不开。
pub(crate) fn effective_enabled(requested: bool, configured: bool) -> bool {
    requested && configured
}

/// 改了密钥之后的启用状态:必填项清空后自动停用。
pub(crate) fn enabled_after_keys(was: bool, configured: bool) -> bool {
    was && configured
}

/// 引擎的操作错误(调试接口据此回 400 / 404 / 409)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EngineError {
    NoSuchEngine(String),
    Bad(String),
}

impl MainWindow {
    /// 启动时:按配置里的顺序列出引擎(配置里没有的预设排在后面,不启用),并从凭据管理器读出密钥。
    pub(crate) fn load_translators(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let presets = self.store.translator_presets();
        let ids: Vec<&str> = presets.iter().map(|p| p.id()).collect();
        let (order, unknown) = engine_order(&self.settings.translators, &ids);
        self.unknown_translators = unknown;

        let mut errors = Vec::new();
        for (index, enabled) in order {
            let p = &presets[index];
            let mut creds = Credentials::new();
            for f in p.fields() {
                match secrets::get(&secret_name(p.id(), f.id)) {
                    Ok(Some(v)) => {
                        creds.insert(f.id.to_string(), v);
                    }
                    Ok(None) => {}
                    Err(e) => errors.push(e),
                }
            }
            let inputs = p
                .fields()
                .iter()
                .map(|f| {
                    let value = creds.get(f.id).cloned().unwrap_or_default();
                    cx.new(|cx| InputState::new(window, cx).masked(f.secret).placeholder(f.label).default_value(value))
                })
                .collect();
            self.engines.push(EngineSlot {
                index,
                id: p.id(),
                name: p.name(),
                note: p.note(),
                key_url: p.key_url(),
                fields: p.fields(),
                enabled,
                creds,
                inputs,
                test: TestState::Idle,
            });
        }
        if let Some(e) = errors.first() {
            self.set_status(e.clone(), cx);
        }
        self.sync_translators();
    }

    pub(crate) fn engine_configured(&self, slot: &EngineSlot) -> bool {
        self.store.translator_presets().get(slot.index).is_some_and(|p| is_configured(p.as_ref(), &slot.creds))
    }

    pub(crate) fn engine_pos(&self, id: &str) -> Result<usize, EngineError> {
        self.engines.iter().position(|e| e.id == id).ok_or_else(|| EngineError::NoSuchEngine(id.to_string()))
    }

    /// 把"已启用且填了密钥"的引擎按顺序交给 `Store`。
    fn sync_translators(&mut self) {
        let active = self
            .engines
            .iter()
            .filter(|e| e.enabled && self.engine_configured(e))
            .map(|e| ActiveTranslator { index: e.index, name: e.name.to_string(), creds: e.creds.clone() })
            .collect();
        self.store.set_translators(active);
        // 翻译页的标签换成新的列表,记下的译文丢掉(第 12 阶段 A-06、D20)
        self.translate.session.engines_changed(self.store.translator_tabs());
        self.translate.lookup = None;
    }

    fn save_translator_settings(&mut self, cx: &mut Context<Self>) {
        let known = self.engines.iter().map(|e| TranslatorEntry { id: e.id.to_string(), enabled: e.enabled }).collect();
        self.settings.translators = crate::manager::merge_unknown(known, &self.unknown_translators);
        self.sync_translators();
        self.save_settings(cx);
        cx.notify();
    }

    fn engine_inputs(&self, pos: usize, cx: &App) -> Credentials {
        let e = &self.engines[pos];
        e.fields
            .iter()
            .zip(&e.inputs)
            .map(|(f, input)| (f.id.to_string(), input.read(cx).value().trim().to_string()))
            .filter(|(_, v)| !v.is_empty())
            .collect()
    }

    /// 把输入框里的内容保存下来("保存密钥")。
    fn save_engine_keys(&mut self, pos: usize, cx: &mut Context<Self>) {
        let creds = self.engine_inputs(pos, cx);
        self.store_engine_keys(pos, creds, true, cx);
    }

    /// 保存一组密钥:写凭据管理器(测试模式下是内存表,与"是否保存设置"无关,D9),
    /// 清空的项删除;必填项清空后自动停用。`write` 为假时只放在内存里(`fake_translator_keys`)。
    fn store_engine_keys(&mut self, pos: usize, creds: Credentials, write: bool, cx: &mut Context<Self>) {
        let e = &mut self.engines[pos];
        let mut error = None;
        if write {
            for f in e.fields {
                let value = creds.get(f.id).map(String::as_str).unwrap_or("");
                if let Err(err) = secrets::set(&secret_name(e.id, f.id), value) {
                    error = Some(err);
                }
            }
        }
        e.creds = creds;
        e.test = TestState::Idle;
        let configured = self.engine_configured(&self.engines[pos]);
        self.engines[pos].enabled = enabled_after_keys(self.engines[pos].enabled, configured);
        if let Some(err) = error {
            self.set_status(err, cx);
        }
        self.save_translator_settings(cx);
    }

    fn set_engine_enabled(&mut self, pos: usize, enabled: bool, cx: &mut Context<Self>) {
        let configured = self.engine_configured(&self.engines[pos]);
        self.engines[pos].enabled = effective_enabled(enabled, configured);
        self.save_translator_settings(cx);
    }

    /// 移到第 `to` 位(拖动后放下;调试接口的 `translator_move`)。
    pub(crate) fn move_engine_to(&mut self, id: &str, to: usize, cx: &mut Context<Self>) -> Result<(), EngineError> {
        let from = self.engine_pos(id)?;
        if move_item(&mut self.engines, from, to).map_err(EngineError::Bad)? {
            self.save_translator_settings(cx);
        }
        Ok(())
    }

    /// 拖动后放在第 `before` 行前面(`before` 等于行数表示放到最后)
    fn drop_engine(&mut self, id: &'static str, before: usize, cx: &mut Context<Self>) {
        if let Ok(from) = self.engine_pos(id) {
            let _ = self.move_engine_to(id, crate::manager::drop_position(from, before), cx);
        }
    }

    /// 调试接口的 `translator_set`(只在测试模式):改指定的几项(空字符串为删除),可选地开关。
    pub(crate) fn set_engine_fields(
        &mut self,
        id: &str,
        fields: Option<Vec<(String, String)>>,
        enabled: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), EngineError> {
        let pos = self.engine_pos(id)?;
        if let Some(fields) = fields {
            let mut creds = self.engines[pos].creds.clone();
            for (k, v) in fields {
                let Some(i) = self.engines[pos].fields.iter().position(|f| f.id == k) else {
                    return Err(EngineError::Bad(format!("{id} 没有 {k} 这一项")));
                };
                let input = self.engines[pos].inputs[i].clone();
                input.update(cx, |s, cx| s.set_value(v.clone(), window, cx));
                if v.trim().is_empty() {
                    creds.remove(&k);
                } else {
                    creds.insert(k, v.trim().to_string());
                }
            }
            self.store_engine_keys(pos, creds, true, cx);
        }
        if let Some(on) = enabled {
            self.set_engine_enabled(pos, on, cx);
        }
        Ok(())
    }

    /// "测试密钥":用 `creds` 翻译一个词,看能不能用。
    pub(crate) fn test_engine(&mut self, pos: usize, creds: Credentials, cx: &mut Context<Self>) {
        let (index, id, name) = (self.engines[pos].index, self.engines[pos].id, self.engines[pos].name);
        let Some(rx) = self.store.translate_with(index, creds, "hello") else {
            self.engines[pos].test = TestState::Failed("网络线程没有启动".into());
            cx.notify();
            return;
        };
        self.engines[pos].test = TestState::Running;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            let _ = this.update(cx, |this, cx| {
                let state = match result {
                    Ok(Ok(text)) => TestState::Passed(format!("可以使用:hello → {text}")),
                    Ok(Err(e)) => TestState::Failed(crate::notices::translation_notice(name, &e, false).0),
                    Err(_) => TestState::Failed("请求被中断".into()),
                };
                // 测试期间顺序可能变了,按标识找回这一项
                if let Some(e) = this.engines.iter_mut().find(|e| e.id == id) {
                    e.test = state;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 调试接口的 `translator_test`:不给 `fields` 时用已保存的密钥。
    pub(crate) fn test_engine_by_id(
        &mut self,
        id: &str,
        fields: Option<Vec<(String, String)>>,
        cx: &mut Context<Self>,
    ) -> Result<(), EngineError> {
        let pos = self.engine_pos(id)?;
        let creds = match fields {
            Some(f) => f.into_iter().filter(|(_, v)| !v.trim().is_empty()).collect(),
            None => self.engines[pos].creds.clone(),
        };
        self.test_engine(pos, creds, cx);
        Ok(())
    }

    /// "申请密钥":与词条里的外部链接走同一个记录和开关(D9)。
    pub(crate) fn open_key_page(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), EngineError> {
        let url = self.engines[self.engine_pos(id)?].key_url;
        if crate::debug::log::external_link(url, "settings") {
            cx.open_url(url);
        }
        Ok(())
    }

    /// 调试接口的 `fake_translator_keys`(联网检查 N-03 用):给每个引擎填一个假密钥(只在内存里,
    /// 不存进凭据管理器)、启用,并各测一次。假密钥应该被各家服务器拒绝。
    pub(crate) fn fake_translator_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for pos in 0..self.engines.len() {
            for input in self.engines[pos].inputs.clone() {
                input.update(cx, |s, cx| s.set_value("qingyu-selftest-invalid-key", window, cx));
            }
            let creds = self.engine_inputs(pos, cx);
            self.store_engine_keys(pos, creds.clone(), false, cx);
            self.set_engine_enabled(pos, true, cx);
            self.test_engine(pos, creds, cx);
        }
    }

    /// 调试状态的 `translators`。**不含密钥的值**。
    pub(crate) fn translators_state(&self) -> serde_json::Value {
        use serde_json::json;
        let list: Vec<serde_json::Value> = self
            .engines
            .iter()
            .enumerate()
            .map(|(pos, e)| {
                let configured = self.engine_configured(e);
                let (state, message) = e.test.debug();
                json!({
                    "id": e.id,
                    "name": e.name,
                    "position": pos,
                    "enabled": e.enabled && configured,
                    "configured": configured,
                    "can_enable": configured,
                    "key_url": e.key_url,
                    "fields": e.fields.iter().map(|f| json!({
                        "id": f.id,
                        "label": f.label,
                        "required": f.required,
                        "secret": f.secret,
                        "filled": e.creds.get(f.id).is_some_and(|v| !v.is_empty()),
                    })).collect::<Vec<_>>(),
                    "test": {"state": state, "message": message},
                })
            })
            .collect();
        json!(list)
    }

    // ---------------- 设置页 ----------------

    pub(crate) fn render_translators_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let count = self.engines.len();
        let accent = look.accent;
        let cards: Vec<AnyElement> = (0..count).map(|pos| self.render_engine_card(pos, cx).into_any_element()).collect();
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "取词框里选中超过 3 个词、或词典都查不到时,交给这里启用的翻译引擎,按这里的顺序排列;拖动左边的手柄调整顺序。\
                 全部走各家的官方接口,需要你自己的密钥;密钥保存在本机的 Windows 凭据管理器里,不写进配置文件。",
            ))
            .children(cards)
            // 列表末尾的放置区:放在这里表示"放到最后"
            .child(
                div()
                    .id("engine-drop-end")
                    .h(px(8.))
                    .drag_over::<DraggedEngine>(move |st, _, _, _| st.border_t(px(2.)).border_color(accent))
                    .on_drop(cx.listener(move |this, d: &DraggedEngine, _, cx| this.drop_engine(d.id, count, cx))),
            )
    }

    fn render_engine_card(&self, pos: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let e = &self.engines[pos];
        let configured = self.engine_configured(e);
        let id = e.id;
        let accent = look.accent;
        let (test_text, test_bad) = match &e.test {
            TestState::Idle => (String::new(), false),
            TestState::Running => ("正在测试…".to_string(), false),
            TestState::Passed(m) => (m.clone(), false),
            TestState::Failed(m) => (format!("不能使用:{m}"), true),
        };
        let hwnd = self.own_hwnd;
        let key = pos as u64;
        let preview = crate::settings_page::DragPreview {
            name: e.name.into(),
            bg: look.paper_bg,
            text: look.paper_text,
            border: look.paper_line,
            radius: look.radius,
        };
        let danger = hsla(render::theme::Rgb(0xD83A2E));
        v_flex()
            .id(("engine-card", pos))
            .p_3()
            .gap_2p5()
            .rounded(look.radius)
            .border(look.line)
            .border_color(look.paper_line)
            // 拖到这张卡片上面:放在它前面,上边画一条强调色的线
            .drag_over::<DraggedEngine>(move |st, _, _, _| st.border_t(px(2.)).border_color(accent))
            .on_drop(cx.listener(move |this, d: &DraggedEngine, _, cx| this.drop_engine(d.id, pos, cx)))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    // 拖动手柄:只有这里能开始拖动
                    .child(
                        div()
                            .id(("engine-grip", pos))
                            .flex_shrink_0()
                            .p_0p5()
                            // 停在上面是张开的手,按住和拖动时是握紧的手(A-04)。拖动期间的光标取自这里的基本样式
                            .cursor_grabbing()
                            .hover(|s| s.cursor_grab())
                            .active(|s| s.cursor_grabbing())
                            .text_color(look.paper_muted)
                            .child(Icon::new(gpui_kit::assets::IconName::GripVertical).small())
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.grip_hovered((true, key), *h, cx)))
                            .on_drag(DraggedEngine { id }, move |_, _, _, cx| {
                                cx.stop_propagation();
                                ::platform::cursor::set(hwnd, Some(::platform::cursor::Hand::Closed));
                                let p = preview.clone();
                                cx.new(|_| p)
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(e.name))
                            .child(div().text_xs().text_color(look.paper_muted).child(format!(
                                "{} · {}",
                                if configured { "已填写密钥" } else { "需要密钥" },
                                e.note
                            ))),
                    )
                    .child(
                        Switch::new(("engine-enabled", pos))
                            .checked(e.enabled && configured)
                            .disabled(!configured)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| this.set_engine_enabled(pos, *on, cx))),
                    ),
            )
            .children(e.fields.iter().zip(&e.inputs).map(|(f, input)| {
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().w(px(250.)).text_xs().text_color(look.paper_muted).child(f.label))
                    .child(div().flex_1().child(Input::new(input).small()))
            }))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(("engine-save", pos))
                            .small()
                            .primary()
                            .label("保存密钥")
                            .on_click(cx.listener(move |this, _, _, cx| this.save_engine_keys(pos, cx))),
                    )
                    .child(
                        Button::new(("engine-test", pos))
                            .small()
                            .label("测试密钥")
                            .disabled(matches!(e.test, TestState::Running))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // 用输入框里现在的内容,不必先保存
                                let creds = this.engine_inputs(pos, cx);
                                this.test_engine(pos, creds, cx)
                            })),
                    )
                    .child(
                        Button::new(("engine-apply", pos))
                            .small()
                            .ghost()
                            .label("申请密钥")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.open_key_page(id, cx);
                            })),
                    )
                    .when(!test_text.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(if test_bad { danger } else { look.paper_muted })
                                .child(test_text),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`:它会把 gpui 的 `test` 宏带进来,和标准的 #[test] 冲突
    use super::{TranslatorEntry, effective_enabled, enabled_after_keys, engine_order, move_item};

    fn entry(id: &str, enabled: bool) -> TranslatorEntry {
        TranslatorEntry { id: id.into(), enabled }
    }

    #[test]
    fn a19_order() {
        let presets = ["azure", "google", "youdao", "deepl"];
        let (order, unknown) =
            engine_order(&[entry("deepl", true), entry("baidu", true), entry("azure", false), entry("deepl", false)], &presets);
        assert_eq!(order, vec![(3, true), (0, false), (1, false), (2, false)], "配置里没有的预设排在最后、不启用");
        assert_eq!(unknown, vec![(1, entry("baidu", true))], "不认识的原样留下,记住位置");
        let (order, unknown) = engine_order(&[], &presets);
        assert_eq!(order, vec![(0, false), (1, false), (2, false), (3, false)]);
        assert!(unknown.is_empty());
    }

    #[test]
    fn a19_move() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_item(&mut v, 3, 0), Ok(true));
        assert_eq!(v, ['d', 'a', 'b', 'c']);
        assert_eq!(move_item(&mut v, 0, 3), Ok(true));
        assert_eq!(v, ['a', 'b', 'c', 'd']);
        assert_eq!(move_item(&mut v, 2, 2), Ok(false), "原位置不算改动");
        assert!(move_item(&mut v, 0, 4).is_err());
        assert!(move_item(&mut v, 4, 0).is_err());
        assert_eq!(v, ['a', 'b', 'c', 'd']);
    }

    #[test]
    fn a19_enable_rules() {
        assert!(!effective_enabled(true, false), "没填必填项时启用无效");
        assert!(effective_enabled(true, true));
        assert!(!effective_enabled(false, true));
        assert!(!enabled_after_keys(true, false), "清空必填项后自动停用");
        assert!(enabled_after_keys(true, true));
        assert!(!enabled_after_keys(false, true), "填了密钥不会自动启用");
    }
}
