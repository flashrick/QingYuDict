// 工具栏弹窗:连接状态、本网站的开关、高亮和查词的选项。
const $ = (id) => document.getElementById(id);
const send = (msg) => chrome.runtime.sendMessage(msg);
let prefs = null;
let site = null;

function setConn(st) {
  const dot = $('conn').querySelector('.dot');
  dot.className = `dot ${st.ok ? 'ok' : 'bad'}`;
  if (st.ok) {
    const cur = st.app.current ? `当前生词本「${st.app.current.name}」` : '';
    $('conn-text').textContent = `已连接轻语词典 v${st.app.version}`;
    $('conn-help').hidden = !cur;
    $('conn-help').textContent = `${cur}右键菜单“加入生词本”会加到这里`;
  } else {
    $('conn-text').textContent = st.error === 'unpaired' ? '还没有连接' : '没有连接';
    $('conn-help').hidden = false;
    $('conn-help').textContent = st.cached
      ? `${st.message}。高亮暂用上次的 ${st.cached} 个词(不认变形)。`
      : st.message;
  }
  const scope = $('scope');
  scope.length = 1;
  for (const b of (st.app && st.app.books) || []) {
    const o = document.createElement('option');
    o.value = String(b.id);
    o.textContent = `${b.name}(${b.count} 个词)`;
    scope.appendChild(o);
  }
  scope.value = String(prefs.scope);
  if (scope.value !== String(prefs.scope)) scope.value = 'all';
}

function setPrefsUi() {
  for (const k of ['highlight', 'hoverCard', 'dblclick', 'selectIcon']) $(k).checked = !!prefs[k];
  $('style').value = prefs.style;
  const off = !prefs.highlight;
  $('hoverCard').disabled = off;
  $('style').disabled = off;
  $('scope').disabled = off;
}

async function save(patch) {
  const r = await send({ type: 'setPrefs', patch });
  if (r && r.ok) prefs = r.prefs;
  setPrefsUi();
  setSite();
}

function setSite() {
  if (!site) {
    $('site-name').textContent = '这个页面不能使用扩展';
    $('site-count').textContent = 'Chrome 自己的页面、扩展商店等不允许扩展运行';
    $('site-on').disabled = true;
    return;
  }
  const disabled = (prefs.disabledSites || []).includes(site.host);
  $('site-name').textContent = site.host || '本地文件';
  $('site-on').checked = !disabled;
  $('site-count').textContent = disabled
    ? '已在这个网站停用'
    : prefs.highlight
      ? `本页高亮了 ${site.count} 处`
      : '高亮已关闭';
}

async function querySite() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || tab.id === undefined) return null;
  try {
    return await chrome.tabs.sendMessage(tab.id, { type: 'count' });
  } catch {
    return null;
  }
}

/** 程序自己管着双击、划词时说明一下(D20) */
function setHandles(h) {
  const parts = [];
  if (h && h.dblclick) parts.push('双击');
  if (h && h.selection) parts.push('划词');
  $('app-handles').hidden = parts.length === 0;
  $('app-handles').textContent = parts.length
    ? `轻语词典自己的${parts.join('、')}取词开着,网页里的${parts.length === 2 ? '双击和选中文字' : parts[0] === '双击' ? '双击' : '选中文字'}交给它,这里的对应开关暂不起作用。`
    : '';
  $('dblclick').closest('.row').classList.toggle('muted', !!(h && h.dblclick));
  $('selectIcon').closest('.row').classList.toggle('muted', !!(h && h.selection));
}

async function init() {
  const st = await send({ type: 'status' });
  prefs = st.prefs;
  setPrefsUi();
  setConn(st);
  setHandles(st.handles);
  site = await querySite();
  setSite();
}

for (const k of ['highlight', 'hoverCard', 'dblclick', 'selectIcon']) {
  $(k).addEventListener('change', (e) => save({ [k]: e.target.checked }));
}
$('style').addEventListener('change', (e) => save({ style: e.target.value }));
$('scope').addEventListener('change', (e) => save({ scope: e.target.value }));
$('site-on').addEventListener('change', (e) => {
  if (!site) return;
  const list = new Set(prefs.disabledSites || []);
  if (e.target.checked) list.delete(site.host);
  else list.add(site.host);
  save({ disabledSites: [...list] });
  // 数字过一会儿再刷新(内容脚本要重扫)
  setTimeout(async () => {
    site = (await querySite()) || site;
    setSite();
  }, 800);
});
$('open-options').addEventListener('click', () => chrome.runtime.openOptionsPage());
$('open-shortcuts').addEventListener('click', () => chrome.tabs.create({ url: 'chrome://extensions/shortcuts' }));

init();
