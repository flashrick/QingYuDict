//! Bing 词典网页的提取规则。所有依赖网页结构的东西都集中在这个文件里。
//!
//! 网页改版时,`tests/bing.rs` 里用保存下来的网页样本做的测试会先失败;
//! 那时只需要改这里的选择器。提取失败只影响 Bing 词典自己。

use scraper::{ElementRef, Html, Selector};

use crate::{Entry, Error, Example, Form, Pron, Sense};

const SITE: &str = "https://www.bing.com";

// ---- 选择器 ----
/// 有结果时的词条区
const ENTRY: &str = "div.qdef";
/// 查不到时的提示区
const NO_RESULT: &str = "div.no_results";
const HEADWORD: &str = "#headword";
/// 美音音标(文字形如 `美 [heˈləʊ]`)及其发音按钮
const PRON_US: &str = ".hd_prUS";
const AUDIO_US: &str = "#bigaud_us";
const PRON_UK: &str = ".hd_pr";
const AUDIO_UK: &str = "#bigaud_uk";
/// 汉英词条的拼音(文字形如 `[nǐ hǎo]`,没有发音按钮)
const PRON_PINYIN: &str = ".hd_tf_lh .hd_p1_1";
/// 发音按钮上放 mp3 地址的属性
const AUDIO_ATTR: &str = "data-mp3link";
/// 释义表;整句查询时词条区里只有词头和例句,没有这张表
const SENSE_LIST: &str = "div.qdef > ul";
/// 释义行:词性 + 释义
const SENSE: &str = "div.qdef > ul > li";
const SENSE_POS: &str = ".pos";
const SENSE_TEXT: &str = ".def";
/// 变形(一般现在时、过去分词……):标签在 span 里,词在紧随其后的 a 里
const FORMS: &str = ".hd_if";
/// 例句
const EXAMPLE: &str = "#sentenceSeg .se_li";
const EXAMPLE_EN: &str = ".sen_en";
const EXAMPLE_ZH: &str = ".sen_cn";

/// 最多取几条例句
const MAX_EXAMPLES: usize = 5;

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("内置选择器有效")
}

fn text(el: ElementRef) -> String {
    let t: String = el.text().collect();
    // 网页里用不换行空格分隔,统一成普通空格
    t.replace('\u{a0}', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_text(root: ElementRef, selector: &str) -> Option<String> {
    root.select(&sel(selector)).next().map(text).filter(|t| !t.is_empty())
}

/// 从 `美 [heˈləʊ]` 这样的文字里取出标签和音标。
fn split_pron(raw: &str) -> Option<(String, String)> {
    let open = raw.find('[')?;
    let close = raw.rfind(']')?;
    let ipa = raw.get(open + 1..close)?.trim();
    (!ipa.is_empty()).then(|| (raw[..open].trim().to_string(), ipa.to_string()))
}

/// 一组音标和发音。有的词(如 `jandal`)只有 `美 `、`英国 ` 两个标签和发音按钮,
/// 没有音标文字:这时音标留空,发音照样保留。音标和发音都没有才算没有。
fn pron(root: ElementRef, text_sel: &str, audio_sel: &str, label: &str) -> Option<Pron> {
    let ipa = first_text(root, text_sel).and_then(|raw| split_pron(&raw)).map(|(_, ipa)| ipa).unwrap_or_default();
    let audio = root
        .select(&sel(audio_sel))
        .next()
        .and_then(|a| a.value().attr(AUDIO_ATTR))
        .filter(|l| !l.is_empty())
        .map(|l| if l.starts_with("http") { l.to_string() } else { format!("{SITE}{l}") });
    (!ipa.is_empty() || audio.is_some()).then(|| Pron { label: label.to_string(), ipa, audio })
}

/// 解析词条页。`Ok(None)` 表示 Bing 明确说没有结果;
/// 既没有词条区也没有"没有结果"的提示,说明网页结构变了,返回解析错误。
pub fn parse(html: &str) -> Result<Option<Entry>, Error> {
    let doc = Html::parse_document(html);
    let root = doc.root_element();

    let Some(entry) = root.select(&sel(ENTRY)).next() else {
        return if root.select(&sel(NO_RESULT)).next().is_some() {
            Ok(None)
        } else {
            Err(Error::Parse("页面里找不到词条区,网页结构可能变了".into()))
        };
    };
    let headword = first_text(entry, HEADWORD).ok_or_else(|| Error::Parse("找不到词头".into()))?;

    // 整句:Bing 只给例句,没有词典释义,当作"没有这个词"
    if root.select(&sel(SENSE_LIST)).next().is_none() {
        return Ok(None);
    }

    let mut prons: Vec<Pron> =
        [pron(entry, PRON_US, AUDIO_US, "美"), pron(entry, PRON_UK, AUDIO_UK, "英")].into_iter().flatten().collect();
    // 英文词条的美、英音标也放在 `.hd_p1_1` 里;只有两者都没有时才是汉英词条的拼音
    if prons.is_empty() {
        prons.extend(pron(entry, PRON_PINYIN, "#none", "拼"));
    }

    let senses: Vec<Sense> = root
        .select(&sel(SENSE))
        .filter_map(|li| {
            let text = first_text(li, SENSE_TEXT)?;
            Some(Sense { pos: first_text(li, SENSE_POS).unwrap_or_default(), text })
        })
        .collect();
    if senses.is_empty() {
        // 有释义表却取不到释义:网页结构变了
        return Err(Error::Parse("找到了词条区,但没有取到释义".into()));
    }

    let mut forms = Vec::new();
    if let Some(block) = entry.select(&sel(FORMS)).next() {
        let mut label = String::new();
        for child in block.children().filter_map(ElementRef::wrap) {
            match child.value().name() {
                // 标签以全角冒号(U+FF1A)结尾
                "span" => label = text(child).trim_end_matches([':', '\u{ff1a}']).to_string(),
                "a" => {
                    let word = text(child);
                    if !word.is_empty() {
                        forms.push(Form { label: std::mem::take(&mut label), word });
                    }
                }
                _ => {}
            }
        }
    }

    let examples = root
        .select(&sel(EXAMPLE))
        .filter_map(|li| Some(Example { en: first_text(li, EXAMPLE_EN)?, zh: first_text(li, EXAMPLE_ZH)? }))
        .take(MAX_EXAMPLES)
        .collect();

    Ok(Some(Entry { headword, prons, senses, forms, examples }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pron_text() {
        assert_eq!(split_pron("美 [heˈləʊ]"), Some(("美".into(), "heˈləʊ".into())));
        assert_eq!(split_pron("英国 [həˈləʊ] "), Some(("英国".into(), "həˈləʊ".into())));
        assert_eq!(split_pron("没有音标"), None);
        assert_eq!(split_pron("美 []"), None);
    }

    #[test]
    fn unknown_page_is_a_parse_error() {
        assert!(matches!(parse("<html><body><p>维护中</p></body></html>"), Err(Error::Parse(_))));
    }
}
