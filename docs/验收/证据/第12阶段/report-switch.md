# 第 12 阶段第 2 层检查:switch

用时 8.4 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-16 | 通过 |
| W-18 | 通过 |
| W-03 | 通过 |
| W-02 | 通过 |
| W-05 | 通过 |
| W-14 | 通过 |
| W-17 | 通过 |

## W-01

- ✓ 启动后 "lookup"
- ✓ Ctrl+T → 翻译页:"translate" false {"back_enabled":false,"forward_enabled":false}
- ✓ 再按 → 查词页,后退按钮恢复:"lookup" {"back_enabled":true,"forward_enabled":false}
- ✓ set_view translate
- ✓ 点模式栏的查词:"lookup" "lookup"
- ✓ 点模式栏的翻译:"translate"
- ✓ 标题栏里没有切换:{"back_enabled":false,"forward_enabled":false}

## W-16

- ✓ 进入翻译页时输入框有焦点:true

## W-18

- 截图 w01-translate-empty.png(1672×1091)

## W-03

- ✓ Google 的译文:Ok(Object {"text": String("The quick brown fox jumps over the lazy dog."), "chars": Number(44), "over_limit": Bool(false), "source": String("auto"), "target": String("auto"), "direction": Object {"from": String("英文"), "to": String("中文"), "sends_source": Bool(false)}, "hint": String("英文 → 中文"), "submitted": String("The quick brown fox jumps over the lazy dog."), "stale": Null, "tabs": Array [Object {"key": Number(2000), "title": String("微软翻译(Azure)"), "loading": Bool(false)}, Object {"key": Number(2001), "title": String("Google"), "loading": Bool(false)}, Object {"key": Number(2003), "title": String("DeepL"), "loading": Bool(false)}], "active_tab": Number(2001), "state": String("done"), "result": String("google:The quick brown fox jumps over the lazy dog."), "message": Null, "button": Null, "results": Object {"2000": String("ok"), "2001": String("ok")}, "requests": Number(2), "timing": Object {"switch_ms": Number(30.9789), "type_ms": Number(68.3576)}, "can_translate": Bool(true), "can_clear": Bool(true), "can_copy": Bool(true), "button_loading": Bool(false), "button_enabled": Bool(true), "button_note": String(""), "count_text": String("44 / 5000"), "detect": Object {"zh": Number(0), "en": Number(110)}, "content_bounds": Object {"x": Number(56.0), "y": Number(34.0), "w": Number(1044.0), "h": Number(686.0)}, "lang_row_bounds": Object {"x": Number(62.0), "y": Number(34.0), "w": Number(1032.0), "h": Number(36.0)}, "input_bounds": Object {"x": Number(62.0), "y": Number(70.0), "w": Number(1032.0), "h": Number(89.33333587646484)}, "submit_bounds": Object {"x": Number(518.0), "y": Number(167.3333282470703), "w": Number(120.0), "h": Number(36.0)}, "clear_bounds": Object {"x": Number(1055.3333740234375), "y": Number(174.6666717529297), "w": Number(38.66666793823242), "h": Number(20.66666603088379)}, "focused": Bool(true), "selection": Object {"start": Number(0), "end": Number(0)}, "copied": Null, "lookup_button": Null, "strip": Object {"offset": Number(0.0), "max_offset": Number(0.0), "overflow": Bool(false), "fade_left": Bool(false), "fade_right": Bool(false), "list_button": Bool(false), "list_open": Bool(false), "dragging": Bool(false), "frames": Number(8), "visible": Array [Number(2000), Number(2001), Number(2003)]}})
- ✓ 回到翻译页:原文、选中的引擎、两个译文都在,没有新的请求:{"text":"The quick brown fox jumps over the lazy dog.","chars":44,"over_limit":false,"source":"auto","target":"auto","direction":{"from":"英文","to":"中文","sends_source":false},"hint":"英文 → 中文","submitted":"The quick brown fox jumps over the lazy dog.","stale":null,"tabs":[{"key":2000,"title":"微软翻译(Azure)","loading":false},{"key":2001,"title":"Google","loading":false},{"key":2003,"title":"DeepL","loading":false}],"active_tab":2001,"state":"done","result":"google:The quick brown fox jumps over the lazy dog.","message":null,"button":null,"results":{"2000":"ok","2001":"ok"},"requests":2,"timing":{"switch_ms":26.2628,"type_ms":68.3576},"can_translate":true,"can_clear":true,"can_copy":true,"button_loading":false,"button_enabled":true,"button_note":"","count_text":"44 / 5000","detect":{"zh":0,"en":110},"content_bounds":{"x":56.0,"y":34.0,"w":1044.0,"h":686.0},"lang_row_bounds":{"x":62.0,"y":34.0,"w":1032.0,"h":36.0},"input_bounds":{"x":62.0,"y":70.0,"w":1032.0,"h":89.33333587646484},"submit_bounds":{"x":518.0,"y":167.3333282470703,"w":120.0,"h":36.0},"clear_bounds":{"x":1055.3333740234375,"y":174.6666717529297,"w":38.66666793823242,"h":20.66666603088379},"focused":true,"selection":{"start":0,"end":44},"copied":null,"lookup_button":null,"strip":{"offset":0.0,"max_offset":0.0,"overflow":false,"fade_left":false,"fade_right":false,"list_button":false,"list_open":false,"dragging":false,"frames":9,"visible":[2000,2001,2003]}}

## W-02

- ✓ 切回查词页没有重新加载:query 2 标记 42

## W-05

- ✓ 查词历史只多了 went:["went", "run", "apple"]
- ✓ 后退前进只多了 went:{"items":["apple","run"],"index":1,"can_back":true,"can_forward":false} → {"items":["apple","run","went"],"index":2,"can_back":true,"can_forward":false}

## W-14

- ✓ Ctrl+2:"lookup" "history"
- ✓ Ctrl+4 → 生词本页
- ✓ 生词本页里 Ctrl+T → 翻译页
- ✓ Alt+← 和 Ctrl+D 在翻译页上没有作用
- ✓ Ctrl+K → 查词页

## W-17

- 调试接口没有 /mcp_preview;MCP 预览改由人工检查
