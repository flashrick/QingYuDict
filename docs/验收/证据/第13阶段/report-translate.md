# 第 13 阶段第 2 层检查:translate

用时 10.3 秒。

| 编号 | 结果 |
|---|---|
| W-03 | 通过 |
| W-12 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| G-02 | 通过 |

## W-03

- ✓ 1 个请求,textType=html,41 条 = 段数 41;请求里没有代码块的内容:true
- ✓ 组装的 Markdown;受保护部分相同 true;视图 "rendered" "textview"
- 截图 w03-preview.png(1672×1091)

## W-12

- ✓ 再提交同一段:没有新请求
- ✓ 点 Google 发 1 个,点回 Azure 不重发(0)
- ✓ 改一个字:stale = "text"
- ✓ 点 DeepL:翻的是修改前的原文

## W-04

- ✓ azure readme:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ google readme:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ youdao readme:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ deepl readme:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ azure tables:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ google tables:2 个请求(应为 2),标记参数 true,受保护部分相同 true
- ✓ youdao tables:1 个请求(应为 1),标记参数 true,受保护部分相同 true
- ✓ deepl tables:3 个请求(应为 3),标记参数 true,受保护部分相同 true

## W-05

- ✓ 2 个请求(第二个 format=text);拆开 15 段(含标签的段 15);受保护部分相同 true
- 截图 w05-split-note.png(1672×1091)

## W-06

- ✓ 状态 "done";保留原文 41 段;受保护部分相同 true
- 截图 w06-kept-note.png(1672×1091)

## G-02

- ✓ 请求记录 13 条,发往别处的:[]
