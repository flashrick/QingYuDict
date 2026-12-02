# 第 8 阶段第 2 层检查:style

用时 26.1 秒。

| 编号 | 结果 |
|---|---|
| W-16 | 通过 |
| W-07 | 通过 |
| W-08 | 通过 |
| W-09 | 通过 |
| W-10 | 通过 |
| W-12 | 通过 |
| W-13 | 通过 |
| W-14 | 通过 |
| W-15 | 通过 |
| W-17 | 通过 |
| W-24 | 通过 |
| W-25 | 通过 |
| W-11 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |
| A-05 | 通过 |

## W-16

- ✓ L 框架同步读 /style/0/user.css 为空:""
- ✓ O 的样式生效:"rgb(1, 2, 3)"
- ✓ 哨兵没有收到请求
- ✓ 状态栏:"LDOCE5++ En-Cn V2.15 的自定义样式不合规,已忽略"
- ✓ styles.rejected = [Object {"id": String("LDOCE5V215-c5d175c9"), "reason": String("url() 不能指向外部地址:http://127.0.0.1:12401/leak")}]
- ✓ L 的文件仍在原处

## W-07

- ✓ 返回的主题里 accent 为 #FF6600
- ✓ get_theme 读回 "#FF6600"
- ✓ theme = {"number":0,"name":"晴空蓝","custom":true,"dark":false,"base":9,"style":"linear","file":true,"ui_font":"Inter"}
- ✓ 外观页截图里 #FF6600 的像素:之前 0,之后 2951
- ✓ 外壳 --accent 为 #FF6600
- ✓ B 的 .qy-pos 为 rgb(255, 102, 0)
- ✓ 取词框外壳 --accent
- ✓ 取词框 B 的 .qy-pos
- ✓ current.toml 有 accent,settings.toml 里 theme = 0
- ✓ accent_paper 改后 B 变、外壳的 --accent 仍是 #FF6600

## W-08

- ✓ B 的词头 40 像素、字体 "Georgia, \"Microsoft YaHei UI\", serif"
- ✓ 外壳 --radius = "8px"
- ✓ 第二个词典段 border-top-style = "dashed"
- ✓ 取词框词头 28.8 像素
- ✓ 取词框 corner = "square"
- ✓ window_radius 4 → small
- ✓ window_radius 10 → round
- ✓ 颜色仍是 W-07 的

## W-09

- ✓ {"colors":{"accent":"red"}} 被拒、提到 accent:Ok("颜色 accent 应为 #RRGGBB,实际是 \"red\"")
- ✓ {"colors":{"shell_bg":"#FFF"}} 被拒、提到 shell_bg:Ok("颜色 shell_bg 应为 #RRGGBB,实际是 \"#FFF\"")
- ✓ {"shape":{"control_radius":200}} 被拒、提到 control_radius:Ok("control_radius 应在 0 到 24 之间,实际是 200")
- ✓ {"shape":{"ui_font":"Inter; } body { display: none"}} 被拒、提到 ui_font:Ok("字体 ui_font 只能是逗号分隔的字体名,实际是 \"Inter; } body { display: none\"")
- ✓ {"colors":{"glow":"#FFFFFF"}} 被拒、提到 glow:Ok("主题内容不对: unknown field `glow`, expected one of `shell_bg`, `shell_text`, `shell_muted`, `shell_line`, `paper_bg`, `paper_text`, `paper_muted`, `paper_line`, `accent`, `accent_on`, `accent_paper`")
- ✓ {"extra":1} 被拒、提到 extra:Ok("主题内容不对: unknown field `extra`, expected one of `name`, `base`, `style`, `colors`, `shape`")
- ✓ {"name":""} 被拒、提到 名称:Ok("主题名称应为 1 到 40 个字")
- ✓ "x" 被拒、提到 对象:Ok("要改的内容应该是一个对象,如 {\"colors\": {\"accent\": \"#FF6600\"}}")
- ✓ 缺 changes:Ok("缺少参数 changes")
- ✓ get_theme 不变
- ✓ current.toml 的修改时间不变
- ✓ 外壳的 --accent 不变

## W-10

- ✓ reset_theme 4:{"number":4,"name":"04 极夜黑","custom":false,"dark":true,"base":4,"style":"swiss","file":true,"ui_font":"Arial"}
- ✓ reset_theme {} → 9
- ✓ preset 21 被拒
- ✓ preset "x" 被拒
- ✓ 手改后点自定义卡片:--accent = #0B7F75
- ✓ 不合规的文件:主题不变,状态栏 "自定义主题没有换上:颜色 accent 应为 #RRGGBB,实际是 \"red\""

## W-12

- ✓ 最后一个样式表是 "/style/0/user.css"
- ✓ 1 号词典不变:"rgba(0, 0, 0, 0)"
- ✓ 2 号词典不变:"rgba(0, 0, 0, 0)"
- ✓ get_dict_style 读回相同
- ✓ 只有 L 的 has_custom_style 为真:["LDOCE5V215-c5d175c9"]
- ✓ 状态 has_style:[true, false, false, false]
- ✓ 样式文件的内容与写入的相同
- ✓ 取词框里 L 同样是这个底色
- ✓ 重启后 L 的覆盖样式仍在

## W-13

- ✓ 主窗口 B 的 .qy-pos
- ✓ 取词框 B 的 .qy-pos
- ✓ L 不受影响
- ✓ 换成 17 之后 .qy-pos 仍是覆盖的颜色,词头字体 "Nunito, \"Segoe UI\", \"Microsoft YaHei UI\", serif"
- ✓ B 出错页也加载了覆盖样式:["/theme.css","/qy/online.css","/style/1000/user.css"]

## W-14

- ✓ /style/0/LM5style.css:Some(Object {"at_ms": Number(8190), "window": String("main"), "path": String("/style/0/LM5style.css"), "status": Number(200), "mime": String("text/css; charset=utf-8"), "bytes": Number(75018), "ms": Number(0.3), "seq": Number(420)}),错误的地址 false

## W-15

- ✓ 原因各不相同:{"url() 不能指向外部地址:https://evil.example/x", "不能用 @import 引入其他样式", "样式太大:65537 字节,上限 65536 字节", "样式里不能使用反斜杠转义", "样式里的字符串不能是外部地址://127.0.0.1:12401/x.png"}
- ✓ L 的样式文件不变
- ✓ L 框架不变
- ✓ 2 秒内哨兵没有收到请求
- ✓ dict = "../../evil" 被拒
- ✓ dict = "C:\\evil" 被拒
- ✓ dict = "online-xxx" 被拒
- ✓ dict = "" 被拒
- ✓ 前后测试目录(不含 cache)的文件清单相同

## W-17

- ✓ reset_dict_style:文件不在 true,框架恢复 true,(这本词典没有自定义样式)
- ✓ 调试接口的 reset_dict_style 同样恢复

## W-24

- ✓ 新出现的文件都在允许的位置(不允许的 [])
- ✓ 哨兵服务器收到 0 个请求
- ✓ MCP 令牌(1 个)没有出现在测试目录的文件和页面记录里 []
- ✓ 命令行指定词典:立即生效 true,没有新的主题、样式文件 []

## W-25

- ✓ 页面报错里 builtin、shell 的记录 0 条 []

## W-11

- ✓ 重启后外壳 --accent 为 #FF6600
- ✓ 坏的主题文件:theme 9,状态栏 "字体 ui_font 只能是逗号分隔的字体名,实际是 \"Inter; } body {display:none\";已改用默认主题"
- ✓ current.toml 没有被覆盖

## A-03

- ✓ 词典目录 78 项前后一致 []

## A-04

- ✓ 凭据管理器里 QingYuDict/ 开头的凭据前后一致(0 条:Ok([]))
- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(397 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致

## A-05

- ✓ 系统剪贴板的序号前后相同
