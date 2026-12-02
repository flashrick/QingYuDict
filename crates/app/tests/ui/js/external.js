// W-12:在某个词典框架里放一个外部链接并点击,返回点击前后外壳和框架的地址。__DICT__ 词典编号,__URL__ 地址
var s = document.querySelector('section.qy-dict[data-dict="__DICT__"]');
var f = s && s.querySelector('iframe');
if (!f) return null;
var d = f.contentDocument;
var before = [location.href, f.contentWindow.location.href];
var a = d.createElement('a');
a.href = __URL__;
a.textContent = 'qy-w12';
d.body.appendChild(a);
a.click();
a.remove();
return before;
