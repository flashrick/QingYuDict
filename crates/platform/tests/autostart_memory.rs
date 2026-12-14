//! 开机自启动 A-09:进程内的表打开后,开关的读写不碰真实的 Run 键。
//! 单独成一个测试程序:`use_memory_store` 是全局的,不能撤销,不影响别的测试。

use std::path::Path;

use platform::autostart::{self, APPROVED_KEY, RUN_KEY, State, VALUE_NAME, reg};

#[test]
fn a09_memory_store_leaves_real_run_key_alone() {
    let before = (reg::get_string(RUN_KEY, VALUE_NAME).unwrap(), reg::get_binary(APPROVED_KEY, VALUE_NAME).unwrap());
    autostart::use_memory_store();
    assert!(autostart::is_memory_store());
    let exe = Path::new(r"C:\does-not-exist\qingyu.exe");
    assert_eq!(autostart::status(exe).unwrap().1, State::Off, "进程内的表初始为空");
    autostart::set(true, exe).unwrap();
    let (raw, state) = autostart::status(exe).unwrap();
    assert_eq!(state, State::On);
    assert_eq!(raw.run, Some(autostart::format_value(exe)));
    autostart::set(false, exe).unwrap();
    assert_eq!(autostart::status(exe).unwrap().1, State::Off);
    assert!(!autostart::fix_on_startup(exe).unwrap());
    let after = (reg::get_string(RUN_KEY, VALUE_NAME).unwrap(), reg::get_binary(APPROVED_KEY, VALUE_NAME).unwrap());
    assert_eq!(before, after, "真实的 Run 键和启用标记没有变化");
}
