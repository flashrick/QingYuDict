//! 第 4 阶段验收 T-01、T-02:生成页面、回复资源的性能基准。
//!
//! ```text
//! cargo bench -p realdict --bench render
//! ```
//!
//! 跑完后把各项的平均耗时与阈值比较,超出即以非零状态退出。
//! 阈值见 docs/验收/第4阶段-render与主窗口.md。测试词典目录不存在时打印"跳过"并退出。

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
    use std::sync::Arc;
    use std::time::Duration;

    use criterion::Criterion;
    use dict_core::{CancelToken, Library, Outcome, Via};
    use realdict::thresholds::{Item, MS, US, check};
    use realdict::{TempDir, cache, dict_path, dicts, find_dict, open_local};
    use render::page::{self, LemmaHint, Section};
    use render::protocol::{self, Provider};
    use render::{StyleSheet, Theme};

    const THRESHOLDS: &[Item] = &[
        ("page_went_3_dicts", "T-01", "生成 went 的结果页和 3 个词条页", 0.5 * MS),
        ("resource_lm5style", "T-02", "从 MDD 取 LM5style.css 并回复", 10.0 * US),
    ];

    fn out_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/criterion-stage4")
    }

    /// 与程序里 `PageStore` 提供资源的方式相同:按词典编号到词典库里取
    struct Res(Arc<Library>);

    impl Provider for Res {
        fn page(&self, _: u64) -> Option<String> {
            None
        }
        fn entry(&self, _: u64, _: usize) -> Option<String> {
            None
        }
        fn resource(&self, dict: usize, path: &str) -> Option<Vec<u8>> {
            self.0.dicts().get(dict)?.resource(path).ok().flatten()
        }
        fn theme_css(&self) -> String {
            Theme::preset(9).map(|t| t.css()).unwrap_or_default()
        }
        fn user_style(&self, _: usize) -> String {
            String::new()
        }
    }

    pub fn run() {
        let bench_mode = std::env::args().any(|a| a == "--bench");
        let mut c = Criterion::default()
            .output_directory(&out_dir())
            .warm_up_time(Duration::from_secs(1))
            .measurement_time(Duration::from_secs(3))
            .configure_from_args();

        let tmp = TempDir::new("bench-render");
        let cache = cache();
        let files = [dicts::LDOCE.to_string(), find_dict("牛津高阶", ".mdx"), dicts::C21.to_string()];
        let lib = Arc::new(Library::new(files.iter().map(|f| Arc::new(open_local(&dict_path(f), &tmp, &cache))).collect()));
        let sheets: Vec<Option<StyleSheet>> =
            lib.dicts().iter().map(|d| d.stylesheet().map(StyleSheet::parse).filter(|s| !s.is_empty())).collect();
        let titles: Vec<String> = lib.dicts().iter().map(|d| d.title().to_string()).collect();

        // T-01 不含查询:先查好,只量生成页面(与 PageStore::run_query 查完之后的部分相同)
        let results = lib.query_all("went", &CancelToken::new());
        let found: Vec<_> = results
            .iter()
            .filter_map(|r| match &r.outcome {
                Outcome::Found(f) => Some((r.dict, f)),
                _ => None,
            })
            .collect();
        assert_eq!(found.len(), 3, "went 应在 3 本词典里都查到");

        c.bench_function("page_went_3_dicts", |b| {
            b.iter(|| {
                let mut entries = Vec::new();
                let mut sections = Vec::new();
                for (dict, f) in &found {
                    let articles: Vec<String> = f
                        .articles
                        .iter()
                        .map(|a| match &sheets[*dict] {
                            Some(s) => s.apply(&a.text),
                            None => a.text.clone(),
                        })
                        .collect();
                    entries.push(page::entry_page(*dict, &articles));
                    let hint = match &f.via {
                        Via::Lemma { from, to, .. } => Some(LemmaHint { from, to }),
                        _ => None,
                    };
                    sections.push(Section { dict: *dict, title: &titles[*dict], pending: false, local: true, hint });
                }
                black_box((page::result_page(1, "went", &sections), entries))
            })
        });

        // T-02:热缓存(先取一次)
        let provider = Res(lib.clone());
        let warm = protocol::route(&provider, "/res/0/LM5style.css");
        assert_eq!(warm.status, 200, "朗文的 MDD 里应有 LM5style.css");
        c.bench_function("resource_lm5style", |b| b.iter(|| protocol::route(&provider, black_box("/res/0/LM5style.css"))));

        c.final_summary();

        if bench_mode {
            eprintln!("\nLM5style.css {} 字节", warm.body.len());
            let ok = check(&out_dir(), &[], THRESHOLDS);
            eprintln!("{}", if ok { "\n性能阈值: 全部通过" } else { "\n性能阈值: 有项目超出或未运行" });
            if !ok {
                std::process::exit(1);
            }
        }
    }
}
