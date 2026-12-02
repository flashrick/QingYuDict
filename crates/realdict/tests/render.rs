//! 第 4 阶段 R-09 的真实词典部分:21 世纪词典的编号样式表。
//! (R-11 在 `crates/app/src/store.rs`,走程序自己的查询和页面代码。)

#![cfg_attr(not(has_test_dicts), allow(unused))]

use std::fmt::Write as _;

use dict_core::CancelToken;
use realdict::{TempDir, assert_snapshot, cache, dict_path, dicts, open_local, sha256_hex};
use render::StyleSheet;

/// 文字里有多少个 `` `数字` `` 标记;`known` 给出时只数样式表里定义了的编号
fn markers(text: &str, known: Option<&[String]>) -> usize {
    let b = text.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            let num = std::str::from_utf8(&b[i + 1..i + 1 + digits]).unwrap_or("");
            if digits > 0 && b.get(i + 1 + digits) == Some(&b'`') && known.is_none_or(|k| k.iter().any(|n| n == num)) {
                n += 1;
                i += digits + 2;
                continue;
            }
        }
        i += 1;
    }
    n
}

#[test]
#[cfg_attr(not(has_test_dicts), ignore = "需要测试词典目录(QINGYU_TEST_DICTS)")]
fn r09_c21_stylesheet() {
    let tmp = TempDir::new("render-r09");
    let cache = cache();
    let c21 = open_local(&dict_path(dicts::C21), &tmp, &cache);
    let raw = c21.stylesheet().expect("21 世纪的文件头里应有 StyleSheet");
    let sheet = StyleSheet::parse(raw);
    // 样式表里定义了的编号(三行一组的第一行)
    let known: Vec<String> = raw.lines().step_by(3).map(|l| l.trim().to_string()).collect();
    assert!(!sheet.is_empty(), "样式表应能解析出编号");

    let found = c21.lookup("hello", &CancelToken::new()).unwrap().expect("21 世纪应有 hello");
    assert_eq!(found.headword, "hel.lo");
    let mut out = String::new();
    let (mut before, mut unknown) = (0, 0);
    for a in &found.articles {
        before += markers(&a.text, Some(&known));
        let applied = sheet.apply(&a.text);
        assert_eq!(markers(&applied, Some(&known)), 0, "替换后不应再有样式表里定义了的编号标记: {}", a.key);
        // 样式表里没有的编号(如 hello 里的 `14`)按 R-09 保持原样
        let u = markers(&a.text, None) - markers(&a.text, Some(&known));
        assert_eq!(markers(&applied, None), u, "不认识的编号应原样保留");
        unknown += u;
        let _ = writeln!(out, "{} {} {}", a.key, applied.len(), sha256_hex(applied.as_bytes()));
    }
    assert!(before > 0, "hello 的词条里应有编号标记,否则这条检查没有意义");
    let _ = writeln!(out, "样式表里定义了的编号标记 {before} 个,没有定义的 {unknown} 个(原样保留)");
    assert_snapshot("render_c21_hello", &out);

    // 没有样式表的词典:朗文 5++ 的词条原样不动
    let ldoce = open_local(&dict_path(dicts::LDOCE), &tmp, &cache);
    assert!(ldoce.stylesheet().is_none_or(|s| StyleSheet::parse(s).is_empty()), "朗文 5++ 不该有编号样式表");
}
