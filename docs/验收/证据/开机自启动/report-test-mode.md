# 开机自启动 第 2 层检查:test-mode

用时 24.7 秒。

| 编号 | 结果 |
|---|---|
| W-03 | 通过 |
| W-01 | 通过 |
| W-02 | 通过 |
| W-04 | 通过 |
| W-05 | 通过 |
| W-09 | 通过 |
| W-06 | 通过 |

## W-03

- 正常启动时 window.content = {"x":125.33333587646484,"y":19.33333396911621,"width":1100.0,"height":720.0}
- ✓ window.content {"x":125.33333587646484,"y":19.33333396911621,"width":1100.0,"height":720.0} 与正常启动时 {"x":125.33333587646484,"y":19.33333396911621,"width":1100.0,"height":720.0} 相同
- ✓ 内容区 1100×720
- ✓ 主窗口页面 page_ready:None
- ✓ 截图 1672×1091(w03-first-show.png)
- ✓ 第一次真正关闭后 hint = {"count":1,"displayed":false}

## W-01

- ✓ 调试接口 3.1012426s 内可用
- ✓ autostart.launched = true
- ✓ 主窗口不可见
- window.active = true(本线程内的活动窗口,不作判断)
- ✓ 托盘图标在
- ✓ tray.hint = {"count":0,"displayed":false}
- ✓ 前台窗口不变:0x100fe / 0x100fe
- ✓ 前台窗口 0x100fe 不是主窗口 0x201a8
- ✓ 隐藏时截主窗口回 409:Some("截图: HTTP 409 {\"error\":{\"code\":\"invalid_state\",\"message\":\"主窗口已隐藏,截不到图\"}}")

## W-02

- ✓ capture.enabled = true
- capture = {"enabled":true,"interval_ms":500,"hook":true,"foreground_hook":true,"events":0,"triggers":0,"ignored":0,"deduped":0,"last_trigger":null,"hook_reinstalls":0,"last_reinstall":null,"hotkey":{"keys":null,"registered":false,"error":null}}
- ✓ 隐藏时 popup 弹出了取词框:None

## W-04

- ✓ 第二个进程 5 秒内结束,退出码 Some(0)
- ✓ 第一个实例的主窗口仍不可见
- ✓ instance.activations 不变:0 / 0
- ✓ 不带参数再启动一次:主窗口照旧显示

## W-05

- ✓ 打开后 autostart = {"store":"memory","state":"On","other":null,"run_value":"\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart","approved":null,"error":null,"launched":true}
- ✓ run_value = "E:\workspace\www\QingYuDict\build\sbx-autostart\debug\qingyu.exe" --autostart
- ✓ 关闭后 autostart = {"store":"memory","state":"Off","other":null,"run_value":null,"approved":null,"error":null,"launched":true}
- ✓ Run 键和启用标记导出前后逐字节相同(490 字节)

## W-09

- 截图 w09-on-test-mode.png
- 截图 w09-off-test-mode.png

## W-06

- ✓ 写入失败后 state = "Off"
- ✓ error = "写入注册表失败(测试:QINGYU_AUTOSTART_TEST_FAIL)"
- 截图 w06-error.png
