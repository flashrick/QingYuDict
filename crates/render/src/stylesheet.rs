//! MDX 的编号样式表。
//!
//! 文件头的 `StyleSheet` 属性按三行一组:编号、开始标记、结束标记。
//! 词条正文里的 `` `编号` `` 表示"从这里起用该编号的样式",
//! 直到下一个编号标记为止。

use std::collections::HashMap;

#[derive(Debug, Default, Clone)]
pub struct StyleSheet {
    styles: HashMap<String, (String, String)>,
}

impl StyleSheet {
    pub fn parse(text: &str) -> Self {
        let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
        let mut styles = HashMap::new();
        for chunk in lines.chunks(3) {
            if let [num, begin, end] = chunk {
                let num = num.trim();
                if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                    styles.insert(num.to_string(), (begin.to_string(), end.to_string()));
                }
            }
        }
        Self { styles }
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// 把正文里的 `` `编号` `` 标记替换成对应的开始、结束标记。
    pub fn apply(&self, text: &str) -> String {
        if self.styles.is_empty() || !text.contains('`') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len() * 2);
        // 当前生效样式的结束标记
        let mut pending_end: Option<&str> = None;
        let mut rest = text;
        while let Some(start) = rest.find('`') {
            let after = &rest[start + 1..];
            let Some(len) = after.find('`') else { break };
            let num = &after[..len];
            let Some((begin, end)) = num
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| self.styles.get(num))
                .flatten()
            else {
                // 不是编号标记,原样保留这个反引号
                out.push_str(&rest[..start + 1]);
                rest = after;
                continue;
            };
            out.push_str(&rest[..start]);
            if let Some(e) = pending_end.take() {
                out.push_str(e);
            }
            out.push_str(begin);
            pending_end = Some(end);
            rest = &after[len + 1..];
        }
        out.push_str(rest);
        if let Some(e) = pending_end {
            out.push_str(e);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitute() {
        let ss = StyleSheet::parse("1\n<b>\n</b>\n2\n<i>\n</i>\r\n");
        assert_eq!(ss.apply("`1`hell`2`noun"), "<b>hell</b><i>noun</i>");
        assert_eq!(ss.apply("plain"), "plain");
        assert_eq!(ss.apply("a `x` b"), "a `x` b");
        assert_eq!(ss.apply("`9`unknown"), "`9`unknown");
    }
}
