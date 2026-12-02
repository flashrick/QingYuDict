//! 测试词典目录存在时打开 `has_test_dicts`,否则依赖真实词典的测试标记为 ignored,
//! 在 `cargo test` 的输出里显示为跳过,而不是通过。

use std::path::Path;

const DEFAULT_DIR: &str = r"D:\Program Files\pack_en\content";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(has_test_dicts)");
    println!("cargo::rerun-if-env-changed=QINGYU_TEST_DICTS");
    let dir = std::env::var("QINGYU_TEST_DICTS").unwrap_or_else(|_| DEFAULT_DIR.to_string());
    println!("cargo::rustc-env=QINGYU_TEST_DICTS_RESOLVED={dir}");
    if Path::new(&dir).is_dir() {
        println!("cargo::rerun-if-changed={dir}");
        println!("cargo::rustc-cfg=has_test_dicts");
    } else {
        println!("cargo::warning=未找到测试词典目录 {dir},依赖真实词典的测试将被跳过");
    }
}
