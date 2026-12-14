# 开机自启动 第 2 层检查:registry

用时 16.4 秒。

| 编号 | 结果 |
|---|---|
| W-07 | 通过 |
| W-09 | 通过 |
| W-08 | 通过 |

## W-07

- ✓ 开始时 autostart = {"store":"registry","state":"Off","other":null,"run_value":null,"approved":null,"error":null,"launched":false}
- ✓ 打开后 autostart = {"store":"registry","state":"On","other":null,"run_value":"\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart","approved":null,"error":null,"launched":false}
- ✓ reg 里的 Run 值 Some("\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart") 与状态里的 Some("\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart") 相同
- ✓ Run 值的拼写与 format_value 相同:Some("\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart")
- ✓ 没有启用标记
- ✓ 写启用标记 03 后 autostart = {"store":"registry","state":"DisabledBySystem","other":null,"run_value":"\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart","approved":"030000000000000000000000","error":null,"launched":false}
- ✓ 重新打开后 autostart = {"store":"registry","state":"On","other":null,"run_value":"\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart","approved":null,"error":null,"launched":false},启用标记 None
- ✓ 关闭后 autostart = {"store":"registry","state":"Off","other":null,"run_value":null,"approved":null,"error":null,"launched":false}
- ✓ 收尾:两个值都已删除

## W-09

- 截图 w09-disabled-by-system.png
- 截图 w09-other-copy.png

## W-08

- ✓ 旧路径不存在:启动后 Run 值改为当前 exe:Some("\"E:\\workspace\\www\\QingYuDict\\build\\sbx-autostart\\debug\\qingyu.exe\" --autostart")
- ✓ 另一份存在的程序:Run 值不改:Some("\"C:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Temp\\qingyu-tests\\8112-autostart-normal-mode\\copy\\qingyu.exe\" --autostart")
- ✓ autostart = {"store":"registry","state":"OtherCopy","other":"C:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Temp\\qingyu-tests\\8112-autostart-normal-mode\\copy\\qingyu.exe","run_value":"\"C:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Temp\\qingyu-tests\\8112-autostart-normal-mode\\copy\\qingyu.exe\" --autostart","approved":null,"error":null,"launched":false}
- ✓ 路径不存在但已被系统禁用:Run 值不改:Some("\"C:\\gone\\qingyu.exe\" --autostart")
