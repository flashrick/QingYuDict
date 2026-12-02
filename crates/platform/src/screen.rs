//! 鼠标位置、显示器可用区域、窗口定位与置顶。坐标一律是物理像素。

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowRect, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 鼠标所在的显示器。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    /// 整个显示器的范围
    pub area: Rect,
    /// 可用区域(去掉任务栏)
    pub work: Rect,
    /// 缩放比例,1.0 即 96 DPI
    pub scale: f32,
}

/// 鼠标当前位置。
pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: 传入有效的输出指针。
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// 某个点所在(或最近)的显示器。
pub fn monitor_at(x: i32, y: i32) -> Monitor {
    // SAFETY: 结构体大小已填好;MONITOR_DEFAULTTONEAREST 保证返回有效的显示器句柄。
    unsafe {
        monitor_info(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST))
    }
}

fn rect(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// SAFETY: `hmon` 必须是有效的显示器句柄。
unsafe fn monitor_info(hmon: HMONITOR) -> Monitor {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: 结构体大小已填好,输出指针有效。
    unsafe {
        let _ = GetMonitorInfoW(hmon, &mut info);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    Monitor { area: rect(info.rcMonitor), work: rect(info.rcWork), scale: dx as f32 / 96.0 }
}

/// 所有显示器。调用的进程要先按显示器感知缩放([`set_dpi_aware`]),否则坐标会被系统换算。
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: data 是下面传入的 Vec 的指针,回调期间有效;hmon 由系统给出。
        unsafe { (*(data.0 as *mut Vec<Monitor>)).push(monitor_info(hmon)) };
        BOOL(1)
    }
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: 回调只在本调用期间被调用,list 的指针在此期间有效。
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut list as isize));
    }
    list
}

/// 让本进程按显示器感知缩放(坐标一律是物理像素)。测试程序操作别的窗口前调用。
pub fn set_dpi_aware() {
    // SAFETY: 无指针参数;已经设置过时调用失败,忽略即可。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// 把窗口放到所有窗口的最下面(不激活)。
pub fn send_to_back(window: isize) {
    // SAFETY: 句柄无效时调用失败,无副作用。
    unsafe {
        let _ = SetWindowPos(hwnd(window), Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// 取词框与鼠标之间留的距离(物理像素,未乘缩放)。
const GAP: i32 = 12;

/// 取词框的布局常数(逻辑像素,设计文档第 5 节、架构文档 7.2)
pub const POPUP_WIDTH: f32 = 380.;
pub const POPUP_BAR_HEIGHT: f32 = 34.;
pub const POPUP_TABS_HEIGHT: f32 = 32.;
pub const POPUP_MIN_HEIGHT: f32 = 240.;
pub const POPUP_MAX_HEIGHT: f32 = 560.;
/// 拖边框改大小时的最小尺寸
pub const POPUP_MIN_SIZE: (f32, f32) = (320., 240.);

/// 取词框在鼠标的哪一边
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Below => "below",
            Side::Above => "above",
        }
    }
}

/// 取词框的外框位置和大小(物理像素),以及它在鼠标的哪一边。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub side: Side,
    /// 在这一边最高能长到多高而不盖住鼠标所在的点(两边都放不下最高高度时,是这一边的空间)
    pub limit: i32,
}

impl Placement {
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

/// 取词框的最高外框高度:560 × 缩放 + 边框,且不超过可用区域的高度。
pub fn popup_max_height(scale: f32, frame_h: i32, work: Rect) -> i32 {
    ((POPUP_MAX_HEIGHT * scale).round() as i32 + frame_h).min(work.bottom - work.top)
}

/// 取词框的外框宽度:380 × 缩放 + 边框,且不超过可用区域的宽度。
pub fn popup_width(scale: f32, frame_w: i32, work: Rect) -> i32 {
    ((POPUP_WIDTH * scale).round() as i32 + frame_w).min(work.right - work.left)
}

/// 按内容算外框高度(D3):内容 + 顶栏 + 标签栏(没有标签时为 0)+ 2,夹在 240 ~ 560 之间,
/// 乘缩放、加边框,再不超过可用区域的高度。
pub fn popup_height(content: f32, has_tabs: bool, scale: f32, frame_h: i32, work: Rect) -> i32 {
    let chrome = POPUP_BAR_HEIGHT + if has_tabs { POPUP_TABS_HEIGHT } else { 0. } + 2.;
    let logical = (content + chrome).clamp(POPUP_MIN_HEIGHT, POPUP_MAX_HEIGHT);
    ((logical * scale).round() as i32 + frame_h).min(work.bottom - work.top)
}

/// 算出取词框的位置(D3)。`size` 是一开始的外框大小,`max_h` 是它最高能长到多高。
///
/// 用最高高度判断鼠标下方放不放得下:放得下就放在鼠标右下方,否则放在鼠标上方
/// (框的下边离鼠标 12 像素,之后变高时向上长),这样框长高之后也不会盖住刚选中的词。
/// 两边都放不下时放在空间大的一边,贴可用区域的边。右边放不下时向左收。
pub fn place_popup(cursor: (i32, i32), size: (i32, i32), max_h: i32, work: Rect) -> Placement {
    let ww = work.right - work.left;
    let wh = work.bottom - work.top;
    let w = size.0.min(ww).max(1);
    let h = size.1.min(wh).max(1);
    let max_h = max_h.max(h).min(wh);

    let mut x = cursor.0 + GAP;
    if x + w > work.right {
        x = work.right - w;
    }
    x = x.max(work.left);

    let below_top = cursor.1 + GAP;
    let above_bottom = cursor.1 - GAP;
    let (below_room, above_room) = (work.bottom - below_top, above_bottom - work.top);
    let side = if below_top + max_h <= work.bottom {
        Side::Below
    } else if above_bottom - max_h >= work.top {
        Side::Above
    } else if below_room >= above_room {
        Side::Below
    } else {
        Side::Above
    };
    let y = match side {
        Side::Below => below_top,
        Side::Above => above_bottom - h,
    };
    let y = y.min(work.bottom - h).max(work.top);
    // 两边都放不下最高高度:只长到这一边的空间,不盖住鼠标(空间比现在的高度还小时没办法)
    let limit = if below_top + max_h <= work.bottom || above_bottom - max_h >= work.top {
        max_h
    } else {
        match side {
            Side::Below => below_room,
            Side::Above => above_room,
        }
        .max(h)
    };
    Placement { x, y, w, h, side, limit }
}

/// 高度变了之后的位置:在下方的框上边不动、向下长;在上方的框下边不动、向上长。
/// 始终不超出可用区域。
pub fn regrow(p: &Placement, new_h: i32, work: Rect) -> Placement {
    let h = new_h.min(p.limit).min(work.bottom - work.top).max(1);
    let y = match p.side {
        Side::Below => p.y,
        Side::Above => p.bottom() - h,
    };
    let y = y.min(work.bottom - h).max(work.top);
    Placement { y, h, ..*p }
}

/// 窗口圆角(Windows 11 的 `DWMWA_WINDOW_CORNER_PREFERENCE`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    Square,
    Small,
    Round,
}

impl Corner {
    /// 按风格的窗口圆角(逻辑像素)选:0 不圆角,2 ~ 7 小圆角,8 及以上圆角
    pub fn for_radius(radius: f32) -> Corner {
        if radius < 1.0 {
            Corner::Square
        } else if radius < 8.0 {
            Corner::Small
        } else {
            Corner::Round
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Corner::Square => "square",
            Corner::Small => "small",
            Corner::Round => "round",
        }
    }
}

/// 设置窗口圆角。系统不支持(Windows 10)时调用失败,返回假。
pub fn set_corner(window: isize, corner: Corner) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
    };
    let value = match corner {
        Corner::Square => DWMWCP_DONOTROUND,
        Corner::Small => DWMWCP_ROUNDSMALL,
        Corner::Round => DWMWCP_ROUND,
    };
    // SAFETY: 指针指向局部变量,长度与它一致;句柄无效时调用只是失败。
    unsafe {
        DwmSetWindowAttribute(
            hwnd(window),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        )
        .is_ok()
    }
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// 移动窗口并设置大小,不改变层级和激活状态。
pub fn move_window(window: isize, x: i32, y: i32, w: i32, h: i32) {
    // SAFETY: 窗口句柄无效时调用只是失败。
    unsafe {
        let _ = SetWindowPos(hwnd(window), None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// 窗口当前的位置和大小。
pub fn window_rect(window: isize) -> Option<Rect> {
    let mut r = windows::Win32::Foundation::RECT::default();
    // SAFETY: 传入有效的输出指针;句柄无效时返回错误。
    unsafe { GetWindowRect(hwnd(window), &mut r).ok()? };
    Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

/// 截下一个窗口的画面(包括里面的 WebView)。返回(宽, 高, RGBA 像素)。
/// 窗口被别的窗口挡住、不在前台时也能截到。
pub fn capture_window(window: isize) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};

    let r = window_rect(window)?;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
        return None;
    }
    // SAFETY: 标准的 GDI 截图流程;每个取得的句柄都在返回前释放,
    // 像素缓冲区的大小与位图信息头里声明的一致。
    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bitmap = CreateCompatibleBitmap(screen_dc, w, h);
        let old = SelectObject(mem_dc, bitmap.into());
        // 2 = PW_RENDERFULLCONTENT:连同用硬件合成的内容(WebView2)一起画出来
        let printed = PrintWindow(hwnd(window), mem_dc, PRINT_WINDOW_FLAGS(2)).as_bool();

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // 负的高度:从上到下的行顺序
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem_dc, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);

        SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        if !printed || lines == 0 {
            return None;
        }
        // 系统给的是 BGRA,且透明度无意义;转成不透明的 RGBA
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Some((w as u32, h as u32, pixels))
    }
}

/// 设置或取消置顶。
pub fn set_topmost(window: isize, topmost: bool) {
    let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: 同上。
    unsafe {
        let _ = SetWindowPos(hwnd(window), Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// 显示窗口(不激活)或隐藏窗口。
pub fn show_window(window: isize, show: bool) {
    // SAFETY: 同上。
    unsafe {
        let _ = ShowWindow(hwnd(window), if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

/// 客户区左上角在屏幕上的位置,以及客户区大小(物理像素)。
pub fn client_rect_on_screen(window: isize) -> Option<Rect> {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut c = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: 只读查询,输出指针有效。
    unsafe {
        GetClientRect(hwnd(window), &mut c).ok()?;
        if !ClientToScreen(hwnd(window), &mut origin).as_bool() {
            return None;
        }
    }
    Some(Rect { left: origin.x, top: origin.y, right: origin.x + c.right, bottom: origin.y + c.bottom })
}

/// 窗口外框比客户区多出的宽和高(边框),物理像素。
pub fn frame_extra(window: isize) -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut c = RECT::default();
    // SAFETY: 只读查询。
    let ok = unsafe { GetClientRect(hwnd(window), &mut c) }.is_ok();
    match (ok, window_rect(window)) {
        (true, Some(w)) => ((w.right - w.left) - (c.right - c.left), (w.bottom - w.top) - (c.bottom - c.top)),
        _ => (0, 0),
    }
}

/// 给无边框的窗口加上可拖动改大小的边框(`WS_THICKFRAME`)。
/// gpui 的 PopUp 类窗口不管 `is_resizable`,样式里没有边框;加上之后左、右、下三边的拖动区
/// 在客户区之外(子窗口如 WebView 盖不住),上边由 gpui 自己判断(要求创建时 `is_resizable` 为真)。
pub fn make_resizable(window: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SetWindowLongPtrW, WS_THICKFRAME,
    };
    // SAFETY: 改本程序窗口的样式;句柄无效时调用只是失败。
    unsafe {
        let style = GetWindowLongPtrW(hwnd(window), GWL_STYLE);
        SetWindowLongPtrW(hwnd(window), GWL_STYLE, style | WS_THICKFRAME.0 as isize);
        let _ = SetWindowPos(
            hwnd(window),
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// 重新显示隐藏的窗口,保持隐藏前的大小、位置和最大化状态;最小化的再恢复。
/// 不用 `SW_SHOWNOACTIVATE` / `SW_SHOWNORMAL`:它们会把最大化的窗口还原成普通大小。
pub fn reveal_window(window: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SW_SHOW};
    // SAFETY: 同上。
    unsafe {
        let _ = ShowWindow(hwnd(window), SW_SHOW);
        if IsIconic(hwnd(window)).as_bool() {
            let _ = ShowWindow(hwnd(window), SW_RESTORE);
        }
    }
}

/// 窗口是否可见(`IsWindowVisible`;最小化的窗口也算可见)。
pub fn is_visible(window: isize) -> bool {
    // SAFETY: 只读查询;句柄无效时返回假。
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd(window)).as_bool() }
}

/// 把窗口放到前台。
///
/// 系统只允许"刚收到过用户输入"的进程抢前台,否则请求会被拒绝(任务栏按钮闪烁)。
/// 被拒绝时注入一次 Alt 键再试,这是通行的绕过办法(gpui 自己激活窗口时也这样做)。
/// 不用 gpui 的 `activate_window`:它会顺带把窗口恢复到创建时的位置和大小,
/// 把我们刚按鼠标位置摆好的取词框挪走。
pub fn activate(window: isize) -> bool {
    // SAFETY: 句柄无效时调用只是失败。
    unsafe {
        if SetForegroundWindow(hwnd(window)).as_bool() && is_foreground(window) {
            return true;
        }
        // 注入按键统一在 input.rs(第 10 阶段 G-06),带本程序的标记
        crate::input::tap_alt();
        SetForegroundWindow(hwnd(window)).as_bool()
    }
}

/// 窗口是否最小化。
pub fn is_minimized(window: isize) -> bool {
    // SAFETY: 只读查询;句柄无效时返回假。
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd(window)).as_bool() }
}

/// 当前的前台窗口句柄(没有时为 0)。
pub fn foreground_window() -> isize {
    // SAFETY: 无参数的系统调用。
    unsafe { GetForegroundWindow().0 as isize }
}

/// 该窗口现在是不是前台窗口。
pub fn is_foreground(window: isize) -> bool {
    // SAFETY: 无参数的系统调用。
    unsafe { GetForegroundWindow().0 as isize == window }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1040 };
    const MAX: i32 = 562;

    fn contains(p: &Placement, (x, y): (i32, i32)) -> bool {
        x >= p.x && x < p.x + p.w && y >= p.y && y < p.y + p.h
    }

    fn inside(p: &Placement, w: Rect) -> bool {
        p.x >= w.left && p.y >= w.top && p.x + p.w <= w.right && p.y + p.h <= w.bottom
    }

    #[test]
    fn below_right_by_default() {
        let p = place_popup((100, 100), (382, 302), MAX, WORK);
        assert_eq!((p.x, p.y, p.side), (112, 112, Side::Below));
    }

    #[test]
    fn right_edge_shifts_left() {
        let p = place_popup((1900, 100), (380, 300), MAX, WORK);
        assert_eq!((p.x, p.y), (1540, 112));
    }

    #[test]
    fn max_height_decides_side() {
        // 300 高放得下,但长到 562 就放不下:放在上方,下边离鼠标 12
        let p = place_popup((100, 600), (380, 300), MAX, WORK);
        assert_eq!((p.side, p.bottom()), (Side::Above, 588));
        assert!(!contains(&p, (100, 600)));
        // 刚好放得下
        let p = place_popup((100, 1040 - 12 - MAX), (380, 300), MAX, WORK);
        assert_eq!(p.side, Side::Below);
    }

    #[test]
    fn corner_and_tiny_work_area() {
        let p = place_popup((1915, 1035), (380, 300), MAX, WORK);
        assert_eq!((p.x, p.y, p.side), (1540, 723, Side::Above));
        assert!(!contains(&p, (1915, 1035)) && inside(&p, WORK));
        // 两边都放不下:贴边,不超出
        let small = Rect { left: 0, top: 0, right: 400, bottom: 320 };
        let p = place_popup((200, 200), (380, 300), MAX, small);
        assert!(inside(&p, small), "{p:?}");
        // 框比可用区域还大:收到可用区域以内
        let p = place_popup((10, 10), (800, 900), 900, small);
        assert_eq!((p.w, p.h), (400, 320));
        assert!(inside(&p, small));
    }

    #[test]
    fn taskbar_left_and_top() {
        let left = Rect { left: 48, top: 0, right: 1920, bottom: 1080 };
        let p = place_popup((10, 500), (380, 300), MAX, left);
        assert!(p.x >= 48 && inside(&p, left), "{p:?}");
        let top = Rect { left: 0, top: 48, right: 1920, bottom: 1080 };
        let p = place_popup((500, 20), (380, 300), MAX, top);
        assert!(p.y >= 48 && inside(&p, top) && p.side == Side::Below, "{p:?}");
    }

    #[test]
    fn cursor_on_taskbar() {
        // 鼠标在任务栏上(可用区域之外)
        let p = place_popup((900, 1060), (380, 300), MAX, WORK);
        assert!(inside(&p, WORK) && p.side == Side::Above && !contains(&p, (900, 1060)), "{p:?}");
    }

    #[test]
    fn scales() {
        let work = Rect { left: 0, top: 0, right: 3840, bottom: 2100 };
        for (scale, frame) in [(1.0f32, 2), (1.25, 2), (1.5, 4), (2.0, 4), (2.5, 6)] {
            assert_eq!(popup_width(scale, frame, work), (380. * scale).round() as i32 + frame);
            assert_eq!(popup_max_height(scale, frame, work), ((560. * scale).round() as i32 + frame).min(2100));
        }
        // 1366×768、250%:560 × 2.5 = 1400,超过可用高度 728
        let small = Rect { left: 0, top: 0, right: 1366, bottom: 728 };
        assert_eq!(popup_max_height(2.5, 6, small), 728);
        assert_eq!(popup_width(2.5, 6, small), 956);
    }

    #[test]
    fn second_monitor_with_negative_origin() {
        let left = Rect { left: -1920, top: 0, right: 0, bottom: 1040 };
        let p = place_popup((-50, 300), (380, 300), MAX, left);
        assert_eq!((p.x, p.y), (-380, 312));
        let p = place_popup((-1915, 5), (380, 300), MAX, left);
        assert_eq!((p.x, p.y), (-1903, 17));
    }

    #[test]
    fn heights() {
        assert_eq!(popup_height(100., true, 1.0, 2, WORK), 240 + 2);
        assert_eq!(popup_height(300., true, 1.0, 2, WORK), 300 + 34 + 32 + 2 + 2);
        assert_eq!(popup_height(300., false, 1.0, 2, WORK), 300 + 34 + 2 + 2);
        assert_eq!(popup_height(5000., true, 1.0, 2, WORK), 562);
        assert_eq!(popup_height(5000., true, 1.5, 4, WORK), 844);
        let small = Rect { left: 0, top: 0, right: 1366, bottom: 728 };
        assert_eq!(popup_height(5000., true, 2.5, 6, small), 728);
    }

    #[test]
    fn regrow_keeps_the_anchor_edge() {
        let below = place_popup((100, 100), (380, 300), MAX, WORK);
        let g = regrow(&below, 562, WORK);
        assert_eq!((g.y, g.h), (112, 562));
        let above = place_popup((100, 900), (380, 300), MAX, WORK);
        let g = regrow(&above, 562, WORK);
        assert_eq!((g.bottom(), g.h), (above.bottom(), 562));
        let g = regrow(&above, 242, WORK);
        assert_eq!(g.bottom(), above.bottom());
        // 再高也不超出可用区域
        assert!(inside(&regrow(&above, 5000, WORK), WORK));
    }

    /// 实测(第 6 阶段 W-05,150% 缩放、可用高度 1528):屏幕正中,最高高度上下都放不下。
    /// 长高时只长到这一边的空间,不盖住鼠标
    #[test]
    fn neither_side_fits_max_height() {
        let work = Rect { left: 0, top: 0, right: 2560, bottom: 1528 };
        let cursor = (1280, 764);
        let p = place_popup(cursor, (592, 472), 862, work);
        let g = regrow(&p, 862, work);
        assert!(!contains(&g, cursor) && inside(&g, work), "{p:?} → {g:?}");
        assert_eq!(g.h, 1528 - 776);
        // 空间比现在的高度还小:贴边,没办法不盖住
        let tiny = Rect { left: 0, top: 0, right: 800, bottom: 400 };
        let p = place_popup((400, 200), (382, 302), 562, tiny);
        assert!(inside(&regrow(&p, 562, tiny), tiny));
    }

    #[test]
    fn corners() {
        assert_eq!(Corner::for_radius(0.), Corner::Square);
        for r in [2., 4., 7.] {
            assert_eq!(Corner::for_radius(r), Corner::Small);
        }
        for r in [8., 10., 16.] {
            assert_eq!(Corner::for_radius(r), Corner::Round);
        }
    }
}
