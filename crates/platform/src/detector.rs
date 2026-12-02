//! Ctrl+C+C 的判定:Ctrl 保持按下期间,C 在限定时间内按下两次。
//!
//! 纯状态机,不调用系统接口,键盘钩子把每个按键事件喂进来。
//! 不拦截任何按键:第一次 Ctrl+C 照常完成复制。

/// 一次按键事件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub down: bool,
    /// 系统给的事件时间,毫秒(会回绕)
    pub time_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Ctrl,
    C,
    /// Shift、Alt、Win:按着它们时不算(Ctrl+Shift+C 是另一个快捷键)
    OtherModifier,
    Other,
}

#[derive(Debug)]
pub struct Detector {
    interval_ms: u32,
    ctrl_down: bool,
    c_down: bool,
    other_modifiers: u32,
    /// 本次按住 Ctrl 期间,上一次按下 C 的时间
    last_c: Option<u32>,
}

impl Detector {
    /// `interval_ms`:两次按 C 之间允许的最长间隔。
    pub fn new(interval_ms: u32) -> Self {
        Self { interval_ms, ctrl_down: false, c_down: false, other_modifiers: 0, last_c: None }
    }

    pub fn set_interval(&mut self, interval_ms: u32) {
        self.interval_ms = interval_ms;
    }

    /// 喂入一个按键事件;返回 `true` 表示这一下构成了 Ctrl+C+C。
    pub fn feed(&mut self, e: KeyEvent) -> bool {
        match (e.key, e.down) {
            (Key::Ctrl, true) => {
                // 按住不放时系统会重复发按下事件,不能因此清掉已记下的第一次 C
                if !self.ctrl_down {
                    self.ctrl_down = true;
                    self.last_c = None;
                }
            }
            (Key::Ctrl, false) => {
                self.ctrl_down = false;
                self.last_c = None;
            }
            (Key::C, false) => self.c_down = false,
            (Key::C, true) => {
                // 按住 C 不放产生的重复按下不算第二次
                if self.c_down {
                    return false;
                }
                self.c_down = true;
                if !self.ctrl_down || self.other_modifiers > 0 {
                    self.last_c = None;
                    return false;
                }
                if let Some(prev) = self.last_c
                    && e.time_ms.wrapping_sub(prev) <= self.interval_ms
                {
                    self.last_c = None;
                    return true;
                }
                self.last_c = Some(e.time_ms);
            }
            (Key::OtherModifier, true) => {
                self.other_modifiers += 1;
                self.last_c = None;
            }
            (Key::OtherModifier, false) => self.other_modifiers = self.other_modifiers.saturating_sub(1),
            // 中间夹了别的键(如 Ctrl+C、Ctrl+V、Ctrl+C)不算
            (Key::Other, true) => self.last_c = None,
            (Key::Other, false) => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(d: &mut Detector, events: &[(Key, bool, u32)]) -> Vec<bool> {
        events.iter().map(|&(key, down, time_ms)| d.feed(KeyEvent { key, down, time_ms })).collect()
    }

    use Key::*;

    #[test]
    fn basic_trigger() {
        let mut d = Detector::new(500);
        let r = run(&mut d, &[(Ctrl, true, 0), (C, true, 10), (C, false, 60), (C, true, 200), (C, false, 250), (Ctrl, false, 300)]);
        assert_eq!(r, [false, false, false, true, false, false]);
    }

    #[test]
    fn too_slow() {
        let mut d = Detector::new(500);
        let r = run(&mut d, &[(Ctrl, true, 0), (C, true, 10), (C, false, 60), (C, true, 700), (C, false, 750)]);
        assert!(!r.contains(&true));
        // 第二次虽然超时,但它成为新的"第一次",紧接着再按一次可以触发
        assert!(d.feed(KeyEvent { key: C, down: true, time_ms: 900 }));
    }

    #[test]
    fn ctrl_released_between() {
        let mut d = Detector::new(500);
        let r = run(
            &mut d,
            &[(Ctrl, true, 0), (C, true, 10), (C, false, 50), (Ctrl, false, 60), (Ctrl, true, 100), (C, true, 120)],
        );
        assert!(!r.contains(&true));
    }

    #[test]
    fn key_repeat_is_not_a_second_press() {
        let mut d = Detector::new(500);
        // 按住 Ctrl+C 不放:系统重复发 Ctrl 和 C 的按下事件
        let r = run(
            &mut d,
            &[(Ctrl, true, 0), (C, true, 10), (C, true, 40), (Ctrl, true, 45), (C, true, 70), (C, true, 100)],
        );
        assert!(!r.contains(&true));
        // 松开 C 再按一次才算
        assert!(!d.feed(KeyEvent { key: C, down: false, time_ms: 120 }));
        assert!(d.feed(KeyEvent { key: C, down: true, time_ms: 160 }));
    }

    #[test]
    fn other_key_or_modifier_cancels() {
        let mut d = Detector::new(500);
        let r = run(
            &mut d,
            &[(Ctrl, true, 0), (C, true, 10), (C, false, 40), (Other, true, 60), (Other, false, 80), (C, true, 100)],
        );
        assert!(!r.contains(&true));

        let mut d = Detector::new(500);
        let r = run(
            &mut d,
            &[(Ctrl, true, 0), (OtherModifier, true, 5), (C, true, 10), (C, false, 40), (C, true, 100)],
        );
        assert!(!r.contains(&true));
    }

    #[test]
    fn without_ctrl_and_time_wraparound() {
        let mut d = Detector::new(500);
        assert!(!run(&mut d, &[(C, true, 0), (C, false, 10), (C, true, 50)]).contains(&true));

        let mut d = Detector::new(500);
        let r = run(&mut d, &[(Ctrl, true, u32::MAX - 100), (C, true, u32::MAX - 50), (C, false, u32::MAX - 10), (C, true, 40)]);
        assert_eq!(r.last(), Some(&true));
    }

    #[test]
    fn triggers_again_after_trigger() {
        let mut d = Detector::new(500);
        let r = run(
            &mut d,
            &[
                (Ctrl, true, 0),
                (C, true, 10),
                (C, false, 20),
                (C, true, 100),
                (C, false, 120),
                // 第三下不会马上再触发一次
                (C, true, 200),
                (C, false, 220),
                (C, true, 300),
            ],
        );
        assert_eq!(r, [false, false, false, true, false, false, false, true]);
    }

    /// 两次 C 相隔 `gap` 毫秒是否触发
    fn fires(interval: u32, gap: u32) -> bool {
        let mut d = Detector::new(interval);
        run(&mut d, &[(Ctrl, true, 1000), (C, true, 1010), (C, false, 1020), (C, true, 1010 + gap)]).contains(&true)
    }

    #[test]
    fn a06_interval_bounds() {
        assert!(fires(300, 300));
        assert!(!fires(300, 301));
        assert!(fires(1000, 1000));
        assert!(!fires(1000, 1001));
    }

    #[test]
    fn a06_interval_change_takes_effect() {
        let mut d = Detector::new(500);
        assert!(run(&mut d, &[(Ctrl, true, 0), (C, true, 10), (C, false, 20), (C, true, 410)]).contains(&true));
        d.set_interval(300);
        let r = run(&mut d, &[(Ctrl, false, 420), (Ctrl, true, 1000), (C, true, 1010), (C, false, 1020), (C, true, 1410)]);
        assert!(!r.contains(&true), "改为 300 后 400 毫秒不触发");
    }

    #[test]
    fn a06_single_copy_and_paste_between() {
        let mut d = Detector::new(500);
        assert!(!run(&mut d, &[(Ctrl, true, 0), (C, true, 10), (C, false, 20), (Ctrl, false, 40)]).contains(&true));
        // Ctrl+C、Ctrl+V、Ctrl+C(V 是普通键)
        let r = run(&mut d, &[(Ctrl, true, 100), (C, true, 110), (C, false, 120), (Other, true, 150), (Other, false, 160), (C, true, 200)]);
        assert!(!r.contains(&true));
    }

    #[test]
    fn a06_shift_and_altgr() {
        // Ctrl+Shift+C+C
        let mut d = Detector::new(500);
        let r = run(&mut d, &[(Ctrl, true, 0), (OtherModifier, true, 5), (C, true, 10), (C, false, 20), (C, true, 100)]);
        assert!(!r.contains(&true));
        // AltGr 即 Ctrl+Alt
        let mut d = Detector::new(500);
        let r = run(&mut d, &[(OtherModifier, true, 0), (Ctrl, true, 1), (C, true, 10), (C, false, 20), (C, true, 100)]);
        assert!(!r.contains(&true));
    }

    #[test]
    fn a06_injected_alt_after_trigger() {
        let mut d = Detector::new(500);
        assert!(run(&mut d, &[(Ctrl, true, 0), (C, true, 10), (C, false, 20), (C, true, 100), (C, false, 110)]).contains(&true));
        // 弹框时 screen::activate 注入一次 Alt(按下、松开)
        run(&mut d, &[(OtherModifier, true, 130), (OtherModifier, false, 131), (Ctrl, false, 200)]);
        let r = run(&mut d, &[(Ctrl, true, 1000), (C, true, 1010), (C, false, 1020), (C, true, 1100)]);
        assert_eq!(r.last(), Some(&true));
    }
}
