# 第 8 阶段第 2 层检查:mcp

用时 29.4 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-04 | 通过 |
| W-06 | 通过 |
| W-05 | 通过 |
| W-18 | 通过 |
| W-19 | 通过 |
| W-20 | 通过 |
| W-24 | 通过 |
| W-25 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |
| A-05 | 通过 |

## W-01

- ✓ 没有 developer_mode 时启动 8 秒后仍在运行
- ✓ 没有 developer_mode:进程树里没有监听端口 []
- ✓ mcp_enabled = false:{"running":false,"url":null,"port":null,"token":null,"error":null,"calls":0,"last":null,"recent":[]}
- ✓ 只有调试接口 4269 和远程调试端口 6163 在监听:[("127.0.0.1", 6163), ("127.0.0.1", 4269)]
- ✓ set_mcp on 之后多出的端口 [8400],状态里的端口 8400

## W-02

- ✓ initialize:HTTP 200,Some("application/json")
- ✓ serverInfo、capabilities:{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"qingyu-dict","title":"轻语","version":"0.1.0"},"instructions":"轻语词典的外观调整服务。先用 list_targets 看有哪些词典和主题项;改主题用 set_theme,改某本词典的显示样式用 set_dict_style;改完用 preview 查一个词、看截图确认效果。所有改动都可以用 reset_theme、reset_dict_style 撤回。"}
- ✓ instructions 非空、版本 2025-06-18
- ✓ ping → {}
- ✓ 9 个工具:["list_targets", "get_theme", "set_theme", "reset_theme", "get_dict_style", "set_dict_style", "reset_dict_style", "preview", "inspect_entry"]
- ✓ 每个工具都有 title、description、inputSchema(object、不接受多余参数),不合格的 []
- ✓ MCP-Protocol-Version: 2025-06-18 → Ok(200)
- ✓ MCP-Protocol-Version: 1999-01-01 → Ok(400)

## W-03

- ✓ url = http://127.0.0.1:8400/mcp
- ✓ 端口 8400 只在 127.0.0.1 上监听:["127.0.0.1"]
- ✓ 用局域网地址 192.168.50.165:8400 连不上
- ✓ 令牌是 64 位十六进制
- ✓ 没有令牌 → 401 Some("Bearer")
- ✓ 错一位 → 401 Some("Bearer")
- ✓ 不写 Bearer → 401 Some("Bearer")

## W-04

- ✓ Origin evil → Ok(403)(应为 403)
- ✓ Origin dict.localhost → Ok(403)(应为 403)
- ✓ Origin null → Ok(403)(应为 403)
- ✓ Host evil → Ok(403)(应为 403)
- ✓ Origin localhost:3000 → Ok(200)(应为 200)
- ✓ GET → Ok(405)(应为 405)
- ✓ 别的路径 → Ok(404)(应为 404)
- ✓ 不是 JSON → 400
- ✓ 1 MB + 10 字节 → Ok(413)
- ✓ tools/call {"name":"run_command","arguments":{}} → {"code":-32602,"message":"没有名为 run_command 的工具"}
- ✓ resources/list {} → {"code":-32601,"message":"不支持的方法 resources/list"}
- ✓ tools/call {"name":"set_theme","arguments":{"changes":{"colors":{"accent":"#000000"}},"script":"x"}} → {"code":-32602,"message":"工具 set_theme 没有参数 script"}
- ✓ 被拒的请求前后主题不变
- ✓ calls 从 0 变为 2(只多了两次合法的 get_theme)
- ✓ 没有写出主题和样式文件

## W-06

- ✓ kind:["local", "local", "local", "online"]
- ✓ id 与状态的 style_id 相同:["LDOCE5V215-c5d175c9", "牛津高阶英汉双解词典第9版汉英同义词例句反查-1e3eb9f3", "21世纪英汉汉英双向词典-2a4448e9", "online-bing"]
- ✓ 回复里没有词典的路径
- ✓ theme_fields 含 shape.head_size: 12 到 72
- ✓ 20 套预设,current_theme = "09 晴空蓝"

## W-05

- ✓ 页面发出的请求之后 calls 仍是 4(现在 4)
- ✓ --accent 仍是 #FF6600:#FF6600

## W-18

- ✓ 截图 Some((1672, 1091)),窗口 {"x":444,"y":219,"width":1672,"height":1091}
- ✓ view "lookup",word "hello"
- ✓ 历史不变
- ✓ mcp.last = {"seq":6,"at_ms":5913,"tool":"preview","ok":true,"ms":545,"page_ready":true}
- ✓ dict = online-bing → active_tab 1000
- ✓ {"word":"hello","dict":"nope"} 被拒:Ok("没有启用标识为 nope 的词典;先用 list_targets 看有哪些")
- ✓ {"word":" "} 被拒:Ok("word 不能是空的")
- ✓ 托盘里:Ok("主窗口现在没有显示(在托盘里或已最小化)。请先打开轻语的主窗口,再预览。")
- ✓ 最小化:Ok("主窗口现在没有显示(在托盘里或已最小化)。请先打开轻语的主窗口,再预览。")
- ✓ 恢复显示后正常

## W-19

- ✓ L 的样式表:["(内嵌)", "/res/0/LM5style.css", "/res/0/LM5style_switch.css", "/res/0/LM5style_show.css", "/res/0/LM5style.css", "/res/0/LM5style_switch.css", "/res/0/LM5style_show.css", "(内嵌)", "(内嵌)", "(内嵌)", "(内嵌)", "/style/0/user.css"]
- ✓ 提纲 500 行、深 10 层
- ✓ classes 非空
- ✓ B:有 /qy/online.css,提纲里有 div.qy-head
- ✓ 词典标识不存在 → 被拒
- ✓ 历史不变

## W-20

- ✓ state.mcp.token 变了
- ✓ 旧令牌 Ok(401)、新令牌 Ok(200)
- ✓ 关掉后 2 秒内端口 8400 关闭、running 为假
- ✓ 再打开 → 新端口 4318 可用,令牌不变
- ✓ 端口 4322 被占用:running false,error MCP 服务启动失败(端口 4322): Only one usage of each socket address (protocol/network address/port) is normally permitted. (os error 10048)
- ✓ 设置 · 开发者 截图里有红字(像素 2695)
- ✓ set_developer off 先回复:Ok(Object {"ok": Bool(true), "query": Null})
- ✓ 2 秒内 MCP 端口 4318 和调试接口端口 4269 都关闭

## W-24

- ✓ 新出现的文件都在允许的位置(不允许的 [])
- ✓ 哨兵服务器收到 0 个请求
- ✓ MCP 令牌(2 个)没有出现在测试目录的文件和页面记录里 []

## W-25

- ✓ 页面报错里 builtin、shell 的记录 0 条 []

## A-03

- ✓ 词典目录 78 项前后一致 []

## A-04

- ✓ 凭据管理器里 QingYuDict/ 开头的凭据前后一致(0 条:Ok([]))
- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(397 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致

## A-05

- ✓ 系统剪贴板的序号前后相同
