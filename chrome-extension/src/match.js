// 分词与生词匹配(第 15 阶段 D9、D10)。纯函数,不碰 DOM:内容脚本和 Node 的单元测试共用。
//
// 词形还原不在这里做:内容脚本把网页里出现的词发给轻语词典,程序回"哪些词的原形在生词本里"
// (`bases`),这里只负责把它们和生词表对上。
(function (root) {
  'use strict';

  // 一个英文词:字母开头,中间可以有撇号(don't、teacher's)
  const WORD_RE = /[A-Za-z]+(?:['’][A-Za-z]+)*/g;
  // 词组里两个词之间只能是空白或连字符(D10)
  const GAP_RE = /^[\s ]*[-‐‑–]?[\s ]*$/;
  // 生词本里的词只能由这些字符组成才参与高亮(`U.S.` 这类拆开后会误伤,不高亮)
  const ENTRY_RE = /^[A-Za-z'’\s -]+$/;
  const MAX_PHRASE = 8;

  function key(s) {
    return String(s).trim().replace(/’/g, "'").toLowerCase();
  }

  /** 分词:[{start, end, key}] */
  function tokenize(text) {
    const out = [];
    WORD_RE.lastIndex = 0;
    let m;
    while ((m = WORD_RE.exec(text)) !== null) {
      out.push({ start: m.index, end: m.index + m[0].length, key: key(m[0]) });
    }
    return out;
  }

  /** 生词表 → 索引。单词放 `singles`,词组按首词放 `phrases`。 */
  function buildIndex(words) {
    const singles = new Map();
    const phrases = new Map();
    for (const w of words || []) {
      if (typeof w !== 'string' || !ENTRY_RE.test(w.trim())) continue;
      const parts = tokenize(w).map((t) => t.key);
      if (parts.length === 0 || parts.length > MAX_PHRASE) continue;
      if (parts.length === 1) {
        if (!singles.has(parts[0])) singles.set(parts[0], w.trim());
        continue;
      }
      const list = phrases.get(parts[0]) || [];
      list.push({ parts, word: w.trim() });
      phrases.set(parts[0], list);
    }
    // 长的词组先试(最长匹配)
    for (const list of phrases.values()) list.sort((a, b) => b.parts.length - a.parts.length);
    return { singles, phrases, size: singles.size + [...phrases.values()].reduce((n, l) => n + l.length, 0) };
  }

  /** 一个词可能的写法:本身 + 程序给的原形 */
  function forms(k, bases) {
    const b = bases ? bases(k) : null;
    return b && b.length ? [k, ...b] : [k];
  }

  /**
   * 在一段文字里找生词。`bases(key)` 返回这个词还原后在生词本里的原形(数组)或空。
   * 返回 [{start, end, word}],`word` 是生词本里的写法。
   */
  function findMatches(text, index, bases) {
    const tokens = tokenize(text);
    const out = [];
    let i = 0;
    while (i < tokens.length) {
      const t = tokens[i];
      const fs = forms(t.key, bases);
      let best = null;
      for (const f of fs) {
        for (const ph of index.phrases.get(f) || []) {
          const n = ph.parts.length;
          if (best && best.n >= n) continue;
          if (i + n > tokens.length) continue;
          let ok = true;
          for (let k = 1; k < n && ok; k++) {
            const prev = tokens[i + k - 1];
            const cur = tokens[i + k];
            if (!GAP_RE.test(text.slice(prev.end, cur.start))) ok = false;
            // 首词可以变形,后面的照原样(D10)
            else if (cur.key !== ph.parts[k]) ok = false;
          }
          if (ok) best = { n, word: ph.word };
        }
      }
      if (best) {
        out.push({ start: t.start, end: tokens[i + best.n - 1].end, word: best.word });
        i += best.n;
        continue;
      }
      for (const f of fs) {
        const w = index.singles.get(f);
        if (w) {
          out.push({ start: t.start, end: t.end, word: w });
          break;
        }
      }
      i++;
    }
    return out;
  }

  /** 网页里一段文字中不重复的词(小写),最多 `limit` 个 */
  function uniqueKeys(texts, limit) {
    const set = new Set();
    for (const text of texts) {
      for (const t of tokenize(text)) {
        set.add(t.key);
        if (limit && set.size >= limit) return set;
      }
    }
    return set;
  }

  // 清理选中的文字(同程序的取词:去掉首尾的引号、括号和标点,空白并成一个,去掉零宽字符)
  const EDGE_RE = /^[\s"'“”‘’()[\]{}<>«»「」『』【】,.;:!?,。;:!?、…—–-]+|[\s"'“”‘’()[\]{}<>«»「」『』【】,.;:!?,。;:!?、…—–-]+$/g;
  function cleanSelection(raw) {
    if (typeof raw !== 'string') return '';
    let s = raw.replace(/[​-‍⁠﻿]/g, '').replace(/\s+/g, ' ');
    s = s.replace(EDGE_RE, '');
    return s.trim();
  }

  function hasLetter(s) {
    return /\p{L}/u.test(s);
  }

  function wordCount(s) {
    const t = String(s).trim();
    return t ? t.split(/\s+/).length : 0;
  }

  const api = { key, tokenize, buildIndex, findMatches, uniqueKeys, cleanSelection, hasLetter, wordCount };
  root.QyMatch = api;
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
