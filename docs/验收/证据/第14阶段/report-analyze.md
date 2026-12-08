# 第 14 阶段第 2 层检查:analyze

用时 14.7 秒。

| 编号 | 结果 |
|---|---|
| P-01 | 通过 |
| P-02 | 通过 |
| P-03 | 通过 |
| P-04 | 通过 |
| P-05 | 通过 |
| P-06 | 通过 |
| P-07 | 通过 |
| P-08 | 通过 |
| G-02 | 通过 |

## P-01

- ✓ 模式栏:["lookup", "translate", "analyze"]
- ✓ view "analyze",main_mode "analyze",rail "analyze"
- ✓ 后退、前进不可用
- ✓ 初始:"idle" "normal"
- 截图 p01-idle.png(1672×1091)

## P-02

- ✓ 没有字母:"没有字母,不能分析"
- ✓ 没有字母时不分析
- ✓ 没有服务:"failed" "还没有可用的 AI 服务。请在设置里填写密钥并选用一家"
- ✓ 去设置 → "settings/ai"
- ✓ 返回:"analyze"

## P-03

- ✓ 结果:"[normal] I has a apple." 14
- ✓ 标出的改动:"[+[normal]] I has a apple."
- ✓ 译文:"azure:[normal] I has a apple."
- ✓ 讲解:{"changes":1,"grammar_chars":12}
- ✓ 输入框里的文字不变
- 截图 p03-done.png(1672×1091)

## P-04

- ✓ 原文没改再按:请求 0 个
- ✓ 书面:"[formal] I has a apple."
- ✓ 默认风格仍是普通
- ✓ 改了原文:还显示上次的结果,提示重新分析
- 截图 p04-stale.png(1672×1091)
- ✓ 重新分析:"[normal] She go to school."

## P-05

- ✓ 分析页命中缓存:cached true,请求 0 个
- ✓ 弹框与分析页不同的字段:[]
- ✓ 弹框用的是分析页留下的缓存

## P-06

- ✓ 失败:"连不上 OpenAI:服务器返回 503"
- 截图 p06-failed.png(1672×1091)
- ✓ 重试:"[normal] He go to work."

## P-07

- ✓ 复制:"[normal] He go to work."
- ✓ 清空:"idle" String("")
- ✓ 清空后不能复制

## P-08

- 截图 p08-theme01.png(1672×1091)
- 截图 p08-theme09.png(1672×1091)
- 截图 p08-theme13.png(1672×1091)
- ✓ 切走再回来,结果还在

## G-02

- ✓ 请求记录 13 条,发往别处的:[]
