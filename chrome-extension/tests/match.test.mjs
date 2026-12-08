// 第 15 阶段 A-05:分词、匹配、清理选中文字的单元测试。运行:node --test chrome-extension/tests
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const M = require('../src/match.js');

const surface = (text, found) => found.map((m) => text.slice(m.start, m.end));

test('分词:撇号、连字符、大小写', () => {
  const t = M.tokenize("Don't stop — state-of-the-art teacher’s DESK 42x");
  assert.deepEqual(
    t.map((x) => x.key),
    ["don't", 'stop', 'state', 'of', 'the', 'art', "teacher's", 'desk', 'x'],
  );
  assert.equal(t[0].start, 0);
  assert.equal(t[0].end, 5);
});

test('单词:原样、大小写', () => {
  const idx = M.buildIndex(['study', 'Mouse']);
  const text = 'I Study a mouse. STUDY studying';
  assert.deepEqual(surface(text, M.findMatches(text, idx)), ['Study', 'mouse', 'STUDY']);
  assert.equal(M.findMatches(text, idx)[1].word, 'Mouse');
});

test('变形:用程序给的原形', () => {
  const idx = M.buildIndex(['study', 'go', 'mouse']);
  const bases = { studies: ['study'], went: ['go'], mice: ['mouse'] };
  const text = 'She went on; studies show mice like it.';
  const found = M.findMatches(text, idx, (k) => bases[k]);
  assert.deepEqual(surface(text, found), ['went', 'studies', 'mice']);
  assert.deepEqual(found.map((m) => m.word), ['go', 'study', 'mouse']);
});

test('词组:首词变形、隔连字符、标点隔开不算', () => {
  const idx = M.buildIndex(['give up', 'state-of-the-art', 'look forward to']);
  const bases = { gave: ['give'], giving: ['give'], looking: ['look'] };
  const b = (k) => bases[k];
  const text = 'He gave up. Never giving  up! A state of the art lab; looking forward to it. give, up';
  const found = M.findMatches(text, idx, b);
  assert.deepEqual(surface(text, found), ['gave up', 'giving  up', 'state of the art', 'looking forward to']);
  const t2 = 'state-of-the-art';
  assert.deepEqual(surface(t2, M.findMatches(t2, idx, b)), ['state-of-the-art']);
  // 后面的词不认变形
  const t3 = 'give ups';
  assert.deepEqual(M.findMatches(t3, idx, b), []);
});

test('最长匹配优先;词组和单词都在时取词组', () => {
  const idx = M.buildIndex(['look', 'look forward', 'look forward to']);
  const text = 'look forward to it; look forward; look';
  assert.deepEqual(surface(text, M.findMatches(text, idx)), ['look forward to', 'look forward', 'look']);
});

test('不参与高亮的词条:带句点等', () => {
  const idx = M.buildIndex(['U.S.', 'e.g.', '', '   ', 42, null, 'ok']);
  assert.equal(idx.singles.size, 1);
  assert.equal(idx.phrases.size, 0);
  const text = 'the U.S. is ok';
  assert.deepEqual(surface(text, M.findMatches(text, idx)), ['ok']);
});

test('不重复的词', () => {
  const keys = M.uniqueKeys(['The the THE cat', 'cat dog'], 0);
  assert.deepEqual([...keys], ['the', 'cat', 'dog']);
  assert.equal(M.uniqueKeys(['a b c d'], 2).size, 2);
});

test('清理选中的文字', () => {
  assert.equal(M.cleanSelection('  “studies,”  '), 'studies');
  assert.equal(M.cleanSelection('(give\n  up).'), 'give up');
  assert.equal(M.cleanSelection("don't"), "don't");
  assert.equal(M.cleanSelection('state-of-the-art'), 'state-of-the-art');
  assert.equal(M.cleanSelection('wo​rd'), 'word');
  assert.equal(M.cleanSelection('---'), '');
  assert.equal(M.cleanSelection(null), '');
  assert.ok(M.hasLetter('查词'));
  assert.ok(!M.hasLetter('123 ...'));
  assert.equal(M.wordCount('give  up now'), 3);
  assert.equal(M.wordCount('  '), 0);
});

test('大页面的速度:2 万个词、500 个生词', () => {
  const words = Array.from({ length: 500 }, (_, i) => `word${String.fromCharCode(97 + (i % 26))}${i}`);
  const idx = M.buildIndex([...words, 'give up']);
  const text = Array.from({ length: 20000 }, (_, i) => (i % 50 === 0 ? 'give up' : `token${i % 300}`)).join(' ');
  const start = performance.now();
  const found = M.findMatches(text, idx, () => null);
  const ms = performance.now() - start;
  assert.equal(found.length, 400);
  assert.ok(ms < 300, `${ms} ms`);
});
