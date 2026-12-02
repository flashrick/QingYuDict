# 第 7 阶段第 2 层检查:online

用时 29.0 秒。

| 编号 | 结果 |
|---|---|
| 准备 | 通过 |
| W-01 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| W-07 | 通过 |
| W-08 | 通过 |
| W-09 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-12 | 通过 |
| W-13 | 通过 |
| W-23 | 通过 |
| W-24 | 通过 |
| A-06 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |
| A-05 | 通过 |

## 准备

- ✓ 3 本本地词典 [0, 1, 2]
- ✓ clipboard = memory,block_external

## W-01

- ✓ Bing 默认未启用:{"slot":4,"key":null,"name":"Bing 词典","path":null,"kind":"online","enabled":false,"can_enable":true,"invert_dark":false,"state":"ready","description":"依赖网页结构,可能失效 · 开启后,查的词会发送给这个网站","progress":null,"progress_updates":0,"started_ms":null,"ready_ms":null,"error":null,"error_kind":null,"error_detail":null,"entries":null,"has_mdd":false}
- ✓ 主窗口查 hello,标签里没有 B
- ✓ 弹框 hello,没有 B
- ✓ 弹框 the quick brown fox,没有 B
- ✓ 在线请求记录为空
- ✓ 不设端点:一条 cn.bing.com、blocked:[Object {"seq": Number(1), "at_ms": Number(2418), "service": String("bing"), "method": String("GET"), "host": String("cn.bing.com"), "path": String("/dict/search"), "word": String("hello"), "status": Null, "ms": Number(0), "outcome": String("blocked"), "window": String("main")}]
- ✓ B 段:"该词典暂时不可用测试中禁止联网"
- ✓ 假服务器没有收到请求

## W-02

- ✓ 先显示 L、O、C,B 在末尾、加载中:[(0, false), (1, false), (2, false), (1000, true)]
- ✓ 等在线结束后 B 不再加载中:[(0, false), (1, false), (2, false), (1000, false)]
- ✓ B 段显示、data-dict 1000:{"hidden":false,"loaded":true,"dict":1000,"cls":"qy-online","head":"hello","prons":["美 /heˈləʊ/ ►","英 /həˈləʊ/ ►"],"audio":"https://cn.bing.com/dict/mediamp3?blob=audio%2Ftom%2Fbf%2Fb1%2FBFB1169AD46D18FDC9145E494EF4D22B.mp3","pos":"int.","def":"你好；喂；您好；哈喽","examples":5,"forms":[],"external":0,"unavailable":null,"retry":false,"scripts":1,"on_attrs":0,"head_size":28,"head_font":"Inter, \"Segoe UI\", \"Microsoft YaHei UI\", serif","font_head":"Inter, \"Segoe UI\", \"Microsoft YaHei UI\", serif","body_color":"rgb(28, 29, 33)","paper_text":"rgb(28, 29, 33)","pos_color":"rgb(59, 108, 246)","accent_paper":"rgb(59, 108, 246)","frame_filter":"none","win":"main"}
- ✓ 词头 "hello"
- ✓ 两个音标 ["美 /heˈləʊ/ ►","英 /həˈləʊ/ ►"]
- ✓ 发音 "https://cn.bing.com/dict/mediamp3?blob=audio%2Ftom%2Fbf%2Fb1%2FBFB1169AD46D18FDC9145E494EF4D22B.mp3"
- ✓ 第一条 "int." "你好；喂；您好；哈喽"
- ✓ 例句 5
- ✓ B 框架里没有带 http(s) 地址的 img、link、script、iframe
- ✓ 假服务器只收到 1 个请求:[("/bing/dict/search", [("q", "hello"), ("mkt", "zh-CN"), ("setlang", "zh-CN")])]

## W-03

- ✓ B 在最前:标签 [1000, 0, 1, 2],页面 [1000, 0, 1, 2]
- ✓ 变形 ["goes","gone","going"]
- ✓ 点 gone → 主窗口查 gone、记入历史
- ✓ 移回最后:[0, 1, 1000]
- ✓ give up 的词头 "give up"

## W-04

- ✓ 先显示:"正在查询在线词典…"
- ✓ B 到了之后只有 B:[1000]

## W-05

- ✓ 标签 [],页面:没有找到 xyzzyq

## W-06

- ✓ 500:"该词典暂时不可用网络请求失败:服务器返回 500重试",重试 true
- ✓ 500:B 的标签还在、不再加载中 [(0, false), (1, false), (2, false), (1000, false)]
- ✓ 500:其他词典的框架与 W-02 相同
- ✓ 500:点重试 → 再发 1 个请求(7 → 8),换成词条 "hello"
- ✓ 不回复:"该词典暂时不可用网络请求失败:请求超时重试",重试 true
- ✓ 不回复:B 的标签还在、不再加载中 [(0, false), (1, false), (2, false), (1000, false)]
- ✓ 不回复:其他词典的框架与 W-02 相同
- ✓ 不回复:点重试 → 再发 1 个请求(9 → 10),换成词条 "hello"
- ✓ 改版:"该词典暂时不可用网页结构可能变了,需要更新程序",重试 false
- ✓ 改版:B 的标签还在、不再加载中 [(0, false), (1, false), (2, false), (1000, false)]
- ✓ 改版:其他词典的框架与 W-02 相同
- ✓ 429:"该词典暂时不可用网络请求失败:请求太频繁,稍后再试重试",重试 true
- ✓ 429:B 的标签还在、不再加载中 [(0, false), (1, false), (2, false), (1000, false)]
- ✓ 429:其他词典的框架与 W-02 相同
- ✓ 429:点重试 → 再发 1 个请求(12 → 13),换成词条 "hello"
- ✓ 关着的端口:"该词典暂时不可用网络请求失败:连接不上服务器重试",重试 true
- ✓ 关着的端口:B 的标签还在、不再加载中 [(0, false), (1, false), (2, false), (1000, false)]
- ✓ 关着的端口:其他词典的框架与 W-02 相同
- ✓ 关着的端口:点重试 → 再发 1 个请求(13 → 14),换成词条 "hello"

## W-07

- ✓ 2 秒后仍是 went:current "went",B 词头 "went"

## W-08

- ✓ 连按 5 次:只发了 ["helen clark"],当前 helen clark
- ✓ 接着 submit 不再发请求(缓存)

## W-09

- ✓ 查 hello 两次、后退前进、弹框 hello:hello 只发了 1 个
- ✓ 回 500 之后再查同一个词会再发:2

## W-10

- ✓ 标签 L、O、C、B(B 先加载中):[(0, false), (1, false), (2, false), (1000, true)]
- ✓ 取词框里 data-qy-window = "popup"
- ✓ B 到了之后 content_h 变大:2003 → 2770
- ✓ 外框仍在可用区域内:{"x":1948,"y":546,"width":592,"height":851} / {"x":0,"y":0,"width":2560,"height":1528}
- ✓ 主题 01:主窗口 46,取词框 33.12(应为 33.12)
- ✓ 主题 05:主窗口 36,取词框 25.92(应为 25.92)
- ✓ 主题 09:主窗口 28,取词框 20.16(应为 20.16)
- ✓ 主题 13:主窗口 32,取词框 23.04(应为 23.04)
- ✓ 主题 17:主窗口 34,取词框 24.48(应为 24.48)
- ✓ 拖宽到 600 后:取词框 24.48,主窗口 34
- ✓ 主窗口 800 宽:34(原来 34)

## W-11

- ✓ 主题 09:正文 "rgb(28, 29, 33)" / "rgb(28, 29, 33)",词性 "rgb(59, 108, 246)" / "rgb(59, 108, 246)",词头字体 "Inter, \"Segoe UI\", \"Microsoft YaHei UI\", serif"
- ✓ 主题 04:正文 "rgb(242, 242, 242)" / "rgb(242, 242, 242)",词性 "rgb(255, 217, 26)" / "rgb(255, 217, 26)",词头字体 "Helvetica, Arial, \"Microsoft YaHei UI\", serif"
- ✓ 主题 04 下 B 框架不反色:filter "none"
- ✓ 主题 17:正文 "rgb(90, 62, 70)" / "rgb(90, 62, 70)",词性 "rgb(238, 111, 147)" / "rgb(238, 111, 147)",词头字体 "Nunito, \"Segoe UI\", \"Microsoft YaHei UI\", serif"

## W-12

- ✓ 主窗口 B 框架里双击 know → 查这个词
- ✓ 取词框 B 框架里双击 know → 在本框查
- ✓ 选中 give up 后出现查询按钮:Ok(Bool(true))
- ✓ 焦点在取词框的 B 框架里时发 Esc → 框关闭

## W-13

- ✓ B 框架里 script 1 个、带 on* 属性的元素 0 个
- ✓ 词头原样含 <script> 字样:"<script>alert(1)</script>nasty"
- ✓ 页面报错没有新记录:[]
- ✓ 外部链接记录没有新增

## W-23

- ✓ 整句:假服务器没收到请求(0),标签 []

## W-24

- ✓ builtin / shell 类的页面报错 0 条:[]

## A-06

- ✓ 在线请求记录 27 条,发往本机以外的 []

## A-03

- ✓ 词典目录 78 项前后一致 []

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(397 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致

## A-05

- ✓ 系统剪贴板的序号前后相同
