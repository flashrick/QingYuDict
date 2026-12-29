//! 轻语(QingYuDict)主程序。
//!
//! 词典列表和主题保存在 `%APPDATA%\QingYuDict\settings.toml`,在设置页里管理。
//! 开发时也可以在命令行参数里直接给出 `.mdx` 路径:这时只用这些词典,
//! 并且不把改动写回配置文件。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai_analysis;
mod ai_cache;
mod ai_correct;
mod ai_diff;
mod ai_popup;
mod analyze_history;
mod analyze_page;
mod autostart_ui;
mod capture;
mod counts;
mod debug;
mod favorites_page;
mod flow;
mod folder_scan;
mod history;
mod manager;
mod md_style;
mod browser_host;
mod mcp_host;
mod nav;
mod notices;
mod open_error;
mod reading_history;
mod reading_page;
mod popup;
mod select;
mod select_flow;
mod selection;
mod sentences;
mod settings_page;
mod shortcut_page;
mod shortcuts;
mod sidebar;
mod snapshot;
mod speak;
mod speech_ui;
mod startup;
mod store;
mod styling;
mod sync_ui;
mod tab_strip;
mod theme_ui;
mod translate_page;
mod translate_session;
mod translators;
mod tts_ui;
mod tray;
mod self_update;
mod update_mode;
mod vocab;
mod vocab_page;
mod webview;
mod window;
mod words_db;
mod wordlog;

use std::path::PathBuf;

use gpui_kit::component::TitleBar;
use gpui_kit::*;
use settings::Settings;

use store::Store;
use window::MainWindow;

/// 所有词典共用的内容块缓存上限
pub(crate) const BLOCK_CACHE_BYTES: usize = 256 << 20;

fn main() {
    // 计时的起点(架构文档 7.5.6);只有调试接口打开时才用到
    let started = (std::time::Instant::now(), std::time::SystemTime::now());
    // 最先看命令行:更新模式在数据目录、单实例锁之前分出去(自动更新验收 D3、U-10、U-11)
    let dict_args = match update::cli::parse(std::env::args_os().skip(1).collect()) {
        Ok(update::cli::Mode::Apply { stage, install, wait_pid, restart }) => {
            std::process::exit(update_mode::apply(&stage, &install, wait_pid, restart))
        }
        Ok(update::cli::Mode::Relaunch { pid, install, updates }) => {
            std::process::exit(update_mode::relaunch(pid, &install, &updates))
        }
        Ok(update::cli::Mode::Normal { dict_args, after_update, autostart }) => {
            if let Some(a) = after_update {
                crate::self_update::set_after_update(a);
            }
            autostart_ui::set_launched(autostart);
            dict_args
        }
        Err(e) => {
            eprintln!("轻语词典:{e}");
            std::process::exit(2);
        }
    };
    // 最先决定数据目录:之后所有可写路径都从这里取(架构文档 7.5.2)。
    // QINGYU_DATA_DIR 写错时直接退出,不退回用户的真实目录。
    let dirs = match settings::DataDirs::from_env() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("轻语词典:{e}");
            std::process::exit(2);
        }
    };
    let test_mode = dirs.is_test();

    // 单实例(托盘与图标验收 T4):在读设置、创建任何窗口之前。
    // 实例标识由数据目录算出,测试实例与用户的程序互不影响。
    let key = ::platform::instance::instance_key(&dirs.config);
    match ::platform::instance::acquire(&key) {
        Ok(::platform::instance::Acquire::First(lock)) => {
            // 锁要一直持有到进程结束
            Box::leak(Box::new(lock));
        }
        // 开机自启动时已经在运行(比如用户先手动打开了):什么也不做,不弹出已有的主窗口(开机自启动 W-04)
        Ok(::platform::instance::Acquire::AlreadyRunning) if autostart_ui::launched() => std::process::exit(0),
        Ok(::platform::instance::Acquire::AlreadyRunning) => hand_off_and_exit(&key, &dict_args),
        // 取不到锁时照常启动(最坏是出现两个实例),不因此打不开程序
        Err(e) => eprintln!("轻语词典:{e}"),
    }
    tray::set_instance_key(key);

    if test_mode {
        // 测试模式下密钥只在内存里,不读也不写凭据管理器
        ::platform::secrets::use_memory_store();
        // 开机自启动的开关也只记在内存里,不碰真实的 Run 键(开机自启动 A-09)
        ::platform::autostart::use_memory_store();
        // 朗读照常播放,但不出声
        ::platform::speech::mute();
    }
    let webview_dir = dirs.webview();
    settings::init_dirs(dirs);

    // U-32:没有 WebView2 运行时就什么也显示不了;提示下载地址后退出,而不是一闪而过
    if let Err(e) = wry::webview_version() {
        if test_mode {
            eprintln!("轻语词典:找不到 WebView2 运行时:{e}");
        } else {
            ::platform::elevate::message(
                "轻语词典",
                "轻语词典需要 Microsoft Edge WebView2 运行时,这台电脑上没有找到。

                 请从下面的地址下载安装(选\"常青版引导程序\"),然后重新打开轻语词典:
                 https://developer.microsoft.com/microsoft-edge/webview2/",
                true,
            );
        }
        std::process::exit(6);
    }

    // 开机自启动指向的程序已不存在(文件夹被移动过)时改成这一个(开机自启动 A-06)
    autostart_ui::fix_on_startup();

    let args: Vec<PathBuf> = dict_args.into_iter().map(PathBuf::from).collect();

    // 配置文件读不出来时用默认配置启动,并且不覆盖那个文件,留给用户检查(startup.rs)
    let boot = startup::decide(args, Settings::load(&settings::settings_path()).map_err(|e| e.to_string()));

    // 调试接口和远程调试端口在启动时一起决定(架构文档 7.5.1):
    // 远程调试端口是 WebView2 环境的启动参数,主窗口和取词框共用一个环境
    let startup = debug::decide(&boot.settings);
    webview::init_env(webview::WebViewEnv::new(webview_dir, startup.devtools_port));
    if startup.api {
        debug::recorder::start(started.0, started.1);
    }
    debug::init(startup);

    ::platform::speech::set_accent(&boot.settings.speech_accent);
    let (theme, theme_error) = styling::load_theme(boot.settings.theme);
    let store = Store::new(theme.clone());

    // 组件库的图标(标题栏按钮、窗口控制按钮)来自这里,必须显式注册。
    // 用完整图标集:默认的那一小套里没有图钉(取词框的固定按钮)。
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets::new(""));
    app.run(move |cx| {
        gpui_kit::init(cx);
        // 打包的 Inter、Nunito 要在应用主题(选界面字体)之前注册
        theme_ui::register_fonts(cx);
        theme_ui::apply(&theme, cx);

        let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
        // 开机自启动:只进托盘,主窗口建好但不显示、不抢焦点
        let hidden = autostart_ui::launched();
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(800.), px(520.))),
            ..TitleBar::window_options()
        };
        if hidden {
            options.show = false;
            options.focus = false;
        }
        let (window_handle, main) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(store, boot, window, cx))
        })
        .expect("打开窗口失败");
        // 保底:主窗口真的被销毁时退出程序。平时关闭只是隐藏到托盘(tray.rs),
        // 但 gpui 在 App 正被借用时会跳过"能否关闭"的询问、直接销毁窗口;取词和调试接口都挂在主窗口上,
        // 与其留下一个没有窗口、也不能取词的进程(第 4 阶段复测时的问题),不如退出。
        // gpui 默认在"最后一个窗口关闭"时才退出,而取词框预先建好的隐藏备用窗口一直在,所以要自己处理。
        let main_id = window_handle.window_id();
        cx.on_window_closed(move |cx, id| {
            if id == main_id {
                tray::quit(cx);
            }
        })
        .detach();
        // 窗口标题:标题栏是自己画的,看不到它,但任务栏按钮的文字、Alt+Tab、任务管理器"进程"页
        // 显示的都是它(用户实测 2026-11-14:没设时这几处都是空的)
        let title = if test_mode { "轻语词典(测试模式)" } else { "轻语词典" };
        let _ = window_handle.update(cx, |_, window, _| window.set_window_title(title));
        if hidden {
            // 第一次从托盘显示时要在正常的位置和大小(见 autostart_ui::place_hidden)
            let _ = window_handle.update(cx, |_, window, cx| {
                let hwnd = main.read(cx).own_hwnd;
                autostart_ui::place_hidden(hwnd, bounds, window.scale_factor());
            });
        } else if !test_mode {
            // 测试模式不抢前台
            cx.activate(true);
        }

        if let Some(e) = theme_error {
            main.update(cx, |view, cx| view.add_notice(e, cx));
        }
    });
}

/// 已有实例在运行:把命令行交给它(它会显示主窗口),然后退出。
/// 这一路上不读设置、不建目录、不写文件。
fn hand_off_and_exit(key: &str, dict_args: &[std::ffi::OsString]) -> ! {
    let args: Vec<String> = dict_args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let msg = tray::Handoff::activate(args, exe, std::process::id()).encode();
    match ::platform::instance::hand_off(key, &msg) {
        Ok(pid) => {
            // 开发时 `cargo run` 了新版本却看到旧版本,多半是这个原因
            eprintln!("轻语词典:已有实例在运行(进程号 {pid}),本次启动只激活了它");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("轻语词典:已有实例在运行,但没能激活它:{e}");
            std::process::exit(4);
        }
    }
}

