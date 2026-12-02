# 第 4 阶段第 2 层检查:test-mode

用时 11.9 秒。

| 编号 | 结果 |
|---|---|
| W-01 | 通过 |
| W-18 | 通过 |
| W-02 | 通过 |
| W-03 | 通过 |
| W-04 | 通过 |
| W-06 | 通过 |
| W-09 | 通过 |
| W-13 | 通过 |
| W-12 | 通过 |
| W-07 | 通过 |
| W-08 | 通过 |
| W-05 | 通过 |
| W-10 | 通过 |
| W-11 | 通过 |
| W-14 | 通过 |
| W-16 | 通过 |
| W-15 | 通过 |
| A-04 | 通过 |

## W-01

- ✓ 本地词典 3 本
- ✓ 0 号 LDOCE5++ En-Cn V2.15:"ready"
- ✓ 1 号 牛津高阶英汉双解词典（第9版 汉英+同义词+例句反查）:"ready"
- ✓ 2 号 21世纪英汉汉英双向词典:"ready"
- ✓ 当前页面编号 0
- ✓ 外壳地址 "/page/0"
- ✓ 提示页显示"输入单词开始查询"

## W-18

- ✓ data_dirs.config = "E:\\tmp\\qingyu-tests\\31208-stage4-test\\config"
- ✓ data_dirs.cache = "E:\\tmp\\qingyu-tests\\31208-stage4-test\\cache"
- ✓ data_dirs.index = "E:\\tmp\\qingyu-tests\\31208-stage4-test\\cache\\index"
- ✓ data_dirs.webview = "E:\\tmp\\qingyu-tests\\31208-stage4-test\\cache\\webview"
- ✓ 状态里 test_mode 为真
- ✓ 设置在测试目录里:E:\tmp\qingyu-tests\31208-stage4-test\config\settings.toml
- ✓ 索引在测试目录里:E:\tmp\qingyu-tests\31208-stage4-test\cache\index
- ✓ WebView2 数据在测试目录里:E:\tmp\qingyu-tests\31208-stage4-test\cache\webview\EBWebView
- ✓ 可执行文件旁的 E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2 没有新出现或改动(原来存在)

## W-02

- ✓ 候选词 79 个
- ✓ 前 30 条与 Library::suggest("appl", 30) 相同(前 5 条 ["applaud", "applaudable", "applaudably", "applauded", "applauder"])

## W-03

- ✓ 框架顺序 [0, 1, 2],词典顺序 [0, 1, 2]
- ✓ 0 号框架有内容(12154 个字符)
- ✓ 0 号框架高 6919,内容高 6919,可视高 6919
- ✓ 1 号框架有内容(4484 个字符)
- ✓ 1 号框架高 3763,内容高 3763,可视高 3763
- ✓ 2 号框架有内容(43 个字符)
- ✓ 2 号框架高 135,内容高 135,可视高 135
- went 的查询编号 1

## W-04

- ✓ 朗文框架里 LM5style.css 的规则数 476
- ✓ 朗文框架里有 .HWD 元素
- ✓ .HWD 的计算样式与牛津框架里的同名元素不同:朗文 {"color":"rgb(255, 0, 0)","font-weight":"700","font-size":"25.6px","font-family":"arial, helvetica, sans-serif","background-color":"rgba(0, 0, 0, 0)","display":"inline","text-transform":"none"},对照 {"color":"rgb(0, 0, 0)","font-weight":"400","font-size":"16px","font-family":"\"Times New Roman\"","background-color":"rgba(0, 0, 0, 0)","display":"inline","text-transform":"none"}
- /res/ 请求 179 个,其中非 200 的 174 个(去重后 3 个)
- 例外(MDD 里没有):/res/0/LM5pp_config.ini
- 例外(MDD 里没有):/res/0/LM5style_switch.css
- 例外(MDD 里没有):/res/1/hytycfc.css

## W-06

- ✓ 0 号框架的资源样式表 6 个,来自别的词典的 []
- ✓ 1 号框架的资源样式表 50 个,来自别的词典的 []
- ✓ 2 号框架的资源样式表 0 个,来自别的词典的 []
- ✓ 朗文的资源样式表只在朗文框架里(6 个)
- ✓ 外壳页面没有词典的样式表
- ✓ 外壳的主题变量 --accent = "#3B6CF6"

## W-09

- 0 号:没有提示
- ✓ 朗文(直接查到)那一段没有提示
- 1 号:went 是 go 的变形
- ✓ 牛津那一段显示"went 是 go 的变形"
- 2 号:没有提示

## W-13

- 点击了 "sound://media/english/ameProns/ld41went.mp3"
- ✓ 请求 "/res/0/media/english/ameProns/ld41went.mp3" 回复 200 "audio/mpeg",2508 字节

## W-12

- 抽查的朗文、牛津、21 世纪词条里没有 http 链接,所以在朗文框架里临时放一个链接再点击
- ✓ 外壳和框架的地址没变:["http://dict.localhost/page/1","http://dict.localhost/entry/1/0"]
- ✓ external_links 里有 https://example.com/qy-w12:["https://example.com/qy-w12"]
- ✓ 测试时只记录,不打开浏览器

## W-07

- 点击了 "entry://past"
- ✓ 当前词变成 past
- ✓ 历史记录 1 → 2 条
- ✓ 后退回到 went

## W-08

- ✓ 脚本选中 travel 并派发双击后,当前词变成 travel

## W-05

- ✓ 朗文的 apple 词条里有 1 张图片
- ✓ 图片 data:image/jpeg;base64,/9j/4AAQSkZJRgABA… 自然宽度 400

## W-10

- ✓ 拼写建议 ["receive","relieve","believe","recede","recipe","recite","relieved","relive","reprieve","retrieve","revive","reliever"]
- ✓ 点击后当前词是 receive,显示 3 本词典的词条

## W-11

- ✓ 查完 3 个词:当前 "cherry",可后退 true,可前进 false
- ✓ back → banana:可后退 true,可前进 true(历史位置 6)
- ✓ back → apple:可后退 true,可前进 true(历史位置 5)
- ✓ forward → banana:可后退 true,可前进 true(历史位置 6)
- 按钮状态读的是绘制标题栏按钮时用的同一个函数(Nav::can_go);标题栏截图 w11-*.png 作为旁证

## W-14

- ✓ 换主题前,外壳的变量与 9 号主题一致
- ✓ 换成 11 号后 22 个变量与 Theme::preset(11) 一致 []
- ✓ 变量确实变了
- ✓ 进程号没变(29276)

## W-16

- ✓ 状态里有 /window/outer/width
- ✓ 状态里有 /window/content/width
- ✓ 状态里有 /window/scale
- ✓ 状态里有 /search/text
- ✓ 状态里有 /candidates/items
- ✓ 状态里有 /current/word
- ✓ 状态里有 /history/index
- ✓ 状态里有 /dicts/0/state
- ✓ 状态里有 /timings
- ✓ 状态里有 /memory
- ✓ 截图 1672×1091,window.outer 1672×1091
- ✓ 整张截图 26102 种颜色
- ✓ 词条区(461,210)-(1616,1035)有 24525 种颜色
- window.outer 含看不见的缩放边框(150% 时左、右、下各 11 像素,截图里是黑色),所以颜色检查只看词条区

## W-15

- ✓ 外壳和内置脚本的报错 0 条
- 词典自带脚本的报错 0 条(不算不通过)

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(12 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致
