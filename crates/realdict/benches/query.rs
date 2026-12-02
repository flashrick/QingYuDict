//! 第 3 阶段验收 P 组:词形还原和多词典查询的性能基准。
//!
//! ```text
//! cargo bench -p realdict --bench query
//! ```
//!
//! 跑完后把各项的平均耗时与阈值比较,超出即以非零状态退出。
//! 阈值见 docs/验收/第3阶段-lemma与dict-core.md。测试词典目录不存在时打印"跳过"并退出。

#[cfg(not(has_test_dicts))]
fn main() {
    eprintln!("跳过:未找到测试词典目录(QINGYU_TEST_DICTS),性能基准没有运行");
}

#[cfg(has_test_dicts)]
fn main() {
    bench::run();
}

#[cfg(has_test_dicts)]
mod bench {
    use std::hint::black_box;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use criterion::Criterion;
    use dict_core::CancelToken;
    use realdict::thresholds::{Item, MS, US, check};
    use realdict::{TempDir, cache, dict_path, five_dicts, library, open_local};

    const THRESHOLDS: &[Item] = &[
        ("query_5_dicts", "P-01", "5 本并行查一个词", 3.0 * MS),
        ("suggest_30", "P-02", "联想归并取 30 条", 0.5 * MS),
        ("spelling", "P-03", "拼写建议", 60.0 * MS),
        ("open_5_dicts", "P-04", "打开 5 本词典(索引已存在)", 20.0 * MS),
        ("lemma_candidates", "P-05", "生成词形还原候选", 20.0 * US),
    ];

    const SAMPLES: &[&str] = &[
        "studies", "bigger", "happiest", "mice", "children", "gave up", "looked after", "teachers'", "analyses",
        "criteria", "was", "went",
    ];
    const MISSPELLED: &[&str] = &["recieve", "dictionery", "acommodate", "wierd", "beleive", "goverment", "teh"];

    fn out_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/criterion-stage3")
    }

    pub fn run() {
        let bench_mode = std::env::args().any(|a| a == "--bench");
        let mut c = Criterion::default()
            .output_directory(&out_dir())
            .warm_up_time(Duration::from_secs(1))
            .measurement_time(Duration::from_secs(3))
            .configure_from_args();

        let tmp = TempDir::new("bench-query");
        // 先打开一次,把 5 本词典(及朗文的 MDD)的索引建好
        let lib = library(&tmp);
        let paths: Vec<PathBuf> = five_dicts().iter().map(|f| dict_path(f)).collect();
        let cancel = CancelToken::new();

        c.bench_function("open_5_dicts", |b| {
            b.iter(|| {
                let cache = cache();
                paths.iter().map(|p| open_local(p, &tmp, &cache)).collect::<Vec<_>>()
            })
        });

        let mut i = 0usize;
        c.bench_function("query_5_dicts", |b| {
            b.iter(|| {
                i = (i + 1) % SAMPLES.len();
                lib.query_all(black_box(SAMPLES[i]), &cancel)
            })
        });

        c.bench_function("suggest_30", |b| b.iter(|| lib.suggest(black_box("appl"), 30)));

        let mut i = 0usize;
        c.bench_function("spelling", |b| {
            b.iter(|| {
                i = (i + 1) % MISSPELLED.len();
                lib.spelling(black_box(MISSPELLED[i]), 10)
            })
        });

        let mut i = 0usize;
        c.bench_function("lemma_candidates", |b| {
            b.iter(|| {
                i = (i + 1) % SAMPLES.len();
                lemma::candidates(black_box(SAMPLES[i]))
            })
        });

        c.final_summary();

        if bench_mode {
            let ok = check(&out_dir(), &[], THRESHOLDS);
            eprintln!("{}", if ok { "\n性能阈值: 全部通过" } else { "\n性能阈值: 有项目超出或未运行" });
            if !ok {
                std::process::exit(1);
            }
        }
    }
}
