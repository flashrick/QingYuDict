// W-08:在某个词典框架里用 Range 选中一个单词,再派发 dblclick。__DICT__ 词典编号,__SKIP__ 不要的词(小写)
var s = document.querySelector('section.qy-dict[data-dict="__DICT__"]');
var d = s && s.querySelector('iframe').contentDocument;
if (!d) return null;
var skip = __SKIP__;
var roots = d.querySelectorAll('.DEF');
if (!roots.length) roots = [d.body];
for (var r = 0; r < roots.length; r++) {
  var walker = d.createTreeWalker(roots[r], NodeFilter.SHOW_TEXT);
  var node;
  while ((node = walker.nextNode())) {
    if (node.parentElement.closest('a')) continue;
    var re = /[A-Za-z]{4,}/g, m;
    while ((m = re.exec(node.data))) {
      if (skip.indexOf(m[0].toLowerCase()) >= 0) continue;
      var range = d.createRange();
      range.setStart(node, m.index);
      range.setEnd(node, m.index + m[0].length);
      var sel = d.defaultView.getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
      node.parentElement.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true, detail: 2 }));
      return m[0];
    }
  }
}
return null;
