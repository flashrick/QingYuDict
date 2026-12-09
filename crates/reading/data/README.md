# 阅读页的词频表

`words.txt`:25780 个英语原形,每行一个,按使用频率从高到低排列(第 1 行名次为 1)。
阅读页(第 16 阶段)用它测词汇量、核对 AI 写的文章里哪些词超出了用户的词汇量。

## 来源与许可

- 频率来自 [wordfreq](https://github.com/rspeer/wordfreq) 3.1.1(Robyn Speer 等)的英语词表
  (`top_n_list('en', 80000, wordlist='large')` 和 `word_frequency`)。wordfreq 的数据按
  [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) 发布,数据来源见 wordfreq 的说明
  (维基百科、字幕、新闻、图书、网页、Reddit、Twitter 等)。
- 本文件是在它上面改编的结果,**同样按 CC BY-SA 4.0 发布**(程序代码仍是 MIT)。
- 改编:用本项目的 `lemma` 把变形并到原形上(`went` → `go`、`studies` → `study`),频率相加后重新排序;
  只保留《朗文当代高级英语辞典》第 5 版里有小写词头的词,用来去掉人名、地名、缩写和网络用语
  (看词条的页面标题和词头 `HWD` 是不是原样小写;只是跳转的跟着跳过去看,如 `cheered` → `Cheer` 算、
  `nba` → `NBA, the` 不算。只用了"有没有这个小写词头",没有用词典的任何内容);朗文里自己有完整词条(超过 15000 字节)的变形
  (如 `left`、`building`、`interesting`)单独算一个词。

## 重新生成

```
python -m venv wf && wf\Scripts\python -m pip install wordfreq==3.1.1
wf\Scripts\python -I -c "import wordfreq as w; open('wf_en.tsv','w',encoding='utf-8').writelines(f'{x}\t{w.word_frequency(x,\"en\",wordlist=\"large\"):.3e}\n' for x in w.top_n_list('en',80000,wordlist='large'))"
cargo run -p qy-cli -- wordlist wf_en.tsv "<朗文 5++ 的 .mdx>" crates\reading\data\words.txt 30000
```
