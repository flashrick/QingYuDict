# 第 12 阶段第 2 层检查:shortcut

用时 16.1 秒。

| 编号 | 结果 |
|---|---|
| W-15 | 通过 |

## W-15

- ✓ Ctrl+T 不再有作用
- ✓ Ctrl+Shift+T 切换
- ✓ 写进设置文件
- ✓ Ctrl+1 冲突:Err("POST /action/shortcut_set: HTTP 409 {\"error\":{\"code\":\"conflict\",\"message\":\"已用于「侧栏:候选词」\",\"conflict\":\"show_candidates\"}}")
- ✓ 重启后仍是 Ctrl+Shift+T
- ✓ Ctrl+T 仍是星标,不提示有误:""
