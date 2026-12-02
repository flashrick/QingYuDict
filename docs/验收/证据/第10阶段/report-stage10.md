# 第 10 阶段(调试接口用例)第 2 层检查:stage10

用时 60.7 秒。

| 编号 | 结果 |
|---|---|
| 准备 | 通过 |
| W-31 | 通过 |
| W-36 | 通过 |
| W-16 | 通过 |
| W-23 | 通过 |
| W-17 | 通过 |
| W-18 | 通过 |
| W-19 | 通过 |
| W-20 | 通过 |
| W-30 | 通过 |
| W-24 | 通过 |
| W-26 | 通过 |
| W-25 | 通过 |
| W-27 | 通过 |
| W-28 | 通过 |
| W-01 | 通过 |
| W-15 | 通过 |
| W-02 | 通过 |
| W-04 | 通过 |
| W-03 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| W-21 | 通过 |
| W-34 | 通过 |
| W-33 | 通过 |
| W-32 | 通过 |

## 准备

- ✓ 4 本词典就绪

## W-31

- ✓ migration = {"done":true,"history":120,"books":2,"words":42,"bad_lines":0,"skipped":[],"backup_dir":"C:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Temp\\qingyu-tests\\5232-stage10\\config\\backup-txt-20261120","error":null}
- ✓ 历史 120 个词
- ✓ 生词本 [1, 2],当前 2
- ✓ 当前生词本(2 号)的词与第 9 阶段读出的相同:["term11", "term10", "term09", "term08", "term07", "term06", "term05", "term04", "term03", "term02", "term01", "term00"]
- ✓ 备份里的 history.txt 逐字节不变
- ✓ 备份里的 vocab\ 逐字节不变
- ✓ 原位置没有 history.txt 和 vocab\
- 最新的历史:word059;迁移耗时 13.5418 ms
- ✓ 重启后不再迁移

## W-36

- ✓ 本地词典的 invert_dark:Some([Bool(true), Bool(true), Bool(true), Bool(false)])
- 主题 04 各本地词典:Ok(Array [Object {"key": String("0"), "filter": String("invert(1) hue-rotate(180deg)"), "margin": String("0px")}, Object {"key": String("1"), "filter": String("invert(1) hue-rotate(180deg)"), "margin": String("0px")}, Object {"key": String("2"), "filter": String("invert(1) hue-rotate(180deg)"), "margin": String("0px")}])
- ✓ 主题 04 下 L、O、C 都是反色、没有纸
- 截图 w36-theme04-inverted.png(1672×1091)
- ✓ settings.toml 里只有关掉的那一条写着 invert_dark = false
- 截图 w36-theme04-one-paper.png(1672×1091)

## W-16

- ✓ 9 个动作
- ✓ 默认:[{"action":"focus_search","name":"聚焦搜索框","desc":"把光标放进左上角的搜索框,直接打字查词","keys":["ctrl-k","ctrl-l"],"display":["Ctrl+K","Ctrl+L"],"default":true,"global":false,"error":null},{"action":"go_back","name":"后退","desc":"回到上一个查过的词","keys":["alt-left",null],"display":["Alt+←",null],"default":true,"global":false,"error":null},{"action":"go_forward","name":"前进","desc":"后退之后,再往前走一个","keys":["alt-right",null],"display":["Alt+→",null],"default":true,"global":false,"error":null},{"action":"show_candidates","name":"侧栏:候选词","desc":"左边列表显示和输入相近的词","keys":["ctrl-1",null],"display":["Ctrl+1",null],"default":true,"global":false,"error":null},{"action":"show_history","name":"侧栏:查词历史","desc":"左边列表显示查过的词","keys":["ctrl-2",null],"display":["Ctrl+2",null],"default":true,"global":false,"error":null},{"action":"show_vocab","name":"侧栏:生词本","desc":"左边列表显示当前生词本里的词","keys":["ctrl-3",null],"display":["Ctrl+3",null],"default":true,"global":false,"error":null},{"action":"open_vocab_page","name":"打开生词本页","desc":"打开整页的生词本,可以翻页、排序、批量删除","keys":["ctrl-4",null],"display":["Ctrl+4",null],"default":true,"global":false,"error":null},{"action":"toggle_star","name":"加入 / 移出生词本","desc":"把正在看的词加入当前生词本;已加入的再按一次移出(和星标按钮一样)","keys":["ctrl-d",null],"display":["Ctrl+D",null],"default":true,"global":false,"error":null},{"action":"capture_hotkey","name":"取词组合键","desc":"在任何程序里选中文字后按它,弹出取词框查这段文字","keys":[null],"display":[null,null],"default":true,"global":true,"error":null}]
- ✓ 每个动作都有作用说明
- 截图 w16-shortcuts-theme09.png(1672×1091)
- 截图 w16-shortcuts-theme04.png(1672×1091)
- 截图 w16-shortcuts-theme17.png(1672×1091)

## W-23

- ✓ 旧地址 settings/capture 打开 "settings/shortcuts"

## W-17

- ✓ key ctrl-b:星标 Some(false) → Some(true)
- ✓ ctrl-d 没有作用
- ✓ settings.toml 的 [shortcuts]

## W-18

- ✓ 设成 ctrl-1:Err("POST /action/shortcut_set: HTTP 409 {\"error\":{\"code\":\"conflict\",\"message\":\"已用于「侧栏:候选词」\",\"conflict\":\"show_candidates\"}}")
- ✓ 候选词的主快捷键变为未设置:Some(Null)
- ✓ key ctrl-1 星标
- ✓ ctrl-c:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"Ctrl+C 是系统或编辑用的快捷键,不能占用\"}}")
- ✓ a:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"要包含 Ctrl 或 Alt\"}}")
- ✓ alt-f4:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"Alt+F4 是系统或编辑用的快捷键,不能占用\"}}")
- ✓ win-d:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"不能使用 Win 键\"}}")

## W-19

- ✓ toggle_star 回到 Some(String("ctrl-d"))
- ✓ 全部恢复默认的确认行
- 截图 w19-reset-all-confirm.png(1672×1091)
- ✓ [shortcuts] 从文件里消失

## W-20

- ✓ 词条框架里 Ctrl+D:Ok(String("prevented"))
- ✓ 外壳页面里 Ctrl+D:Ok(String("prevented"))
- ✓ Ctrl+2 切到历史:Ok(String("prevented"))
- ✓ Ctrl+F 不是快捷键,页面不拦:Ok(String("not-prevented"))
- ✓ 改成 Ctrl+Shift+B 后,词条框架里按它:Ok(String("prevented"))
- ✓ 旧的 Ctrl+D 页面不再拦:Ok(String("not-prevented"))

## W-30

- ✓ 第一次:(Number(1), Null)
- ✓ 30 秒后:(Number(1), Null)
- ✓ 61 秒后:(Number(2), String("查过 2 次"))
- 截图 w30-count-main.png(1672×1091)
- 查 went:星标的词 "go",(Number(1), Null)
- ✓ went → go:go 1 次,不显示
- ✓ 再查 goes:(Number(2), String("go 查过 2 次"))
- ✓ record:false(与 MCP 预览相同)不算:(Number(2), String("查过 2 次"))

## W-24

- ✓ Ctrl+4 进入:"vocab"
- ✓ vocab_page = {"book":1,"total":30,"pages":1}
- ✓ 默认排序 {"key":"added","desc":true}
- 截图 w24-vocab-page.png(1672×1091)

## W-26

- ✓ 选第 2、5 行,Shift 到第 9 行:6
- ✓ 确认行
- 截图 w26-delete-confirm.png(1672×1091)
- ✓ 取消后不变
- ✓ 删除后 24 个,选中 0
- ✓ 侧栏生词本视图里也没了:Some(Number(24))

## W-25

- ✓ 按字母升序第一行 "word000"
- ✓ 页码越界:Err("POST /action/vocab_page: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"页码应为 1 到 1\"}}")

## W-27

- ✓ 选中全部
- 截图 w27-all-selected.png(1672×1091)
- ✓ 空:"这个生词本还是空的"
- 截图 w27-empty.png(1672×1091)

## W-28

- ✓ 点词查词:"lookup" "word000"
- ✓ 再进来排序不变

## W-01

- ✓ 开双击后 mouse_hook = true
- ✓ 托盘菜单:[{"id":1,"label":"显示主窗口","checked":null,"default":true},{"id":2,"label":"Ctrl+C+C 取词","checked":false,"default":false},{"id":4,"label":"双击取词","checked":true,"default":false},{"id":5,"label":"划词取词","checked":false,"default":false},{"id":3,"label":"退出","checked":null,"default":false}]
- ✓ settings.toml 里 select_double = true
- ✓ 两个都关:不装钩子

## W-15

- 截图 w15-select-off-theme09.png(1672×1091)
- 截图 w15-select-on-theme09.png(1672×1091)
- 截图 w15-select-off-theme04.png(1672×1091)
- 截图 w15-select-on-theme04.png(1672×1091)

## W-02

- ✓ 低档:出图标,没有新框:{"visible":true,"rect":{"x":412,"y":312,"width":33,"height":33},"text":"studies","window_visible":true}
- 图标位置 {"x":412,"y":312,"width":33,"height":33}(松开处 400,300 右下 8 逻辑像素)
- ✓ 点图标后弹框:{"text":null,"word":"studies"}
- ✓ focus_mode "noactivate" origin "double"
- ✓ 中档:出图标
- ✓ 中档:停在图标上就弹框
- ✓ origin "drag"
- ✓ 高档:不出图标,直接弹框
- 划词框不抢焦点:沙盒里用真实输入检查(stage10_sandbox)

## W-04

- ✓ 框内按下不关(rect {"x":512,"y":312,"width":592,"height":836})
- ✓ 框外按下:500 毫秒内关闭
- ✓ 按键:关闭
- ✓ 固定的划词框两种都不关
- ✓ Ctrl+C+C 的框不关:origin "ctrl_cc"

## W-03

- ✓ own:计数 0 → 1,last {"kind":"double","outcome":"own","method":null,"chars":0,"ms":299.1233}
- ✓ excluded:计数 0 → 1,last {"kind":"double","outcome":"excluded","method":null,"chars":0,"ms":303.70200000000006}
- ✓ fullscreen:计数 0 → 1,last {"kind":"drag","outcome":"fullscreen","method":null,"chars":0,"ms":302.0147}
- ✓ password:计数 0 → 1,last {"kind":"double","outcome":"password","method":null,"chars":0,"ms":289.0203}
- ✓ no_letter:计数 0 → 1,last {"kind":"double","outcome":"no_letter","method":null,"chars":0,"ms":287.9359}
- ✓ no_translator:计数 0 → 1,last {"kind":"drag","outcome":"no_translator","method":null,"chars":0,"ms":292.32370000000003}
- ✓ cancelled:计数 1 → 2,last {"kind":"double","outcome":"cancelled","method":null,"chars":0,"ms":103.09}

## W-10

- ✓ UI 自动化读不到时模拟复制:{"kind":"double","outcome":"popup","method":"copy","chars":8,"ms":313.3265,"restore":"Restored"}
- ✓ 关掉模拟复制:no_uia

## W-11

- ✓ 命令行窗口里不模拟复制

## W-05

- ✓ 出着图标时 Ctrl+C+C:图标消失、只弹 Ctrl+C+C 的框

## W-06

- ✓ 划词弹框查词记入历史

## W-21

- ✓ ctrl-q:Err("POST /action/shortcut_set: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"取词组合键至少要有两个修饰键,如 Ctrl+Alt+Q\"}}")
- ✓ hotkey {"keys":"ctrl-alt-q","registered":true,"error":null}
- ✓ 清空后不再注册

## W-34

- ✓ 退出后遗留:[]
- ✓ 历史 129 → 129
- ✓ 生词本个数相同
- 重启后 serendipity 的次数:(Number(3), String("查过 3 次"))

## W-33

- ✓ 状态栏:"查词记录没有保存:测试用的出错开关"
- ✓ 恢复后补写进去

## W-32

- ✓ 状态栏:"查词记录数据库打不开,本次的改动不会保存"
- ✓ 星标照常(只在内存里)
- ✓ 退出后 words.db 逐字节不变
