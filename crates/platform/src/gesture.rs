//! 双击和拖选的识别(第 10 阶段 D1,A-01 ~ A-04)。
//!
//! 纯状态机,与 `detector` 同样的写法:鼠标钩子把事件喂进来,吐出手势。
//! 事件里带着"按下时光标是不是文字光标(I 形)"、所在的顶层窗口、修饰键和时间,
//! 这些在钩子里只在按下、松开时取(C-15),移动事件不需要喂进来。

/// 来自触摸和笔的鼠标事件,`dwExtraInfo` 的高 24 位是这个值(A-04)
pub const TOUCH_SIGNATURE: usize = 0xFF51_5700;
pub const TOUCH_MASK: usize = 0xFFFF_FF00;

/// 按住超过这么久不算拖选(A-03)
pub const MAX_HOLD_MS: u32 = 30_000;

pub fn is_touch(extra_info: usize) -> bool {
    extra_info & TOUCH_MASK == TOUCH_SIGNATURE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    LeftDown,
    LeftUp,
    /// 右键、中键、侧键按下
    OtherDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    pub x: i32,
    pub y: i32,
    /// 系统给的事件时间,毫秒(会回绕)
    pub time_ms: u32,
    /// 这时的光标是系统的 I 形光标
    pub ibeam: bool,
    /// 鼠标下的顶层窗口
    pub root: isize,
    /// Ctrl、Alt、Shift、Win 中有按着的
    pub modifiers: bool,
    /// 来自触摸或笔
    pub touch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// 双击:第二次松开的位置
    Double { at: (i32, i32), hwnd: isize },
    /// 拖选:按下和松开的位置
    Drag { from: (i32, i32), to: (i32, i32), hwnd: isize },
}

impl Gesture {
    /// 松开鼠标的位置(小图标、取词框的位置据此定)
    pub fn at(&self) -> (i32, i32) {
        match *self {
            Self::Double { at, .. } => at,
            Self::Drag { to, .. } => to,
        }
    }

    pub fn hwnd(&self) -> isize {
        match *self {
            Self::Double { hwnd, .. } | Self::Drag { hwnd, .. } => hwnd,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Double { .. } => "double",
            Self::Drag { .. } => "drag",
        }
    }
}

/// 识别用的参数。双击时间和范围启动时从系统取;最短拖动距离由灵敏度和缩放决定(物理像素)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    pub double_time_ms: u32,
    pub double_cx: i32,
    pub double_cy: i32,
    pub min_drag_px: i32,
}

impl Default for Params {
    fn default() -> Self {
        Self { double_time_ms: 500, double_cx: 4, double_cy: 4, min_drag_px: 20 }
    }
}

#[derive(Debug, Clone, Copy)]
struct Down {
    x: i32,
    y: i32,
    time_ms: u32,
    ibeam: bool,
    root: isize,
    /// 这是双击的第二次按下
    second: bool,
}

#[derive(Debug, Clone, Copy)]
struct Click {
    x: i32,
    y: i32,
    /// 这一次按下的时间(双击时间从两次按下算起)
    time_ms: u32,
    root: isize,
}

/// 没有识别出手势的原因(状态里的计数用)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    NotIbeam,
    Modifiers,
    Touch,
}

#[derive(Debug, Default)]
pub struct Recognizer {
    pub params: Params,
    down: Option<Down>,
    last_click: Option<Click>,
    /// 最近一次不处理的原因
    pub last_skip: Option<Skip>,
}

fn dist2(a: (i32, i32), b: (i32, i32)) -> i64 {
    let (dx, dy) = (i64::from(a.0 - b.0), i64::from(a.1 - b.1));
    dx * dx + dy * dy
}

impl Recognizer {
    pub fn new(params: Params) -> Self {
        Self { params, ..Default::default() }
    }

    fn reset(&mut self) {
        self.down = None;
        self.last_click = None;
    }

    /// 喂入一个事件;识别出手势时返回它。
    pub fn feed(&mut self, e: MouseEvent) -> Option<Gesture> {
        if e.touch {
            // 触摸和笔不算,也不和鼠标的点击拼成双击(A-04)
            self.reset();
            self.last_skip = Some(Skip::Touch);
            return None;
        }
        match e.kind {
            MouseKind::OtherDown => {
                self.reset();
                None
            }
            MouseKind::LeftDown => {
                if e.modifiers {
                    self.reset();
                    self.last_skip = Some(Skip::Modifiers);
                    return None;
                }
                let p = &self.params;
                let second = self.last_click.is_some_and(|c| {
                    e.time_ms.wrapping_sub(c.time_ms) <= p.double_time_ms
                        && (e.x - c.x).abs() <= p.double_cx
                        && (e.y - c.y).abs() <= p.double_cy
                        && e.root == c.root
                });
                self.down = Some(Down { x: e.x, y: e.y, time_ms: e.time_ms, ibeam: e.ibeam, root: e.root, second });
                None
            }
            MouseKind::LeftUp => {
                let d = self.down.take()?;
                let held = e.time_ms.wrapping_sub(d.time_ms);
                let min = i64::from(self.params.min_drag_px.max(1));
                let moved = dist2((d.x, d.y), (e.x, e.y));
                // 拖选(含双击后按住拖动,A-02)
                if moved >= min * min {
                    self.last_click = None;
                    if !d.ibeam {
                        self.last_skip = Some(Skip::NotIbeam);
                        return None;
                    }
                    if e.root != d.root || held > MAX_HOLD_MS || e.modifiers {
                        return None;
                    }
                    return Some(Gesture::Drag { from: (d.x, d.y), to: (e.x, e.y), hwnd: d.root });
                }
                if d.second {
                    // 第三次点击不再算双击
                    self.last_click = None;
                    if !d.ibeam {
                        self.last_skip = Some(Skip::NotIbeam);
                        return None;
                    }
                    if e.modifiers {
                        return None;
                    }
                    return Some(Gesture::Double { at: (e.x, e.y), hwnd: d.root });
                }
                self.last_click = Some(Click { x: d.x, y: d.y, time_ms: d.time_ms, root: d.root });
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: isize = 0x100;

    fn ev(kind: MouseKind, x: i32, y: i32, t: u32) -> MouseEvent {
        MouseEvent { kind, x, y, time_ms: t, ibeam: true, root: W, modifiers: false, touch: false }
    }

    fn click(r: &mut Recognizer, x: i32, y: i32, t: u32) -> Option<Gesture> {
        assert_eq!(r.feed(ev(MouseKind::LeftDown, x, y, t)), None);
        r.feed(ev(MouseKind::LeftUp, x, y, t + 50))
    }

    fn rec() -> Recognizer {
        Recognizer::new(Params { double_time_ms: 500, double_cx: 4, double_cy: 4, min_drag_px: 20 })
    }

    /// A-01:双击
    #[test]
    fn a01_double() {
        let mut r = rec();
        assert_eq!(click(&mut r, 100, 100, 1000), None);
        assert_eq!(click(&mut r, 102, 101, 1500), Some(Gesture::Double { at: (102, 101), hwnd: W }), "间隔 500 毫秒正好算");
        // 501 毫秒不算
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        assert_eq!(click(&mut r, 100, 100, 1501), None);
        // 位置超出范围
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        assert_eq!(click(&mut r, 105, 100, 1200), None);
        // 第二次按下不是文字光标
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        r.feed(MouseEvent { ibeam: false, ..ev(MouseKind::LeftDown, 100, 100, 1200) });
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 100, 100, 1250)), None);
        assert_eq!(r.last_skip, Some(Skip::NotIbeam));
        // 右键、中键打断
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        r.feed(ev(MouseKind::OtherDown, 100, 100, 1100));
        assert_eq!(click(&mut r, 100, 100, 1200), None);
        // 第三次点击不再算
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        assert!(click(&mut r, 100, 100, 1200).is_some());
        assert_eq!(click(&mut r, 100, 100, 1400), None);
    }

    /// A-02:修饰键、不同的顶层窗口、双击后拖动
    #[test]
    fn a02_double_exclusions() {
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        r.feed(MouseEvent { modifiers: true, ..ev(MouseKind::LeftDown, 100, 100, 1200) });
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 100, 100, 1250)), None);
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        r.feed(MouseEvent { root: 0x200, ..ev(MouseKind::LeftDown, 100, 100, 1200) });
        assert_eq!(r.feed(MouseEvent { root: 0x200, ..ev(MouseKind::LeftUp, 100, 100, 1250) }), None);
        // 双击后拖动:给出 Drag
        let mut r = rec();
        click(&mut r, 100, 100, 1000);
        r.feed(ev(MouseKind::LeftDown, 100, 100, 1200));
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 160, 100, 1600)), Some(Gesture::Drag { from: (100, 100), to: (160, 100), hwnd: W }));
    }

    /// A-03:拖选
    #[test]
    fn a03_drag() {
        let mut r = rec();
        r.feed(ev(MouseKind::LeftDown, 0, 0, 10));
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 12, 16, 400)), Some(Gesture::Drag { from: (0, 0), to: (12, 16), hwnd: W }), "直线距离 20");
        r.feed(ev(MouseKind::LeftDown, 0, 0, 1000));
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 12, 15, 1400)), None, "不到 20");
        // 不同的顶层窗口
        r.feed(ev(MouseKind::LeftDown, 0, 0, 3000));
        assert_eq!(r.feed(MouseEvent { root: 0x300, ..ev(MouseKind::LeftUp, 100, 0, 3400) }), None);
        // 按下时不是文字光标(拖文件、拖标题栏)
        r.feed(MouseEvent { ibeam: false, ..ev(MouseKind::LeftDown, 0, 0, 5000) });
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 100, 0, 5400)), None);
        assert_eq!(r.last_skip, Some(Skip::NotIbeam));
        // 修饰键
        r.feed(MouseEvent { modifiers: true, ..ev(MouseKind::LeftDown, 0, 0, 7000) });
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 100, 0, 7400)), None);
        // 按住超过 30 秒
        r.feed(ev(MouseKind::LeftDown, 0, 0, 9000));
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 100, 0, 9000 + MAX_HOLD_MS + 1)), None);
        // 灵敏度改了最短距离
        r.params.min_drag_px = 5;
        r.feed(ev(MouseKind::LeftDown, 0, 0, 50_000));
        assert!(r.feed(ev(MouseKind::LeftUp, 5, 0, 50_100)).is_some());
        // 没有按下就松开
        assert_eq!(r.feed(ev(MouseKind::LeftUp, 5, 0, 50_200)), None);
    }

    /// A-04:触摸和笔;时间回绕
    #[test]
    fn a04_touch_and_wrap() {
        assert!(is_touch(0xFF51_5780));
        assert!(!is_touch(0x5159_4443));
        assert!(!is_touch(0));
        let mut r = rec();
        r.feed(MouseEvent { touch: true, ..ev(MouseKind::LeftDown, 0, 0, 10) });
        assert_eq!(r.feed(MouseEvent { touch: true, ..ev(MouseKind::LeftUp, 100, 0, 400) }), None);
        assert_eq!(r.last_skip, Some(Skip::Touch));
        // 回绕前后的双击
        let mut r = rec();
        click(&mut r, 100, 100, u32::MAX - 100);
        assert!(click(&mut r, 100, 100, 200).is_some());
        // 回绕前后的拖选
        r.feed(ev(MouseKind::LeftDown, 0, 0, u32::MAX - 10));
        assert!(r.feed(ev(MouseKind::LeftUp, 100, 0, 300)).is_some());
    }
}
