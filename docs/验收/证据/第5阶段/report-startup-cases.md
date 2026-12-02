# 第 5 阶段第 2 层检查:startup-cases

用时 23.3 秒。

| 编号 | 结果 |
|---|---|
| W-10 | 通过 |
| W-11 | 通过 |
| W-12 | 通过 |
| W-18 | 通过 |
| W-04 | 通过 |
| A-04 | 通过 |

## W-10

- ✓ 坏的设置文件:程序照常启动,没有退出
- ✓ 运行中 settings.toml 逐字节不变
- ✓ 调试接口没有打开(默认设置里是关的)
- 状态栏的提示、改动后不写回:见 M-11
- ✓ 退出后 settings.toml 逐字节不变

## W-11

- ✓ 主题 9
- ✓ 间隔 300
- ✓ C 只有一个槽位(1)
- ✓ 状态栏:"设置里有 3 处无效的值,已改正:主题编号 25 不存在,已换成默认主题;两次按 C 的间隔 50 毫秒超出范围,已改为 300 毫秒;词典列表里有 1 条重复,已去掉"
- ✓ 下一次改动之前文件不重写
- ✓ 改动之后文件里是改正后的值(C 一条、Bing 一条)

## W-12

- ✓ 只有 C 和 Bing:["d:\\program files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx", "online:bing"]
- ✓ persist 假
- ✓ 停用、移动、添加之后 settings.toml 逐字节不变
- ✓ 测试目录里原本没有 settings.toml 时也不会生成

## W-18

- ✓ 没有词典:还没有词典
添加词典
- ✓ 按钮 ["添加词典","dicts"]
- ✓ 点击按钮进入 设置 · 词典:Ok(String("settings/dicts"))
- ✓ 全部停用:没有启用的词典
去设置 ["去设置","dicts"]
- ✓ 只有打不开的:词典都打不开
去设置 ["去设置","dicts"]

## W-04

- ✓ 缓存目录里 index 被同名文件占着:Some(String("index_write")) Some(String("D:\\Program Files\\pack_en\\content\\21世纪英汉汉英双向词典.mdx: 读写索引文件失败: Cannot create a file when that file already exists. (os error 183)"))

## A-04

- ✓ C:\Users\<user>\AppData\Roaming\QingYuDict(0 项)前后一致
- ✓ C:\Users\<user>\AppData\Local\QingYuDict(390 项)前后一致
- ✓ E:\workspace\www\QingYuDict\target\debug\qingyu.exe.WebView2(268 项)前后一致
