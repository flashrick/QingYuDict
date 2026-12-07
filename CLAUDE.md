# QingYuDict

Windows 桌面英语词典。Rust + gpui-kit + WebView2。

## 文档

- [docs/功能文档.md](docs/功能文档.md):功能范围
- [docs/架构文档.md](docs/架构文档.md):技术方案;第 11 节是开发顺序,即阶段划分
- [docs/验收规范.md](docs/验收规范.md):验收流程,**开发和交付前必须遵守**

## 验收要点(详见验收规范)

- 按阶段统一验收。阶段开始前,在 `docs/验收/第N阶段-<名称>.md` 写好验收标准,用户确认后再开发。
- 每次改动后都要通过 `cargo build`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。
- 构建目录是主项目根目录的 `build\`(已在 .gitignore 里),主项目和 `.claude\worktrees\` 下的所有功能分支共用这一个,不按分支分开。由主项目根目录的本机文件 `.cargo\config.toml`(不进仓库)指定,内容为 `[build]` 下 `target-dir = "build"`;cargo 会向上查找配置文件,所以 worktree 里也用它。新机器上没有这个文件时先建上。可执行文件在 `build\debug\qingyu.exe`、`build\release\qingyu.exe`。
- 每轮编译(build / clippy / test)之后,必须运行 `powershell -File tools\prune-target.ps1` 删除旧的编译产物和缓存,只保留当前版本;用过 `--release` 时加 `-Release`。构建目录不得无限增长(之前曾涨到 56 GB)。脚本会把其他分支的产物也当作旧的删掉,切换分支后要重新编译一部分。
- 阶段结束时提交验收报告,附上证据,并如实列出未验证项;同时写好人工测试步骤,由用户执行。
- 不做桌面操控。真实桌面上的交互由用户按测试步骤实测。
- 测试词典在 `D:\Program Files\pack_en\content`(环境变量 `QINGYU_TEST_DICTS` 可改)。该目录只读,词典内容不复制进仓库。
