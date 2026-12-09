# 第 16 阶段第 2 层检查:reading

用时 38.1 秒。

| 编号 | 结果 |
|---|---|
| B-01 | 通过 |
| B-02 | 通过 |
| B-11 | 通过 |
| B-03 | 通过 |
| B-05 | 通过 |
| B-14 | 通过 |
| B-17 | 通过 |
| B-13 | 通过 |
| B-16 | 通过 |
| B-09 | 通过 |
| B-06 | 通过 |
| B-15 | 通过 |
| B-08 | 通过 |
| B-10 | 通过 |
| B-12 | 通过 |
| B-07 | 通过 |
| B-04 | 通过 |
| B-18 | 通过 |
| 不联网 | 通过 |

## B-01

- ✓ 模式栏:["lookup", "translate", "analyze", "reading"]
- ✓ view "reading",main_mode "reading",rail "reading"
- ✓ 后退、前进不可用

## B-02

- ✓ phase "intro",vocab null
- ✓ 没测过就生成:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"先测词汇量\"}}")

## B-11

- 截图 b11-intro.png(1672×1091)
- 截图 b11-quiz.png(1672×1091)
- 截图 b11-result.png(1672×1091)
- 截图 b11-setup.png(1672×1091)
- 截图 b11-article.png(1672×1091)
- 截图 b11-article-theme01.png(1672×1091)
- 截图 b11-setup-theme01.png(1672×1091)
- 截图 b11-quiz-theme01.png(1672×1091)
- 截图 b11-article-theme09.png(1672×1091)
- 截图 b11-setup-theme09.png(1672×1091)
- 截图 b11-quiz-theme09.png(1672×1091)
- 截图 b11-article-theme13.png(1672×1091)
- 截图 b11-setup-theme13.png(1672×1091)
- 截图 b11-quiz-theme13.png(1672×1091)

## B-03

- ✓ 第 1 页 18 个词,共 7 页
- ✓ 勾上 16 个真词,假词 2 个
- ✓ 下一页
- ✓ 上一页
- ✓ 结果:"result" 4000
- ✓ 记下:{"size":4000,"cefr":"B2","tested":1796775357098,"fake_ticked":0,"fake_total":4}
- ✓ 写进 reading.toml,不在 settings.toml 里
- ✓ 进入设置页

## B-05

- ✓ 生词本 8 个词,推荐 3,排序 {"key":"rank","desc":false}
- ✓ 按推荐数选:["abandon", "harbor", "wander"](表里前 3 个)
- ✓ 第 31 个:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"最多选 30 个生词\"}}")
- ✓ 选太多时提示:{"max":9,"length":null}

## B-14

- ✓ 按排名:["abandon", "harbor", "wander", "glimpse", "reluctant", "vivid", "serene", "meticulous"]
- ✓ 还没用过;都有排名
- ✓ 按字母
- ✓ 再点一次:倒过来
- ✓ 加入时间:新的在前
- ✓ 回到默认的排名排序(默认值不写进设置)

## B-17

- 截图 b17-book-menu.png(1672×1091)

## B-13

- ✓ 单击:["abandon"]
- ✓ Ctrl+单击 加选:["abandon", "wander"]
- ✓ Ctrl+单击 取消:["wander"]
- ✓ Shift+单击 从第 1 行连到第 6 行:["abandon", "harbor", "wander", "glimpse", "reluctant", "vivid"]
- ✓ Ctrl+Shift 加上连选:8 个
- ✓ 再单击只剩一个:["glimpse"]
- 截图 b13-selected.png(1672×1091)
- ✓ 超出行数:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"生词表只有 8 行\"}}")

## B-16

- ✓ 没有文章时去不了阅读页:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"还没有文章\"}}")
- ✓ 点了生成就到阅读页:"read"
- ✓ 阅读页:"read" 历史 [{"id":1796775371550,"title":"A Story of 300 Words"}]
- ✓ 回到设置页
- ✓ 打开文章就到阅读页

## B-09

- ✓ 没有服务:"failed" "还没有可用的 AI 服务。请在设置 · AI 改句里填写密钥并选用一家"
- ✓ 密钥无效:"failed" "OpenAI 的密钥无效,请检查后重新填写"
- 截图 b09-bad-key.png(1672×1091)
- ✓ 生成中
- ✓ 超时:"failed" "连不上 OpenAI:请求超时" 重试 true
- ✓ 出错不进历史

## B-06

- ✓ 生成:"idle" null
- ✓ 请求 1 个;正文含目标词、字数、词汇量
- ✓ 文章:"A Story of 300 Words"
- ✓ 统计:{"total":62,"unknown_pct":11.290322303771973,"target_hits":[2,2,2],"targets_used":3,"off":[["ubiquitous",1]]}
- ✓ 文章显示出来,有目标词和超纲词
- ✓ 请求记录名 ai/openai/article

## B-15

- ✓ 写完一篇:选的词各用过 1 次 [1, 1, 1]
- ✓ 第二篇用了 8 个词;前 3 个用过 2 次
- ✓ 按用过排(多的在前):["abandon", "harbor", "wander"]
- ✓ 重启后排序、用过的次数还在:{"key":"used","desc":true}

## B-08

- ✓ 超纲词:["ubiquitous"]
- ✓ 换简单词的请求带上超纲词和目标词
- ✓ 换完:"idle" 超纲 []
- ✓ 历史里那篇也换了,不多一条
- ✓ 没有超纲词时:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"没有超纲词\"}}")

## B-10

- ✓ 全选:能选中,不出查询按钮
- ✓ 选中一个词:{"word":"abandon","x":326.6666564941406,"y":84.66666412353516}
- 截图 b10-lookup-button.png(1672×1091)
- ✓ 取词框查 abandon
- ✓ 复制全文

## B-12

- ✓ 不在列表里的百分比:Err("POST /action/reading: HTTP 400 {\"error\":{\"code\":\"bad_request\",\"message\":\"百分比应为 [1, 2, 3, 5, 8] 之一\"}}")
- ✓ 3 500 "xianxia" true
- ✓ 重启后设置还在
- ✓ 重启后词汇量:"setup" 4000

## B-07

- ✓ 请求带上字数、题材、中文
- ✓ 第二篇:"A Story of 500 Words" 历史 [{"id":1796775373714,"title":"A Story of 500 Words"},{"id":1796775371550,"title":"A Story of 300 Words"}]
- ✓ 重启后历史:[{"id":1796775373714,"title":"A Story of 500 Words"},{"id":1796775371550,"title":"A Story of 300 Words"}]
- ✓ 打开第 1 篇(换过简单词的版本)

## B-04

- ✓ 退出测试:"setup" 词汇量 4000

## B-18

- ✓ 阅读页的设置只在 reading.toml

## 不联网

- ✓ 发往别处的:[]
