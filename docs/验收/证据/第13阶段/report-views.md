# 第 13 阶段第 2 层检查:views

用时 8.4 秒。

| 编号 | 结果 |
|---|---|
| W-09 | 通过 |
| W-10 | 通过 |
| G-02 | 通过 |

## W-09

- ✓ 源码视图 "editor",着色 {"code":14,"delete":1,"emph":3,"emph_mark":16,"heading":6,"heading_mark":6,"html":2,"link_dest":12,"link_text":9,"list_mark":15,"quote":1,"quote_mark":5,"rule":1,"strong":4,"table_mark":17}
- 截图 w09-source.png(1672×1091)
- ✓ 两种视图下复制的都是 Markdown 源码(剪贴板开头 200 字与 result 相同)
- ✓ 换引擎、换原文后视图仍是 "source"
- ✓ 不认识的 mode → 出错:Err("POST /action/translate: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"mode 应为 rendered 或 source\"}}")

## W-10

- ✓ 源码视图选中:{"x":152.59262084960938,"y":283.3333435058594,"word":"google","box":"result"}
- ✓ 取词框查 google
- ✓ 译文 String("# quick\n\nbrown")
- ✓ 预览里按位置选 → 400:Err("POST /action/translate: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"预览视图不能按位置选中,请先切到源码\"}}")
- ✓ 预览全选:{"x":70.66667175292969,"y":256.66668701171875,"word":"quick brown","box":"result"}
- 截图 w10-preview-lookup.png(1672×1091)
- ✓ 取词框查 quick brown
- ✓ 纯文字的译文切视图 → 出错:Err("POST /action/translate: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"现在的译文不是 Markdown,没有预览和源码\"}}")

## G-02

- ✓ 请求记录 7 条,发往别处的:[]
