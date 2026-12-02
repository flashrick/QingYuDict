// 第 6 阶段 W-23:在某个词典框架里用 Range 选中连续的 __N__ 个词(不在链接里),再派发 mouseup。
// __DICT__ 词典编号(主窗口和取词框的外壳页面里都一样);返回选中的文字,找不到时返回 null
var s = document.querySelector('section.qy-dict[data-dict="__DICT__"]');
var d = s && s.querySelector('iframe').contentDocument;
if (!d) return null;
var n = __N__;
var re = new RegExp('[A-Za-z]{3,}(?: [A-Za-z]{2,}){' + (n - 1) + '}', 'g');
var walker = d.createTreeWalker(d.body, NodeFilter.SHOW_TEXT);
var node;
while ((node = walker.nextNode())) {
  if (node.parentElement.closest('a')) continue;
  re.lastIndex = 0;
  var m = re.exec(node.data);
  if (!m) continue;
  var range = d.createRange();
  range.setStart(node, m.index);
  range.setEnd(node, m.index + m[0].length);
  var sel = d.defaultView.getSelection();
  sel.removeAllRanges();
  sel.addRange(range);
  node.parentElement.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, cancelable: true, detail: 1 }));
  return m[0];
}
return null;
