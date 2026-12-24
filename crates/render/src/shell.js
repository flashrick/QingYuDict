// 结果页外壳脚本:各词典的内嵌框架与程序之间的中转站。
// 页面 → 程序:window.ipc.postMessage(JSON)
// 框架 → 外壳:同源,框架直接调用 parent.qy.*
(function () {
  var current = -1;
  // 最近一次点标签跳到的词典(短时间内以它为准)
  var chosen = null;
  var qy = {
    send: function (msg) {
      if (window.ipc) window.ipc.postMessage(JSON.stringify(msg));
    },
    lookup: function (word) {
      word = (word || '').trim();
      if (word) qy.send({ t: 'lookup', word: word });
    },
    height: function (dict, h) {
      var f = document.querySelector('#d' + dict + ' iframe');
      if (f) f.style.height = Math.ceil(h) + 'px';
    },
    // 在线词典的结果到了:显示它的占位段并加载内容
    // again:"重试"之后内容换了,框架要重新加载(第 7 阶段 D7)
    reveal: function (dict, again) {
      var s = document.getElementById('d' + dict);
      if (!s) return;
      var wait = document.getElementById('qy-wait');
      if (wait) wait.remove();
      s.hidden = false;
      var f = s.querySelector('iframe');
      if (f && again) f.src = s.dataset.src + '?again=' + Date.now();
      else if (f && !f.getAttribute('src')) f.src = s.dataset.src;
      report();
    },
    scrollTo: function (dict) {
      var s = document.getElementById('d' + dict);
      if (!s) return;
      // 点标签跳过去:排在后面的词典内容短时,滚到底它也到不了顶上,
      // 这时随后的滚动事件仍以点的这本为准,标签不会跳回上一本
      chosen = { dict: +dict, until: Date.now() + 600 };
      current = +dict;
      s.scrollIntoView({ block: 'start' });
    },
  };
  // 朗读状态(程序调用):part 是正在念的那边(source / result),没有在念时为空;error 是没念成的原因
  qy.speaking = function (part, error) {
    var bs = document.querySelectorAll('[data-speak]');
    for (var i = 0; i < bs.length; i++) {
      var on = bs[i].dataset.speak === part;
      bs[i].classList.toggle('qy-on', on);
      bs[i].title = on ? '停止' : '朗读';
    }
    var old = document.querySelector('.qy-speak-error');
    if (old) old.remove();
    var source = document.querySelector('.qy-source');
    if (error && source) {
      var d = document.createElement('div');
      d.className = 'qy-speak-error';
      d.textContent = error;
      source.after(d);
    }
  };
  window.qy = qy;

  // 当前位于顶部的词典,滚动时上报,界面据此切换标签
  function report() {
    var sections = document.querySelectorAll('section.qy-dict:not([hidden])');
    var pick = -1;
    if (chosen && Date.now() < chosen.until) {
      pick = chosen.dict;
    } else {
      chosen = null;
      for (var i = 0; i < sections.length; i++) {
        if (sections[i].getBoundingClientRect().top <= 48) pick = +sections[i].dataset.dict;
      }
      // 滚到了底:最后一本内容短、到不了顶上时,也算看到了最后一本
      var e = document.documentElement;
      if (sections.length && window.scrollY > 0 && window.innerHeight + window.scrollY >= e.scrollHeight - 2) {
        pick = +sections[sections.length - 1].dataset.dict;
      }
    }
    if (pick < 0 && sections.length) pick = +sections[0].dataset.dict;
    if (pick !== current) {
      current = pick;
      qy.send({ t: 'section', dict: pick });
    }
  }
  // 词条框架里的"查询"按钮跟着选区走,外壳一滚动就收起
  function hideSelectButtons() {
    var frames = document.querySelectorAll('iframe');
    for (var i = 0; i < frames.length; i++) {
      try {
        var w = frames[i].contentWindow;
        if (w && w.qyHideSelect) w.qyHideSelect();
      } catch (e) {}
    }
  }


  // 快捷键(第 10 阶段 K-09):焦点在词条区(WebView)时按键到不了程序,按程序给的快捷键表转发。
  // 表在 window.QY_KEYS(/qy/keys.js 给出,改了之后程序直接换掉),写法与设置文件相同,如 ctrl-shift-4
  var CODE_KEYS = {
    Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Backslash: '\\',Semicolon: ';', Quote: "'",
    Comma: ',', Period: '.', Slash: '/', Backquote: '`', ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up',
    ArrowDown: 'down', PageUp: 'pageup', PageDown: 'pagedown', Home: 'home', End: 'end', Insert: 'insert',
    Delete: 'delete', Backspace: 'backspace', Enter: 'enter', Tab: 'tab', Space: 'space', Escape: 'escape'
  };
  function comboOf(e) {
    var c = e.code || '', k;
    if (/^Key[A-Z]$/.test(c)) k = c.slice(3).toLowerCase();
    else if (/^Digit[0-9]$/.test(c)) k = c.slice(5);
    else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(c)) k = c.toLowerCase();
    else k = CODE_KEYS[c];
    // 没有 code 的按键事件(脚本派发的):退回看 key,只认字母和数字
    if (!k && !c && /^[a-z0-9]$/i.test(String(e.key))) k = String(e.key).toLowerCase();
    if (!k) return null;
    return (e.ctrlKey ? 'ctrl-' : '') + (e.altKey ? 'alt-' : '') + (e.shiftKey ? 'shift-' : '') + (e.metaKey ? 'win-' : '') + k;
  }
  // 按下的是程序的快捷键:返回它的写法,否则 null(词条框架也用这个)
  qy.matchKey = function (e) {
    var keys = window.QY_KEYS || [];
    var c = comboOf(e);
    return c && keys.indexOf(c) >= 0 ? c : null;
  };
  document.addEventListener('keydown', function (e) {
    if (e.defaultPrevented) return;
    var k = qy.matchKey(e);
    if (!k) return;
    e.preventDefault();
    qy.send({ t: 'key', k: k });
  });

  // Esc:取词框关闭(主窗口忽略,第 6 阶段 D5)
  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    hideSelectButtons();
    qy.send({ t: 'close' });
  });

  var ticking = false;
  window.addEventListener('scroll', function () {
    hideSelectButtons();
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(function () {
      ticking = false;
      report();
    });
  });
  window.addEventListener('load', function () {
    report();
    // 告诉程序页面好了:比页面先到的在线结果,这时再补一次"显示"
    // 带上自己的查询编号(地址是 /page/<编号>),程序据此判断"哪一次查询的页面加载完了"
    var m = /\/page\/(\d+)/.exec(location.pathname);
    qy.send({ t: 'ready', q: m ? +m[1] : null });
  });

  // 外壳里的链接(拼写建议、去设置)
  document.addEventListener('click', function (e) {
    var a = e.target.closest('[data-word]');
    if (a) {
      e.preventDefault();
      qy.lookup(a.dataset.word);
      return;
    }
    // data-settings 的值是要打开的设置页(如 dicts);没有值时由程序决定(翻译引擎页)
    var s = e.target.closest('[data-settings]');
    if (s) {
      e.preventDefault();
      qy.send(s.dataset.settings ? { t: 'settings', tab: s.dataset.settings } : { t: 'settings' });
      return;
    }
    // 查不到一句话时的"去翻译"(第 12 阶段 D18)
    if (e.target.closest('[data-translate]')) {
      e.preventDefault();
      qy.send({ t: 'translate' });
      return;
    }
    // 翻译出错的"重试"(第 7 阶段 D7)
    if (e.target.closest('[data-retry]')) {
      e.preventDefault();
      qy.send({ t: 'retry' });
      return;
    }
    // 朗读英文:由程序发声,再点一次停止
    var speak = e.target.closest('[data-speak]');
    if (speak) {
      e.preventDefault();
      qy.send({ t: 'speak', part: speak.dataset.speak });
      return;
    }
    // 复制译文:由程序写剪贴板(页面自己写需要额外的权限)
    var copy = e.target.closest('[data-copy]');
    if (copy) {
      e.preventDefault();
      qy.send({ t: 'copy' });
      copy.textContent = '已复制';
      copy.classList.add('qy-done');
    }
  });

  // 上报内容高度,取词框据此调整窗口高度。
  // 量 body 而不是整个文档:文档高度不会小于窗口高度,量它的话框只会变高不会变矮。
  var lastHeight = -1;
  function reportSize() {
    if (!document.body) return;
    var h = Math.ceil(document.body.getBoundingClientRect().height);
    if (h !== lastHeight) {
      lastHeight = h;
      qy.send({ t: 'size', h: h });
    }
  }
  window.addEventListener('load', function () {
    reportSize();
    if (window.ResizeObserver) new ResizeObserver(reportSize).observe(document.body);
  });
})();
