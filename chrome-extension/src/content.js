// 内容脚本:网页里的生词高亮(CSS 自定义高亮,不改网页的 DOM,D8)、鼠标停在生词上的小卡片(D12)、
// 双击 / 选中文字查词(D6)、提示(D15)。和本机接口打交道的事都交给后台。
(() => {
  'use strict';
  if (window.__qingyuLoaded) return;
  window.__qingyuLoaded = true;

  const M = globalThis.QyMatch;
  const NAMES = { bg: 'qingyu-bg', underline: 'qingyu-underline', text: 'qingyu-text' };
  // 这些元素里的文字不高亮、不响应双击(D16)
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEXTAREA', 'INPUT', 'SELECT', 'OPTION', 'TEMPLATE', 'IFRAME', 'OBJECT', 'SVG', 'CANVAS', 'VIDEO', 'AUDIO', 'MATH']);
  const MAX_NODES = 30000; // 一次扫描最多处理的文字节点
  const MAX_KEYS = 20000; // 一个页面最多送去还原的不同的词
  const CHUNK = 400; // 每一小段处理多少个文字节点,之间让出主线程
  const HOVER_DELAY = 400;

  const state = {
    prefs: null,
    index: M.buildIndex([]),
    bases: new Map(), // 词 → 原形数组(空数组表示问过、没有)
    asked: new Set(),
    nodes: new Map(), // 文字节点 → [{start, end, word, range}]
    highlight: typeof Highlight === 'function' ? new Highlight() : null,
    name: null,
    active: false, // 本页是否启用(没有停用本网站)
    connected: null,
    // 程序自己的双击取词、划词取词管着这个浏览器时,这两样交给程序,扩展不再查(D20)
    app: { dblclick: false, selection: false },
    scanning: Promise.resolve(),
  };

  function send(msg) {
    return new Promise((resolve) => {
      try {
        chrome.runtime.sendMessage(msg, (r) => {
          if (chrome.runtime.lastError) resolve({ ok: false, error: 'extension', message: '扩展已更新或停用,请刷新页面' });
          else resolve(r);
        });
      } catch {
        resolve({ ok: false, error: 'extension', message: '扩展已更新或停用,请刷新页面' });
      }
    });
  }

  function siteDisabled(prefs) {
    return (prefs.disabledSites || []).includes(location.hostname);
  }

  // ---------------- 我们自己的界面(封闭的 Shadow DOM,D19) ----------------

  let host = null;
  let shadow = null;
  const CSS_TEXT = `
    :host { all: initial; }
    .layer { position: fixed; inset: 0; pointer-events: none; z-index: 2147483647; }
    .card, .icon, .toast { pointer-events: auto; font: 13px/1.5 system-ui, -apple-system, "Segoe UI", "Microsoft YaHei UI", sans-serif;
      color: #1f2328; background: #fff; border: 1px solid rgba(31,35,40,.15); box-shadow: 0 6px 24px rgba(0,0,0,.18); }
    .card { position: fixed; min-width: 180px; max-width: 320px; padding: 10px 12px; border-radius: 10px; }
    .card .w { font-size: 15px; font-weight: 600; }
    .card .base { color: #656d76; font-weight: 400; margin-left: 6px; }
    .card .meta { color: #656d76; font-size: 12px; margin: 4px 0 8px; }
    .row { display: flex; gap: 6px; }
    button { all: unset; cursor: pointer; padding: 3px 10px; border-radius: 6px; font-size: 12px; border: 1px solid rgba(31,35,40,.18); background: #f6f8fa; color: #1f2328; }
    button:hover { background: #eaeef2; }
    button.primary { background: #2f6feb; border-color: #2f6feb; color: #fff; }
    button.primary:hover { background: #2658c4; }
    button[disabled] { opacity: .5; cursor: default; }
    .icon { position: fixed; width: 26px; height: 26px; border-radius: 7px; display: flex; align-items: center; justify-content: center; cursor: pointer; padding: 0; }
    .icon .glyph { font-size: 14px; font-weight: 700; color: #2f6feb; }
    .icon:hover { background: #eef4ff; }
    .toast { position: fixed; right: 16px; bottom: 16px; max-width: 360px; padding: 10px 12px; border-radius: 10px; display: flex; gap: 10px; align-items: center; }
    .toast.error { border-color: #f0b4ad; }
    .toast .msg { flex: 1; }
    @media (prefers-color-scheme: dark) {
      .card, .icon, .toast { color: #e6edf3; background: #1c2128; border-color: rgba(240,246,252,.15); }
      .card .base, .card .meta { color: #9198a1; }
      button { background: #2d333b; color: #e6edf3; border-color: rgba(240,246,252,.15); }
      button:hover { background: #373e47; }
      .icon:hover { background: #2d333b; }
      .toast.error { border-color: #8e3a32; }
    }`;

  function ui() {
    if (shadow && host && host.isConnected) return shadow;
    host = document.createElement('qingyu-dict-ui');
    shadow = host.attachShadow({ mode: 'closed' });
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(CSS_TEXT);
      shadow.adoptedStyleSheets = [sheet];
    } catch {
      const style = document.createElement('style');
      style.textContent = CSS_TEXT;
      shadow.appendChild(style);
    }
    const layer = document.createElement('div');
    layer.className = 'layer';
    shadow.appendChild(layer);
    document.documentElement.appendChild(host);
    return shadow;
  }

  function layer() {
    return ui().querySelector('.layer');
  }

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }

  function ours(node) {
    return host && node && (node === host || host.contains(node));
  }

  /** 放在 (x, y) 附近,不出窗口 */
  function place(box, x, y) {
    box.style.left = '0px';
    box.style.top = '0px';
    const r = box.getBoundingClientRect();
    const vw = document.documentElement.clientWidth || window.innerWidth;
    const vh = document.documentElement.clientHeight || window.innerHeight;
    let left = Math.min(x, vw - r.width - 8);
    let top = y;
    if (top + r.height > vh - 8) top = Math.max(8, y - r.height - 32);
    box.style.left = `${Math.max(8, left)}px`;
    box.style.top = `${Math.max(8, top)}px`;
  }

  // ---------------- 提示(D15) ----------------

  let toastTimer = 0;
  function toast(message, kind, action) {
    const l = layer();
    l.querySelectorAll('.toast').forEach((t) => t.remove());
    const t = el('div', `toast ${kind || ''}`);
    t.setAttribute('role', 'status');
    t.appendChild(el('div', 'msg', message));
    if (action === 'options') {
      const b = el('button', '', '设置');
      b.addEventListener('click', () => {
        send({ type: 'openOptions' });
        t.remove();
      });
      t.appendChild(b);
    }
    const close = el('button', '', '×');
    close.title = '关闭';
    close.addEventListener('click', () => t.remove());
    t.appendChild(close);
    l.appendChild(t);
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => t.remove(), kind === 'error' ? 8000 : 3000);
  }

  // ---------------- 查词 ----------------

  async function lookup(text) {
    const t = M.cleanSelection(text);
    if (!t || !M.hasLetter(t)) return;
    hideIcon();
    hideCard();
    const r = await send({ type: 'lookup', text: t });
    if (!r || !r.ok) toast((r && r.message) || '查词失败', 'error', r && r.error !== 'offline' ? 'options' : null);
  }

  function editable(node) {
    let e = node && node.nodeType === 1 ? node : node && node.parentElement;
    for (; e; e = e.parentElement) {
      if (e.isContentEditable) return true;
      if (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' || e.tagName === 'SELECT') return true;
    }
    return false;
  }

  function selectionText() {
    const sel = window.getSelection();
    return sel && sel.rangeCount ? sel.toString() : '';
  }

  // ---------------- 选中文字后的小图标 ----------------

  let icon = null;
  function hideIcon() {
    if (icon) icon.remove();
    icon = null;
  }

  function showIcon(x, y, text) {
    hideIcon();
    icon = el('div', 'icon');
    icon.title = '用轻语词典查询';
    icon.setAttribute('role', 'button');
    // 不用图片:网页的 CSP 可能不让加载扩展里的文件
    icon.appendChild(el('span', 'glyph', '查'));
    icon.addEventListener('mousedown', (e) => {
      e.preventDefault(); // 不让选区消失
      e.stopPropagation();
    });
    icon.addEventListener('click', (e) => {
      e.stopPropagation();
      lookup(text);
    });
    layer().appendChild(icon);
    place(icon, x + 10, y + 14);
  }

  // ---------------- 高亮 ----------------

  function applyStyle() {
    if (!state.highlight || !window.CSS || !CSS.highlights) return;
    for (const n of Object.values(NAMES)) CSS.highlights.delete(n);
    const want = state.active && state.prefs && state.prefs.highlight;
    state.name = NAMES[(state.prefs && state.prefs.style) || 'bg'] || NAMES.bg;
    if (want) CSS.highlights.set(state.name, state.highlight);
  }

  function clearNode(node) {
    const old = state.nodes.get(node);
    if (!old) return;
    for (const m of old) state.highlight.delete(m.range);
    state.nodes.delete(node);
  }

  function clearAll() {
    if (state.highlight) state.highlight.clear();
    state.nodes.clear();
  }

  function acceptNode(node) {
    const text = node.nodeValue;
    if (!text || text.length < 2 || !/[A-Za-z]/.test(text)) return false;
    for (let e = node.parentElement; e; e = e.parentElement) {
      if (SKIP.has(e.tagName.toUpperCase())) return false;
      if (e.isContentEditable) return false;
      if (e === host) return false;
      if (e.hidden) return false;
    }
    return true;
  }

  function textNodes(root, limit) {
    const out = [];
    if (!root) return out;
    if (root.nodeType === 3) {
      if (acceptNode(root)) out.push(root);
      return out;
    }
    if (root.nodeType !== 1 && root.nodeType !== 9 && root.nodeType !== 11) return out;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
      acceptNode(n) {
        if (n.nodeType === 1) {
          const tag = n.tagName.toUpperCase();
          if (SKIP.has(tag) || n === host || n.isContentEditable) return NodeFilter.FILTER_REJECT;
          return NodeFilter.FILTER_SKIP;
        }
        return /[A-Za-z]/.test(n.nodeValue) && n.nodeValue.length >= 2 ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
      },
    });
    let n;
    while ((n = walker.nextNode()) && out.length < limit) {
      if (acceptNode(n)) out.push(n);
    }
    return out;
  }

  const idle = () => new Promise((r) => (window.requestIdleCallback ? requestIdleCallback(() => r(), { timeout: 200 }) : setTimeout(r, 0)));

  async function askBases(nodes) {
    if (state.connected === false) return;
    const keys = [];
    for (const n of nodes) {
      for (const t of M.tokenize(n.nodeValue)) {
        if (!state.asked.has(t.key) && !state.index.singles.has(t.key) && !state.index.phrases.has(t.key)) {
          state.asked.add(t.key);
          keys.push(t.key);
        }
      }
      if (state.asked.size > MAX_KEYS) break;
    }
    if (!keys.length) return;
    const r = await send({ type: 'match', keys });
    if (!r) return;
    for (const k of keys) state.bases.set(k, (r.bases && r.bases[k]) || []);
    if (r.error === 'offline' || r.error === 'unpaired' || r.error === 'unauthorized') {
      state.connected = false;
      // 没问到的下次再问
      for (const k of keys) if (!(r.bases && r.bases[k])) state.asked.delete(k);
    }
  }

  function highlightNode(node) {
    clearNode(node);
    const text = node.nodeValue;
    const found = M.findMatches(text, state.index, (k) => state.bases.get(k));
    if (!found.length) return 0;
    const list = [];
    for (const m of found) {
      const range = document.createRange();
      try {
        range.setStart(node, m.start);
        range.setEnd(node, m.end);
      } catch {
        continue;
      }
      state.highlight.add(range);
      list.push({ ...m, range });
    }
    state.nodes.set(node, list);
    return list.length;
  }

  /** 扫描一棵子树。依次排队,不并行。 */
  function scan(roots) {
    state.scanning = state.scanning.then(async () => {
      if (!state.active || !state.highlight || !state.prefs.highlight || state.index.size === 0) return;
      const nodes = [];
      for (const r of roots) {
        for (const n of textNodes(r, MAX_NODES - nodes.length)) nodes.push(n);
        if (nodes.length >= MAX_NODES) break;
      }
      // 先把还没问过的词送去还原,再画
      await askBases(nodes);
      for (let i = 0; i < nodes.length; i += CHUNK) {
        for (const n of nodes.slice(i, i + CHUNK)) if (n.isConnected) highlightNode(n);
        if (i + CHUNK < nodes.length) await idle();
      }
      document.documentElement.dataset.qingyuScanned = String(Date.now());
    });
    return state.scanning;
  }

  function rescanAll() {
    clearAll();
    hideCard();
    return scan([document.body || document.documentElement]);
  }

  function setWords(words) {
    state.index = M.buildIndex(words);
    state.bases.clear();
    state.asked.clear();
  }

  // 网页内容变了:新加的、改了的文字再扫一遍(合并 400 毫秒内的变化)
  let pending = new Set();
  let flushTimer = 0;
  const observer = new MutationObserver((records) => {
    for (const rec of records) {
      if (ours(rec.target)) continue;
      if (rec.type === 'characterData') {
        pending.add(rec.target);
      } else {
        for (const n of rec.addedNodes) if (!ours(n)) pending.add(n);
        if (rec.removedNodes.length) pending.add(null); // 只为清理
      }
    }
    if (!flushTimer) flushTimer = setTimeout(flush, 400);
  });

  function flush() {
    flushTimer = 0;
    const roots = [...pending].filter((n) => n && n.isConnected);
    pending = new Set();
    // 不在页面上的文字节点:去掉它们的高亮
    for (const node of [...state.nodes.keys()]) if (!node.isConnected) clearNode(node);
    for (const n of roots) if (n.nodeType === 3) clearNode(n);
    // 被别的根包含的不重复扫
    const top = roots.filter((n) => !roots.some((o) => o !== n && o.contains && o.contains(n)));
    if (top.length) scan(top);
  }

  // ---------------- 鼠标停在生词上的小卡片(D12) ----------------

  let card = null;
  let cardFor = null;
  let hoverTimer = 0;
  let hideTimer = 0;
  let lastMove = null;
  let moveQueued = false;

  function hideCard() {
    clearTimeout(hoverTimer);
    clearTimeout(hideTimer);
    if (card) card.remove();
    card = null;
    cardFor = null;
  }

  function caretAt(x, y) {
    if (document.caretPositionFromPoint) {
      const p = document.caretPositionFromPoint(x, y);
      return p ? { node: p.offsetNode, offset: p.offset } : null;
    }
    if (document.caretRangeFromPoint) {
      const r = document.caretRangeFromPoint(x, y);
      return r ? { node: r.startContainer, offset: r.startOffset } : null;
    }
    return null;
  }

  /** (x, y) 下面的生词 */
  function hitTest(x, y) {
    const c = caretAt(x, y);
    if (!c || !c.node || c.node.nodeType !== 3) return null;
    const list = state.nodes.get(c.node);
    if (!list) return null;
    for (const m of list) {
      if (c.offset < m.start || c.offset > m.end) continue;
      for (const r of m.range.getClientRects()) {
        if (x >= r.left - 1 && x <= r.right + 1 && y >= r.top - 1 && y <= r.bottom + 1) return m;
      }
    }
    return null;
  }

  function onMove() {
    moveQueued = false;
    if (!lastMove || !state.prefs || !state.prefs.hoverCard || !state.nodes.size) return;
    const { x, y, target } = lastMove;
    if (ours(target)) {
      clearTimeout(hideTimer);
      return;
    }
    const m = hitTest(x, y);
    if (m && card && cardFor === m) {
      clearTimeout(hideTimer);
      return;
    }
    clearTimeout(hoverTimer);
    if (m) {
      hoverTimer = setTimeout(() => showCard(m), HOVER_DELAY);
    } else if (card && !hideTimer) {
      hideTimer = setTimeout(() => {
        hideTimer = 0;
        hideCard();
      }, 300);
    }
  }

  async function showCard(m) {
    if (!m.range.startContainer.isConnected) return;
    hideCard();
    cardFor = m;
    const surface = m.range.toString();
    card = el('div', 'card');
    card.setAttribute('role', 'dialog');
    const head = el('div', 'w', surface);
    if (M.key(surface) !== M.key(m.word)) head.appendChild(el('span', 'base', `→ ${m.word}`));
    card.appendChild(head);
    const meta = el('div', 'meta', '…');
    card.appendChild(meta);
    const row = el('div', 'row');
    const look = el('button', 'primary', '查词');
    look.addEventListener('click', () => lookup(surface));
    const remove = el('button', '', '移出生词本');
    remove.addEventListener('click', async () => {
      remove.disabled = true;
      const r = await send({ type: 'remove', word: m.word });
      hideCard();
      toast(r && r.message ? r.message : '移出失败', r && r.ok ? 'ok' : 'error');
    });
    row.append(look, remove);
    card.appendChild(row);
    card.addEventListener('mouseenter', () => clearTimeout(hideTimer));
    card.addEventListener('mouseleave', () => {
      hideTimer = setTimeout(() => {
        hideTimer = 0;
        hideCard();
      }, 300);
    });
    layer().appendChild(card);
    const rect = m.range.getClientRects()[0] || m.range.getBoundingClientRect();
    place(card, rect.left, rect.bottom + 6);
    const info = await send({ type: 'word', word: m.word });
    if (cardFor !== m) return;
    if (info && info.ok) {
      const books = (info.books || []).map((b) => `「${b.name}」`).join('');
      const parts = [];
      parts.push(books ? `在${books}里` : '不在生词本里');
      if (info.count > 0) parts.push(`查过 ${info.count} 次`);
      meta.textContent = parts.join(' · ');
    } else {
      meta.textContent = (info && info.message) || '轻语词典没有运行';
      remove.disabled = true;
    }
    rect && place(card, rect.left, rect.bottom + 6);
  }

  // ---------------- 事件 ----------------

  document.addEventListener(
    'mousemove',
    (e) => {
      lastMove = { x: e.clientX, y: e.clientY, target: e.composedPath()[0] };
      if (!moveQueued) {
        moveQueued = true;
        requestAnimationFrame(onMove);
      }
    },
    { passive: true, capture: true },
  );

  document.addEventListener(
    'dblclick',
    (e) => {
      if (!state.active || !state.prefs || !state.prefs.dblclick || state.app.dblclick) return;
      if (ours(e.composedPath()[0]) || editable(e.target)) return;
      const text = M.cleanSelection(selectionText());
      if (!text || !M.hasLetter(text) || M.wordCount(text) > 3) return;
      lookup(text);
    },
    true,
  );

  document.addEventListener(
    'mouseup',
    (e) => {
      if (!state.active || !state.prefs || !state.prefs.selectIcon || state.app.selection || e.button !== 0) return;
      if (e.detail >= 2) return; // 双击另外处理
      if (ours(e.composedPath()[0])) return;
      const x = e.clientX;
      const y = e.clientY;
      setTimeout(() => {
        const sel = window.getSelection();
        if (!sel || sel.isCollapsed) return;
        const raw = sel.toString();
        const text = M.cleanSelection(raw);
        if (!text || !M.hasLetter(text) || text.length > 2000) return;
        if (editable(sel.anchorNode)) return;
        showIcon(x, y, text);
      }, 10);
    },
    true,
  );

  document.addEventListener(
    'mousedown',
    (e) => {
      if (ours(e.composedPath()[0])) return;
      hideIcon();
      if (card) hideCard();
    },
    true,
  );
  document.addEventListener('keydown', () => hideIcon(), true);
  window.addEventListener('scroll', () => {
    hideIcon();
    if (card) hideCard();
  }, { passive: true, capture: true });

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg) return false;
    if (msg.type === 'vocab') {
      setWords(msg.words || []);
      state.connected = true;
      rescanAll();
    } else if (msg.type === 'app') {
      state.app = { ...state.app, ...(msg.app || {}) };
      if (state.app.selection) hideIcon();
    } else if (msg.type === 'toast') {
      toast(msg.message, msg.kind, msg.action);
    } else if (msg.type === 'lookup-selection') {
      const t = selectionText();
      if (t.trim()) lookup(t);
    } else if (msg.type === 'count') {
      let n = 0;
      for (const l of state.nodes.values()) n += l.length;
      sendResponse({ count: n, host: location.hostname, active: state.active });
      return false;
    }
    return false;
  });

  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== 'sync' || !changes.prefs) return;
    const before = state.prefs || {};
    state.prefs = { ...before, ...(changes.prefs.newValue || {}) };
    const wasActive = state.active;
    state.active = !siteDisabled(state.prefs);
    applyStyle();
    if (!state.active || !state.prefs.highlight) {
      clearAll();
      hideCard();
      hideIcon();
    } else if (!wasActive || !before.highlight) {
      rescanAll();
    }
  });

  async function start() {
    const r = await send({ type: 'init' });
    if (!r || !r.prefs) return;
    state.prefs = r.prefs;
    state.connected = r.connected;
    if (r.app) state.app = r.app;
    state.active = !siteDisabled(r.prefs);
    setWords(r.words || []);
    applyStyle();
    if (document.body) observer.observe(document.body, { childList: true, subtree: true, characterData: true });
    if (state.active) await rescanAll();
  }

  // 测试用:端到端测试在扩展的隔离环境里读这些
  globalThis.__qingyu = {
    state,
    count() {
      let n = 0;
      for (const l of state.nodes.values()) n += l.length;
      return n;
    },
    words() {
      const out = [];
      for (const l of state.nodes.values()) for (const m of l) out.push(m.range.toString());
      return out;
    },
    hitTest,
    scanning: () => state.scanning,
    shadowText: () => (shadow ? shadow.textContent : ''),
    hasIcon: () => !!(shadow && shadow.querySelector('.icon')),
    shadowClick(selector) {
      const b = shadow && [...shadow.querySelectorAll(selector)][0];
      if (b) b.click();
      return !!b;
    },
    shadowButtons: () => (shadow ? [...shadow.querySelectorAll('button')].map((b) => b.textContent) : []),
  };

  start();
})();
