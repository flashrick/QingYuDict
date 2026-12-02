# 托盘与图标 第 2 层检查:test-mode

用时 8.7 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-02 | 通过 |
| W-14 | 通过 |
| W-03 | 通过 |
| W-05 | 通过 |
| W-04 | 通过 |
| W-06 | 通过 |
| W-07 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-12 | 通过 |
| W-13 | 通过 |
| W-09 | 通过 |
| W-08 | 通过 |

## W-01

- ✓ tray.present 为真({"present":true,"hwnd":3673328,"uid":1,"tooltip":"轻语(测试模式) · 取词已关闭","icon":"light","added":1,"menu":[{"id":1,"label":"显示主窗口","checked":null,"default":true},{"id":2,"label":"Ctrl+C+C 取词","checked":false,"default":false},{"id":3,"label":"退出","checked":null,"default":false}],"hint":{"count":0,"displayed":false},"error":null})
- ✓ 按类名和标题找到的托盘窗口 Some(3673328) 与状态里的 3673328 相同
- ✓ Shell_NotifyIconGetRect 成功(资源管理器登记了图标)
- ✓ 提示文字 "轻语(测试模式) · 取词已关闭"
- ✓ 图标 "light"

## W-02

- ✓ 主窗口的窗口类有大图标,尺寸 Some((48, 48))
- 小图标句柄 0x1d360ce3,尺寸 Some((24, 24))(为 0 时系统从大图标的资源里挑小尺寸,见 X3)

## W-14

- ✓ window.visible = true
- ✓ window.hwnd = 16712064
- ✓ 启动后主窗口可见
- ✓ tray.present = true
- ✓ tray.hwnd = 3673328
- ✓ tray.uid = 1
- ✓ tray.tooltip = "轻语(测试模式) · 取词已关闭"
- ✓ tray.icon = "light"
- ✓ tray.added = 1
- ✓ tray.menu = [{"id":1,"label":"显示主窗口","checked":null,"default":true},{"id":2,"label":"Ctrl+C+C 取词","checked":false,"default":false},{"id":3,"label":"退出","checked":null,"default":false}]
- ✓ tray.hint = {"count":0,"displayed":false}
- ✓ instance.key = "8aac785bfd22be8d"
- ✓ instance.activations = 0
- ✓ instance.last_args = []

## W-03

- ✓ 进程 15436 仍在运行
- ✓ window 不是 null
- ✓ 托盘图标仍在
- ✓ 隐藏时截主窗口回 409:Some("截图: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"主窗口已隐藏,截不到图\"}}")

## W-05

- ✓ hint = {"count":1,"displayed":false}
- ✓ 设置文件里 tray_hint_shown = true
- ✓ 第二次关闭后 hint.count 仍为 1

## W-04

- ✓ 主窗口隐藏时 popup 弹出了取词框:None

## W-06

- ✓ 不是最小化
- ✓ 位置和大小与隐藏前相同:{"x":444,"y":219,"width":1672,"height":1091} / {"x":444,"y":219,"width":1672,"height":1091}
- ✓ 最小化后再单击托盘图标,窗口恢复:None

## W-07

- ✓ "显示主窗口"命令显示了主窗口
- ✓ 提示文字 "轻语(测试模式)"
- ✓ 设置文件里 capture_enabled = true
- ✓ 提示文字 "轻语(测试模式) · 取词已关闭"
- ✓ 设置文件里 capture_enabled = false

## W-10

- ✓ 第二个进程 5 秒内结束,退出码 Some(0)
- ✓ last_args = []
- ✓ 第二个进程没有在测试目录里写文件:[]
- 另有 0 个命令行里带测试目录的 qingyu.exe(环境变量不在命令行里,只能看进程号)
- ✓ 第二个进程已退出
- 轻语:已有实例在运行(进程号 15436),本次启动只激活了它


## W-11

- ✓ 带路径的第二个进程 5 秒内结束,退出码 Some(0)
- ✓ last_args = ["D:\\Program Files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx"]
- ✓ 状态文字 "已在运行,命令行里的词典没有加载"
- ✓ 词典列表不变

## W-12

- ✓ 三个托盘窗口互不相同:3673328 1837360 4916808
- ✓ 三个实例各有托盘图标
- ✓ 另一个测试实例没有被激活
- ✓ 实例标识不同
- ✓ 第一个实例没有被另外两个激活
- ✓ 正常模式实例的主窗口标题为"轻语":["轻语"]
- ✓ 测试实例的主窗口标题:["", "轻语(测试模式)"]
- ✓ 正常模式实例收到托盘"退出"后结束
- ✓ 用户自己的 qingyu.exe 前后不变:[] / []

## W-13

- ✓ 收到 TaskbarCreated 后 added 从 1 加 1:None
- ✓ 图标仍已登记

## W-09

- ✓ 主窗口隐藏时 /debug/quit:None
- ✓ 托盘图标已删除
- ✓ 主窗口显示时 /debug/quit:None
- ✓ 托盘图标已删除

## W-08

- ✓ 5 秒内进程结束,退出码 Some(0)
- ✓ 10 秒内用测试目录的 WebView2 进程全部结束
- ✓ 托盘窗口已不存在
- ✓ Shell_NotifyIconGetRect 失败(图标已删除)
- ✓ debug-endpoint.json 已删除
