# 第 15 阶段 扩展端到端测试(A-06)

时间:2026-12-08T21:56:19.393Z

| 编号 | 结果 | 说明 |
|---|---|---|
| E-01 | 通过 | 载入扩展,编号 dkhiheimmdjblknfnhicdfgjjnfgdlfk |
| E-02 | 通过 | 格式不对:“连接码应为轻语词典里显示的那串十六进制数”;错的连接码:“连接码不对:请在轻语词典“设置 · 浏览器扩展”里复制连接码,粘贴到扩展的设置里”;对的:“已连接轻语词典 v0.0.0-test,当前生词本「默认生词本」” |
| E-03 | 通过 | 请求的来源 ["(无)","chrome-extension://dkhiheimmdjblknfnhicdfgjjnfgdlfk"] |
| E-04 | 通过 | 高亮了 11 处:study、mice、studies、mice、went、went、gave up、study、ephemeral、giving up、Mouse |
| E-05 | 通过 | 网页里 CSS.highlights 的 qingyu-bg 有 11 个范围(高亮真的画在网页上,DOM 没改) |
| E-06 | 通过 | 网页的 DOM 没有被改(段落里仍只有一个文字节点) |
| E-07 | 通过 | 动态加入的段落也高亮:studied、went |
| E-08 | 通过 | 双击 library → 接口收到 lookup {"text":"library"} |
| E-09 | 通过 | 双击输入框里的词不查 |
| E-10 | 通过 | 选中文字后出图标,点击查询 {"text":"garden, window"} |
| E-11 | 通过 | 停在 studies 上:命中 study,卡片“studies→ study在「默认生词本」里 · 查过 3 次查词移出生词本” |
| E-12 | 通过 | 点“移出生词本”后 study、studies、studied 都不再高亮:剩 mice、mice、went、went、gave up、ephemeral、giving up、Mouse、went |
| E-13 | 通过 | 右键菜单项:ok,ok / listener ok |
| E-14 | 通过 | 程序里新加的 library 66 毫秒后高亮(之前挂了 3 次 wait) |
| E-14 | 通过 | 取消收藏后 60 毫秒高亮消失 |
| E-18 | 通过 | 程序开着双击、划词:交给程序 true,双击和选中后没有查词 true,没出图标 true;排除 chrome.exe 后扩展又自己管 true |
| E-15 | 通过 | 程序没运行时双击:提示“轻语词典没有运行,或没有打开“允许浏览器扩展连接”×查” |
| E-16 | 通过 | 程序没运行时已有的高亮还在(9 处) |
| E-17 | 通过 | 停用本网站后高亮全部去掉 |

合计 19 项,不通过 0 项。截图:e2e-highlight.png、e2e-card.png