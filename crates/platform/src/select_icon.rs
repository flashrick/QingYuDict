//! 划词后的小图标(第 10 阶段 D3):一个原生的小窗口,强调色底、放大镜图标,点它不抢焦点。
//!
//! 在界面线程上创建,窗口过程也在界面线程上执行;点击、鼠标停留、离开经回调报给程序。
//! 鼠标停留时的提示用系统的提示控件,往上弹(D3)。

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, Ellipse, EndPaint, FillRect,
    GetStockObject, HGDIOBJ, InvalidateRect, LineTo, MoveToEx, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, SelectObject,
    SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_ABSOLUTE, TTF_TRACK, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION,
    TTM_UPDATETIPTEXTW, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, HWND_TOPMOST, IsWindowVisible,
    MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SendMessageW, SetWindowPos, ShowWindow,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconEvent {
    Click,
    /// 鼠标移到图标上
    Hover,
    Leave,
}

struct IconState {
    hwnd: HWND,
    tip: HWND,
    tip_text: Vec<u16>,
    bg: u32,
    fg: u32,
    tracking: bool,
    on_event: Box<dyn Fn(IconEvent)>,
}

thread_local! {
    static ICON: RefCell<Option<IconState>> = const { RefCell::new(None) };
}

fn colorref(rgb: u32) -> COLORREF {
    // 0xRRGGBB → 0x00BBGGRR
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

unsafe extern "system" fn wnd_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // 点它不激活:原程序的选区和焦点都还在(D3)
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let first = ICON.with(|i| {
                let mut g = i.borrow_mut();
                let st = g.as_mut()?;
                if st.tracking {
                    return Some(false);
                }
                st.tracking = true;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                // SAFETY: 结构体大小正确
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                Some(true)
            });
            if first == Some(true) {
                show_tip(true);
                emit(IconEvent::Hover);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            ICON.with(|i| {
                if let Some(st) = i.borrow_mut().as_mut() {
                    st.tracking = false;
                }
            });
            show_tip(false);
            emit(IconEvent::Leave);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            emit(IconEvent::Click);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

fn emit(e: IconEvent) {
    // 回调里程序可能会隐藏图标(要再借用状态):先取出回调的引用计数无关的部分
    let f = ICON.with(|i| i.borrow().as_ref().map(|st| &*st.on_event as *const dyn Fn(IconEvent)));
    if let Some(f) = f {
        // SAFETY: 图标状态只在 `destroy` 时清掉,回调期间不会被销毁
        unsafe { (*f)(e) }
    }
}

fn paint(window: HWND) {
    let (bg, fg) = ICON.with(|i| i.borrow().as_ref().map_or((0x2563EB, 0xFFFFFF), |s| (s.bg, s.fg)));
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: 标准的 WM_PAINT 处理;创建的 GDI 对象都删掉
    unsafe {
        let hdc = BeginPaint(window, &mut ps);
        let mut rc = RECT::default();
        let _ = GetWindowRect(window, &mut rc);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let brush = CreateSolidBrush(colorref(bg));
        FillRect(hdc, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
        let _ = DeleteObject(brush.into());
        // 放大镜:一个圆加一条斜线
        let stroke = (w / 11).max(2);
        let pen = CreatePen(PS_SOLID, stroke, colorref(fg));
        let old_pen = SelectObject(hdc, pen.into());
        let old_brush = SelectObject(hdc, HGDIOBJ(GetStockObject(NULL_BRUSH).0));
        let r = w * 9 / 40;
        let (cx, cy) = (w * 19 / 44, h * 19 / 44);
        let _ = Ellipse(hdc, cx - r, cy - r, cx + r, cy + r);
        let d = (r as f32 * 0.72) as i32;
        let _ = MoveToEx(hdc, cx + d, cy + d, None);
        let _ = LineTo(hdc, w * 3 / 4, h * 3 / 4);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        let _ = DeleteObject(pen.into());
        let _ = EndPaint(window, &ps);
    }
}

fn tool_info(owner: HWND, text: *mut u16) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: 1,
        lpszText: windows::core::PWSTR(text),
        ..Default::default()
    }
}

fn show_tip(on: bool) {
    ICON.with(|i| {
        let mut g = i.borrow_mut();
        let Some(st) = g.as_mut() else { return };
        if st.tip.0.is_null() {
            return;
        }
        let mut ti = tool_info(st.hwnd, st.tip_text.as_mut_ptr());
        // SAFETY: 向自己建的提示控件发消息,结构体在调用期间有效
        unsafe {
            if on {
                let mut rc = RECT::default();
                let _ = GetWindowRect(st.hwnd, &mut rc);
                SendMessageW(st.tip, TTM_UPDATETIPTEXTW, None, Some(LPARAM(&mut ti as *mut _ as isize)));
                // 往上弹:放在图标上方(提示控件的左上角;高度大约一行字)
                let x = rc.left;
                let y = (rc.top - 30).max(0);
                SendMessageW(st.tip, TTM_TRACKPOSITION, None, Some(LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF))));
            }
            SendMessageW(st.tip, TTM_TRACKACTIVATE, Some(WPARAM(on as usize)), Some(LPARAM(&mut ti as *mut _ as isize)));
        }
    });
}

/// 小图标。整个程序一个,在界面线程上建。
pub struct SelectIcon {
    hwnd: HWND,
}

impl SelectIcon {
    pub fn create(on_event: impl Fn(IconEvent) + 'static) -> Result<Self, String> {
        // SAFETY: 注册窗口类、建窗口和提示控件;失败时清理
        unsafe {
            let inst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = w!("QingYuSelectIcon");
            let wc = WNDCLASSW { lpfnWndProc: Some(wnd_proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class,
                w!("查询"),
                WS_POPUP,
                0,
                0,
                22,
                22,
                None,
                None,
                Some(inst.into()),
                None,
            )
            .map_err(|e| format!("创建小图标失败: {e}"))?;
            let tip = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                Some(inst.into()),
                None,
            )
            .unwrap_or_default();
            let mut text: Vec<u16> = "查询选中的文字".encode_utf16().chain([0]).collect();
            if !tip.0.is_null() {
                let mut ti = tool_info(hwnd, text.as_mut_ptr());
                SendMessageW(tip, TTM_ADDTOOLW, None, Some(LPARAM(&mut ti as *mut _ as isize)));
                SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(480)));
            }
            ICON.with(|i| {
                *i.borrow_mut() = Some(IconState {
                    hwnd,
                    tip,
                    tip_text: text,
                    bg: 0x2563EB,
                    fg: 0xFFFFFF,
                    tracking: false,
                    on_event: Box::new(on_event),
                })
            });
            Ok(Self { hwnd })
        }
    }

    /// 在 (x, y)(左上角,物理像素)显示,边长 `size`,圆角 `radius`,强调色 `bg`、图标色 `fg`(0xRRGGBB)
    #[allow(clippy::too_many_arguments)]
    pub fn show_at(&self, x: i32, y: i32, size: i32, radius: i32, bg: u32, fg: u32, tip: &str) {
        ICON.with(|i| {
            if let Some(st) = i.borrow_mut().as_mut() {
                st.bg = bg;
                st.fg = fg;
                st.tracking = false;
                st.tip_text = tip.encode_utf16().chain([0]).collect();
            }
        });
        // SAFETY: 操作自己的窗口
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, size, size, SWP_NOACTIVATE);
            let rgn = CreateRoundRectRgn(0, 0, size + 1, size + 1, radius * 2, radius * 2);
            SetWindowRgn(self.hwnd, Some(rgn), true);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn hide(&self) {
        show_tip(false);
        // SAFETY: 隐藏自己的窗口
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn visible(&self) -> bool {
        // SAFETY: 只查询
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    /// 屏幕上的位置(物理像素):(左, 上, 右, 下)
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        let mut rc = RECT::default();
        // SAFETY: 只查询
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        (rc.left, rc.top, rc.right, rc.bottom)
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }
}

impl Drop for SelectIcon {
    fn drop(&mut self) {
        ICON.with(|i| *i.borrow_mut() = None);
        // SAFETY: 销毁自己的窗口(提示控件随父窗口销毁)
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
