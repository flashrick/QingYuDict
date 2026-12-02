# 第 3 阶段:`lemma` + `dict-core` 验收

范围:架构文档第 11 节第 3 步——词形还原、多词典并行查询(含词典内跳转、联想归并、拼写建议、资源读取)。
现状:代码已在初始提交中完成(`crates/lemma`、`crates/dict-core`),有少量单元测试,没有真实词典的快照测试和 criterion 基准。本阶段补齐,并按下列标准验收。

状态:验收标准已由用户确认(2026-11-12),不规则变形表保持现有规模;开发完成;用户已完成人工实测并通过(2026-11-12)。阶段验收通过。

测试用的 5 本词典(与架构文档 4.6 的实测一致,顺序即显示顺序):朗文 5++、牛津 9 反查、21 世纪、Collins 同义词、朗文 5 反查。下文称"5 本词典"。

---

## 一、验收标准

### A. 自动化检查(第 1 层)

| 编号 | 条件 |
|---|---|
| A-01 | `cargo build`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过 |
| A-02 | 新增的真实词典测试放在 `crates/realdict`,词典目录不存在时显示为 ignored(沿用第 2 阶段的机制) |
| A-03 | 测试前后词典目录的文件清单、大小、修改时间完全一致 |
| A-04 | 索引缓存和构造的词典只写入测试专用临时目录,测试结束后清理 |

### L. 词形还原(`lemma`,纯函数,不需要词典)

| 编号 | 条件 |
|---|---|
| L-01 | 不规则变形:`went`→`go`、`mice`→`mouse`、`children`→`child`、`better`→`good`、`was`→`be`、`criteria`→`criterion`、`analyses`→`analysis`、`gone`→`go`。这些原形是候选里的第一个,来源标为不规则表 |
| L-02 | 规则还原,候选里包含对应原形:`studies`→`study`、`boxes`→`box`、`knives`→`knife`、`cats`→`cat`、`stopped`→`stop`、`studied`→`study`、`liked`→`like`、`making`→`make`、`running`→`run`、`walking`→`walk`、`bigger`→`big`、`happiest`→`happy`、`easier`→`easy`、`teacher's`→`teacher`、`teachers'`→`teacher`、`called`→`call`、`passed`→`pass` |
| L-03 | 双写辅音的顺序:`stopped` 的候选里 `stop` 排在 `stopp` 前;`called` 的候选里 `call` 排在 `cal` 前 |
| L-04 | 词组:`gave up`→`give up`、`hot dogs`→`hot dog`、`looked after`→`look after` |
| L-05 | 输入大小写和首尾空白不影响结果:`  Went ` 与 `went` 的候选相同 |
| L-06 | 对任意输入:候选不超过 16 个、不含输入本身、不含空串、无重复。用 COCA 词典的全部词头(约 5.4 万个)逐个检查;另外检查空串、纯空白、纯数字、纯标点、中文、带 emoji 的字符串、1 万个字符的长串,都不 panic |
| L-07 | 不规则表文件格式正确:三个 `.txt` 的每一行都能解析成"原形 + 变形"或"变形 + 原形",没有被悄悄跳过的行;没有"变形 = 原形"的条目 |

### Q. 多词典查询(`dict-core`,用真实词典)

| 编号 | 条件 |
|---|---|
| Q-01 | 直接命中优先:朗文 5++ 查 `apple`,结果标为"直接查到",词头为 `apple`;查 `Apple`、` apple ` 结果相同 |
| Q-02 | 词典内跳转:朗文 5++ 查 `hello`,结果标为"经跳转(从 `hello`)",词头为 `Hello!`,有正文 |
| Q-03 | 正文和跳转同时保留:朗文 5++ 查 `went`,结果里既有 `went` 自己的正文,也有 `go` 的正文;同一条词条不重复出现 |
| Q-04 | 词形还原:`studies`、`bigger`、`happiest`、`mice`、`children`、`gave up`、`looked after`、`teachers'`、`analyses`、`criteria`、`was`、`went` 这 12 个词在 5 本词典里的查询结果(每本词典:查到方式、命中的词头、词条数)写入快照。另外断言:每个词至少在 3 本词典里查到,且经词形还原查到时,结果里带有"原词 → 原形"的信息 |
| Q-05 | 原词能直接查到时不做词形还原:朗文 5++ 里 `running` 有自己的词条,结果标为"直接查到"或"经跳转",不是"经词形还原" |
| Q-06 | 跳转不会死循环:构造一本词典,含 `a→b→a` 的循环和一条 8 层的跳转链。查 `a` 在 1 秒内返回、不 panic、没有重复词条;8 层的链在第 5 层停下并返回已展开的内容或"查不到",不报错 |
| Q-07 | 查不到:`qwertyzxcv` 在 5 本词典里都是"查不到"。空串、纯空白、1 万个字符的长串、含 `*` `?` 的输入都返回"查不到"或正常结果,不 panic |
| Q-08 | 并行查询的完整性:5 本词典并行查一个词,回调恰好被调用 5 次,每本词典一次,词典编号为 0–4 各一个;每本的结果与单独对这本词典查询的结果相同(对 Q-04 的 12 个词逐一比较) |
| Q-09 | 取消:查询开始前已取消,不返回任何"查到"的结果,10 毫秒内返回;查询进行中取消(在第一个回调里取消),调用正常返回、不 panic、不死锁 |
| Q-10 | 一本词典出错不影响其他词典:把一本内容块被改坏的构造词典和朗文 5++ 放在一起查,坏词典的结果是"出错"并带原因,朗文 5++ 照常返回结果 |
| Q-11 | 联想归并:5 本词典里 `appl` 取 30 条,结果按字母序、无重复、都以 `appl` 开头(不计大小写),与快照一致;`lond` 的结果里显示 `London`(保留词典里的大写),不是 `london`;上限为 0 时返回空;空前缀不 panic |
| Q-12 | 拼写建议:`recieve`→`receive`、`dictionery`→`dictionary`、`acommodate`→`accommodate`、`wierd`→`weird`、`beleive`→`believe`、`goverment`→`government`,正确的词排第 1;`teh` 的前 10 条里有 `the`;建议里不含输入本身;结果与快照一致 |
| Q-13 | 资源读取:朗文 5++ 自动找到同目录的 MDD;读 `LM5style.css` 得到非空内容,用 `/LM5style.css`、`\lm5style.css` 读到的字节相同;读不存在的路径返回"没有",不报错 |

### P. 性能(criterion,release 构建,5 本词典,热缓存)

| 编号 | 项目 | 阈值 | 参考实测(架构文档 4.6) |
|---|---|---|---|
| P-01 | 5 本并行查一个词(Q-04 的 12 个词轮流,含跳转和词形还原) | 平均 ≤ 3 ms | 0.36 ms |
| P-02 | 联想归并取 30 条 | ≤ 0.5 ms | 约 0.06 ms |
| P-03 | 拼写建议 | ≤ 60 ms | 约 15 ms |
| P-04 | 打开 5 本词典(索引已存在) | ≤ 20 ms | 约 2 ms |
| P-05 | 生成一个词的词形还原候选 | ≤ 20 µs | 未测过 |

阈值约为参考实测的 5–10 倍,用来发现数量级上的回归。

### E. 命令行(`qy-cli`)

| 编号 | 条件 |
|---|---|
| E-01 | `query`、`suggest`、`spell`、`qbench` 对 5 本词典都能运行并输出结果,输出附在报告里(`query` 只保留元数据行,不保存词条正文) |

### 第 2 层

本阶段没有界面和 MCP,不做接口级验证。

### 第 3 层(人工实测)

一项:用户自选 10 个平时会查的变形词或词组,用 `qy-cli query` 查,判断还原结果是否合理(是否还原到了你预期的原形、有没有明显查错的)。这是对规则覆盖面的主观判断,自动化测试只能覆盖事先列出的词。

---

## 已决定的事项

**不规则变形表的规模**:用户决定本阶段保持现状(约 130 个不规则动词、约 80 条其他变形),扩充留到以后。功能文档 2.4 写的"几千条"因此仍未达到,见验收报告的遗留事项。

---

## 二、验收报告

执行日期:2026-11-12。环境:Windows 11,rustc 1.95.0。
执行方式:开发方编写测试和基准;整套检查由 `tester` 子代理按固定命令清单独立跑一遍并保存输出,开发方核对了证据文件。
证据目录:[证据/第3阶段/](证据/第3阶段/)(下文只写文件名)。

### 2.1 逐条结果

| 编号 | 结果 | 证据 |
|---|---|---|
| A-01 | 通过 | `01-build.txt`、`02-clippy.txt`(无警告)、`03-test.txt`:30 组测试全部 ok,共 111 通过 / 0 失败 / 0 跳过 |
| A-02 | 通过 | `05-skip.txt`:词典目录不存在时,`tests\index.rs` 6 ignored,`tests\mdx.rs` 5 ignored,`tests\query.rs` 14 ignored、1 通过(通过的那个是 Q-06,只用构造的词典,不需要真实词典) |
| A-03 | 通过 | `词典目录-之前.txt` 与 `词典目录-之后.txt`(72 个文件)完全一致 |
| A-04 | 通过 | 测试结束后 `%TEMP%\qingyu-tests` 为空 |
| L-01 | 通过 | `crates/lemma/tests/forms.rs`:`l01_irregular_forms_come_first` |
| L-02 | 通过 | `l02_regular_rules`(17 组) |
| L-03 | 通过 | `l03_doubled_consonant_order`(另加了 `running`、`bigger`、`passed`) |
| L-04 | 通过 | `l04_phrases` |
| L-05 | 通过 | `l05_case_and_whitespace_insensitive` |
| L-06 | 通过 | `crates/realdict/tests/query.rs`:`l06_candidates_over_coca_headwords`(COCA 全部 53967 个词头);`forms.rs`:`l06_odd_inputs`(32 种怪输入,含空串、中文、emoji、1 万字符的长串) |
| L-07 | 通过 | `crates/lemma/src/lib.rs`:`table_files_are_well_formed` |
| Q-01 | 通过 | `q01_direct_hit` |
| Q-02 | 通过 | `q02_link_is_followed` |
| Q-03 | 通过 | `q03_body_and_link_both_kept` |
| Q-04 | 通过 | `q04_lemma_samples`,快照 `crates/realdict/tests/snapshots/query_lemma_samples.txt`。12 个词都还原到了正确的原形;查不到的只有:21 世纪没有收 `give up`、`look after`,Collins 同义词和朗文 5 反查没有收 `mouse` |
| Q-05 | 通过 | `q05_no_lemma_when_word_exists` |
| Q-06 | 通过 | `q06_link_loops_terminate`:纯循环、自己指向自己、带正文的循环、8 层的链、指向不存在的词。最多跟 5 次跳转:离正文 5 次以内的能查到,更远的按"查不到"处理,不报错 |
| Q-07 | 通过 | `q07_not_found_and_odd_inputs` |
| Q-08 | 通过 | `q08_parallel_matches_sequential`(12 个样本词加 `apple`、`hello`、`qwertyzxcv`) |
| Q-09 | 通过 | `q09_cancel` |
| Q-10 | 通过 | `q10_broken_dict_is_isolated`:坏词典报"数据块解压失败",朗文 5++ 照常返回;联想和拼写建议不受影响 |
| Q-11 | 通过 | `q11_suggest`,快照 `query_suggest_appl.txt` |
| Q-12 | 通过 | `q12_spelling`,快照 `query_spelling.txt`。6 个拼错的词,正确的词都排第 1;`teh` 的 `the` 排第 5 |
| Q-13 | 通过 | `q13_resources` |
| P-01 ~ P-05 | 通过 | `04-bench.txt`,见下表。同一次运行里第 2 阶段的 D-01 ~ D-08 也全部通过 |
| E-01 | 通过 | `07-qycli.txt`:`query`(5 个词)、`suggest`、`spell`(2 个词)、`qbench` 都有输出、无错误;文件里没有词条正文(含 `<` 的行数为 0) |

性能(`cargo bench -p realdict --bench query`,5 本词典,热缓存):

| 编号 | 项目 | 平均耗时 | 阈值 |
|---|---|---|---|
| P-01 | 5 本并行查一个词 | 523.77 µs | 3 ms |
| P-02 | 联想归并取 30 条 | 33.67 µs | 0.5 ms |
| P-03 | 拼写建议 | 18.68 ms | 60 ms |
| P-04 | 打开 5 本词典(索引已存在) | 3.28 ms | 20 ms |
| P-05 | 生成词形还原候选 | 680 ns | 20 µs |

说明:P-01、P-04 比架构文档 4.6 记录的数字(0.36 ms、约 2 ms)略高,`qy-cli qbench` 同一次验收里测得 0.28 ms 和 1.7 ms。差别来自样本词不同(基准用的 12 个词全是变形词,要多查几个候选)以及基准每次打开都新建块缓存。都在阈值内。

### 2.2 本阶段改了什么

- 新增 `crates/lemma/tests/forms.rs`(6 个测试),`crates/lemma/src/lib.rs` 里加了不规则表格式检查。
- 新增 `crates/realdict/tests/query.rs`(15 个测试)和 `crates/realdict/benches/query.rs`。
- 构造词典的代码从 `crates/mdx/tests/synthetic.rs` 挪到 `crates/mdx/tests/builder/mod.rs`,两处测试共用。
- 阈值检查挪进 `crates/realdict/src/lib.rs`,两个阶段的基准共用。
- **`lemma` 和 `dict-core` 的功能代码没有改动**:测试没有发现缺陷。

### 2.3 标准的修订

无。

### 2.4 未验证项

| 项目 | 原因 | 风险 |
|---|---|---|
| 样本以外的变形词 | 自动化测试只能覆盖事先列出的词;COCA 全量检查只验证候选的约束,不验证还原得对不对 | 规则可能对某些词还原错或漏掉。由人工测试 M-01 抽查 |
| 查询进行到一半时取消的时机 | 测试在第一个回调里取消,验证了不死锁、不 panic;"取消后多久停下"没有量化 | 检查点在每个候选和每条词条之间,单个词条读取不会被打断。词条最大约 640 KB(朗文的 `go`),读一条在毫秒以内,风险低 |
| 5 本以外的词典组合、更多本词典同时启用 | 测试目录里只有这些词典 | 每本词典一个线程,词典很多时线程数随之增加。第一版预期启用十本以内 |
| 多个 MDD(`名字.1.mdd`、`名字.2.mdd`) | 没有这样的样本 | 查找逻辑简单,但没有被真实数据验证过 |

### 2.5 已知问题和遗留事项

- **不规则变形表约 210 条**,功能文档 2.4 写的是"几千条"。用户已决定本阶段不扩充。
- **`teh` 的拼写建议里 `the` 排第 5**(前面是 `tea`、`ten`、`eh`、`meh`)。没有词频数据,只能用"收录它的词典数"近似常用程度。架构文档 4.6 已记录,以后可内置词频表。
- `looked after` 在朗文 5++ 里命中的词头是 `look after somebody/something`(词典自己的跳转),属于词典数据的写法,不是错误。
- 第 2 层(接口级验证)本阶段不适用。

---

## 三、人工测试步骤

### M-01 自选变形词的还原结果是否合理
前置条件:已在仓库根目录执行过 `cargo build --release -p qy-cli`
步骤:
1. 打开终端,进入仓库根目录
2. 想 10 个你平时会查的变形词或词组(复数、过去式、进行时、比较级、所有格、动词短语的变形都可以),例如 `flies`、`taught`、`lying`、`worse`、`took off`
3. 对每个词运行(把 `<词>` 换成要查的词,词组加引号):
   `.\target\release\qy-cli.exe query "<词>" "D:\Program Files\pack_en\content\LDOCE 5++ V2.15\LDOCE5++ V 2-15.mdx" "D:\Program Files\pack_en\content\21世纪英汉汉英双向词典.mdx" "D:\Program Files\pack_en\content\collins,Collins Thesaurus,darkdickens.mdx"`
4. 看每本词典那一行开头的词头和括号里的说明(如"`went` 是 `go` 的变形")
预期:
- 每个词至少在一本词典里查到
- 还原到的原形是你预期的那个词;没有还原到不相干的词
- 词典里本来就有这个变形词条时(如 `went`),显示的是它自己的词条,而不是硬还原
结果:[ ] 通过  [ ] 不通过  备注(请写下还原不对或查不到的词):
