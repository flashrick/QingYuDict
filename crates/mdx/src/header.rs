//! 文件头:一段 UTF-16LE 编码的 XML,形如 `<Dictionary Title="..." Encoding="UTF-8" .../>`。

use crate::{Error, Result, format_err};

#[derive(Debug, Clone, Default)]
pub struct Header {
    attrs: Vec<(String, String)>,
}

impl Header {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        let (text, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(bytes);
        let text = text.trim_end_matches('\0');
        let Some(start) = text.find('<') else { return format_err("文件头不是 XML") };
        let mut s = &text[start + 1..];
        // 跳过元素名
        s = s.trim_start_matches(|c: char| !c.is_whitespace() && c != '/' && c != '>');
        let mut attrs = Vec::new();
        loop {
            s = s.trim_start();
            if s.is_empty() || s.starts_with('/') || s.starts_with('>') {
                break;
            }
            let Some(eq) = s.find('=') else { break };
            let name = s[..eq].trim().to_string();
            s = s[eq + 1..].trim_start();
            let Some(q) = s.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                return format_err("文件头属性缺少引号");
            };
            let rest = &s[1..];
            let Some(close) = rest.find(q) else { return format_err("文件头属性缺少结束引号") };
            attrs.push((name, unescape(&rest[..close])));
            s = &rest[close + 1..];
        }
        Ok(Self { attrs })
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn attrs(&self) -> &[(String, String)] {
        &self.attrs
    }

    pub fn title(&self) -> &str {
        self.get("Title").unwrap_or("")
    }

    pub fn version(&self) -> f32 {
        self.get("GeneratedByEngineVersion").and_then(|v| v.trim().parse().ok()).unwrap_or(1.2)
    }

    pub(crate) fn encrypt_flags(&self) -> u32 {
        match self.get("Encrypted").map(str::trim) {
            None | Some("") | Some("No") => 0,
            Some("Yes") => 1,
            Some(v) => v.parse().unwrap_or(0),
        }
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(crate) fn resolve_encoding(label: &str) -> Result<(&'static encoding_rs::Encoding, bool)> {
    let l = label.trim().to_ascii_uppercase();
    let enc = match l.as_str() {
        "" | "UTF-8" | "UTF8" => encoding_rs::UTF_8,
        "UTF-16" | "UTF-16LE" | "UNICODE" => return Ok((encoding_rs::UTF_16LE, true)),
        "GBK" | "GB2312" | "GB18030" | "CP936" => encoding_rs::GB18030,
        _ => encoding_rs::Encoding::for_label(l.as_bytes())
            .ok_or_else(|| Error::UnsupportedEncoding(label.to_string()))?,
    };
    Ok((enc, false))
}
