//! 在线词典和翻译出错时的文字(第 7 阶段 D7;设计文档第 8 节):说清发生了什么,
//! 以及下一步能做什么。纯函数,有单元测试(A-14、A-15)。

use online::Error;
use render::page::NoticeButton;

/// 翻译出错:`engine` 是引擎标签上的名字;`has_other` 表示还有别的可用引擎。
pub(crate) fn translation_notice(engine: &str, e: &Error, has_other: bool) -> (String, NoticeButton) {
    match e {
        Error::NotConfigured => (format!("还没有填写 {engine} 的密钥"), NoticeButton::Settings),
        Error::InvalidKey => (format!("{engine} 的密钥无效,请检查后重新填写"), NoticeButton::Settings),
        Error::QuotaExceeded => {
            let tail = if has_other { "。可以在上方换一个引擎" } else { "" };
            (format!("{engine} 的额度已用完{tail}"), NoticeButton::None)
        }
        Error::Network(reason) => (format!("连不上 {engine}:{reason}"), NoticeButton::Retry),
        Error::Parse(_) => (format!("{engine} 返回的内容无法识别"), NoticeButton::None),
        Error::Blocked => (format!("连不上 {engine}:测试中禁止联网"), NoticeButton::None),
        Error::TooManySegments => ("这段 Markdown 的段落太多,请分成几次翻译".into(), NoticeButton::None),
        Error::Rejected(reason) => (format!("{engine} 拒绝了请求:{reason}"), NoticeButton::None),
        Error::Incomplete | Error::Thinking => (format!("{engine} 的回复不完整"), NoticeButton::Retry),
    }
}

/// 在线词典出错:"该词典暂时不可用"下面的第二行,以及给不给"重试"。
pub(crate) fn online_notice(e: &Error) -> (String, bool) {
    match e {
        Error::Network(reason) => (format!("网络请求失败:{reason}"), true),
        Error::Parse(_) => ("网页结构可能变了,需要更新程序".into(), false),
        Error::Blocked => ("测试中禁止联网".into(), false),
        other => (other.to_string(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage14_a13_ai_errors() {
        let n = |e: Error| translation_notice("DeepL", &e, false);
        assert_eq!(n(Error::Rejected("bad".into())), ("DeepL 拒绝了请求:bad".into(), NoticeButton::None));
        assert_eq!(n(Error::Incomplete), ("DeepL 的回复不完整".into(), NoticeButton::Retry));
    }

    #[test]
    fn a14_translation() {
        let n = |e: Error, other: bool| translation_notice("DeepL", &e, other);
        assert_eq!(n(Error::NotConfigured, true), ("还没有填写 DeepL 的密钥".into(), NoticeButton::Settings));
        assert_eq!(n(Error::InvalidKey, false), ("DeepL 的密钥无效,请检查后重新填写".into(), NoticeButton::Settings));
        assert_eq!(n(Error::QuotaExceeded, false), ("DeepL 的额度已用完".into(), NoticeButton::None));
        assert_eq!(
            n(Error::QuotaExceeded, true),
            ("DeepL 的额度已用完。可以在上方换一个引擎".into(), NoticeButton::None)
        );
        for (reason, text) in [
            ("请求超时", "连不上 DeepL:请求超时"),
            ("连接不上服务器", "连不上 DeepL:连接不上服务器"),
            ("服务器返回 503", "连不上 DeepL:服务器返回 503"),
            ("请求太频繁,稍后再试", "连不上 DeepL:请求太频繁,稍后再试"),
        ] {
            assert_eq!(n(Error::Network(reason.into()), true), (text.into(), NoticeButton::Retry));
        }
        assert_eq!(n(Error::Parse("x".into()), true), ("DeepL 返回的内容无法识别".into(), NoticeButton::None));
    }

    #[test]
    fn a15_online() {
        assert_eq!(online_notice(&Error::Network("请求超时".into())), ("网络请求失败:请求超时".into(), true));
        assert_eq!(online_notice(&Error::Network("服务器返回 500".into())), ("网络请求失败:服务器返回 500".into(), true));
        assert_eq!(online_notice(&Error::Parse("x".into())), ("网页结构可能变了,需要更新程序".into(), false));
        assert_eq!(online_notice(&Error::Blocked), ("测试中禁止联网".into(), false));
    }
}
