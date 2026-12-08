# 第 14 阶段第 2 层检查:popup

用时 32.3 秒。

| 编号 | 结果 |
|---|---|
| B-06 | 通过 |
| B-07 | 通过 |
| T | 通过 |
| B-08 | 通过 |
| B-11 | 通过 |
| B-12 | 通过 |
| C-01 | 通过 |
| B-18 | 通过 |
| B-13 | 通过 |
| B-09 | 通过 |
| B-10 | 通过 |
| E-01 | 通过 |
| B-14 | 通过 |
| G-02 | 通过 |

## B-06

- ✓ 没有服务:"failed" "还没有可用的 AI 服务。请在设置里填写密钥并选用一家"
- 截图 b06-no-service.png(862×821)
- ✓ 去设置 → "settings/ai",弹框已关

## B-07

- ✓ last:{"outcome":"popup","method":"fake","chars":14,"ms":0.0}
- ✓ 结果:"[normal] I has a apple."
- ✓ 标出的改动:"[+[normal]] I has a apple."
- ✓ 译文:"azure:[normal] I has a apple."
- ✓ 讲解:{"changes":1,"grammar_chars":12}
- ✓ 改句 1 次、讲解 1 次、翻译 1 次
- ✓ 请求记录:["ai/openai@ai", "azure@ai", "ai/openai/explain@ai"]
- 截图 b07-done.png(862×821)
- ✓ 鼠标停在应用上:显示 Enter
- 截图 b07-hover-enter.png(862×821)

## T

- ai_trigger → 弹框出现 339 毫秒(含调试接口往返)

## B-08

- ✓ 书面:"[formal] I has a apple."
- ✓ 换回普通不重发:改句请求 1 → 1
- ✓ 默认风格仍是普通

## B-11

- ✓ 剪贴板 "[normal] I has a apple.",写了 2 次;框还开着 true

## B-12

- ✓ 应用:剪贴板 String("  [normal] I has a apple.\r\n"),applied +1,框已关
- ✓ 正在修改时回车:框不关、不应用

## C-01

- ✓ 缓存命中:cached true,请求 0 个
- 截图 c01-cached.png(862×821)
- ✓ 重新生成:重新请求,不再标本地缓存
- ✓ 缓存条数:{"correct":2,"zh":2}
- ✓ C:\Users\WDAGUtilityAccount\AppData\Local\Temp\qingyu-tests\6232-stage14-popup\cache\ai-cache.json 在测试目录,存了结果,没有单独存原文

## B-18

- 截图 b18-loading.png(862×821)
- 截图 b18-failed.png(862×821)

## B-13

- ✓ Esc 关闭

## B-09

- ✓ "failed" "连不上 OpenAI:服务器返回 503" 重试 true
- ✓ 重试后:"[normal] He go to school."

## B-10

- ✓ bad-1:"OpenAI 的密钥无效,请检查后重新填写" 去设置 true 重试 false
- ✓ quota-1:"OpenAI 的额度或余额已用完" 去设置 true 重试 false
- ✓ rate-1:"连不上 OpenAI:请求太频繁,稍后再试" 去设置 false 重试 true
- ✓ reject-1:"OpenAI 拒绝了请求:The model `x` does not exist" 去设置 true 重试 false
- ✓ empty-1:"OpenAI 返回的内容无法识别" 去设置 false 重试 true
- ✓ busy-1:"连不上 Claude(Anthropic):服务器繁忙,稍后再试" 去设置 false 重试 true
- ✓ 外层引号去掉:"[normal] Quoted one."

## E-01

- ✓ 讲解:{"failed":"讲解没有拿到:连不上 OpenAI:服务器返回 503"}
- ✓ 重试讲解:再发一次

## B-14

- ✓ 没拿到:{"outcome":"ignored","why":"no_text","ms":0.0} "没有拿到选中的文字。先选中一段英文再按快捷键"
- ✓ 说明框自动关(4013 毫秒)
- ✓ 没有字母:"选中的文字里没有字母"
- ✓ 自动关
- ✓ 超长:"选中的文字超过 5000 字,请分几次改",没有请求
- ✓ 超长的说明框不自动关
- ✓ 在本程序窗口里按:不开框

## G-02

- ✓ 请求记录 27 条,发往别处的:[]
