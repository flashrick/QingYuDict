//! 通配符自动机:`*` 匹配任意多个字符,`?` 匹配一个字符。
//!
//! 在 FST 上逐字节运行。状态是一个位集,每一位表示"模式里的某个位置";
//! `?` 遇到多字节字符时,用额外的位记住"还差几个后续字节"。
//! 模式最多 31 个记号(每个位置占 4 位,共 128 位)。

use fst::Automaton;

#[derive(Debug, Clone, Copy)]
enum Tok {
    Byte(u8),
    AnyChar,
    Star,
}

pub struct Wildcard {
    toks: Vec<Tok>,
}

const MAX_TOKS: usize = 31;

fn bit(i: usize, k: usize) -> u128 {
    1u128 << (i * 4 + k)
}

impl Wildcard {
    pub fn new(pattern: &str) -> Option<Self> {
        let mut toks = Vec::new();
        for c in pattern.chars() {
            match c {
                '*' => {
                    if !matches!(toks.last(), Some(Tok::Star)) {
                        toks.push(Tok::Star);
                    }
                }
                '?' => toks.push(Tok::AnyChar),
                c => {
                    let mut buf = [0u8; 4];
                    toks.extend(c.encode_utf8(&mut buf).bytes().map(Tok::Byte));
                }
            }
        }
        (toks.len() <= MAX_TOKS).then_some(Self { toks })
    }

    /// 补上 `*` 的空转移:位于 `*` 处时,也可以直接跳到下一个位置。
    fn closure(&self, mut s: u128) -> u128 {
        for (i, t) in self.toks.iter().enumerate() {
            if matches!(t, Tok::Star) && s & bit(i, 0) != 0 {
                s |= bit(i + 1, 0);
            }
        }
        s
    }
}

impl Automaton for Wildcard {
    type State = u128;

    fn start(&self) -> u128 {
        self.closure(bit(0, 0))
    }

    fn is_match(&self, s: &u128) -> bool {
        s & bit(self.toks.len(), 0) != 0
    }

    fn can_match(&self, s: &u128) -> bool {
        *s != 0
    }

    fn accept(&self, s: &u128, b: u8) -> u128 {
        let mut next = 0u128;
        let cont = (0x80..0xC0).contains(&b);
        for i in 0..=self.toks.len() {
            // 正在 `?` 中间,等待后续字节
            for k in 1..4 {
                if s & bit(i, k) != 0 && cont {
                    next |= if k == 1 { bit(i + 1, 0) } else { bit(i, k - 1) };
                }
            }
            if s & bit(i, 0) == 0 || i == self.toks.len() {
                continue;
            }
            match self.toks[i] {
                Tok::Byte(c) if c == b => next |= bit(i + 1, 0),
                Tok::Byte(_) => {}
                Tok::Star => next |= bit(i, 0),
                Tok::AnyChar => {
                    let more = match b {
                        0x00..=0x7F => 0,
                        0xC0..=0xDF => 1,
                        0xE0..=0xEF => 2,
                        0xF0..=0xF7 => 3,
                        _ => continue,
                    };
                    next |= if more == 0 { bit(i + 1, 0) } else { bit(i, more) };
                }
            }
        }
        self.closure(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fst::{IntoStreamer, Set, Streamer};

    fn run(pattern: &str, words: &[&str]) -> Vec<String> {
        let mut w: Vec<&str> = words.to_vec();
        w.sort();
        let set = Set::from_iter(w).unwrap();
        let mut s = set.search(Wildcard::new(pattern).unwrap()).into_stream();
        let mut out = vec![];
        while let Some(k) = s.next() {
            out.push(String::from_utf8(k.to_vec()).unwrap());
        }
        out
    }

    #[test]
    fn star_and_question() {
        let words = ["apple", "apply", "ample", "app", "banana", "苹果", "苹果树", "蘋果"];
        assert_eq!(run("app*", &words), ["app", "apple", "apply"]);
        assert_eq!(run("a?ple", &words), ["ample", "apple"]);
        assert_eq!(run("*na*", &words), ["banana"]);
        assert_eq!(run("?果", &words), ["苹果", "蘋果"]);
        assert_eq!(run("苹果?", &words), ["苹果树"]);
        assert_eq!(run("*", &words).len(), words.len());
        assert!(run("app?", &words).is_empty());
    }
}
