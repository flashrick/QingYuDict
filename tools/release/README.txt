轻语词典(QingYuDict)
====================

Windows 桌面英语词典:本地 MDX/MDD 词典 + 在线词典,Ctrl+C+C、双击、划词取词。

安装
----
1. 把这个 zip 解压到任意文件夹(例如 D:\Apps\QingYuDict),运行 qingyu.exe。
   不需要安装,不写注册表。
2. 首次运行时如果出现"Windows 已保护你的电脑",点"更多信息" → "仍要运行"(程序没有数字签名)。
3. 需要 Windows 10 / 11 和 Microsoft Edge WebView2 运行时(Windows 11 和更新过的 Windows 10 已自带;
   没有时程序会提示下载地址)。
4. 词典文件需要自备(MDX / MDD),在"设置 · 词典"里添加。

升级
----
程序会自动检查新版本(可在"设置 · 关于"里关闭),发现后托盘菜单里会出现"更新到 vX.Y.Z";
也可以在"设置 · 关于"里点"检查更新"。
手动升级:退出程序(托盘菜单 → 退出),用新的 zip 覆盖原文件夹。

Chrome 扩展(可选)
------------------
"轻语词典助手"让网页里的生词高亮显示,双击或选中文字弹出轻语的取词框,右键把词加入生词本。
1. 在轻语词典的"设置 · 浏览器扩展"里打开"允许浏览器扩展连接",复制连接码。
2. Chrome 打开 chrome://extensions,打开右上角的"开发者模式",点"加载已解压的扩展程序",
   选这个文件夹里的 chrome-extension。
3. 点工具栏上扩展的图标 → 连接设置,粘贴连接码,点"连接"。
升级后扩展的文件也会更新,在 chrome://extensions 里点扩展上的刷新按钮即可。

你的数据
--------
设置、词典列表、生词本、查词历史在 %APPDATA%\QingYuDict\,索引缓存在 %LOCALAPPDATA%\QingYuDict\。
升级不会改动它们;删除程序文件夹也不会删除它们。词典文件留在原来的位置,程序不复制、不修改。

项目主页:https://github.com/flashrick/QingYuDict
许可:MIT(见 LICENSE.txt);第三方组件的许可见 THIRD-PARTY-NOTICES.txt、OFL-*.txt
(阅读页的词频表改编自 wordfreq,按 CC BY-SA 4.0 发布,也在其中说明)。
