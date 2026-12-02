// W-04、W-06:各框架和外壳的样式表;朗文专用类名的计算样式与对照元素比较。
// 参数(由测试程序替换):__LDOCE__ 朗文的词典编号,__OTHER__ 用来对照的另一本词典编号,__CLASS__ 类名
var ldoce = __LDOCE__, other = __OTHER__, cls = '__CLASS__';
function frameOf(k) {
  var s = document.querySelector('section.qy-dict[data-dict="' + k + '"]');
  return s && s.querySelector('iframe') && s.querySelector('iframe').contentDocument;
}
function sheets(doc) {
  return Array.prototype.map.call(doc.styleSheets, function (ss) {
    var n = -1;
    try { n = ss.cssRules.length; } catch (e) {}
    return { href: ss.href ? new URL(ss.href).pathname : null, rules: n };
  });
}
var frames = {};
document.querySelectorAll('section.qy-dict').forEach(function (s) {
  var d = frameOf(s.dataset.dict);
  if (d) frames[s.dataset.dict] = sheets(d);
});
var props = ['color', 'font-weight', 'font-size', 'font-family', 'background-color', 'display', 'text-transform'];
function pick(el) {
  var cs = el.ownerDocument.defaultView.getComputedStyle(el);
  var o = {};
  props.forEach(function (p) { o[p] = cs.getPropertyValue(p); });
  return o;
}
var ld = frameOf(ldoce), od = frameOf(other);
var target = ld && ld.querySelector('.' + cls);
var styled = null, control = null;
if (target && od) {
  styled = pick(target);
  var probe = od.createElement(target.tagName);
  probe.className = cls;
  probe.textContent = 'x';
  od.body.appendChild(probe);
  control = pick(probe);
  probe.remove();
}
var root = getComputedStyle(document.documentElement);
return {
  frames: frames,
  shell: sheets(document),
  accent: root.getPropertyValue('--accent').trim(),
  found: !!target,
  styled: styled,
  control: control
};
