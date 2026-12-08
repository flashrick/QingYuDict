# 第 13 阶段第 2 层检查:batches

用时 10.8 秒。

| 编号 | 结果 |
|---|---|
| W-07 | 通过 |
| W-08 | 通过 |
| G-02 | 通过 |

## W-07

- 截图 w07-progress.png(1672×1091)
- ✓ 3 个请求,一个接一个:true(间隔 [1.0027278s, 1.0018995s])
- ✓ 进度依次:[Object {"done": Number(0), "total": Number(3)}, Object {"done": Number(1), "total": Number(3)}, Object {"done": Number(2), "total": Number(3)}]
- ✓ 切页后结果照常到达

## W-08

- ✓ 第二批 503:"failed" "连不上 DeepL:服务器返回 503" "retry";不显示一半的译文
- 截图 w08-failed.png(1672×1091)
- ✓ 重试:三批重发(3),"done"

## G-02

- ✓ 请求记录 3 条,发往别处的:[]
