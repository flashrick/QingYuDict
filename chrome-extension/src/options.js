// 设置页:填连接码和端口,试连成功才保存。
const $ = (id) => document.getElementById(id);
const send = (msg) => chrome.runtime.sendMessage(msg);

function show(text, ok) {
  $('result').textContent = text;
  $('result').className = `small ${ok ? 'ok-text' : 'bad-text'}`;
}

async function init() {
  const conn = await send({ type: 'getConn' });
  $('token').value = conn.token || '';
  $('port').value = conn.port || 47822;
  if (conn.token) {
    const st = await send({ type: 'status' });
    if (st.ok) show(`已连接轻语词典 v${st.app.version}`, true);
    else show(st.message, false);
  }
}

$('connect').addEventListener('click', async () => {
  const token = $('token').value.trim();
  if (!/^[0-9a-fA-F]{32,128}$/.test(token)) {
    show('连接码应为轻语词典里显示的那串十六进制数', false);
    return;
  }
  $('connect').disabled = true;
  show('正在连接…', true);
  const r = await send({ type: 'connect', token, port: Number($('port').value) || 47822 });
  $('connect').disabled = false;
  if (r.ok) {
    const cur = r.app.current ? `,当前生词本「${r.app.current.name}」` : '';
    show(`已连接轻语词典 v${r.app.version}${cur}`, true);
  } else {
    show(r.message, false);
  }
});

$('disconnect').addEventListener('click', async () => {
  await send({ type: 'disconnect' });
  $('token').value = '';
  show('已清除', true);
});

$('shortcuts').addEventListener('click', () => chrome.tabs.create({ url: 'chrome://extensions/shortcuts' }));

init();
