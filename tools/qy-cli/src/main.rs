//! 开发用命令行:检查 MDX/MDD 解析和索引是否正确,并测量耗时。
//!
//! ```text
//! qy-cli info   <词典>
//! qy-cli lookup <词典> <词>          精确查找并打印内容(跟随 @@@LINK=)
//! qy-cli prefix <词典> <前缀>
//! qy-cli wild   <词典> <通配式>
//! qy-cli fuzzy  <词典> <词> [距离]
//! qy-cli bench  <词典>               建索引 / 加载 / 查找耗时
//! qy-cli check  <词典>               逐个读取所有词条,统计失败数
//!
//! 多词典(dict-core),词典列表放在最后,顺序即显示顺序:
//! qy-cli query   <词> <词典>...      并行查询,含跳转和词形还原
//! qy-cli suggest <前缀> <词典>...    多词典联想归并
//! qy-cli spell   <词> <词典>...      拼写建议
//! qy-cli qbench  <词典>...           多词典查询耗时
//!
//! 阅读页的词频表(crates/reading/data/words.txt,见 crates/reading/data/README.md):
//! qy-cli wordlist <wordfreq.tsv> <朗文 MDX> <输出文件> [词数]
//! ```
//! 索引缓存目录:环境变量 QY_INDEX_DIR,默认 %LOCALAPPDATA%\QingYuDict\index。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use dict_core::{CancelToken, Library, LocalDict, Outcome, Via};

use index::Index;
use mdx::{BlockCache, MdxFile};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("错误: {e}");
        std::process::exit(1);
    }
}

fn cache_dir() -> PathBuf {
    if let Ok(d) = std::env::var("QY_INDEX_DIR") {
        return d.into();
    }
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    Path::new(&base).join("QingYuDict").join("index")
}

fn open(path: &str) -> R<(MdxFile, Index)> {
    let cache = BlockCache::new(64 << 20);
    let t = Instant::now();
    let dict = MdxFile::open(path, cache)?;
    let t_open = t.elapsed();
    let t = Instant::now();
    let (ix, built) = Index::open_or_build(&dict, &cache_dir(), &mut |_| {})?;
    eprintln!(
        "[打开 {:.1?} / 索引{} {:.1?} / {} 个词头]",
        t_open,
        if built { "构建" } else { "加载" },
        t.elapsed(),
        ix.len()
    );
    Ok((dict, ix))
}

fn run(args: &[String]) -> R<()> {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    let arg = |i: usize| args.get(i).map(String::as_str).ok_or("参数不足");
    match cmd {
        "info" => info(arg(1)?),
        "lookup" => lookup(arg(1)?, arg(2)?),
        "prefix" => {
            let (_, ix) = open(arg(1)?)?;
            let t = Instant::now();
            let hits = ix.prefix(arg(2)?, 20);
            let el = t.elapsed();
            hits.iter().for_each(|h| println!("{}", h.word));
            eprintln!("[{} 个,{:.1?}]", hits.len(), el);
            Ok(())
        }
        "wild" => {
            let (_, ix) = open(arg(1)?)?;
            let t = Instant::now();
            let hits = ix.wildcard(arg(2)?, 50)?;
            let el = t.elapsed();
            hits.iter().for_each(|h| println!("{}", h.word));
            eprintln!("[{} 个,{:.1?}]", hits.len(), el);
            Ok(())
        }
        "fuzzy" => {
            let (_, ix) = open(arg(1)?)?;
            let d = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
            let t = Instant::now();
            let hits = ix.fuzzy(arg(2)?, d, 10)?;
            let el = t.elapsed();
            hits.iter().for_each(|h| println!("{}", h.word));
            eprintln!("[{} 个,{:.1?}]", hits.len(), el);
            Ok(())
        }
        "bench" => bench(arg(1)?),
        "check" => check(arg(1)?),
        "query" => {
            let lib = library(&args[2..])?;
            let word = arg(1)?;
            let t = Instant::now();
            let cancel = CancelToken::new();
            lib.query(word, &cancel, &|r| {
                let d = &lib.dicts()[r.dict];
                let at = t.elapsed();
                match r.outcome {
                    Outcome::Found(f) => {
                        let note = match &f.via {
                            Via::Direct => String::new(),
                            Via::Link { from } => format!("({from} 是词典内跳转)"),
                            Via::Lemma { from, to, source } => format!("({from} 是 {to} 的变形,{source:?})"),
                        };
                        let first: String = f.articles[0].text.chars().take(120).collect();
                        println!(
                            "[{}] {} {note} — {} 条,{:.1?}(第 {:.1?} 交出)\n    {}",
                            r.dict, f.headword, f.articles.len(), r.elapsed, at, first.replace('\n', " ")
                        );
                    }
                    Outcome::NotFound => println!("[{}] 未找到 ({})", r.dict, d.title()),
                    Outcome::Failed(e) => println!("[{}] 失败: {e}", r.dict),
                }
            });
            eprintln!("[共 {:.1?}]", t.elapsed());
            let all_missing = lib.query_all(word, &cancel).iter().all(|r| matches!(r.outcome, Outcome::NotFound));
            if all_missing {
                println!("拼写建议: {}", lib.spelling(word, 8).join(", "));
            }
            Ok(())
        }
        "suggest" => {
            let lib = library(&args[2..])?;
            let t = Instant::now();
            let s = lib.suggest(arg(1)?, 20);
            let el = t.elapsed();
            println!("{}", s.join("\n"));
            eprintln!("[{} 个,{el:.1?}]", s.len());
            Ok(())
        }
        "spell" => {
            let lib = library(&args[2..])?;
            let t = Instant::now();
            let s = lib.spelling(arg(1)?, 10);
            eprintln!("[{:.1?}]", t.elapsed());
            println!("{}", s.join(", "));
            Ok(())
        }
        "qbench" => qbench(&library(&args[1..])?),
        "wordlist" => wordlist(arg(1)?, arg(2)?, arg(3)?, args.get(4).and_then(|s| s.parse().ok()).unwrap_or(30000)),
        _ => {
            eprintln!("用法: qy-cli info|lookup|prefix|wild|fuzzy|bench|check <词典> [参数]");
            Ok(())
        }
    }
}

fn info(path: &str) -> R<()> {
    let dict = MdxFile::open(path, BlockCache::new(1 << 20))?;
    let h = dict.header();
    println!("文件:   {}", dict.path().display());
    println!("类型:   {:?}", dict.kind());
    println!("标题:   {}", h.title());
    println!("版本:   {}", h.version());
    println!("编码:   {}", dict.encoding_name());
    println!("词条数: {}", dict.num_entries());
    println!("内容块: {}", dict.record_blocks().len());
    for (k, v) in h.attrs() {
        if k != "Description" && k != "Title" && k != "StyleSheet" {
            println!("  {k} = {v}");
        }
    }
    Ok(())
}

fn lookup(path: &str, word: &str) -> R<()> {
    let (dict, ix) = open(path)?;
    let mut word = word.to_string();
    for hop in 0..5 {
        let t = Instant::now();
        let Some(entries) = ix.exact(&word) else {
            println!("未找到: {word}");
            let sugg = ix.fuzzy(&word, 1, 5)?;
            if !sugg.is_empty() {
                println!("拼写相近: {}", sugg.iter().map(|h| h.word.as_str()).collect::<Vec<_>>().join(", "));
            }
            return Ok(());
        };
        let mut next = None;
        for e in &entries {
            let text = dict.read_text_at(e.block, e.offset, e.len)?;
            let el = t.elapsed();
            println!("── {} (块 {} 偏移 {} 长度 {},{:.1?})", e.key, e.block, e.offset, e.len, el);
            if let Some(target) = text.trim().strip_prefix("@@@LINK=") {
                println!("→ 跳转到 {}", target.trim());
                next = Some(target.trim().to_string());
            } else {
                // QY_FULL=1 时打印整个词条
                let max = if std::env::var_os("QY_FULL").is_some() { usize::MAX } else { 600 };
                let shown: String = text.chars().take(max).collect();
                println!("{shown}{}", if text.chars().count() > max { " …" } else { "" });
            }
        }
        match next {
            Some(n) if hop < 4 => word = n,
            _ => break,
        }
    }
    Ok(())
}

fn bench(path: &str) -> R<()> {
    let cache = BlockCache::new(64 << 20);
    let t = Instant::now();
    let dict = MdxFile::open(path, cache.clone())?;
    println!("打开文件(读头部和块目录): {:.2?}", t.elapsed());

    let tmp = std::env::temp_dir().join(format!("qy-bench-{}.qyx", std::process::id()));
    let norm = match dict.kind() {
        mdx::Kind::Mdx => index::Normalize::Word,
        mdx::Kind::Mdd => index::Normalize::ResourcePath,
    };
    let t = Instant::now();
    Index::build(&dict, norm, &tmp, &mut |_| {})?;
    let size = std::fs::metadata(&tmp)?.len();
    println!("构建索引: {:.2?},索引文件 {:.1} MB", t.elapsed(), size as f64 / 1048576.0);

    let t = Instant::now();
    let ix = Index::load(&tmp)?;
    println!("加载索引(内存映射): {:.2?},{} 个词头", t.elapsed(), ix.len());

    // 抽样:取前缀遍历得到的词作为查询词
    let sample: Vec<String> = ix
        .wildcard("*", usize::MAX)?
        .into_iter()
        .step_by((ix.len() / 2000).max(1))
        .map(|h| h.word)
        .collect();

    let t = Instant::now();
    let mut found = 0;
    for w in &sample {
        found += ix.exact(w).map_or(0, |e| e.len());
    }
    let el = t.elapsed();
    println!("精确查找 {} 次: 共 {:.2?},平均 {:.2?}", sample.len(), el, el / sample.len().max(1) as u32);

    let t = Instant::now();
    let mut bytes = 0usize;
    for w in sample.iter().take(500) {
        if let Some(es) = ix.exact(w) {
            for e in es {
                bytes += dict.read_at(e.block, e.offset, e.len)?.len();
            }
        }
    }
    let el = t.elapsed();
    println!("查找+读取内容 {} 次(冷缓存起步): 共 {:.2?},平均 {:.2?},{} KB", sample.len().min(500), el, el / sample.len().clamp(1, 500) as u32, bytes / 1024);

    let t = Instant::now();
    let mut n = 0;
    for w in sample.iter().take(500) {
        let p: String = w.chars().take(3).collect();
        n += ix.prefix(&p, 20).len();
    }
    let el = t.elapsed();
    println!("前缀联想(取 20 条)500 次: 平均 {:.2?}({n} 条)", el / 500);

    let t = Instant::now();
    for w in sample.iter().take(100) {
        let _ = ix.fuzzy(w, 1, 10);
    }
    println!("编辑距离 1 建议 100 次: 平均 {:.2?}", t.elapsed() / 100);
    let t = Instant::now();
    for w in sample.iter().take(50) {
        let _ = ix.fuzzy(w, 2, 10);
    }
    println!("编辑距离 2 建议 50 次: 平均 {:.2?}", t.elapsed() / 50);

    println!("缓存占用: {:.1} MB;命中词条 {found}", cache.used_bytes() as f64 / 1048576.0);
    drop(ix);
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}

fn check(path: &str) -> R<()> {
    let dict = MdxFile::open(path, BlockCache::new(256 << 20))?;
    let t = Instant::now();
    let keys = dict.read_keys()?;
    println!("读出 {} 个关键字(声明 {}),{:.2?}", keys.len(), dict.num_entries(), t.elapsed());
    let t = Instant::now();
    let mut fails = 0;
    let mut empty = 0;
    for k in &keys {
        match dict.read_range(k.start, k.end) {
            Ok(b) if b.iter().all(|&x| x == 0) => empty += 1,
            Ok(_) => {}
            Err(e) => {
                if fails < 5 {
                    eprintln!("失败: {} → {e}", k.key);
                }
                fails += 1;
            }
        }
    }
    println!("读取全部词条: {:.2?},失败 {fails},空内容 {empty}", t.elapsed());
    Ok(())
}

fn library(paths: &[String]) -> R<Library> {
    if paths.is_empty() {
        return Err("请在最后列出词典文件".into());
    }
    let cache = mdx::BlockCache::new(256 << 20);
    let t = Instant::now();
    let mut dicts = Vec::new();
    for p in paths {
        let d = LocalDict::open(Path::new(p), &cache_dir(), cache.clone(), &mut |_, _, _| {})?;
        dicts.push(Arc::new(d));
    }
    eprintln!(
        "[打开 {} 本词典 {:.1?}: {}]",
        dicts.len(),
        t.elapsed(),
        dicts.iter().map(|d| format!("{}(+{} mdd)", d.title(), d.mdd_paths().count())).collect::<Vec<_>>().join(" / ")
    );
    Ok(Library::new(dicts))
}

fn qbench(lib: &Library) -> R<()> {
    let words = [
        "go", "went", "gone", "studies", "running", "bigger", "happiest", "mice", "children", "better",
        "give up", "gave up", "looked after", "hello", "polish", "Polish", "dictionary", "recieve",
        "xyzzyq", "making", "wolves", "stopped", "teachers'", "analyses", "criteria", "was",
    ];
    let cancel = CancelToken::new();
    // 预热一次,让页缓存和块缓存就位后再计时
    for w in words {
        lib.query_all(w, &cancel);
    }
    let t = Instant::now();
    let rounds = 5;
    for _ in 0..rounds {
        for w in words {
            lib.query_all(w, &cancel);
        }
    }
    let n = (rounds * words.len()) as u32;
    println!("{} 本词典并行查询 {} 次: 平均每次 {:.2?}(热缓存)", lib.dicts().len(), n, t.elapsed() / n);

    let t = Instant::now();
    for w in words {
        let p: String = w.chars().take(2).collect();
        lib.suggest(&p, 30);
    }
    println!("联想归并(取 30 条): 平均 {:.2?}", t.elapsed() / words.len() as u32);

    let t = Instant::now();
    for w in ["recieve", "dictionery", "xyzzyq", "acommodate"] {
        lib.spelling(w, 8);
    }
    println!("拼写建议: 平均 {:.2?}", t.elapsed() / 4);

    println!("\n各词查询结果(词典序号: 命中词头/方式):");
    for w in words {
        let rs = lib.query_all(w, &cancel);
        let line: Vec<String> = rs
            .iter()
            .map(|r| match &r.outcome {
                Outcome::Found(f) => match &f.via {
                    Via::Direct => format!("{}:{}", r.dict, f.headword),
                    Via::Link { .. } => format!("{}:{}↪", r.dict, f.headword),
                    Via::Lemma { to, .. } => format!("{}:{}←{}", r.dict, f.headword, to),
                },
                Outcome::NotFound => format!("{}:-", r.dict),
                Outcome::Failed(e) => format!("{}:失败 {e}", r.dict),
            })
            .collect();
        println!("  {w:<14} {}", line.join("  "));
    }
    Ok(())
}

/// 词频表:wordfreq 的词形和频率(每行"词 Tab 频率",按频率从高到低) → 按原形合并、按合并后的
/// 频率排序的原形表。只留朗文里有小写词头的词(去掉人名、地名、缩写和网络用语)。
/// 变形(`went`、`studies`)并到原形上;朗文里自己有完整词条的变形(`left`、`building`,
/// 词条超过 15000 字节)单独算一个词。
fn wordlist(tsv: &str, dict: &str, out: &str, limit: usize) -> R<()> {
    use std::collections::{HashMap, HashSet};
    const KEEP: [&str; 4] = ["a", "i", "ok", "okay"];
    let (mdx, ix) = open(dict)?;
    let text = std::fs::read_to_string(tsv)?;
    let forms: Vec<(String, f64)> = text
        .lines()
        .filter_map(|l| {
            let (w, f) = l.split_once('\t')?;
            Some((w.to_string(), f.parse().ok()?))
        })
        .filter(|(w, _)| w.bytes().all(|b| b.is_ascii_lowercase()) && (w.len() > 1 || w == "a" || w == "i"))
        .collect();
    let known: HashSet<&str> = forms.iter().map(|(w, _)| w.as_str()).collect();
    // 词条是不是小写词 w 的:页面标题(`<h1 class="pagetitle" …>home town</h1>`)小写开头,或者
    // 词条里的词头(`<span class="HWD">hel<span class="HYP">…·…</span>lo</span>` → `hello`)有原样的 w。
    // 朗文个别普通词的键和标题是大写的:`sun` 的是 `Sun, The`(和报纸放在一页),`cheer` 的是 `Cheer`,
    // 这时看词头(`NBA, the` 的词头也是大写的,不算);词组的词头里夹着重音记号,这时看标题
    let has_head = |text: &str, w: &str| {
        let title = text
            .split_once("class=\"pagetitle\"")
            .and_then(|(_, rest)| rest.split_once('>'))
            .is_some_and(|(_, t)| t.starts_with(|c: char| c.is_ascii_lowercase()));
        title || text.split("class=\"HWD\">").skip(1).any(|rest| {
            let rest = rest.replace("<span class=\"HYP\"><span class=\"HYP\">·</span></span>", "");
            rest.split('<').next() == Some(w)
        })
    };
    // 跳转(最多跟 3 次)最后到的词条里有没有小写词头。跳到的(逗号、感叹号前的部分)要么是一个单词,
    // 要么去掉空格、连字符后以 w 开头:`cheered` → `Cheer`、`sun` → `Sun, The`、`cafe` → `café`、
    // `centralised` → `centralise` → `centralize`、`riverbed` → `river bed`、`grizzly` → `grizzly bear` 算;
    // `nba` → `NBA, the`、`cd` → `compact disc` 不算
    let link_ok = |w: &str, first: &str| -> bool {
        let mut target = first.trim().to_string();
        for _ in 0..3 {
            let head = target.split(',').next().unwrap_or("").trim().trim_end_matches('!').to_lowercase();
            let single = !head.is_empty() && head.chars().all(char::is_alphabetic);
            if !single && !head.replace(['-', ' '], "").starts_with(w) {
                return false;
            }
            let mut next = None;
            for t in ix.exact(&target).unwrap_or_default().iter().filter(|t| t.key == target) {
                let text = mdx.read_text_at(t.block, t.offset, t.len).unwrap_or_default();
                match text.trim().strip_prefix("@@@LINK=") {
                    Some(n) => next = Some(n.trim().to_string()),
                    None if has_head(&text, &head) => return true,
                    None => {}
                }
            }
            match next {
                Some(n) => target = n,
                None => return false,
            }
        }
        false
    };
    // 朗文里有没有这个词的小写词头,自己的词条有多长(多个同名词条取最长;只是跳转的记 0)
    let entry_len = |w: &str| -> Option<u32> {
        let mut best: Option<u32> = None;
        for e in ix.exact(w)?.iter().filter(|e| e.key.eq_ignore_ascii_case(w)) {
            let text = mdx.read_text_at(e.block, e.offset, e.len).unwrap_or_default();
            let (ok, len) = match text.trim().strip_prefix("@@@LINK=") {
                Some(target) => (link_ok(w, target), 0),
                None => (has_head(&text, w), e.len),
            };
            if ok {
                best = Some(best.map_or(len, |b| b.max(len)));
            }
        }
        best
    };
    let mut sums: HashMap<String, f64> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut add = |lemma: &str, f: f64| {
        if !sums.contains_key(lemma) {
            order.push(lemma.to_string());
        }
        *sums.entry(lemma.to_string()).or_default() += f;
    };
    let mut dropped = 0usize;
    for (w, f) in &forms {
        // 朗文里 a、I、OK 的词头不是小写的原样,单独留下
        let own = if KEEP.contains(&w.as_str()) { Some(u32::MAX) } else { entry_len(w) };
        let big = own.is_some_and(|n| n > 15000);
        let base = if big {
            None
        } else {
            lemma::candidates(w)
                .into_iter()
                .find(|c| known.contains(c.word.as_str()) && entry_len(&c.word).is_some())
                .map(|c| c.word)
        };
        match (base, own) {
            (Some(b), _) => add(&b, *f),
            (None, Some(_)) => add(w, *f),
            (None, None) => dropped += 1,
        }
    }
    let mut lemmas: Vec<(String, f64)> = order.into_iter().map(|w| { let f = sums[&w]; (w, f) }).collect();
    lemmas.sort_by(|a, b| b.1.total_cmp(&a.1));
    lemmas.truncate(limit);
    let mut body = String::new();
    for (w, _) in &lemmas {
        body.push_str(w);
        body.push('\n');
    }
    std::fs::write(out, body)?;
    eprintln!("[{} 个词形,丢掉 {dropped} 个,写出 {} 个原形]", forms.len(), lemmas.len());
    Ok(())
}
