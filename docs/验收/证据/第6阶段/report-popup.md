# 第 6 阶段第 2 层检查:popup

用时 114.1 秒。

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
| W-14 | 通过 |
| W-15 | 通过 |
| W-16 | 通过 |
| W-19 | 通过 |
| W-20 | 通过 |
| W-21 | 通过 |
| W-22 | 通过 |
| W-23 | 通过 |
| W-24 | 通过 |
| T-06 | 通过 |
| W-25 | 通过 |
| W-26 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |
| A-05 | 通过 |

## 准备

- ✓ 3 本本地词典的编号 [0, 1, 2]
- ✓ activate_popups 已关掉(D8)

## W-01

- ✓ 备用框 {"id":1,"hwnd":15796538,"ready":false} 存在、不可见
- ✓ 备用框不在 popups 里
- ✓ 用的是备用框 Some(1):1,from_spare true
- ✓ 1.5 秒内补建了编号不同的备用框

## W-02

- ✓ word "went"
- ✓ 框架 [0, 1, 2],应为 [0, 1, 2]
- ✓ 标签 [String("LDOCE5++ En-Cn V2.15"), String("牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）"), String("21世纪英汉汉英双向词典")]
- ✓ 主窗口的 current 和 history 不变

## W-03

- ✓ studies:取词框 [[0,null],[1,"studies 是 study 的变形"],[2,"studies 是 study 的变形"]],主窗口 [[0,null],[1,"studies 是 study 的变形"],[2,"studies 是 study 的变形"]]
- ✓ 至少一段有“studies 是 study 的变形”
- ✓ bigger:取词框 [[0,null],[1,"bigger 是 big 的变形"],[2,"bigger 是 big 的变形"]],主窗口 [[0,null],[1,"bigger 是 big 的变形"],[2,"bigger 是 big 的变形"]]
- ✓ 至少一段有“bigger 是 big 的变形”
- ✓ running:朗文段没有还原提示 Some(Null)(G-24)

## W-04

- ✓ “Running,”⏎ → "Running"
- ✓ 与查 running 一样有结果:[0, 1, 2]
- ✓ give⏎up → "give up"
- ✓ 朗文里有结果:[0, 1]
- ✓ 只有空白:框数 0→0,ignored 0→1,{"at_ms":8851.9297,"outcome":"empty","chars":0}
- ✓ 序号没变:框数 0→0,ignored 1→2,{"at_ms":9857.354399999998,"outcome":"unchanged","chars":0}
- ✓ 没有文本格式:框数 0→0,ignored 2→3,{"at_ms":10862.6504,"outcome":"no_text","chars":0}
- ✓ 6000 字 → 5000 字,"translation"
- ✓ 系统剪贴板的序号不变

## W-05

- ✓ 中央 (1280, 764):外框 Some(Rect { left: 1292, top: 776, right: 1884, bottom: 1528 }),在 "below"(应为 below),可用区域 Rect { left: 0, top: 0, right: 2560, bottom: 1528 }
- ✓ 中央:scale 1.5
- ✓ 离右边 20 (2540, 764):外框 Some(Rect { left: 1968, top: 776, right: 2560, bottom: 1528 }),在 "below"(应为 below),可用区域 Rect { left: 0, top: 0, right: 2560, bottom: 1528 }
- ✓ 离右边 20:scale 1.5
- ✓ 离下边 20 (1280, 1508):外框 Some(Rect { left: 1292, top: 645, right: 1884, bottom: 1496 }),在 "above"(应为 above),可用区域 Rect { left: 0, top: 0, right: 2560, bottom: 1528 }
- ✓ 离下边 20:scale 1.5
- ✓ 右下角 (2555, 1523):外框 Some(Rect { left: 1968, top: 660, right: 2560, bottom: 1511 }),在 "above"(应为 above),可用区域 Rect { left: 0, top: 0, right: 2560, bottom: 1528 }
- ✓ 右下角:scale 1.5

## W-06

- ✓ cargo:客户区高 840,应为 560 × 1.5
- ✓ cargo:变高后外框 Rect { left: 1292, top: 52, right: 1884, bottom: 903 } 在可用区域内
- ✓ qwertyzxcv:客户区高 360,应为 240 × 1.5
- ✓ qwertyzxcv:变高后外框 Rect { left: 1292, top: 52, right: 1884, bottom: 423 } 在可用区域内
- ✓ went:客户区高 840,按内容 16621 应为 840(3 本词典时内容很长,到最高)
- ✓ went:变高后外框 Rect { left: 1292, top: 52, right: 1884, bottom: 903 } 在可用区域内
- ✓ apple:变高后外框 Rect { left: 1292, top: 52, right: 1884, bottom: 903 } 在可用区域内
- ✓ 鼠标在下边:side "above",外框 Some(Rect { left: 1292, top: 645, right: 1884, bottom: 1496 }),下边应为 1496

## W-07

- ✓ cargo:客户区 Some((570, 840)),WebView 下边缘 Some(839)
- ✓ went:客户区 Some((570, 840)),WebView 下边缘 Some(839)
- ✓ apple:客户区 Some((570, 840)),WebView 下边缘 Some(839)

## W-08

- ✓ 左边:Some(10)(应为 10)
- ✓ 右边:Some(11)(应为 11)
- ✓ 下边:Some(15)(应为 15)
- ✓ 左下角:Some(16)(应为 16)
- ✓ 右下角:Some(17)(应为 17)
- ✓ 中间:Some(1)(应为 1)
- ✓ 顶栏 back {"x":1309,"y":789,"width":26,"height":26}:Some(1)(应为 1)
- ✓ 顶栏 forward {"x":1338,"y":789,"width":26,"height":26}:Some(1)(应为 1)
- ✓ 顶栏 title {"x":1367,"y":777,"width":442,"height":51}:Some(2)(应为 2)
- ✓ 顶栏 pin {"x":1812,"y":789,"width":26,"height":26}:Some(1)(应为 1)
- ✓ 顶栏 close {"x":1841,"y":789,"width":26,"height":26}:Some(1)(应为 1)

## W-09

- ✓ 改过大小后 auto_height 变为假
- ✓ 2 秒后大小仍是 (712, 652):Some((712, 652))
- ✓ WebView 跟着变:客户区 Some((690, 641)),下边缘 Some(640)
- ✓ 在这个框里查 apple 之后大小不变:Some((712, 652))
- ✓ 改成 100×100 → Some((502, 371)),不小于最小尺寸 502×371
- ✓ 下一个框是默认大小:客户区宽 570(应为 570),auto_height true

## W-10

- ✓ 点 {"href":"entry://past","target":"past"} → "past",记录 {"items":["went","past"],"index":1,"can_back":true,"can_forward":false}
- ✓ 后退 → went
- ✓ 前进 → "past"
- ✓ 双击 done → 在本框里查
- ✓ teh 的第一条拼写建议 tea → 查该词
- ✓ 主窗口的 current 和 history 不变

## W-11

- ✓ 点 O 的标签:active_tab Some(Number(1)),O 段的上边 0
- ✓ 滚到 C 段:1 秒内 active_tab 变为 2
- ✓ 没有的标签回 409:Err("POST /action/popup_action: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"取词框 20 没有编号为 999 的标签\"}}")

## W-12

- ✓ 未固定的框:前台换成别的窗口,500 毫秒内关闭
- ✓ 前台是它自己:不关
- ✓ 前台为 0:不关
- ✓ 固定:pinned 为真,窗口置顶
- ✓ 固定的框:前台换成别的,不关
- ✓ 取消固定后再换前台:关闭
- ✓ A 固定、B 未固定,前台为 A:只关 B

## W-13

- ✓ 关闭按钮:窗口不在了,备用框 26 不受影响
- ✓ 在框里按 Esc(gpui 区域):关闭
- ✓ 焦点在页面里按 Esc:关闭(G-05)

## W-14

- ✓ 连弹 5 次:[(29, 8389290), (30, 16714264), (31, 9831206), (32, 7473234), (33, 8915736)]
- ✓ 新框到前台后,之前未固定的框关闭(W-12 的路径)
- ✓ 第一个固定后再弹一个,两个都显示

## W-15

- ✓ capture {"enabled":false,"interval_ms":500,"hook":false,"foreground_hook":true,"events":null,"triggers":null,"ignored":3,"last_trigger":{"at_ms":11868.1088,"outcome":"translate","chars":5000}}
- ✓ 固定再取消固定,换前台 → 关闭

## W-16

- ✓ 停用 O:框架 [0, 1],新的编号 [0, 1]
- ✓ 框的 history 不变
- ✓ 重新启用:框架 [0, 1, 2]
- ✓ move_dict 把 C 移到第一:框架 [0, 1, 2],标签 [String("21世纪英汉汉英双向词典"), String("LDOCE5++ En-Cn V2.15"), String("牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）")],列表 [String("21世纪英汉汉英双向词典"), String("LDOCE5++ En-Cn V2.15"), String("牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）")]

## W-19

- ✓ --paper-bg 主窗口 "#111111",取词框 "#111111",备用框 "#111111"
- ✓ 已显示的框:顶栏中部的像素 Some([17, 17, 17]),主题 04 的外壳底色 Some([17, 17, 17])
- ✓ 换主题后弹出的框用的是换主题前建的备用框
- ✓ 备用框弹出:顶栏中部的像素 Some([17, 17, 17]),主题 04 的外壳底色 Some([17, 17, 17])
- ✓ 反色:L "invert(1) hue-rotate(180deg)",O "none",C "none"

## W-20

- ✓ external_link_windows 里有 {"url":"https://example.com/qy-w20","window":"popup:40"}

## W-21

- ✓ 主题 09:592×752(外框 (592, 752)),颜色 51
- ✓ 主题 04:592×752(外框 (592, 752)),颜色 51
- ✓ 主题 17:592×752(外框 (592, 752)),颜色 51
- ✓ 备用框截图:截图: HTTP 409 {"error":{"code":"invalid_state","message":"取词框 44 是备用框,没有显示"}}
- ✓ 不存在的编号:截图: HTTP 404 {"error":{"code":"not_found","message":"没有编号为 999999 的取词框"}}

## W-22

- ✓ 主题 01:corner "square"(应为 square)
- ✓ 主题 05:corner "small"(应为 small)
- ✓ 主题 09:corner "round"(应为 round)
- ✓ 主题 17:corner "round"(应为 round)

## W-23

- ✓ 选中 "Word family" 后出现查询按钮
- ✓ 点按钮 → 本框查 "Word family" 并记入记录
- ✓ 主窗口:选中 "Word family" 出现按钮,点击后查该词

## W-24

- ✓ 20 个窗口都已销毁:20
- ✓ 顶层窗口数 7 → 7

## T-06

- ✓ 20 次弹出关闭,主进程专用字节 308129792 → 301137920(增长 -6.7 MB,阈值 30 MB)

## W-25

- ✓ 启用:{"enabled":true,"interval_ms":500,"hook":true,"foreground_hook":true,"events":0,"triggers":0,"ignored":3,"last_trigger":{"at_ms":11868.1088,"outcome":"translate","chars":5000}}
- ✓ 停用:{"enabled":false,"interval_ms":500,"hook":false,"foreground_hook":true,"events":null,"triggers":null,"ignored":3,"last_trigger":{"at_ms":11868.1088,"outcome":"translate","chars":5000}}

## W-26

- ✓ 取词框里程序自带脚本的报错 0 条:[]

## A-03

- ✓ 词典目录 78 项前后一致 []

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(390 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致

## A-05

- ✓ 系统剪贴板的序号前后相同:3162
