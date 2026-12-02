// wait 的 js 条件:每个词典框架都加载完,且框架高度与内容高度相差不超过 2 像素
var fs = document.querySelectorAll('section.qy-dict:not([hidden]) iframe');
if (!fs.length) return false;
for (var i = 0; i < fs.length; i++) {
  var d = fs[i].contentDocument;
  if (!d || d.readyState !== 'complete' || !d.body) return false;
  if (Math.abs(fs[i].getBoundingClientRect().height - d.documentElement.scrollHeight) > 2) return false;
}
return true;
