# 在 Windows 沙盒里运行第 2 层检查

第 2 层检查（`crates/app/tests/*_ui.rs`）会启动程序窗口。在主机上运行时，窗口会弹到你的桌面上、抢走焦点。放进 Windows 沙盒运行，你的桌面上只会多出一个最小化的沙盒窗口。

## 前提

- Store 版的 Windows 沙盒，带命令行工具 `wsb`（Windows 11 24H2 起）。
- 测试词典目录存在（默认 `D:\Program Files\pack_en\content`，可以用 `QINGYU_TEST_DICTS` 改）。
- 没有别的沙盒在运行（沙盒一次只能开一个）。

## 用法

```powershell
# 全部 *_ui 检查
powershell -ExecutionPolicy Bypass -File tools\sandbox\run-ui-tests.ps1

# 指定检查,可以再加名称过滤
powershell -ExecutionPolicy Bypass -File tools\sandbox\run-ui-tests.ps1 -Tests stage9_ui -Filter stage9_history_vocab
```

其他参数：`-Release`（用 release 编译）、`-Keep`（跑完不关沙盒）、`-ShowWindow`（沙盒窗口不最小化）、`-Gpu`（使用主机显卡，见下）、`-MemoryMB`（默认 8192）、`-TimeoutMinutes`（默认 60）、`-KeepTmp`（保留每个测试实例的临时目录，含设置和 `app.log`，放在 `build\sandbox\tmp\`，排查失败时用；下次运行时清掉）。

`-KeepTmp` 靠检查程序认的两个环境变量：`QY_TEST_TMP`（临时目录放在哪里，默认系统临时目录）和 `QY_KEEP_TMP=1`（跑完不删）。在主机上也可以直接设这两个变量。

报告和截图照常写到 `build\qy-itest\<阶段>\`，与在主机上运行时位置相同。每个测试程序的完整输出在 `build\sandbox\logs\`。

## 原理

- 主机上先编好测试程序（`cargo test -p app --no-run`）。
- 沙盒启动时映射四个文件夹：仓库（只读）、构建目录 `build`（主项目根目录下，可写）、测试词典（只读）、cargo 缓存（只读；gpui 的 debug 编译在运行时要读着色器源文件）。沙盒的网络、剪贴板、音视频、打印机都关掉。
- 沙盒里只有 C 盘。主机上 `E:\…`、`D:\…` 的文件夹映射到 `C:\qy-map\E\…`、`C:\qy-map\D\…`，`runner.ps1` 再用 `subst` 造回 `E:`、`D:`。这样测试程序里编译时写死的路径（`CARGO_MANIFEST_DIR`、`CARGO_BIN_EXE_qingyu`、测试词典目录）原样可用，检查程序不用改。
- 干净的沙盒里没有 VC++ 运行库：主机脚本把 `vcruntime140.dll` 等复制到 `build\sandbox\dlls\`，`runner.ps1` 把这个目录加进 `PATH`。
- 有界面的程序需要用户会话：`wsb start` 启动的沙盒没有登录会话，要先 `wsb connect`（打开沙盒窗口，最小化），然后才能 `wsb exec -r ExistingLogin`。以 System 身份运行的程序在会话 0，程序会直接退出。
- `wsb exec` 不传回输出：`runner.ps1` 把结果写到 `build\sandbox\`，主机脚本等 `done.json` 出现。

## 注意

- 跑的过程中不要在主机上执行 `cargo build` / `cargo test`：沙盒运行的就是 `build` 里的 exe，重新编译会把它们换掉。
- 沙盒里的远程会话出帧比主机慢。检查程序里凡是"刚改变了界面、紧接着派发鼠标事件"的地方，都要等下一帧画完（例如 `tabstrip_ui` 的 `next_frame`），否则命中测试用的是上一帧的排版。
- 沙盒每次都是全新的环境，关掉后什么都不留。
- 默认不用主机显卡（软件渲染）。用虚拟 GPU 时，`stage4_ui` 渲染真实词典页面会让沙盒虚拟机意外退出（"The virtual machine or container exited unexpectedly. (0x80370106)"，2026-11-19 两次复现；不用显卡后通过）。
- 性能类检查（如 `stage4_perf`）在沙盒里用的是软件渲染和映射文件夹，数字不能代表真实环境，验收时的性能数据仍以主机上的结果为准。
