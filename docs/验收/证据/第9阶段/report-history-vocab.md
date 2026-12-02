# 第 9 阶段第 2 层检查:history-vocab

用时 19.6 秒。

| 编号 | 结果 |
|---|---|
| W-20 | 通过 |
| W-08 | 通过 |
| W-09 | 通过 |
| W-11 | 通过 |
| W-32 | 通过 |
| W-12 | 通过 |
| W-21 | 通过 |
| W-22 | 通过 |
| W-23 | 通过 |
| W-24 | 通过 |
| W-25 | 通过 |
| W-26 | 通过 |
| W-30 | 通过 |
| W-19 | 通过 |
| W-13 | 通过 |
| W-27 | 通过 |
| W-10 | 通过 |
| A-04 | 通过 |

## W-20

- ✓ vocab.books:[{"id":1,"name":"默认生词本","count":0,"current":true,"can_delete":false,"error":null,"bad_lines":0}]
- ✓ 还没有 vocab 文件夹

## W-08

- ✓ search_history:["cargo", "apple", "went", "Ru", "appal"],应为 ["cargo", "apple", "went", "Ru", "appal"]
- ✓ history.txt 有 6 行(含第一行)

## W-09

- ✓ Apple 移到最前:["Apple", "cargo", "went", "Ru", "appal"]
- ✓ 101 个字符的不记

## W-11

- ✓ sidebar:{"view":"history","header":"查词历史 · 共 5 条","empty_text":null,"selected":null,"rendered_rows":0,"picker_open":false}
- ✓ ctrl-1 → "candidates"
- ✓ ctrl-2 → "history"
- ✓ ctrl-3 → "vocab"
- ✓ 打字切回候选:"candidates"
- ✓ 清空搜索框不切换

## W-32

- ✓ sidebar-history-09.png:51 种以上颜色
- ✓ sidebar-vocab-09.png:51 种以上颜色
- ✓ settings-words-09.png:51 种以上颜色
- ✓ sidebar-candidates-04.png:51 种以上颜色
- ✓ sidebar-history-04.png:51 种以上颜色
- ✓ sidebar-vocab-04.png:51 种以上颜色
- ✓ sidebar-candidates-17.png:51 种以上颜色
- ✓ sidebar-history-17.png:51 种以上颜色
- ✓ sidebar-vocab-17.png:51 种以上颜色

## W-12

- ✓ 方向键选中第 2 项并显示:1 "cargo"
- ✓ 回车查选中的词,查词历史的顺序不变
- ✓ 后退 / 前进记录多一条:5 → 6
- ✓ 点击第 4 项:查它,查词历史不变

## W-21

- ✓ star:{"word":"apple","visible":true,"enabled":true,"on":false}
- ✓ 星标后加入默认生词本
- ✓ 1.txt 有 + 行,books.toml 已写出
- ✓ Ctrl+D 取消,文件多一行 -
- ✓ 查 went 时星标收藏 go:{"word":"go","visible":true,"enabled":true,"on":false}
- ✓ 再查 go:已收藏
- ✓ 不分大小写

## W-22

- ✓ 取词框的星标:{"word":"go","visible":true,"enabled":true,"on":true}
- ✓ 取词框里取消后,主窗口(当前词 go)同步
- ✓ 翻译时没有星标:{"word":null,"visible":false,"enabled":false,"on":false}

## W-23

- ✓ 新建:Ok(Object {"ok": Bool(true), "query": Null, "id": Number(2)})
- ✓ "考研":Err("POST /action/vocab_create: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"已有同名的生词本\"}}")
- ✓ " 考研 ":Err("POST /action/vocab_create: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"已有同名的生词本\"}}")
- ✓ "":Err("POST /action/vocab_create: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"名称不能为空\"}}")
- ✓ "字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字":Err("POST /action/vocab_create: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"名称不能超过 30 个字\"}}")
- ✓ "a\nb":Err("POST /action/vocab_create: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"名称里不能有换行或制表符\"}}")
- ✓ books.toml 跟着变
- ✓ 换到空的 2 号:apple 未收藏
- ✓ 只加进 2 号:[Number(1), Number(1)]

## W-24

- ✓ 确认行
- ✓ 取消
- ✓ 2 号没了,当前为 1 号
- ✓ 2.txt 已删除
- ✓ 只剩一本:Err("POST /action/vocab_delete: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"只剩一个生词本,不能删除\"}}")

## W-25

- ✓ header:"默认生词本 · 3 个词"
- ✓ items:["zebra", "cargo", "apple"]
- ✓ 点击 cargo:查它,记入后退 / 前进,不改查词历史
- ✓ 移除 cargo

## W-26

- ✓ sidebar:{"view":"vocab","header":"空的 · 0 个词","empty_text":"这个生词本还是空的","selected":null,"rendered_rows":3,"picker_open":false}

## W-30

- ✓ 导出内容:"zebra\r\napple\r\n"
- ✓ 测试目录以外:Err("POST /action/vocab_export: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"path 必须在测试数据目录之下\"}}")

## W-19

- ✓ 确认行
- ✓ settings-words-confirm.png:51 种以上颜色
- ✓ 取消:不变
- ✓ 没有 ask 就 confirm:409
- ✓ 清空后文件:"# QingYuDict history 1\n"
- ✓ sidebar:{"view":"history","header":"查词历史 · 共 0 条","empty_text":"还没有查词历史","selected":null,"rendered_rows":2,"picker_open":false};后退 / 前进记录不变

## W-13

- ✓ 重启后历史:["kitten"]

## W-27

- ✓ 重启后生词本:[{"id":1,"name":"默认生词本","count":2,"current":true,"can_delete":true,"error":null,"bad_lines":0},{"id":3,"name":"空的","count":0,"current":false,"can_delete":true,"error":null,"bad_lines":0}]

## W-10

- ✓ preview:None
- ✓ MCP 的 preview 不记入两种记录

## A-04

- 没有验证:用户自己的 qingyu.exe 正在运行,用户数据目录的比对跳过
