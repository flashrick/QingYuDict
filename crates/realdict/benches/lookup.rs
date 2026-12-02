//! 第 2 阶段验收 D 组:性能基准。
//!
//! ```text
//! cargo bench -p realdict
//! ```
//!
//! 跑完后把各项的平均耗时与阈值比较,超出即以非零状态退出。
//! 阈值见 docs/验收/第2阶段-mdx与index.md。测试词典目录不存在时打印"跳过"并退出。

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

    use criterion::{BatchSize, Criterion};
    use index::{Index, Normalize};
    use mdx::MdxFile;
    use realdict::thresholds::{Item, MS, US, check, fmt, mean_ns};
    use realdict::{TempDir, cache, dict_path, dicts, open_indexed, read_entry};

    const THRESHOLDS: &[Item] = &[
        ("open", "D-01", "打开词典", 5.0 * MS),
        ("build_index", "D-02", "首次建索引", 1000.0 * MS),
        ("load_index", "D-03", "加载已有索引", 2.0 * MS),
        ("exact", "D-04", "精确查找", 20.0 * US),
        ("prefix_20", "D-05", "前缀联想取 20 条", 50.0 * US),
        ("lookup_read_cold", "D-06", "查找并读取词条(冷块缓存)", 1.0 * MS),
        ("fuzzy_d1", "D-07", "拼写建议,距离 1", 5.0 * MS),
        ("fuzzy_d2", "D-07", "拼写建议,距离 2", 30.0 * MS),
    ];
    /// D-08:最大词典与最小词典的精确查找耗时之比上限。
    const MAX_SIZE_RATIO: f64 = 3.0;

    const WORDS: &[&str] = &["hello", "dictionary", "went", "apple", "zebra", "make up", "colour", "the"];

    fn out_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/criterion-stage2")
    }

    pub fn run() {
        let bench_mode = std::env::args().any(|a| a == "--bench");
        let mut c = Criterion::default()
            .output_directory(&out_dir())
            .warm_up_time(Duration::from_secs(1))
            .measurement_time(Duration::from_secs(3))
            .configure_from_args();

        let tmp = TempDir::new("bench");
        let ldoce = dict_path(dicts::LDOCE);
        let (dict, ix) = open_indexed(dicts::LDOCE, &tmp);
        let (_small_dict, small_ix) = open_indexed(dicts::UTRW, &tmp);
        let ix_path = ix.path().to_path_buf();

        c.bench_function("open", |b| b.iter(|| MdxFile::open(black_box(&ldoce), cache()).unwrap()));

        let mut g = c.benchmark_group("slow");
        g.sample_size(10).measurement_time(Duration::from_secs(5));
        let build_out = tmp.path().join("bench-build.qyx");
        g.bench_function("build_index", |b| {
            b.iter(|| Index::build(&dict, Normalize::Word, &build_out, &mut |_| {}).unwrap())
        });
        g.finish();

        c.bench_function("load_index", |b| b.iter(|| Index::load(black_box(&ix_path)).unwrap()));

        let mut i = 0usize;
        c.bench_function("exact", |b| {
            b.iter(|| {
                i = (i + 1) % WORDS.len();
                ix.exact(black_box(WORDS[i]))
            })
        });

        c.bench_function("prefix_20", |b| b.iter(|| ix.prefix(black_box("appl"), 20)));

        // 冷块缓存:每次迭代前重新打开词典(新的空缓存),只计查找 + 解压 + 读取。
        // 文件本身在系统的页缓存里,不含磁盘读取。
        let mut i = 0usize;
        c.bench_function("lookup_read_cold", |b| {
            b.iter_batched(
                || {
                    i = (i + 1) % WORDS.len();
                    (MdxFile::open(&ldoce, cache()).unwrap(), WORDS[i])
                },
                |(d, w)| {
                    let es = ix.exact(w).expect("样本词应存在");
                    read_entry(&d, &es[0])
                },
                BatchSize::PerIteration,
            )
        });

        c.bench_function("fuzzy_d1", |b| b.iter(|| ix.fuzzy(black_box("recieve"), 1, 20).unwrap()));
        c.bench_function("fuzzy_d2", |b| b.iter(|| ix.fuzzy(black_box("dictionery"), 2, 20).unwrap()));

        // D-08:同一个词在最大和最小的词典里各查一次。
        let common = ["mistake", "error", "big", "small", "happy", "fear", "old"]
            .into_iter()
            .find(|w| ix.exact(w).is_some() && small_ix.exact(w).is_some())
            .expect("两本词典应有共同的词");
        c.bench_function("exact_largest", |b| b.iter(|| ix.exact(black_box(common))));
        c.bench_function("exact_smallest", |b| b.iter(|| small_ix.exact(black_box(common))));

        c.final_summary();

        if bench_mode {
            eprintln!(
                "\n词典: 朗文 5++ {} 个词头 / USE THE RIGHT WORD {} 个词头;D-08 用词: {common}",
                ix.len(),
                small_ix.len()
            );
            if !check_thresholds() {
                std::process::exit(1);
            }
        }
    }

    fn check_thresholds() -> bool {
        let dir = out_dir();
        let mut ok = check(&dir, &["slow"], THRESHOLDS);
        match (mean_ns(&dir, &[], "exact_largest"), mean_ns(&dir, &[], "exact_smallest")) {
            (Some(big), Some(small)) => {
                let ratio = big / small;
                let pass = ratio <= MAX_SIZE_RATIO;
                ok &= pass;
                eprintln!(
                    "D-08   精确查找 最大/最小词典 {} / {} = {ratio:.2} 倍(上限 {MAX_SIZE_RATIO})  {}",
                    fmt(big),
                    fmt(small),
                    if pass { "通过" } else { "超出阈值" }
                );
            }
            _ => {
                ok = false;
                eprintln!("D-08   未运行");
            }
        }
        eprintln!("{}", if ok { "
性能阈值: 全部通过" } else { "
性能阈值: 有项目超出或未运行" });
        ok
    }
}
