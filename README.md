<div align="center">

<img src="docs/ui-drafts/logo/logo-d.svg" width="96" alt="轻语词典图标">

# 轻语词典 QingYuDict

**专为英语学习者设计的词典**

一款桌面英语词典：可导入 MDX 词典文件、使用在线翻译引擎、AI API Key。

[![最新版本](https://img.shields.io/github/v/release/flashrick/QingYuDict?label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC)](https://github.com/flashrick/QingYuDict/releases/latest)
![平台](https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-Windows%2010%20%2F%2011-0078D4)
![Rust](https://img.shields.io/badge/Rust-gpui%20%2B%20WebView2-B7410E)
[![许可](https://img.shields.io/badge/%E8%AE%B8%E5%8F%AF-MIT-green)](LICENSE)

[下载](https://github.com/flashrick/QingYuDict/releases/latest) · [能做什么](#能做什么) · [快速上手](#快速上手) · [从源码构建](#从源码构建) · [文档](#文档)

</div>

---

<p align="center"><img src="docs/images/lookup.gif" width="860" alt="查词演示：输入 went，找到 go 并标出这是它的变形，再把词加入生词本"></p>

## 为什么做它

在休闲、工作以及学习中，经常需要阅读和书写英语。如何方便快速且稳定地查词、改错以及解释语法，成了我最大的几个痛点。现有的商业APP使用不够方便，即使是会员版功能也不全，遇上BUG就算反馈了也要等好久或者完全不修复。因此我做了轻语词典。

## 能做什么

### 📖 查词

- **本地词典**：支持 MDX / MDD。
- **认得变形**：查 `went` 找到 `go`，查 `studies` 找到 `study`，并告诉你这是谁的变形。
- **在线词典**：Bing 词典和本地词典并排显示，本地的先出，网上的到了再补上。
- **查起来很快**：词头建了索引。

<p align="center"><img src="docs/images/online.gif" width="760" alt="在线词典演示：本地词典先出结果，Bing 词典随后补上"></p>

<p align="center"><img src="docs/images/tour.gif" width="760" alt="界面一览：查词、生词本、词典设置、快捷键、外观"></p>

### 🖱️ 取词

在浏览器、PDF 阅读器、聊天窗口……任何地方都能用：

| 方式 | 怎么触发 |
|---|---|
| `Ctrl+C+C` | 选中文字，按住 `Ctrl` 连按两下 `C` |
| 双击 / 划词 | 双击一个词或拖选一段话（默认关闭，在设置或托盘菜单里打开） |
| 自定义组合键 | 自己定一个，比如 `Ctrl+Alt+Q` |

根据长度会自动判断查词还是翻译。取词框可以点图钉固定住，图钉状态会记住，下一次弹出的框沿用它。

<p align="center"><img src="docs/images/popup.gif" width="300" alt="取词框演示：弹出、查询、点图钉固定"></p>

### 🌐 翻译

单独的翻译页，接 Bing（Azure）、Google、有道、DeepL 的官方接口，用你自己的密钥。

取词框和翻译页里的英文都能点喇叭朗读。默认用 Windows 自带的语音，可以选口音；想要更自然的声音，可以填自己的 Azure 或 Google Cloud 语音密钥。

### ✍️ AI 改句和分析

- 在任何程序里选中一句英文，按 `Alt+C+C`，改好的句子就弹出来。改了哪里标得清清楚楚，也会说为什么这么改；点“应用”直接替换原文。选中的是中文，就帮你写成英文。
- “分析”页：专门为英语学习者优化的实用风格输出。分析过的会留在历史里，随时能再看；取词框、翻译页和收藏的句子也能一键送来分析。

可选 OpenAI、Claude、DeepSeek、Gemini，或任何兼容 OpenAI 接口的服务。

### 🧠 记词

- **生词本和历史**：一键收藏，可以分多本，能导出。同一个词查到第二次起，会提醒你“查过 N 次”。
- **收藏句子**：翻译过的句子点星标就能存下来，原文和译文都在，随时点开看。
- **生词阅读**：先花两三分钟测一下词汇量，再挑几个生词，让 AI 写一篇适合你水平的文章。悬疑、科幻、修仙、职场……十几种风格任选。
- **多台电脑同步**：用你自己的 Dropbox，生词本、收藏的句子和查词历史跟着你走。

### 🧩 Chrome 扩展

网页里出现生词本中的词（包括变形和词组），会自动高亮。鼠标停一下看卡片，双击就用轻语查。

### 🎨 换个样子

内置 20 套主题。想改得更细，可以打开开发者模式里的 MCP 服务，直接跟 AI 代理说“例句字号大一点”“这本词典排紧一些”，让它动手，随时能恢复默认。

<p align="center"><img src="docs/images/themes.gif" width="760" alt="切换主题演示"></p>

## 快速上手

1. 从 [Releases](https://github.com/flashrick/QingYuDict/releases/latest) 下载 `QingYuDict-v*-win-x64.zip`。
2. 解压到任意文件夹，运行 `qingyu.exe`。不用安装。
3. 打开“设置 · 词典”，添加你的 MDX 词典。
4. 找段英文，选中一个词，按 `Ctrl+C+C`。

几件事先说一声：

- **需要自备词典文件**，轻语不附带任何词典内容。
- 第一次运行可能看到“Windows 已保护你的电脑”，这是因为程序还没有数字签名。点“更多信息” → “仍要运行”。
- 需要 WebView2 运行时。Windows 11 和更新过的 Windows 10 自带，缺了程序会告诉你去哪下载。
- 翻译和 AI 功能要填你自己的密钥，费用按各家服务的规则算。只查本地词典则什么都不用填。
- 想登录 Windows 时自动启动，到“设置 · 关于”打开“登录 Windows 时自动启动”，启动后只在托盘里。开了它的话，删除或移动程序文件夹前先在那里关掉。

<details>
<summary><b>安装 Chrome 扩展</b></summary>

1. 轻语的“设置 · 浏览器扩展”里打开“允许浏览器扩展连接”，复制连接码。
2. Chrome 打开 `chrome://extensions`，开启“开发者模式”，点“加载已解压的扩展程序”，选解压目录里的 `chrome-extension` 文件夹。
3. 点工具栏上的扩展图标 → 连接设置，粘贴连接码。

更多说明见 [chrome-extension/README.md](chrome-extension/README.md)。

</details>

## 你的数据

- 设置、生词本、查词历史都在本机的 `%APPDATA%\QingYuDict\`。词典文件留在原处，程序只读不改。
- 翻译、AI 和在线语音的密钥交给 Windows 的凭据保护，不会明文写进配置文件。
- 联网的时候，发出去的内容是这些：在线词典收到你查的词；翻译和 AI 服务收到你让它处理的文字（阅读页是生词和写作要求）；选用了在线语音，那一家会收到要念的英文；开了同步，数据存进你自己的 Dropbox；检查更新只带版本号，也可以关掉。

## 从源码构建

需要 Windows、Rust（发布流水线用的是 1.95.0）和 MSVC 生成工具。

```powershell
git clone https://github.com/flashrick/QingYuDict.git
```

```powershell
cd QingYuDict
```

```powershell
cargo build --release
```

生成的程序在 `target\release\qingyu.exe`。提交改动前请跑过：

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

一部分测试要用真实词典。用环境变量 `QINGYU_TEST_DICTS` 指向词典目录；找不到时，这些测试会标记为跳过。

### 代码结构

| 目录 | 负责什么 |
|---|---|
| `crates/app` | 主程序：主窗口、取词框、设置页、托盘 |
| `crates/mdx`、`crates/index` | 解析 MDX / MDD，建词头索引 |
| `crates/dict-core`、`crates/lemma` | 多词典并行查询，词形还原 |
| `crates/online` | 在线词典、翻译和 AI 服务 |
| `crates/render` | 生成词条页面，处理主题和样式 |
| `crates/platform` | 取词、剪贴板、窗口位置等 Windows 接口 |
| `crates/settings`、`crates/sync`、`crates/update` | 配置、同步、自动更新 |
| `crates/reading`、`crates/mcp` | 生词阅读、MCP 与浏览器扩展接口 |
| `chrome-extension` | Chrome 扩展 |

## 文档

- [功能文档](docs/功能文档.md)：每个功能具体怎么表现
- [架构文档](docs/架构文档.md)：技术方案和开发顺序
- [验收规范](docs/验收规范.md)：每个阶段怎么算做完
- [发布说明](docs/发布说明)：各版本改了什么

## 现状

轻语还在持续开发中，目前只支持 Windows 和英语的词形还原。有些较新的功能还在人工实测阶段，用着哪里别扭，欢迎[提个 Issue](https://github.com/flashrick/QingYuDict/issues)。

## 许可

程序代码按 [MIT](LICENSE) 发布。阅读页的词频表改编自 [wordfreq](https://github.com/rspeer/wordfreq)，按 CC BY-SA 4.0 发布，详见[说明](crates/reading/data/README.md)。
