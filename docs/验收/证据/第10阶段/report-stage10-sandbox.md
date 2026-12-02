# 第 10 阶段(沙盒用例:真实输入)第 2 层检查:stage10-sandbox

用时 146.9 秒。

| 编号 | 结果 |
|---|---|
| X7 | 通过 |
| 准备 | 通过 |
| X1 | 通过 |
| W-07 | 通过 |
| X3 | 通过 |
| W-04 | 通过 |
| W-08 | 通过 |
| W-13 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-12 | 通过 |
| T-01 | 通过 |
| W-14 | 通过 |
| W-22 | 通过 |

## X7

- ✓ 钩子 true
- 钩子收到 4 个事件;not_ibeam 0

## 准备

- ✓ 测试小程序起来了

## X1

- 本程序的 UI 自动化:{"result":"Unsupported","detail":"focused: type=Some(50004) class=Some(\"WindowsForms10.EDIT.app.0.3dbf27_r8_ad1\") name=Some(\"\") text_pattern=false password=Some(false) | at: type=Some(50004) class=Some(\"WindowsForms10.EDIT.app.0.3dbf27_r8_ad1\") name=Some(\"\") text_pattern=false password=Some(false)"}
- .NET 的 UI 自动化:class=WindowsForms10.EDIT.app.0.3dbf27_r8_ad1 没有文本模式

## W-07

- ✓ 弹框:Some(String("serendipity"));last {"kind":"double","outcome":"popup","method":"copy","chars":11,"ms":361.017,"restore":"Restored"}
- method "copy";UI 自动化 {"result":"Unsupported","ms":17.9425}(这个控件没有文本模式,走模拟复制)
- ✓ 前台仍是小程序:0x10360 / 0x10360
- ✓ 编辑框里的文字没变
- ✓ 低档:出图标 {"visible":true,"rect":{"x":228,"y":172,"width":33,"height":33},"text":null,"window_visible":true}
- ✓ 点图标弹框
- ✓ 点图标不抢焦点

## X3

- ✓ 划词框不抢焦点
- ✓ 点顶栏 (313,198) 后:Some((Bool(true), String("activate"), Bool(true), Number(66254)));前台 0x102ce
- 再点词条区后:Some((Bool(true), String("activate")))

## W-04

- ✓ 真实地在框外点一下:划词框关闭

## W-08

- ✓ nice word quick brown(4 个词)、没有翻译引擎:no_translator;last {"kind":"drag","outcome":"no_translator","method":null,"chars":0,"ms":343.08119999999997}
- ✓ 拖选 quick brown:Some(String("quick brown"));UI 自动化 {"result":"Unsupported","ms":22.1154}
- ✓ 拖动距离不够:什么都不发生

## W-13

- ✓ 密码框:password;last {"kind":"double","outcome":"password","method":null,"chars":0,"ms":315.0509}
- ✓ 剪贴板序号不变

## W-10

- 复制前:ORIGINAL|100|4950|none
- ✓ 模拟复制:Some(String("serendipity")) {"kind":"double","outcome":"popup","method":"copy","chars":11,"ms":314.542,"restore":"Restored"}
- ✓ 恢复后:ORIGINAL|100|4950|0
- ✓ CanIncludeInClipboardHistory = Some("0")
- ✓ 关掉模拟复制:no_uia,剪贴板序号不变

## W-11

- 拖选之前 ping 进程 1 个
- 命令行窗口 266,266,1754,1042;last {"kind":"double","outcome":"no_uia","method":null,"chars":0,"ms":301.319}
- ✓ 命令行窗口里不模拟复制
- ✓ 没有注入按键
- ✓ ping 仍在运行:1

## W-12

- ✓ 拖标题栏、双击标题栏都不弹框;not_ibeam 4

## T-01

- 1 万个移动用了 16832 ms(总 18515 ms);钩子回调耗时 {"median":1.5,"p99":12.5,"max":1412.6}

## W-14

- ✓ 期间状态往返最长 7 ms
- ✓ 之后双击照常识别(钩子没被摘掉)

## W-22

- ✓ 按 Ctrl+Alt+Q:Some((String("quick"), String("hotkey")));last {"kind":"hotkey","outcome":"popup","method":"copy","chars":5,"ms":96.9733}
- ✓ Ctrl+Alt+W 被占用:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"这个组合键已被其他程序占用\"}}")
