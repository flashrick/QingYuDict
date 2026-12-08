# 第 13 阶段第 2 层检查:input

用时 11.4 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-02 | 通过 |
| W-11 | 通过 |
| W-13 | 通过 |
| G-02 | 通过 |
| G-03 | 通过 |

## W-01

- ✓ 长句:不是 Markdown,不着色
- ✓ 长句:Azure 一个请求,没有 textType,正文 [{Text: 原文}];译文区 "textarea"
- ✓ plain_steps:不是 Markdown,不着色
- ✓ plain_steps:Azure 一个请求,没有 textType,正文 [{Text: 原文}];译文区 "textarea"
- ✓ plain_email:不是 Markdown,不着色
- ✓ plain_email:Azure 一个请求,没有 textType,正文 [{Text: 原文}];译文区 "textarea"
- 截图 w01-plain.png(1672×1091)

## W-02

- ✓ README:识别 true,依据 {"strong":["fence","table","link","heading","task"],"weak":["list","quote","strong","code","rule"]},着色 {"code":14,"delete":1,"emph":3,"emph_mark":16,"heading":6,"heading_mark":6,"html":2,"link_dest":12,"link_text":9,"list_mark":15,"quote":1,"quote_mark":5,"rule":1,"strong":4,"table_mark":17}(应为 {"code":14,"delete":1,"emph":3,"emph_mark":16,"heading":6,"heading_mark":6,"html":2,"link_dest":12,"link_text":9,"list_mark":15,"quote":1,"quote_mark":5,"rule":1,"strong":4,"table_mark":17});文字不变
- 截图 w02-readme-input.png(1672×1091)
- ✓ 换成普通英文:不着色、没有标签

## W-11

- ✓ 提示 "中文 → 英文";正文打分 {"zh":2102,"en":10};整段打分 {"zh":2066,"en":4108}
- ✓ 请求的目标语言:Some("en")

## W-13

- ✓ 输入框字体 "Inter" 与界面字体 "Inter" 相同
- ✓ 高度 [("空", 90.0), ("1 行", 90.0), ("10 行", 198.0), ("20 行", 198.0)](第 12 阶段:空 89.33,10 行 = 空 + 6 行高,20 行同 10 行)
- ✓ Enter 换行:String("# Title\nbody text")
- ✓ Ctrl+Enter 提交,不插入换行
- ✓ 进入翻译页:焦点 true,选区 {"start":0,"end":17}

## G-02

- ✓ 请求记录 5 条,发往别处的:[]

## G-03

- ✓ %APPDATA%、%LOCALAPPDATA% 下的 QingYuDict 前后一致
