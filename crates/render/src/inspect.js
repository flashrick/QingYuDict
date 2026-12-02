// MCP 的 inspect_entry:在主窗口的外壳页面里执行,把某本词典的词条走一遍(第 8 阶段 D8)。
// 程序内置的固定脚本;唯一的参数是词典编号,由程序以数字替换 __QY_DICT__。
// 只读,不改页面。整理和截断在 Rust 里做(render::inspect),这里只粗略设上限,免得回传太多。
(() => {
  const dict = __QY_DICT__;
  const section = document.querySelector('section.qy-dict[data-dict="' + dict + '"]');
  if (!section) return { error: "no_section" };
  const frame = section.querySelector("iframe");
  const doc = frame && frame.contentDocument;
  if (!doc || !doc.body) return { error: "not_loaded" };
  const sheets = [];
  for (const s of doc.styleSheets) {
    let rules = -1;
    try { rules = s.cssRules.length; } catch (e) {}
    sheets.push({ href: s.href ? new URL(s.href).pathname : "(内嵌)", rules });
  }
  const classes = {};
  const nodes = [];
  const MAX_NODES = 5000, MAX_DEPTH = 12;
  const walk = (el, depth) => {
    for (const c of el.classList) classes[c] = (classes[c] || 0) + 1;
    if (nodes.length < MAX_NODES && depth <= MAX_DEPTH) {
      let label = el.tagName.toLowerCase();
      for (const c of el.classList) label += "." + c;
      if (el.id) label += "#" + el.id;
      let text = "";
      for (const n of el.childNodes) if (n.nodeType === 3) text += n.nodeValue;
      nodes.push([depth, label, text.replace(/\s+/g, " ").trim().slice(0, 80)]);
    }
    for (const child of el.children) {
      if (child.tagName === "SCRIPT" || child.tagName === "STYLE") continue;
      walk(child, depth + 1);
    }
  };
  walk(doc.body, 0);
  return { sheets, classes, nodes };
})()
