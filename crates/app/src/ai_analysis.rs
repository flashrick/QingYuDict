//! AI 改句的请求、本地缓存和结果状态,Alt+C+C 的弹框(`ai_popup`)和主窗口的"分析"页
//! (`analyze_page`)共用。
//!
//! 每次只发一次 AI 请求([`online::ai::lesson`]):弹框([`Depth::Quick`])要改好的句子和
//! "为什么改",中文译文另交给"设置 · 翻译引擎"里排第一的可用引擎;分析页([`Depth::Full`])
//! 六节全部由 AI 一次给出(含中文意思)。回复记在本地缓存里(`ai_cache`),同样的内容直接用
//! 上次的结果,想重新改点"重新生成"。同一段原文各风格的结果记在这里,来回切换不重复请求
//! (网络失败的不记,切回来会重新请求)。

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::ai::{AiConfig, Depth, Lesson, LessonResult, Style};

use crate::ai_diff::Op;
use crate::store::Store;
use crate::theme_ui::Look;

/// 弹框里结果下面的中文译文(翻译引擎给的)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Zh {
    Loading,
    Done(String),
    /// 出错的说明(含引擎名)
    Failed(String),
}

/// 结果区的状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// 还没有要分析的文字(分析页刚打开)
    Idle,
    Loading,
    /// 改好的句子;其余内容见 [`Analysis::lesson`]
    Done(String),
    /// 出错的说明,以及要不要给"去设置"、"重试"
    Failed {
        message: String,
        settings: bool,
        retry: bool,
    },
}

/// 出错时显示的文字:(说明, 给不给"去设置", 给不给"重试")
pub(crate) fn failure(provider: &str, e: &online::Error) -> (String, bool, bool) {
    use online::Error;
    match e {
        Error::NotConfigured => ("还没有填写 AI 服务的密钥".into(), true, false),
        Error::InvalidKey => (
            format!("{provider} 的密钥无效,请检查后重新填写"),
            true,
            false,
        ),
        Error::QuotaExceeded => (format!("{provider} 的额度或余额已用完"), true, false),
        Error::Network(reason) => (format!("连不上 {provider}:{reason}"), false, true),
        Error::Rejected(reason) => (format!("{provider} 拒绝了请求:{reason}"), true, false),
        Error::Parse(_) => (format!("{provider} 返回的内容无法识别"), false, true),
        Error::Blocked => (format!("连不上 {provider}:测试中禁止联网"), false, false),
        Error::TooManySegments => ("这段文字太长".into(), false, false),
        Error::Incomplete => (
            format!("{provider} 的回复不完整(达到了长度上限)"),
            false,
            true,
        ),
        Error::Thinking => (
            format!("{provider} 的回复不完整:模型先\"思考\"用掉了大部分回复长度,正文没写完。可以重试,或在设置里换一个不带思考的模型"),
            true,
            true,
        ),
    }
}

/// 用 `Analysis` 的界面:弹框或主窗口
pub(crate) trait AnalysisHost: Sized + 'static {
    fn analysis(&mut self) -> &mut Analysis;
    /// "去设置"
    fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// 点了风格按钮
    fn pick_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.analysis().set_style(style, cx);
    }
    /// AI 给出了一段原文的结果(这时界面上可能已经换了原文或风格)
    fn analyzed(&mut self, _text: &str, _style: Style, _lesson: &Lesson) {}
}

/// 没有可用的 AI 服务时的说明
const NO_SERVICE: &str = "还没有可用的 AI 服务。请在设置里填写密钥并选用一家";

pub(crate) struct Analysis {
    /// 要改的原文(去掉了首尾空白)
    pub text: String,
    pub depth: Depth,
    config: Option<AiConfig>,
    /// 缓存键里的"服务\u{1}模型\u{1}地址"(没有可用服务时为空)
    model_key: String,
    pub provider_name: String,
    pub style: Style,
    results: HashMap<Style, LessonResult>,
    pub outcome: Outcome,
    store: Arc<Store>,
    /// 改好的句子 → 中文译文(只有弹框用)
    zh: HashMap<String, Zh>,
    /// 当前显示的结果是从本地缓存读的
    pub cached: bool,
    /// "已复制"的提示
    pub copied: bool,
}

fn model_key(config: Option<&AiConfig>) -> String {
    config
        .and_then(|c| {
            let p = online::ai::provider(&c.provider)?;
            let model = if c.model.trim().is_empty() {
                p.default_model
            } else {
                c.model.trim()
            };
            Some(format!("{}\u{1}{model}\u{1}{}", p.id, c.base_url.trim()))
        })
        .unwrap_or_default()
}

impl Analysis {
    pub fn new(store: Arc<Store>, style: Style, depth: Depth) -> Self {
        Self {
            text: String::new(),
            depth,
            config: None,
            model_key: String::new(),
            provider_name: String::new(),
            style,
            results: HashMap::new(),
            outcome: Outcome::Idle,
            store,
            zh: HashMap::new(),
            cached: false,
            copied: false,
        }
    }

    /// 换一段原文(或换了服务):清掉之前的结果,按当前风格开始(先看本地缓存)
    pub fn start<H: AnalysisHost>(
        &mut self,
        text: String,
        config: Option<AiConfig>,
        provider_name: String,
        cx: &mut Context<H>,
    ) {
        self.model_key = model_key(config.as_ref());
        self.text = text;
        self.config = config;
        self.provider_name = provider_name;
        self.results.clear();
        self.zh.clear();
        self.request(true, cx);
    }

    /// 从历史里打开:直接显示存下的各风格的结果,不发请求
    pub fn restore(
        &mut self,
        text: String,
        style: Style,
        lessons: &[(Style, Lesson)],
        config: Option<AiConfig>,
        provider_name: String,
    ) {
        self.model_key = model_key(config.as_ref());
        self.text = text;
        self.config = config;
        self.provider_name = provider_name;
        self.style = style;
        self.results = lessons.iter().map(|(s, l)| (*s, Ok(l.clone()))).collect();
        self.zh.clear();
        self.copied = false;
        self.cached = true;
        self.outcome = self.results.get(&style).map_or(Outcome::Idle, |r| self.outcome_of(r));
    }

    /// 只显示一句说明,不发请求(弹框:没拿到文字、没有字母、超过字数)
    pub fn notice(&mut self, text: String, message: String) {
        self.text = text;
        self.outcome = Outcome::Failed {
            message,
            settings: false,
            retry: false,
        };
    }

    /// 同一段原文、同一家服务的结果已经在了(分析页上再按一次"分析"不重发)
    pub fn same_input(&self, text: &str, config: Option<&AiConfig>) -> bool {
        self.text == text
            && self.model_key == model_key(config)
            && !matches!(self.outcome, Outcome::Idle)
    }

    pub fn result_text(&self) -> Option<String> {
        match &self.outcome {
            Outcome::Done(t) => Some(t.clone()),
            _ => None,
        }
    }

    /// 当前显示的结果的全部内容
    pub fn lesson(&self) -> Option<&Lesson> {
        if !matches!(self.outcome, Outcome::Done(_)) {
            return None;
        }
        self.results.get(&self.style)?.as_ref().ok()
    }

    /// 本地缓存里这一风格的键
    fn cache_key(&self, style: Style) -> Option<String> {
        (!self.model_key.is_empty()).then(|| {
            crate::ai_cache::lesson_key(&self.model_key, self.depth, style.id(), &self.text)
        })
    }

    /// 显示当前风格的结果:先看记下的,再看本地缓存(`use_cache`),都没有才请求
    pub fn request<H: AnalysisHost>(&mut self, use_cache: bool, cx: &mut Context<H>) {
        self.copied = false;
        self.cached = false;
        let depth = self.depth;
        if use_cache
            && !self.results.contains_key(&self.style)
            && let Some(key) = self.cache_key(self.style)
            && let Some(l) = crate::ai_cache::with(|c| c.get_lesson(&key, depth))
        {
            self.results.insert(self.style, Ok(l));
            self.cached = true;
        }
        if let Some(r) = self.results.get(&self.style) {
            self.outcome = self.outcome_of(r);
            self.ensure_zh(cx);
            cx.notify();
            return;
        }
        let Some(config) = self.config.clone() else {
            self.outcome = Outcome::Failed {
                message: NO_SERVICE.into(),
                settings: true,
                retry: false,
            };
            cx.notify();
            return;
        };
        let Some(rx) = self.store.ai_lesson(config, &self.text, self.style, depth) else {
            self.outcome = Outcome::Failed {
                message: "网络线程没有启动".into(),
                settings: false,
                retry: false,
            };
            cx.notify();
            return;
        };
        self.outcome = Outcome::Loading;
        let style = self.style;
        let text = self.text.clone();
        let key = self.cache_key(style);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
            let _ = this.update(cx, |host: &mut H, cx| {
                if let (Ok(l), Some(key)) = (&result, &key) {
                    crate::ai_cache::with(|c| c.put_lesson(key, l));
                }
                if let Ok(l) = &result {
                    host.analyzed(&text, style, l);
                }
                let a = host.analysis();
                // 等结果期间换了原文:丢掉
                if a.text != text {
                    return;
                }
                if !result.as_ref().is_err_and(online::Error::is_transient) {
                    a.results.insert(style, result.clone());
                }
                // 等结果期间换了风格:只记下,不显示
                if a.style != style {
                    return;
                }
                a.outcome = a.outcome_of(&result);
                a.ensure_zh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn outcome_of(&self, r: &LessonResult) -> Outcome {
        match r {
            Ok(l) => Outcome::Done(l.corrected.clone()),
            Err(e) => {
                let (message, settings, retry) = failure(&self.provider_name, e);
                Outcome::Failed {
                    message,
                    settings,
                    retry,
                }
            }
        }
    }

    /// 弹框的结果出来了:还没翻过这一句就交给第一个可用的翻译引擎(英译中)。
    /// 分析页的中文意思由 AI 一起给出,不用翻译引擎。
    fn ensure_zh<H: AnalysisHost>(&mut self, cx: &mut Context<H>) {
        if self.depth != Depth::Quick {
            return;
        }
        let Outcome::Done(text) = &self.outcome else {
            return;
        };
        // 网络失败的不记,下次显示这一句时再试
        if self
            .zh
            .get(text)
            .is_some_and(|z| !matches!(z, Zh::Failed(_)))
        {
            return;
        }
        let text = text.clone();
        if let Some(z) = crate::ai_cache::with(|c| c.get_zh(&text)) {
            self.zh.insert(text, Zh::Done(z));
            return;
        }
        let Some(tab) = self.store.translator_tabs().into_iter().next() else {
            self.zh.remove(&text);
            return;
        };
        let dir = online::translate::Direction {
            source: Some(online::translate::Target::English),
            target: online::translate::Target::Chinese,
        };
        let Some(rx) = self.store.translate_dir(tab.key, &text, "ai", dir) else {
            return;
        };
        self.zh.insert(text.clone(), Zh::Loading);
        let engine = tab.title;
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
            let _ = this.update(cx, |host: &mut H, cx| {
                let z = match result {
                    Ok(t) => {
                        crate::ai_cache::with(|c| c.put_zh(&text, &t));
                        Zh::Done(t)
                    }
                    Err(e) => Zh::Failed(crate::notices::translation_notice(&engine, &e, false).0),
                };
                host.analysis().zh.insert(text, z);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_style<H: AnalysisHost>(&mut self, style: Style, cx: &mut Context<H>) {
        if self.style != style {
            self.style = style;
            if !matches!(self.outcome, Outcome::Idle) {
                self.request(true, cx);
            }
            cx.notify();
        }
    }

    /// 重试 / 重新生成:不用记下的和本地缓存里的结果
    pub fn retry<H: AnalysisHost>(&mut self, cx: &mut Context<H>) {
        if matches!(self.outcome, Outcome::Idle) {
            return;
        }
        self.results.remove(&self.style);
        self.request(false, cx);
    }

    /// 复制改好的句子;没有结果时返回假
    pub fn copy<H: AnalysisHost>(&mut self, cx: &mut Context<H>) -> bool {
        let Some(t) = self.result_text() else {
            return false;
        };
        crate::debug::log::write_clipboard(&t, cx);
        self.copied = true;
        cx.notify();
        true
    }

    /// 原文和结果的改动(原文不以英文为主或太长时为 `None`,不标)
    pub fn segments(&self) -> Option<Vec<(Op, String)>> {
        let t = self.result_text()?;
        crate::ai_diff::mostly_english(&self.text)
            .then(|| crate::ai_diff::diff(&self.text, &t))
            .flatten()
    }

    /// 调试状态(弹框和分析页共用的部分)
    pub fn state(&self) -> serde_json::Value {
        let (state, text) = match &self.outcome {
            Outcome::Idle => ("idle", None),
            Outcome::Loading => ("loading", None),
            Outcome::Done(t) => ("done", Some(t.clone())),
            Outcome::Failed { message, .. } => ("failed", Some(message.clone())),
        };
        let (settings, retry) = match &self.outcome {
            Outcome::Failed { settings, retry, .. } => (*settings, *retry),
            _ => (false, false),
        };
        // 标出的改动,文字版:删掉的 [-…],新加的 [+…];不标时为 null
        let marks = self.segments().map(|segs| {
            segs.iter()
                .map(|(op, t)| match op {
                    Op::Same => t.clone(),
                    Op::Del => format!("[-{t}]"),
                    Op::Ins => format!("[+{t}]"),
                })
                .collect::<String>()
        });
        let lesson = self.lesson();
        let zh = match self.depth {
            Depth::Quick => self.result_text().and_then(|t| {
                self.zh.get(&t).map(|z| match z {
                    Zh::Loading => "loading".to_string(),
                    Zh::Done(z) => z.clone(),
                    Zh::Failed(m) => format!("failed: {m}"),
                })
            }),
            Depth::Full => lesson.map(|l| l.zh.clone()),
        };
        let mut v = serde_json::json!({
            "settings_button": settings, "retry_button": retry,
            "copied": self.copied, "marks": marks, "depth": self.depth.id(),
            "style": self.style.id(), "chars": self.text.chars().count(),
            "state": state, "result": text, "provider": self.config.as_ref().map(|c| c.provider.clone()),
            "cached": self.cached, "zh": zh,
            "changes": lesson.map(|l| l.changes.len()),
        });
        if self.depth == Depth::Full
            && let Some(l) = lesson
        {
            v["sections"] = serde_json::json!({
                "chunks": l.chunks.len(), "tip": !l.tip.is_empty(),
                "spoken": !l.spoken.is_empty(), "written": !l.written.is_empty(),
                "expressions": l.expressions.len(),
            });
        }
        v
    }

    // ---------------- 界面 ----------------

    /// 风格按钮
    pub fn render_styles<H: AnalysisHost>(&self, cx: &mut Context<H>) -> impl IntoElement + use<H> {
        h_flex().gap_1().children(Style::ALL.into_iter().map(|s| {
            Button::new(("ai-style", s as usize))
                .small()
                .label(s.label())
                .when_else(s == self.style, |b| b.primary(), |b| b.ghost())
                .on_click(cx.listener(move |host: &mut H, _, _, cx| host.pick_style(s, cx)))
        }))
    }

    /// 结果下面一行:颜色说明、"(本地缓存)"、"重新生成"
    pub fn render_note_row<H: AnalysisHost>(&self, look: &Look, cx: &mut Context<H>) -> impl IntoElement + use<H> {
        let note = match self.segments() {
            Some(s) if crate::ai_diff::changed(&s) => "绿色:改过或新加的 · 划线:删掉的",
            Some(_) => "没有需要改的地方",
            None => "",
        };
        h_flex()
            .gap_2()
            .items_center()
            .text_sm()
            .text_color(look.paper_muted)
            .child(div().flex_1().child(note))
            .when(self.cached, |el| el.child("(本地缓存)"))
            .child(
                Button::new("ai-regen")
                    .ghost()
                    .small()
                    .label("重新生成")
                    .on_click(cx.listener(|host: &mut H, _, _, cx| host.analysis().retry(cx))),
            )
    }

    /// 加载中、出错(弹框和分析页相同);没有结果时为 `None`
    pub fn render_waiting<H: AnalysisHost>(&self, look: &Look, cx: &mut Context<H>) -> Option<AnyElement> {
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        Some(match &self.outcome {
            Outcome::Idle | Outcome::Done(_) => return None,
            Outcome::Loading => loading(
                look,
                match self.depth {
                    Depth::Quick => "正在修改…",
                    Depth::Full => "正在分析…",
                },
            ),
            Outcome::Failed {
                message,
                settings,
                retry,
            } => v_flex()
                .gap_2()
                .child(div().text_base().text_color(danger).child(message.clone()))
                .child(
                    h_flex()
                        .gap_2()
                        .when(*settings, |el| {
                            el.child(Button::new("ai-settings").label("去设置").on_click(
                                cx.listener(|host: &mut H, _, window, cx| host.open_ai_settings(window, cx)),
                            ))
                        })
                        .when(*retry, |el| {
                            el.child(
                                Button::new("ai-retry")
                                    .label("重试")
                                    .on_click(cx.listener(|host: &mut H, _, _, cx| host.analysis().retry(cx))),
                            )
                        }),
                )
                .into_any_element(),
        })
    }

    /// 弹框的结果区:改好的句子(标出改动)、中文、为什么改;或加载中、出错
    pub fn render_result<H: AnalysisHost>(&self, look: &Look, cx: &mut Context<H>) -> AnyElement {
        if let Some(el) = self.render_waiting(look, cx) {
            return el;
        }
        let (Outcome::Done(t), Some(lesson)) = (&self.outcome, self.lesson()) else {
            return div().into_any_element();
        };
        let zh = match self.zh.get(t) {
            Some(Zh::Loading) => loading(look, "正在翻译…"),
            Some(Zh::Done(z)) => div().child(z.clone()).into_any_element(),
            Some(Zh::Failed(m)) => div().child(m.clone()).into_any_element(),
            None => div()
                .child("(没有可用的翻译引擎,不显示中文。可在设置 · 翻译引擎里填写密钥)")
                .into_any_element(),
        };
        let why = if lesson.changes.is_empty() {
            div()
                .text_color(look.paper_muted)
                .child("没有逐处的修改说明")
                .into_any_element()
        } else {
            v_flex()
                .gap_2()
                .children(lesson.changes.iter().map(|c| {
                    v_flex()
                        .gap_0p5()
                        .child(div().font_weight(FontWeight::MEDIUM).child(change_text(c)))
                        .child(div().text_color(look.paper_muted).child(c.why.clone()))
                }))
                .into_any_element()
        };
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .line_height(rems(1.6))
                    .text_color(look.paper_text)
                    .child(match self.segments() {
                        Some(segs) => diff_text(&segs).into_any_element(),
                        None => t.clone().into_any_element(),
                    }),
            )
            .child(self.render_note_row(look, cx))
            .child(section(
                look,
                "中文",
                div().text_base().text_color(look.paper_muted).child(zh),
            ))
            .child(section(
                look,
                "为什么改",
                div().text_base().text_color(look.paper_text).child(why),
            ))
            .into_any_element()
    }
}

/// 改动的颜色:新加的绿色、删掉的红色
pub(crate) const INS_RGB: u32 = 0x1F9D55;
pub(crate) const DEL_RGB: u32 = 0xD83A2E;

fn ins_color() -> Hsla {
    crate::theme_ui::hsla(render::theme::Rgb(INS_RGB))
}

fn del_color() -> Hsla {
    crate::theme_ui::hsla(render::theme::Rgb(DEL_RGB))
}

fn ins_style() -> HighlightStyle {
    let mut bg = ins_color();
    bg.a = 0.16;
    HighlightStyle {
        color: Some(ins_color()),
        background_color: Some(bg),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

fn del_style() -> HighlightStyle {
    HighlightStyle {
        color: Some(del_color()),
        strikethrough: Some(StrikethroughStyle {
            thickness: px(1.5),
            color: Some(del_color()),
        }),
        ..Default::default()
    }
}

/// 改好的句子,标出改动:删掉的红色划线,新加的绿色;一处替换时删掉的和新加的之间空一格
fn diff_text(segs: &[(Op, String)]) -> StyledText {
    let mut s = String::new();
    let mut hl = Vec::new();
    for (i, (op, t)) in segs.iter().enumerate() {
        let start = s.len();
        s.push_str(t);
        match op {
            Op::Same => {}
            Op::Del => {
                hl.push((start..s.len(), del_style()));
                if segs.get(i + 1).is_some_and(|(op, _)| *op == Op::Ins) {
                    s.push(' ');
                }
            }
            Op::Ins => hl.push((start..s.len(), ins_style())),
        }
    }
    StyledText::new(s).with_highlights(hl)
}

/// 一处修改:"原来 → 改成"(只有新加或只有删掉时写"加上""删掉")
fn change_text(c: &online::ai::Change) -> StyledText {
    let mut s = String::new();
    let mut hl = Vec::new();
    let mut put = |s: &mut String, t: &str, style: Option<HighlightStyle>| {
        let start = s.len();
        s.push_str(t);
        if let Some(st) = style {
            hl.push((start..s.len(), st));
        }
    };
    match (c.from.is_empty(), c.to.is_empty()) {
        (true, _) => {
            put(&mut s, "加上 ", None);
            put(&mut s, &c.to, Some(ins_style()));
        }
        (_, true) => {
            put(&mut s, "删掉 ", None);
            put(&mut s, &c.from, Some(del_style()));
        }
        _ => {
            put(&mut s, &c.from, Some(del_style()));
            put(&mut s, "  →  ", None);
            put(&mut s, &c.to, Some(ins_style()));
        }
    }
    StyledText::new(s).with_highlights(hl)
}

/// 带小标题的一块
fn section(look: &Look, title: &'static str, body: impl IntoElement) -> Div {
    v_flex()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(look.shell_line)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(look.paper_muted)
                .child(title),
        )
        .child(body)
}

/// 转圈 + 一句说明
fn loading(look: &Look, text: &'static str) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .text_base()
        .text_color(look.paper_muted)
        .child(
            gpui_kit::component::spinner::Spinner::new()
                .small()
                .color(look.paper_muted),
        )
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::failure;
    use online::Error;

    #[test]
    fn failure_texts() {
        assert_eq!(
            failure("OpenAI", &Error::InvalidKey),
            ("OpenAI 的密钥无效,请检查后重新填写".into(), true, false)
        );
        assert_eq!(
            failure("OpenAI", &Error::Network("请求超时".into())),
            ("连不上 OpenAI:请求超时".into(), false, true)
        );
        assert!(
            failure("X", &Error::Rejected("model".into()))
                .0
                .contains("model")
        );
        assert!(failure("X", &Error::NotConfigured).1);
    }

    #[test]
    fn stage14_a09_all_failures() {
        let f = |e: Error| failure("OpenAI", &e);
        assert_eq!(f(Error::NotConfigured), ("还没有填写 AI 服务的密钥".into(), true, false));
        assert_eq!(f(Error::QuotaExceeded), ("OpenAI 的额度或余额已用完".into(), true, false));
        assert_eq!(f(Error::Rejected("bad model".into())), ("OpenAI 拒绝了请求:bad model".into(), true, false));
        assert_eq!(f(Error::Parse("x".into())), ("OpenAI 返回的内容无法识别".into(), false, true));
        assert_eq!(f(Error::Blocked), ("连不上 OpenAI:测试中禁止联网".into(), false, false));
        assert_eq!(f(Error::TooManySegments), ("这段文字太长".into(), false, false));
        assert_eq!(f(Error::Incomplete), ("OpenAI 的回复不完整(达到了长度上限)".into(), false, true));
        assert_eq!(f(Error::Network("服务器返回 503".into())), ("连不上 OpenAI:服务器返回 503".into(), false, true));
    }
}
