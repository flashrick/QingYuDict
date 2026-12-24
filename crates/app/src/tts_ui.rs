//! 设置 · 英文朗读里的在线语音:选用哪一家、各家的密钥、声音和区域。
//!
//! 密钥存在系统的凭据管理器里(`QingYuDict/tts/<服务>/key`),不写进配置文件;
//! 其余存在 `settings.toml` 的 `[tts]`。请求在 `online::tts`,播放在 `speak.rs`。

use std::collections::BTreeMap;

use ::platform::{secrets, speech};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::tts::{PROVIDERS, Provider, TtsConfig};
use serde_json::{Value, json};

use crate::speak::{self, OnlineVoice};
use crate::translators::TestState;
use crate::window::MainWindow;

const TEST_TEXT: &str = "Hello, nice to meet you.";

fn secret_name(provider: &str) -> String {
    format!("tts/{provider}/key")
}

/// 设置页里的一家
pub(crate) struct TtsSlot {
    pub provider: &'static Provider,
    /// 已保存的密钥
    key: String,
    key_input: Entity<InputState>,
    voice_input: Entity<InputState>,
    region_input: Entity<InputState>,
    test: TestState,
}

fn get(map: &BTreeMap<String, String>, id: &str) -> String {
    map.get(id).cloned().unwrap_or_default()
}

fn put(map: &mut BTreeMap<String, String>, id: &str, v: &str) {
    if v.is_empty() {
        map.remove(id);
    } else {
        map.insert(id.to_string(), v.to_string());
    }
}

/// 填得够不够用:要有密钥,Azure 还要有区域
fn usable(p: &Provider, c: &TtsConfig) -> bool {
    !c.key.is_empty() && (!p.needs_region() || !c.region.is_empty())
}

/// 预设声音按钮上的名字:去掉标识里的语言,`en-US-AvaNeural` → `Ava`,`en-US-Neural2-F` → `Neural2-F`
fn voice_label(id: &str) -> &str {
    id.splitn(3, '-').nth(2).unwrap_or(id).trim_end_matches("Neural")
}

impl MainWindow {
    /// 启动:读出各家的密钥,建好输入框
    pub(crate) fn start_tts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for p in PROVIDERS.iter() {
            let key = secrets::get(&secret_name(p.id)).unwrap_or_else(|e| {
                self.set_status(e, cx);
                None
            });
            let key = key.unwrap_or_default();
            let mut input = |value: String, hint: String, masked: bool| {
                cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(hint).default_value(value))
            };
            let s = &self.settings.tts;
            let slot = TtsSlot {
                provider: p,
                key_input: input(key.clone(), "密钥".into(), true),
                voice_input: input(get(&s.voices, p.id), format!("声音(不填为 {})", p.default_voice()), false),
                region_input: input(get(&s.regions, p.id), "语音服务所在的区域(必填),如 eastasia".into(), false),
                key,
                test: TestState::Idle,
            };
            self.tts.push(slot);
        }
        self.apply_tts();
    }

    /// 已保存的配置
    fn tts_config(&self, slot: &TtsSlot) -> TtsConfig {
        let (s, id) = (&self.settings.tts, slot.provider.id);
        TtsConfig {
            provider: id.to_string(),
            key: slot.key.clone(),
            voice: get(&s.voices, id),
            region: get(&s.regions, id),
        }
    }

    fn tts_usable(&self, slot: &TtsSlot) -> bool {
        usable(slot.provider, &self.tts_config(slot))
    }

    /// 正在用的一家(下标);用 Windows 自带的语音,或选的那家还不能用时为 `None`
    pub(crate) fn tts_active(&self) -> Option<usize> {
        self.tts.iter().position(|s| s.provider.id == self.settings.tts.provider && self.tts_usable(s))
    }

    /// 把选用的一家交给朗读(`speak.rs`)
    pub(crate) fn apply_tts(&self) {
        speak::set_online(self.tts_active().map(|i| {
            let s = &self.tts[i];
            OnlineVoice { config: self.tts_config(s), name: s.provider.name }
        }));
    }

    /// 输入框里现在的内容
    fn tts_inputs(&self, pos: usize, cx: &App) -> TtsConfig {
        let s = &self.tts[pos];
        let v = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        TtsConfig {
            key: v(&s.key_input),
            voice: v(&s.voice_input),
            region: v(&s.region_input),
            ..self.tts_config(s)
        }
    }

    /// "保存":密钥写凭据管理器(清空为删除),其余写设置
    fn save_tts(&mut self, pos: usize, cx: &mut Context<Self>) {
        let c = self.tts_inputs(pos, cx);
        let id = self.tts[pos].provider.id;
        if let Err(e) = secrets::set(&secret_name(id), &c.key) {
            self.set_status(e, cx);
        }
        self.tts[pos].key = c.key;
        self.tts[pos].test = TestState::Idle;
        let s = &mut self.settings.tts;
        put(&mut s.voices, id, &c.voice);
        put(&mut s.regions, id, &c.region);
        // 正在用的一家清掉了密钥:回到 Windows 自带的,免得以后填了密钥又悄悄用起来
        if s.provider == id && !self.tts_usable(&self.tts[pos]) {
            self.settings.tts.provider.clear();
        }
        self.tts_changed(cx);
    }

    /// 选用一家;空为 Windows 自带的语音
    fn use_tts(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings.tts.provider = id.to_string();
        self.tts_changed(cx);
    }

    fn tts_changed(&mut self, cx: &mut Context<Self>) {
        speak::stop(self, None, cx);
        self.apply_tts();
        self.save_settings(cx);
        cx.notify();
    }

    /// 点一个预设的声音:填进输入框,并立即保存这一项
    fn pick_voice(&mut self, pos: usize, voice: &str, window: &mut Window, cx: &mut Context<Self>) {
        let slot = &self.tts[pos];
        let id = slot.provider.id;
        slot.voice_input.clone().update(cx, |s, cx| s.set_value(voice.to_string(), window, cx));
        put(&mut self.settings.tts.voices, id, voice);
        self.tts_changed(cx);
    }

    /// "测试":用输入框里现在的内容合成一句并放出来,不必先保存
    fn test_tts(&mut self, pos: usize, cx: &mut Context<Self>) {
        let config = self.tts_inputs(pos, cx);
        let name = self.tts[pos].provider.name;
        let Some(rx) = self.store.tts(config, TEST_TEXT, "settings") else {
            self.tts[pos].test = TestState::Failed("网络线程没有启动".into());
            cx.notify();
            return;
        };
        self.tts[pos].test = TestState::Running;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            let bytes = match result {
                Ok(Ok(bytes)) => Ok(bytes),
                Ok(Err(e)) => Err(crate::ai_analysis::failure(name, &e).0),
                Err(_) => Err("请求被中断".to_string()),
            };
            // 真的放出来才算能用
            let played = match bytes {
                Ok(bytes) => {
                    let (tx, rx) = async_channel::bounded(1);
                    let id = speech::open(move |end| {
                        let _ = tx.try_send(end);
                    });
                    speech::add_clip(id, bytes);
                    speech::close(id);
                    match rx.recv().await {
                        Ok(speech::End::Failed(e)) => Err(e),
                        _ => Ok(()),
                    }
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                this.tts[pos].test = match played {
                    Ok(()) => TestState::Passed("可以使用".into()),
                    Err(e) => TestState::Failed(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// 调试接口的 `tts_set`:把给了的各项填进卡片的输入框,再按 `op` 点"保存""测试""使用这家"。
    /// `provider` 为空、`op` 为 `use` 时换回 Windows 自带的语音。
    pub(crate) fn debug_tts_set(
        &mut self,
        provider: &str,
        fields: [Option<String>; 3],
        op: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if provider.is_empty() && op == "use" {
            self.use_tts("", cx);
            return Ok(());
        }
        let pos = self.tts.iter().position(|s| s.provider.id == provider).ok_or_else(|| format!("没有这一家:{provider}"))?;
        let s = &self.tts[pos];
        let inputs = [&s.key_input, &s.voice_input, &s.region_input].map(Clone::clone);
        for (input, v) in inputs.into_iter().zip(fields) {
            if let Some(v) = v {
                input.update(cx, |s, cx| s.set_value(v, window, cx));
            }
        }
        match op {
            "save" => self.save_tts(pos, cx),
            "test" => self.test_tts(pos, cx),
            "use" if self.tts_usable(&self.tts[pos]) => self.use_tts(provider, cx),
            "use" => return Err("这一家还不能用".into()),
            other => return Err(format!("op 应为 save、test 或 use,而不是 {other}")),
        }
        Ok(())
    }

    /// 调试状态 `speech` 里的 `tts`。**不含密钥的值**。
    pub(crate) fn tts_state(&self) -> Value {
        json!({
            "active": self.tts_active().map(|i| self.tts[i].provider.id),
            "providers": self.tts.iter().map(|s| json!({
                "id": s.provider.id,
                "has_key": !s.key.is_empty(),
                "usable": self.tts_usable(s),
                "test": s.test.debug().0,
                "message": s.test.debug().1,
            })).collect::<Vec<_>>(),
        })
    }

    // ---------------- 设置页 ----------------

    /// "用什么念":Windows 自带的,或填好了密钥的一家
    pub(crate) fn render_tts_choice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let active = self.tts_active();
        let button = |i: usize, id: &'static str, label: &'static str, on: bool, can: bool| {
            Button::new(("tts-choice", i))
                .small()
                .label(label)
                .when_else(on, |b| b.primary(), |b| b.ghost())
                .disabled(!can)
                .on_click(cx.listener(move |this, _, _, cx| this.use_tts(id, cx)))
        };
        let online = self.tts.iter().enumerate();
        v_flex()
            .py_3()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("用什么念"))
            .child(div().text_xs().text_color(look.paper_muted).child("灰色的在线语音还没有密钥,在这一页下面填写。"))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(button(0, "", "Windows 自带", active.is_none(), true))
                    .children(online.map(|(i, s)| button(i + 1, s.provider.id, s.provider.name, active == Some(i), self.tts_usable(s)))),
            )
    }

    pub(crate) fn render_tts_cards(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        v_flex()
            .pt_2()
            .gap_3()
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("在线语音"))
            .child(div().text_xs().text_color(look.paper_muted).child(
                "比 Windows 自带的自然,要联网。需要你自己的密钥,费用按各家的规则算。填好后点\u{201c}保存\u{201d},再点\u{201c}使用这家\u{201d}。\
                 密钥保存在本机的 Windows 凭据管理器里,不写进配置文件。",
            ))
            .children((0..self.tts.len()).map(|pos| self.render_tts_card(pos, cx).into_any_element()))
    }

    fn render_tts_card(&self, pos: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.tts[pos];
        let p = s.provider;
        let active = self.tts_active() == Some(pos);
        let usable = self.tts_usable(s);
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let (test_text, test_bad) = match &s.test {
            TestState::Idle => (String::new(), false),
            TestState::Running => ("正在测试…".to_string(), false),
            TestState::Passed(m) => (m.clone(), false),
            TestState::Failed(m) => (format!("不能使用:{m}"), true),
        };
        let label = |t: &'static str| div().w(px(80.)).flex_shrink_0().text_xs().text_color(look.paper_muted).child(t);
        let row = |t: &'static str, input: &Entity<InputState>| {
            h_flex().gap_3().items_center().child(label(t)).child(div().flex_1().child(Input::new(input).small()))
        };
        let typed = s.voice_input.read(cx).value().trim().to_string();
        let voice = if typed.is_empty() { p.default_voice().to_string() } else { typed };
        let voices = h_flex().gap_3().child(label("")).child(h_flex().flex_1().flex_wrap().gap_1().children(p.voices.iter().enumerate().map(
                |(i, (id, note))| {
                    Button::new(("tts-voice", pos * 100 + i))
                        .xsmall()
                        .label(format!("{}({note})", voice_label(id)))
                        .when_else(*id == voice, |b| b.primary(), |b| b.ghost())
                        .on_click(cx.listener(move |this, _, window, cx| this.pick_voice(pos, id, window, cx)))
                },
            )));
        let state = if active {
            "正在使用"
        } else if usable {
            "已填写密钥"
        } else {
            "需要密钥"
        };
        v_flex()
            .id(("tts-card", pos))
            .p_3()
            .gap_2p5()
            .rounded(look.radius)
            .border(if active { px(2.) } else { look.line })
            .border_color(if active { look.accent } else { look.paper_line })
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(p.name))
                            .child(div().text_xs().text_color(look.paper_muted).child(format!("{state} · {}", p.note))),
                    )
                    .when(!active, |el| {
                        el.child(
                            Button::new(("tts-use", pos))
                                .small()
                                .label("使用这家")
                                .disabled(!usable)
                                .on_click(cx.listener(move |this, _, _, cx| this.use_tts(p.id, cx))),
                        )
                    }),
            )
            .child(row("密钥", &s.key_input))
            .child(row("声音", &s.voice_input))
            .child(voices)
            .when(p.needs_region(), |el| el.child(row("区域", &s.region_input)))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(("tts-save", pos))
                            .small()
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(move |this, _, _, cx| this.save_tts(pos, cx))),
                    )
                    .child(
                        Button::new(("tts-test", pos))
                            .small()
                            .label("测试")
                            .disabled(matches!(s.test, TestState::Running))
                            .on_click(cx.listener(move |this, _, _, cx| this.test_tts(pos, cx))),
                    )
                    .child(Button::new(("tts-apply-key", pos)).small().ghost().label("申请密钥").on_click(|_, _, cx| {
                        if crate::debug::log::external_link(p.key_url, "settings") {
                            cx.open_url(p.key_url);
                        }
                    }))
                    .when(!test_text.is_empty(), |el| {
                        el.child(
                            div().flex_1().text_xs().text_color(if test_bad { danger } else { look.paper_muted }).child(test_text),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{PROVIDERS, TtsConfig, usable, voice_label};

    #[test]
    fn what_is_usable() {
        let key = TtsConfig { key: "k".into(), ..Default::default() };
        for p in &PROVIDERS {
            assert!(!usable(p, &TtsConfig::default()));
            assert_eq!(usable(p, &key), p.id != "azure", "{}", p.id);
        }
        let full = TtsConfig { region: "eastasia".into(), ..key };
        assert!(PROVIDERS.iter().all(|p| usable(p, &full)));
        assert_eq!(voice_label("en-US-AvaNeural"), "Ava");
        assert_eq!(voice_label("en-US-Neural2-F"), "Neural2-F");
    }
}
