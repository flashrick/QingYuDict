// 词条页脚本:每本词典的内嵌框架里各一份。不修改词典内容,只处理交互。
(function () {
  // 所在窗口:取词框的 WebView 带初始化脚本 window.__qyWindow = "popup"(第 7 阶段 D5)
  document.documentElement.dataset.qyWindow = window.__qyWindow || 'main';
  var parts = location.pathname.split('/'); // /entry/<查询>/<词典>
  var dict = +parts[3];
  var shell = window.parent && window.parent.qy;

  function lookup(word) {
    if (shell) shell.lookup(decodeURIComponent(word));
  }

  function scrollToAnchor(name) {
    var el = document.getElementById(name) || document.querySelector('[name="' + name + '"]');
    if (el) el.scrollIntoView({ block: 'start' });
  }

  // 播放被浏览器拒绝(自动播放限制、格式不支持)时,play() 返回的 Promise 会被拒绝;
  // 不处理就成了未处理的拒绝,算作页面报错
  // 词典自带的脚本可能也给发音链接绑了播放,或同一次点击被处理了两遍:
  // 同一地址 400 毫秒内只播一次,点击也不再往下传给词典自己的处理
  var lastUrl = '', lastTime = 0;
  function playUrl(url) {
    var now = Date.now();
    if (url === lastUrl && now - lastTime < 400) return;
    lastUrl = url;
    lastTime = now;
    try {
      var a = audioFor(url);
      a.currentTime = 0;
      var p = a.play();
      if (p && p.catch) p.catch(function () {});
    } catch (e) {}
  }

  // 同一地址只建一个 Audio,反复播放不再重新下载
  var audios = {};
  function audioFor(url) {
    var a = audios[url];
    if (!a) {
      a = new Audio();
      a.preload = 'auto';
      a.src = url;
      audios[url] = a;
    }
    return a;
  }

  // 在线词典的发音(B-08):原来点了才下载,要等 1~2 秒。页面出来就预先下载,点击时直接播
  function preloadAudio() {
    var list = document.querySelectorAll('[data-audio]');
    for (var i = 0; i < list.length; i++) {
      try {
        audioFor(list[i].dataset.audio);
      } catch (e) {}
    }
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', preloadAudio);
  else preloadAudio();

  function play(path) {
    // 相对路径按 <base> 解析到该词典的 MDD 资源
    playUrl(path.replace(/^[\\/]+/, ''));
  }

  document.addEventListener(
    'click',
    function (e) {
      // 在线词典模板里的发音按钮:地址是完整的网址,原样播放
      var audio = e.target.closest('[data-audio]');
      if (audio) {
        e.preventDefault();
        e.stopPropagation();
        playUrl(audio.dataset.audio);
        return;
      }
      var a = e.target.closest('a[href]');
      if (!a) return;
      var href = a.getAttribute('href');
      var m;
      if ((m = /^(?:entry|bword):\/\/#(.*)$/i.exec(href)) || (m = /^#(.+)$/.exec(href))) {
        e.preventDefault();
        scrollToAnchor(decodeURIComponent(m[1]));
      } else if ((m = /^(?:entry|bword):\/\/(.+)$/i.exec(href))) {
        e.preventDefault();
        lookup(m[1]);
      } else if ((m = /^sound:\/\/(.+)$/i.exec(href))) {
        e.preventDefault();
        e.stopPropagation();
        play(decodeURIComponent(m[1]));
      } else if (/^(https?:)?\/\//i.test(href) || /^[a-z]+:/i.test(href)) {
        // 外部链接暂不在词条区内打开
        e.preventDefault();
        if (shell) shell.send({ t: 'external', url: href });
      }
    },
    true
  );

  // 双击单词:在本窗口查该词(程序那边再做一次清理)
  document.addEventListener('dblclick', function () {
    hideButton();
    var s = String(window.getSelection() || '').trim();
    if (s && s.length < 64 && shell) shell.lookup(s);
  });

  // 选中 1 ~ 3 个词时,在选区末尾旁边显示一个"查询"小按钮(第 6 阶段 D10)。
  // 按钮放在 Shadow DOM 里,不受词典自带样式影响;颜色取外壳页面的主题变量。
  var button = null;
  function hideButton() {
    if (button) {
      button.remove();
      button = null;
    }
  }
  window.qyHideSelect = hideButton;

  function themeVar(name, fallback) {
    try {
      var v = getComputedStyle(window.parent.document.documentElement).getPropertyValue(name).trim();
      return v || fallback;
    } catch (e) {
      return fallback;
    }
  }

  function showButton() {
    var sel = window.getSelection();
    var text = String(sel || '').replace(/\s+/g, ' ').trim();
    var words = text ? text.split(' ').length : 0;
    if (!text || words > 3 || text.length > 64 || !sel.rangeCount) {
      hideButton();
      return;
    }
    var rects = sel.getRangeAt(0).getClientRects();
    var r = rects[rects.length - 1];
    if (!r) return;
    hideButton();
    var host = document.createElement('qy-select');
    var left = Math.max(0, Math.min(r.right + 4, document.documentElement.clientWidth - 56));
    host.style.cssText =
      'position:absolute!important;z-index:2147483647!important;margin:0!important;padding:0!important;' +
      'left:' + (left + window.scrollX) + 'px!important;top:' + (r.bottom + window.scrollY + 2) + 'px!important;';
    // 这本词典开了反色:按钮也被反转了,再反转回来
    if (/invert/.test(getComputedStyle(document.documentElement).filter)) {
      host.style.filter = 'invert(1) hue-rotate(180deg)';
    }
    var root = host.attachShadow({ mode: 'open' });
    var style = document.createElement('style');
    style.textContent =
      'button{all:initial;cursor:pointer;font:12px ' + themeVar('--font-ui', 'sans-serif') + ';' +
      'padding:2px 8px;border-radius:' + themeVar('--radius-button', '4px') + ';' +
      'background:' + themeVar('--accent', '#2b6cb0') + ';color:' + themeVar('--accent-on', '#fff') + ';' +
      'box-shadow:0 1px 3px rgba(0,0,0,.25)}';
    var b = document.createElement('button');
    b.textContent = '查询';
    // 按下时不让选区消失
    b.addEventListener('mousedown', function (e) {
      e.preventDefault();
      e.stopPropagation();
    });
    b.addEventListener('click', function (e) {
      e.preventDefault();
      e.stopPropagation();
      hideButton();
      if (shell) shell.lookup(text);
    });
    root.appendChild(style);
    root.appendChild(b);
    document.body.appendChild(host);
    button = host;
  }

  document.addEventListener('mouseup', function (e) {
    // 双击(第二次松开)已经查词了,不显示按钮
    if (e.detail >= 2) return;
    if (button && e.composedPath().indexOf(button) >= 0) return;
    setTimeout(showButton, 0);
  });
  document.addEventListener('keyup', function (e) {
    if (e.shiftKey || e.key === 'Shift') showButton();
  });
  document.addEventListener('mousedown', function (e) {
    if (button && e.composedPath().indexOf(button) < 0) hideButton();
  });
  document.addEventListener('selectionchange', function () {
    if (button && !String(window.getSelection() || '').trim()) hideButton();
  });

  // 在线词典出错页的"重试"(第 7 阶段 D7)
  document.addEventListener('click', function (e) {
    var r = e.target.closest && e.target.closest('[data-retry]');
    if (!r) return;
    e.preventDefault();
    if (shell) shell.send({ t: 'retry', dict: dict });
  });


  // 快捷键(第 10 阶段 K-09):按外壳的快捷键表转发(表和匹配都在 shell.js)
  document.addEventListener('keydown', function (e) {
    if (e.defaultPrevented || !shell || !shell.matchKey) return;
    var k = shell.matchKey(e);
    if (!k) return;
    e.preventDefault();
    shell.send({ t: 'key', k: k });
  });

  // Esc:取词框关闭(主窗口忽略这条消息,第 6 阶段 D5)。页面自己处理了的 Esc 不算
  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    hideButton();
    if (shell) shell.send({ t: 'close' });
  });

  // 上报高度,外壳据此撑开框架
  function reportHeight() {
    if (!shell) return;
    var h = Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0);
    shell.height(dict, h);
  }
  // 观察到尺寸变化时推到下一个任务再上报:在回调里直接改外壳里框架的高度,
  // 会让外壳在同一轮里再次变化,浏览器报"ResizeObserver loop completed with undelivered notifications"。
  // 用 setTimeout 而不是 requestAnimationFrame:窗口隐藏(在托盘里)时后者不执行
  var pending = false;
  function scheduleHeight() {
    if (pending) return;
    pending = true;
    setTimeout(function () {
      pending = false;
      reportHeight();
    }, 0);
  }
  if (window.ResizeObserver) new ResizeObserver(scheduleHeight).observe(document.documentElement);
  window.addEventListener('load', reportHeight);
  reportHeight();
})();
