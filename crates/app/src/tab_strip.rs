//! 主窗口和取词框共用的词典标签栏:放不下时可以滚动、拖动,也能展开看全部词典。
//! 验收标准见 `docs/验收/词典标签栏滚动.md`。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use render::theme::TabStyle;
use serde_json::{Value, json};

use crate::store::Tab;
use crate::theme_ui::Look;

/// 按下后移动超过这么多(逻辑像素)才算拖动(设计决定 S-03)
pub(crate) const DRAG_THRESHOLD: f32 = 4.;
/// 两端渐隐的宽度
const FADE_WIDTH: f32 = 24.;
/// 展开面板最多几行(设计决定 S-05)
const LIST_MAX_ROWS: f32 = 4.;

/// 取词框还是主窗口:标签的大小不同
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Size {
    Main,
    Popup,
}

impl Size {
    fn row_height(self) -> f32 {
        match self {
            Size::Main => 36.,
            Size::Popup => ::platform::screen::POPUP_TABS_HEIGHT,
        }
    }
}

/// 拖动的起点
#[derive(Clone, Copy)]
struct Drag {
    start_x: f32,
    start_offset: f32,
}

#[derive(Default)]
pub(crate) struct TabStrip {
    scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    drag: Option<Drag>,
    /// 这次按下之后拖动过:松开时不算点击(下一次按下时清掉)
    dragged: bool,
    pub(crate) list_open: bool,
    /// 上次跟随时的(查询编号, 当前标签)
    followed: Option<(u64, Option<usize>)>,
    /// 排版过几帧(调试状态的 `frames`):检查程序据此等下一帧画完再派发鼠标事件,
    /// 否则命中测试用的还是上一帧的位置
    frames: std::rc::Rc<std::cell::Cell<u64>>,
}

/// 实现了这个 trait 的窗口可以放一个 [`TabStrip`]。
pub(crate) trait TabHost: Sized + 'static {
    fn strip(&self) -> &TabStrip;
    fn strip_mut(&mut self) -> &mut TabStrip;
    fn strip_tabs(&self) -> &[Tab];
    /// 点了某个标签:跳到那本词典
    fn pick_tab(&mut self, key: usize, cx: &mut Context<Self>);
}

// ---------------- 纯函数(单元测试) ----------------
// gpui 的滚动偏移是负数:往右滚了 100 像素时 offset.x 为 -100。下面都用这个约定。

/// 偏移量限制在 [-max, 0]
pub(crate) fn clamp_offset(offset: f32, max: f32) -> f32 {
    offset.clamp(-max.max(0.), 0.)
}

/// 按住拖动了 `dx` 时的偏移量;没超过阈值时返回 `None`(还不算拖动)
pub(crate) fn drag_offset(start_offset: f32, dx: f32, max: f32, already: bool) -> Option<f32> {
    (already || dx.abs() > DRAG_THRESHOLD).then(|| clamp_offset(start_offset + dx, max))
}

/// (左端渐隐, 右端渐隐)
pub(crate) fn fades(offset: f32, max: f32) -> (bool, bool) {
    let offset = clamp_offset(offset, max);
    (offset < -0.5, max > 0.5 && offset > -max + 0.5)
}

/// 放不下:最大偏移超过半个像素
pub(crate) fn overflows(max: f32) -> bool {
    max > 0.5
}

/// 当前标签或查询变了才跟随(设计决定 S-06)
pub(crate) fn needs_follow(prev: Option<(u64, Option<usize>)>, now: (u64, Option<usize>)) -> bool {
    prev != Some(now)
}

impl TabStrip {
    fn offset(&self) -> f32 {
        f32::from(self.scroll.offset().x)
    }

    fn max(&self) -> f32 {
        f32::from(self.scroll.max_offset().x)
    }

    /// 每次画之前调用:当前标签或查询变了时,把当前标签滚进视野(S-04)。
    /// 换了查询时先回到最左边,再滚到当前标签。
    pub(crate) fn sync(&mut self, query: u64, tabs: &[Tab], active: Option<usize>) {
        let now = (query, active);
        if !needs_follow(self.followed, now) {
            return;
        }
        if self.followed.map(|f| f.0) != Some(query) {
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.list_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.followed = Some(now);
        if let Some(i) = active.and_then(|k| tabs.iter().position(|t| t.key == k)) {
            self.scroll.scroll_to_item(i);
        }
    }

    fn start_drag(&mut self, x: f32) {
        self.drag = Some(Drag { start_x: x, start_offset: self.offset() });
        self.dragged = false;
    }

    /// 返回是否改变了偏移量
    fn move_drag(&mut self, x: f32, pressed: bool) -> bool {
        let Some(d) = self.drag else { return false };
        if !pressed {
            self.drag = None;
            return false;
        }
        let Some(offset) = drag_offset(d.start_offset, x - d.start_x, self.max(), self.dragged) else { return false };
        self.dragged = true;
        self.scroll.set_offset(point(px(offset), px(0.)));
        true
    }

    fn end_drag(&mut self) {
        self.drag = None;
    }

    /// 整个露出来的标签的序号
    fn visible(&self, count: usize) -> Vec<usize> {
        let view = self.scroll.bounds();
        let off = clamp_offset(self.offset(), self.max());
        (0..count)
            .filter(|&i| {
                self.scroll.bounds_for_item(i).is_some_and(|b| {
                    let left = f32::from(b.left()) + off;
                    let right = f32::from(b.right()) + off;
                    left >= f32::from(view.left()) - 0.5 && right <= f32::from(view.right()) + 0.5
                })
            })
            .collect()
    }

    /// 调试状态的 `tab_strip`
    pub(crate) fn debug_state(&self, tabs: &[Tab]) -> Value {
        let max = self.max();
        let (left, right) = fades(self.offset(), max);
        let visible: Vec<usize> = self.visible(tabs.len()).into_iter().filter_map(|i| tabs.get(i).map(|t| t.key)).collect();
        json!({
            "offset": 0. - clamp_offset(self.offset(), max),
            "max_offset": max,
            "overflow": overflows(max),
            "fade_left": left,
            "fade_right": right,
            "list_button": overflows(max) || self.list_open,
            "list_open": self.list_open,
            "dragging": self.drag.is_some() && self.dragged,
            "frames": self.frames.get(),
            "visible": visible,
        })
    }

    /// 调试接口派发鼠标事件用:标签栏中间的点(窗口坐标)
    pub(crate) fn strip_center(&self) -> Option<Point<Pixels>> {
        let b = self.scroll.bounds();
        (b.size.width > px(0.)).then(|| b.center())
    }

    /// 调试接口派发鼠标事件用:第 `i` 个标签现在的中心(窗口坐标,已算上滚动)
    pub(crate) fn tab_center(&self, i: usize) -> Option<Point<Pixels>> {
        let b = self.scroll.bounds_for_item(i)?;
        let off = clamp_offset(self.offset(), self.max());
        Some(point(b.center().x + px(off), b.center().y))
    }

    pub(crate) fn toggle_list(&mut self) {
        self.list_open = !self.list_open;
    }
}

/// 调试接口的 `tab_strip` 操作(验收文档 W 组)。在窗口的更新之外调用:滚轮和拖动派发的是
/// 真实的鼠标事件,和真实鼠标走同一套处理;按钮和面板调用与点击相同的函数。
pub(crate) fn debug_op<T: TabHost>(
    view: &Entity<T>,
    op: crate::debug::server::StripOp,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    use crate::debug::server::StripOp;
    let mouse_move = |position, pressed_button| PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, ..Default::default() });
    match op {
        StripOp::Frame => window.refresh(),
        StripOp::ToggleList => view.update(cx, |t, cx| {
            t.strip_mut().toggle_list();
            cx.notify();
        }),
        StripOp::Pick(key) => view.update(cx, |t, cx| {
            if !t.strip().list_open {
                return Err("展开面板没有打开".to_string());
            }
            if !t.strip_tabs().iter().any(|x| x.key == key) {
                return Err(format!("没有编号为 {key} 的标签"));
            }
            t.strip_mut().list_open = false;
            t.pick_tab(key, cx);
            cx.notify();
            Ok(())
        })?,
        StripOp::Wheel(lines) => {
            let p = view.read(cx).strip().strip_center().ok_or("标签栏还没有画出来")?;
            window.dispatch_event(mouse_move(p, None), cx);
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent { position: p, delta: ScrollDelta::Lines(point(0., lines)), ..Default::default() }),
                cx,
            );
        }
        StripOp::Drag { dx, from } => {
            let strip = view.read(cx).strip();
            let p = match from {
                Some(i) => strip.tab_center(i).ok_or_else(|| format!("没有第 {i} 个标签"))?,
                None => strip.strip_center().ok_or("标签栏还没有画出来")?,
            };
            let at = |f: f32| point(p.x + px(dx * f), p.y);
            let left = Some(MouseButton::Left);
            window.dispatch_event(mouse_move(p, None), cx);
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, click_count: 1, ..Default::default() }),
                cx,
            );
            window.dispatch_event(mouse_move(at(0.5), left), cx);
            window.dispatch_event(mouse_move(at(1.), left), cx);
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at(1.), click_count: 1, ..Default::default() }),
                cx,
            );
        }
    }
    Ok(())
}

/// 一个标签
fn tab_element<T: TabHost>(
    id: &'static str,
    t: &Tab,
    active: bool,
    look: &Look,
    size: Size,
    close_list: bool,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let d = t.key;
    let style = look.theme.shape.tabs;
    let mut tab = div()
        .id((id, d))
        .flex_shrink_0()
        .whitespace_nowrap()
        .cursor_pointer()
        .rounded(look.radius)
        .text_color(look.shell_muted)
        .hover(|s| s.text_color(look.shell_text))
        .on_click(cx.listener(move |this, _, _, cx| {
            let strip = this.strip_mut();
            // 拖动之后松开不算点击(S-02)
            if strip.dragged {
                return;
            }
            if close_list {
                strip.list_open = false;
            }
            this.pick_tab(d, cx);
        }))
        .flex()
        .items_center()
        .gap_1()
        .child(t.title.clone())
        // 在线词典的结果还没到时,标签先出现,名字后面带一个转动的小圆环(第 7 阶段 D6)
        .when(t.loading, |el| {
            el.child(gpui_kit::component::spinner::Spinner::new().xsmall().color(look.shell_muted))
        });
    tab = match size {
        Size::Main => tab.px_2p5().py_1().text_sm(),
        Size::Popup => tab.px_2().py_0p5().text_xs(),
    };
    if active {
        tab = match style {
            TabStyle::BoldText => tab.text_color(look.shell_text).font_weight(FontWeight::BOLD),
            TabStyle::Underline => {
                tab.rounded(px(0.)).text_color(look.shell_text).border_b(look.line).border_color(look.accent)
            }
            TabStyle::SoftPill => tab.bg(look.accent_soft).text_color(look.accent),
            TabStyle::Segmented => tab.bg(look.shell_text).text_color(look.shell_bg),
            TabStyle::Pills => {
                tab.rounded_full().bg(look.accent).text_color(look.accent_on).font_weight(FontWeight::BOLD)
            }
        };
    } else if style == TabStyle::Pills && size == Size::Main {
        tab = tab.rounded_full().border_1().border_color(look.shell_line);
    }
    tab
}

fn fade(look: &Look, left: bool) -> Div {
    let solid = look.shell_bg;
    let clear = Hsla { a: 0., ..solid };
    let (from, to) = if left { (solid, clear) } else { (clear, solid) };
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(FADE_WIDTH))
        .map(|el| if left { el.left_0() } else { el.right_0() })
        .bg(linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.)))
}

/// 每排版一帧加一(两种布局都放一个)
fn frame_counter(frames: &std::rc::Rc<std::cell::Cell<u64>>) -> impl IntoElement {
    let frames = frames.clone();
    canvas(move |_, _, _| frames.set(frames.get() + 1), |_, _, _, _| {}).absolute().size_0()
}

/// 画标签栏。`trailing` 是右端的东西(主窗口的星标)。
pub(crate) fn render<T: TabHost>(
    strip: &TabStrip,
    tabs: &[Tab],
    active: Option<usize>,
    look: &Look,
    size: Size,
    trailing: Option<AnyElement>,
    cx: &mut Context<T>,
) -> AnyElement {
    render_aligned(strip, tabs, active, look, size, trailing, false, cx)
}

/// 翻译页两边各留出的宽度:右端的"复制译文"(和放不下时的列表按钮)放在右边这块里,
/// 左边留同样宽,标签才居中在整行的正中,和上面的"翻译"按钮对齐
const CENTER_RESERVE: f32 = 120.;

/// 标签居中的标签栏(翻译页的引擎标签)。放不下时和 `render` 一样从左排、能拖动
pub(crate) fn render_centered<T: TabHost>(
    strip: &TabStrip,
    tabs: &[Tab],
    active: Option<usize>,
    look: &Look,
    size: Size,
    trailing: Option<AnyElement>,
    cx: &mut Context<T>,
) -> AnyElement {
    render_aligned(strip, tabs, active, look, size, trailing, true, cx)
}

#[allow(clippy::too_many_arguments)]
fn render_aligned<T: TabHost>(
    strip: &TabStrip,
    tabs: &[Tab],
    active: Option<usize>,
    look: &Look,
    size: Size,
    trailing: Option<AnyElement>,
    center: bool,
    cx: &mut Context<T>,
) -> AnyElement {
    let row_h = size.row_height();
    let max = strip.max();
    let overflow = overflows(max);
    let list_button = overflow || strip.list_open;
    let button = list_button.then(|| {
        Button::new("tab-list-toggle")
            .ghost()
            // 调大(A-07:150% 缩放下太小):主窗口用标准大小(32px,标签行高 36px),取词框 24px(行高 32px)
            .when(size == Size::Popup, |b| b.small())
            .icon(if strip.list_open { IconName::ChevronUp } else { IconName::ChevronDown })
            // 提示往左弹:往下会伸进词条区,被 WebView2 的原生窗口挡住(B-05)
            .tooltip_placement(gpui_kit::component::Placement::Left)
            .tooltip(if strip.list_open { "收起" } else { "全部词典" })
            .on_click(cx.listener(|this, _, _, cx| {
                this.strip_mut().toggle_list();
                cx.notify();
            }))
    });
    let right = h_flex().h(px(row_h)).flex_shrink_0().gap_1().items_center().children(button).children(trailing);

    if strip.list_open {
        // 展开面板:所有标签分几行排开,把词条区往下推(设计决定 S-04)
        let list = div()
            .id("tab-list")
            .track_scroll(&strip.list_scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_w_0()
            .max_h(px(row_h * LIST_MAX_ROWS))
            .child(
                h_flex()
                    .flex_wrap()
                    .px_2()
                    .gap_x_1()
                    .children(tabs.iter().map(|t| {
                        h_flex()
                            .h(px(row_h))
                            .items_center()
                            .child(tab_element("tab-in-list", t, active == Some(t.key), look, size, true, cx))
                    })),
            );
        return h_flex()
            .relative()
            .flex_shrink_0()
            .pr_2()
            .items_start()
            .child(list)
            .child(right)
            .child(frame_counter(&strip.frames))
            .into_any_element();
    }

    let (fade_left, fade_right) = fades(strip.offset(), max);
    let drawn = (overflow, fade_left, fade_right);
    let scroll = strip.scroll.clone();
    let entity = cx.entity();
    let strip_row = h_flex()
        .id("tab-strip")
        .track_scroll(&strip.scroll)
        .overflow_x_scroll()
        .size_full()
        .px_2()
        .gap_1()
        .items_center()
        .when(center && !overflow, |r| r.justify_center())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, _, _| this.strip_mut().start_drag(f32::from(e.position.x))),
        )
        .children(tabs.iter().map(|t| tab_element("tab", t, active == Some(t.key), look, size, false, cx)));

    // 排版之后:放不下 / 渐隐的情况和这一帧画的不一样时再画一次(刚换了一组标签、刚跟随过);
    // 拖动时的移动和松开在整个窗口上收,出了标签栏也继续(S-02)
    let watcher = canvas(
        move |_, window, _| {
            let max = f32::from(scroll.max_offset().x);
            let (l, r) = fades(f32::from(scroll.offset().x), max);
            if (overflows(max), l, r) != drawn {
                window.refresh();
            }
        },
        move |_, _, window, _| {
            let e = entity.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    e.update(cx, |this, cx| {
                        if this.strip_mut().move_drag(f32::from(ev.position.x), ev.dragging()) {
                            cx.notify();
                        }
                    });
                }
            });
            // 任何地方按下鼠标都清掉"刚拖动过":原来只在标签栏上按下时才清,
            // 拖过一次之后,展开面板里的标签怎么点都没反应(B-10)
            let e = entity.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    e.update(cx, |this, _| this.strip_mut().dragged = false);
                }
            });
            let e = entity.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    e.update(cx, |this, _| this.strip_mut().end_drag());
                }
            });
        },
    )
    .absolute()
    .size_0();

    let strip_box = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(strip_row)
        .when(fade_left, |el| el.child(fade(look, true)))
        .when(fade_right, |el| el.child(fade(look, false)))
        .child(watcher)
        .child(frame_counter(&strip.frames));
    if center {
        // 两边各留 CENTER_RESERVE,右端的东西放在右边那块里靠右
        return h_flex()
            .h(px(row_h))
            .flex_shrink_0()
            .items_center()
            .child(div().w(px(CENTER_RESERVE)).flex_shrink_0())
            .child(strip_box)
            .child(h_flex().w(px(CENTER_RESERVE)).flex_shrink_0().pr_2().justify_end().child(right))
            .into_any_element();
    }
    h_flex()
        .h(px(row_h))
        .flex_shrink_0()
        .pr_2()
        .items_center()
        .child(strip_box)
        .child(right)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`:它会把 gpui 的 `test` 宏带进来,和标准的 #[test] 冲突
    use super::{clamp_offset, drag_offset, fades, needs_follow, overflows};

    #[test]
    fn a02_clamp_and_drag() {
        assert_eq!(clamp_offset(10., 100.), 0.);
        assert_eq!(clamp_offset(-150., 100.), -100.);
        assert_eq!(clamp_offset(-50., 100.), -50.);
        assert_eq!(clamp_offset(-50., 0.), 0., "放得下时不能滚");
        assert_eq!(clamp_offset(-50., -3.), 0.);
        // 阈值
        assert_eq!(drag_offset(0., -4., 100., false), None);
        assert_eq!(drag_offset(0., 4., 100., false), None);
        assert_eq!(drag_offset(0., -5., 100., false), Some(-5.));
        assert_eq!(drag_offset(-20., 3., 100., true), Some(-17.), "已经在拖了,小的移动也算");
        // 上下限
        assert_eq!(drag_offset(-20., -500., 100., false), Some(-100.));
        assert_eq!(drag_offset(-20., 500., 100., false), Some(0.));
    }

    #[test]
    fn a02_fades() {
        assert_eq!(fades(0., 0.), (false, false), "放得下");
        assert_eq!(fades(0., 200.), (false, true), "在最左边");
        assert_eq!(fades(-100., 200.), (true, true));
        assert_eq!(fades(-200., 200.), (true, false), "在最右边");
        assert_eq!(fades(-300., 200.), (true, false), "越界按最右边算");
        assert!(!overflows(0.3) && overflows(1.));
    }

    #[test]
    fn a02_follow() {
        assert!(needs_follow(None, (1, Some(0))));
        assert!(!needs_follow(Some((1, Some(0))), (1, Some(0))), "没变化不跟随:用户拖开后不被拉回");
        assert!(needs_follow(Some((1, Some(0))), (1, Some(3))), "当前标签变了");
        assert!(needs_follow(Some((1, Some(0))), (2, Some(0))), "查询变了");
    }
}
