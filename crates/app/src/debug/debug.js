// 调试用的初始化脚本(架构文档 7.5.3):只在调试接口打开时注入。
// 在每个文档(外壳和每个词典框架)创建时执行,收集页面报错,发给程序。
// 框架里拿不到程序的消息通道,交给同源的外壳转发;框架被词典脚本导航到别的来源时就收不到了。
(function () {
  if (window.__qyDbgInstalled) return;
  window.__qyDbgInstalled = true;

  var isTop = window === window.top;
  if (isTop) {
    window.__qyDbgSend = function (e) {
      try {
        window.ipc.postMessage(JSON.stringify(e));
      } catch (x) {}
    };
  }

  // 从调用栈里找第一个带地址的位置:Promise 拒绝和 console.error 没有直接给出来源
  function where(stack) {
    var m = /(https?:\/\/[^\s()]+):(\d+):(\d+)/.exec(String(stack || ''));
    return m ? { source: m[1], line: +m[2], col: +m[3] } : { source: '', line: null, col: null };
  }

  function send(kind, message, at) {
    var e = {
      t: 'dbg',
      kind: kind,
      message: String(message).slice(0, 4000),
      source: at.source || '',
      line: at.line == null ? null : at.line,
      col: at.col == null ? null : at.col,
      frame: String(location.href)
    };
    try {
      if (isTop) window.__qyDbgSend(e);
      else if (window.top.__qyDbgSend) window.top.__qyDbgSend(e);
    } catch (x) {}
  }

  window.addEventListener('error', function (ev) {
    // 图片等资源加载失败也会触发 error(不是 ErrorEvent),那些看请求记录
    if (!(ev instanceof ErrorEvent)) return;
    send('error', ev.message, { source: ev.filename, line: ev.lineno, col: ev.colno });
  });

  window.addEventListener('unhandledrejection', function (ev) {
    var r = ev.reason;
    var text = r && (r.stack || r.message) ? r.stack || r.message : r;
    send('rejection', text, where(r && r.stack));
  });

  var original = console.error;
  console.error = function () {
    try {
      var text = Array.prototype.map
        .call(arguments, function (a) {
          return a && a.stack ? a.stack : String(a);
        })
        .join(' ');
      send('console.error', text, where(new Error().stack));
    } catch (x) {}
    return original.apply(console, arguments);
  };
})();
