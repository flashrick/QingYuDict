# 第 12 阶段第 2 层检查:go-translate

用时 7.0 秒。

| 编号 | 结果 |
|---|---|
| W-11 | 通过 |
| W-05b | 通过 |

## W-11

- ✓ 没有找到页有去翻译、没有拼写建议:{"translate":true,"sugg":0,"text":"没有找到 the quick brown fox jumps\n去翻译"}
- ✓ 点去翻译 → 翻译页
- ✓ 输入框是这段文字,立即翻译:"the quick brown fox jumps"
- ✓ 查词页仍是这次的没有找到页
- ✓ 三个词以内查不到时没有去翻译

## W-05b

- ✓ 去翻译不进后退 / 前进
