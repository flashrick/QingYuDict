# 第 14 阶段第 2 层检查:settings

用时 12.2 秒。

| 编号 | 结果 |
|---|---|
| B-01 | 通过 |
| B-02 | 通过 |
| B-03 | 通过 |
| B-04 | 通过 |
| B-05 | 通过 |
| G-02 | 通过 |
| A-04 | 通过 |

## B-01

- ✓ alt_cc true 钩子 true keys null registered false style "normal" active null 家数 5
- 截图 b01-settings-empty.png(1672×1091)
- ✓ 关掉 Alt+C+C:钩子停,设置文件写 alt_cc = false
- ✓ 再打开:钩子起来,设置文件里不再写 alt_cc

## B-02

- ✓ 设 ctrl-alt-j:keys "ctrl-alt-j" registered true
- ✓ 设成取词组合键用着的 ctrl-alt-k:Some("POST /action/shortcut_set: HTTP 409 {\"error\":{\"code\":\"conflict\",\"message\":\"已用于「取词组合键」\",\"conflict\":\"capture_hotkey\"}}");keys 仍是 "ctrl-alt-j"
- ✓ 清空后不再注册
- 被别的程序占用的组合(沙盒里先用 RegisterHotKey 占住)未做,见报告的未验证项

## B-03

- ✓ 保存 OpenAI:has_key true usable true active "openai"
- ✓ settings.toml 里没有密钥,只有 provider
- ✓ 测试:"passed"
- ✓ 测试发的是 i has went to school yesterday

## B-04

- ✓ 保存 DeepSeek 后仍用 OpenAI
- ✓ 使用这家 → DeepSeek
- ✓ 清空 DeepSeek 的密钥 → 退回 "openai"

## B-05

- ✓ 只填密钥:不能用,使用这家被拒
- ✓ 填了地址和模型:能用、已选用
- ✓ 请求路径 Some("/custom/chat/completions"),结果 "[normal] custom check"
- 截图 b05-settings-filled.png(1672×1091)

## G-02

- ✓ 请求记录 3 条,发往别处的:[]

## A-04

- ✓ 凭据管理器里 QingYuDict/ 开头的凭据前后一致(0 条:Ok([]))
- ✓ C:\Users\WDAGUtilityAccount\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\WDAGUtilityAccount\AppData\Local\QingYuDict(0 项)前后一致
- ✓ E:\workspace\www\QingYuDict\build\debug\qingyu.exe.WebView2(0 项)前后一致
