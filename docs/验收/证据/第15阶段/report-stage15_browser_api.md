# 第 15 阶段第 2 层检查:stage15_browser_api

用时 14.7 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| W-13 | 通过 |
| W-07 | 通过 |
| W-08 | 通过 |
| W-09 | 通过 |
| W-15 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-12 | 通过 |

## W-01

- ✓ 关着:{"enabled":false,"running":false,"port":null,"token":null,"error":null,"calls":0,"by_op":{},"snapshots":0,"last":null,"rev":3,"extension_dir":"\\\\?\\C:\\qy-map\\E\\workspace\\www\\QingYuDict\\.claude\\worktrees\\chrome-dictionary-plugin-3e39b6\\chrome-extension"}
- ✓ 打开后监听 127.0.0.1:55076 ,连接码 64 位

## W-02

- ✓ 200 {"app":"QingYuDict","version":"0.4.0","rev":3,"loaded":true,"current":{"id":1,"name":"默认生词本"},"books":[{"id":1,"name":"默认生词本","count":0}],"select":{"double":false,"drag":false,"excluded":[]},"select_rev":1}

## W-03

- ✓ 200 {"word":"study","added":true,"book":{"id":1,"name":"默认生词本"}}
- ✓ 词表 {"rev":4,"words":["study"]}
- ✓ 程序里的生词本:[{"id":1,"name":"默认生词本","count":1,"current":true,"can_delete":false}]
- ✓ 再加一次:{"word":"study","added":false,"book":{"id":1,"name":"默认生词本"}}
- ✓ 词组:200 {"word":"give up","added":true,"book":{"id":1,"name":"默认生词本"}}

## W-04

- ✓ 200 {"rev":5,"bases":{"studies":["study"],"Studied":["study"],"gave":["give"]}}

## W-05

- ✓ 200 {"word":"study","books":[{"id":1,"name":"默认生词本"}],"count":0}

## W-06

- ✓ 200 {"shown":true};框:origin="browser" focus="noactivate" tabs=[{"key":0,"title":"LDOCE5++ En-Cn V2.15","loading":false},{"key":1,"title":"牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）","loading":false},{"key":2,"title":"21世纪英汉汉英双向词典","loading":false}]
- ✓ {"shown":false,"reason":"no_letter"}

## W-13

- ✓ 框开着 mouse_hook=true;框关后卸掉:true

## W-07

- ✓ 双击来源先弹(之前 0 个框),扩展 {"shown":false,"reason":"duplicate"},mouse 的框 1 个,deduped=1
- ✓ 过了 1.5 秒再查:{"shown":true}

## W-08

- ✓ 200 {"removed":1};rev 5 → 6;{"rev":6,"words":["give up"]}

## W-09

- ✓ rev 6 → 7;{"rev":7,"words":["ephemeral","give up"]}

## W-15

- ✓ status 里的取词设置:{"double":false,"drag":false,"excluded":[]} rev 3
- ✓ 没变化时到点回:{"changed":false,"rev":7,"select_rev":3,"select":{"double":false,"drag":false,"excluded":[]}}
- ✓ wait 挂着时 status 用了 1.9075ms
- ✓ 取消星标后 44.516ms 回:200 {"changed":true,"rev":8,"select_rev":3,"select":{"double":false,"drag":false,"excluded":[]}}
- ✓ 打开双击取词后 26.0579ms 回:200 {"changed":true,"rev":8,"select_rev":4,"select":{"double":true,"drag":false,"excluded":[]}}

## W-10

- ✓ 无连接码 401、错的 401、网页来源 403 / 403

## W-11

- ✓ 端口 127.0.0.1:55076 → 127.0.0.1:55076,旧的 401,新的 200

## W-12

- ✓ 关掉后 2 秒内端口 55076 释放
