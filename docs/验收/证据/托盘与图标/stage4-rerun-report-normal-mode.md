# 第 4 阶段第 2 层检查:normal-mode

用时 12.0 秒。

| 编号 | 结果 |
|---|---|
| W-17 | 通过 |
| W-18 | 通过 |
| A-04 | 通过 |

## W-17

- ✓ 程序启动 8 秒后仍在运行
- ✓ 进程树里有 8 个进程,其中 WebView2 进程 7 个
- ✓ qingyu.exe 及其子进程监听的端口:[]
- ✓ WebView2 的命令行里没有 --remote-debugging-port(有的进程 [])
- ✓ 没有生成 E:\tmp\qingyu-tests\11592-stage4-normal\LOCALAPPDATA\QingYuDict\debug-endpoint.json

## W-18

- ✓ 正常模式的 WebView2 数据目录在 %LOCALAPPDATA%\QingYuDict\webview:E:\tmp\qingyu-tests\11592-stage4-normal\LOCALAPPDATA\QingYuDict\webview\EBWebView
- ✓ WebView2 进程的命令行都指向这个数据目录(不是的 [])

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(394 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致
