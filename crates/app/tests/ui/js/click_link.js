// W-07、W-13:在某个词典框架里点第一条符合条件的链接。
// __DICT__ 词典编号,__PATTERN__ 链接地址要匹配的正则(字符串),__SKIP__ 不要的目标(小写)
var s = document.querySelector('section.qy-dict[data-dict="__DICT__"]');
var d = s && s.querySelector('iframe').contentDocument;
if (!d) return null;
var re = new RegExp(__PATTERN__, 'i'), skip = __SKIP__;
var links = d.querySelectorAll('a[href]');
for (var i = 0; i < links.length; i++) {
  var href = links[i].getAttribute('href'), m = re.exec(href);
  if (!m) continue;
  var target = decodeURIComponent(m[1]);
  if (skip.indexOf(target.toLowerCase()) >= 0) continue;
  links[i].click();
  return { href: href, target: target };
}
return null;
