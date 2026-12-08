# 第 12 阶段第 2 层检查:flow

用时 20.5 秒。

| 编号 | 结果 |
|---|---|
| W-07 | 通过 |
| W-18 | 通过 |
| W-04 | 通过 |
| W-04b | 通过 |
| W-08 | 通过 |
| W-09 | 通过 |
| W-10 | 通过 |
| W-06 | 通过 |
| W-12 | 通过 |
| W-13 | 通过 |
| G-02 | 通过 |

## W-07

- ✓ 没有引擎:"no_engine"
- ✓ Ctrl+Enter 不发请求
- ✓ 填了密钥:"idle"

## W-18

- 截图 w07-no-engine.png(1672×1091)
- 截图 w04-done.png(1672×1091)
- 截图 w08-over-limit.png(1672×1091)
- 截图 w13-loading.png(1672×1091)

## W-04

- ✓ Azure 翻译,to=zh-Hans,不带 from:"done" Some([("api-version", "3.0"), ("to", "zh-Hans")])
- ✓ 请求记录的来源是 main:translate
- ✓ 点 Google 发一个请求;点回 Azure 不再发
- ✓ 复制译文:{"mode":"memory","writes":1,"last":"azure:The quick brown fox jumps over the lazy dog."}
- ✓ 方向提示 "中文 → 英文"
- ✓ 中文原文译成英文

## W-04b

- ✓ 默认两边都是自动识别
- ✓ from=en&to=zh-Hans
- ✓ 选成相同:原文回到自动识别,语言已修改:"auto" "en" "lang"
- ✓ Tokyo 东京 is the capital of Japan → 译成中文
- ✓ 提示 "英文 → 中文" 分数 {"zh":20,"en":90}
- ✓ I also moved the dropdown arrow after the language name, added unit tests for the "去翻译" page and its message, and updated the architecture, feature and design docs. → to=zh-Hans
- ✓ 我昨天用 Visual Studio Code 写了一个 Rust 程序 → to=en
- ✓ 切页后选择不变

## W-08

- ✓ 5000 字可以翻译
- ✓ 5001 字不能翻译:"超过 5000 字,请分段翻译" "5001 / 5000"
- ✓ 超过字数时 Ctrl+Enter 不发请求
- ✓ 只有空白时按钮不可用,没有提示文字

## W-09

- ✓ 回车换行、不发请求:String("\n第一段")
- ✓ Ctrl+Enter 翻译,换行保留:[{"Text":"第一段\n\n第二段"}]
- ✓ Ctrl+Enter 没有插入换行

## W-10

- ✓ 原文已修改,译文仍显示
- ✓ 点 DeepL 翻的是修改前的原文
- ✓ 重新翻译后不再提示

## W-06

- ✓ bad-azure-key:"微软翻译(Azure) 的密钥无效,请检查后重新填写" String("settings")
- 截图 w06-bad-azure-key.png(1672×1091)
- ✓ quota-azure-key:"微软翻译(Azure) 的额度已用完。可以在上方换一个引擎" Null
- 截图 w06-quota-azure-key.png(1672×1091)
- ✓ down-azure-key:"连不上 微软翻译(Azure):服务器返回 503" String("retry")
- 截图 w06-down-azure-key.png(1672×1091)
- ✓ junk-azure-key:"微软翻译(Azure) 返回的内容无法识别" Null
- 截图 w06-junk-azure-key.png(1672×1091)
- ✓ 去设置 → 设置 · 翻译引擎
- ✓ 返回时回到翻译页
- ✓ 内容还在

## W-12

- ✓ 停用 Azure:选中 Google、结果清空、不自动翻译:2001 "idle"

## W-13

- ✓ 正在翻译:"loading" Some(Bool(true))
- ✓ 按钮加载中
- ✓ 加载中按 Ctrl+Enter 不发新请求
- ✓ 切走再切回,结果照常显示,按钮恢复
- ✓ 先提交的结果丢弃:"google:second"

## G-02

- ✓ 地址都在 127.0.0.1:true;拦外部请求:true;记录 21 条,发往别处的:[];假服务器收到 12 个
