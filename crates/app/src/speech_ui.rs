//! 设置 · 英文朗读:用什么念、选口音(国家)、试听。发声在 [`platform::speech`];
//! 在线语音的密钥等在 `tts_ui.rs`。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use ::platform::speech;

use crate::speak::{self, Part};
use crate::window::MainWindow;

const SAMPLE: &str = "Hello! This is how English will sound when it is read aloud.";
/// Windows 设置的"语音"页
const WINDOWS_SPEECH: &str = "ms-settings:speech";

/// Windows 提供的英语口音
const KNOWN: [(&str, &str); 6] =
    [("en-US", "美国"), ("en-GB", "英国"), ("en-AU", "澳大利亚"), ("en-CA", "加拿大"), ("en-IN", "印度"), ("en-IE", "爱尔兰")];

/// 设置里列出的口音:(标识, 名称, 能不能选)。`installed` 还没查完时都先不能选;
/// 已安装但不在 [`KNOWN`] 里的排在后面,名称用标识。
fn options(installed: Option<&[String]>) -> Vec<(String, String, bool)> {
    let installed = installed.unwrap_or_default();
    let has = |id: &str| installed.iter().any(|a| a.eq_ignore_ascii_case(id));
    let known = KNOWN.iter().map(|(id, name)| (id.to_string(), name.to_string(), has(id)));
    let others = installed.iter().filter(|a| !KNOWN.iter().any(|(id, _)| id.eq_ignore_ascii_case(a)));
    known.chain(others.map(|a| (a.clone(), a.clone(), true))).collect()
}

/// 选项下面的说明
fn note(installed: Option<&[String]>, accent: &str) -> String {
    let Some(list) = installed else { return "正在查找这台电脑上的英语语音……".into() };
    if list.is_empty() {
        return "这台电脑上没有英语语音,请先添加。".into();
    }
    if !accent.is_empty() && !list.iter().any(|a| a.eq_ignore_ascii_case(accent)) {
        let name = KNOWN.iter().find(|(id, _)| *id == accent).map_or(accent, |(_, n)| n);
        return format!("这台电脑上现在没有选中的口音({name}),先按\u{201c}自动\u{201d}念。");
    }
    "灰色的是这台电脑上还没有的口音。\u{201c}自动\u{201d}优先用系统默认的英语语音。".into()
}

impl MainWindow {
    /// 重新查这台电脑上有哪些口音(进入这一页时、点"重新查找"时)
    pub(crate) fn refresh_accents(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded(1);
        speech::accents(move |list| {
            let _ = tx.try_send(list);
        });
        cx.spawn(async move |this, cx| {
            let Ok(list) = rx.recv().await else { return };
            let _ = this.update(cx, |this, cx| {
                this.accents = Some(list);
                cx.notify();
            });
        })
        .detach();
    }

    /// 选口音;空为自动。正在试听的停掉。
    pub(crate) fn set_speech_accent(&mut self, accent: &str, cx: &mut Context<Self>) {
        speak::stop(self, None, cx);
        self.settings.speech_accent = accent.to_string();
        speech::set_accent(accent);
        self.save_settings(cx);
        cx.notify();
    }

    /// 点"试听":再点一次停止
    pub(crate) fn speech_sample(&mut self, cx: &mut Context<Self>) {
        speak::toggle(self, Part::Sample, SAMPLE, cx);
    }

    /// 调试状态的 `speech`
    pub(crate) fn speech_state(&self) -> Value {
        json!({"accent": self.settings.speech_accent, "installed": self.accents, "tts": self.tts_state()})
    }

    pub(crate) fn render_speech_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.translate.speaking.part() == Some(Part::Sample);
        let error = self.translate.speaking.error().map(str::to_string);
        let look = &self.look;
        let accent = self.settings.speech_accent.clone();
        let row = || h_flex().py_3().gap_4().items_center();
        let text = |title: &'static str, note: String| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_xs().text_color(look.paper_muted).child(note))
        };
        let auto = (String::new(), "自动".to_string(), true);
        let accent_note = match self.tts_active().map(|i| self.tts[i].provider) {
            Some(p) => format!("{}的口音由声音决定,请在下面选声音。这里的选择对它不起作用。", p.name),
            None => note(self.accents.as_deref(), &accent),
        };
        let choices: Vec<Button> = std::iter::once(auto).chain(options(self.accents.as_deref())).enumerate().map(|(i, (id, name, can))| {
            let selected = id.eq_ignore_ascii_case(&accent);
            Button::new(("accent", i))
                .small()
                .label(name)
                .when_else(selected, |b| b.primary(), |b| b.ghost())
                .disabled(!can)
                .on_click(cx.listener(move |this, _, _, cx| this.set_speech_accent(&id, cx)))
        }).collect();
        v_flex()
            .gap_1()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "取词框和翻译页里的喇叭按钮用这里选的语音念英文。Windows 自带的语音不联网;\
                 选用在线语音时,要念的英文会发给那一家。",
            ))
            .child(self.render_tts_choice(cx))
            .child(crate::theme_ui::rule(look))
            .child(
                v_flex()
                    .py_3()
                    .gap_2()
                    .child(text("口音", accent_note))
                    .child(h_flex().flex_wrap().gap_1().children(choices)),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(text("试听", SAMPLE.to_string()).when_some(error, |el, e| {
                        el.child(div().text_xs().text_color(crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E))).child(e))
                    }))
                    .child(
                        Button::new("speech-sample")
                            .small()
                            .label(if on { "停止" } else { "试听" })
                            .on_click(cx.listener(|this, _, _, cx| this.speech_sample(cx))),
                    ),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(text(
                        "给 Windows 添加别的口音",
                        "在 Windows 设置的\u{201c}语音\u{201d}页里添加,如\u{201c}英语(澳大利亚)\u{201d};装好后点\u{201c}重新查找\u{201d}。还没出现就重启轻语词典。".to_string(),
                    ))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_2()
                            .child(Button::new("speech-windows").small().label("打开 Windows 设置").on_click(|_, _, cx| {
                                if crate::debug::log::external_link(WINDOWS_SPEECH, "settings") {
                                    cx.open_url(WINDOWS_SPEECH);
                                }
                            }))
                            .child(
                                Button::new("speech-refresh")
                                    .small()
                                    .label("重新查找")
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh_accents(cx))),
                            ),
                    ),
            )
            .child(crate::theme_ui::rule(look))
            .child(self.render_tts_cards(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{KNOWN, note, options};

    #[test]
    fn option_list() {
        let can = |l: &[(String, String, bool)]| l.iter().filter(|o| o.2).map(|o| o.0.clone()).collect::<Vec<_>>();
        assert!(can(&options(None)).is_empty());
        let l = options(Some(&["en-GB".into(), "en-ZA".into()]));
        assert_eq!(l.len(), KNOWN.len() + 1);
        assert_eq!(can(&l), ["en-GB", "en-ZA"]);
    }

    #[test]
    fn notes() {
        let gb = ["en-GB".to_string()];
        assert!(note(None, "").contains("正在查找"));
        assert!(note(Some(&[]), "").contains("没有英语语音"));
        assert!(note(Some(&gb), "en-US").contains("美国"));
        assert!(note(Some(&gb), "en-GB").contains("灰色"));
    }
}
