# 第 15 阶段(沙盒用例:真实点击)第 2 层检查:stage15-sandbox

用时 41.7 秒。

| 编号 | 结果 |
|---|---|
| 准备 | 通过 |
| W-14 | 通过 |

## 准备

- ✓ 接口 true;双击 false 划词 false
- ✓ 代替 Chrome 的窗口 0x30280

## W-14

- ✓ 弹框:visible=true focus="noactivate" clicked=false hwnd=197466;前台 0x30280
- 钩子 true
- ✓ 点词条区 (632,512) 后:visible=true focus="activate" clicked=true hwnd=197466;前台 0x3035a;框 Object {"x": Number(512), "y": Number(312), "width": Number(592), "height": Number(836)}
- ✓ 点进去后按键:visible=true focus="activate" clicked=true hwnd=197466
- ✓ 点过的框,再点框外关掉:true;前台 0x30280
- ✓ 点顶栏 (617,358) 后:visible=true focus="activate" clicked=true hwnd=196862;前台 0x300fe
- ✓ 再点词条区:visible=true focus="activate" clicked=true hwnd=196862
- ✓ 点框外 (1250,800) 后关掉:true
- ✓ 框关后钩子卸掉
