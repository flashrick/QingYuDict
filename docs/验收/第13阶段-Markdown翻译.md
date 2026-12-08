# 第 13 阶段:翻译页的 Markdown 验收

范围:用户新增的功能。翻译页的输入框里常会粘贴 Markdown(README、文档、聊天记录)。现在它按纯文字显示和翻译:译文区是一整块文字,标题、列表、表格都没了样子,代码块和网址也被引擎改动。本阶段让翻译页认出 Markdown:输入框里按语法着色,译文保留格式并排版显示,代码和网址原样不动。不在架构文档第 11 节原来的步骤里,作为新增的第 13 步(已加进第 11 节)。

用户已定的前提(不再讨论):

1. **输入框**仍是可编辑的文本框,显示 Markdown **源码**,按语法着色(标题、强调、列表、引用、代码、链接、表格,像代码编辑器那样)。输入法、`Ctrl+Enter`、选中英文词出"查询"按钮(第 12 阶段 D23 ~ D25)照常可用。
2. **译文**按 Markdown **排版显示**(标题、列表、表格、代码块、引用、链接、强调),有一个小开关可以看 Markdown 源码。"复制译文"复制的是 Markdown 源码。排版视图里能否选中英文词查词,本文写明(D9)。
3. **自动识别**。只有明显用了 Markdown 的文字(标题、列表项、代码围栏、链接、表格、引用等)才当 Markdown;普通句子与现在完全一样(纯文字输入框、纯文字的译文框、发给引擎的请求不变)。规则和测试用例见技术要点 2。
4. **翻译**:代码块、行内代码、网址逐字节保留;链接文字、图片说明、标题、列表项、表格单元格、强调的文字要翻译。保护在本程序这边做,四个引擎(Azure、Google、有道、DeepL)都适用;有道不支持标签。

现状:

- **翻译页**(`translate_page.rs`):输入框是组件库的 `Textarea`(`TextareaState`,4 ~ 10 行自动变高、软换行);译文区是只读的 `Textarea`;"复制译文"复制选中引擎的译文。逻辑在 `translate_session.rs`:提交、按"实际方向 + 引擎"记下结果、5000 字上限、按钮状态。
- **发请求**:`Store::translate_dir(key, text, "main:translate", dir)` → `Online::translate_dir` → 各引擎的 `Translator::translate`,一次一段文字。Azure 发 `[{"Text": …}]`,Google 发 `{"q": [..], "format": "text"}`,DeepL 发 `{"text": [..]}`,有道发表单 `q=…`。四家都只取回第一段。
- **语言识别**:`online::translate::score` / `detect`(第 12 阶段技术要点 2b),按整段原文打分。代码里的 `if`、`for`、`in`、`is` 都在虚词表里,会算成英文。
- **组件库 0.9.1**(核实结果见技术要点 4、5 和小验证):
  - `TextareaState` 不能着色:着色只在代码编辑器的状态 `EditorState` 上有(`gpui-base-0.9.1/src/input/base/kind.rs:79` 的 `decoration_layers` 对多行输入框总是空的;`TextDecoration` 在 `src/input/editor/decorations.rs:203`,只对 `InputBaseState<EditorMode>` 提供,`:878` 起,建集合是 `:924` 的 `create_decorations_collection`)。
  - 有 Markdown 排版组件 `TextView`(`gpui-base-0.9.1/src/text/text_view.rs:275` 的 `TextView::markdown`),可选中(`:376`)、读出选中的文字(`src/text/state.rs:417`),内部用 `markdown` 1.0.0 解析(`src/text/format/markdown.rs:23`)。没有"选区变了"的事件,也不能按位置设选区(只有 `select_all`、`clear_selection`,`state.rs:906`、`:892`),拿不到选区在屏幕上的位置。
  - `markdown` 1.0.0 已经在依赖树里(组件库的必需依赖,`gpui-component-0.9.1/Cargo.toml:315`),能给出带位置的语法树(`markdown-1.0.0/src/lib.rs:160` 的 `to_mdast`)。
  - tree-sitter 的 Markdown 高亮是组件库的可选特性(`gpui-component-0.9.1/Cargo.toml:198`),`gpui-kit` 没有转出这个特性;不开时高亮器是空的(`src/highlighter/mod.rs:24`)。本阶段**不用**它(D4)。

状态:**已发布 v0.3.0**(2026-12-08,用户要求发布;发布前 Markdown 识别按人工测试改过,见技术要点 2.4)。此前:**已开发,第 1、2 层通过,等你做第 3 层人工测试**(2026-12-08;验收报告见文末第二节)。"待用户决定"各条都按建议。

**第 2 层检查在 Windows 沙盒里跑**(同第 12 阶段,`tools/sandbox/run-ui-tests.ps1`,隐藏桌面),不在你的桌面上开测试窗口。翻译请求一律发给本机的假服务器(第 7 阶段 `crates/online/tests/mock` 的 `Mock`,本阶段扩展),不连真实的翻译服务。

---

## 功能清单

| 编号 | 内容 |
|---|---|
| F-01 | 自动识别 Markdown:只认明显的写法;普通句子与第 12 阶段完全一样 |
| F-02 | 输入框:识别为 Markdown 时按语法着色;语言行右端出现"Markdown"小标签 |
| F-03 | 翻译:按段翻译,代码块、行内代码、网址、HTML 原样;链接文字、图片说明、标题、列表项、表格单元格、强调的文字照常翻译;四个引擎都可用 |
| F-04 | 译文区:排版显示;标签栏右端"预览 \| 源码"切换;"复制译文"复制 Markdown 源码 |
| F-05 | 引擎改坏了格式时的退路:代码和网址绝不丢、不改;个别段落格式对不上时拆开翻译或保留原文,并在译文上方说明 |
| F-06 | 语言识别:Markdown 只看要翻译的文字,不看代码和网址 |
| F-07 | 查词:源码视图同第 12 阶段;预览视图用鼠标选中可以查(D9) |
| F-08 | 调试接口:以上状态和操作都能读取、触发 |

---

## 一、验收标准

"测试实例""状态""假服务器"的意思同第 12 阶段第一节的开头。第 2 层的样例文档见技术要点 9(`crates/online/tests/samples/markdown/`)。

每条标准后面的层级:**自动化** = 第 1 层(`cargo test`);**沙盒** = 第 2 层;**人工** = 第 3 层。

### G. 通用

| 编号 | 条件 | 层级 |
|---|---|---|
| G-01 | `cargo build`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过;每轮之后运行 `tools\prune-target.ps1` | 自动化 |
| G-02 | 不连真实服务:请求记录里的主机全是 `127.0.0.1`。Markdown 里的图片(含 `https://` 的)不加载:预览用的源码里没有图片节点(A-18),`TextView` 设了不联网的 `image_source`;测试 README 预览前后进程没有发往样例里图片主机的连接(沙盒里用 `Get-NetTCPConnection` 对比) | 自动化 / 沙盒 |
| G-03 | 全部测试前后,用户的 `%APPDATA%\QingYuDict`、`%LOCALAPPDATA%\QingYuDict` 不变(同第 12 阶段 G-03) | 沙盒 |
| G-04 | 回归:`stage12_ui` 全部重跑通过(输入框换成了编辑器状态,见 D3);`stage7_ui`(取词框翻译,不变)、`stage10_ui`、`tabstrip_ui` 通过。因本阶段有意改变而改了预期的检查逐条列出 | 沙盒 |
| G-05 | 不新增写死的颜色:`translate_page.rs`、新文件 `md_style.rs` 里没有颜色字面量(同第 12 阶段 G-05 的扫描,扫描范围加上新文件);Markdown 的颜色全部在 `theme_ui.rs` 里由主题算出 | 自动化 |
| G-06 | 不加新的包和特性:不开组件库的 `tree-sitter*`、`syntect` 特性;`online` 新依赖 `markdown = "1.0.0"`(已在 `Cargo.lock` 里,不下载新包)。发布构建的 `qingyu.exe` 比第 12 阶段大不超过 300 KB | 自动化 |

### A. 自动化检查(第 1 层)

**识别**(`online::markdown`,纯函数)

| 编号 | 条件 | 层级 |
|---|---|---|
| A-01 | `is_markdown(text)`:技术要点 2.5 的测试用例表逐条核对(20 条不是、16 条是) | 自动化 |
| A-02 | `evidence(text)` 返回命中的强特征、弱特征种类(如 `{strong: ["fence"], weak: ["list", "strong"]}`),与表中"依据"一列相同;围栏代码块里的行不参与判断(围栏里的 `# comment`、`- x` 不算) | 自动化 |
| A-03 | 识别的速度:5000 字的样例(README 去掉围栏)在调试构建下 `is_markdown` 少于 2 毫秒(20 次中位数);只按行扫,不建语法树 | 自动化 |

**分段、编码、组装**(`online::markdown`,纯函数;"假引擎"是测试里的函数,把要翻译的文字换掉、标记原样带回)

| 编号 | 条件 | 层级 |
|---|---|---|
| A-04 | `plan(text)` 的分段:对每个样例文档,段的列表(种类、要翻译的文字、行内元素)与快照相同。不成段的:围栏和缩进代码块、HTML 块、开头的 YAML、链接定义行、表格对齐行、分隔线、只有数字和符号的段 | 自动化 |
| A-05 | 结构不变:用四个假引擎(英文转大写;每段前加"译:";整段换成同样长度的汉字;把词序倒过来)翻译全部样例,组装出的 Markdown 再解析:块的种类和层次(标题级别、列表嵌套深度和有序/无序、表格行列数、引用层数、代码块个数)与原文相同;**受保护的部分逐字节相同**(代码块的内容和信息串、行内代码、自动链接、裸网址、链接和图片的地址与标题、HTML、YAML、链接定义行),个数和先后顺序也相同 | 自动化 |
| A-06 | HTML 编码(Azure、Google、DeepL):技术要点 3.2 表里的例子逐字核对(`Use **bold** words` → `Use <b id="1">bold</b> words` 等) | 自动化 |
| A-07 | HTML 解码容错:技术要点 3.4 的表逐条核对(标签名大写、属性用单引号或没有引号、标签两边多了空格、实体 `&#39;` `&amp;` `&nbsp;`、整段被引擎挪了位置的链接 → 都能还原;编号丢了、重复、不配对、多出不认识的标签 → 这一段判为失败) | 自动化 |
| A-08 | 占位符编码和解码(有道):同 A-06、A-07 的表的占位符那一列;全角的 `｛｛1｝｝`、括号里多了空格也能认;原文本身含 `{{` 或 `}}` 的段直接走第二级退路 | 自动化 |
| A-09 | 退路(技术要点 3.5):第一级解码失败的段走第二级(按行内元素拆开、只发纯文字);第二级返回的条数不对或某条为空 → 那一小段保留原文。**乱改测试**:固定种子,对 README 的每段编码结果随机做 1000 次破坏(删、复制、调换标签或占位符,删掉一半文字,插入 `</b>`),每次组装的结果都满足 A-05 的"受保护部分逐字节相同",程序不崩溃 | 自动化 |
| A-10 | 转义:译文里的 `*`、`_`、`` ` ``、`[`、`]`、`<`、`\` 被转义;段首的 `#`、`>`、`- `、`+ `、`1. ` 被转义;表格单元格里的 `\|` 和换行被处理(技术要点 3.6);转义只加在译文上,不碰受保护的部分 | 自动化 |
| A-11 | 中文的空格和强调:译成中文时,引擎在标签两边加的空格去掉(`使用 <b>粗体</b> 词` → `使用**粗体**词`);强调标记旁边是标点、重新解析后强调没了时,在标记外侧加一个空格再试,还不行就去掉这一处强调,只留文字(技术要点 3.6 的表) | 自动化 |
| A-12 | 分批(技术要点 3.3):按各家的上限把段装进批次,顺序不变;README 和 120 格的表格在四家的请求数与表中相同;超过 10 批 → 不发请求,出错"这段 Markdown 的段落太多,请分成几次翻译" | 自动化 |
| A-13 | 语言识别只看正文:`prose(text)` 只含要翻译的文字;`readme_zh.md`(中文正文 + 一大段英文代码)整段打分是英文,按 `prose` 打分是中文,方向提示"中文 → 英文";纯文字时 `prose` 不用,结果与第 12 阶段相同 | 自动化 |
| A-14 | **纯文字不变**:对不是 Markdown 的原文,`TranslateSession::submit` 给出的请求与第 12 阶段相同(原文、方向、引擎);四家的请求与第 12 阶段逐字节相同(Azure 没有 `textType`,Google 是 `"format":"text"`,DeepL 没有 `tag_handling`,有道表单不变),由 `online/tests/http.rs` 现有的检查保证,本阶段不改它们的预期 | 自动化 |

**引擎**(`online/tests/http.rs`,用假服务器)

| 编号 | 条件 | 层级 |
|---|---|---|
| A-15 | `translate_many`:Azure 发 `[{"Text": 段1}, {"Text": 段2}, …]`,带 `textType=html`;Google 发 `{"q": [..], "format": "html"}`;DeepL 发 `{"text": [..], "tag_handling": "html"}`;有道按小验证 X5 定的方式(批量接口,或用换行连成一个 `q`)。纯文字的第二级退路:Azure 不带 `textType`(默认 plain),Google `"format":"text"`,DeepL 不带 `tag_handling`。源语言参数同第 12 阶段 A-08c | 自动化 |
| A-16 | `parse_*_many`:返回的条数与发出的不同 → `Error::Parse`;四家的出错状态码与第 12 阶段相同(密钥无效、额度用完、网络失败);Google 的 HTML 结果里的实体照常解码 | 自动化 |

**界面逻辑**(`translate_session.rs`、`md_style.rs`,纯函数)

| 编号 | 条件 | 层级 |
|---|---|---|
| A-17 | 会话:提交时记下是不是 Markdown(按提交的原文判断);结果按"实际方向 + 引擎"记下(同第 12 阶段),Markdown 的结果带分段的统计(段数、请求数、拆开的段数、保留原文的段数);再次提交同一段、点回已翻过的引擎都不发请求;"复制译文"复制 Markdown 源码,与视图无关;"预览 \| 源码"的选择在本次运行中保持,换原文、换引擎不变;结果区上方的说明行(技术要点 6)逐字核对;进度文字"正在翻译… 2 / 3"只在多于一批时出现 | 自动化 |
| A-18 | 预览用的源码 `display_source(markdown)`:图片 `![说明](地址)` 换成链接 `[图片:说明](地址)`,链接里的图片同样换;其余不变。结果里没有图片节点 | 自动化 |
| A-19 | 输入框的着色区间 `highlight_spans(text)`:`readme_en.md` 的区间(位置、种类)与快照相同;不是 Markdown 时为空;围栏代码块里只有"代码"一种;每个区间的两端在字符边界上(含汉字的样例) | 自动化 |
| A-20 | 预览视图的"查询":选中的文字用第 12 阶段的 `lookup_word` 判断;按钮放在松开鼠标的位置(同第 12 阶段 A-17 的退路);没有鼠标位置时(调试接口的全选)放在译文区左上角往里 8、8 | 自动化 |
| A-21 | 调试接口新增的操作(技术要点 7):参数解析正确;`view` 的 `mode` 不认识、结果不是 Markdown 时切视图、预览视图里按位置 `select` → 400,说明原因 | 自动化 |

### W. 第 2 层(沙盒)

检查程序 `crates/app/tests/stage13_ui.rs`(`cargo test -p app --test stage13_ui -- --ignored --test-threads=1`,在沙盒里运行)。报告、状态快照、截图写到 `target/qy-itest/stage13/`,验收时复制到 `docs/验收/证据/第13阶段/`。假服务器的密钥前缀见技术要点 7.3。

| 编号 | 条件 | 层级 |
|---|---|---|
| W-01 | 纯文字不变:输入第 12 阶段的长句和 `plain_steps.txt`、`plain_email.txt`,提交 → `translate.markdown.input`、`submitted` 为假;假服务器收到的请求与第 12 阶段 W-04 相同(Azure 一个请求,没有 `textType`,正文 `[{"Text": 原文}]`);译文区是第 12 阶段的只读多行框(`markdown.result_widget` 为 `textarea`),标签栏右端没有"预览 \| 源码" | 沙盒 |
| W-02 | 输入框识别和着色:`set_text` 为 `readme_en.md` → `markdown.input` 为真,`markdown.evidence` 与 A-02 相同,`markdown.highlights` 各种类的个数与 A-19 的快照相同(等后台算完,最多 1 秒),语言行有"Markdown"标签;再 `set_text` 为一句普通的英文 → `input` 为假,`highlights` 为空,标签消失。着色不改文字:`translate.text` 与设进去的逐字相同 | 沙盒 |
| W-03 | Azure 翻译 README(密钥 `ok-…`):`submit` → 假服务器收到 1 个请求,带 `textType=html`,正文数组的条数等于 `markdown.segments`;**请求正文里没有任何代码块的内容**(逐个代码块查找);`state` 为 `done`,`result` 是组装好的 Markdown:每段以 `azure:` 开头(假服务器的译文是"引擎编号 + 冒号 + 原条"),代码块、行内代码、网址与原文逐字节相同;`markdown.view` 为 `rendered`,`result_widget` 为 `textview`;截图 | 沙盒 |
| W-04 | 四家各翻一次 README 和 `tables.md`:请求数与技术要点 3.3 的表相同;各家的标记参数(A-15);每家的结果都满足 A-05 的"受保护部分逐字节相同" | 沙盒 |
| W-05 | 第一级失败 → 第二级:Google 密钥 `drop-…`(假服务器删掉每段的第一个标签)→ 多 1 个请求(纯文字,`format: "text"`);`markdown.last.split` 等于含标签的段数;译文上方有"有 N 段的格式没能和译文对上,已拆开翻译";代码和网址逐字节相同 | 沙盒 |
| W-06 | 第二级也不对 → 保留原文:DeepL 密钥 `count-…`(每次少回一条)→ 第一批整批判为失败、第二级也少一条:`markdown.last.kept` > 0,说明行"有 N 段没有译出,保留了原文";结果仍满足 A-05 | 沙盒 |
| W-07 | 分批和进度:DeepL 翻 `tables.md`(约 120 格)→ 3 个请求,**一个接一个**(后一个的到达时刻晚于前一个回复的时刻);假服务器每批晚 1 秒回 → 期间 `markdown.progress` 依次为 `{done: 0, total: 3}`、`{1, 3}`、`{2, 3}`,结果区"正在翻译… 1 / 3"(截图);其间切到查词页再切回,结果照常到达 | 沙盒 |
| W-08 | 批中出错:第二批回 503 → `state` 为 `failed`,"连不上 DeepL:服务器返回 503" + "重试",不显示一半的译文;点重试 → 三批重新发,成功后显示 | 沙盒 |
| W-09 | 预览 / 源码 / 复制:`translate {op: "view", mode: "source"}` → `markdown.view` 为 `source`,`result_widget` 为 `editor`,源码区有着色(`markdown.result_highlights` 不为空);`copy` → 内存剪贴板是 Markdown 源码,与 `result` 相同;切回 `rendered` 再 `copy`,剪贴板相同。换到 Google 标签、提交新的 Markdown 原文后,视图仍是上次选的 | 沙盒 |
| W-10 | 查词:源码视图里 `select` 一个英文词 → 出"查询"按钮,`lookup` 弹出取词框(同第 12 阶段 W-19)。预览视图:原文 `# Title\n\nbody`,Azure 规则回 `["quick", "brown"]` → `translate {op: "select_all", box: "result"}` → `lookup_button.word` 为 `quick brown`,`lookup` 弹出取词框查它;预览视图里按位置 `select` → 400 | 沙盒 |
| W-11 | 语言识别:`readme_zh.md` 自动识别 → `translate.hint` 为"中文 → 英文",请求的目标语言是英文;`markdown.prose_detect` 的中文分大于英文分,`translate.detect`(整段)英文分更大 | 沙盒 |
| W-12 | 缓存和"原文已修改":README 翻完后再 `submit` → 没有新请求;点 Google 再点回 Azure → Azure 不重发;改输入框的一个字 → `stale` 为真,说明行同第 12 阶段;这时点 DeepL → 翻的是修改前的原文(同第 12 阶段 W-10) | 沙盒 |
| W-13 | 输入框与第 12 阶段一样:空、1 行、10 行、20 行时 `input_bounds` 的高度与第 12 阶段的实测相同(±1);字体是界面字体(`markdown.input_font` 与 `look.font` 相同);`key enter` 换行、`key ctrl-enter` 提交;进入翻译页时全选(第 12 阶段 W-16);Markdown 原文时同样成立 | 沙盒 |
| W-14 | 截图(观感由你看):第 12 阶段 W-18 的 7 套主题,每套截:输入框里的 README(着色)、预览、源码视图、有说明行的结果;另用 09 截最小窗口 800 × 520 的预览和 1600 宽的预览各一张 | 沙盒 |

机器做不了的:真实引擎对标签和占位符的处理(各家会不会挪动、丢掉、翻译占位符)、真实译文的格式好不好、输入法在着色的输入框里的表现、各套主题下着色的颜色是否舒服、用鼠标选中预览里的词。

### T. 性能

阈值的定法沿用前几个阶段:用发布构建实测一轮,取实测值的 2 ~ 3 倍,再请你确认。沙盒是软件渲染,画一帧的时间都用同环境的对照项比较(第 12 阶段已定)。

| 编号 | 项目 | 估计阈值 |
|---|---|---|
| T-01 | 输入框里是 5000 字的 Markdown 时打一个字,到下一帧画完(20 次中位数) | 比同样 5000 字的纯文字(第 12 阶段 T-02 的量法)多不超过 5 ms |
| T-02 | 5000 字 Markdown 的着色重新计算(后台线程,发布构建,20 次中位数) | ≤ 15 ms |
| T-03 | 最后一批回复到达 → 预览画完(5000 字 README,发布构建) | 比同样字数的纯文字译文多不超过 50 ms |
| T-04 | 翻译页有 5000 字 Markdown 原文和四个引擎的结果、预览和源码都打开过,主进程专用字节与空翻译页相比之差 | ≤ 8 MB |
| T-05 | 发布构建的 `qingyu.exe` 大小与第 12 阶段相比之差(G-06) | ≤ 300 KB |

### M. 第 3 层(人工实测,由用户执行)

阶段结束时写出详细步骤(格式按验收规范 2.3)。下面是草稿,`<样例目录>` 指 `crates/online/tests/samples/markdown`。

| 编号 | 内容 |
|---|---|
| M-01 | 在 GitHub 上打开一个项目的 README,点"Raw",全选复制,粘贴到翻译框:着色是否看得清、是否像代码编辑器;接着用中文输入法在里面打字、回车、`Ctrl+Enter`;选中一个英文词点"查询" |
| M-02 | 用你自己的密钥,依次用每个引擎翻译 `<样例目录>\readme_en.md`:看预览里标题、多层列表、表格、代码块、引用、链接是否都在;代码块里的注释和字符串没有被翻译;"Use **bold** words"这类句子里粗体落在译文的哪个词上是否合理;有没有出现"格式没能对上"的说明行,有的话把引擎和段数写进备注 |
| M-03 | 同 M-02,用 `<样例目录>\readme_zh.md` 中译英 |
| M-04 | 普通文字不受影响:粘贴几段普通的英文、带"1. 2. 3."步骤的说明、带 `>` 引用的邮件回复:输入框不着色、没有"Markdown"标签,译文与以前一样 |
| M-05 | 点"源码",看着色;点"复制译文",粘贴到一个能预览 Markdown 的编辑器(如 VS Code 的预览),样子与翻译页的预览一致 |
| M-06 | 预览里点一个链接 → 用默认浏览器打开;鼠标停在链接上显示网址;图片显示为"图片:说明"的链接文字,不显示图片 |
| M-07 | 预览里用鼠标拖选、双击选中一个英文词,点"查询";试一次用键盘 `Shift+→` 选(预计不能,见 D9),切到"源码"再试 |
| M-08 | 7 套主题(01、05、09、13、17、04、10)下看输入框的着色和预览,尤其深色主题下的代码、链接颜色 |
| M-09 | 有道专项:翻译 `<样例目录>\edge.md`,看行内代码、链接在译文里是否还在原处(有道没有标签功能,用的是占位符,见技术要点 3.2) |

---

## 设计决定

每条一句理由。带 * 的在"待用户决定"里另有说明。

| 编号 | 决定 | 理由 |
|---|---|---|
| D1* | **自动识别**,只认明显的写法:有一个"强特征"(代码围栏、表格、链接或图片、标题加别的行、Setext 标题、任务列表)就是 Markdown;否则要有两种不同的"弱特征"(列表、引用、加粗或删除线、行内代码、分隔线、单独一行的标题)。规则和用例见技术要点 2 | 前提 3。一句话里有个 `*`、开头是"1."、几行 `-` 列表、邮件的 `>` 引用,都是普通文字里常见的,单独出现时不算。人工测试后:成对的 `**`、`~~` 和行内代码改为强特征(技术要点 2.4) |
| D2 | 输入框**每次改动都判断**(着色和"Markdown"标签跟着变);翻译按**提交时**的原文判断,结果记着这一次是不是 Markdown | 粘贴后马上看到着色;提交之后再改原文不影响已有的译文怎么显示 |
| D3 | 输入框**一直用组件库的编辑器状态 `EditorState`**(纯文字和 Markdown 都是),关掉行号、折叠、缩进线、自动补括号、智能缩进、搜索框,字体、字号、行高、内边距、4 ~ 10 行自动变高都做成与现在的 `Textarea` 一样;只在识别为 Markdown 时加着色。备选:纯文字用 `Textarea`、Markdown 换成编辑器,两个控件来回换 | 组件库里只有编辑器状态能着色(现状)。来回换控件会丢撤销记录(粘贴之后 `Ctrl+Z` 撤不回)、丢焦点和输入法状态;同一个控件只是加减着色,打字不受影响。代价:纯文字的输入框也换了控件,所以 X1 要先核实与现在一样,`stage12_ui` 全部重跑(G-04) |
| D4 | 着色**自己算**:用 `markdown` 包的语法树求出区间,作为编辑器的"文字装饰"(`TextDecoration`,颜色、粗体、斜体、底色)画上去;颜色全部从主题算出。**不用** tree-sitter | tree-sitter 要加组件库特性、编译 C 代码、增大程序;它的颜色取自组件库的代码主题(`gpui-component-0.9.1/src/input/input.rs:562`、`:576` 每次画时都用组件库主题覆盖),接不上本程序的 20 套主题。`markdown` 包已在依赖树里,与译文的排版用的是同一个解析器 |
| D5 | 着色在后台线程算,输入停 100 毫秒后算一次;两次之间文字装饰跟着编辑移动(组件库自带) | 5000 字解析一次要几毫秒到十几毫秒,不能放在打字的那一帧里 |
| D6 | 识别为 Markdown 时,语言行最右端出现一个小标签"Markdown"(`text_xs`、`shell.muted`、描边),鼠标停留提示"按 Markdown 翻译:代码和网址保持原样,译文保留格式" | 让你知道为什么输入框变了颜色、译文会排版;不加开关(D1*、待用户决定第 2 条) |
| D7 | 译文(Markdown)用组件库的 `TextView` **排版显示**;引擎标签栏右端、"复制译文"左边是"预览 \| 源码"两段的小切换,默认"预览",本次运行中记住选择;"源码"是只读的编辑器状态,着色同输入框。纯文字的译文不变(只读 `Textarea`),不出切换 | 前提 2。切换放在"复制译文"旁边:都是"对这份译文做的事";它只在 Markdown 译文时出现 |
| D8* | 预览里:链接显示为链接色,点了用默认浏览器打开(走程序现有的外部链接函数,测试时受 `open_external` 控制),鼠标停留显示网址;**图片不加载**,显示为"图片:<说明>"的链接文字;代码块等宽、不着色;表格、引用、列表用 `TextView` 的样式,颜色从主题来 | 加载网络图片会让翻译页悄悄联网、也可能很慢;翻译要看的是文字。`TextView` 默认自己打开网址、自己加载图片,都要接管 |
| D9 | **查词**:源码视图与第 12 阶段完全一样。预览视图:用鼠标选中(拖选、双击)1 ~ 3 个英文词时出"查询"按钮,放在松开鼠标的地方;**键盘选中不出按钮**,要用时切到"源码" | `TextView` 能读出选中的文字(`state.rs:417`),但没有"选区变了"的事件,也拿不到选区的位置;松开鼠标时去读,够用。键盘选中没有可挂的事件 |
| D10 | 翻译的单位是"段":段落、标题、表格单元格(列表项、引用里的段落就是段落)。不发给引擎、原样放回的:围栏和缩进代码块、行内代码、自动链接和裸网址、链接和图片的地址与标题、HTML、开头的 YAML、链接定义行、脚注编号、硬换行。要翻译的:段里的文字,包括强调、链接文字、图片说明 | 前提 4。以段为单位,句子里的粗体、链接不把句子切断,引擎看到的是整句 |
| D11 | 行内格式的标记方式:Azure、Google、DeepL 用 **HTML 标签**(三家官方都支持,`textType=html`、`format=html`、`tag_handling=html`);有道用**占位符** `{{1}}…{{/1}}`。两种都从同一个中间表示编码,解码后都按编号对回原来的元素 | 三家的 HTML 模式是为"保留标记、按译文挪动位置"做的,比占位符稳;有道没有标签功能,只能用占位符。原地址、代码都按编号从本程序这边放回,引擎改了标签里的内容也不影响 |
| D12 | 一次请求发**多段**(各家都支持数组或批量),按各家的上限分批,同一引擎**一批接一批**地发,不并发;超过 10 批不翻译,提示分几次 | 请求数少、不撞频率限制;5000 字以内通常一个请求(技术要点 3.3) |
| D13 | **三级退路**:① 整段带标记翻译,解码校验;② 校验不过的段按行内元素拆成小段,只发纯文字(再一个请求),按原来的结构拼回;③ 第二级的条数不对或为空的小段保留原文。最后对整篇做一次检查:受保护的部分必须逐字节相同,否则整次算"返回的内容无法识别" | 无论引擎怎么改标记,代码和网址都从本程序这边原样放回,不会丢、不会错;格式对不上时宁可丢一点语气,也不出错乱的 Markdown |
| D14 | 5000 字上限**按输入框里的全部文字**算(去首尾空白,包括代码块),与第 12 阶段相同 | 字数显示和"超过 5000 字"的规则不变;发给引擎的通常更少(代码不发),标记多出的部分由分批保证不超过各家上限 |
| D15 | Markdown 原文的**语言识别只看要翻译的文字**(`prose`):去掉代码块、行内代码、网址、HTML 之后再用第 12 阶段的 `score` 打分 | 代码里的 `if`、`for`、`in`、`is` 都是虚词表里的词,中文 README 带一段英文代码会被判成英文 |
| D16 | 缓存同第 12 阶段:按"实际方向 + 引擎"记下结果,翻过的不重复请求;Markdown 的结果多记分段统计。批中任何一批出错,整次算出错(同第 12 阶段的五种提示),"重试"把所有批重发 | 不显示一半的译文;规则与纯文字一致 |
| D17 | 纯文字时**一切照旧**:请求、译文框、复制、查词都与第 12 阶段相同 | 前提 3 |
| D18 | 多于一批时结果区显示"正在翻译… 2 / 3";有退路发生时,译文上方加说明行(技术要点 6),颜色同"原文已修改" | 长文档要等几秒,要让人知道在走;格式没保住要说出来 |

---

## 技术要点(供开发参考)

确认后写进架构文档(本次已在 7.1 加了"翻译页的 Markdown"一节,标为设计中)。

### 1. 模块与数据

- **`crates/online/src/markdown.rs`(新,纯函数,不依赖 gpui 和网络)**:
  - 识别:`is_markdown(text) -> bool`、`evidence(text) -> Evidence`(技术要点 2)。
  - 分段:`plan(text) -> Plan`;`prose(text) -> String`(语言识别用,D15)。
  - 编码、解码:`encode(seg, Markup) -> String`、`decode(seg, &str, Markup) -> Result<Vec<Run>, DecodeError>`;第二级的 `pieces(seg) -> Vec<Piece>`。
  - 组装:`assemble(plan, outcomes) -> String`;最后的检查 `check_protected(plan, &str) -> bool`。
  - 界面用:`highlight_spans(text) -> Vec<(Range<usize>, Span)>`(输入框和源码视图的着色,`Span` 是种类,不含颜色);`display_source(md) -> String`(预览用,图片换成链接,A-18)。
- **`crates/online/src/translate.rs`**:`Markup { Plain, Html, Placeholder }`、`Limits { max_items, max_chars }`;`Translator` 加 `markup()`、`limits()`、`translate_many(net, creds, texts, dir, markup)`;四家的 `parse_*_many`。原来的 `translate` 不动(纯文字和取词框照旧走它)。
- **`crates/online/src/lib.rs`**:`Online::translate_markdown(key, text, dir, origin) -> Receiver<MdEvent>`,在网络线程上分段、分批、顺序发送、解码、退路、组装。`MdEvent::Progress { done, total }`、`MdEvent::Done(Result<MdTranslated, Error>)`;`MdTranslated { markdown, segments, requests, split, kept }`。`Error` 加 `TooManySegments`(超过 10 批)。
- **`crates/app/src/translate_session.rs`**:`Submitted` 加 `markdown: bool`;`Request` 加 `markdown`;结果的值从 `TranslateResult` 改为 `Result<Translated, Error>`,`Translated { text, md: Option<MdReport> }`;`PageState::Done` 带上 `md`;`direction` / `direction_hint` 对 Markdown 用 `prose`;`ResultView { Rendered, Source }`(本次运行中保持);说明行和进度文字的纯函数。
- **`crates/app/src/translate_page.rs`**:输入框换成 `EditorState`(D3);着色的后台计算和 `TextDecorationCollection`;"Markdown"标签;译文区三种控件(纯文字 `Textarea`、预览 `TextView`、源码只读 `EditorState`);"预览 \| 源码"切换;预览里的查词;调试状态。
- **`crates/app/src/md_style.rs`(新)**:`Span` → `HighlightStyle`(输入框、源码视图),`TextViewStyle`(预览),都只从 `Look` 取色。
- **`crates/app/src/theme_ui.rs`**:`Look` 加 `md: MdColors`(技术要点 4.3),由主题的配色算出。
- **`crates/app/src/store.rs`**:`translate_markdown(key, text, origin, dir)`,同 `translate_dir`。

### 2. 识别规则

#### 2.1 预处理

只用于判断,不改原文。原文去首尾空白;按 `\n` 分行,去掉行尾的 `\r`;制表符按 4 个空格算缩进。"行首"指行首最多 3 个空格(`^ {0,3}`)。

先找**围栏代码块**:一行以 3 个以上的 `` ` `` 或 `~` 开头(行首),后面可以有信息串;之后第一行以同一字符、个数不少于开头的围栏(后面只有空白)把它关上。关上了才算代码块;没关上的不算,它后面的行照常判断。代码块里面的行不参加下面的判断。

#### 2.2 强特征(有一个就是 Markdown)

| 种类 | 名称(`evidence` 里) | 怎么认 |
|---|---|---|
| 代码围栏 | `fence` | 2.1 里关上了的围栏代码块 |
| 表格 | `table` | 一行含 `\|`,去掉首尾的 `\|` 后按 `\|` 分出至少 2 格;下一行是对齐行:`^ {0,3}\|? *:?-+:? *(\| *:?-+:? *)+\|? *$`,全行至少 3 个 `-`;两行的格数相同 |
| 链接或图片 | `link` | `!?\[文字\](地址)`:文字非空、不跨行;地址不含空白(或用 `<…>` 括起),后面可有 `"标题"`;`[` 前面不是字母、数字、`\`、`]`。或者引用式 `[文字][标签]`,且文中有定义行 `^ {0,3}\[标签\]: *\S+`(标签不分大小写) |
| 标题 | `heading` | `^ {0,3}#{1,6}[ \t]+\S`,且全文非空行至少 2 行 |
| Setext 标题 | `setext` | 一行非空、不是列表项的文字,下一行是 `^ {0,3}={3,} *$` |
| 任务列表 | `task` | `^[ \t]*[-*+] \[[ xX]\] \S` |
| 加粗或删除线 | `strong` | 同一行里成对的 `**`、`~~`,写法同 2.3 的 `__`(人工测试后改为强特征,见 2.4) |
| 行内代码 | `code` | 同一行里成对的单个或两个反引号,中间至少一个非空白字符(人工测试后改为强特征) |

#### 2.3 弱特征(按种类计,同一种出现多处只算 1)

| 种类 | 名称 | 怎么认 |
|---|---|---|
| 列表 | `list` | 至少 2 行是列表项:`^[ \t]*([-*+]\|\d{1,9}[.)])[ \t]+\S` |
| 引用 | `quote` | 至少 1 行 `^ {0,3}>` |
| 下划线加粗 | `strong` | 同一行里成对的 `__`,中间有字,紧挨着开标记的右边、关标记的左边不是空白(`__init__` 这类写法常见,只算弱特征;已有 `**`、`~~` 的强特征时不再记)。单个的 `*x*`、`_x_` 不算(乘号、`snake_case` 太常见) |
| 分隔线 | `rule` | `^ {0,3}([-*_])[ \t]*(\1[ \t]*){2,}$` |
| 单独的标题 | `heading1` | 符合标题的写法,但全文只有这一行非空 |

#### 2.4 判定

强特征至少 1 个 → Markdown;否则弱特征至少 2 种 → Markdown;否则是纯文字。

为什么这样定:强特征在普通文字里几乎不会出现(`[文字](地址)`、`|---|---|`、关上的 ```` ``` ````);弱特征各自在普通文字里都常见(编号步骤、邮件引用、强调一个词、提到一个命令),两种同时出现时才说明作者在写 Markdown。链接是强特征:一句话里只有一个链接,当 Markdown 翻能保住网址,当纯文字翻网址可能被改。

**人工测试后的修改(2026-12-08)**:`**`、`~~` 和行内代码原是弱特征。实测 "…but slowly they \*\*drip away\*\*." 被当纯文字发给 Azure,引擎把 `**` 当成引号,"drip away" 单独译成了"滴滴",意思和格式都丢了。改为强特征:这些记号原样发给引擎总会出问题,当 Markdown 翻至少能保住格式和代码。`__` 仍是弱特征。

#### 2.5 测试用例表(A-01 逐条写成单元测试;`\n` 是换行)

**不是 Markdown**

| # | 原文 | 依据 | 说明 |
|---|---|---|---|
| N1 | `I like apples.` | — | |
| N2 | `1. Hello` | — | 列表要 2 行 |
| N3 | `1. Open the file.\n2. Save it.` | list | 只有一种弱特征 |
| N4 | `- milk\n- eggs\n- bread` | list | |
| N5 | `5 * 3 * 2 = 30` | — | 单个 `*` 不算 |
| N6 | `Use my_var_name and *args here` | — | |
| N7 | `# 1 priority` | heading1 | 只有一行 |
| N8 | `> Thanks for the update.\n> See you.` | quote | 邮件引用 |
| N9 | `See section [3] for details (page 5).` | — | `]` 后面不是 `(` |
| N10 | `arr[i](x) is a call` | — | `[` 前面是字母 |
| N11 | `Call __init__ first` | strong(弱) | `__` 只算弱特征 |
| N13 | `C# and F# are languages.\nI use C# daily.` | — | `#` 不在行首 |
| N14 | `Visit https://example.com/a_b_c now` | — | 裸网址不算 |
| N15 | `[1] Smith, J. (2020). Title.` | — | |
| N16 | `【注意】(重要)请勿触摸` | — | 全角括号 |
| N17 | `Name\n----\nAge` | rule | |
| N18 | ```` ```\ncode without closing ```` | — | 围栏没关上 |
| N19 | `a \| b \| c` | — | 没有对齐行 |

**是 Markdown**

| # | 原文 | 依据 |
|---|---|---|
| P1 | `# Title\n\nSome text.` | heading |
| P2 | ```` ```rust\nfn main() {}\n``` ```` | fence |
| P3 | `\| Name \| Age \|\n\|---\|---\|\n\| Tom \| 3 \|` | table |
| P4 | `See [the docs](https://example.com) for details.` | link |
| P5 | `![logo](logo.png)` | link |
| P6 | `- [ ] write tests\n- [x] fix bug` | task(另有 list) |
| P7 | `- **Bold** item\n- other item` | strong(另有 list) |
| P8 | ``> Note: run `npm i` first`` | code(另有 quote) |
| P9 | `Title\n=====\nBody text` | setext |
| P10 | ``1. Run `make`\n2. Done`` | code(另有 list) |
| P11 | `Read [the guide][g].\n\n[g]: https://example.com/guide` | link(引用式) |
| P12 | `## 安装\n\n运行下面的命令。` | heading |
| P13 | `---\n\n**Note** this is important` | strong(另有 rule) |
| P14 | ```` ```bash\n# install\nnpm i\n``` ```` | fence(围栏里的 `# install` 不算标题) |
| P15 | `~~~\ncode\n~~~` | fence |
| P16 | `readme_en.md` 全文 | fence、table、link、heading、task、strong、code;list、quote、rule |
| P17 ~ P20 | `but slowly they **drip away**.`、`**Warning:** do not touch`、`我们用 **React** 写前端`、``Run `git status` first.`` | strong 或 code(人工测试后从"不是 Markdown"移来) |

### 3. 翻译

#### 3.1 分段

用 `markdown::to_mdast(text, ParseOptions::gfm())`,另开 `frontmatter`,关掉 `math_text`、`math_flow`(否则 `$5 and $10` 会被当成公式)。节点的位置按字节(X4 核实)。

```rust
pub struct Plan { pub source: String, pub segments: Vec<Segment> }

pub struct Segment {
    pub kind: SegKind,              // Paragraph / Heading(level) / TableCell
    pub range: Range<usize>,        // 在 source 里要换掉的字节范围(段的行内内容)
    pub runs: Vec<Run>,
    pub prefixes: Vec<String>,      // 第 2、3…行行首的容器前缀(引用的 "> "、列表的缩进),硬换行后补上
}

pub enum Run {
    Text(String),                                   // 要翻译的文字(已去掉转义)
    Atom { id: u32, src: Range<usize> },            // 行内代码、自动链接、裸网址、行内 HTML、脚注引用:原样
    Break { id: u32, src: Range<usize> },           // 硬换行:原样 + "\n" + 前缀
    Pair { id: u32, kind: PairKind,                 // 强调、加粗、删除线、链接、引用式链接、图片
           open: Range<usize>, close: Range<usize>, // 源码里的开、关两截,原样放回(如 "**";"[" 和 "](https://… \"t\")")
           children: Vec<Run> },
}
```

- 成段的是"行内容器":段落、标题、表格单元格。列表项、引用、脚注定义里的段落也是段落;列表的层次、序号、缩进,引用的 `>`,表格的 `|` 和对齐行都在段外,不动。
- 图片是 `Pair`:开 `![`,关 `](地址 "标题")`,中间的说明当文字翻译。
- 软换行(段内的普通换行)在 `Text` 里并成一个空格;两边都是汉字时直接相连。所以译文的一段在一行里,换行前缀不会丢。
- 段里没有一个字母(拉丁或汉字)的不发(如 `1.0`、`—`、空单元格)。
- 编号 `id` 在一段内从 1 开始。

#### 3.2 编码

| 元素 | HTML(Azure、Google、DeepL) | 占位符(有道) |
|---|---|---|
| 文字 | 转义 `& < >` | 原样 |
| 加粗 | `<b id="1">…</b>` | `{{1}}…{{/1}}` |
| 强调 | `<i id="2">…</i>` | `{{2}}…{{/2}}` |
| 删除线 | `<s id="3">…</s>` | `{{3}}…{{/3}}` |
| 链接 | `<a id="4">链接文字</a>`(不带地址) | `{{4}}…{{/4}}` |
| 图片 | `<span id="5">说明</span>` | `{{5}}…{{/5}}` |
| 行内代码、网址、HTML | `<code id="6" translate="no" class="notranslate">内容</code>` | `{{6}}` |
| 硬换行 | `<br id="7">` | `{{7}}` |

例(A-06 逐字核对):

| 原文的段 | HTML | 占位符 |
|---|---|---|
| `Use **bold** words` | `Use <b id="1">bold</b> words` | `Use {{1}}bold{{/1}} words` |
| ``Run `cargo build` first`` | `Run <code id="1" translate="no" class="notranslate">cargo build</code> first` | `Run {{1}} first` |
| `See [the docs](https://x.y/a) now` | `See <a id="1">the docs</a> now` | `See {{1}}the docs{{/1}} now` |
| `**see [x](u)** & more` | `<b id="1">see <a id="2">x</a></b> &amp; more` | `{{1}}see {{2}}x{{/2}}{{/1}} & more` |
| `a < b` | `a &lt; b` | `a < b` |

行内代码在 HTML 里带上内容,是为了让引擎知道那里有个名词,语法更通顺;解码时不看它,按编号放回原文。原文含 `{{` 或 `}}` 的段不能用占位符,直接走第二级(A-08)。

请求:Azure 查询参数加 `textType=html`;Google 正文 `"format": "html"`;DeepL 正文 `"tag_handling": "html"`;有道见 X5。第二级的纯文字请求:Azure 不带 `textType`,Google `"format": "text"`,DeepL 不带 `tag_handling`。

#### 3.3 分批和请求数

各家的上限(开发时按官方文档核实,写成常量;"字"按编码后的字符数):

| 引擎 | 标记 | 一批最多 | README(约 45 段、3000 字) | `tables.md`(约 120 格) |
|---|---|---|---|---|
| Azure | HTML | 1000 段 / 50000 字 | 1 | 1 |
| Google | HTML | 128 段 / 5000 字 | 1 | 1 |
| DeepL | HTML | 50 段 / 30000 字 | 1 | 3 |
| 有道 | 占位符 | X5 定(批量接口,或用换行连成一个 `q`,≤ 5000 字) | 1 | 1 |

上表的段数、字数是估计,开发时按样例实算后写进 A-12 和 W-04。

- 按顺序把段装进当前批,放不下就开下一批。一个段编码后超过单批字数时单独一批(5000 字以内不会超过各家的单批上限)。
- 一次翻译的请求数 = 批数 + 第二级的批数(只在有段失败时才有,通常 0 或 1)。超过 10 批 → `Error::TooManySegments`,不发请求。
- 同一引擎一批接一批地发(等上一批回来再发下一批),不并发;各家的频率限制照常,429 算"额度用完"(同第 12 阶段)。
- 发给引擎的字数:代码块不发,标记多出一些。标记可能计入额度,开发时用 README 实算多了多少,写进验收报告。

#### 3.4 解码和校验

HTML:只认 `b i s a span code br` 这几种标签(不分大小写),属性 `id` 的值可以用双引号、单引号或不带引号,`=` 两边可以有空格。实体 `&amp; &lt; &gt; &quot; &#39; &#x27; &nbsp;` 和数字实体都解开。

占位符:`[{｛]\s*[{｛]\s*(/?)\s*(\d+)\s*[}｝]\s*[}｝]`。

两种都按编号建成树,再校验。**一段判为失败**的情况:

| 情况 | 例 |
|---|---|
| 编号丢了 | `Use bold words`(`<b id="1">` 没了) |
| 编号重复 | 同一个 `id="2"` 出现两次 |
| 开关不配对、交叉 | `<b id="1">a <i id="2">b</b> c</i>` |
| 不认识的标签或编号 | `<p>`、`id="9"`(本段没有 9) |
| 链接或图片里的文字为空 | `<a id="1"></a>` |
| 返回的段为空 | `""` |

**不算失败**:标签名大小写、引号、标签被挪到句子别的位置、链接和强调换了先后、强调里的文字为空(那就去掉这处强调)、行内代码 `<code>` 里的内容被改了(不看它)。

译成中文时,去掉标签和占位符两边紧挨着汉字或中文标点的 ASCII 空格(引擎常在标签两边加空格)。

#### 3.5 退路

1. **第一级**:整段带标记翻译,按 3.4 解码校验。
2. **第二级**:校验不过的段,按行内元素拆开:每个 `Pair` 里面的文字、`Atom` 之间的文字各成一小段(只取有字母的),去掉首尾空白,作为纯文字发出(一个或几个批);回来后按原来的结构拼回,小段原来首尾的空白照原样补回(译成中文时与汉字相邻的空格去掉)。结构一定对,代价是句子被格式切开的地方语气可能不连贯。
3. **第三级**:第二级返回的条数与发出的不同、或某条为空 → 那几小段保留原文。

第二级的请求出错(网络、密钥……)→ 整次出错,同第 12 阶段的提示。

#### 3.6 组装和转义

- 每段按解码后的树写回 Markdown:`Text` 转义后写入;`Pair` 写原来的开、关两截(所以链接地址、标题逐字节不变);`Atom` 写原来的源码;`Break` 写原来的源码 + `\n` + 这一行的前缀。
- 从后往前把各段的 `range` 换成写好的文字;段外的一切原样。
- 转义(只对译文):`\ * _ ` [ ] < >` 前加 `\`;段首的 `#`、`>`、`- `、`+ `、`数字. ` 转义;表格单元格里的 `|` 写成 `\|`,换行改为空格;`&` 后面像实体时写成 `&amp;`。
- `Pair` 里的文字首尾有空白时移到标记外面(`** bold**` 不是加粗)。
- 强调对不上:写好一段后重新解析这一段,数一下 `Pair` 的个数。少了时,在少了的那处标记外侧加一个空格再试(`中文**“引号”**中文` → `中文 **“引号”** 中文`);还不行就去掉这处强调,只留文字。只影响强调,不影响链接、代码。
- **最后检查**(`check_protected`):组装好的全文重新解析,代码块(内容和信息串)、行内代码、链接和图片地址、自动链接、HTML 的列表,与原文的逐项相同。不同时整次算 `Error::Parse`("<引擎> 返回的内容无法识别"),并在日志里记下哪一项。按上面的做法这一步不会失败,它是保险。

#### 3.7 语言识别

`prose(text)`:把各段要翻译的文字(`Text` 和 `Pair` 里的文字)按段用换行连起来,其余都不要。Markdown 原文的 `detect`、方向提示、调试状态的 `translate.detect` 都用 `score(prose)`;纯文字不变。`prose` 要解析全文,与着色一起在后台算(D5),提交时再同步算一次。

### 4. 输入框

#### 4.1 控件(D3)

`EditorState::new(window, cx)` 加上:`.line_number(false)`、`.folding(false)`、`.indent_guides(false)`、`.auto_close(false)`、`.smart_indent(false)`、`.searchable(false)`、`.soft_wrap(true)`、占位文字同现在。画的时候用 `Editor::new(&state).font_family(look.font).text_size(px(14.)).line_height(…)`(组件库的 `Editor` 先设等宽字体,后设的会覆盖它,`gpui-component-0.9.1/src/input/editor.rs:155`),行高、内边距与现在的 `Textarea` 量出来的一致。

**自动变高**:编辑器状态没有 `auto_grow`(那是多行输入框独有的,`gpui-base-0.9.1/src/input/base/state.rs:12876`)。每次画时读 `state.display_map().wrap_row_count()`(`src/input/editor/display_map/display_map.rs:389`),高度 = clamp(行数, 4, 10) × 行高 + 上下内边距。换行后的行数要排版之后才知道,会晚一帧,看不出来。

其余照旧:`Ctrl+Enter` 在外层 `capture_action` 截下 `Enter { secondary: true }`;选中、`range_to_bounds`、`select_all`、`InputEvent::Change` 都是同一个引擎的通用方法(`InputBaseState<M>`)。`Tab` 键:编辑器默认插入缩进;若与现在的 `Textarea` 不同,在外层截下,做成与现在一样(X1)。

#### 4.2 着色

- 每次 `Change` 后等 100 毫秒,在后台线程算 `is_markdown`、`highlight_spans`、`prose` 的分数;结果回来时若文字没再变,就 `collection.set(装饰)`;是纯文字时清空。
- 区间的种类(`Span`)和画法:

| 种类 | 范围 | 画法 |
|---|---|---|
| `HeadingMark` | `#`、Setext 的 `===` | `md.marker` |
| `Heading` | 标题的文字 | `md.heading`,半粗 |
| `ListMark` | `-`、`*`、`+`、`1.`、任务的 `[ ]` | `md.marker` |
| `QuoteMark` | `>` | `md.marker` |
| `Quote` | 引用里的文字 | `md.quote`,斜体 |
| `EmphMark` | `*`、`_`、`**`、`__`、`~~` | `md.marker` |
| `Strong` / `Emph` / `Delete` | 强调的文字 | 粗体 / 斜体 / 删除线,颜色不变 |
| `Code` | 行内代码(含反引号)、代码块(含围栏) | `md.code`,底色 `md.code_bg` |
| `LinkText` | 链接文字、图片说明 | `md.link` |
| `LinkDest` | `](…)`、`<…>`、裸网址、定义行的地址 | `md.marker`,下划线 |
| `TableMark` | `\|`、对齐行 | `md.marker` |
| `Rule` | 分隔线 | `md.marker` |
| `Html` | HTML 标签 | `md.marker` |

- 区间按字节,两端落在字符边界上;重叠时外层在前(组件库按集合内顺序合并)。字重、斜体、删除线在编辑器装饰里是否都能画出来,由 X2 核实;不行的只保留颜色。

#### 4.3 颜色(`theme_ui.rs`,`Look.md`)

全部由现有的配色算出,不新增配色变量:`heading = accent`;`marker = shell_muted`;`link = accent_paper()`(同组件库主题里的 `link`);`quote = shell_muted`;`code` 取 `shell_text` 与 `accent` 的混合,`code_bg = hover`;源码视图在译文区上,用对应的 `paper` 色(`paper_text`、`paper_muted`)。每个颜色用 `readable_on` 保证在底色上看得清(同 `shell_muted` 的做法)。

### 5. 译文区

- **纯文字**:同第 12 阶段(只读 `Textarea`)。
- **预览**:`TextView::new(&md_state)`,`md_state = TextViewState::markdown(…)`;结果变了时 `set_text(display_source(结果))`。设:`.selectable(true)`、`.scrollable(true)`(外层是 `flex_1`、`min_h_0` 的卡片)、`.style(md_style::text_view_style(look))`(前景 `paper_text`、次要 `paper_muted`、链接 `md.link`、选区同输入框、代码底色、边框 `paper_line`)、`.image_source(…)`(返回内置的透明小图,永远不联网;`display_source` 已把图片换掉,这一条是保险)、`.on_link_click(…)`(走程序的外部链接函数)、`.link_tooltip(…)`(显示网址)。字号 15,行高 1.6,同纯文字译文。
- **源码**:只读的 `EditorState`(设置同 4.1,`set_readonly(true)`),着色同输入框但用 `paper` 色;选中查词同第 12 阶段。
- **"预览 | 源码"**:两段的小切换(幽灵按钮、`small`,选中段同侧栏切换条的选中样子),放在标签栏右端、"复制译文"左边,隔 8;只在选中的引擎有 Markdown 译文时出现。
- **复制译文**:复制 Markdown 源码;Markdown 时鼠标停留提示"复制 Markdown 源码"。
- **预览里的查词**(D9):外层 `on_mouse_up` 时读 `md_state.selected_text()`(纯文字格式),交给 `lookup_word`;按钮放在松开鼠标的位置。滚动、换结果、切视图时按钮消失。

### 6. 状态与文案(结果区,在第 12 阶段要点 3 的基础上)

| 状态 | 显示 |
|---|---|
| 正在翻译,只有一批 | 同第 12 阶段:"正在翻译…" |
| 正在翻译,多批 | "正在翻译… 2 / 3"(已回来的批数 / 总批数) |
| 有译文,Markdown | 预览或源码;标签栏右端有"预览 \| 源码" |
| 有段走了第二级 | 译文最上方一行(`text_xs`、`paper.muted`):"有 N 段的格式没能和译文对上,已拆开翻译" |
| 有段保留原文 | 同上一行之后:"有 N 段没有译出,保留了原文" |
| 段落太多 | 出错:"这段 Markdown 的段落太多,请分成几次翻译",没有按钮 |
| 原文已修改 | 同第 12 阶段,放在说明行之前 |

### 7. 调试接口

#### 7.1 操作(都调用与界面相同的函数)

| 名称 | 参数 | 对应的界面操作 |
|---|---|---|
| `translate` 新增 `op: "view"` | `mode`:`rendered` / `source` | 点"预览""源码" |
| `translate` 新增 `op: "select_all"` | `box`:`input` / `result` | 在框里 `Ctrl+A`;预览视图用 `TextViewState::select_all`,之后走与松开鼠标相同的函数(A-20 的位置) |
| `translate` 的 `op: "select"` | 不变 | 预览视图里回 400"预览视图不能按位置选中,请先切到源码" |

#### 7.2 状态 `translate.markdown`

| 字段 | 内容 |
|---|---|
| `input` | 输入框的文字是不是 Markdown(后台算完后的结果) |
| `evidence` | `{strong: [...], weak: [...]}`(技术要点 2) |
| `highlights` | 输入框当前的着色:`{种类: 个数}` |
| `pending` | 着色的后台计算还没回来 |
| `input_font` | 输入框的字体名 |
| `submitted` | 上次提交是不是按 Markdown |
| `segments` | 上次提交的段数(发给引擎的) |
| `progress` | `{done, total}` 或 null |
| `last` | 选中引擎的上次结果:`{requests, batches, split, kept}` 或 null |
| `view` | `rendered` / `source`;结果不是 Markdown 时 null |
| `result_widget` | `textarea` / `textview` / `editor` |
| `result_highlights` | 源码视图的着色 `{种类: 个数}` |
| `prose_detect` | `{zh, en}`,`score(prose)` 的原值;不是 Markdown 时 null |

`translate.result` 仍是译文全文(Markdown 时是源码)。

#### 7.3 假服务器的扩展(`crates/online/tests/mock`)

- 翻译接口按数组回:每条都是 `<引擎编号>:` + 原条(如 `azure:`,同现在的单条;标签和占位符原样带回)。HTML 模式下前缀加在标签外面。
- 新的密钥前缀(有道用应用 ID):`drop-…` 删掉每条的第一个标签或占位符;`swap-…` 把每条里的两个链接对调;`space-…` 在每个标签两边加空格、标签名改大写、引号改单引号;`count-…` 每次少回一条;`junk-…` 同现在。
- `Rule` 可以按家指定回的数组(W-10 的 `["quick", "brown"]`)。

### 8. 小验证(开发开始时先做,各不超过半天)

| 编号 | 内容 | 不行时的退路 |
|---|---|---|
| X1 | `EditorState` + `Editor` 做成与现在的 `Textarea` 一样:字体、字号、行高、内边距;没有行号区和左边的空白;占位文字;4 ~ 10 行自动变高(`wrap_row_count`);中文输入法;`Enter { secondary }` 能截下;`select_all`、`selected_range`、`range_to_bounds`;右键菜单;`Tab` 键;只读模式能选中 | 差一点的(右键菜单项、`Tab`)在外层补;做不到一样时改用 D3 的备选:纯文字用 `Textarea`,粘贴、`set_text`、清空时按识别结果换控件(粘贴后撤销会撤到空,写进报告请你决定) |
| X2 | 编辑器的文字装饰:颜色、底色、粗体、斜体、删除线都能画;5000 字、约 500 个区间时打字不卡;装饰随编辑移动 | 只用颜色和底色 |
| X3 | `TextView`:用 `Look` 的颜色(不受组件库全局主题的前景色影响);在卡片里滚动;`selected_text` 在外层 `on_mouse_up` 时已更新;双击选词;`image_source`、`on_link_click`、`link_tooltip` 生效;解析在后台,`set_text` 后几帧内画出(测试等它画完的办法) | 选中读不出:预览里不出"查询",只在源码视图查(写进报告) |
| X4 | `markdown` 1.0.0 的位置是字节(含汉字的样例核对);表格单元格、列表项、硬换行、裸网址、引用式链接、图片在链接里(`[![a](b)](c)`)的位置都拿得到 | 个别拿不到的元素整段走第二级 |
| X5 | 四家的数组接口和 HTML 模式按官方文档核实(上限、参数名、返回格式);有道有没有批量接口(`/v2/api`、多个 `q`)、签名怎么算 | 有道用换行把各段连成一个 `q`(段里没有换行,硬换行是占位符),按行拆回;行数不对时整批走第二级 |

### 9. 样例文档(`crates/online/tests/samples/markdown/`)

都是本阶段新写的,不从别处复制;用于 A-04、A-05、A-09、A-19 和第 2 层。

| 文件 | 内容 |
|---|---|
| `readme_en.md` | 约 3000 字的项目 README:一级标题里有行内代码;一行徽章(链接里套图片 `[![build](https://img.example/b.svg)](https://ci.example/x)`);段落里有加粗、斜体、行内代码、链接、`<https://…>` 自动链接、裸网址 `https://example.com/path?a=1&b=2`、删除线;"Use **bold** words"、"a *very* important `flag`" 这类句中强调;二级标题下三层嵌套的无序列表(项里有链接和强调);有序的安装步骤,步骤里缩进的 `bash` 围栏代码(带 `# comment` 行);`rust` 围栏代码,里面有 `// comment` 和字符串 `"hello **world**"`(像 Markdown 的文字不能被动);带对齐的表格(`:---`、`:---:`、`---:`),单元格里有行内代码、链接、`\|`;两段的引用,里面有列表;任务列表;用两个空格的硬换行;分隔线;引用式链接和定义;脚注;`<details><summary>…</summary>…</details>` HTML 块;带标题的图片 `![Screenshot of the main window](docs/shot.png "Main window")`;Setext 二级标题 |
| `readme_zh.md` | 约 2000 字的中文 README,夹英文术语(`Rust`、`WebView2`),一大段英文代码(约 1500 字,很多 `if`、`for`、`in`),中文表格,中文的强调里带标点(`**“注意”**`) |
| `nested_lists.md` | 四层有序、无序交替的列表;紧凑和松散两种;一项里有两段、有引用、有代码块 |
| `tables.md` | 三个表格,其中一个 40 行 × 3 列(约 120 格,W-07 分批用);单元格里有强调、代码、链接、`\|`、空格、只有数字的格 |
| `edge.md` | 开头的 YAML;缩进代码块;行内 HTML `<kbd>Ctrl</kbd>`;`$5 and $10`;转义 `\*not emphasis\*`;实体 `&copy;`;`***both***`;`**see [x](u)**`;地址带尖括号和标题 `[a](<my file.md> "t")`;反斜杠硬换行 |
| `plain_steps.txt`、`plain_email.txt`、`plain_paragraphs.txt` | 不是 Markdown 的对照:编号步骤、带 `>` 的邮件回复和 `*` 项目、普通段落(W-01、M-04) |

CRLF 换行的情况在测试代码里把 `readme_en.md` 的换行换成 `\r\n` 再跑 A-04、A-05(仓库里的文件不存 CRLF,避免 Git 的换行转换)。

### 10. 需要改动的文件

| 文件 | 改动 |
|---|---|
| `crates/online/Cargo.toml` | 加 `markdown = "1.0.0"` |
| `crates/online/src/markdown.rs`(新) | 技术要点 1 的全部纯函数和单元测试(A-01 ~ A-13、A-18、A-19) |
| `crates/online/src/translate.rs` | `Markup`、`Limits`、`translate_many`、`parse_*_many`;`translate` 不动 |
| `crates/online/src/lib.rs` | `translate_markdown`、`MdEvent`、`MdTranslated`、`Error::TooManySegments` |
| `crates/online/tests/http.rs`、`tests/mock/mod.rs` | A-15、A-16;假服务器按数组回、新密钥前缀、按家回指定数组 |
| `crates/online/tests/samples/markdown/`(新) | 技术要点 9 |
| `crates/app/src/translate_session.rs` | 技术要点 1;A-17 |
| `crates/app/src/translate_page.rs` | 输入框换控件、着色、标签、三种译文控件、切换、预览查词、调试状态 |
| `crates/app/src/md_style.rs`(新) | 着色和预览的样式;G-05 的扫描范围加上它 |
| `crates/app/src/theme_ui.rs` | `Look.md` |
| `crates/app/src/store.rs` | `translate_markdown` |
| `crates/app/src/notices.rs` | `TooManySegments` 的文字 |
| `crates/app/src/debug/server.rs`、`debug/state.rs` | 技术要点 7;A-21 |
| `crates/app/tests/stage13_ui.rs`(新) | W 组 |
| `crates/app/tests/stage12_ui.rs` | 不改预期(输入框换控件后应全部照常通过);若 X1 有出入,逐条列出 |

---

## 本阶段不做(列出以免误会)

- 取词框里的 Markdown(取词会把换行并成空格,本来就认不出);MCP 的翻译。
- 代码块里的注释和字符串的翻译。
- 加载、显示图片;数学公式的排版;Mermaid 等图表。
- 手动指定"按 Markdown / 按纯文字"的开关(待用户决定第 2 条)。
- HTML 原文的翻译(HTML 块和行内 HTML 原样保留,不翻里面的文字)。
- 超过 5000 字时自动分段;翻译整个文件。
- 输入框的 Markdown 编辑辅助(自动补全、快捷键加粗、预览原文)。

---

## 需要同步修改的文档

本次已改(标为设计中 / 待确认):架构文档第 11 节加第 13 步、7.1 加"翻译页的 Markdown"一节;设计文档 4.2 加 4.2.5;功能文档 2.2 的"翻译页"加一条。开发完成后按实际结果改这三处,并在架构文档 7.5.3 补上技术要点 7 的调试接口。

---

## 待用户决定

> **2026-12-08 已定**:第 1 ~ 4 条你都选了建议 (a)。第 5、6 条按建议执行(有道先用占位符,M-09 实测后再看;阶段编号 13)。

1. **识别的门槛**(D1)。(a)按技术要点 2:一个链接、一个代码围栏、一个表格就算;单独一处加粗、单独的行内代码、只有列表、只有引用都不算。(b)更宽:单独的行内代码或加粗也算。建议 **(a)**:前提 3 要求普通句子照旧,(b)会让"Run `git status` first."这种很常见的一句话也变成 Markdown。代价:这种句子里的命令名可能被引擎改动(与现在相同)。
2. **要不要手动开关**(D6)。(a)不加,只显示"Markdown"标签。(b)在标签旁加"按纯文字翻译"的开关。建议 **(a)**:先看自动识别的错误多不多;错得多再加,规则不变,只是多一个覆盖。
3. **预览里的图片**(D8)。(a)不加载,显示为"图片:说明"的链接文字。(b)加载网络图片。建议 **(a)**:翻译页不悄悄联网;翻译关心的是文字;(b)还要处理加载慢、失败、很大的图片。
4. **格式对不上的段**(D13)。(a)拆开翻译,还不行保留原文,译文上方说明段数。(b)整次算出错,请你换引擎。建议 **(a)**:一篇文档里个别段对不上时,其余几十段的译文仍然有用。
5. **有道的行内格式**(D11、M-09)。有道没有标签功能,占位符能不能保住要用你的密钥实测。建议先按占位符做;若 M-09 里经常对不上,改为有道一律走第二级(拆开翻译:格式一定保住,句子在格式处被切开)。
6. **阶段编号**。本文按第 13 阶段写(架构文档第 11 节已加第 13 步)。


---

## 二、验收报告(2026-12-08)

### 2.1 第 1 层

`cargo build`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过:441 个通过、0 个失败、50 个忽略(忽略的是要在沙盒里跑的第 2 层)。每轮编译之后运行了 `tools\prune-target.ps1`(用过 `--release` 的那轮带 `-Release`)。

| 编号 | 测试 |
|---|---|
| A-01、A-02 | `online::markdown::tests::detect_cases`(技术要点 2.5 的表逐条,含依据) |
| A-03 | `detect_speed` |
| A-04 | `plan_segments`、`offsets_are_bytes` |
| A-05 | `structure_kept`(四个假引擎 × HTML 和占位符 × 全部样例,另加 CRLF);`first_level_succeeds` |
| A-06 ~ A-08 | `encode_examples`、`decode_html_tolerance`、`decode_placeholder` |
| A-09 | `mangle_never_breaks_protected`(固定种子 1000 次);`pieces_keep_latin_spaces`(见 2.4 第 1 条) |
| A-10、A-11 | `escaping`、`cjk_spaces` |
| A-12、A-15、A-16 | `online` 的 `tests/markdown_http.rs`:`requests_per_engine`、`batching`、`too_many_segments`、`errors`、`tolerant_markup`、`drop_goes_to_second_level`、`count_keeps_original`、`progress_and_order` |
| A-13 | `prose_detect` |
| A-14 | `online/tests/http.rs` 原有 11 个测试,预期没改 |
| A-17 | `translate_session::tests::a17_markdown` |
| A-18 | `display_source_has_no_images` |
| A-19 | `highlights` |
| A-20 | **没有单独的纯函数测试**:位置在 `preview_selection_changed` 里(要 gpui 上下文),由第 2 层 W-10 覆盖 |
| A-21 | `debug::server::tests::stage13_translate_actions`(参数解析);"结果不是 Markdown 时切视图""预览里按位置 select"回 400 由 W-09、W-10 覆盖 |
| G-05 | `translate_session::tests::g05_no_color_literals`(扫描 `translate_page.rs`、`md_style.rs`) |
| G-06 | 没开 `tree-sitter*`、`syntect`;`Cargo.lock` 只多了 `online` 对 `markdown` 的一行依赖,没有新包 |

### 2.2 第 2 层(沙盒,`stage13_ui`,发布构建,6 个全部通过)

| 编号 | 结果 |
|---|---|
| W-01 | 长句、`plain_steps.txt`、`plain_email.txt`:不识别、不着色;Azure 一个请求、没有 `textType`、正文 `[{"Text": 原文}]`;译文区 `textarea`,`view` 为 null |
| W-02 | README:识别为真,依据 `{strong: [fence, table, link, heading, task], weak: [list, quote, strong, code, rule]}`,着色 15 种的个数与 `highlight_spans` 相同(截图 w02-readme-input.png);换成普通英文:不识别、着色清空;文字逐字不变 |
| W-03 | 1 个请求,`textType=html`,41 条 = 段数 41;请求里没有任何代码块的内容;受保护部分逐字节相同;视图 `rendered` / `textview`(w03-preview.png,组装结果 w03-result.md) |
| W-04 | 四家 × README、tables.md:请求数 1/1/1/1、1/2/1/3,与技术要点 3.3 相同;标记参数对;受保护部分都相同 |
| W-05 | Google `drop-`:2 个请求,第二个 `format: "text"`;拆开 15 段 = 含标签的段数;说明行(w05-split-note.png) |
| W-06 | DeepL `count-`:保留原文 41 段(条数不对时整批判失败,第二级也少一条,所以全部保留);受保护部分相同;说明行(w06-kept-note.png) |
| W-07 | DeepL 翻 tables.md:3 个请求一个接一个(间隔 1.003 秒、1.008 秒,每批晚 1 秒回);进度依次 0/3、1/3、2/3(w07-progress.png);其间切到查词页再切回,结果照常到达 |
| W-08 | 第二批 503 → `failed`,"连不上 DeepL:服务器返回 503" + "重试",没有译文;重试三批重发,成功 |
| W-09 | 源码视图 `editor`,着色不为空(w09-source.png);两种视图下复制的都是 Markdown 源码;换引擎、换原文后视图仍是"源码";不认识的 `mode` 出错 |
| W-10 | 源码视图选中 `google` → 按钮、取词框;预览:Azure 回 `["quick","brown"]`,全选 → `quick brown`,取词框查它(w10-preview-lookup.png);预览里按位置 `select` → "预览视图不能按位置选中";纯文字译文切视图出错 |
| W-11 | readme_zh.md:提示"中文 → 英文",请求 `to=en`;正文打分 中 2102 / 英 10,整段打分 中 2066 / 英 4108 |
| W-12 | 再提交不发请求;点 Google 再点回 Azure 不重发;改一个字 `stale = text`;这时点 DeepL 翻的是修改前的原文 |
| W-13 | 输入框高度:空 90.0、1 行 90.0、10 行 198.0、20 行 198.0(第 12 阶段空的是 89.33,差 0.67);字体 Inter 与界面字体相同;`Enter` 换行、`Ctrl+Enter` 提交不插入换行;进入翻译页时焦点在输入框、全选 |
| W-14 | 7 套主题各四张(输入框着色、预览、源码、有说明行的结果),09 的 800 × 520 和 1600 宽预览各一张 |
| G-02 | 每个检查程序的在线请求记录里都没有发往 127.0.0.1 以外的 |
| G-03 | 沙盒里 `%APPDATA%`、`%LOCALAPPDATA%` 下的 `QingYuDict` 前后一致 |
| G-04 | 回归(沙盒,发布构建):`stage12_ui` 8 个、`stage7_ui` 3 个、`stage10_ui` 1 个、`tabstrip_ui` 2 个全部通过,没有改它们的预期。**这次回归是在 2.4 的两处修正之前跑的**;两处只改了预览的右边距和第二级拼回时的空格,与这些检查无关,修正后只重跑了 `stage13_ui` |

### 2.3 性能(T 组,沙盒、发布构建)

| 编号 | 实测 | 估计阈值 |
|---|---|---|
| T-01 4972 字时打一个字到下一帧画完(20 次中位数) | Markdown 49.2 毫秒,同样字数的纯文字 51.9 毫秒(没有多) | 多不超过 5 毫秒 |
| T-02 识别 + 着色区间 + 正文(4972 字,20 次中位数) | 6.6 毫秒(在测试程序里调同样的函数,不是在程序的后台线程里计时) | ≤ 15 毫秒 |
| T-03 提交到结果出来、再画一帧(5 次中位数) | Markdown 68.7 毫秒,纯文字 58.4 毫秒,多 10.3 毫秒(含假服务器的往返,不是严格的"最后一批到达 → 预览画完") | 多不超过 50 毫秒 |
| T-04 四个引擎的 Markdown 译文、预览和源码都打开过 | 比空翻译页多 3.1 MB | ≤ 8 MB |
| T-05 `qingyu.exe` 比第 12 阶段大多少 | **没有量**:现在是 42 789 888 字节,但第 12 阶段没有记下大小(见 2.5) | ≤ 300 KB |

沙盒是软件渲染,画一帧本身就要 40 ~ 50 毫秒,所以 T-01 只看与纯文字的差。

### 2.4 开发中查出、已修好的

1. **第二级拼回时空格丢了**(W-05 的截图看出):译成中文时,第二级把每一小段首尾的空格都去掉,译文里挨着英文的地方连成了"folder ofMarkdown files"。改为只在译文那一端是汉字时去掉;加了测试 `pieces_keep_latin_spaces`。
2. **预览的文字被滚动条盖住**(W-03、W-14 的截图看出):组件库的 `TextView` 把滚动条画在文字上面、贴着右边,长行最右边几个字被盖住。预览右边留出 20 像素。

### 2.5 与验收标准、设计不同的地方

1. 输入框的高度比第 12 阶段多 0.67(90.0 对 89.33),在 W-13 的 ±1 以内。
2. 输入框获得焦点时的边框颜色由本程序设(组件库的编辑器关掉了焦点边框);右键菜单由本程序给出剪切、复制、粘贴、全选四项(组件库给编辑器的"转到定义"等不要),文字跟组件库的语言走。`Tab` 键与多行输入框是同一段代码(插入缩进),没有另做处理。
3. 源码视图的代码底色取的是译文区文字色的 6% 透明度,不是技术要点 4.3 写的 `hover`(`hover` 是界面区的颜色,放在词条区底色上不合适)。
4. W-06 里 `count-` 让整批都保留了原文(41 段),不只是"有几段":条数不对时整批都对不上号,这是设计如此(D13)。

### 2.6 没有验证的

- **T-05 程序大小**:第 12 阶段没有记下发布构建的大小。要量的话得在另一个目录编一份第 12 阶段的发布构建(十几分钟,且清理脚本会把它当旧产物删掉),你决定要不要补。
- **G-02 图片不联网的连接对比**(`Get-NetTCPConnection`):没做。代码上:`display_source` 先把图片换成链接文字(A-18 有测试),`TextView` 又设了只返回内置透明图的 `image_source`;W-03 的请求记录里也没有发往图片主机的。
- **G-03** 没比对凭据管理器(同第 12 阶段)。
- **A-20** 没有纯函数测试(2.1)。
- **T-02** 是在测试程序里量函数本身,不是程序后台线程的实际耗时;**T-03** 含请求往返。
- 真实引擎对标签和占位符的处理、真实译文的格式、中文输入法、鼠标在预览里拖选和双击、键盘选中、主题颜色是否舒服、链接点击和停留提示:都在人工测试里。
- 7 套主题的截图里,粉色主题(17)的标题颜色看起来接近正文色(强调色经 `readable_on` 调过);请在 M-08 里看。

### 2.7 本轮命令的结果

- `cargo build`、`cargo build --release`、`cargo clippy --all-targets -- -D warnings`:通过,没有警告。
- `cargo test`:441 个通过、0 个失败、50 个忽略。
- 沙盒 `run-ui-tests.ps1 -Release -Tests stage13_ui,stage12_ui,stage7_ui,stage10_ui,tabstrip_ui`:全部通过(6、8、3、1、2 个)。修正 2.4 两处后 `-Release -Tests stage13_ui`:6 个通过。
- `tools\prune-target.ps1 -Release`:释放 8.19 GB;最后一次 `prune-target.ps1`:释放 1.58 GB,构建目录 14.53 GB。
- 证据:`docs/验收/证据/第13阶段/`(6 份报告、状态快照、39 张截图、W-03 的组装结果)。

## 三、人工测试步骤

用本机编好的发布构建:先关掉正在运行的轻语词典(托盘图标右键 → 退出),再运行

```powershell
& "E:\workspace\www\QingYuDict\build\release\qingyu.exe"
```

用你正常的数据目录(不设 `QINGYU_DATA_DIR`);M-02、M-03、M-09 需要真实密钥(有几家就测几家)。`<样例目录>` 指 `E:\workspace\www\QingYuDict\.claude\worktrees\main-ui-lookup-translation-split-aed88a\crates\online\tests\samples\markdown`。每一步的结果填在"结果"一行;不通过时在备注里写看到了什么,能截图更好。

### M-01 粘贴 README、着色和输入
前置条件:程序已启动,在翻译页
步骤:
1. 在浏览器里打开任意一个 GitHub 项目的 README,点"Raw",`Ctrl+A`、`Ctrl+C`,粘贴到翻译页的输入框
2. 看输入框和语言行的右端;鼠标停在"Markdown"标签上
3. 在输入框里用中文输入法打几个字、按 `Enter` 换行、再按 `Ctrl+Enter`
4. 在输入框里右键
5. 在输入框里双击选中一个英文词,点"查询"
预期:
- 粘贴后不到半秒,标题、列表符号、代码、链接等有了颜色(标题是强调色,代码有浅底色),文字本身一个字没变;字体、字号、边框与以前的输入框一样,没有行号
- 语言行右端有"Markdown"小标签,停留提示"按 Markdown 翻译:代码和网址保持原样,译文保留格式"
- 中文输入法的候选框跟着光标,`Enter` 换行,`Ctrl+Enter` 翻译、不插入换行
- 右键菜单只有剪切、复制、粘贴、全选
- "查询"弹出取词框
结果:[ ] 通过  [ ] 不通过  备注:

### M-02 用真实密钥翻译英文 Markdown
前置条件:同 M-01;已填至少一个翻译引擎的密钥
步骤:
1. 用记事本打开 `<样例目录>\readme_en.md`,全选复制,粘贴到输入框,按 `Ctrl+Enter`
2. 看译文区;依次点每个引擎的标签
3. 每个引擎的译文都看一遍:标题、多层列表、表格、代码块、引用、链接
4. 找"Use **bold** words"这类句子,看粗体落在译文的哪个词上
预期:
- 译文区是排好版的样子(标题大、列表有缩进、表格有格子、代码块等宽有底色)
- 代码块里的注释和字符串没有被翻译,网址没变
- 粗体、链接落在意思对应的词上(偶尔不准可以接受,写进备注)
- 若出现"有 N 段的格式没能和译文对上,已拆开翻译"或"有 N 段没有译出,保留了原文",把引擎和 N 写进备注
结果:[ ] 通过  [ ] 不通过  备注:

### M-03 中文 Markdown 译成英文
前置条件:同 M-02
步骤:
1. 用 `<样例目录>\readme_zh.md` 重复 M-02 的第 1 ~ 3 步
预期:
- 语言行的方向提示是"中文 → 英文"(这份文档里有一大段英文代码,不应把它判成英文)
- 译文是英文,格式同 M-02
结果:[ ] 通过  [ ] 不通过  备注:

### M-04 普通文字不受影响
前置条件:同 M-02
步骤:
1. 粘贴几段普通英文(比如一封邮件的正文),按 `Ctrl+Enter`
2. 粘贴 `<样例目录>\plain_steps.txt` 的内容(带"1. 2. 3."步骤),翻译
3. 粘贴一段带 `>` 引用的邮件回复,翻译
预期:
- 三次都没有着色、没有"Markdown"标签
- 译文区与以前一样是普通的文字框,标签栏右端没有"预览 | 源码"
结果:[ ] 通过  [ ] 不通过  备注:

### M-05 源码视图和复制
前置条件:M-02 翻译完 readme_en.md
步骤:
1. 点标签栏右端的"源码"
2. 鼠标停在"复制译文"上,再点它;打开 VS Code 新建一个 `.md` 文件,粘贴,按 `Ctrl+Shift+V` 打开预览
3. 点"预览"切回;换一个引擎的标签,再粘贴一段新的 Markdown 翻译
预期:
- 源码视图是带颜色的 Markdown 原文,可以选中,不能修改
- 停留提示"复制 Markdown 源码";VS Code 的预览与翻译页的预览样子一致
- 第 3 步后视图仍是你最后选的那个
结果:[ ] 通过  [ ] 不通过  备注:

### M-06 预览里的链接和图片
前置条件:M-02 翻译完 readme_en.md,在预览视图
步骤:
1. 鼠标停在一个链接上;点它
2. 找原文里有图片的位置
预期:
- 停留时显示网址;点击用默认浏览器打开
- 图片显示为"图片:说明"的链接文字,不显示图片,也不去下载
结果:[ ] 通过  [ ] 不通过  备注:

### M-07 预览里查词
前置条件:同 M-06
步骤:
1. 在预览里用鼠标拖选一个英文词,点"查询"
2. 双击选中另一个英文词,点"查询"
3. 用键盘 `Shift+→` 选中几个字母
4. 切到"源码",用鼠标和 `Shift+→` 各选一个英文词
预期:
- 第 1、2 步松开鼠标后在鼠标旁出现"查询",点了弹出取词框
- 第 3 步不出"查询"(预计如此,见 D9)
- 第 4 步与输入框一样,两种选法都出"查询"
结果:[ ] 通过  [ ] 不通过  备注:

### M-08 七套主题下的颜色
前置条件:输入框里有 readme_en.md,已翻译
步骤:
1. 设置 · 外观依次换成 01、05、09、13、17、04、10,每套回翻译页看输入框、预览、源码
预期:
- 着色看得清又不刺眼;深色主题(13、17 等)下代码、链接的颜色看得清;预览的文字、表格线、代码底色与词条区协调
结果:[ ] 通过  [ ] 不通过  备注:

### M-09 有道专项
前置条件:已填有道的密钥
步骤:
1. 粘贴 `<样例目录>\edge.md`,选有道的标签翻译
2. 对照原文看行内代码、链接在译文里的位置
预期:
- 行内代码、链接都还在,位置大致对应(有道没有标签功能,用的是占位符;若有道把占位符翻掉,会出现"已拆开翻译"的说明行,写进备注)
结果:[ ] 通过  [ ] 不通过  备注:
