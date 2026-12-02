# 第 7 阶段第 2 层检查:translate

用时 61.7 秒。

| 编号 | 结果 |
|---|---|
| W-19 | 通过 |
| W-14 | 通过 |
| W-18 | 通过 |
| W-15 | 通过 |
| W-16 | 通过 |
| W-17 | 通过 |
| W-20 | 通过 |
| W-22 | 通过 |
| W-21 | 通过 |
| W-24 | 通过 |
| A-04 | 通过 |
| A-05 | 通过 |

## W-19

- ✓ 没有引擎:Ok("the quick brown fox\n还没有可用的翻译引擎\n去设置")
- ✓ 密钥还在、只是停用时同样是"还没有可用的翻译引擎"

## W-14

- ✓ 顺序 [String("azure"), String("google"), String("youdao"), String("deepl")]
- ✓ 翻译状态、四个引擎、Azure 在前:[2000, 2001, 2002, 2003] 2000
- ✓ 原文 "the quick brown fox",译文 Ok("the quick brown fox\nazure:the quick brown fox\n复制译文")
- ✓ 切到 google:各收到一个请求、译文是这一家的
- ✓ 切到 youdao:各收到一个请求、译文是这一家的
- ✓ 切到 deepl:各收到一个请求、译文是这一家的
- ✓ 切回 Azure 不再发请求
- ✓ Azure 的请求满足 A-09
- ✓ 有道的请求满足 A-09
- ✓ DeepL 用 :fx 结尾的密钥时请求到 /deepl-free

## W-18

- ✓ clipboard Ok(Object {"mode": String("memory"), "writes": Number(1), "last": String("azure:the quick brown fox")}),按钮 "已复制"
- ✓ 系统剪贴板的序号不变

## W-15

- ✓ 中文句子的目标语言 [Some("en"), Some("en"), Some("en"), Some("EN-US")]

## W-16

- ✓ B 回没有之后翻译 xyzzyq:Ok("xyzzyq\nazure:xyzzyq\n复制译文")

## W-17

- ✓ bad-azure-key:Ok("the quick brown fox\nBing(Azure 翻译) 的密钥无效,请检查后重新填写\n去设置"),按钮 [data-settings]
- ✓ bad-azure-key:切走再切回,重新请求 0 次
- ✓ 去设置 → 主窗口 view 为 settings/translate
- ✓ down-azure-key:Ok("the quick brown fox\n连不上 Bing(Azure 翻译):服务器返回 503\n重试"),按钮 [data-retry]
- ✓ down-azure-key:切走再切回,重新请求 1 次
- ✓ 点重试 → 再发一次,显示译文
- ✓ slow-azure-key:Ok("the quick brown fox\n连不上 Bing(Azure 翻译):请求超时\n重试"),按钮 [data-retry]
- ✓ slow-azure-key:切走再切回,重新请求 1 次
- ✓ junk-azure-key:Ok("the quick brown fox\nBing(Azure 翻译) 返回的内容无法识别"),按钮 
- ✓ junk-azure-key:切走再切回,重新请求 0 次

## W-20

- ✓ 四家,Azure 已启用、已填密钥、区域没填:{"id":"azure","name":"Bing(Azure 翻译)","position":0,"enabled":true,"configured":true,"can_enable":true,"key_url":"https://azure.microsoft.com/products/ai-services/ai-translator","fields":[{"id":"key","label":"密钥","required":true,"secret":true,"filled":true},{"id":"region","label":"区域(如 eastasia;全球资源可不填)","required":false,"secret":false,"filled":false}],"test":{"state":"idle","message":null}}
- ✓ 清空 Google 的密钥后自动停用:{"id":"google","name":"Google","position":1,"enabled":false,"configured":false,"can_enable":false,"key_url":"https://cloud.google.com/translate","fields":[{"id":"key","label":"API 密钥","required":true,"secret":true,"filled":false}],"test":{"state":"idle","message":null}}
- ✓ 没填密钥时启用无效
- ✓ settings.toml 的 [[translator]]:[("deepl", true), ("azure", true), ("google", true), ("youdao", true)]
- ✓ 取词框的引擎标签跟着变:["DeepL", "Bing(Azure 翻译)", "Google", "有道"]
- ✓ 越界 → 400:Err("POST /action/translator_move: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"位置应为 0 到 3\"}}")
- ✓ 没有这个引擎 → 404:Err("POST /action/translator_move: HTTP 404 {\"error\":{\"code\":\"not_found\",\"message\":\"没有这个翻译引擎: nope\"}}")
- ✓ 测试正常的密钥:Ok(Object {"state": String("passed"), "message": String("可以使用:hello → azure:hello")})
- ✓ 测试无效的密钥:Ok(Object {"state": String("failed"), "message": String("不能使用:Bing(Azure 翻译) 的密钥无效,请检查后重新填写")})
- ✓ 申请密钥只记录、不打开:["https://azure.microsoft.com/products/ai-services/ai-translator"]

## W-22

- ✓ 关框 3 秒后:popups 0,等在线结束 Ok(Object {"ok": Bool(true), "waited_ms": Number(1), "state": Object {"api": Number(1), "pid": Number(7040), "test_mode": Bool(true), "data_dirs": Object {"config": String("E:\\tmp\\qingyu-tests\\25304-stage7-translate\\config"), "cache": String("E:\\tmp\\qingyu-tests\\25304-stage7-translate\\cache"), "index": String("E:\\tmp\\qingyu-tests\\25304-stage7-translate\\cache\\index"), "webview": String("E:\\tmp\\qingyu-tests\\25304-stage7-translate\\cache\\webview")}, "devtools": Object {"port": Number(2264)}, "window": Object {"hwnd": Number(6817376), "outer": Object {"x": Number(444), "y": Number(219), "width": Number(1672), "height": Number(1091)}, "content": Object {"x": Number(303.3333435058594), "y": Number(146.0), "width": Number(1100.0), "height": Number(720.0)}, "scale": Number(1.5), "visible": Bool(true), "minimized": Bool(false), "maximized": Bool(false), "active": Bool(false)}, "view": String("lookup"), "status": String(""), "search": Object {"text": String("")}, "candidates": Object {"count": Number(0), "selected": Null, "items": Array []}, "current": Object {"word": Null, "query": Number(0), "page_url": String("http://dict.localhost/page/0"), "page_ready": Bool(true), "tabs": Array [], "active_tab": Null}, "history": Object {"items": Array [], "index": Null, "can_back": Bool(false), "can_forward": Bool(false)}, "dicts": Array [Object {"slot": Number(1), "key": Number(0), "name": String("LDOCE5++ En-Cn V2.15"), "path": String("D:\\Program Files\\pack_en\\content\\LDOCE 5++ V2.15/LDOCE5++ V 2-15.mdx"), "kind": String("local"), "enabled": Bool(true), "can_enable": Bool(true), "invert_dark": Bool(false), "state": String("ready"), "description": String("28.3 万词条 · 含资源文件"), "progress": Null, "progress_updates": Number(0), "started_ms": Number(925.6658), "ready_ms": Number(960.386), "error": Null, "error_kind": Null, "error_detail": Null, "entries": Number(283110), "has_mdd": Bool(true)}, Object {"slot": Number(2), "key": Number(1), "name": String("牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）"), "path": String("D:\\Program Files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx"), "kind": String("local"), "enabled": Bool(true), "can_enable": Bool(true), "invert_dark": Bool(false), "state": String("ready"), "description": String("27.0 万词条"), "progress": Null, "progress_updates": Number(0), "started_ms": Number(925.701), "ready_ms": Number(960.5683), "error": Null, "error_kind": Null, "error_detail": Null, "entries": Number(269808), "has_mdd": Bool(false)}, Object {"slot": Number(3), "key": Number(2), "name": String("21世纪英汉汉英双向词典"), "path": String("D:\\Program Files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx"), "kind": String("local"), "enabled": Bool(true), "can_enable": Bool(true), "invert_dark": Bool(false), "state": String("ready"), "description": String("20.6 万词条"), "progress": Null, "progress_updates": Number(0), "started_ms": Number(925.7104), "ready_ms": Number(960.674), "error": Null, "error_kind": Null, "error_detail": Null, "entries": Number(206182), "has_mdd": Bool(false)}, Object {"slot": Number(4), "key": Number(1000), "name": String("Bing 词典"), "path": Null, "kind": String("online"), "enabled": Bool(true), "can_enable": Bool(true), "invert_dark": Bool(false), "state": String("ready"), "description": String("依赖网页结构,可能失效 · 开启后,查的词会发送给这个网站"), "progress": Null, "progress_updates": Number(0), "started_ms": Null, "ready_ms": Null, "error": Null, "error_kind": Null, "error_detail": Null, "entries": Null, "has_mdd": Bool(false)}], "theme": Object {"number": Number(9), "name": String("09 晴空蓝"), "custom": Bool(false), "dark": Bool(false)}, "settings": Object {"path": String("E:\\tmp\\qingyu-tests\\25304-stage7-translate\\config\\settings.toml"), "persist": Bool(true), "load_error": Null, "notice": Null, "saves": Number(35), "last_save_error": Null}, "block_cache": Object {"limit_bytes": Number(268435456), "used_bytes": Number(245214)}, "capture": Object {"enabled": Bool(false), "interval_ms": Number(500), "hook": Bool(false), "foreground_hook": Bool(true), "events": Null, "triggers": Null, "ignored": Number(0), "last_trigger": Null}, "busy": Object {"dicts_loading": Number(0), "suggest_pending": Bool(false), "query_pending": Bool(false), "page_loading": Bool(false), "online_pending": Number(0), "protocol_inflight": Number(0)}, "idle": Bool(true), "popups": Array [], "spare": Object {"id": Number(16), "hwnd": Number(6883984), "ready": Bool(true)}, "tray": Object {"present": Bool(true), "hwnd": Number(19466946), "uid": Number(1), "tooltip": String("轻语(测试模式) · 取词已关闭"), "icon": String("light"), "added": Number(1), "menu": Array [Object {"id": Number(1), "label": String("显示主窗口"), "checked": Null, "default": Bool(true)}, Object {"id": Number(2), "label": String("Ctrl+C+C 取词"), "checked": Bool(false), "default": Bool(false)}, Object {"id": Number(3), "label": String("退出"), "checked": Null, "default": Bool(false)}], "hint": Object {"count": Number(0), "displayed": Bool(false)}, "error": Null}, "instance": Object {"key": String("2db050f0156f3043"), "activations": Number(0), "last_args": Array []}, "online": Object {"available": Bool(true), "overridden": Bool(true), "endpoints": Object {"bing": String("http://127.0.0.1:2263/bing"), "azure": String("http://127.0.0.1:2263/azure"), "google": String("http://127.0.0.1:2263/google"), "youdao": String("http://127.0.0.1:2263/youdao"), "deepl": String("http://127.0.0.1:2263/deepl"), "deepl_free": String("http://127.0.0.1:2263/deepl-free")}, "block_external": Bool(true), "timeout_ms": Number(8000), "inflight": Number(0), "requests": Number(30), "cache_entries": Number(1)}, "translators": Array [Object {"id": String("deepl"), "name": String("DeepL"), "position": Number(0), "enabled": Bool(true), "configured": Bool(true), "can_enable": Bool(true), "key_url": String("https://www.deepl.com/pro-api"), "fields": Array [Object {"id": String("key"), "label": String("认证密钥"), "required": Bool(true), "secret": Bool(true), "filled": Bool(true)}], "test": Object {"state": String("idle"), "message": Null}}, Object {"id": String("azure"), "name": String("Bing(Azure 翻译)"), "position": Number(1), "enabled": Bool(true), "configured": Bool(true), "can_enable": Bool(true), "key_url": String("https://azure.microsoft.com/products/ai-services/ai-translator"), "fields": Array [Object {"id": String("key"), "label": String("密钥"), "required": Bool(true), "secret": Bool(true), "filled": Bool(true)}, Object {"id": String("region"), "label": String("区域(如 eastasia;全球资源可不填)"), "required": Bool(false), "secret": Bool(false), "filled": Bool(false)}], "test": Object {"state": String("idle"), "message": Null}}, Object {"id": String("google"), "name": String("Google"), "position": Number(2), "enabled": Bool(true), "configured": Bool(true), "can_enable": Bool(true), "key_url": String("https://cloud.google.com/translate"), "fields": Array [Object {"id": String("key"), "label": String("API 密钥"), "required": Bool(true), "secret": Bool(true), "filled": Bool(true)}], "test": Object {"state": String("idle"), "message": Null}}, Object {"id": String("youdao"), "name": String("有道"), "position": Number(3), "enabled": Bool(true), "configured": Bool(true), "can_enable": Bool(true), "key_url": String("https://ai.youdao.com/"), "fields": Array [Object {"id": String("app_id"), "label": String("应用 ID"), "required": Bool(true), "secret": Bool(false), "filled": Bool(true)}, Object {"id": String("secret"), "label": String("应用密钥"), "required": Bool(true), "secret": Bool(true), "filled": Bool(true)}], "test": Object {"state": String("idle"), "message": Null}}], "clipboard": Object {"mode": String("memory"), "writes": Number(1), "last": String("azure:the quick brown fox")}, "external_links": Array [String("https://azure.microsoft.com/products/ai-services/ai-translator")], "external_link_windows": Array [Object {"url": String("https://azure.microsoft.com/products/ai-services/ai-translator"), "window": String("settings")}], "options": Object {"open_external": Bool(false), "activate_popups": Bool(false)}, "timings": Object {"startup": Object {"main_ms": Number(26.2), "window_ms": Number(936.5), "dicts_ready_ms": Number(960.8), "welcome_ready_ms": Number(997.0)}, "queries": Array [], "suggests": Array []}, "memory": Object {"working_set": Number(145903616), "private_bytes": Number(198492160)}, "mcp": Object {"running": Bool(false), "url": Null, "token": Null}}}),新报错 0

## W-21

- ✓ 测试目录(含 app.log 即标准输出和标准错误)、状态、请求记录、页面报错里没有假密钥:[]

## W-24

- ✓ builtin / shell 类的页面报错 0 条:[]

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(397 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致

## A-05

- ✓ 系统剪贴板的序号前后相同
