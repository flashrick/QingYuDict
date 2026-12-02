//! MCP 的 `inspect_entry`:给代理看词条的结构(第 8 阶段 D8)。
//!
//! 页面里执行固定的 [`script`],它把词条走一遍、回传原始数据;这里整理和截断,
//! 结果有固定上限:提纲最多 [`MAX_DEPTH`] 层、[`MAX_LINES`] 行、每行文字 [`MAX_TEXT`] 个字、
//! 总长 [`MAX_BYTES`] 字节;类名取出现次数最多的 [`MAX_CLASSES`] 个。

use serde::Deserialize;
use serde_json::{Value, json};

pub const MAX_DEPTH: usize = 10;
pub const MAX_LINES: usize = 500;
pub const MAX_TEXT: usize = 40;
pub const MAX_BYTES: usize = 48 * 1024;
pub const MAX_CLASSES: usize = 100;

const SCRIPT: &str = include_str!("inspect.js");

/// 页面里执行的脚本。`dict` 只以数字拼进去。
pub fn script(dict: usize) -> String {
    SCRIPT.replace("__QY_DICT__", &dict.to_string())
}

#[derive(Debug, Deserialize)]
pub struct Raw {
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub sheets: Vec<Sheet>,
    #[serde(default)]
    pub classes: std::collections::BTreeMap<String, u32>,
    /// (深度, "标签.类名#id", 文字)
    #[serde(default)]
    pub nodes: Vec<(usize, String, String)>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct Sheet {
    pub href: String,
    pub rules: i64,
}

/// 把脚本的原始结果整理成回给代理的 JSON。
pub fn summarize(raw: Raw) -> Result<Value, String> {
    if let Some(e) = raw.error {
        return Err(match e.as_str() {
            "no_section" => "这本词典没有查到这个词(结果里没有这一段)".into(),
            "not_loaded" => "这本词典的词条还没有加载完".into(),
            other => format!("读取词条结构失败:{other}"),
        });
    }
    let mut classes: Vec<(String, u32)> = raw.classes.into_iter().collect();
    classes.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let class_total = classes.len();
    classes.truncate(MAX_CLASSES);

    let mut outline = String::new();
    let mut lines = 0;
    let mut truncated = class_total > MAX_CLASSES;
    for (depth, label, text) in &raw.nodes {
        if *depth > MAX_DEPTH {
            truncated = true;
            continue;
        }
        let label: String = label.chars().take(120).collect();
        let text: String = text.chars().take(MAX_TEXT).collect();
        let line = if text.is_empty() {
            format!("{}{label}\n", "  ".repeat(*depth))
        } else {
            format!("{}{label} {text}\n", "  ".repeat(*depth))
        };
        if lines >= MAX_LINES || outline.len() + line.len() > MAX_BYTES {
            truncated = true;
            break;
        }
        outline.push_str(&line);
        lines += 1;
    }
    Ok(json!({
        "stylesheets": raw.sheets,
        "classes": classes.into_iter().map(|(name, count)| json!({ "name": name, "count": count })).collect::<Vec<_>>(),
        "outline": outline,
        "truncated": truncated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-13:2000 个元素、深 20 层的假文档,结果在上限之内。
    #[test]
    fn a13_limits() {
        let nodes: Vec<(usize, String, String)> = (0..2000)
            .map(|i| (i % 21, format!("div.c{}.long-class-name-{i}#id{i}", i % 150), "字".repeat(80)))
            .collect();
        let classes = (0..300).map(|i| (format!("c{i}"), i as u32)).collect();
        let v = summarize(Raw { error: None, sheets: vec![], classes, nodes }).unwrap();
        let outline = v["outline"].as_str().unwrap();
        assert!(outline.lines().count() <= MAX_LINES);
        assert!(outline.len() <= MAX_BYTES);
        for line in outline.lines() {
            let indent = line.len() - line.trim_start().len();
            assert!(indent / 2 <= MAX_DEPTH, "{line}");
            let text = line.trim_start().split_once(' ').map_or("", |x| x.1);
            assert!(text.chars().count() <= MAX_TEXT, "{line}");
        }
        assert_eq!(v["truncated"], true);
        assert_eq!(v["classes"].as_array().unwrap().len(), MAX_CLASSES);
        assert_eq!(v["classes"][0]["name"], "c299");
    }

    #[test]
    fn small_and_errors() {
        let raw: Raw = serde_json::from_value(json!({
            "sheets": [{"href": "/res/0/LM5style.css", "rules": 12}],
            "classes": {"def": 3},
            "nodes": [[0, "body", ""], [1, "span.def", "to move"]]
        }))
        .unwrap();
        let v = summarize(raw).unwrap();
        assert_eq!(v["outline"], "body\n  span.def to move\n");
        assert_eq!(v["truncated"], false);
        assert_eq!(v["stylesheets"][0]["rules"], 12);
        let err: Raw = serde_json::from_value(json!({"error": "no_section"})).unwrap();
        assert!(summarize(err).unwrap_err().contains("没有查到"));
        assert!(script(3).contains("const dict = 3;"));
        assert!(!script(3).contains("__QY_DICT__"));
    }
}
