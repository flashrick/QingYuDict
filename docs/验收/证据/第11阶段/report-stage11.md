# 第 11 阶段(两个实例 + 假的 Dropbox)第 2 层检查:stage11

用时 29.4 秒。

| 编号 | 结果 |
|---|---|
| 准备 | 通过 |
| W-20 | 通过 |
| W-01 | 通过 |
| W-21 | 通过 |
| W-02 | 通过 |
| A-41 | 通过 |
| W-03 | 通过 |
| G-05 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-15 | 通过 |
| W-09 | 通过 |
| W-10 | 通过 |
| W-16 | 通过 |
| W-17 | 通过 |
| W-13 | 通过 |
| G-02 | 通过 |
| 未做 | 通过 |

## 准备

- ✓ A:options.sync = Ok(Object {"open_external": Bool(false), "activate_popups": Bool(true), "clipboard": String("system"), "online": Null, "sync": Object {"endpoints": String("http://127.0.0.1:49671"), "snapshot_ops": Number(20000), "chunk_bytes": Number(65536)}, "clock_offset_ms": Number(0), "db_fail_writes": Bool(false), "select_uia": Bool(true)})
- ✓ B:options.sync = Ok(Object {"open_external": Bool(false), "activate_popups": Bool(true), "clipboard": String("system"), "online": Null, "sync": Object {"endpoints": String("http://127.0.0.1:49671"), "snapshot_ops": Number(20000), "chunk_bytes": Number(65536)}, "clock_offset_ms": Number(0), "db_fail_writes": Bool(false), "select_uia": Bool(true)})
- ✓ C:options.sync = Ok(Object {"open_external": Bool(false), "activate_popups": Bool(true), "clipboard": String("system"), "online": Null, "sync": Object {"endpoints": String("http://127.0.0.1:49671"), "snapshot_ops": Number(20000), "chunk_bytes": Number(65536)}, "clock_offset_ms": Number(0), "db_fail_writes": Bool(false), "select_uia": Bool(true)})

## W-20

- ✓ A 启动后 sync.state = {"kind":"disconnected"}
- ✓ user_version 1 → 2;历史 300 条、次数 300 个、生词本 [("GRE", 20), ("默认生词本", 30)],升级前后相同:true
- ✓ 界面:历史 300 条、次数 300 个
- ✓ 没连接过时待上传 0

## W-01

- ✓ 授权地址 http://127.0.0.1:49671/oauth2/authorize?client_id=ip5j0igtijtxtl5&response_type=code&code_challenge=8t1ATJwhftvAS32fZswiC9UjNCW60dT4PAY7GyW8P_c&code_challenge_method=S256&token_access_type=offline
- ✓ 外部链接记录里有授权地址(测试模式下不打开)
- ✓ 连接后 {"kind":"idle"}

## W-21

- 截图 a-authorizing.png(1672×1091)
- 截图 a-bad-code.png(1672×1091)
- 截图 a-connected.png(1672×1091)
- 截图 a-remove-confirm.png(1672×1091)
- 截图 a-disconnect-confirm.png(1672×1091)
- 截图 a-account-choice.png(1672×1091)
- 截图 b-needs-reauth.png(1672×1091)

## W-02

- ✓ 空授权码:"请粘贴 Dropbox 网页上显示的授权码"
- ✓ 错的授权码:"授权码不对或已过期,请点\"重新打开授权页\"再授权一次"

## A-41

- ✓ 没在确认时 confirm 回错误:Err("POST /action/sync_disconnect: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"没有在确认断开\"}}")

## W-03

- ✓ 云端的文件:["/devices/73f23a6cdfa88425.json", "/format.json", "/log/73f23a6cdfa88425/000000000001.jsonl"]
- ✓ 合并的数字 {"local_words":50,"cloud_words":0,"merged_words":50,"merged_history":300}
- ✓ 日志里 history_put 300 条、count_bump 300 条、book_create 2 条、vocab_add 50 条

## G-05

- ✓ A 的调试状态 里没有令牌、授权码([])

## W-04

- ✓ B 合并的数字 {"local_words":30,"cloud_words":50,"merged_words":70,"merged_history":450}
- ✓ B 的当前生词本仍是 1
- ✓ 生词本 A [("GRE", 20), ("考研", 5), ("默认生词本", 45)] / B [("GRE", 20), ("考研", 5), ("默认生词本", 45)],两边相同:true
- ✓ 历史 A 450 条、B 450 条,两边相同:true
- ✓ 重叠的 50 个词取较晚的一次(前 25 个是 B 的时间,后 25 个是 A 的)
- ✓ 次数 A 450 个、B 450 个,两边相同:true;重叠的词 2 + 1 = 3:true
- ✓ A 的当前生词本仍是 1

## W-05

- ✓ A 收到 B 的生词本:["GRE", "考研", "默认生词本"]
- ✓ B 不点按钮收到:历史最前 "serendipity",生词本里有:true
- ✓ B 上 serendipity 的次数 Some(1)
- ✓ B 移除后 A 的星标:{"word":"serendipity","visible":true,"enabled":true,"on":false}
- ✓ B 收到改名:["GRE 核心", "考研", "默认生词本"]

## W-15

- ✓ B 看到 2 台设备
- ✓ 出现确认行
- ✓ B 换了编号:5e427636bf7f0971 → "4d3dfd3e12c0383c";"这台电脑曾在别的电脑上被移除,已作为新设备重新加入"

## W-09

- ✓ 访问令牌过期后自动刷新:"成功,上传 0 条、收到 0 条"
- ✓ 撤销后:{"kind":"needs_reauth","reason":"Dropbox 的授权已失效(可能在网站上撤销了),请重新连接"};标题栏 "Dropbox 同步已停止,请到 设置 · 同步 查看"

## W-10

- ✓ 429:{"kind":"waiting","retry_at_ms":1796644304152,"reason":"Dropbox 要求稍后再试,3 秒后自动重试"}
- ✓ 3 秒后自动重试成功

## W-16

- ✓ 假服务器收到撤销;凭据删了

## W-17

- ✓ 出现换账户的确认行
- ✓ 合并进第二个账户:{"local_words":70,"cloud_words":0,"merged_words":70,"merged_history":451}

## W-13

- ✓ C 的设备编号 "0e23231e2dd1c46d"(A 的 e279a335069f2567);"这份数据是从别处复制来的,已作为新设备加入同步"

## G-02

- ✓ 假服务器收到 173 个请求(都在 127.0.0.1)

## 未做

- W-06 ~ W-08、W-11、W-12、W-14、W-18、W-19、W-22 在本轮的检查程序里还没有写;第 1 层有对应的引擎测试
