# 第 9 阶段第 2 层检查:folder

用时 12.4 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| T-01 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-06 | 通过 |
| T-02 | 通过 |
| W-07 | 通过 |
| A-03 | 通过 |
| A-04 | 通过 |

## W-01

- ✓ folder_scan.last:{"path":"D:\\Program Files\\pack_en\\content","found":7,"added":7,"already":0,"unreadable":0,"links":0,"truncated":false,"too_many":false,"error":null,"ms":1.5168}
- ✓ 顺序:["21世纪英汉汉英双向词典.mdx", "coca frequency 60000\\coca frequency 60000.mdx", "collins,collins thesaurus,darkdickens.mdx", "ldoce 5++ v2.15\\ldoce5++ v 2-15.mdx", "use the right word.mdx", "朗文当代反向词典（第5版汉英 同义词反查）\\朗文当代高级英语辞典（第5版_汉英+同义词反查）.mdx", "牛津高阶反向词典（第9版反查 汉英 同义词 例句）\\牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx"]
- ✓ Bing 排在最后:["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "d:\\program files\\pack_en\\content\\coca frequency 60000\\coca frequency 60000.mdx", "d:\\program files\\pack_en\\content\\collins,collins thesaurus,darkdickens.mdx", "d:\\program files\\pack_en\\content\\ldoce 5++ v2.15\\ldoce5++ v 2-15.mdx", "d:\\program files\\pack_en\\content\\use the right word.mdx", "d:\\program files\\pack_en\\content\\朗文当代反向词典（第5版汉英 同义词反查）\\朗文当代高级英语辞典（第5版_汉英+同义词反查）.mdx", "d:\\program files\\pack_en\\content\\牛津高阶反向词典（第9版反查 汉英 同义词 例句）\\牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）.mdx", "online"]
- ✓ 7 本都已启用、ready:Some(7)
- ✓ 状态栏:从文件夹添加了 7 本词典
- ✓ settings.toml 里 7 条本地 + 1 条 Bing

## T-01

- 扫描词典根目录 1.5168 毫秒

## W-02

- ✓ 再做一次:{"path":"D:\\Program Files\\pack_en\\content","found":7,"added":0,"already":7,"unreadable":0,"links":0,"truncated":false,"too_many":false,"error":null,"ms":1.5549}
- ✓ 状态栏:文件夹里的 7 本词典都已在列表里
- ✓ settings.saves 不变

## W-03

- ✓ 合成目录树:{"path":"E:\\tmp\\qingyu-tests\\39376-stage9-folder\\tree","found":3,"added":3,"already":0,"unreadable":0,"links":1,"truncated":true,"too_many":false,"error":null,"ms":0.748}
- ✓ 目录联接计为 links:1
- 读不了的子文件夹(icacls)没有在这里做,由 A-07 的假文件系统覆盖
- ✓ 按相对路径排序:["a.mdx", "dir.mdx\\c.mdx", "sub\\b.mdx"]
- ✓ 状态栏:从文件夹添加了 3 本词典;文件夹太大或层级太深,只查看了一部分;1 本词典打不开,详见设置

## W-04

- ✓ E:\tmp\qingyu-tests\39376-stage9-folder\empty:文件夹里没有找到 .mdx 词典;1 本词典打不开,详见设置
- ✓ E:\tmp\qingyu-tests\39376-stage9-folder\nomdx:文件夹里没有找到 .mdx 词典;1 本词典打不开,详见设置
- ✓ E:\tmp\qingyu-tests\39376-stage9-folder\不存在:找不到这个文件夹;1 本词典打不开,详见设置
- ✓ E:\tmp\qingyu-tests\39376-stage9-folder\tree\a.mdx:这不是一个文件夹;1 本词典打不开,详见设置

## W-05

- ✓ 101 本:文件夹里有 101 本新词典,一次最多添加 100 本,请选择小一些的文件夹;1 本词典打不开,详见设置
- ✓ 100 本全部添加:{"path":"E:\\tmp\\qingyu-tests\\39376-stage9-folder\\hundred","found":100,"added":100,"already":0,"unreadable":0,"links":0,"truncated":false,"too_many":false,"error":null,"ms":2.0986999999999996}

## W-06

- ✓ 扫描中 busy.folder_scan 为真
- ✓ 扫描中再调用:Err("POST /action/add_dict_folder: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"正在查找另一个文件夹\"}}")

## T-02

- 2 万个文件的目录树扫描 625.2109 毫秒;期间状态往返最长 20 毫秒

## W-07

- ✓ settings-dicts.png:51 种以上颜色

## A-03

- ✓ 词典根目录前后一致:[]

## A-04

- 没有验证:用户自己的 qingyu.exe 正在运行,用户数据目录的比对跳过
