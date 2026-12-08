# 轻语词典助手(Chrome 扩展)

配合轻语词典(QingYuDict)使用的 Chrome 扩展(第 15 阶段,验收见 [docs/验收/第15阶段-Chrome扩展.md](../docs/验收/第15阶段-Chrome扩展.md))。

- 网页里生词本中的词高亮显示;变形(`studies`、`went`)和词组(`give up`、`gave up`)也算。
- 鼠标停在高亮的词上出一张小卡片:在哪本生词本、查过几次、"查词"、"移出生词本"。
- 双击单词,或选中文字后点旁边的"查"图标,弹出轻语词典自己的取词框(全部词典、在线词典、翻译、星标)。
- 右键菜单"用轻语词典查询""加入生词本";快捷键 `Alt+Shift+Q` 查选中的文字。
- 工具栏弹窗:连接状态、各项开关、高亮哪本生词本、高亮样式、在当前网站停用。

## 安装(开发版)

1. 轻语词典 → 设置 · 浏览器扩展 → 打开"允许浏览器扩展连接",复制连接码。
2. Chrome 打开 `chrome://extensions`,打开"开发者模式",点"加载已解压的扩展程序",选这个文件夹。
3. 点工具栏上的扩展图标 → 连接设置,粘贴连接码,点"连接"。

发布的 zip 里同样有 `chrome-extension\` 文件夹。

## 结构

| 文件 | 作用 |
|---|---|
| `manifest.json` | Manifest V3;权限只有 `storage`、`contextMenus`、`alarms`,主机权限 `http://127.0.0.1/*` |
| `src/background.js` | 后台:调轻语词典的本机接口(`127.0.0.1:47822`,`Authorization: Bearer <连接码>`)、缓存生词表、每 30 秒问一次版本号、右键菜单、快捷键 |
| `src/match.js` | 分词和生词匹配(纯函数,内容脚本和单元测试共用) |
| `src/content.js` / `content.css` | 内容脚本:CSS 自定义高亮(不改网页 DOM)、小卡片、双击和选中文字查词、提示 |
| `src/popup.*`、`src/options.*`、`src/ui.css` | 工具栏弹窗、设置页 |
| `tests/` | 单元测试、端到端测试、假的轻语词典接口和测试网页(不打包进发布的 zip) |

接口的定义在 `crates/mcp/src/browser.rs`(HTTP 层)和 `crates/app/src/browser_host.rs`(程序一侧)。

## 测试

```
node --test chrome-extension/tests
node chrome-extension/tests/e2e.mjs
```

端到端测试用无界面的 Chrome(`--headless=new`,不在桌面上开窗口),通过 CDP 的 `Extensions.loadUnpacked` 载入扩展
(品牌版 Chrome 137 起不认 `--load-extension`),对着 `tests/fake-server.mjs` 检查。报告和截图写到主项目的
`build\qy-itest\stage15\`。Chrome 不在默认位置时用 `--chrome <路径>` 或环境变量 `QY_CHROME`。
