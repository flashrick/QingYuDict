// W-03:每个词典框架的顺序、内容、高度
return Array.prototype.map.call(document.querySelectorAll('section.qy-dict'), function (s) {
  var f = s.querySelector('iframe');
  var d = f && f.contentDocument;
  return {
    dict: +s.dataset.dict,
    hidden: s.hidden,
    frame: !!f,
    text: d && d.body ? d.body.innerText.trim().length : 0,
    height: f ? f.getBoundingClientRect().height : 0,
    client: d ? d.documentElement.clientHeight : 0,
    scroll: d ? d.documentElement.scrollHeight : 0
  };
});
