// 第 15 阶段 A-06:扩展的端到端测试。无界面的 Chrome(--headless=new,不在桌面上开窗口)载入扩展,
// 对着假的轻语词典接口(fake-server.mjs)检查:连接、高亮(含变形、词组、跳过输入框等)、动态内容、
// 双击查词、小卡片和移出生词本、右键菜单项、程序没运行时的提示、停用网站。
//
// 运行:node chrome-extension/tests/e2e.mjs [--chrome <chrome.exe>] [--out <证据目录>]
// 品牌版 Chrome 137 起不认 --load-extension,这里用 CDP 的 Extensions.loadUnpacked(要 --remote-debugging-pipe
// 和 --enable-unsafe-extension-debugging)。
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { startFake } from './fake-server.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const extDir = path.resolve(here, '..');
const arg = (name, def) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : def;
};
const CHROME = arg('--chrome', process.env.QY_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe');
function defaultOut() {
  try {
    // 构建目录在主项目根目录的 build\(各个 worktree 共用)
    const common = execFileSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd: extDir }).toString().trim();
    return path.join(path.dirname(common), 'build', 'qy-itest', 'stage15');
  } catch {
    return path.join(os.tmpdir(), 'qy-itest', 'stage15');
  }
}
const OUT = arg('--out', defaultOut());
const TOKEN = 'ab'.repeat(32);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---------------- CDP(管道) ----------------

class Cdp {
  constructor(proc) {
    this.w = proc.stdio[3];
    this.r = proc.stdio[4];
    this.id = 0;
    this.pending = new Map();
    this.listeners = [];
    let buf = Buffer.alloc(0);
    this.r.on('data', (chunk) => {
      buf = Buffer.concat([buf, chunk]);
      let i;
      while ((i = buf.indexOf(0)) >= 0) {
        const msg = JSON.parse(buf.subarray(0, i).toString('utf8'));
        buf = buf.subarray(i + 1);
        if (msg.id && this.pending.has(msg.id)) {
          const { resolve, reject, method } = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          if (msg.error) reject(new Error(`${method}: ${msg.error.message}`));
          else resolve(msg.result);
        } else {
          for (const l of this.listeners) l(msg);
        }
      }
    });
  }
  send(method, params = {}, sessionId) {
    const id = ++this.id;
    const msg = { id, method, params };
    if (sessionId) msg.sessionId = sessionId;
    this.w.write(JSON.stringify(msg) + '\0');
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, method });
      setTimeout(() => {
        if (this.pending.has(id)) {
          this.pending.delete(id);
          reject(new Error(`${method}: 超时`));
        }
      }, 20000);
    });
  }
  on(fn) {
    this.listeners.push(fn);
  }
}

/** 一个页面(或 service worker)的会话 */
class Page {
  constructor(cdp, sessionId) {
    this.cdp = cdp;
    this.sid = sessionId;
    this.contexts = [];
    cdp.on((m) => {
      if (m.sessionId !== sessionId) return;
      if (m.method === 'Runtime.executionContextCreated') this.contexts.push(m.params.context);
      if (m.method === 'Runtime.executionContextsCleared') this.contexts = [];
    });
  }
  send(method, params) {
    return this.cdp.send(method, params, this.sid);
  }
  async eval(expr, contextId) {
    const r = await this.send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true, contextId });
    if (r.exceptionDetails) throw new Error(`${expr.slice(0, 60)}…: ${r.exceptionDetails.exception?.description || r.exceptionDetails.text}`);
    return r.result.value;
  }
  /** 内容脚本所在的隔离环境 */
  async isolated(timeout = 8000) {
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      const c = this.contexts.find((x) => x.auxData && x.auxData.type === 'isolated' && x.name === '轻语词典助手');
      if (c) {
        try {
          if (await this.eval('typeof __qingyu === "object"', c.id)) return c.id;
        } catch {}
      }
      await sleep(100);
    }
    throw new Error('找不到内容脚本的环境');
  }
}

async function attach(cdp, targetId) {
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const p = new Page(cdp, sessionId);
  await p.send('Runtime.enable');
  return p;
}

async function openPage(cdp, url) {
  const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
  const p = await attach(cdp, targetId);
  await p.send('Page.enable');
  await p.send('Emulation.setDeviceMetricsOverride', { width: 1000, height: 800, deviceScaleFactor: 1, mobile: false });
  await p.send('Page.navigate', { url });
  return p;
}

async function waitFor(fn, timeout = 6000, step = 100) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    last = await fn();
    if (last) return last;
    await sleep(step);
  }
  return last;
}

// ---------------- 报告 ----------------

const results = [];
function check(id, ok, detail) {
  results.push({ id, ok: !!ok, detail });
  console.log(`${ok ? '通过' : '不通过'}  ${id}  ${detail}`);
}

// ---------------- 测试 ----------------

async function main() {
  fs.mkdirSync(OUT, { recursive: true });
  const fake = await startFake({ token: TOKEN, pagesDir: path.join(here, 'pages') });
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'qy-ext-e2e-'));
  const proc = spawn(
    CHROME,
    [
      '--headless=new',
      '--remote-debugging-pipe',
      '--enable-unsafe-extension-debugging',
      `--user-data-dir=${profile}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-sync',
      '--disable-background-networking',
      '--disable-component-update',
      '--mute-audio',
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], windowsHide: true },
  );
  let stderr = '';
  proc.stderr.on('data', (d) => (stderr += d));
  const cdp = new Cdp(proc);
  try {
    const version = await cdp.send('Browser.getVersion');
    console.log(`Chrome ${version.product}`);
    const { id: extId } = await cdp.send('Extensions.loadUnpacked', { path: extDir });
    check('E-01', /^[a-p]{32}$/.test(extId), `载入扩展,编号 ${extId}`);

    // 连接:在设置页里填连接码、点连接
    const opt = await openPage(cdp, `chrome-extension://${extId}/src/options.html`);
    await sleep(800);
    await opt.eval(`document.getElementById('port').value = '${fake.port}'; document.getElementById('token').value = 'nothex'; document.getElementById('connect').click(); 1`);
    const bad = await waitFor(() => opt.eval(`document.getElementById('result').textContent`), 3000);
    await opt.eval(`document.getElementById('token').value = '${'cd'.repeat(32)}'; document.getElementById('connect').click(); 1`);
    const wrong = await waitFor(async () => {
      const t = await opt.eval(`document.getElementById('result').textContent`);
      return t.includes('连接码不对') ? t : null;
    }, 5000);
    await opt.eval(`document.getElementById('token').value = '${TOKEN}'; document.getElementById('connect').click(); 1`);
    const ok = await waitFor(async () => {
      const t = await opt.eval(`document.getElementById('result').textContent`);
      return t.includes('已连接') ? t : null;
    }, 5000);
    check('E-02', bad && bad.includes('十六进制') && wrong && ok, `格式不对:“${bad}”;错的连接码:“${wrong}”;对的:“${ok}”`);
    // GET 请求不带 Origin;带了的必须是本扩展
    const origins = [...new Set(fake.state.calls.map((c) => c.origin || '(无)'))];
    check('E-03', origins.every((o) => o === '(无)' || o === `chrome-extension://${extId}`) && origins.includes(`chrome-extension://${extId}`), `请求的来源 ${JSON.stringify(origins)}`);

    // 高亮
    const page = await openPage(cdp, `http://127.0.0.1:${fake.port}/pages/article.html`);
    const ctx = await page.isolated();
    await waitFor(() => page.eval('__qingyu.count() >= 10', ctx), 8000);
    const words = await page.eval('__qingyu.words()', ctx);
    const want = ['study', 'mice', 'studies', 'mice', 'went', 'went', 'gave up', 'study', 'ephemeral', 'giving up', 'Mouse'];
    const sorted = (a) => [...a].map((x) => x.toLowerCase()).sort().join(',');
    check('E-04', sorted(words) === sorted(want), `高亮了 ${words.length} 处:${words.join('、')}`);
    const registry = await page.eval(`(() => { const h = CSS.highlights.get('qingyu-bg'); return h ? h.size : -1; })()`);
    check('E-05', registry === words.length, `网页里 CSS.highlights 的 qingyu-bg 有 ${registry} 个范围(高亮真的画在网页上,DOM 没改)`);
    const domClean = await page.eval(`document.querySelectorAll('mark, span[class*=qingyu], [data-qingyu]').length === 0 && document.getElementById('p1').childNodes.length === 1`);
    check('E-06', domClean, '网页的 DOM 没有被改(段落里仍只有一个文字节点)');
    const shot = await page.send('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(OUT, 'e2e-highlight.png'), Buffer.from(shot.data, 'base64'));

    // 动态加入的段落
    await page.eval(`(() => { const p = document.createElement('p'); p.id = 'p4'; p.textContent = 'Later they studied more and went home.'; document.body.appendChild(p); return 1; })()`);
    const dyn = await waitFor(async () => {
      const w = await page.eval('__qingyu.words()', ctx);
      return w.includes('studied') && w.includes('went') && w.length === words.length + 2 ? w : null;
    }, 4000);
    check('E-07', !!dyn, `动态加入的段落也高亮:${dyn ? dyn.slice(-2).join('、') : '没有'}`);

    // 双击查词:先找到 library 这个词的位置
    const rectOf = (id, word) =>
      page.eval(`(() => { const n = document.getElementById('${id}').firstChild; const i = n.nodeValue.indexOf('${word}'); const r = document.createRange(); r.setStart(n, i); r.setEnd(n, i + ${word.length}); const b = r.getBoundingClientRect(); return {x: b.left + b.width / 2, y: b.top + b.height / 2}; })()`);
    const lib = await rectOf('p3', 'library');
    const before = fake.state.calls.filter((c) => c.op === '/api/lookup').length;
    for (const clickCount of [1, 2]) {
      await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: lib.x, y: lib.y, button: 'left', clickCount });
      await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: lib.x, y: lib.y, button: 'left', clickCount });
    }
    const looked = await waitFor(() => {
      const l = fake.state.calls.filter((c) => c.op === '/api/lookup');
      return l.length > before ? l[l.length - 1] : null;
    }, 3000);
    check('E-08', looked && looked.body.text === 'library', `双击 library → 接口收到 lookup ${JSON.stringify(looked && looked.body)}`);

    // 双击输入框里的词不查
    const n0 = fake.state.calls.filter((c) => c.op === '/api/lookup').length;
    const ta = await page.eval(`(() => { const b = document.getElementById('ta').getBoundingClientRect(); return {x: b.left + 20, y: b.top + 12}; })()`);
    for (const clickCount of [1, 2]) {
      await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: ta.x, y: ta.y, button: 'left', clickCount });
      await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: ta.x, y: ta.y, button: 'left', clickCount });
    }
    await sleep(600);
    check('E-09', fake.state.calls.filter((c) => c.op === '/api/lookup').length === n0, '双击输入框里的词不查');

    // 拖选后出“查”图标,点它查词
    const g1 = await rectOf('p3', 'garden');
    const w1 = await rectOf('p3', 'window');
    await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: g1.x - 25, y: g1.y, button: 'left', clickCount: 1 });
    await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: w1.x, y: w1.y, button: 'left' });
    await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: w1.x + 25, y: w1.y, button: 'left' });
    await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: w1.x + 25, y: w1.y, button: 'left', clickCount: 1 });
    await sleep(200);
    const hasIcon = await page.eval(`__qingyu.shadowText().includes('查')`, ctx);
    const n1 = fake.state.calls.filter((c) => c.op === '/api/lookup').length;
    await page.eval(`__qingyu.shadowClick('.icon')`, ctx);
    const viaIcon = await waitFor(() => {
      const l = fake.state.calls.filter((c) => c.op === '/api/lookup');
      return l.length > n1 ? l[l.length - 1] : null;
    }, 3000);
    check('E-10', hasIcon && viaIcon && viaIcon.body.text === 'garden, window', `选中文字后出图标,点击查询 ${JSON.stringify(viaIcon && viaIcon.body)}`);

    // 鼠标停在生词上 → 卡片;移出生词本 → 高亮消失
    await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 5, y: 5 });
    const st = await rectOf('p1', 'studies');
    const hit = await page.eval(`(__qingyu.hitTest(${st.x}, ${st.y}) || {}).word`, ctx);
    await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: st.x, y: st.y });
    const cardText = await waitFor(async () => {
      const t = await page.eval('__qingyu.shadowText()', ctx);
      return t.includes('查过 3 次') ? t : null;
    }, 3000);
    check('E-11', hit === 'study' && cardText && cardText.includes('studies') && cardText.includes('默认生词本'), `停在 studies 上:命中 ${hit},卡片“${cardText}”`);
    const shot2 = await page.send('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(OUT, 'e2e-card.png'), Buffer.from(shot2.data, 'base64'));
    const buttons = await page.eval('__qingyu.shadowButtons()', ctx);
    await page.eval(`__qingyu.shadowClick('.card button:not(.primary)')`, ctx);
    const gone = await waitFor(async () => {
      const w = await page.eval('__qingyu.words()', ctx);
      return w.every((x) => !/^stud/i.test(x)) ? w : null;
    }, 5000);
    const removedCall = fake.state.calls.find((c) => c.op === '/api/vocab/remove');
    check('E-12', buttons.includes('移出生词本') && removedCall && removedCall.body.word === 'study' && gone, `点“移出生词本”后 study、studies、studied 都不再高亮:剩 ${gone ? gone.join('、') : '?'}`);

    // 右键菜单的两项存在
    const targets = (await cdp.send('Target.getTargets')).targetInfos;
    const sw = targets.find((t) => t.type === 'service_worker' && t.url.startsWith(`chrome-extension://${extId}/`));
    let menus = 'no service worker';
    if (sw) {
      const swp = await attach(cdp, sw.targetId);
      menus = await swp.eval(`Promise.all(['qy-lookup', 'qy-add'].map((id) => new Promise((res) => chrome.contextMenus.update(id, {}, () => res(chrome.runtime.lastError ? 'missing' : 'ok')))))`);
      // 右键“加入生词本”走的同一个函数
      const add = await swp.eval(`new Promise((res) => chrome.runtime.onMessage.hasListeners() ? res('ok') : res('no'))`);
      menus = `${menus.join(',')} / listener ${add}`;
    }
    check('E-13', menus.startsWith('ok,ok'), `右键菜单项:${menus}`);

    // 在程序里加的词(版本号变了):挂着的 wait 马上回,网页马上跟上(D14),不靠定时器、不用切标签页
    const waits = fake.state.calls.filter((c) => c.op === '/api/wait').length;
    const t14 = Date.now();
    fake.state.books[0].words.unshift('library');
    fake.state.rev++;
    fake.changed();
    const lib2 = await waitFor(async () => (await page.eval('__qingyu.words()', ctx)).includes('library'), 4000, 50);
    const ms14 = Date.now() - t14;
    check('E-14', lib2 && ms14 < 1500 && waits > 0, `程序里新加的 library ${ms14} 毫秒后高亮(之前挂了 ${waits} 次 wait)`);
    // 再在程序里取消收藏:同样马上消失
    const t14b = Date.now();
    fake.state.books[0].words = fake.state.books[0].words.filter((w) => w !== 'library');
    fake.state.rev++;
    fake.changed();
    const lib3 = await waitFor(async () => !(await page.eval('__qingyu.words()', ctx)).includes('library'), 4000, 50);
    const ms14b = Date.now() - t14b;
    check('E-14', lib3 && ms14b < 1500, `取消收藏后 ${ms14b} 毫秒高亮消失`);

    // 程序自己的双击、划词取词开着:网页里的双击、选中文字交给程序,扩展不查、不出图标(D20)
    fake.state.select = { double: true, drag: true, excluded: [] };
    fake.state.selectRev++;
    fake.changed();
    const handed = await waitFor(() => page.eval('__qingyu.state.app.dblclick && __qingyu.state.app.selection', ctx), 3000, 50);
    const n18 = fake.state.calls.filter((c) => c.op === '/api/lookup').length;
    const lib4 = await rectOf('p3', 'library');
    for (const clickCount of [1, 2]) {
      await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: lib4.x, y: lib4.y, button: 'left', clickCount });
      await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: lib4.x, y: lib4.y, button: 'left', clickCount });
    }
    const g2 = await rectOf('p3', 'garden');
    await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: g2.x - 25, y: g2.y, button: 'left', clickCount: 1 });
    await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: g2.x + 25, y: g2.y, button: 'left' });
    await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: g2.x + 25, y: g2.y, button: 'left', clickCount: 1 });
    await sleep(600);
    const icon18 = await page.eval('__qingyu.hasIcon()', ctx);
    const quiet = fake.state.calls.filter((c) => c.op === '/api/lookup').length === n18;
    // 程序的排除列表里有 chrome.exe:又由扩展自己管
    fake.state.select = { double: true, drag: true, excluded: ['chrome.exe'] };
    fake.state.selectRev++;
    fake.changed();
    const back = await waitFor(() => page.eval('!__qingyu.state.app.dblclick && !__qingyu.state.app.selection', ctx), 3000, 50);
    check('E-18', handed && quiet && !icon18 && back, `程序开着双击、划词:交给程序 ${handed},双击和选中后没有查词 ${quiet},没出图标 ${!icon18};排除 chrome.exe 后扩展又自己管 ${back}`);
    fake.state.select = { double: false, drag: false, excluded: [] };
    fake.state.selectRev++;
    fake.changed();
    await waitFor(() => page.eval('!__qingyu.state.app.dblclick', ctx), 3000, 50);

    // 程序没运行:查词出提示
    await new Promise((r) => fake.server.close(r));
    fake.server.closeAllConnections?.();
    await page.eval(`__qingyu.shadowClick('.toast button:last-child')`, ctx);
    const win = await rectOf('p3', 'window');
    for (const clickCount of [1, 2]) {
      await page.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: win.x, y: win.y, button: 'left', clickCount });
      await page.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: win.x, y: win.y, button: 'left', clickCount });
    }
    const offline = await waitFor(async () => {
      const t = await page.eval('__qingyu.shadowText()', ctx);
      return t.includes('没有运行') ? t : null;
    }, 6000);
    check('E-15', !!offline, `程序没运行时双击:提示“${offline}”`);
    const offlineWords = await page.eval('__qingyu.count()', ctx);
    check('E-16', offlineWords > 0, `程序没运行时已有的高亮还在(${offlineWords} 处)`);

    // 停用这个网站
    await opt.eval(`chrome.storage.sync.get('prefs').then(({prefs}) => chrome.storage.sync.set({prefs: {...(prefs || {}), disabledSites: ['127.0.0.1']}})).then(() => 1)`);
    const off = await waitFor(async () => (await page.eval('__qingyu.count()', ctx)) === 0, 3000);
    const reg = await page.eval(`CSS.highlights.has('qingyu-bg')`);
    check('E-17', off && !reg, '停用本网站后高亮全部去掉');
  } catch (e) {
    check('E-xx', false, `出错:${e.stack || e}`);
    if (stderr) console.log(stderr.slice(-2000));
  } finally {
    try {
      await cdp.send('Browser.close');
    } catch {}
    await sleep(500);
    proc.kill();
    try {
      fake.server.close();
    } catch {}
    try {
      fs.rmSync(profile, { recursive: true, force: true });
    } catch {}
  }
  const failed = results.filter((r) => !r.ok);
  const report = [
    '# 第 15 阶段 扩展端到端测试(A-06)',
    '',
    `时间:${new Date().toISOString()}`,
    '',
    '| 编号 | 结果 | 说明 |',
    '|---|---|---|',
    ...results.map((r) => `| ${r.id} | ${r.ok ? '通过' : '**不通过**'} | ${String(r.detail).replace(/\|/g, '\\|').replace(/\n/g, ' ')} |`),
    '',
    `合计 ${results.length} 项,不通过 ${failed.length} 项。截图:e2e-highlight.png、e2e-card.png`,
  ].join('\n');
  fs.writeFileSync(path.join(OUT, 'e2e-report.md'), report);
  console.log(`\n报告:${path.join(OUT, 'e2e-report.md')}`);
  process.exit(failed.length ? 1 : 0);
}

main();
