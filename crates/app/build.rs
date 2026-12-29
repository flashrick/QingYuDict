//! 1. 测试词典目录存在时打开 `has_test_dicts`(与 `crates/realdict/build.rs` 相同),
//!    否则依赖真实词典的单元测试(`store.rs` 的 R-11)标记为 ignored,而不是通过。
//! 2. 把图标和版本信息编进 `qingyu.exe`(托盘与图标验收 T1)。
//! 3. VC++ 运行库静态链接进 `qingyu.exe`(自动更新验收 U-31、D9):干净的 Windows 没有
//!    `VCRUNTIME140.dll`,解压即可运行。UCRT 仍用系统自带的(Windows 10 起都有)。
//! 4. 主线程的栈加到 8 MB。

use std::path::{Path, PathBuf};

const DEFAULT_DIR: &str = r"D:\Program Files\pack_en\content";

fn main() {
    test_dicts();
    resources();
    static_vcruntime();
    stack_size();
}

/// 主线程的栈从默认的 1 MB 加到 8 MB(只是预留地址空间,用到才占内存)。gpui 的渲染函数在调试构建里
/// 每层都很大,"设置 · 同步"的确认行这样嵌套深的界面会溢出。Zed 也是这样做的。
fn stack_size() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
    }
}

/// 与 Tauri 的 `static_vcruntime` 相同的链接参数;只影响本包的程序(`-bins`),不影响测试程序。
/// 不用 `RUSTFLAGS=+crt-static`:它会改变所有依赖的哈希,整棵依赖树都要重编(D9)。
fn static_vcruntime() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for arg in [
        "/NODEFAULTLIB:msvcrt.lib",
        "/NODEFAULTLIB:msvcrtd.lib",
        "/NODEFAULTLIB:vcruntime.lib",
        "/NODEFAULTLIB:vcruntimed.lib",
        "/NODEFAULTLIB:libucrt.lib",
        "/NODEFAULTLIB:libucrtd.lib",
        "/DEFAULTLIB:libcmt.lib",
        "/DEFAULTLIB:libvcruntime.lib",
        "/DEFAULTLIB:ucrt.lib",
    ] {
        println!("cargo::rustc-link-arg-bins={arg}");
    }
}

fn test_dicts() {
    println!("cargo::rustc-check-cfg=cfg(has_test_dicts)");
    println!("cargo::rerun-if-env-changed=QINGYU_TEST_DICTS");
    let dir = std::env::var("QINGYU_TEST_DICTS").unwrap_or_else(|_| DEFAULT_DIR.to_string());
    println!("cargo::rustc-env=QINGYU_TEST_DICTS_RESOLVED={dir}");
    if Path::new(&dir).is_dir() {
        println!("cargo::rerun-if-changed={dir}");
        println!("cargo::rustc-cfg=has_test_dicts");
    } else {
        println!("cargo::warning=未找到测试词典目录 {dir},app 里依赖真实词典的测试将被跳过");
    }
}

fn resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let res = manifest.join("resources");
    let template = res.join("qingyu.rc.in");
    let icons = ["qingyu.ico", "tray-dark.ico", "tray-light.ico"].map(|n| res.join("icons").join(n));
    println!("cargo::rerun-if-changed={}", template.display());
    for i in &icons {
        println!("cargo::rerun-if-changed={}", i.display());
    }

    // .rc 里的字符串要把 `\` 写成 `\\`
    let rc_path = |p: &Path| p.display().to_string().replace('\\', "\\\\");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let part = |k: &str| std::env::var(k).unwrap();
    let text = std::fs::read_to_string(&template)
        .unwrap()
        .replace("@ICON_APP@", &rc_path(&icons[0]))
        .replace("@ICON_TRAY_DARK@", &rc_path(&icons[1]))
        .replace("@ICON_TRAY_LIGHT@", &rc_path(&icons[2]))
        .replace("@V1@", &part("CARGO_PKG_VERSION_MAJOR"))
        .replace("@V2@", &part("CARGO_PKG_VERSION_MINOR"))
        .replace("@V3@", &part("CARGO_PKG_VERSION_PATCH"))
        .replace("@VERSION@", &version);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("qingyu.rc");
    std::fs::write(&out, text).unwrap();

    // 编不出资源时让构建失败,而不是悄悄生成一个没有图标的程序
    if let Err(e) = embed_resource::compile(&out, embed_resource::NONE).manifest_required() {
        panic!("编译程序资源失败: {e}");
    }
}
