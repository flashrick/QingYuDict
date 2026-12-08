//! 翻译页的 Markdown(第 13 阶段,验收文档《第13阶段-Markdown翻译》技术要点 2、3)。
//!
//! 都是纯函数,不依赖界面和网络:
//! - 识别:[`is_markdown`]、[`evidence`](按行扫,不建语法树)。
//! - 分段:[`plan`] 把原文分成要翻译的"段"(段落、标题、表格单元格),段里的行内元素
//!   (强调、链接、行内代码……)记成 [`Run`];代码块、HTML、网址等都不成段、原样保留。
//! - 编码、解码:[`encode`] 把一段写成带编号标记的文字(HTML 标签或占位符),[`decode`]
//!   把引擎的译文按编号还原成树并校验;第二级退路的 [`pieces`]。
//! - 组装:[`assemble`] 把译文写回 Markdown;[`check_protected`] 是最后的保险。
//! - 界面用:[`highlight_spans`](输入框着色)、[`display_source`](预览,图片换成链接)、
//!   [`prose`](语言识别只看正文)。

use std::ops::Range;

use markdown::mdast::Node;

// ================================================================ 识别

/// 识别的依据:命中的强特征、弱特征的种类(技术要点 2.2、2.3)。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub strong: Vec<&'static str>,
    pub weak: Vec<&'static str>,
}

impl Evidence {
    /// 强特征至少 1 个,或弱特征至少 2 种(技术要点 2.4)
    pub fn is_markdown(&self) -> bool {
        !self.strong.is_empty() || self.weak.len() >= 2
    }
}

/// 是不是明显的 Markdown(D1)
pub fn is_markdown(text: &str) -> bool {
    evidence(text).is_markdown()
}

/// 行首最多 3 个空格之后的部分;缩进更多时为 `None`
fn after_indent(line: &str) -> Option<&str> {
    let n = line.len() - line.trim_start_matches(' ').len();
    (n <= 3).then(|| &line[n..])
}

/// 围栏的开头:(字符, 个数)
fn fence_open(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == c).count();
    // 反引号围栏的信息串里不能有反引号
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

fn fence_close(line: &str, c: char, n: usize) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|x| x == c) && t.chars().count() >= n
}

fn is_list_item(line: &str) -> bool {
    let t = line.trim_start_matches([' ', '\t']);
    let rest = if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        r
    } else {
        let d = t.chars().take_while(char::is_ascii_digit).count();
        if d == 0 || d > 9 {
            return false;
        }
        match t[d..].strip_prefix(['.', ')']) {
            Some(r) => r,
            None => return false,
        }
    };
    rest.starts_with([' ', '\t']) && !rest.trim().is_empty()
}

fn is_heading(line: &str) -> bool {
    let Some(t) = after_indent(line) else { return false };
    let n = t.chars().take_while(|&c| c == '#').count();
    (1..=6).contains(&n) && t[n..].starts_with([' ', '\t']) && !t[n..].trim().is_empty()
}

fn is_setext_eq(line: &str) -> bool {
    after_indent(line).is_some_and(|t| {
        let t = t.trim_end();
        t.len() >= 3 && t.chars().all(|c| c == '=')
    })
}

fn is_task(line: &str) -> bool {
    let t = line.trim_start_matches([' ', '\t']);
    let Some(r) = t.strip_prefix(['-', '*', '+']) else { return false };
    let Some(r) = r.strip_prefix(' ') else { return false };
    let mut c = r.chars();
    c.next() == Some('[')
        && matches!(c.next(), Some(' ' | 'x' | 'X'))
        && c.next() == Some(']')
        && c.next() == Some(' ')
        && c.next().is_some_and(|x| !x.is_whitespace())
}

fn is_rule(line: &str) -> bool {
    let Some(t) = after_indent(line) else { return false };
    let Some(c) = t.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    t.chars().all(|x| x == c || x == ' ' || x == '\t') && t.chars().filter(|&x| x == c).count() >= 3
}

/// 表格的一行分成几格(去掉首尾的 `|`)
fn table_cells(line: &str) -> usize {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').count()
}

fn is_delimiter_row(line: &str) -> bool {
    let Some(t) = after_indent(line) else { return false };
    let t = t.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let cells: Vec<&str> = t.split('|').collect();
    cells.len() >= 2
        && cells.iter().all(|c| {
            let c = c.trim();
            let c = c.strip_prefix(':').unwrap_or(c);
            let c = c.strip_suffix(':').unwrap_or(c);
            !c.is_empty() && c.chars().all(|x| x == '-')
        })
        && t.chars().filter(|&c| c == '-').count() >= 3
}

/// 链接定义行 `[标签]: 地址` 的标签(小写)
fn definition_label(line: &str) -> Option<String> {
    let t = after_indent(line)?.strip_prefix('[')?;
    let end = t.find("]:")?;
    let label = &t[..end];
    (!label.trim().is_empty() && !t[end + 2..].trim().is_empty()).then(|| label.trim().to_lowercase())
}

/// 一行里的链接、图片(`[文字](地址)`,或有定义的 `[文字][标签]`)
fn has_link(line: &str, labels: &[String]) -> bool {
    let mut i = 0;
    while let Some(p) = line[i..].find('[').map(|p| p + i) {
        i = p + 1;
        let prev = line[..p].chars().next_back();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '\\' || c == ']') {
            continue;
        }
        let Some(close) = line[p + 1..].find(']').map(|c| c + p + 1) else { break };
        if line[p + 1..close].trim().is_empty() {
            continue;
        }
        let rest = &line[close + 1..];
        if let Some(r) = rest.strip_prefix('(') {
            let r = r.trim_start();
            let ok = if let Some(r) = r.strip_prefix('<') {
                r.find('>').is_some_and(|e| r[e + 1..].contains(')'))
            } else {
                let dest_end = r.find([' ', ')']).unwrap_or(r.len());
                let after = &r[dest_end..];
                dest_end > 0
                    && (after.starts_with(')') || (after.starts_with(' ') && after.trim_start().starts_with('"') && after.contains(')')))
            };
            if ok {
                return true;
            }
        } else if let Some(r) = rest.strip_prefix('[')
            && let Some(e) = r.find(']')
        {
            let label = if e == 0 { line[p + 1..close].trim().to_lowercase() } else { r[..e].trim().to_lowercase() };
            if labels.contains(&label) {
                return true;
            }
        }
    }
    false
}

/// 同一行里成对的 `markers`(`**`、`__`、`~~`),中间有字、紧挨标记的里侧不是空白
fn has_strong(line: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| {
        let mut rest = line;
        while let Some(a) = rest.find(m) {
            let after = &rest[a + 2..];
            let Some(b) = after.find(m) else { break };
            let inner = &after[..b];
            if !inner.is_empty()
                && !inner.starts_with(char::is_whitespace)
                && !inner.ends_with(char::is_whitespace)
                && !inner.starts_with(m.chars().next().unwrap_or(' '))
            {
                return true;
            }
            rest = &after[b + 2..];
        }
        false
    })
}

/// 同一行里成对的单个或两个反引号,中间至少一个非空白字符
fn has_code(line: &str) -> bool {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|&&c| c == b'`').count();
            if n <= 2 {
                let start = i + n;
                let mut j = start;
                while j < b.len() {
                    if b[j] == b'`' {
                        let m = b[j..].iter().take_while(|&&c| c == b'`').count();
                        if m == n {
                            if line[start..j].trim().is_empty() {
                                break;
                            }
                            return true;
                        }
                        j += m;
                    } else {
                        j += 1;
                    }
                }
            }
            i += n;
        } else {
            i += 1;
        }
    }
    false
}

/// 识别的依据(技术要点 2)。围栏代码块里的行不参加判断。
pub fn evidence(text: &str) -> Evidence {
    let lines: Vec<&str> = text.trim().split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let mut in_fence = vec![false; lines.len()];
    let mut ev = Evidence::default();
    let strong = |k: &'static str, ev: &mut Evidence| {
        if !ev.strong.contains(&k) {
            ev.strong.push(k);
        }
    };
    // 关上了的围栏
    let mut i = 0;
    while i < lines.len() {
        if let Some((c, n)) = fence_open(lines[i])
            && let Some(j) = (i + 1..lines.len()).find(|&j| fence_close(lines[j], c, n))
        {
            in_fence[i..=j].iter_mut().for_each(|f| *f = true);
            strong("fence", &mut ev);
            i = j + 1;
            continue;
        }
        i += 1;
    }
    let live: Vec<(usize, &str)> = lines.iter().enumerate().filter(|(i, _)| !in_fence[*i]).map(|(i, l)| (i, *l)).collect();
    let nonempty = lines.iter().filter(|l| !l.trim().is_empty()).count();
    let labels: Vec<String> = live.iter().filter_map(|(_, l)| definition_label(l)).collect();
    let next = |i: usize| lines.get(i + 1).filter(|_| !in_fence.get(i + 1).copied().unwrap_or(true)).copied();

    if live.iter().any(|(i, l)| l.contains('|') && table_cells(l) >= 2 && next(*i).is_some_and(|n| is_delimiter_row(n) && table_cells(n) == table_cells(l))) {
        strong("table", &mut ev);
    }
    if live.iter().any(|(_, l)| has_link(l, &labels)) {
        strong("link", &mut ev);
    }
    let headings = live.iter().filter(|(_, l)| is_heading(l)).count();
    if headings > 0 && nonempty >= 2 {
        strong("heading", &mut ev);
    }
    if live.iter().any(|(i, l)| !l.trim().is_empty() && !is_list_item(l) && next(*i).is_some_and(is_setext_eq)) {
        strong("setext", &mut ev);
    }
    if live.iter().any(|(_, l)| is_task(l)) {
        strong("task", &mut ev);
    }
    // 成对的 `**`、`~~` 和行内代码:不当 Markdown 发出去时,引擎会把记号改成引号、
    // 把代码也翻掉(句子里只有一处 `**drip away**` 时译成了"滴滴"),所以单独出现也算。
    // `__` 仍是弱特征:`__init__` 这类写法在普通文字里常见。
    if live.iter().any(|(_, l)| has_strong(l, &["**", "~~"])) {
        strong("strong", &mut ev);
    }
    if live.iter().any(|(_, l)| has_code(l)) {
        strong("code", &mut ev);
    }

    let bold = ev.strong.contains(&"strong");
    let mut weak = |k: &'static str, hit: bool| {
        if hit {
            ev.weak.push(k);
        }
    };
    weak("list", live.iter().filter(|(_, l)| is_list_item(l)).count() >= 2);
    weak("quote", live.iter().any(|(_, l)| after_indent(l).is_some_and(|t| t.starts_with('>'))));
    weak("strong", !bold && live.iter().any(|(_, l)| has_strong(l, &["__"])));
    weak("rule", live.iter().any(|(_, l)| is_rule(l)));
    weak("heading1", headings > 0 && nonempty < 2);
    ev
}

// ================================================================ 解析

fn options() -> markdown::ParseOptions {
    let mut o = markdown::ParseOptions::gfm();
    o.constructs.frontmatter = true;
    o.constructs.math_flow = false;
    o.constructs.math_text = false;
    o
}

/// 解析成语法树(位置是字节,X4)。不会失败:Markdown 没有语法错误;万一失败给一个空的根。
pub fn parse(text: &str) -> Node {
    markdown::to_mdast(text, &options()).unwrap_or(Node::Root(markdown::mdast::Root { children: vec![], position: None }))
}

fn span(n: &Node) -> Range<usize> {
    n.position().map_or(0..0, |p| p.start.offset..p.end.offset)
}

// ================================================================ 分段

/// 段的种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegKind {
    Paragraph,
    Heading(u8),
    TableCell,
}

/// 成对的行内元素
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairKind {
    Strong,
    Emph,
    Delete,
    Link,
    Image,
}

impl PairKind {
    fn tag(self) -> &'static str {
        match self {
            PairKind::Strong => "b",
            PairKind::Emph => "i",
            PairKind::Delete => "s",
            PairKind::Link => "a",
            PairKind::Image => "span",
        }
    }
    fn is_emphasis(self) -> bool {
        matches!(self, PairKind::Strong | PairKind::Emph | PairKind::Delete)
    }
}

/// 段里的一节
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    /// 要翻译的文字(已去掉转义,软换行并成空格)
    Text(String),
    /// 原样保留的:行内代码、自动链接、裸网址、行内 HTML、脚注引用。`label` 是给引擎看的内容
    Atom { id: u32, src: Range<usize>, label: String },
    /// 硬换行:原样(含下一行行首的容器前缀)
    Break { id: u32, src: Range<usize> },
    /// 强调、加粗、删除线、链接、图片:开、关两截原样放回,中间翻译
    Pair { id: u32, kind: PairKind, open: Range<usize>, close: Range<usize>, children: Vec<Run> },
}

/// 一段
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub kind: SegKind,
    /// 在原文里要换掉的字节范围(段的行内内容)
    pub range: Range<usize>,
    pub runs: Vec<Run>,
}

impl Segment {
    /// 段里所有编号:(编号, 是不是成对的)
    fn ids(&self) -> Vec<(u32, Option<PairKind>)> {
        fn go(runs: &[Run], out: &mut Vec<(u32, Option<PairKind>)>) {
            for r in runs {
                match r {
                    Run::Text(_) => {}
                    Run::Atom { id, .. } | Run::Break { id, .. } => out.push((*id, None)),
                    Run::Pair { id, kind, children, .. } => {
                        out.push((*id, Some(*kind)));
                        go(children, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        go(&self.runs, &mut out);
        out
    }

    /// 段里要翻译的文字连起来(语言识别、调试用)
    pub fn text(&self) -> String {
        fn go(runs: &[Run], out: &mut String) {
            for r in runs {
                match r {
                    Run::Text(t) => out.push_str(t),
                    Run::Pair { children, .. } => go(children, out),
                    _ => out.push(' '),
                }
            }
        }
        let mut s = String::new();
        go(&self.runs, &mut s);
        s
    }

    fn src_of(&self, plan: &Plan, id: u32) -> Option<String> {
        fn go(runs: &[Run], id: u32, src: &str) -> Option<String> {
            runs.iter().find_map(|r| match r {
                Run::Atom { id: i, src: s, .. } | Run::Break { id: i, src: s } if *i == id => Some(src[s.clone()].to_string()),
                Run::Pair { children, .. } => go(children, id, src),
                _ => None,
            })
        }
        go(&self.runs, id, &plan.source)
    }

    fn pair_of(&self, id: u32) -> Option<(PairKind, Range<usize>, Range<usize>)> {
        fn go(runs: &[Run], id: u32) -> Option<(PairKind, Range<usize>, Range<usize>)> {
            runs.iter().find_map(|r| match r {
                Run::Pair { id: i, kind, open, close, .. } if *i == id => Some((*kind, open.clone(), close.clone())),
                Run::Pair { children, .. } => go(children, id),
                _ => None,
            })
        }
        go(&self.runs, id)
    }
}

/// 分段的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub source: String,
    pub segments: Vec<Segment>,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF)
        || matches!(c, '，' | '。' | '！' | '？' | '；' | '：' | '、' | '“' | '”' | '‘' | '’' | '（' | '）' | '《' | '》' | '【' | '】' | '「' | '」')
}

/// 软换行并成一个空格;两边都是汉字时直接相连(技术要点 3.1)
fn join_soft(s: &str) -> String {
    if !s.contains('\n') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() && (c == '\n' || chars.peek().is_some_and(|n| n.is_whitespace())) {
            // 一串空白里有换行:整串换成一个空格或不要
            let mut ws = String::from(c);
            while let Some(&n) = chars.peek() {
                if !n.is_whitespace() {
                    break;
                }
                ws.push(n);
                chars.next();
            }
            if ws.contains('\n') {
                let prev = out.chars().next_back();
                let next = chars.peek().copied();
                if !(prev.is_some_and(is_cjk) && next.is_some_and(is_cjk)) {
                    out.push(' ');
                }
            } else {
                out.push_str(&ws);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 图片 `![说明](…)` 的说明在原文里结束的位置(`]` 的位置)
fn image_alt_end(src: &str, range: &Range<usize>) -> Option<usize> {
    let s = &src[range.clone()];
    if !s.starts_with("![") {
        return None;
    }
    let mut depth = 0i32;
    let mut esc = false;
    for (i, c) in s.char_indices().skip(2) {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '[' => depth += 1,
            ']' if depth == 0 => return Some(range.start + i),
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

struct Builder<'a> {
    src: &'a str,
    next_id: u32,
}

impl Builder<'_> {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn inline(&mut self, children: &[Node]) -> Vec<Run> {
        let mut out: Vec<Run> = Vec::new();
        let push_text = |out: &mut Vec<Run>, t: String| {
            if let Some(Run::Text(prev)) = out.last_mut() {
                prev.push_str(&t);
            } else {
                out.push(Run::Text(t));
            }
        };
        for (i, n) in children.iter().enumerate() {
            let r = span(n);
            match n {
                Node::Text(t) => push_text(&mut out, join_soft(&t.value)),
                Node::Break(_) => {
                    let end = children.get(i + 1).map_or(r.end, |n| span(n).start);
                    out.push(Run::Break { id: self.id(), src: r.start..end });
                }
                Node::Strong(_) | Node::Emphasis(_) | Node::Delete(_) | Node::Link(_) | Node::LinkReference(_) => {
                    let kids = n.children().map(Vec::as_slice).unwrap_or(&[]);
                    let kind = match n {
                        Node::Strong(_) => PairKind::Strong,
                        Node::Emphasis(_) => PairKind::Emph,
                        Node::Delete(_) => PairKind::Delete,
                        _ => PairKind::Link,
                    };
                    // 自动链接、裸网址:原样
                    let bracketed = kind != PairKind::Link || self.src[r.clone()].starts_with('[');
                    if kids.is_empty() || !bracketed {
                        let label = self.src[r.clone()].to_string();
                        out.push(Run::Atom { id: self.id(), src: r, label });
                        continue;
                    }
                    let (first, last) = (span(&kids[0]).start, span(&kids[kids.len() - 1]).end);
                    let id = self.id();
                    let children = self.inline(kids);
                    out.push(Run::Pair { id, kind, open: r.start..first, close: last..r.end, children });
                }
                Node::Image(_) | Node::ImageReference(_) => {
                    let alt = match n {
                        Node::Image(i) => i.alt.clone(),
                        Node::ImageReference(i) => i.alt.clone(),
                        _ => String::new(),
                    };
                    match image_alt_end(self.src, &r) {
                        Some(e) if alt.chars().any(char::is_alphabetic) => {
                            let id = self.id();
                            out.push(Run::Pair {
                                id,
                                kind: PairKind::Image,
                                open: r.start..r.start + 2,
                                close: e..r.end,
                                children: vec![Run::Text(join_soft(&alt))],
                            });
                        }
                        _ => {
                            let label = self.src[r.clone()].to_string();
                            out.push(Run::Atom { id: self.id(), src: r, label });
                        }
                    }
                }
                Node::InlineCode(c) => out.push(Run::Atom { id: self.id(), src: r, label: c.value.clone() }),
                _ => {
                    let label = self.src[r.clone()].to_string();
                    out.push(Run::Atom { id: self.id(), src: r, label });
                }
            }
        }
        out
    }
}

fn has_letters(runs: &[Run]) -> bool {
    runs.iter().any(|r| match r {
        Run::Text(t) => t.chars().any(char::is_alphabetic),
        Run::Pair { children, .. } => has_letters(children),
        _ => false,
    })
}

fn collect_segments(n: &Node, src: &str, out: &mut Vec<Segment>) {
    let kind = match n {
        Node::Paragraph(_) => Some(SegKind::Paragraph),
        Node::Heading(h) => Some(SegKind::Heading(h.depth)),
        Node::TableCell(_) => Some(SegKind::TableCell),
        _ => None,
    };
    let kids = n.children().map(Vec::as_slice).unwrap_or(&[]);
    if let Some(kind) = kind {
        if kids.is_empty() {
            return;
        }
        let range = span(&kids[0]).start..span(&kids[kids.len() - 1]).end;
        let runs = Builder { src, next_id: 0 }.inline(kids);
        if has_letters(&runs) {
            out.push(Segment { kind, range, runs });
        }
        return;
    }
    match n {
        Node::Root(_)
        | Node::Blockquote(_)
        | Node::List(_)
        | Node::ListItem(_)
        | Node::FootnoteDefinition(_)
        | Node::Table(_)
        | Node::TableRow(_) => kids.iter().for_each(|k| collect_segments(k, src, out)),
        _ => {}
    }
}

/// 分段(技术要点 3.1)
pub fn plan(text: &str) -> Plan {
    let tree = parse(text);
    let mut segments = Vec::new();
    collect_segments(&tree, text, &mut segments);
    Plan { source: text.to_string(), segments }
}

/// 语言识别用的正文:各段要翻译的文字,按段换行连起来(D15)
pub fn prose(text: &str) -> String {
    plan(text).segments.iter().map(Segment::text).collect::<Vec<_>>().join("\n")
}

// ================================================================ 编码

/// 行内格式的标记方式(D11)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Markup {
    /// 纯文字(第二级退路、纯文字原文)
    Plain,
    /// HTML 标签:Azure、Google、DeepL
    Html,
    /// `{{1}}…{{/1}}` 占位符:有道
    Placeholder,
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 把一段写成带编号标记的文字(技术要点 3.2)。占位符方式下段里本来就有 `{{`、`}}` 时
/// 不能编码,返回 `None`(直接走第二级)。
pub fn encode(seg: &Segment, markup: Markup) -> Option<String> {
    fn go(runs: &[Run], markup: Markup, out: &mut String) -> bool {
        for r in runs {
            match (r, markup) {
                (Run::Text(t), Markup::Html) => out.push_str(&escape_html(t)),
                (Run::Text(t), _) => {
                    if markup == Markup::Placeholder && (t.contains("{{") || t.contains("}}") || t.contains('｛') || t.contains('｝')) {
                        return false;
                    }
                    out.push_str(t)
                }
                (Run::Atom { id, label, .. }, Markup::Html) => out.push_str(&format!(
                    "<code id=\"{id}\" translate=\"no\" class=\"notranslate\">{}</code>",
                    escape_html(label)
                )),
                (Run::Break { id, .. }, Markup::Html) => out.push_str(&format!("<br id=\"{id}\">")),
                (Run::Atom { id, .. } | Run::Break { id, .. }, _) => out.push_str(&format!("{{{{{id}}}}}")),
                (Run::Pair { id, kind, children, .. }, Markup::Html) => {
                    out.push_str(&format!("<{} id=\"{id}\">", kind.tag()));
                    if !go(children, markup, out) {
                        return false;
                    }
                    out.push_str(&format!("</{}>", kind.tag()));
                }
                (Run::Pair { id, children, .. }, _) => {
                    out.push_str(&format!("{{{{{id}}}}}"));
                    if !go(children, markup, out) {
                        return false;
                    }
                    out.push_str(&format!("{{{{/{id}}}}}"));
                }
            }
        }
        true
    }
    let mut out = String::new();
    go(&seg.runs, markup, &mut out).then_some(out)
}

// ================================================================ 解码

/// 解码后的一节
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Text(String),
    /// 原样放回的元素(行内代码、硬换行……)
    Keep(u32),
    Pair(u32, Vec<Out>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Text(String),
    Open(u32),
    Close(u32),
    /// HTML 的关标签:不带编号,按标签名对
    CloseTag(String),
    Atom(u32),
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        let end = tail.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &tail[1..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
                _ if name.starts_with('#') => name[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// HTML 标签里的 `id` 值
fn attr_id(attrs: &str) -> Option<u32> {
    let lower = attrs.to_ascii_lowercase();
    let mut from = 0;
    while let Some(p) = lower[from..].find("id").map(|p| p + from) {
        from = p + 2;
        let before_ok = p == 0 || lower.as_bytes()[p - 1].is_ascii_whitespace();
        let rest = attrs[p + 2..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let v = rest[1..].trim_start();
        let v = v.trim_start_matches(['"', '\'']);
        let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
        return digits.parse().ok();
    }
    None
}

/// HTML 方式的切词
fn tokens_html(s: &str) -> Option<Vec<Tok>> {
    let mut toks = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    let flush = |text: &mut String, toks: &mut Vec<Tok>| {
        if !text.is_empty() {
            toks.push(Tok::Text(decode_entities(text)));
            text.clear();
        }
    };
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with('<') && rest[1..].trim_start_matches(' ').starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') {
            let end = rest.find('>')?;
            let inner = &rest[1..end];
            let closing = inner.starts_with('/');
            let inner = inner.trim_start_matches('/').trim();
            let name_len = inner.chars().take_while(char::is_ascii_alphanumeric).count();
            let name = inner[..name_len].to_ascii_lowercase();
            let attrs = inner[name_len..].trim_end_matches('/');
            if !matches!(name.as_str(), "b" | "i" | "s" | "a" | "span" | "code" | "br") {
                return None;
            }
            flush(&mut text, &mut toks);
            match (name.as_str(), closing) {
                ("br", _) => toks.push(Tok::Atom(attr_id(attrs)?)),
                ("code", false) => {
                    // 内容不看:跳到 </code>
                    let id = attr_id(attrs)?;
                    let after = &rest[end + 1..];
                    let close = after.to_ascii_lowercase().find("</code")?;
                    let close_end = after[close..].find('>')? + close + 1;
                    toks.push(Tok::Atom(id));
                    i += end + 1 + close_end;
                    continue;
                }
                ("code", true) => return None,
                (_, false) => toks.push(Tok::Open(attr_id(attrs)?)),
                (_, true) => toks.push(Tok::CloseTag(name)),
            }
            i += end + 1;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            text.push(c);
            i += c.len_utf8();
        }
    }
    flush(&mut text, &mut toks);
    Some(toks)
}

/// 占位符方式的切词:`[{｛]\s*[{｛]\s*(/?)\s*(\d+)\s*[}｝]\s*[}｝]`
fn tokens_placeholder(s: &str, pairs: &[u32]) -> Option<Vec<Tok>> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut toks = Vec::new();
    let mut text = String::new();
    let mut k = 0;
    let open_brace = |c: char| c == '{' || c == '｛';
    let close_brace = |c: char| c == '}' || c == '｝';
    while k < chars.len() {
        let try_match = || -> Option<(bool, u32, usize)> {
            let mut j = k;
            let skip_ws = |j: &mut usize| {
                while *j < chars.len() && chars[*j].1.is_whitespace() {
                    *j += 1;
                }
            };
            if !open_brace(chars.get(j)?.1) {
                return None;
            }
            j += 1;
            skip_ws(&mut j);
            if !open_brace(chars.get(j)?.1) {
                return None;
            }
            j += 1;
            skip_ws(&mut j);
            let slash = chars.get(j)?.1 == '/';
            if slash {
                j += 1;
                skip_ws(&mut j);
            }
            let start = j;
            while j < chars.len() && chars[j].1.is_ascii_digit() {
                j += 1;
            }
            if j == start {
                return None;
            }
            let num: String = chars[start..j].iter().map(|c| c.1).collect();
            skip_ws(&mut j);
            if !close_brace(chars.get(j)?.1) {
                return None;
            }
            j += 1;
            skip_ws(&mut j);
            if !close_brace(chars.get(j)?.1) {
                return None;
            }
            Some((slash, num.parse().ok()?, j + 1))
        };
        if let Some((slash, id, next)) = try_match() {
            if !text.is_empty() {
                toks.push(Tok::Text(std::mem::take(&mut text)));
            }
            toks.push(if slash {
                Tok::Close(id)
            } else if pairs.contains(&id) {
                Tok::Open(id)
            } else {
                Tok::Atom(id)
            });
            k = next;
        } else {
            text.push(chars[k].1);
            k += 1;
        }
    }
    if !text.is_empty() {
        toks.push(Tok::Text(text));
    }
    Some(toks)
}

/// 译成中文时,去掉成对标记两边紧挨着汉字的 ASCII 空格(技术要点 3.4)
fn trim_cjk_spaces(toks: &mut [Tok]) {
    for k in 0..toks.len() {
        let Tok::Text(t) = &toks[k] else { continue };
        let mut t = t.clone();
        let tag_before = k > 0 && matches!(toks[k - 1], Tok::Open(_) | Tok::Close(_) | Tok::CloseTag(_));
        let tag_after = matches!(toks.get(k + 1), Some(Tok::Open(_) | Tok::Close(_) | Tok::CloseTag(_)));
        if tag_after {
            let trimmed = t.trim_end_matches(' ');
            let next_char = toks[k + 1..].iter().find_map(|x| match x {
                Tok::Text(s) => s.trim_start_matches(' ').chars().next(),
                _ => None,
            });
            if trimmed.len() < t.len() && (trimmed.chars().next_back().is_some_and(is_cjk) || next_char.is_some_and(is_cjk)) {
                t.truncate(trimmed.len());
            }
        }
        if tag_before {
            let trimmed = t.trim_start_matches(' ');
            let prev_char = toks[..k].iter().rev().find_map(|x| match x {
                Tok::Text(s) => s.trim_end_matches(' ').chars().next_back(),
                _ => None,
            });
            if trimmed.len() < t.len() && (trimmed.chars().next().is_some_and(is_cjk) || prev_char.is_some_and(is_cjk)) {
                t = trimmed.to_string();
            }
        }
        toks[k] = Tok::Text(t);
    }
}

/// 解码失败的原因(只用于测试和日志)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    Empty,
    BadMarkup,
    Unknown(u32),
    Missing(u32),
    Duplicate(u32),
    Unbalanced,
    EmptyLink(u32),
}

/// 按编号还原成树并校验(技术要点 3.4)。`to_zh` 为真时去掉标记两边多余的空格。
pub fn decode(seg: &Segment, s: &str, markup: Markup, to_zh: bool) -> Result<Vec<Out>, DecodeError> {
    if s.trim().is_empty() {
        return Err(DecodeError::Empty);
    }
    let ids = seg.ids();
    let pairs: Vec<u32> = ids.iter().filter(|(_, k)| k.is_some()).map(|(i, _)| *i).collect();
    let mut toks = match markup {
        Markup::Html => tokens_html(s).ok_or(DecodeError::BadMarkup)?,
        Markup::Placeholder => tokens_placeholder(s, &pairs).ok_or(DecodeError::BadMarkup)?,
        Markup::Plain => vec![Tok::Text(s.to_string())],
    };
    if to_zh {
        trim_cjk_spaces(&mut toks);
    }
    // 建树:栈里是 (编号, 子节点)
    let mut stack: Vec<(u32, Vec<Out>)> = vec![(0, Vec::new())];
    let mut seen: Vec<u32> = Vec::new();
    let mark = |id: u32, seen: &mut Vec<u32>| -> Result<(), DecodeError> {
        if !ids.iter().any(|(i, _)| *i == id) {
            return Err(DecodeError::Unknown(id));
        }
        if seen.contains(&id) {
            return Err(DecodeError::Duplicate(id));
        }
        seen.push(id);
        Ok(())
    };
    for t in toks {
        match t.clone() {
            Tok::Text(x) => {
                let top = &mut stack.last_mut().ok_or(DecodeError::Unbalanced)?.1;
                if let Some(Out::Text(prev)) = top.last_mut() {
                    prev.push_str(&x);
                } else {
                    top.push(Out::Text(x));
                }
            }
            Tok::Atom(id) => {
                mark(id, &mut seen)?;
                if pairs.contains(&id) {
                    return Err(DecodeError::BadMarkup);
                }
                stack.last_mut().ok_or(DecodeError::Unbalanced)?.1.push(Out::Keep(id));
            }
            Tok::Open(id) => {
                mark(id, &mut seen)?;
                if !pairs.contains(&id) {
                    return Err(DecodeError::BadMarkup);
                }
                stack.push((id, Vec::new()));
            }
            Tok::Close(_) | Tok::CloseTag(_) => {
                let (open, kids) = stack.pop().ok_or(DecodeError::Unbalanced)?;
                // 关的必须是最近开的那个:占位符按编号,HTML 按标签名
                let matches = match &t {
                    Tok::Close(id) => *id == open,
                    Tok::CloseTag(name) => seg.pair_of(open).is_some_and(|p| p.0.tag() == name),
                    _ => false,
                };
                if open == 0 || !matches {
                    return Err(DecodeError::Unbalanced);
                }
                stack.last_mut().ok_or(DecodeError::Unbalanced)?.1.push(Out::Pair(open, kids));
            }
        }
    }
    if stack.len() != 1 {
        return Err(DecodeError::Unbalanced);
    }
    if let Some((id, _)) = ids.iter().find(|(i, _)| !seen.contains(i)) {
        return Err(DecodeError::Missing(*id));
    }
    let root = stack.pop().map(|s| s.1).unwrap_or_default();
    // 链接、图片里的文字不能空;强调里空了就去掉这处强调
    fn check(seg: &Segment, outs: Vec<Out>) -> Result<Vec<Out>, DecodeError> {
        let mut res = Vec::new();
        for o in outs {
            match o {
                Out::Pair(id, kids) => {
                    let kids = check(seg, kids)?;
                    let empty = !kids.iter().any(|k| match k {
                        Out::Text(t) => !t.trim().is_empty(),
                        _ => true,
                    });
                    let kind = seg.pair_of(id).map(|p| p.0);
                    if empty {
                        if kind.is_some_and(PairKind::is_emphasis) {
                            res.extend(kids);
                            continue;
                        }
                        return Err(DecodeError::EmptyLink(id));
                    }
                    res.push(Out::Pair(id, kids));
                }
                o => res.push(o),
            }
        }
        Ok(res)
    }
    check(seg, root)
}

/// 原文的结构原样当作"译文"(第三级退路:保留原文)
pub fn original(seg: &Segment) -> Vec<Out> {
    fn go(runs: &[Run]) -> Vec<Out> {
        runs.iter()
            .map(|r| match r {
                Run::Text(t) => Out::Text(t.clone()),
                Run::Atom { id, .. } | Run::Break { id, .. } => Out::Keep(*id),
                Run::Pair { id, children, .. } => Out::Pair(*id, go(children)),
            })
            .collect()
    }
    go(&seg.runs)
}

// ================================================================ 第二级退路

/// 第二级:段里每一节文字各成一小段(只取有字母的),去掉首尾空白(技术要点 3.5)。
/// 返回 (这一节在 [`original`] 的树里按先后的序号, 要翻译的文字)。
pub fn pieces(seg: &Segment) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut k = 0;
    fn go(outs: &[Out], k: &mut usize, out: &mut Vec<(usize, String)>) {
        for o in outs {
            match o {
                Out::Text(t) => {
                    if t.chars().any(char::is_alphabetic) {
                        out.push((*k, t.trim().to_string()));
                    }
                    *k += 1;
                }
                Out::Pair(_, kids) => go(kids, k, out),
                Out::Keep(_) => {}
            }
        }
    }
    go(&original(seg), &mut k, &mut out);
    out
}

/// 把第二级的译文放回原来的结构;`done` 是 (序号, 译文),没有的保留原文。
/// 小段原来首尾的空白照原样补回(译成中文时,译文那一端是汉字才去掉)。
pub fn with_pieces(seg: &Segment, done: &[(usize, String)], to_zh: bool) -> Vec<Out> {
    fn go(outs: Vec<Out>, k: &mut usize, done: &[(usize, String)], to_zh: bool) -> Vec<Out> {
        outs.into_iter()
            .map(|o| match o {
                Out::Text(t) => {
                    let i = *k;
                    *k += 1;
                    match done.iter().find(|(j, _)| *j == i) {
                        Some((_, tr)) => {
                            let lead = &t[..t.len() - t.trim_start().len()];
                            let trail = &t[t.trim_end().len()..];
                            // 译成中文时,只去掉挨着汉字的那一边的空格;挨着英文词、数字的照留
                            let tr = tr.trim();
                            let lead = if to_zh && tr.chars().next().is_some_and(is_cjk) { "" } else { lead };
                            let trail = if to_zh && tr.chars().last().is_some_and(is_cjk) { "" } else { trail };
                            Out::Text(format!("{lead}{tr}{trail}"))
                        }
                        None => Out::Text(t),
                    }
                }
                Out::Pair(id, kids) => Out::Pair(id, go(kids, k, done, to_zh)),
                o => o,
            })
            .collect()
    }
    let mut k = 0;
    go(original(seg), &mut k, done, to_zh)
}

// ================================================================ 组装

/// 译文里的 Markdown 字符转义(技术要点 3.6)
fn escape_md(s: &str, cell: bool) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '~' => {
                out.push('\\');
                out.push(c);
            }
            '|' if cell => out.push_str("\\|"),
            '\n' | '\r' => out.push(' '),
            '&' => {
                // 后面像实体时写成 &amp;
                let rest: String = chars[i + 1..].iter().take(10).collect();
                let looks = rest.find(';').is_some_and(|e| e > 0 && rest[..e].chars().all(|c| c.is_ascii_alphanumeric() || c == '#'));
                out.push_str(if looks { "&amp;" } else { "&" });
            }
            _ => out.push(c),
        }
    }
    out
}

/// 段首会被当成块标记的写法要转义
fn escape_line_start(s: String) -> String {
    let t = s.as_str();
    if t.starts_with('#') || t.starts_with('=') {
        return format!("\\{t}");
    }
    if t.starts_with("- ") || t.starts_with("+ ") {
        return format!("\\{t}");
    }
    let d = t.chars().take_while(char::is_ascii_digit).count();
    if d > 0 && (t[d..].starts_with(". ") || t[d..].starts_with(") ")) {
        return format!("{}\\{}", &t[..d], &t[d..]);
    }
    s
}

/// 裸网址(GFM 的扩展自动链接):前后要有空白,不然译文会粘进网址、或网址不再是链接
fn is_bare_url(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("www.")
}

/// 写在裸网址后面的记号:下一节紧挨着时先隔一个空格,写完一段后去掉
const AFTER_URL: char = '\u{1}';

/// 强调的写法:0 照常;1 标记外侧加空格;2 去掉强调
fn write_outs(seg: &Segment, plan: &Plan, outs: &[Out], mode: u8, out: &mut String) {
    for o in outs {
        let after_url = out.ends_with(AFTER_URL);
        if after_url {
            out.pop();
        }
        match o {
            Out::Text(t) => {
                let t = escape_md(t, seg.kind == SegKind::TableCell);
                if after_url && !t.is_empty() && !t.starts_with(char::is_whitespace) {
                    out.push(' ');
                }
                out.push_str(&t);
            }
            Out::Keep(id) => {
                let src = seg.src_of(plan, *id).unwrap_or_default();
                if is_bare_url(&src) {
                    if !out.is_empty() && !out.ends_with(|c: char| c.is_whitespace() || "*_~(".contains(c)) {
                        out.push(' ');
                    }
                    out.push_str(&src);
                    out.push(AFTER_URL);
                } else {
                    out.push_str(&src);
                }
            }
            Out::Pair(id, kids) => {
                let Some((kind, open, close)) = seg.pair_of(*id) else { continue };
                if kind.is_emphasis() && mode == 2 {
                    write_outs(seg, plan, kids, mode, out);
                    continue;
                }
                let mut inner = String::new();
                write_outs(seg, plan, kids, mode, &mut inner);
                let inner = inner.replace(AFTER_URL, "");
                // 首尾的空白移到标记外面
                let lead = inner.len() - inner.trim_start().len();
                let trail = inner.trim_end().len();
                let (l, mid, r) = (&inner[..lead], &inner[lead..trail], &inner[trail..]);
                let space = kind.is_emphasis() && mode == 1;
                out.push_str(l);
                if space && !out.is_empty() && !out.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
                out.push_str(&plan.source[open]);
                out.push_str(mid);
                out.push_str(&plan.source[close]);
                if space {
                    out.push(' ');
                }
                out.push_str(r);
            }
        }
    }
}

fn count_emphasis(n: &Node) -> usize {
    let own = usize::from(matches!(n, Node::Strong(_) | Node::Emphasis(_) | Node::Delete(_)));
    own + n.children().map_or(0, |k| k.iter().map(count_emphasis).sum())
}

fn expected_emphasis(seg: &Segment, outs: &[Out]) -> usize {
    outs.iter()
        .map(|o| match o {
            Out::Pair(id, kids) => {
                usize::from(seg.pair_of(*id).is_some_and(|p| p.0.is_emphasis())) + expected_emphasis(seg, kids)
            }
            _ => 0,
        })
        .sum()
}

/// 写好一段:强调对不上时先在标记外侧加空格,还不行就去掉强调(技术要点 3.6)
pub fn write_segment(plan: &Plan, seg: &Segment, outs: &[Out]) -> String {
    let want = expected_emphasis(seg, outs);
    let mut last = String::new();
    for mode in 0..3u8 {
        let mut s = String::new();
        write_outs(seg, plan, outs, mode, &mut s);
        let s = s.replace(AFTER_URL, "");
        let s = s.trim().to_string();
        let s = if seg.kind == SegKind::Paragraph { escape_line_start(s) } else { s };
        if want == 0 || mode == 2 || count_emphasis(&parse(&s)) >= want {
            return s;
        }
        last = s;
    }
    last
}

/// 把各段的译文换进原文(从后往前)
pub fn assemble(plan: &Plan, outcomes: &[Vec<Out>]) -> String {
    let mut s = plan.source.clone();
    for (seg, outs) in plan.segments.iter().zip(outcomes).rev() {
        s.replace_range(seg.range.clone(), &write_segment(plan, seg, outs));
    }
    s
}

/// 受保护的部分:代码块(内容和信息串)、行内代码、链接和图片的地址与标题、HTML、YAML、定义行
pub fn protected(text: &str) -> Vec<String> {
    fn go(n: &Node, out: &mut Vec<String>) {
        match n {
            Node::Code(c) => out.push(format!("code:{}:{}:{}", c.lang.as_deref().unwrap_or(""), c.meta.as_deref().unwrap_or(""), c.value)),
            Node::InlineCode(c) => out.push(format!("inline:{}", c.value)),
            Node::Link(l) => out.push(format!("link:{}:{}", l.url, l.title.as_deref().unwrap_or(""))),
            Node::Image(i) => out.push(format!("image:{}:{}", i.url, i.title.as_deref().unwrap_or(""))),
            Node::Html(h) => out.push(format!("html:{}", h.value)),
            Node::Yaml(y) => out.push(format!("yaml:{}", y.value)),
            Node::Definition(d) => out.push(format!("def:{}:{}", d.url, d.title.as_deref().unwrap_or(""))),
            _ => {}
        }
        if let Some(k) = n.children() {
            k.iter().for_each(|k| go(k, out));
        }
    }
    let mut out = Vec::new();
    go(&parse(text), &mut out);
    out
}

/// 最后的检查:组装好的全文里受保护的部分与原文逐项相同。按多重集合比:
/// 引擎可以把一句里的两个链接换个先后(不算失败,技术要点 3.4),个数和内容不能变。
pub fn check_protected(plan: &Plan, result: &str) -> bool {
    let (mut a, mut b) = (protected(&plan.source), protected(result));
    a.sort();
    b.sort();
    a == b
}

// ================================================================ 界面用

/// 输入框着色的种类(技术要点 4.2)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Span {
    HeadingMark,
    Heading,
    ListMark,
    QuoteMark,
    Quote,
    EmphMark,
    Strong,
    Emph,
    Delete,
    Code,
    LinkText,
    LinkDest,
    TableMark,
    Rule,
    Html,
}

impl Span {
    pub fn slug(self) -> &'static str {
        match self {
            Span::HeadingMark => "heading_mark",
            Span::Heading => "heading",
            Span::ListMark => "list_mark",
            Span::QuoteMark => "quote_mark",
            Span::Quote => "quote",
            Span::EmphMark => "emph_mark",
            Span::Strong => "strong",
            Span::Emph => "emph",
            Span::Delete => "delete",
            Span::Code => "code",
            Span::LinkText => "link_text",
            Span::LinkDest => "link_dest",
            Span::TableMark => "table_mark",
            Span::Rule => "rule",
            Span::Html => "html",
        }
    }
}

fn spans_of(n: &Node, src: &str, out: &mut Vec<(Range<usize>, Span)>) {
    let r = span(n);
    let kids = n.children().map(Vec::as_slice).unwrap_or(&[]);
    let inner = || kids.first().map(|f| span(f).start..span(&kids[kids.len() - 1]).end);
    let mut push = |r: Range<usize>, s: Span| {
        if r.start < r.end {
            out.push((r, s));
        }
    };
    match n {
        Node::Heading(_) => {
            push(r.clone(), Span::Heading);
            if let Some(i) = inner() {
                push(r.start..i.start, Span::HeadingMark);
                push(i.end..r.end, Span::HeadingMark);
            }
        }
        Node::ListItem(_) => {
            let end = inner().map_or(r.end, |i| i.start);
            // 标记只到第一行行尾
            let first_line = src[r.start..end].find('\n').map_or(end, |p| r.start + p);
            push(r.start..first_line, Span::ListMark);
        }
        Node::Blockquote(_) => {
            push(r.clone(), Span::Quote);
            let mut pos = r.start;
            for line in src[r.clone()].split_inclusive('\n') {
                let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
                let mut k = lead;
                while line[k..].starts_with('>') {
                    push(pos + k..pos + k + 1, Span::QuoteMark);
                    k += 1;
                    k += line[k..].len() - line[k..].trim_start_matches([' ', '\t']).len();
                }
                pos += line.len();
            }
        }
        Node::Strong(_) | Node::Emphasis(_) | Node::Delete(_) => {
            let s = match n {
                Node::Strong(_) => Span::Strong,
                Node::Emphasis(_) => Span::Emph,
                _ => Span::Delete,
            };
            push(r.clone(), s);
            if let Some(i) = inner() {
                push(r.start..i.start, Span::EmphMark);
                push(i.end..r.end, Span::EmphMark);
            }
        }
        Node::InlineCode(_) | Node::Code(_) => push(r.clone(), Span::Code),
        Node::Link(_) | Node::LinkReference(_) => match inner().filter(|_| src[r.clone()].starts_with('[')) {
            Some(i) => {
                push(i.clone(), Span::LinkText);
                push(i.end..r.end, Span::LinkDest);
            }
            None => push(r.clone(), Span::LinkDest),
        },
        Node::Image(_) | Node::ImageReference(_) => match image_alt_end(src, &r) {
            Some(e) => {
                push(r.start + 2..e, Span::LinkText);
                push(e..r.end, Span::LinkDest);
            }
            None => push(r.clone(), Span::LinkDest),
        },
        Node::Definition(_) => push(r.clone(), Span::LinkDest),
        Node::Table(_) => {
            let mut pos = r.start;
            for (k, line) in src[r.clone()].split_inclusive('\n').enumerate() {
                if k == 1 {
                    push(pos..pos + line.trim_end().len(), Span::TableMark);
                } else {
                    let b = line.as_bytes();
                    for (j, &c) in b.iter().enumerate() {
                        if c == b'|' && (j == 0 || b[j - 1] != b'\\') {
                            push(pos + j..pos + j + 1, Span::TableMark);
                        }
                    }
                }
                pos += line.len();
            }
        }
        Node::ThematicBreak(_) => push(r.clone(), Span::Rule),
        Node::Html(_) => push(r.clone(), Span::Html),
        _ => {}
    }
    kids.iter().for_each(|k| spans_of(k, src, out));
}

/// 输入框和源码视图的着色区间(字节;重叠时外层在前)。不是 Markdown 时为空。
pub fn highlight_spans(text: &str) -> Vec<(Range<usize>, Span)> {
    if !is_markdown(text) {
        return Vec::new();
    }
    let mut out = Vec::new();
    spans_of(&parse(text), text, &mut out);
    out.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(b.0.end.cmp(&a.0.end)));
    out
}

/// 预览用的源码:图片 `![说明](地址)` 换成链接 `[图片:说明](地址)`;
/// 链接里的图片换成文字"图片:说明"(链接里不能再有链接)。其余不变(A-18)。
pub fn display_source(md: &str) -> String {
    fn go(n: &Node, in_link: bool, out: &mut Vec<(Range<usize>, String)>) {
        let alt_esc = |a: &str| a.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
        match n {
            Node::Image(i) => {
                let text = format!("图片:{}", alt_esc(&i.alt));
                let url = i.url.replace(' ', "%20").replace('(', "%28").replace(')', "%29");
                out.push((span(n), if in_link || url.is_empty() { text } else { format!("[{text}]({url})") }));
            }
            Node::ImageReference(i) => out.push((span(n), format!("图片:{}", alt_esc(&i.alt)))),
            _ => {
                let link = in_link || matches!(n, Node::Link(_) | Node::LinkReference(_));
                if let Some(k) = n.children() {
                    k.iter().for_each(|k| go(k, link, out));
                }
            }
        }
    }
    let mut edits = Vec::new();
    go(&parse(md), false, &mut edits);
    let mut s = md.to_string();
    for (r, t) in edits.into_iter().rev() {
        s.replace_range(r, &t);
    }
    s
}

#[cfg(test)]
mod tests;
