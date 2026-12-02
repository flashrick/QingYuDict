# 第 5 阶段第 2 层检查:dict-management

用时 34.1 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-14 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| W-07 | 通过 |
| W-08 | 通过 |
| W-15 | 通过 |
| W-16 | 通过 |
| W-17 | 通过 |
| W-19 | 通过 |
| W-13 | 通过 |
| W-09 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |

## W-01

- 启动到全部打开 1.3 秒
- ✓ 状态里的顺序与设置一致,Bing 在最后:["d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx", "online:bing"]
- ✓ 配置里没有的 Bing 排在最后、未启用:Some(Object {"slot": Number(6), "key": Null, "name": String("Bing 词典"), "path": Null, "kind": String("online"), "enabled": Bool(false), "can_enable": Bool(true), "invert_dark": Bool(false), "state": String("ready"), "description": String("依赖网页结构,可能失效 · 开启后,查的词会发送给这个网站"), "progress": Null, "progress_updates": Number(0), "started_ms": Null, "ready_ms": Null, "error": Null, "error_kind": Null, "error_detail": Null, "entries": Null, "has_mdd": Bool(false)})
- ✓ L、O、C 为 ready
- ✓ L 带 MDD、C 不带
- ✓ 不存在的、3.0 版的为 failed
- ✓ 标题栏状态:"2 本词典打不开,详见设置"
- ✓ settings.persist 为真

## W-02

- ✓ L 的进度上报 75 次(不少于 20)
- ✓ O、C 直接用已有索引,不上报进度:0 0
- ✓ O、C 早于 L 打开完成(排在前面的 L 建索引时,后面的不用等):L Some(4623.195100000001),O Some(3474.1164),C Some(3474.3946)
- ✓ L 的索引写在 E:\tmp\qingyu-tests\35900-stage5-main\cache\index:2 → 4 个文件

## W-03

- ✓ d:\program files\pack_en\content\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx:28.3 万词条 · 含资源文件
- ✓ d:\program files\pack_en\content\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx can_enable = true
- ✓ d:\program files\pack_en\content\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx:27.0 万词条
- ✓ d:\program files\pack_en\content\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx can_enable = true
- ✓ d:\program files\pack_en\content\21世纪英汉汉英双向词典.mdx:20.6 万词条
- ✓ d:\program files\pack_en\content\21世纪英汉汉英双向词典.mdx can_enable = true
- ✓ e:\tmp\qingyu-tests\35900-stage5-main\bad\缺失.mdx:找不到词典文件,可能已被移动或删除
- ✓ e:\tmp\qingyu-tests\35900-stage5-main\bad\缺失.mdx can_enable = false
- ✓ e:\tmp\qingyu-tests\35900-stage5-main\bad\v3.mdx:不支持的词典格式(3.0 版)
- ✓ e:\tmp\qingyu-tests\35900-stage5-main\bad\v3.mdx can_enable = false
- ✓ online:bing:依赖网页结构,可能失效 · 开启后,查的词会发送给这个网站
- ✓ online:bing can_enable = true
- ✓ 打不开的词典不能启用:Err("POST /action/set_dict_enabled: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"这本词典还没打开或打不开,不能启用\"}}")

## W-14

- ✓ 上限 Some(268435456)(256 MB)
- ✓ 连续查 20 个词后用了 9653196 字节

## W-04

- ✓ 加入 6 个坏文件:{"ok":true,"query":21,"added":6,"skipped":0}
- ✓ 缺失.mdx:Some((String("not_found"), String("找不到词典文件,可能已被移动或删除"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx: 读取文件失败: The system cannot find the file specified. (os error 2)")))(应为 not_found)
- ✓ 文件夹.mdx:Some((String("is_directory"), String("这是一个文件夹,不是词典文件"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\文件夹.mdx 是一个文件夹")))(应为 is_directory)
- ✓ 空.mdx:Some((String("bad_format"), String("词典文件已损坏,或不是 MDX 格式"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\空.mdx: 文件格式错误: 数据意外结束")))(应为 bad_format)
- ✓ 乱码.mdx:Some((String("bad_format"), String("词典文件已损坏,或不是 MDX 格式"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\乱码.mdx: 文件格式错误: 数据意外结束")))(应为 bad_format)
- ✓ v3.mdx:Some((String("unsupported_version"), String("不支持的词典格式(3.0 版)"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx: 不支持的词典格式版本 3.0(目前支持 1.x 和 2.0)")))(应为 unsupported_version)
- ✓ 注册码.mdx:Some((String("needs_regcode"), String("需要注册码的加密词典,暂不支持"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\注册码.mdx: 这本词典需要注册码才能读取,暂不支持")))(应为 needs_regcode)
- ✓ 坏资源.mdx:Some((String("bad_format"), String("资源文件 坏资源.mdd:词典文件已损坏,或不是 MDX 格式"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\坏资源.mdd: 文件格式错误: 数据意外结束")))(应为 bad_format)
- ✓ 被占用.mdx:Some((String("in_use"), String("词典文件正被其他程序占用"), String("E:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\被占用.mdx: 读取文件失败: The process cannot access the file because it is being used by another process. (os error 32)")))(应为 in_use)

## W-05

- ✓ O 停用后 enabled 假、key 为 null
- ✓ L、C 重新编号:[0, 1]
- ✓ settings.toml 里 O 的 enabled = false
- ✓ 自动重查,页面有 2 个框架 [0, 1],与状态里的编号 [0, 1] 一致
- ✓ 再启用:3 个框架 [0, 1, 2]

## W-06

- ✓ C 移到第 0 位:状态 ["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx", "online:bing"] 与 settings.toml ["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx", "online:bing"] 一致
- ✓ C 移到第 0 位:页面框架 [0, 1, 2] 与状态 [0, 1, 2] 一致
- ✓ C 在最前
- ✓ Bing 移到 L 后面:状态 ["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "online:bing", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx"] 与 settings.toml ["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "online:bing", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx"] 一致
- ✓ Bing 移到 L 后面:页面框架 [0, 1, 2] 与状态 [0, 1, 2] 一致
- ✓ Bing 在第 2 位:["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "online:bing", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）/牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx"]
- ✓ Bing 写成 online = "bing"、没有 path
- ✓ 两次移动保存两次:9 → 11
- ✓ 移到原位置不保存:11 → 11
- ✓ to 越界回 400:Err("POST /action/move_dict: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"位置超出范围:共 6 本词典,位置从 0 到 5\"}}")

## W-07

- ✓ 状态里没有 O
- ✓ settings.toml 里没有 O
- ✓ 词典文件还在
- ✓ 索引不删:5 个文件
- ✓ 移除 Bing 回 409:Err("POST /action/remove_dict: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"在线词典不能移除,只能停用\"}}")
- ✓ K 正在打开:Some(String("loading"))
- ✓ K 打开完成后没有重新出现
- ✓ 没有报错:"2 本词典打不开,详见设置"

## W-08

- ✓ 添加 2、跳过 3:{"ok":true,"query":43,"added":2,"skipped":3}
- ✓ 状态栏:"跳过了 3 个文件(不是 .mdx,或已在列表里);正在加载词典,还剩 1 本"
- ✓ 新槽位排在最后:["d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "online:bing", "d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx", "d:\\program files\\pack_en\\content\\collins,collins thesaurus,darkdickens.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\合成.mdx"]
- ✓ D:\Program Files\pack_en\content\collins,Collins Thesaurus,darkdickens.mdx 已启用、ready
- ✓ E:\tmp\qingyu-tests\35900-stage5-main\bad\合成.MDX 已启用、ready
- ✓ settings.toml 随之更新:["d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx", "online:bing", "d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx", "d:\\program files\\pack_en\\content\\collins,collins thesaurus,darkdickens.mdx", "e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\合成.mdx"]

## W-15

- ✓ 深色的主题:[4, 8, 10]
- ✓ settings.toml 里 theme = 4

## W-16

- ✓ 间隔 700:状态和文件
- ✓ 打开:capture {"enabled":true,"interval_ms":700,"hook":true} 托盘菜单勾选 Some(Bool(true))
- ✓ 关闭:capture {"enabled":false,"interval_ms":700,"hook":false} 托盘菜单勾选 Some(Bool(false))
- ✓ 间隔 50 回 400:Err("POST /action/set_capture: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"interval_ms 应为 300 到 1000 的整数\"}}")

## W-17

- ✓ 状态里 L 的 invert_dark 为真
- ✓ settings.toml 里 L 那一条 invert_dark = true
- ✓ 主题 04:L 框架 html 和图片的 filter ["invert(1) hue-rotate(180deg)","invert(1) hue-rotate(180deg)"]
- ✓ d:\program files\pack_en\content\21世纪英汉汉英双向词典.mdx 没开反色:filter ["none",null]
- ✓ d:\program files\pack_en\content\collins,collins thesaurus,darkdickens.mdx 没开反色:filter null
- ✓ e:\tmp\qingyu-tests\35900-stage5-main\bad\合成.mdx 没开反色:filter null
- ✓ 换到主题 09:L 的 filter ["none","none"]
- ✓ 换回 04:又反色 ["invert(1) hue-rotate(180deg)","invert(1) hue-rotate(180deg)"]
- ✓ 取词框里 L 的 filter ["invert(1) hue-rotate(180deg)",null]
- ✓ Bing 不能反色:Err("POST /action/set_dict_invert: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"在线词典随主题变色,没有反色选项\"}}")

## W-19

- ✓ 主题 09 设置 · dicts:1672×1091,51 种颜色
- ✓ 主题 09 设置 · translate:1672×1091,51 种颜色
- ✓ 主题 09 设置 · appearance:1672×1091,51 种颜色
- ✓ 主题 09 设置 · capture:1672×1091,51 种颜色
- ✓ 主题 09 设置 · developer:1672×1091,51 种颜色
- ✓ 主题 04 设置 · dicts:1672×1091,51 种颜色
- ✓ 主题 04 设置 · translate:1672×1091,51 种颜色
- ✓ 主题 04 设置 · appearance:1672×1091,51 种颜色
- ✓ 主题 04 设置 · capture:1672×1091,51 种颜色
- ✓ 主题 04 设置 · developer:1672×1091,51 种颜色
- ✓ 主题 17 设置 · dicts:1672×1091,51 种颜色
- ✓ 主题 17 设置 · translate:1672×1091,51 种颜色
- ✓ 主题 17 设置 · appearance:1672×1091,51 种颜色
- ✓ 主题 17 设置 · capture:1672×1091,51 种颜色
- ✓ 主题 17 设置 · developer:1672×1091,51 种颜色

## W-13

- ✓ 连续 30 次启用 / 停用,每次读到的文件都完整且与状态一致(不一致的:[])
- ✓ 结束后没有 .tmp
- ✓ 状态栏 "设置没有保存:读写配置文件失败: Access is denied. (os error 5);跳过了 3 个文件(不是 .mdx,或已在列表里);2 本词典打不开,详见设置",last_save_error "读写配置文件失败: Access is denied. (os error 5)"
- ✓ 程序照常工作
- ✓ 换回文件后保存成功,错误清掉

## W-09

- ✓ 退出前 {"order":["d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx","online:bing","d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx","d:\\program files\\pack_en\\content\\collins,collins thesaurus,darkdickens.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\合成.mdx"],"enabled":[true,false,true,true,true,true,true],"invert":[true,false,false,false,false,false,false],"theme":4,"capture":[false,400]}
  重启后 {"order":["d:\\program files\\pack_en\\content\\ldoce 5++ v2.15/ldoce5++ v 2-15.mdx","online:bing","d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\缺失.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\v3.mdx","d:\\program files\\pack_en\\content\\collins,collins thesaurus,darkdickens.mdx","e:\\tmp\\qingyu-tests\\35900-stage5-main\\bad\\合成.mdx"],"enabled":[true,false,true,true,true,true,true],"invert":[true,false,false,false,false,false,false],"theme":4,"capture":[false,400]}
- ✓ 目录里没有 settings.toml.tmp

## A-03

- ✓ 词典目录 78 项前后一致 []

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(390 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致
