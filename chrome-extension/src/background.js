// 后台(service worker):和轻语词典的本机接口打交道,缓存生词表,右键菜单和快捷键。
// 内容脚本、工具栏弹窗、设置页都通过消息找这里,不直接访问本机接口。

export const DEFAULT_PORT = 47822;
export const DEFAULT_PREFS = {
  highlight: true, // 高亮生词
  dblclick: true, // 双击查词
  selectIcon: true, // 选中文字后出查词小图标
  hoverCard: true, // 鼠标停在生词上出小卡片
  scope: 'all', // 高亮哪些生词本:'all' 或编号
  style: 'bg', // 高亮样式:bg 背景 / underline 下划线 / text 文字颜色
  disabledSites: [], // 停用的网站(主机名)
};

const REQUEST_TIMEOUT_MS = 4000;
// 等程序里的变化(D14):程序最多等这么久就回,请求本身多给 5 秒
const WAIT_MS = 20000;
// 本浏览器的程序文件名:程序的取词设置里排除了它,就当程序不管这个浏览器(D20)
const BROWSER_EXE = /Edg\//.test(navigator.userAgent) ? 'msedge.exe' : 'chrome.exe';
// 内容脚本要生词表时,缓存超过这么久就先问一次版本号
const FRESH_MS = 15000;
const MATCH_BATCH = 4000;

// ---------------- 存储 ----------------

async function getConn() {
  const { conn } = await chrome.storage.local.get('conn');
  return { port: DEFAULT_PORT, token: '', ...(conn || {}) };
}

export async function getPrefs() {
  const { prefs } = await chrome.storage.sync.get('prefs');
  return { ...DEFAULT_PREFS, ...(prefs || {}) };
}

async function setPrefs(patch) {
  const prefs = { ...(await getPrefs()), ...patch };
  await chrome.storage.sync.set({ prefs });
  return prefs;
}

/** 程序的取词设置(D20):{select, select_rev};不知道时 null */
async function getApp() {
  const { app } = await chrome.storage.local.get('app');
  return app || null;
}

/** 程序自己的双击取词、划词取词管不管这个浏览器:管的话扩展就不再自己查(D20) */
export function appHandles(app) {
  const s = app && app.select;
  if (!s) return { dblclick: false, selection: false };
  const excluded = (s.excluded || []).some((x) => String(x).toLowerCase() === BROWSER_EXE);
  return { dblclick: !!s.double && !excluded, selection: !!s.drag && !excluded };
}

async function setApp(app) {
  const before = appHandles(await getApp());
  if (app) await chrome.storage.local.set({ app: { select: app.select, select_rev: app.select_rev } });
  else await chrome.storage.local.remove('app');
  const now = appHandles(app);
  if (now.dblclick !== before.dblclick || now.selection !== before.selection) broadcast({ type: 'app', app: now });
}

async function getCache() {
  const { vocab } = await chrome.storage.local.get('vocab');
  return vocab || { rev: 0, scope: 'all', words: [], at: 0 };
}

// ---------------- 本机接口 ----------------

/** 调一次接口。返回 {ok:true, data} 或 {ok:false, error, message}。error:offline / unpaired / unauthorized / http */
export async function api(path, body, conn, timeoutMs) {
  conn = conn || (await getConn());
  if (!conn.token) return { ok: false, error: 'unpaired', message: '还没有填连接码' };
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), timeoutMs || REQUEST_TIMEOUT_MS);
  try {
    const r = await fetch(`http://127.0.0.1:${conn.port}${path}`, {
      method: body === undefined ? 'GET' : 'POST',
      headers: { Authorization: `Bearer ${conn.token}`, 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: ctl.signal,
      cache: 'no-store',
    });
    let data = null;
    try {
      data = await r.json();
    } catch {
      data = null;
    }
    if (r.status === 401) return { ok: false, error: 'unauthorized', message: '连接码不对' };
    if (!r.ok) return { ok: false, error: 'http', status: r.status, message: (data && data.error) || `HTTP ${r.status}` };
    lastOk = Date.now();
    return { ok: true, data };
  } catch {
    return { ok: false, error: 'offline', message: '轻语词典没有运行,或没有打开“允许浏览器扩展连接”' };
  } finally {
    clearTimeout(timer);
  }
}

let lastOk = 0;
let lastStatus = null; // 最近一次 status 的结果(弹窗用)
let refreshing = null;
// 词形匹配的缓存:同一个版本、同一个范围内,词 → 原形(没有原形的记空数组)
let basesCache = { tag: '', map: new Map() };

function scopeBody(scope) {
  return { book: scope === 'all' ? 'all' : Number(scope) };
}

/** 问一次版本号,变了就重新取生词表。返回 {ok, changed}。 */
export function refreshVocab(force) {
  if (refreshing) return refreshing;
  refreshing = (async () => {
    try {
      const st = await api('/api/status');
      lastStatus = st;
      if (!st.ok) {
        // 程序没开:网页里的双击、选中又由扩展自己管
        if (st.error === 'offline' || st.error === 'unauthorized') await setApp(null);
        return { ok: false, error: st.error, message: st.message };
      }
      await setApp(st.data);
      watch();
      const prefs = await getPrefs();
      let scope = prefs.scope;
      if (scope !== 'all' && !st.data.books.some((b) => String(b.id) === String(scope))) {
        // 选的生词本已经删了:改回全部
        scope = 'all';
        await setPrefs({ scope });
      }
      const cache = await getCache();
      if (!force && cache.rev === st.data.rev && String(cache.scope) === String(scope)) {
        await chrome.storage.local.set({ vocab: { ...cache, at: Date.now() } });
        return { ok: true, changed: false };
      }
      const v = await api('/api/vocab', scopeBody(scope));
      if (!v.ok) return { ok: false, error: v.error, message: v.message };
      const vocab = { rev: v.data.rev, scope, words: v.data.words, at: Date.now() };
      await chrome.storage.local.set({ vocab });
      const changed = cache.rev !== vocab.rev || String(cache.scope) !== String(scope) || cache.words.length !== vocab.words.length;
      if (changed) broadcast({ type: 'vocab', words: vocab.words, rev: vocab.rev });
      return { ok: true, changed };
    } finally {
      refreshing = null;
    }
  })();
  return refreshing;
}

// ---------------- 程序里的变化马上跟上(D14) ----------------

let watching = false;

/**
 * 一直挂着一个 /api/wait:程序里的生词本或取词设置一变,程序马上回,这里马上刷新。
 * 程序没开、连接码不对时停下,由定时器(30 秒)和下一次请求重新开始。
 */
export async function watch() {
  if (watching) return;
  watching = true;
  try {
    for (;;) {
      const conn = await getConn();
      if (!conn.token) return;
      const cache = await getCache();
      const app = await getApp();
      const r = await api('/api/wait', { rev: cache.rev, select_rev: app ? app.select_rev : null, timeout_ms: WAIT_MS }, conn, WAIT_MS + 5000);
      // 每一轮都调一次扩展的接口:Chrome 才不会把等着的后台当成闲着关掉
      await chrome.runtime.getPlatformInfo();
      if (!r.ok) {
        if (r.status === 429) await new Promise((res) => setTimeout(res, 5000));
        else return;
        continue;
      }
      if (!app || r.data.select_rev !== app.select_rev) await setApp(r.data);
      if (r.data.rev !== cache.rev) {
        const f = await refreshVocab();
        // 取不到新的生词表:别紧接着再问,免得空转
        if (!f.ok || (await getCache()).rev === cache.rev) await new Promise((res) => setTimeout(res, 1000));
      }
    }
  } finally {
    watching = false;
  }
}

async function broadcast(msg) {
  const tabs = await chrome.tabs.query({});
  for (const t of tabs) {
    if (t.id !== undefined) chrome.tabs.sendMessage(t.id, msg).catch(() => {});
  }
}

/** 网页里的词 → 生词本里的原形。只回有原形的。 */
async function match(keys) {
  const cache = await getCache();
  const tag = `${cache.rev}|${cache.scope}`;
  if (basesCache.tag !== tag) basesCache = { tag, map: new Map() };
  const map = basesCache.map;
  const want = keys.filter((k) => typeof k === 'string' && !map.has(k));
  let error = null;
  for (let i = 0; i < want.length; i += MATCH_BATCH) {
    const batch = want.slice(i, i + MATCH_BATCH);
    const r = await api('/api/match', { ...scopeBody(cache.scope), tokens: batch });
    if (!r.ok) {
      error = r.error;
      break;
    }
    // 版本号变了:生词表要重新取,这批结果照样用(下次广播后内容脚本会整页重来)
    for (const k of batch) map.set(k, r.data.bases[k] || []);
    if (r.data.rev !== cache.rev) refreshVocab();
  }
  const bases = {};
  for (const k of keys) {
    const b = map.get(k);
    if (b && b.length) bases[k] = b;
  }
  return { bases, error };
}

// ---------------- 动作 ----------------

async function toast(tabId, message, kind, action) {
  if (tabId === undefined) return;
  chrome.tabs.sendMessage(tabId, { type: 'toast', message, kind, action }).catch(() => {});
}

function failText(r) {
  if (r.error === 'unpaired') return '还没有连接轻语词典:请在扩展的设置里填连接码';
  if (r.error === 'unauthorized') return '连接码不对:请在轻语词典“设置 · 浏览器扩展”里复制连接码,粘贴到扩展的设置里';
  if (r.error === 'offline') return '轻语词典没有运行,或没有打开“允许浏览器扩展连接”';
  return `轻语词典回复出错:${r.message}`;
}

export async function lookup(text) {
  const r = await api('/api/lookup', { text });
  if (!r.ok) return { ok: false, error: r.error, message: failText(r) };
  return { ok: true, shown: r.data.shown, reason: r.data.reason };
}

async function addWord(word) {
  const r = await api('/api/vocab/add', { word });
  if (!r.ok) return { ok: false, error: r.error, message: failText(r) };
  await refreshVocab();
  const d = r.data;
  return { ok: true, word: d.word, added: d.added, message: d.added ? `已把“${d.word}”加入「${d.book.name}」` : `“${d.word}”已经在「${d.book.name}」里` };
}

async function removeWord(word) {
  const r = await api('/api/vocab/remove', { word });
  if (!r.ok) return { ok: false, error: r.error, message: failText(r) };
  await refreshVocab();
  return { ok: true, removed: r.data.removed, message: r.data.removed ? `已把“${word}”移出生词本` : `“${word}”不在生词本里` };
}

// ---------------- 消息 ----------------

const handlers = {
  async init() {
    const prefs = await getPrefs();
    let cache = await getCache();
    let connected = null;
    if (Date.now() - cache.at > FRESH_MS) {
      // 最多等一会儿,不让网页上的高亮等太久;程序没开时用上次的生词表
      const r = await Promise.race([refreshVocab(), new Promise((res) => setTimeout(() => res(null), 1500))]);
      connected = r ? r.ok : null;
      cache = await getCache();
    } else {
      connected = Date.now() - lastOk < 60000 ? true : null;
    }
    watch();
    return { prefs, words: cache.words, rev: cache.rev, connected, app: appHandles(await getApp()) };
  },
  async match(msg) {
    return match(msg.keys || []);
  },
  async lookup(msg) {
    return lookup(msg.text);
  },
  async word(msg) {
    const r = await api('/api/word', { word: msg.word });
    return r.ok ? { ok: true, ...r.data } : { ok: false, error: r.error, message: failText(r) };
  },
  async add(msg) {
    return addWord(msg.word);
  },
  async remove(msg) {
    return removeWord(msg.word);
  },
  async status() {
    const r = await refreshVocab();
    const st = lastStatus || { ok: false, error: r.error };
    const cache = await getCache();
    return {
      ok: st.ok,
      error: st.ok ? null : st.error,
      message: st.ok ? null : failText(st),
      app: st.ok ? st.data : null,
      prefs: await getPrefs(),
      cached: cache.words.length,
      handles: appHandles(await getApp()),
    };
  },
  async setPrefs(msg) {
    const before = await getPrefs();
    const prefs = await setPrefs(msg.patch || {});
    if (String(before.scope) !== String(prefs.scope)) await refreshVocab(true);
    return { ok: true, prefs };
  },
  async getConn() {
    return getConn();
  },
  /** 设置页:试连,成功才保存 */
  async connect(msg) {
    const conn = { port: Number(msg.port) || DEFAULT_PORT, token: String(msg.token || '').trim() };
    const r = await api('/api/status', undefined, conn);
    if (!r.ok) return { ok: false, error: r.error, message: failText(r) };
    await chrome.storage.local.set({ conn });
    await refreshVocab(true);
    return { ok: true, app: r.data };
  },
  async disconnect() {
    await chrome.storage.local.remove(['conn']);
    return { ok: true };
  },
  async openOptions() {
    await chrome.runtime.openOptionsPage();
    return { ok: true };
  },
  async openShortcuts() {
    await chrome.tabs.create({ url: 'chrome://extensions/shortcuts' });
    return { ok: true };
  },
};

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  const h = msg && handlers[msg.type];
  if (!h) return false;
  h(msg, sender).then(sendResponse, (e) => sendResponse({ ok: false, error: 'internal', message: String(e) }));
  return true;
});

// ---------------- 右键菜单、快捷键、定时 ----------------

function setup() {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: 'qy-lookup', title: '用轻语词典查询“%s”', contexts: ['selection'] });
    chrome.contextMenus.create({ id: 'qy-add', title: '把“%s”加入生词本', contexts: ['selection'] });
  });
  // 后备:30 秒问一次版本号,顺便把等程序变化的请求重新挂上(D14)
  chrome.alarms.create('qy-poll', { periodInMinutes: 0.5 });
}

chrome.runtime.onInstalled.addListener(setup);
chrome.runtime.onStartup.addListener(setup);

chrome.alarms.onAlarm.addListener((a) => {
  if (a.name === 'qy-poll') refreshVocab();
});

// 后台每次被唤醒都接着等程序里的变化
watch();

let lastActivated = 0;
chrome.tabs.onActivated.addListener(() => {
  if (Date.now() - lastActivated < 5000) return;
  lastActivated = Date.now();
  refreshVocab();
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const text = (info.selectionText || '').trim();
  if (!text) return;
  const tabId = tab && tab.id;
  if (info.menuItemId === 'qy-lookup') {
    const r = await lookup(text);
    if (!r.ok) toast(tabId, r.message, 'error', r.error === 'offline' ? null : 'options');
  } else if (info.menuItemId === 'qy-add') {
    const r = await addWord(text);
    toast(tabId, r.message, r.ok ? 'ok' : 'error', r.ok || r.error === 'offline' ? null : 'options');
  }
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command === 'toggle-highlight') {
    const prefs = await getPrefs();
    await setPrefs({ highlight: !prefs.highlight });
    return;
  }
  if (command === 'lookup-selection') {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab && tab.id !== undefined) chrome.tabs.sendMessage(tab.id, { type: 'lookup-selection' }).catch(() => {});
  }
});
