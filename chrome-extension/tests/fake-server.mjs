// 假的轻语词典接口(端到端测试用),行为照 docs/验收/第15阶段-Chrome扩展.md 第二节和 crates/mcp/src/browser.rs:
// 连接码、只认扩展来源、各个操作。词形还原用一张小表代替 lemma。另外提供测试网页。
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';

const LEMMA = {
  studies: ['study'], studied: ['study'], studying: ['study'],
  went: ['go'], goes: ['go'], going: ['go'],
  gave: ['give'], giving: ['give'], gives: ['give'],
  mice: ['mouse'],
};

export function startFake({ token, pagesDir }) {
  const state = {
    rev: 1,
    current: 1,
    books: [
      { id: 1, name: '默认生词本', words: ['study', 'give up', 'mouse'] },
      { id: 2, name: '考研', words: ['go', 'ephemeral'] },
    ],
    counts: { study: 3 },
    calls: [],
    // 程序自己的取词设置(D20)
    select: { double: false, drag: false, excluded: [] },
    selectRev: 1,
  };
  // 挂着的 /api/wait
  let waiters = [];
  const snapshot = (changed) => ({ changed, rev: state.rev, select_rev: state.selectRev, select: state.select });
  /** 程序里有变化:挂着的 wait 马上回 */
  function changed() {
    const w = waiters;
    waiters = [];
    for (const f of w) f();
  }
  const scoped = (book) => (book === undefined || book === 'all' ? state.books : state.books.filter((b) => b.id === book));
  const words = (book) => {
    const seen = new Set();
    const out = [];
    for (const b of scoped(book)) for (const w of b.words) if (!seen.has(w.toLowerCase())) { seen.add(w.toLowerCase()); out.push(w); }
    return out;
  };
  const ops = {
    'GET /api/status': () => ({
      app: 'QingYuDict', version: '0.0.0-test', rev: state.rev, loaded: true,
      current: { id: state.current, name: state.books.find((b) => b.id === state.current).name },
      books: state.books.map((b) => ({ id: b.id, name: b.name, count: b.words.length })),
      select: state.select, select_rev: state.selectRev,
    }),
    'POST /api/wait': (body) => {
      if (body.rev !== state.rev || body.select_rev !== state.selectRev) return snapshot(true);
      return new Promise((resolve) => {
        const done = () => { clearTimeout(timer); resolve(snapshot(body.rev !== state.rev || body.select_rev !== state.selectRev)); };
        const timer = setTimeout(() => { waiters = waiters.filter((f) => f !== done); done(); }, Math.min(body.timeout_ms || 20000, 25000));
        waiters.push(done);
      });
    },
    'POST /api/vocab': (body) => ({ rev: state.rev, words: words(body.book) }),
    'POST /api/match': (body) => {
      const known = new Set();
      for (const w of words(body.book)) { const k = w.toLowerCase(); known.add(k); known.add(k.split(/[\s-]/)[0]); }
      const bases = {};
      for (const t of body.tokens || []) {
        const k = t.toLowerCase();
        if (known.has(k)) continue;
        const b = (LEMMA[k] || []).filter((x) => known.has(x));
        if (b.length) bases[t] = b;
      }
      return { rev: state.rev, bases };
    },
    'POST /api/word': (body) => ({
      word: body.word,
      books: state.books.filter((b) => b.words.some((w) => w.toLowerCase() === body.word.toLowerCase())).map((b) => ({ id: b.id, name: b.name })),
      count: state.counts[body.word.toLowerCase()] || 0,
    }),
    'POST /api/vocab/add': (body) => {
      const word = (LEMMA[body.word.toLowerCase()] || [body.word])[0];
      const b = state.books.find((x) => x.id === state.current);
      const added = !b.words.some((w) => w.toLowerCase() === word.toLowerCase());
      if (added) { b.words.unshift(word); state.rev++; changed(); }
      return { word, added, book: { id: b.id, name: b.name } };
    },
    'POST /api/vocab/remove': (body) => {
      let removed = 0;
      for (const b of state.books) {
        const n = b.words.length;
        b.words = b.words.filter((w) => w.toLowerCase() !== body.word.toLowerCase());
        if (b.words.length !== n) removed++;
      }
      if (removed) { state.rev++; changed(); }
      return { removed };
    },
    'POST /api/lookup': (body) => ({ shown: true, text: body.text }),
  };

  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname.startsWith('/pages/')) {
      const file = path.join(pagesDir, path.basename(url.pathname));
      if (!fs.existsSync(file)) { res.writeHead(404).end(); return; }
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Content-Security-Policy': "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self'" });
      res.end(fs.readFileSync(file));
      return;
    }
    const send = (status, v) => { res.writeHead(status, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)); };
    const origin = req.headers.origin;
    if (origin && !/^chrome-extension:\/\/[a-z0-9]+$/i.test(origin)) return send(403, { error: '只接受浏览器扩展的请求' });
    if (req.headers.authorization !== `Bearer ${token}`) return send(401, { error: '连接码不对' });
    const op = ops[`${req.method} ${url.pathname}`];
    if (!op) return send(404, { error: '没有这个接口' });
    let raw = '';
    req.on('data', (c) => (raw += c));
    req.on('end', () => {
      let body = {};
      try { body = raw ? JSON.parse(raw) : {}; } catch { return send(400, { error: '正文应为 JSON 对象' }); }
      state.calls.push({ op: url.pathname, body, origin });
      Promise.resolve(op(body)).then((v) => { if (!res.writableEnded && !res.destroyed) send(200, v); });
    });
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, state, changed, port: server.address().port }));
  });
}
