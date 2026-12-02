# 第 8 阶段:主题样式与 MCP 验收

范围:架构文档第 11 节第 8 步——主题与样式分层,然后是 MCP。这是最后一个阶段。对应功能文档 2.5 的"每个在线词典的结果显示样式可以单独调整"、2.7(开发者模式与 MCP);设计文档 1 的"字体打包""风格与配色的组合""深色主题下的白底词典"、2 的原则 4、第 3 节(主题模型,含 3.4 的样式变体和 3.5 对架构的要求)、第 6 节的"外观""开发者"两页、第 7 节(词条区与词典样式);架构文档 6.1 的 `/theme.css` 与 `/style/…`、6.4(主题与样式分层)、第 8 节与 8.1(MCP 服务)、7.5.1 的"调试接口与 MCP 是两个服务"。另外包含前面阶段留到本阶段的:第 5 阶段 G-10(白底词典的"纸"效果)、G-11(在线词典单独的样式、开发者页的 MCP 开关和令牌);第 6 阶段 G-23(同 G-10);第 7 阶段 G-25(在线词典的用户覆盖样式、MCP 调整在线词典样式、"纸"效果)。

现状:代码在第 8 步的第一遍开发里已经做过(架构文档 6.4"实现情况"、8.1"实现情况",写着"已验证",但 8.1 的端到端是手工发 HTTP 请求做的,没有进检查程序,也"还没有接过真实的 MCP 客户端"),没有正式验收。已有的测试:`render::theme` 3 个(预设、深色判断、样式变量)、`render::theme_file` 4 个(20 套预设写成文件再读回、自由组合、非法值、枚举的拼写)、`render::user_css` 2 个、`app::styling` 的 `deep_merge` 1 个、`render/tests/render.rs` 的 `r10_theme_css`(20 套预设的 `/theme.css` 快照);`mcp::protocol` 6 个、`mcp::http` 2 个、`mcp/tests/http.rs` 3 个(真实 HTTP 请求,宿主是回显的假实现)。第 2 层只有第 4 阶段 W-14(换预设后 `/theme.css` 的变量变了)、第 5 阶段 W-15(换 20 套预设)和 W-17(反色);没有任何检查启动过程序里的 MCP 服务,调试接口里没有开发者模式、MCP 开关的操作,状态里没有样式标识和覆盖样式,测试实例的 MCP 端口是写死的 47821(会和你自己正在运行的轻语冲突)。

本阶段分两部分:

1. **正式验收已有的部分**:主题的文件形式和校验、自定义主题的保存与读回、词典的用户覆盖样式(本地和在线)及其校验、修改即时生效(主窗口和所有取词框)、MCP 服务(协议、8 个工具、令牌、来源检查、正文上限、开关)、设置 · 开发者页。
2. **补上差距**:白底词典的"纸"效果、覆盖样式引用词典资源的地址、样式校验的漏洞、设计 3.4 里还没画的样式变体、字体打包、恢复样式的入口、预览的等待和出错、MCP 协议的细节和 Host 检查、可测试性,以及下面差距清单里归属第 8 阶段的各项。

状态:验收标准已由用户确认(2026-11-19),"待用户决定"全部按建议执行(含第 5 条同意下载 Inter、Nunito 的发布文件)。开发完成,第 1 层和第 2 层的三个功能用例全部通过;第 6 阶段取词框用例的回归受桌面活动干扰,需要重跑(2.4);性能阈值已确认采用建议值(2.5);等待用户按第三部分做人工实测。

用户已做人工实测(2026-11-19):M-02、M-03 通过,M-01、M-04 没测(步骤看不懂),M-05 ~ M-09 留到最后测;见 docs/手动测试/2026年11月19日v1-问题清单.md。

第 2 层检查用 3 本真实词典 L、O、C(朗文 5++、牛津 9 反查、21 世纪,与第 5 ~ 7 阶段相同),加上 Bing 词典,下文称 B。**B 一律由第 7 阶段的假服务器回答**(`crates/online/tests/mock`,`options.online` 把地址换成本机、`block_external` 打开),第 1、2 层的检查都不联网。"MCP 客户端"指检查程序自己:用 HTTP 向测试实例的 MCP 地址发 JSON-RPC 请求,令牌从调试接口的状态里取(架构 7.5.3:调试接口的使用者本来就是可信的)。真实词典目录只读。

---

## 差距清单

逐条对照功能文档 2.5、2.7,设计文档第 1 ~ 3、6、7、9 节,架构文档 6.1、6.4、第 8 节、8.1、7.5.1,第 5 ~ 7 阶段验收文档留到本阶段的各项,以及代码本身。两份人工测试记录里与主题、样式、MCP 有关的只有"牛津反查'你好'失去样式",已在第 4 阶段修好(原因是词典目录里的样式文件没读到),不列在这里。"归属"指在哪个阶段开发和验收。

| 编号 | 来源与要求 | 现状 | 归属 |
|---|---|---|---|
| G-01 | 设计 7、第 5 阶段 G-10、第 6 阶段 G-23:深色主题下白底词典四周留 12 像素、加控件圆角,像一张放在深色桌面上的纸 | 没有做。现在深色主题里本地词典的框架贴着边是一整块白(外壳页面是 `color-scheme: dark`,词条页不是,WebView2 按规范给框架画不透明的白底;小验证 X1 确认) | **第 8 阶段**(D1;见"待用户决定"第 1 条) |
| G-02 | 功能 2.5、2.7,第 5 阶段 G-11,第 7 阶段 G-25:每个在线词典的样式可以单独调整;MCP 调整在线词典的样式 | 已做:B 的标识是 `online-bing`,在线词条页和出错页都接了 `/style/1000.css`。没有第 2 层验证 | **第 8 阶段**正式验收(W-13) |
| G-03 | 功能 2.7、架构 6.4:主题是一份运行时可加载、替换的数据;修改即时生效,不需要重启 | 已做(`theme_file.rs`、`styling.rs`),单元测试见"现状"。自定义主题的保存、重启后读回、坏文件的退路都没有第 2 层验证 | **第 8 阶段**正式验收(W-07 ~ W-11) |
| G-04 | `user_css.rs` 的说明:"`url()` 只能指向本词典的资源(相对路径)" | 做不到:覆盖样式的地址是 `/style/<编号>.css`,样式表里的相对地址按样式表自己的地址解析,`url(img/a.png)` 实际请求的是 `/style/img/a.png`(404),到不了这本词典的资源 | **第 8 阶段**(D2) |
| G-05 | 架构 6.4、8:防止通过样式把查词内容发到外部 | **有漏洞**:`image-set("//evil.example/a.png" 1x)` 能通过校验。字符串里的协议相对地址(`//` 开头)既不在 `url(` 里、也不带 `http://`,两道检查都拦不住;配合属性选择器(词条标记里有词头)就能把查的词发出去 | **第 8 阶段**(D3) |
| G-06 | 架构 6.4:读入磁盘上的样式文件时也校验 | 校验了,但不合规的文件**悄悄忽略**,界面和状态里都看不出来,用户只会觉得"样式没生效" | **第 8 阶段**(D3) |
| G-07 | 设计 3.4、3.5:例句块按风格有四种画法(左侧竖线、细竖线、浅灰底 + 竖线、强调色浅底圆角块) | 主题数据里有 `example` 枚举,但没有用:`online.css` 只有一种画法(2 像素竖线 + 浅底),20 套主题都一样 | **第 8 阶段**(D4) |
| G-08 | 设计 3.4:标题栏装饰——德式功能主义在产品名前一个信号圆点,可爱风是一朵强调色的小花(✿) | 主题数据里有 `decoration` 枚举,标题栏没有画 | **第 8 阶段**(D4) |
| G-09 | 设计 3.4、9.3:可爱风的分隔线是虚线;gpui 画不了时改用同色细实线 | 网页里已做(`--line-style`);gpui 的部分(设置页的分隔线、内嵌卡片的描边)都是实线,没有核实组件库能不能画虚线 | **第 8 阶段**(小验证 X2;D4) |
| G-10 | 设计 1、3.4:Inter 和 Nunito 随程序打包 | 没有做:`theme_ui.rs` 写着"打包之前退回 Segoe UI";网页里 `--font-ui: "Inter", …` 在没装 Inter 的机器上也退回 Segoe UI。Linear 风(默认主题)和可爱风的字体都不是设计的样子 | 见"待用户决定"第 5 条(D5) |
| G-11 | 设计 3.3:次要文字、线条等颜色以 `ui-drafts/screens.html` 的 `THEMES` 为准,名字以 `NAMES` 为准 | 照抄进了 `theme.rs`,没有自动比对 | **第 8 阶段**(A-06) |
| G-12 | 功能 2.7:MCP 只改用户覆盖层,**随时可以恢复** | 主题可以在外观页点预设换回;词典的覆盖样式**只能通过 MCP 恢复**,界面上看不出哪本词典被改过,也没有恢复的按钮 | 见"待用户决定"第 3 条(D7) |
| G-13 | 设计 6:外观页;架构 6.4:改过的主题存成 `themes\current.toml` | 点了预设之后,自定义主题还在磁盘上,但界面上回不去(只能再让代理改一次);手改了 `current.toml` 要重启才生效 | 见"待用户决定"第 2 条(D6) |
| G-14 | 功能 2.7、架构 6.4:主题包括颜色、字体、圆角、**间距** | 主题里与间距有关的只有词条区卡片的留白(`paper_card_inset`) | 见"待用户决定"第 6 条 |
| G-15 | 功能 2.7:预览——查询指定的词并返回界面截图 | 查词后**固定等 1.2 秒**再截图:页面慢时截到一半,快时白等;查的词记进了主窗口的历史(用户点后退会回到代理查的词);主窗口在托盘里或最小化时没有检查,截到的是空白或旧画面(调试接口的截图在这时回 409) | **第 8 阶段**(D8;见"待用户决定"第 7 条) |
| G-16 | 功能 2.7:代理据截图判断修改效果 | 给本地词典写样式要知道词条的标记和类名(如朗文的例句是哪个类),现在代理只能看截图猜;`get_dict_style` 只给覆盖层,看不到词典自带的样式 | 见"待用户决定"第 4 条(D8) |
| G-17 | MCP 规范(可流式 HTTP):`MCP-Protocol-Version` 头、版本协商;防 DNS 重绑定 | 支持的版本只到 2025-06-18;不看 `MCP-Protocol-Version` 头;只查 `Origin`、不查 `Host`;工具没有 `title`;工具参数里多出来的项不报错 | **第 8 阶段**(小验证 X4;D9) |
| G-18 | 架构 8.1、第 10 节:还需要用真实的 MCP 客户端接一次 | 没有接过 | **第 8 阶段**:人工测试 M-05 ~ M-07 |
| G-19 | 设计 6:开发者页给一条可以直接复制的接入命令 | 命令是 `claude mcp add --transport http qingyu <地址> --header …`,没有 `--scope user`:按 Claude Code 的默认范围,只在执行命令的那个目录里能用(X4 核实) | **第 8 阶段**(D10) |
| G-20 | 功能 2.7:关闭开发者模式时 MCP 服务随之停止;架构 7.5.1:运行中关掉开关时 HTTP 服务立即停 | MCP 会停;**调试接口不停**(只有单独关"调试接口"才停,关开发者模式时状态写"重启后关闭")。调试接口能在页面里执行任意脚本,比 MCP 权限大 | 见"待用户决定"第 9 条(D10) |
| G-21 | 验收规范 2.2:开发方启动 MCP 服务,以客户端身份检查 | 调试接口没有开发者模式、MCP 开关、重新生成令牌的操作;状态里没有端口、出错原因、调用记录,没有词典的样式标识和覆盖样式;测试实例的 MCP 端口写死 47821 | **第 8 阶段**(D11) |
| G-22 | 架构 6.1 的路径表 | 写的是 `/style/<词典编号>.css`、`/online/<来源编号>.css`,实际是 `/qy/online.css`;5.1 还写着"在线词典的用户覆盖样式属于第 8 步" | **第 8 阶段**:改文档(D12) |
| G-23 | 架构 8.1:MCP 端口被占用时设置页显示原因 | 已做(`mcp_error`),没有验证 | **第 8 阶段**(W-20) |
| G-24 | 功能 2.7 的目的:用 AI 代理调整样式 | Claude Code 能直接接 HTTP 的 MCP 服务;Claude Desktop 的配置文件只能接本机命令(标准输入输出)形式的服务,接不了我们的 HTTP 服务(X5 核实) | 见"待用户决定"第 8 条 |
| G-25 | 第 5 阶段:命令行指定词典时不保存设置 | 这时覆盖样式不读也不写、MCP 令牌是一次性的(`styling.rs`、`mcp_host.rs` 看 `persist`),没有验证 | **第 8 阶段**(W-24) |

---

## 一、验收标准

下文"测试实例"指以 `QINGYU_DATA_DIR=<临时目录>` 启动、开着调试接口的程序(与第 4 ~ 7 阶段相同),`settings.toml` 里写好 `developer_mode = true`、`debug_api = true`、`mcp_enabled = true`、`mcp_port = 0`(由系统分配端口,D11),L、O、C 和启用的 B;启动后立即

```
POST /debug/options {"activate_popups": false, "open_external": false, "clipboard": "memory",
                     "online": {"block_external": true, "endpoints": {"bing": <假服务器>/bing}}}
```

"MCP 客户端"按 MCP 的可流式 HTTP 发请求:`POST <state.mcp.url>`,头里带 `Authorization: Bearer <state.mcp.token>`、`Content-Type: application/json`、`Accept: application/json, text/event-stream`,每个用例先 `initialize` 再发 `notifications/initialized`。"调用 X"指 `tools/call` 工具 X,"成功"指回复的 `result.isError` 为假,"被拒"指 `isError` 为真且文字里有原因。"在主窗口里执行脚本"是 `POST /debug/eval {"target": "main"}`;"L 框架""B 框架"指 `section[data-dict="<编号>"]` 里的 `iframe`。"哨兵服务器"指检查程序在本机起的另一个 HTTP 服务,只记录有没有人来请求,用来证明没有请求被发出去。

### A. 自动化检查(第 1 层)

| 编号 | 条件 |
|---|---|
| A-01 | `cargo build`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过 |
| A-02 | 依赖真实词典的测试在词典目录不存在时显示为 ignored;第 2 层用例平时总是 ignored;第 2 层单独运行而词典目录不存在时报失败(同第 5 ~ 7 阶段 A-02) |
| A-03 | 测试前后词典目录的文件清单、大小、修改时间完全一致 |
| A-04 | 全部测试结束后:用户的 `%APPDATA%\QingYuDict`、`%LOCALAPPDATA%\QingYuDict` 的文件清单、大小、修改时间与之前一致;凭据管理器里名字以 `QingYuDict/` 开头的凭据清单与之前一致(第 7 阶段没做的 `CredEnumerateW` 只读枚举,本阶段补上;测试模式下 MCP 令牌只在内存里) |
| A-05 | 全部测试(含第 2 层)前后,系统剪贴板的序号相同(开发者页的"复制令牌""复制命令"检查程序不点) |
| A-06 | 预设与设计一致(G-11):`theme.rs` 的 20 套配色,逐个与 `docs/ui-drafts/screens.html` 里 `THEMES` 的 11 个颜色(`sb … oa`,有 `pa` 的比 `accent_paper`)和 `NAMES` 的名字相同(测试读这个文件解析);5 种风格的形状逐项等于设计 3.4 的表:界面 / 词头字体、正文 / 词头字重、词头字号 46、36、28、32、34,控件 / 窗口 / 按钮圆角,分隔线宽度与虚实,标题栏分隔线 2、0、0、1、0,内嵌卡片(无、无、6 + 1、无、8 + 2),选中项、标签、例句块、装饰的枚举 |
| A-07 | 主题的文件形式(现有 4 个保留)另加:20 套预设写成 JSON(MCP 的形式)再读回与原来相同;`merge` 里 `null` 去掉 `accent_paper` 后读回的 `accent_paper()` 等于 `accent`;嵌套一层的不认识字段(`colors.glow`、`shape.shadow`)被拒;名称 40 字通过、41 字被拒;`base` 为 21 被拒;字体 `Georgia, "Times"`(带引号)被拒 |
| A-08 | `/theme.css`(D1、D4、D5):每套预设都有 `--example-rule`、`--example-bg`、`--example-radius`,取值按 D4 表;有 Inter、Nunito 的 `@font-face`,地址都是 `/qy/fonts/…`(没有 `http`;按"待用户决定"第 5 条);深色主题(04、08、10、词条区为 `#000000` 的自定义主题)有"纸"的规则,浅色主题没有;开了反色的词典编号被排除在"纸"的规则之外(`Store` 的单元测试)。`theme_presets.css` 快照**有意更新**,报告里写明多出的是这三部分 |
| A-09 | 覆盖样式的校验(`user_css::validate`,现有 2 个保留)另加:拒绝 `image-set("//evil.example/a.png" 1x)`、`-webkit-image-set('//evil.example/a.png' 1x)`、`image-set(" //evil.example/a.png" 1x)`(前面有空格)、`content: "//evil.example"`;通过 `content: "Note: see below"`、`url(img/a.png)`、`url('data:image/png;base64,//8A')`(内嵌数据里出现 `//`)、`filter: url(#shadow)`、`/* http://example.com */ .a{}`(注释里的地址) |
| A-10 | 协议路由(D2、D5):`/style/3/user.css` 返回第 3 本词典的覆盖样式(没有时 200、空内容);`/style/3/img/a.png` 等于 `resource(3, "img/a.png")`,类型 `image/png`;`/style/3/%2E%2E/4/user.css`、`/style/3/../x` → 404;`/style/x/user.css`、`/style/3.css`(旧地址)→ 404;本地词条页和在线词条页、在线出错页都引用 `/style/<编号>/user.css`,且排在词典自带样式之后。`/qy/fonts/<名字>.ttf` 返回打包的字节、类型 `font/ttf`、可缓存,不认识的名字 404。`entry_page.html` 快照**有意更新**(只差这个地址) |
| A-11 | "纸"(D1):`page::result_page` 给本地词典的段加 `data-local`,在线词典的段不加;`render::theme::paper_css(radius, inverted)` 的输出按 D1 的规则;`Theme::css()` 本身不变(纸的规则由 `Store::theme_css` 在深色时追加) |
| A-12 | MCP 协议(`mcp` crate,现有 11 个保留)另加:支持的版本按 X4 的结论;`MCP-Protocol-Version` 头:没有时照常处理,是支持的版本时照常,不支持时 400;`Host` 头是 `127.0.0.1:<端口>`、`localhost:<端口>`、`[::1]:<端口>` 时通过,`evil.example:<端口>`、`127.0.0.1.evil.example` 时 403,没有 `Host` 头时通过(D9);每个工具有中文的 `title`;`tools/call` 的参数里有工具没声明的项 → `-32602`,文字里有这个项的名字;调试接口用同一个 `host_allowed`(它的单元测试同样覆盖) |
| A-13 | 工具清单(D8):`tools/list` 的名字依次是 `list_targets`、`get_theme`、`set_theme`、`reset_theme`、`get_dict_style`、`set_dict_style`、`reset_dict_style`、`preview`、`inspect_entry`(第 9 个按"待用户决定"第 4 条);`inspect_entry` 的输出整理函数(纯函数)对一棵 2000 个元素、深 20 层的假文档:行数不超过 500、深度不超过 10、每行文字不超过 40 字、总长不超过 48 KB,截断时 `truncated` 为真;只读,不接受脚本参数 |
| A-14 | 接入命令(D10):`connect_command(url, token)` 的输出逐字等于 X4 核实后的写法(含 `--scope user`、`--transport http`、`--header "Authorization: Bearer <令牌>"`) |
| A-15 | 调试接口新增的部分(D11,`debug/server.rs` 的单元测试):`set_developer`、`set_mcp` 缺 `on` 或类型不对 → 400;`reset_dict_style` 的 `slot` 越界 → 400、在线词典也可以;`set_theme` 同时给 `preset` 和 `custom` → 400 |
| A-16 | 设置:`mcp_port = 0` 读入后保持 0(由系统分配),`normalize` 不改它;写回时原样 |

### W. 第 2 层(启动程序,通过调试接口和 MCP 客户端检查,不操控桌面、不联网)

检查程序:`crates/app/tests/stage8_ui.rs`(新),`cargo test -p app --test stage8_ui -- --ignored --test-threads=1`。分四个用例:`stage8_mcp`(W-01 ~ W-06、W-18 ~ W-20)、`stage8_style`(W-07 ~ W-17)、`stage8_look`(W-21 ~ W-23)、`stage8_perf`(T 组);W-24、W-25 在每个用例的末尾各查一次。MCP 客户端放在 `tests/ui/mcp.rs`(新,复用 `tests/ui/http.rs`)。报告、状态快照、截图、MCP 的请求和回复(令牌换成 `***`、图片只记尺寸)写到 `target/qy-itest/stage8/`,验收时复制到 `docs/验收/证据/第8阶段/`。

| 编号 | 条件 |
|---|---|
| W-01 | 默认不开:`settings.toml` 里没有 `developer_mode` 时启动(用第 4 阶段 W-17 的方法查进程树)→ 没有任何监听端口。`developer_mode = true`、`debug_api = true`、`mcp_enabled = false` → 只有调试接口和远程调试端口在监听,`state.mcp.running` 为假、`url` 为 null;`set_mcp {on: true}` → `running` 为真,多出一个监听端口,就是 `url` 里的端口 |
| W-02 | 握手:`initialize`(`protocolVersion` 2025-06-18)→ `serverInfo.name` 为 `qingyu-dict`、`capabilities.tools` 是对象、`instructions` 非空,回复的 `Content-Type` 是 `application/json`;`notifications/initialized` → 202、没有正文;`ping` → `{}`;`tools/list` → 9 个工具(按"待用户决定"第 4 条;不做时 8 个),与 A-13 相同,每个都有 `title`、`description` 和 `inputSchema`(`type` 为 `object`、`additionalProperties` 为假);头里带 `MCP-Protocol-Version: 2025-06-18` 照常,带 `1999-01-01` → 400 |
| W-03 | 只听本机、要令牌:`url` 为 `http://127.0.0.1:<端口>/mcp`;系统查到的这个端口只有 `127.0.0.1` 一个本地地址;用本机的局域网地址连这个端口连不上;`state.mcp.token` 是 64 位十六进制。没有令牌、令牌错一位、只写令牌不写 `Bearer` → 401,头里有 `WWW-Authenticate: Bearer`,正文里没有令牌 |
| W-04 | 其他拒绝:`Origin: https://evil.example`、`Origin: http://dict.localhost`、`Origin: null` → 403;`Host: evil.example:<端口>` → 403(D9);`Origin: http://localhost:3000` → 200;GET → 405;别的路径 → 404;不是 JSON → 400 和 `-32700`;正文 1 MB + 10 字节 → 413;调用 `run_command` → `-32602`;`resources/list` → `-32601`;`set_theme` 多给一个 `script` 参数 → `-32602`。这些请求前后 `state.mcp.calls` 只因为合法的调用增加,主题和所有样式文件不变 |
| W-05 | 页面里打不到 MCP:先把强调色改成 `#FF6600`(W-07),再在主窗口和 L 框架里执行脚本,分别用 `navigator.sendBeacon` 和 `fetch(url, {method: "POST", mode: "no-cors", body: <reset_theme 的请求>})` 发给 MCP 地址(脚本里知道地址,不知道令牌;另一次把令牌写进正文)→ 等 1 秒后 `state.mcp.calls` 不变,`--accent` 仍是 `#FF6600`。说明词典自带的脚本既拿不到令牌,也过不了来源检查 |
| W-06 | 列出对象:调用 `list_targets` → `dictionaries` 依次是 L、O、C、B,`kind` 为 `local`、`local`、`local`、`online`,`id` 与状态里各词典的 `style_id` 相同(D11),B 的 `id` 为 `online-bing`;回复里找不到词典的路径(没有 `D:\`、`.mdx`、`pack_en`);`theme_fields` 含 `shape.head_size: 12 到 72`;`presets` 是 20 套的编号和名字(D8),`current_theme` 为 `09 晴空蓝` |
| W-07 | 改颜色(主题 09 起):调用 `set_theme {"changes": {"colors": {"accent": "#FF6600"}}}` → 成功,返回的主题里 `accent` 为 `#FF6600`;`get_theme` 读回相同;状态 `theme.number` 为 0、`custom` 为真、`base` 为 9;主窗口外壳页面 `--accent` 为 `#FF6600`,B 框架第一条 `.qy-pos` 的计算颜色为 `rgb(255, 102, 0)`(09 的 `accent_paper` 省略,跟着 `accent` 变);弹框 `hello` 后取词框里同样如此;`设置 · 外观` 的截图里与 `#FF6600` 每个通道相差不超过 3 的像素不少于 300 个(选中的"自定义"卡片的描边,D6;按"待用户决定"第 2 条不做时,这一条改为只查状态),改之前为 0;测试目录里 `config\themes\current.toml` 有 `accent = "#FF6600"`,`settings.toml` 里 `theme = 0`。再改 `{"colors": {"accent_paper": "#0B7F75"}}` → B 的 `.qy-pos` 变为 `rgb(11, 127, 117)`,外壳的 `--accent` 仍是 `#FF6600` |
| W-08 | 改形状和字体、自由组合:`set_theme {"changes": {"style": "japanese", "shape": {"head_font": "Georgia", "head_size": 40, "control_radius": 8, "window_radius": 0, "line_dashed": true}}}` → 主窗口 B 框架 `.qy-head` 的计算字号 40 像素、字体族以 `Georgia` 开头;取词框里 28.8 像素(±0.5);外壳 `--radius` 为 `8px`;第二个可见的词典段 `border-top-style` 为 `dashed`;取词框的 `corner` 为 `square`;再改 `window_radius` 为 4 → 已显示的框变为 `small`,10 → `round`。颜色仍是 W-07 的 |
| W-09 | 改主题被拒:下面每一项都被拒、文字里有出错的字段名,之后 `get_theme` 与之前完全相同、`current.toml` 的修改时间不变、外壳的 `--accent` 不变:`accent` 为 `red`;`shell_bg` 为 `#FFF`;`control_radius` 为 200;`ui_font` 为 `Inter; } body { display: none`;`colors.glow`;顶层的 `extra`;`name` 为空;`changes` 是字符串;缺 `changes` |
| W-10 | 恢复与自定义卡片(D6):`reset_theme {"preset": 4}` → 状态 `theme.number` 4、`dark` 为真,`settings.toml` 里 `theme = 4`,`current.toml` 还在,状态 `theme.file` 为真;`reset_theme {}` → 9;`preset` 为 21、`"x"` → 被拒。检查程序直接改写 `current.toml`(`accent = "#0B7F75"`)后执行 `set_theme {"custom": true}`(与点"自定义"卡片相同)→ 不重启,外壳 `--accent` 为 `#0B7F75`;把文件改成不合规的再点 → 主题不变,状态栏写明原因 |
| W-11 | 保存与坏文件:W-07 之后 `quit`,同一目录再启动 → 外壳 `--accent` 为 `#FF6600`;退出后把 `current.toml` 的 `ui_font` 改成 `Inter; } body {display:none` 再启动 → 主题为 09、状态栏含"已改用默认主题",`current.toml` 的内容没有被覆盖(到下一次改主题之前) |
| W-12 | 本地词典的覆盖样式:查 `went`,对 L 调用 `set_dict_style`,内容 `body { background-color: rgb(255, 238, 221) !important; }` → 成功;主窗口 L 框架 `body` 的计算底色为 `rgb(255, 238, 221)`,O、C 框架不变;L 框架里 `/style/0/user.css` 是最后一个样式表;`get_dict_style` 读回相同;`list_targets` 里只有 L 的 `has_custom_style` 为真,状态里 L 的 `has_style` 为真;测试目录 `config\styles\<L 的标识>.css` 的内容与写入的相同;弹框 `went` → 框里的 L 框架同样是这个底色;重启后仍是 |
| W-13 | 在线词典的覆盖样式(G-02):对 `online-bing` 调用 `set_dict_style`,内容 `.qy-pos { color: rgb(10, 127, 63); }` → 主窗口和取词框的 B 框架第一条 `.qy-pos` 都是 `rgb(10, 127, 63)`;L 框架不受影响;`reset_theme {"preset": 17}` 之后 `.qy-pos` 仍是这个颜色,而 `.qy-head` 的字体族跟着变为 Nunito 开头(主题和覆盖层各管各的);B 出错页(假服务器回 500)也加载了这份样式 |
| W-14 | 覆盖样式引用词典资源(D2):对 L 写 `body { background-image: url(LM5style.css); }`(朗文目录里确实有的文件;不是图片,只看请求)→ `/debug/requests` 里有 `/style/0/LM5style.css`、状态 200;没有 `/style/LM5style.css` 这样的请求 |
| W-15 | 被拒的样式和标识:对 L 依次写 `@import 'x.css';`、`.a{background:url(https://evil.example/x)}`、`.a{background:image-set("//127.0.0.1:<哨兵端口>/x.png" 1x)}`、`.a{background:u\72l(https://evil.example)}`、64 KB 加 1 字节 → 都被拒,原因各不相同;L 的样式文件内容和 L 框架都不变;2 秒内哨兵服务器没有收到请求。`dict` 为 `../../evil`、`C:\\evil`、`online-xxx`、空字符串 → 被拒;前后测试目录(不含 `cache`)的文件清单完全相同,测试目录以外没有新文件 |
| W-16 | 启动时的坏样式文件(D3):启动前在 `config\styles\` 里放 L 的 `body{background:url(http://127.0.0.1:<哨兵端口>/leak)}` 和 O 的合规样式 → 启动查 `went`:L 框架里同步读 `/style/0/user.css` 为空,O 的样式生效;哨兵没有收到请求;状态栏有"<L 的名称> 的自定义样式不合规,已忽略";状态 `styles.rejected` 里有 L 和原因;L 的文件仍在原处,没有被删 |
| W-17 | 恢复默认(D7):对 L 调用 `reset_dict_style` → 文件不在了、L 框架恢复原样、`get_dict_style` 为"(这本词典没有自定义样式)";再写一次,用调试接口的 `reset_dict_style {slot}`(与词典页的"恢复默认样式"相同)→ 同样恢复;`设置 · 词典` 截图在恢复前有"已自定义样式"的那一行(作为 M-04 的参照) |
| W-18 | 预览(D8):在 `设置 · 词典` 页面时调用 `preview {"word": "hello"}` → 回复是一段文字加一张 `image/png`,解码后的宽高等于状态 `window.outer` 的宽高;此时状态 `view` 为 `lookup`、`current.word` 为 `hello`、`current.page_ready` 为真、`history` 与之前相同(不记录);`state.mcp.last` 的 `page_ready` 为真。`preview {"word": "hello", "dict": "online-bing"}` → `active_tab` 为 1000。`dict` 为不存在的标识、`word` 为空 → 被拒。向主窗口发 `WM_CLOSE`(进托盘)后预览 → 被拒,文字为 D8 的说明;最小化后同样;恢复显示后正常 |
| W-19 | 查看词条结构(D8,按"待用户决定"第 4 条):`inspect_entry {"word": "went", "dict": <L>}` → 成功,`stylesheets` 里有 L 自带的样式表和 `/style/0/user.css`,`outline` 不超过 500 行、深 10 层,`classes` 非空;对 B → `stylesheets` 有 `/qy/online.css`,`outline` 里有 `div.qy-head`;词典标识不存在 → 被拒;主窗口的历史不变 |
| W-20 | 开关、令牌、端口(D10、D11):`mcp_regenerate_token` → 旧令牌 401、新令牌 200,`state.mcp.token` 变了;`set_mcp {on: false}` → 2 秒内端口关闭(连不上)、`running` 为假;再打开 → 新端口可用,令牌不变。另启一个实例,`mcp_port` 设为检查程序自己占着的端口 → `running` 为假,`state.mcp.error` 含这个端口号,`设置 · 开发者` 截图里有这句红字。最后 `set_developer {on: false}` → 2 秒内 MCP 端口和**调试接口的端口**都关闭(按"待用户决定"第 9 条),检查程序结束这个进程(调试接口已经没了) |
| W-21 | "纸"(D1,按"待用户决定"第 1 条):查 `went`。主题 04:L、O、C 的段有 `data-local`,框架的计算外边距四边都是 12 像素、圆角 0(04 的控件圆角);主题 08 → 圆角 2 像素;主题 10 → 6 像素;主题 09 → 外边距 0;任何主题下 B 的框架外边距都是 0。主题 04 下给 L 打开反色 → L 的外边距为 0,O、C 仍是 12。主题 10 的截图:L 框架外 6 像素处的颜色等于 `#1C1D21`(±3),框架内左上角往里 20 像素处是白色(±8,X1 确认白底来自哪里)。每段的高度 = 标题 + 框架高度 + 24(±2);取词框里同样 |
| W-22 | 样式变体(D4):主题 01、05、09、13、17 下,B 框架第一条 `.qy-example` 的计算样式等于 D4 表的值;`settings/appearance` 的截图分别保存。标题栏装饰:主题 13 的主窗口截图里,标题栏(高 36 逻辑像素)产品名左边的区域有不少于 12 个与 `#F05A1A` 相差不超过 8 的像素,主题 17 同样找 `#EE6F93`,主题 09 在同一区域为 0 |
| W-23 | 字体(D5,按"待用户决定"第 5 条):主题 09 下主窗口执行脚本 `document.fonts.check("600 28px Inter")` 和 B 框架里的同一句都为真,`/debug/requests` 里 `/qy/fonts/` 下的请求都是 200、类型 `font/ttf`;主题 17 下 `Nunito` 同样;状态 `fonts.bundled` 含 `Inter`、`Nunito`,主题 09 时 `theme.ui_font` 为 `Inter`(不再退回 Segoe UI) |
| W-24 | 只写允许的位置、不外传:每个用例结束时,测试目录里新出现的文件只在 `config\settings.toml`、`config\themes\current.toml`、`config\styles\*.css`、`cache\` 下;哨兵服务器在整个用例里收到 0 个请求;MCP 令牌除了状态里的 `mcp.token` 以外,不出现在测试目录的任何文件(含 `app.log`,即程序的标准输出和标准错误)、`/debug/console` 里。命令行指定词典启动(第 5 阶段 W-12 的方式)时 `set_dict_style`、`set_theme` 照样立即生效,但 `config\styles\`、`config\themes\` 里没有新文件 |
| W-25 | 页面报错:`/debug/console` 里分类为 `builtin` 或 `shell` 的记录为 0 条(主窗口和所有取词框) |
| W-26 | 回归:`stage4_ui`、`stage5_ui`、`stage6_ui`、`stage7_ui`、`tray_ui` 全部重跑通过 |

检查程序覆盖的是 MCP 服务端的全部行为和界面里的结果;真实的 MCP 客户端(Claude Code 的握手、权限询问、怎样显示截图)、看起来怎样、字体渲染的细节,只能由人工测试(M-01 ~ M-09)覆盖。

### T. 性能

| 编号 | 项目 | 估计阈值 |
|---|---|---|
| T-01 | MCP 往返:`tools/call get_theme` 从发出到收到回复(HTTP → 界面线程 → 回复),20 次中位数 | ≤ 5 ms(已确认,原估计 ≤ 20 ms) |
| T-02 | 改主题生效:`set_theme` 改强调色,从发出到主窗口页面重新加载完(`page_ready`)且一个已显示的取词框也加载完,3 本词典 + B,`went`,10 次中位数 | ≤ 600 ms(已确认,原估计 ≤ 400 ms) |
| T-03 | 改样式生效:`set_dict_style` 改 L,从发出到主窗口页面重新加载完,10 次中位数 | ≤ 450 ms(已确认,原估计 ≤ 300 ms) |
| T-04 | 预览:`preview {"word": <不在缓存里的词>}` 的总耗时(B 由假服务器立即回),10 次中位数 | ≤ 800 ms(已确认,原估计 ≤ 1200 ms) |
| T-05 | 校验:64 KB 的覆盖样式 `user_css::validate`、一份主题的 `to_theme`,发布构建,20 次中位数 | ≤ 0.5 ms、≤ 0.01 ms(已确认,原估计 ≤ 2 ms、≤ 0.1 ms) |
| T-06 | 字体打包之后:第 4 阶段 T-06 的冷启动仍不超过它的阈值;`qingyu.exe` 增大 | ≤ 2 s;≤ 1.5 MB |
| T-07 | 内存:交替两种强调色连续 `set_theme` 100 次(每次等页面加载完)前后,主进程专用字节的增长 | ≤ 40 MB |

阈值的定法沿用第 4 ~ 7 阶段:调试接口和 MCP 客户端做好后用发布构建先实测一轮,取实测值的 2 ~ 3 倍,再请你确认。T 组用 `cargo test --release -p app --test stage8_ui -- --ignored --test-threads=1 stage8_perf`,T-05 用 `cargo test --release -p render --test render -- --ignored style_speed`。

### M. 第 3 层(人工实测,由用户执行)

只列机器测不了的:看起来怎样、字体渲染、真实的 MCP 客户端。初稿见第三部分,阶段结束时按实际界面修订。

| 编号 | 内容 |
|---|---|
| M-01 | "纸":04、08、10 下看 L、O、C 的样子,打开 / 关掉反色对比;取词框里也一样 |
| M-02 | 五种风格的细节:例句块、标题栏装饰、可爱风的虚线、Inter 和 Nunito 的字形(要能访问 `www.bing.com`,例句块只在 Bing 的词条里有) |
| M-03 | 外观页的"自定义"卡片;手改主题文件后点卡片生效 |
| M-04 | 词典页的"已自定义样式"和"恢复默认样式" |
| M-05 | Claude Code 接入:复制命令、`/mcp` 看到连接和工具、让 Claude 改主题并预览 |
| M-06 | Claude Code 改词典样式:让 Claude 先查看词条结构再改朗文的例句样式;改 Bing 的样式 |
| M-07 | 重新生成令牌、关闭开发者模式之后,Claude Code 那边的表现 |
| M-08 | (可选)Claude Desktop 接入(按"待用户决定"第 8 条) |
| M-09 | (可选,正常模式)令牌、主题、样式重启后保留;凭据管理器里的令牌 |

---

## 本阶段不做(列出以免误会)

- 图形化的主题编辑器和样式编辑器(设计 1:设置页只展示 20 套预设,自由组合通过主题文件或 MCP)。
- 监视主题文件、样式文件的改动:手改样式文件要重启才生效;手改主题文件后点"自定义"卡片生效(按"待用户决定"第 2 条)。
- 清理已移除词典留下的样式文件(同一路径再添加时自动用回);多份主题文件的管理(只有一个 `current.toml`)。
- MCP 预览取词框;MCP 的资源、提示词、服务端推送(GET 的事件流);OAuth(本机服务用令牌);官方 SDK(`rmcp`)。
- 用户自己添加在线词典("网站"类型):第 7 阶段决定放到第 8 阶段之后再定,不在本阶段。
- 按"待用户决定"选建议项时:自动判断词典是不是白底、`qingyu.exe` 的标准输入输出桥接、主题里的间距字段。

---

## 待用户决定

1. **"纸"效果加在哪些词典上**(G-01)。(a)深色主题下,所有没开反色的本地词典都加(四周 12 像素、控件圆角),不判断词典是不是白底;(b)由页面脚本量出词条页实际的底色,只给浅色底的加。建议 **(a)**:X1 会确认,深色主题下 WebView2 本来就给每个本地词典的框架画白底(词条页没有声明深色),也就是说现在**所有**本地词典在深色主题里都是白的,(a)正好覆盖;(b)要等页面加载完才能决定样式,换主题时会先跳一下,而自己声明了深色底的词典几乎没有。在线词典用主题变量,本来就是深色,不加。
2. **外观页的自定义主题**(G-13)。(a)`current.toml` 存在时,20 套预设后面多一张"自定义"卡片(缩略图用这份主题的颜色,名字是主题名),使用中时描边;点它重新读一次文件,手改的内容随之生效,读不出来时状态栏说明原因、主题不变;(b)保持现状:只在页首写一句"现在用的是自定义主题",换回预设后要让代理再改一次。建议 **(a)**:代理改出满意的主题后,用户试一下预设就再也回不去,很不合理;顺带解决"手改文件要重启"。
3. **词典页能不能恢复覆盖样式**(G-12)。(a)有覆盖样式的词典,在设置 · 词典那一行的说明下面写"已自定义样式",后面一个"恢复默认样式"链接(只删除覆盖层,不提供编辑);(b)不加,恢复只能通过 MCP。建议 **(a)**:功能文档说"随时可以恢复",不能要求用户再去找代理;代理写坏了样式(比如把文字藏了)时,这是唯一不用懂 CSS 的退路。
4. **给代理看词条的结构**(G-16)。(a)加第 9 个只读工具 `inspect_entry {word, dict}`:在主窗口查这个词(不记历史),返回这本词典的样式表清单、用到的类名,以及词条标记的提纲(标签名 + 类名 + 前 40 个字,最多 10 层、500 行、48 KB);脚本是程序内置的固定一段,代理不能传脚本;(b)不加,代理只看截图。建议 **(a)**:给本地词典写样式必须知道类名(朗文的例句、释义各是什么类),只看截图只能瞎猜;提纲是用户自己电脑上的词典内容,只发给用户自己接入的代理,而且截断得很短。
5. **字体打包**(G-10)。(a)本阶段打包 Inter 和 Nunito:用官方发布的静态 TTF(Linear 风要 400、600,可爱风要 500、800,界面的粗体按 X3 的结果再加),SIL OFL 1.1 许可,许可文件一起放进仓库;gpui 启动时从内存注册,网页通过 `/qy/fonts/…` 用同一份字节;估计 exe 增大约 1 MB。**开发时需要从 GitHub 上 `rsms/inter` 和 `googlefonts/nunito` 的发布页下载这几个文件,请一并同意**;(b)不打包,设计文档改为"装了就用,没装用 Segoe UI"。建议 **(a)**:默认主题就是 Linear 风,现在大多数用户看到的都不是设计的字体;两套都是开源字体,可以随程序分发。
6. **主题里的"间距"**(G-14)。(a)不加间距字段,功能文档和架构 6.4 改为"颜色、字体、字重、字号、圆角、线条和组件画法;间距只有词条区卡片的留白";某本词典要更紧凑,用覆盖样式;(b)加一个"疏密"字段,外壳和词条区的内边距按它缩放。建议 **(a)**:外壳的间距散在 gpui 的各个组件里,做成可调要动很多地方,还要在 20 套主题里逐一检查;代理调间距的需求,覆盖样式已经能满足。
7. **主窗口没有显示时的预览**(G-15)。(a)预览报错:"主窗口现在没有显示(在托盘里或已最小化)。请先打开轻语的主窗口,再预览。"代理会把这句话转告用户;(b)不抢焦点地把主窗口显示出来,截完再藏回去。建议 **(a)**:窗口在桌面上突然出现又消失让人困惑,藏着的 WebView2 也不一定画得出来;改主题、改样式这些工具在主窗口藏着时照常可用。
8. **Claude Desktop 怎么接**(G-24)。(a)只提供 HTTP 服务。Claude Code 直接接(开发者页给命令);Claude Desktop 按 X5 的结论:它若能直接接本机 HTTP 服务就照做,否则用社区的 `mcp-remote` 转接(需要装 Node.js),写进说明,作为可选的 M-08;(b)给 `qingyu.exe` 加一个 `--mcp-stdio` 模式:Claude Desktop 启动它,它把标准输入输出转到正在运行的轻语的 HTTP 服务上,令牌从凭据管理器自己读。建议 **(a)**:(b)多出一个不用令牌就能进来的入口,还要和"单实例"(第二次启动 `qingyu.exe` 会把参数交给已经在运行的那个)协调,工作量和风险都不小;先看 X5 的结论,真有需要再单独做。
9. **关闭开发者模式时调试接口要不要立即停**(G-20)。(a)和 MCP 一样立即停(远程调试端口是 WebView2 的启动参数,仍要到重启才关,开发者页如实写);(b)保持现状:只有关"调试接口"开关才停,关开发者模式时写"重启后关闭"。建议 **(a)**:用户关掉开发者模式,理解的就是"这些都关了";调试接口能在页面里执行任意脚本,权限比 MCP 大,更不该留着。
10. **人工测试怎么启动**。建议与第 7 阶段相同,用**测试模式**,`mcp_port = 47831`(避开正常模式的 47821,你自己的轻语开着 MCP 时也不冲突)。测试模式下令牌只在内存里,每次启动都不同,要重新执行一次接入命令;"令牌重启后还在"放在可选的 M-09,用正常模式做。往 Claude Code 里加、删 MCP 服务器会改你自己的 Claude Code 配置,所以由你在终端里执行,开发方不做。

---

## 技术方案要点(供开发参考)

确认后,要点写进架构文档 6.1、6.4"实现情况"、7.5.3、8.1。

### D1 白底词典的"纸"(按"待用户决定"第 1 条选 (a) 时)

- `page::result_page`:本地词典的段加 `data-local`(在线词典不加)。
- `render::theme::paper_css(radius, inverted: &[usize]) -> String` 生成:

  ```css
  section.qy-dict[data-local] { display: flow-root; }
  section.qy-dict[data-local]:not([data-dict="3"]) iframe {
    margin: 12px; width: calc(100% - 24px); border-radius: <控件圆角>px;
  }
  ```

  `:not(...)` 按开了反色的词典编号逐个列出;`display: flow-root` 防止最后一个框架的下边距穿出段落,外壳量高度(`shell.js` 量 `body` 的高度)时不漏掉。
- `Store::theme_css()` 在深色主题时把它接在 `Theme::css()` 后面。`/theme.css` 本来不缓存,换主题、切反色都已经走 `reload_everywhere`,不需要别的通知。主窗口和取词框共用,取词框里同样是 12 像素。
- WebView 是原生子窗口,gpui 那一层的内嵌卡片仍然只画描边(现状);框架的圆角是网页里的,能裁剪(X1 确认)。

### D2 覆盖样式的地址

- 词条页引用的覆盖样式从 `/style/<编号>.css` 改为 `/style/<编号>/user.css`;`/style/<编号>/<路径>` 的其他路径都交给 `resource(编号, 路径)`。这样覆盖样式里的相对地址 `url(img/a.png)` 解析为 `/style/<编号>/img/a.png`,正好是这本词典的资源;在线词典没有资源,相对地址 404,不影响。
- 解码后的路径里有 `..` 段、反斜杠、盘符时 404(与 `/res/` 相同的规则,`dict-core` 的 `loose_resources` 已有)。旧地址 `/style/<编号>.css` 不再提供。
- 没选的办法:在回复样式时改写里面的 `url()`。要可靠地解析 CSS 的字符串和转义,容易出错;换地址只动路由,两行就够。

### D3 样式校验的补强

- `validate` 去掉注释后,把每个引号字符串(单引号、双引号)取出来:去掉首尾空白后以 `//` 开头,或以 `http:`、`https:`、`ftp:`、`ws:`、`wss:`、`file:` 开头(不分大小写)→ 拒绝,说明"样式里的字符串不能是外部地址"。`url(` 的现有检查保留。`content: "Note: …"` 这类普通字符串不受影响(A-09)。
- 启动时读到不合规的文件:不删除,记进 `MainWindow.rejected_styles`(标识 → 原因),状态栏显示"<词典名> 的自定义样式不合规,已忽略"(多本时"<n> 本词典的自定义样式不合规,已忽略"),状态里 `styles.rejected` 列出。之后通过 MCP 或词典页写入、恢复这本词典时从这张表里去掉。

### D4 样式变体

例句块(在线词典的模板),`/theme.css` 增加三个变量,`online.css` 的 `.qy-example` 改为只用变量:

| `example` | 风格(预设) | `--example-rule` | `--example-bg` | `--example-radius` | W-22 期望的计算样式 |
|---|---|---|---|---|---|
| `left_rule` | 瑞士排版(01 ~ 04)、德式(13 ~ 16) | `var(--line-width)`(2、1) | `transparent` | 0 | 01:左边框 2px、实线、颜色为 `--paper-line`,底色透明;13:左边框 1px |
| `thin_left_rule` | 日式留白(05 ~ 08) | 1px | `transparent` | 0 | 05:左边框 1px,底色透明 |
| `tinted_left_rule` | Linear 风(09 ~ 12) | `var(--line-width)`(1) | `color-mix(in srgb, var(--paper-text) 4%, transparent)` | `0 var(--radius) var(--radius) 0` | 09:左边框 1px,底色的透明度 0.04(±0.005),右上角圆角 6px |
| `accent_block` | 可爱风(17 ~ 20) | 0 | `color-mix(in srgb, var(--accent-paper) 10%, transparent)` | `var(--radius)` | 17:没有左边框,底色是 `#EE6F93` 的 0.1 透明度,四角圆角 10px |

- 标题栏装饰:`window.rs` 的产品名前,`signal_dot` 画一个 6 像素的强调色圆点,`flower` 画强调色的"✿"(界面字体,13 像素);`none` 不画。设置页的标题栏同样。
- 虚线:X2 确认组件库能画虚线时,`line_dashed` 为真的主题里设置页的分隔线、内嵌卡片的描边改为虚线;不能时保持细实线(设计 9.3 已允许),结论写进设计文档第 9 节。

### D5 字体打包(按"待用户决定"第 5 条选 (a) 时)

- 字体文件放在 `crates/render/fonts/`(`Inter-*.ttf`、`Nunito-*.ttf`、`OFL-Inter.txt`、`OFL-Nunito.txt`),`render` 用 `include_bytes!` 收进程序,`render::fonts::ALL: &[(&str 文件名, &str 字体族, u16 字重, &[u8])]`。
- gpui:`main` 里创建窗口之前 `cx.text_system().add_fonts(...)` 注册;`theme_ui::ui_font` 去掉"退回 Segoe UI"的特判,改为"主题字体列表里第一个已注册或本机有的"。状态里 `fonts.bundled` 是注册成功的字体族,`theme.ui_font` 是实际用的。
- 网页:`/qy/fonts/<文件名>` 返回同一份字节(`font/ttf`,可缓存);`Theme::css()` 前面加各字重的 `@font-face`(`font-display: block`,避免先用替代字体再跳)。词条页本来就引用 `/theme.css`,本地词典的词条页不引用,所以不受影响。
- 只打包需要的字重(X3 定),不打包可变字体。

### D6 外观页的自定义主题(按"待用户决定"第 2 条选 (a) 时)

- `current.toml` 存在时,外观页 20 张卡片之后多一张:缩略图用这份主题的颜色,名字是主题名(读不出来时卡片写"自定义(文件有误)"),`theme.number == 0` 时描边。
- 点它 = `styling::load_custom()`:重新读文件、校验、`apply_theme`;失败时状态栏说明原因,主题不变。调试操作 `set_theme {"custom": true}` 调用同一个函数。
- 状态 `theme` 增加 `base`、`style`、`file`(`current.toml` 是否存在)、`ui_font`。

### D7 词典页的自定义样式(按"待用户决定"第 3 条选 (a) 时)

- 有覆盖样式的词典(本地、在线都算),说明文字下面一行次要文字"已自定义样式",后面一个链接按钮"恢复默认样式",点了调用 `set_user_style(id, "")`;被 D3 忽略的写"自定义样式不合规,没有使用",同样给"恢复默认样式"(删除那个文件)。
- 调试操作 `reset_dict_style {slot}`。

### D8 MCP 的工具

- `preview`:
  1. 主窗口不可见或最小化 → 出错:"主窗口现在没有显示(在托盘里或已最小化)。请先打开轻语的主窗口,再预览。"(按"待用户决定"第 7 条)
  2. `set_view(Lookup)`,`lookup(word, record = false)`:不记进历史(代理的预览不该出现在用户的后退记录里)。
  3. 等这次查询的页面 `ready`(最多 5 秒),再等在线词典结束(最多 3 秒,B 慢不拖住预览),再静止 150 毫秒;给了 `dict` 时滚到那一段,再等 200 毫秒。等的是调试接口 `wait` 用的同一套条件(`page_ready`、`online_idle`),挪到两边共用的地方。
  4. 截图。超时也截,文字里写"页面还没有加载完"。
- `inspect_entry {word, dict}`(按"待用户决定"第 4 条选 (a) 时):同 1、2、3(不要求窗口可见),然后在主窗口执行程序内置的 `render/src/inspect.js`(固定脚本,不接受参数以外的任何东西;参数 `dict` 先换成编号,只以数字拼进脚本)。返回 JSON:`stylesheets`(每个样式表的地址和规则数)、`classes`(出现次数最多的 100 个类名和次数)、`outline`(缩进的文本,每行"标签.类名#id 前 40 个字",最多 10 层、500 行、48 KB)、`truncated`。整理和截断在 Rust 里做(纯函数,A-13),脚本只负责把 DOM 走一遍。
- `list_targets` 增加 `presets`(20 套的编号和名字),`notes` 里说明覆盖样式的相对地址指向这本词典的资源(D2)、可以先用 `inspect_entry` 看结构。
- 所有工具:参数里出现没声明的项 → 协议错误 `-32602`(A-12)。

### D9 MCP 的协议与安全细节

- 版本、头:按 X4 读官方规范的结论更新 `VERSIONS`;`MCP-Protocol-Version` 头没有时按规范的默认版本处理,不支持时回 400。
- `mcp::http::host_allowed(request, port)`:带 `Host` 头时只接受 `127.0.0.1:<端口>`、`localhost:<端口>`、`[::1]:<端口>`,否则 403;MCP 和调试接口都在 `Origin` 检查之后调用。防的是 DNS 重绑定:恶意网页把自己的域名解析到 127.0.0.1 后,浏览器发来的请求 `Origin` 和 `Host` 都是它的域名(`Origin` 已经拦了,这是第二道)。
- 每个工具加 `title`(中文,如"预览""改主题")。
- 不变的:只绑定 `127.0.0.1`;令牌 32 字节、比较不提前返回;正文上限 1 MB;工具只有主题、样式、预览、查看结构四类,没有读写任意文件、执行命令;样式文件名来自 `list_targets` 的标识,写之前核对标识存在(W-15)。

### D10 开发者页

- 接入命令改由 `connect_command(url, token)` 生成,按 X4 核实的写法加 `--scope user`(在任何目录启动 Claude Code 都能用)。下面加一行次要文字:"重新生成令牌后要重新执行这条命令;测试模式下每次启动令牌都不同"(后半句只在测试模式显示)。
- 关开发者模式(按"待用户决定"第 9 条选 (a) 时):`set_developer_mode(false)` 同时 `self.debug = None`;调试接口那一行写"已停止;远程调试端口重启后关闭"。通过调试接口执行这个操作时先回复,约 100 毫秒后再停(与 `quit` 相同)。
- `mcp_port = 0` 时由系统分配端口(只为测试;设置页不提供改端口)。

### D11 调试接口的新增(架构文档 7.5.3)

| 名称 | 参数 | 对应的界面操作 |
|---|---|---|
| `set_developer` | `on` | 开发者模式开关(关掉时调试接口随之停止,先回复) |
| `set_mcp` | `on` | 启用 MCP 服务开关 |
| `mcp_regenerate_token` | 无 | "重新生成" |
| `set_theme` 的 `custom` | `custom: true`(与 `preset` 二选一) | 点"自定义"卡片(D6) |
| `reset_dict_style` | `slot` | 词典行的"恢复默认样式"(D7) |

状态增加:

- `mcp`:原有 `running`、`url`、`token`,加 `port`、`error`、`calls`(本次运行收到的工具调用数)、`last`(`tool`、`ok`、`ms`、`page_ready`)、`recent`(最近 20 次的 `seq`、`at_ms`、`tool`、`ok`、`ms`)。**不记参数和返回的内容**(样式和截图可能很大,也没必要)。
- `dicts[]`:`style_id`、`has_style`。
- `styles`:`files`(`id`、`bytes`)、`rejected`(`id`、`reason`)。
- `theme`:加 `base`、`style`、`file`、`ui_font`(D6、D5);`fonts`:`bundled`。

### D12 文档

- 功能文档 2.7:工具清单(含 `inspect_entry`)、预览的说明、Claude Code / Claude Desktop 怎么接(按 X5);按"待用户决定"第 6 条改"间距"的说法。
- 设计文档:第 6 节外观页的"自定义"卡片、词典行的"已自定义样式";第 7 节"纸"的做法;3.4 的字体打包状态;第 9 节第 3 条(虚线)的结论。
- 架构文档:6.1 的路径表(`/style/<编号>/user.css`、`/style/<编号>/<路径>`、`/qy/online.css`、`/qy/fonts/…`);6.4、8.1"实现情况"按本阶段结果重写;5.1 删掉"属于第 8 步"那句;7.5.3 的操作和状态;第 10 节 MCP 那一行;文首的状态。

### D13 小验证(开发开始时先做,各不超过半天)

| 编号 | 内容 | 不行时的退路 |
|---|---|---|
| X1 | 深色主题(04、10)下本地词典框架的实际底色:截图取框架里的像素,看是不是白;是谁画的(框架里 `html` 的计算底色是否透明);给框架加 `border-radius` 后四角是否被裁成圆角 | 底色不是白:"纸"的规则给框架加 `background: #fff`;圆角裁不了:只留间距,圆角写进已知问题 |
| X2 | `gpui-kit` 0.9.1 能否画虚线边框(`border_dashed` 之类) | 不能:保持细实线,写进设计文档第 9 节 |
| X3 | gpui 在 Windows 上从内存注册 TTF(`add_fonts`)后能否按名字使用,粗体是否走真正的粗体字重;只打包 400、600(Inter)和 500、800(Nunito)时,界面里 `SEMIBOLD`、`BOLD` 的地方是不是合成的粗体 | 合成的粗体难看:加打包 700 |
| X4 | 读 MCP 规范(当前版本的"传输"和"生命周期"两章)和 Claude Code 的 MCP 文档:支持哪些协议版本、`MCP-Protocol-Version` 头的要求、`claude mcp add` 的 `--scope`、`--header` 写法 | 只按规范改动行为上兼容的部分;拿不准的保持现状,写进未验证项 |
| X5 | 读 Claude Desktop 的文档:能否在配置里直接接本机的 HTTP MCP 服务(带请求头) | 不能:按"待用户决定"第 8 条写 `mcp-remote` 的接法,M-08 可选 |

X4、X5 只读官方文档页面,不下载、不安装任何东西。

### D14 需要改动的文件

| 文件 | 改动 |
|---|---|
| `crates/render/src/page.rs`、`online.rs` | `data-local`;覆盖样式的新地址(D1、D2);A-10、A-11 |
| `crates/render/src/protocol.rs` | `/style/<编号>/user.css` 与资源、`/qy/fonts/…`(D2、D5);A-10 |
| `crates/render/src/theme.rs` | 例句块变量、`paper_css`、`@font-face`(D1、D4、D5);A-06、A-08 |
| `crates/render/src/online.css` | `.qy-example` 改用变量(D4) |
| `crates/render/src/user_css.rs` | 字符串里的外部地址(D3);A-09 |
| `crates/render/src/lib.rs`、新 `fonts.rs`、新 `fonts/`、新 `inspect.js` | 打包的字体(D5);查看结构的脚本(D8) |
| `crates/render/tests/render.rs`、`snapshots/` | A-08、A-10;`theme_presets.css`、`entry_page.html` 快照有意更新;T-05 |
| `crates/app/src/store.rs` | `theme_css` 接上"纸"(D1) |
| `crates/app/src/styling.rs` | `load_custom`、不合规样式的记录、按词典恢复(D3、D6、D7) |
| `crates/app/src/theme_ui.rs`、`main.rs` | 字体注册、`ui_font`(D5) |
| `crates/app/src/window.rs` | 标题栏装饰(D4) |
| `crates/app/src/settings_page.rs` | "自定义"卡片、词典行的"已自定义样式"(D6、D7);虚线(按 X2) |
| `crates/app/src/mcp_host.rs` | 预览、`inspect_entry`、`list_targets` 的 `presets`、接入命令、关开发者模式停调试接口(D8、D10) |
| `crates/app/src/debug/server.rs`、`host.rs`、`state.rs` | D11;A-15 |
| `crates/mcp/src/protocol.rs`、`server.rs`、`http.rs`、`tests/http.rs` | 版本与头、`Host`、`title`、多余参数、第 9 个工具(D8、D9);A-12、A-13 |
| `crates/settings/src/lib.rs` | `mcp_port = 0` 的测试(A-16) |
| `crates/app/tests/stage8_ui.rs`(新)、`tests/ui/mcp.rs`(新)、`tests/ui/mod.rs` | W 组、T 组 |
| `docs/功能文档.md`、`设计文档.md`、`架构文档.md` | D12 |

---

## 二、验收报告

开发方填写,2026-11-19。证据在 [证据/第8阶段/](证据/第8阶段/)(报告、状态快照、截图、MCP 的请求和回复;令牌换成 `***`,图片只记尺寸)。

### 2.1 开发内容

按"待用户决定"全部建议项开发(D1 ~ D14):

- **render**:覆盖样式改走 `/style/<编号>/user.css`,`/style/<编号>/<路径>` 交给词典资源(D2);`user_css::validate` 拒绝引号字符串里的协议相对地址和外部协议(D3);本地词典的段加 `data-local`,`render::theme::paper_css` 生成"纸"的规则(D1);`/theme.css` 增加例句块的三个变量和打包字体的 `@font-face`,`online.css` 的例句块只用变量(D4、D5);新 `render::fonts`(Inter、Nunito)和 `/qy/fonts/…`;新 `render::inspect` 和 `inspect.js`(D8)。
- **mcp**:支持的版本 2025-11-25、2025-06-18、2025-03-26、2024-11-05;`MCP-Protocol-Version` 头;`Host` 检查(调试接口共用);工具的中文 `title`;多余参数 → `-32602`;第 9 个工具 `inspect_entry`;换令牌不重启服务(`Server::set_token`)。
- **app**:`Store::theme_css` 在深色主题时接上"纸";打包字体在创建窗口前注册,界面字体取第一个可用的;外观页"自定义"卡片和 `load_custom`(D6);词典页"已自定义样式 / 恢复默认样式"(D7);启动时不合规的样式文件记进 `rejected_styles` 并在状态栏说明(D3);标题栏装饰;可爱风的虚线分隔线;预览改为等页面加载完、不记历史、主窗口没显示时报错;`inspect_entry`;接入命令加 `--scope user`;关开发者模式时调试接口也停(D10);调试接口新增 5 个操作和状态各项(D11);主题记下 `base`(出自哪套预设,改过之后仍保留)。
- **platform**:`secrets::list_stored`(只读枚举 `QingYuDict/` 开头的凭据,A-04 用)。
- **检查程序**:`app/tests/stage8_ui.rs`(4 个用例)、`tests/ui/mcp.rs`(MCP 客户端)、`tests/ui/http.rs` 加 `request_with`(自定义请求头)。
- **文档**:架构文档 6.1、6.4、7.5.3、8.1、5.1、第 10 节和文首状态;功能文档 2.7(工具清单、预览、怎么接、"间距"的说法);设计文档第 3.4、6、7、9 节。

### 2.2 小验证(D13)的结论

| 编号 | 结论 |
|---|---|
| X1 | 深色主题下本地词典的框架是白底,来自 WebView2(词条页没有声明深色);给框架加圆角能裁剪。截图 `w21-theme10.png`:纸四周露出 #1C1D21,圆角 6 像素 |
| X2 | gpui(`gpui-pre` 0.3.12)有 `border_dashed`。可爱风设置页的分隔线和词典列表的描边用虚线 |
| X3 | gpui 在 Windows 上用 DirectWrite 的 `IDWriteFontSetBuilder2::AddFontFile` 从内存注册,可变字体的命名实例一并加入;取字重时 `GetMatchingFonts` 找最近的真实字重,**不合成粗体**,所以不需要另打包 700。<br>**与验收文档的出入**:Nunito 的上游(googlefonts/nunito)现在只发布可变字体,旧版静态字体(google/fonts 的 3.600)没有设计要的 500,所以 Nunito 用官方的可变字体 `Nunito[wght].ttf`(277 KB);Inter 用 4.1 发布包 `extras/ttf` 的 Regular、SemiBold 静态字体。打包合计 1.06 MB |
| X4 | MCP 规范最新版是 2026-07-28,它**去掉了 `initialize` 握手**和会话,与现在的实现不兼容;按退路只改行为上兼容的部分:支持到 2025-11-25,`MCP-Protocol-Version` 头没有时照常(2025-11-25 规范:按 2025-03-26 处理)、不支持时 400。Claude Code 的写法:`claude mcp add --transport http --scope user <名字> <地址> --header "…"`,默认范围是 `local`(只在当前目录) |
| X5 | Claude Desktop 的配置文件只有本机命令(`command`、`args`)形式;"自定义连接器"从 Anthropic 的云端连接,要求公网可达,连不了 127.0.0.1。按"待用户决定"第 8 条只提供 HTTP 服务,Claude Desktop 用社区的 `mcp-remote` 转接,写进功能文档 2.7 和 M-08。`mcp-remote` 的说明里提到 Windows 上 Claude Desktop 不转义参数里的空格,所以把 `Bearer <令牌>` 放在环境变量里 |

X4、X5 只读了官方文档页面(modelcontextprotocol.io 的规范、code.claude.com 的 MCP 文档、support.claude.com 的自定义连接器说明)和 `mcp-remote` 的说明,没有下载或安装任何东西。

### 2.3 第 1 层

| 编号 | 结果 |
|---|---|
| A-01 | 通过:`cargo build`、`cargo clippy --all-targets -- -D warnings`(0 条)、`cargo test`(255 个通过,0 个失败,25 个 ignored) |
| A-02 | 通过(沿用第 5 ~ 7 阶段的做法;第 2 层用例都是 `#[ignore]`,单独运行时 `require_dicts` 找不到词典目录就失败) |
| A-03、A-04、A-05 | 通过:每个第 2 层用例结束时比对(见各报告);A-04 本阶段加上了凭据管理器的只读比对 |
| A-06 | 通过:`a06_presets_match_design` 解析 `screens.html` 的 `THEMES`、`NAMES` 逐个比对,形状按设计 3.4 的表逐项比对 |
| A-07 | 通过:`a07_json_and_limits`、`a07_null_accent_paper` |
| A-08 | 通过:`example_vars_by_style`、`a08_paper_rules`、`r10_theme_css`。`theme_presets.css` 快照**有意更新**:多出的是开头的 `@font-face`(3 条,都指向 `/qy/fonts/`)和每套预设的 `--example-rule`、`--example-bg`、`--example-radius` |
| A-09 | 通过:`rejects_protocol_relative_strings` |
| A-10 | 通过:`protocol::tests::routes`、`r01_routes`、`r07_entry_page`。`entry_page.html`、`result_page.html` 快照**有意更新**(只差 `/style/3/user.css` 和 `data-local`);真实词典的 `render_real_pages` 快照同样只差这两处(每页多 5 或 33 字节) |
| A-11 | 通过:`page::tests::pages`、`paper_rules` |
| A-12 | 通过:`mcp` 的 `hosts`、`protocol_errors`、`lists_tools`,`tests/http.rs` 的 `full_session`、`rejects_what_it_should`、`replaces_token_in_place`;调试接口用同一个 `host_allowed` |
| A-13 | 通过:`lists_tools`、`inspect::tests::a13_limits` |
| A-14 | 通过:`a14_connect_command` |
| A-15 | 通过:`debug::server` 的 `actions` 和非法参数的用例 |
| A-16 | 通过:`a16_mcp_port_zero` |

### 2.4 第 2 层

`cargo test -p app --test stage8_ui -- --ignored --test-threads=1`,三个功能用例全部通过:

| 用例 | 结果 | 报告 |
|---|---|---|
| `stage8_mcp` | W-01 ~ W-06、W-18 ~ W-20、W-24、W-25、A-03 ~ A-05 全部通过 | `report-mcp.md` |
| `stage8_style` | W-07 ~ W-17、W-24、W-25、A-03 ~ A-05 全部通过 | `report-style.md` |
| `stage8_look` | W-21 ~ W-25、A-03 ~ A-05 全部通过 | `report-look.md` |

开发中第 2 层查出并修好的问题:

- 重新生成令牌会重启 MCP 服务,`mcp_port = 0` 时端口跟着变,旧令牌得到的是"连不上"而不是 401(W-20)。改为换令牌不重启:端口不变,旧令牌立即 401。
- 改过的主题丢了 `base`(W-07):`ThemeFile::from_theme` 用的是编号,自定义主题的编号是 0。主题加了 `base` 字段。

检查方法与验收文档的出入(检查的是同一件事):

- W-21 "段的高度 = 标题 + 框架 + 24(±2)":改为直接量框架上方与前一个元素、下方与段底的距离,各 12(±1)。原来的做法是和 09 下的段高相减,但换主题时段标题的字体也变,高度差混进了字体的差别。
- W-21 截图:在截图中部一行上找纸的左边缘(第一个白色像素),外 6 像素是 #1C1D21(±3)、里 20 像素是白色(±8)。
- W-22 例句块:150% 缩放下 1 像素的边框量出来是 `0.666667px`(浏览器按设备像素向下取整),按设备像素比较;颜色有的是 `color(srgb … / a)` 的写法。标题栏只取上面 30 个逻辑像素,避开下面搜索框的强调色焦点框。

**W-26 回归**:`stage4_ui`、`stage5_ui`、`stage7_ui`、`tray_ui` 全部通过。其中 `stage4_test_mode` 的 W-14 第一次不通过,是检查程序把 `/theme.css` 的变量按文字比对,而新加的例句块变量引用了别的变量(`var(--line-width)`),页面读出来时已经替换;检查程序改为同样替换后通过。`stage7_online` 的 W-01 第一次不通过(多了一条被拦下的 Bing 请求),单独重跑通过,记为偶发。
`stage6_popup` 三次运行各有不同的项不通过(第一次 W-09、T-06,第二次 W-09 的另一处,第三次 W-05、A-05),每次都是取词框在检查中途被关掉、或系统剪贴板的序号变了。取词框没有固定时,别的窗口到前台它就关闭(第 6 阶段的设计),A-05 不通过说明运行期间有人在用这台电脑的剪贴板;这几处代码本阶段没有改动。**结论:第 6 阶段的取词框用例需要在没人使用桌面时重跑一次**,列为未验证项。

### 2.5 性能

发布构建,`stage8_perf`;T-05 用 `render` 的 `style_speed`;T-06 的冷启动用第 4 阶段的 `stage4_perf`。

| 编号 | 实测 | 估计阈值 | 建议阈值(实测的 2 ~ 3 倍) |
|---|---|---|---|
| T-01 | `get_theme` 往返 0.9 ms | ≤ 20 ms | ≤ 5 ms |
| T-02 | 改强调色到主窗口和取词框都加载完 234 ms | ≤ 400 ms | ≤ 600 ms |
| T-03 | 改 L 的样式到主窗口加载完 172 ms | ≤ 300 ms | ≤ 450 ms |
| T-04 | 预览 280 ms(原来固定等 1.2 秒) | ≤ 1200 ms | ≤ 800 ms |
| T-05 | 64 KB 样式校验 0.185 ms;`to_theme` 0.0003 ms | ≤ 2 ms、≤ 0.1 ms | ≤ 0.5 ms、≤ 0.01 ms |
| T-06 | 冷启动 740 ms;打包字体 1.06 MB(发布版 `qingyu.exe` 33.8 MB) | ≤ 2 s;≤ 1.5 MB | 不变 |
| T-07 | 连续改主题 100 次,专用字节 173.2 → 169.1 MB(−4.2 MB) | ≤ 40 MB | ≤ 40 MB(实测在噪声范围内,不收紧) |

T-02、T-03 的建议阈值高于估计值,是按"实测的 2 ~ 3 倍"的定法给出的。**用户已确认采用建议阈值(2026-11-19)。**

### 2.6 未验证项和风险

- **真实的 MCP 客户端**(Claude Code 的握手、权限询问、截图显示):检查程序按规范以客户端身份覆盖了服务端行为,真实客户端由 M-05 ~ M-07 实测。Claude Desktop 经 `mcp-remote` 转接(M-08)完全没有试过。
- **MCP 2026-07-28**:最新版规范去掉了握手,新版客户端如果只说 2026-07-28,会连不上。现在的 Claude Code 是否已经改用新版,没有核实;M-05 会看出来。
- **字体的样子**:注册成功、按名字可用、网页里 `document.fonts.check` 为真都已验证;字形、粗细是否正常要看 M-02。
- **第 6 阶段取词框用例**:见 2.4,需要在没人使用桌面时重跑。
- **局域网地址连不上 MCP 端口**(W-03):用系统选出的本机地址检查;没有局域网地址的机器上这一项会跳过并在报告里注明。

### 2.7 已知问题和遗留

- 设置页里改不了 MCP 端口(只能改 `settings.toml`),与验收文档一致。
- 手改样式文件要重启才生效;手改主题文件后点"自定义"卡片生效(本阶段不做文件监视)。
- 已移除词典留下的样式文件不清理;同一路径再添加时自动用回。

---

## 三、人工测试步骤

已按实际界面修订(2026-11-19)。

按"待用户决定"第 10 条用**测试模式**:设置、主题、样式都在一个临时目录里,MCP 令牌只在内存里,不动你自己的设置(窗口标题是"轻语(测试模式)")。M-02 要能访问 `www.bing.com`;M-05 ~ M-07 要用 Claude Code。

先从托盘退出已经在运行的轻语。然后在仓库根目录执行 `cargo build --release`,再在 PowerShell 里执行(写好带 L、O、C 和 Bing 的设置,开发者模式和 MCP 打开,端口 47831):

```
Remove-Item -Recurse -Force E:\tmp\qy-m8 -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force E:\tmp\qy-m8\config | Out-Null
$d = 'D:\Program Files\pack_en\content'
@"
theme = 9
developer_mode = true
mcp_enabled = true
mcp_port = 47831

[[dict]]
path = '$d\LDOCE 5++ V2.15\LDOCE5++ V 2-15.mdx'

[[dict]]
path = '$d\牛津高阶反向词典（第9版反查 汉英 同义词 例句）\牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx'

[[dict]]
path = '$d\21世纪英汉汉英双向词典.mdx'

[[dict]]
online = "bing"
enabled = true
"@ | Out-File -Encoding utf8 E:\tmp\qy-m8\config\settings.toml
$env:QINGYU_DATA_DIR = "E:\tmp\qy-m8"
.\target\release\qingyu.exe
```

第一次启动要给三本词典建索引,等标题栏的"正在加载词典"消失再开始。下面说"启动"就是在**同一个 PowerShell 窗口**里再执行最后一行;"退出"是右键托盘图标 → 退出;"取词"指选中文字后按住 Ctrl 快速按两次 C。

### M-01 深色主题里的"纸"
前置条件:已启动,词典加载完
步骤:
1. 设置 · 外观依次换到 04、08、10,每次查 `went`
2. 在 10 下,设置 · 词典给朗文勾上"深色主题下反色",再查 `went`
3. 在记事本里选中 `went`,取词
预期:
- 第 1 步:朗文、牛津、21 世纪各是一张白纸,四周和深色背景之间留着一圈空隙;04 是直角,08 的角稍圆,10 更圆;Bing 那一段是深色底、没有纸
- 第 2 步:朗文变成深色(反色),不再是纸;另外两本仍是纸
- 第 3 步:取词框里同样
结果:[ ] 通过  [ ] 不通过  备注:没测:步骤看不懂(Q-07);2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-02 五种风格的细节
前置条件:已启动;能上网
步骤:
1. 设置 · 外观依次换到 01、05、09、13、17,每次查 `hello`,看 Bing 段的例句和标题栏左上角的产品名
2. 在 09、17 下各看一眼设置页
预期:
- 例句块:01 左边一条粗竖线;05 一条细竖线;09 浅灰底加竖线;13 一条竖线;17 粉色的浅底圆角块、没有竖线
- 产品名前:13 有一个橙色小圆点,17 有一朵粉色的小花,其他主题没有
- 17 的设置页里,各行之间的分隔线和词典列表的外框是虚线(X2 确认 gpui 能画虚线)
- 09 的界面文字是 Inter(数字和字母比 Segoe UI 略宽、`a` `g` 的形状不同),17 是圆润的 Nunito;文字清楚、粗细正常,没有发虚或假粗体
结果:[x] 通过  [ ] 不通过  备注:2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-03 外观页的"自定义"卡片
前置条件:已启动;M-05 里让 Claude 改过主题(或先做 M-05 再回来做本项)
步骤:
1. 打开设置 · 外观
2. 点 09,再点最后那张"自定义"卡片
3. 用记事本打开 `E:\tmp\qy-m8\config\themes\current.toml`,把 `accent` 改成 `"#2BA583"` 保存,回到轻语再点一次"自定义"卡片
4. 把 `accent` 改成 `"green"` 保存,再点一次
预期:
- 第 1 步:20 套预设后面多一张"自定义 · <主题名>"卡片,缩略图是改过的颜色,带着描边
- 第 2 步:点 09 换回晴空蓝;点"自定义"又换回改过的主题
- 第 3 步:不用重启,强调色变成绿色
- 第 4 步:主题不变,标题栏写着"自定义主题没有换上:颜色 accent 应为 #RRGGBB……"
结果:[x] 通过  [ ] 不通过  备注:用户未提及,按「未提及即通过」记录;前置条件要用到 M-05,而 M-05 还没测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-04 词典页的"已自定义样式"
前置条件:M-06 之后(朗文和 Bing 有自定义样式)
步骤:
1. 打开设置 · 词典
2. 点朗文那一行的"恢复默认样式",回去查 `went`
预期:
- 第 1 步:朗文和 Bing 的说明下面写着"已自定义样式",后面有"恢复默认样式";其他词典没有
- 第 2 步:那一行的字样消失;朗文的例句回到原来的样子;Bing 不受影响
结果:[ ] 通过  [ ] 不通过  备注:没测:步骤看不懂(Q-08);另发现 Bing 那一行的开关和本地词典的不对齐(B-07);2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-05 用 Claude Code 接入并改主题
前置条件:已启动;装好了 Claude Code
步骤:
1. 打开设置 · 开发者,看 MCP 那一行和接入命令
2. 点"复制命令",打开一个新的 PowerShell 窗口,粘贴执行(之前加过 `qingyu` 的,先执行 `claude mcp remove qingyu -s user`)
3. 在这个窗口里执行 `claude`,输入 `/mcp`
4. 对 Claude 说:"用 qingyu 把轻语的强调色改成 #FF6600,然后预览 went,告诉我看到了什么"
预期:
- 第 1 步:写着"正在运行:http://127.0.0.1:47831/mcp",有访问令牌和一条以 `claude mcp add` 开头的命令
- 第 3 步:列表里 `qingyu` 是已连接,有 9 个工具
- 第 4 步:Claude Code 调用工具前问你是否允许;允许后轻语的强调色立刻变橙,不用重启;Claude 拿到截图并描述了橙色和 `went` 的词条;轻语主窗口显示 `went`,点后退不会回到 `went`
结果:[ ] 通过  [ ] 不通过  备注:用户留到最后测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-06 用 Claude Code 改词典的样式
前置条件:M-05 之后
步骤:
1. 对 Claude 说:"先看看朗文里 went 的词条结构,再把朗文的例句改成灰色斜体,然后预览确认"
2. 对 Claude 说:"把 Bing 词典的词性标记改成绿色"
3. 对 Claude 说:"给朗文加一个从 https://example.com 加载的背景图"
预期:
- 第 1 步:Claude 先调用查看结构的工具,再改样式;轻语里朗文的例句变成灰色斜体,别的词典没变
- 第 2 步:Bing 段的 `int.`、`n.` 之类变成绿色
- 第 3 步:Claude 收到"不能指向外部地址"的拒绝并告诉你;朗文没有变化(Claude 若换成别的写法再试,同样被拒)
结果:[ ] 通过  [ ] 不通过  备注:用户留到最后测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-07 令牌和开关
前置条件:M-05 之后,Claude Code 还开着
步骤:
1. 在设置 · 开发者点"重新生成",再让 Claude 预览一个词
2. 退出 Claude Code,按新的"复制命令"重新加一次(先 `claude mcp remove qingyu -s user`),再启动 `claude` 让它预览一个词
3. 在轻语里关掉开发者模式,再让 Claude 预览一个词
4. 把开发者模式和 MCP 打开
预期:
- 第 1 步:Claude 那边报认证失败(401),轻语没有任何变化
- 第 2 步:正常
- 第 3 步:Claude 那边连不上;开发者页只剩开发者模式的开关
- 第 4 步:MCP 又在 47831 上运行,令牌与第 2 步相同(同一次启动里不变)
结果:[ ] 通过  [ ] 不通过  备注:用户留到最后测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-08 (可选)Claude Desktop 接入
前置条件:装了 Claude Desktop 和 Node.js(Claude Desktop 接不了本机的 HTTP 服务,要用社区的 `mcp-remote` 转接,X5)
步骤:
1. 打开 `%APPDATA%\Claude\claude_desktop_config.json`,在 `mcpServers` 里加(`<令牌>` 换成设置 · 开发者里的令牌;Windows 上参数里不能有空格,所以 `Bearer <令牌>` 放在环境变量里):
   ```
   "qingyu": {
     "command": "npx",
     "args": ["mcp-remote", "http://127.0.0.1:47831/mcp", "--header", "Authorization:${AUTH_HEADER}"],
     "env": {"AUTH_HEADER": "Bearer <令牌>"}
   }
   ```
   保存后完全退出 Claude Desktop 再打开
2. 在 Claude Desktop 里说:"用 qingyu 列出可以调整的词典"
预期:Claude Desktop 里能看到轻语的工具,回复里列出朗文、牛津、21 世纪和 Bing
结果:[ ] 通过  [ ] 不通过  备注:用户留到最后测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md

### M-09 (可选,正常模式)重启后保留
前置条件:正常方式启动轻语(不设 `QINGYU_DATA_DIR`)
步骤:
1. 设置 · 开发者,打开开发者模式和 MCP,按"复制命令"把 Claude Code 接上,让 Claude 改一个颜色、给一本词典加一点样式
2. 从托盘退出,再启动;用同一条 Claude Code 配置让 Claude 预览一个词
3. 打开"控制面板 → 凭据管理器 → Windows 凭据"
4. 看 `%APPDATA%\QingYuDict\themes\` 和 `styles\`
5. 设置 · 外观点 09,设置 · 词典点"恢复默认样式",关掉开发者模式
预期:
- 第 2 步:改过的颜色和样式还在;Claude 不用重新配置就能用(令牌没变)
- 第 3 步:有 `QingYuDict/mcp/token`(不想保留可以在这里删掉,下次打开 MCP 时会生成新的)
- 第 4 步:有 `current.toml` 和一个 `.css` 文件
- 第 5 步:外观和词典恢复原样;MCP 停止。之后执行 `claude mcp remove qingyu -s user` 把 Claude Code 里的配置删掉
结果:[ ] 通过  [ ] 不通过  备注:用户留到最后测;2026-11-19 实测,见 docs/手动测试/2026年11月19日v1.md
