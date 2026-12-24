//! 英文朗读:取词框的翻译状态和翻译页共用。
//!
//! 原文、译文哪边是英文,哪边就有朗读按钮;再点一次停止。发声在 [`platform::speech`]。
//! 用 Windows 自带的语音,或者设置里选用的在线语音([`set_online`]):长文字分段合成,边合成边放。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::{AsyncApp, Context};
use online::tts::{MAX_CHUNK, TtsConfig, split};
use online::translate::{Target, detect};
use ::platform::speech::{self, End};
use serde_json::{Value, json};

/// 选用的在线语音
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OnlineVoice {
    pub config: TtsConfig,
    /// 这一家的名字(出错提示用)
    pub name: &'static str,
}

static ONLINE: Mutex<Option<OnlineVoice>> = Mutex::new(None);

/// 换成用在线语音念;`None` 为 Windows 自带的。从下一段开始用。
pub(crate) fn set_online(voice: Option<OnlineVoice>) {
    *ONLINE.lock().unwrap_or_else(PoisonError::into_inner) = voice;
}

/// 最近合成的音频,重听时不再请求(也不再计费)。只在内存里。
struct Cache(VecDeque<(TtsConfig, String, Vec<u8>)>);

const CACHE_MAX: usize = 24;
static CACHE: Mutex<Cache> = Mutex::new(Cache(VecDeque::new()));

impl Cache {
    fn get(&self, config: &TtsConfig, text: &str) -> Option<Vec<u8>> {
        self.0.iter().find(|(c, t, _)| c == config && t == text).map(|(_, _, b)| b.clone())
    }

    fn put(&mut self, config: &TtsConfig, text: &str, bytes: &[u8]) {
        if self.0.len() == CACHE_MAX {
            self.0.pop_front();
        }
        self.0.push_back((config.clone(), text.to_string(), bytes.to_vec()));
    }
}

/// 一段接一段地合成并交去播放。前一段开始放了才合成下一段:中途停掉时少花钱。
async fn feed(id: u64, voice: OnlineVoice, text: String, store: Arc<crate::store::Store>, cx: &mut AsyncApp) {
    let cache = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    for part in split(&text, MAX_CHUNK) {
        while speech::is_active(id) && speech::has_waiting() {
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        if !speech::is_active(id) {
            return;
        }
        let known = cache().get(&voice.config, &part);
        let bytes = match known {
            Some(b) => b,
            None => {
                let Some(rx) = store.tts(voice.config.clone(), &part, "speak") else {
                    return speech::fail(id, "网络线程没有启动".into());
                };
                match rx.recv().await {
                    Ok(Ok(b)) => {
                        cache().put(&voice.config, &part, &b);
                        b
                    }
                    Ok(Err(e)) => return speech::fail(id, crate::ai_analysis::failure(voice.name, &e).0),
                    Err(_) => return speech::fail(id, "请求被中断".into()),
                }
            }
        };
        speech::add_clip(id, bytes);
    }
    speech::close(id);
}

/// 念的是哪一边
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Source,
    Result,
    /// 设置页的试听
    Sample,
}

impl Part {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Part::Source => "source",
            Part::Result => "result",
            Part::Sample => "sample",
        }
    }

    /// 页面和调试接口能点的两边(没有试听)
    pub(crate) fn from_slug(s: &str) -> Option<Part> {
        match s {
            "source" => Some(Part::Source),
            "result" => Some(Part::Result),
            _ => None,
        }
    }
}

/// 有能念的英文字母(只有数字、标点时 [`detect`] 也算英文)
pub(crate) fn has_letters(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}

/// 这段文字是英文,可以朗读
pub(crate) fn is_english(text: &str) -> bool {
    has_letters(text) && detect(text) == Target::English
}

/// 一个窗口的朗读状态。窗口关掉(丢弃)时停止自己念的那段。
#[derive(Default)]
pub(crate) struct Speaking {
    current: Option<(Part, u64)>,
    /// 最近一次没念成的原因
    error: Option<String>,
    /// 完整念完过几段(调试状态)
    done: u32,
}

impl Speaking {
    pub(crate) fn part(&self) -> Option<Part> {
        self.current.map(|(p, _)| p)
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn clear_error(&mut self) {
        self.error = None;
    }

    pub(crate) fn debug_state(&self) -> Value {
        json!({"part": self.part().map(Part::slug), "error": self.error, "done": self.done})
    }
}

impl Drop for Speaking {
    fn drop(&mut self) {
        if let Some((_, id)) = self.current.take() {
            speech::stop(id);
        }
    }
}

/// 能朗读的窗口
pub(crate) trait Speaker: Sized + 'static {
    fn speaking(&mut self) -> &mut Speaking;
    fn net(&self) -> Arc<crate::store::Store>;
    /// 朗读状态变了:更新按钮
    fn speaking_changed(&mut self, cx: &mut Context<Self>);
}

/// 点朗读按钮:正在念这一边就停止,否则开始念 `text`
pub(crate) fn toggle<T: Speaker>(host: &mut T, part: Part, text: &str, cx: &mut Context<T>) {
    if host.speaking().part() == Some(part) {
        stop(host, None, cx);
        return;
    }
    let (tx, rx) = async_channel::bounded(1);
    let on_end = move |end| {
        let _ = tx.try_send(end);
    };
    let online = ONLINE.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let id = match online {
        None => speech::speak(text, on_end),
        Some(voice) => {
            let id = speech::open(on_end);
            let (text, store) = (text.to_string(), host.net());
            cx.spawn(async move |_, cx| feed(id, voice, text, store, cx).await).detach();
            id
        }
    };
    let s = host.speaking();
    s.current = Some((part, id));
    s.error = None;
    host.speaking_changed(cx);
    cx.spawn(async move |this, cx| {
        let Ok(end) = rx.recv().await else { return };
        let _ = this.update(cx, |this, cx| {
            let s = this.speaking();
            // 已经停掉或换了一段
            if s.current.is_none_or(|(_, c)| c != id) {
                return;
            }
            s.current = None;
            match end {
                End::Done => s.done += 1,
                End::Stopped => {}
                End::NoVoice => s.error = Some("没有英语语音,请在 Windows 设置的\u{201c}语音\u{201d}里添加".into()),
                End::Failed(e) => s.error = Some(format!("朗读失败:{e}")),
            }
            this.speaking_changed(cx);
        });
    })
    .detach();
}

/// 清掉出错提示并停止朗读。`only` 不为空时只停这一边。
pub(crate) fn stop<T: Speaker>(host: &mut T, only: Option<Part>, cx: &mut Context<T>) {
    let s = host.speaking();
    let had_error = s.error.take().is_some();
    let current = if only.is_none() || s.part() == only { s.current.take() } else { None };
    if let Some((_, id)) = current {
        speech::stop(id);
    }
    if had_error || current.is_some() {
        host.speaking_changed(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_only() {
        assert!(is_english("Skills earned upon completion"));
        assert!(!is_english("完成后获得的技能"));
        assert!(!is_english("12,345.67"), "没有字母");
        assert!(!is_english(""));
    }

    #[test]
    fn cache_keeps_recent() {
        let mut c = Cache(VecDeque::new());
        let a = TtsConfig { provider: "azure".into(), ..Default::default() };
        let b = TtsConfig { voice: "en-GB-RyanNeural".into(), ..a.clone() };
        c.put(&a, "hi", b"1");
        assert_eq!(c.get(&a, "hi"), Some(b"1".to_vec()));
        assert_eq!(c.get(&b, "hi"), None, "换了声音要重新合成");
        for i in 0..CACHE_MAX {
            c.put(&b, &i.to_string(), b"2");
        }
        assert_eq!((c.0.len(), c.get(&a, "hi")), (CACHE_MAX, None));
    }

    #[test]
    fn part_slugs() {
        for p in [Part::Source, Part::Result] {
            assert_eq!(Part::from_slug(p.slug()), Some(p));
        }
        assert_eq!(Part::from_slug("x"), None);
    }
}
