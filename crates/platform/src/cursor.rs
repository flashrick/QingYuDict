//! 自绘的抓手光标(A-04)。
//!
//! Windows 没有系统自带的抓手光标,gpui 在 Windows 上把"张开的手""握紧的手"都换成了箭头,
//! 所以拖动排序时光标一直是箭头。这里用图标集里的 `hand`、`hand-grab` 画出两个光标,
//! 再给窗口挂一个子类:需要抓手时,窗口要设光标的地方都换成抓手。
//!
//! 只在界面线程上调用。

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, HCURSOR, HICON, HTCLIENT, ICONINFO, SM_CXCURSOR, SetCursor, WM_MOUSEMOVE, WM_SETCURSOR, WM_USER,
};

/// 哪一种抓手
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// 停在手柄上:张开的手
    Open,
    /// 按住、拖动中:握紧的手
    Closed,
}

const HAND_OPEN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke-linecap="round" stroke-linejoin="round">
<g id="p">
<path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2" />
<path d="M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2" />
<path d="M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8" />
<path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15" />
</g></svg>"#;

const HAND_CLOSED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke-linecap="round" stroke-linejoin="round">
<g id="p">
<path d="M18 11.5V9a2 2 0 0 0-2-2a2 2 0 0 0-2 2v1.4" />
<path d="M14 10V8a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2" />
<path d="M10 9.9V9a2 2 0 0 0-2-2a2 2 0 0 0-2 2v5" />
<path d="M6 14a2 2 0 0 0-2-2a2 2 0 0 0-2 2" />
<path d="M18 11a2 2 0 1 1 4 0v3a8 8 0 0 1-8 8h-4a8 8 0 0 1-8-8 2 2 0 1 1 4 0" />
</g></svg>"#;

/// 0:不换;1:张开;2:握紧
static WANT: AtomicU8 = AtomicU8::new(0);
/// 画好的光标:(种类, 像素大小) → HCURSOR
static CACHE: Mutex<Option<HashMap<(u8, i32), isize>>> = Mutex::new(None);
const SUBCLASS_ID: usize = 0x5159_4855; // "QYHU"

/// 手掌、手指之间填白,像系统光标一样是实心的(画在白边和黑线之间)
const FILL_OPEN: &str = r#"<g fill="white" stroke="white" stroke-width="2"><rect x="6" y="6" width="14" height="14" rx="5"/><rect x="10" y="3" width="4" height="9" rx="2"/><rect x="14" y="5" width="4" height="8" rx="2"/><rect x="18" y="7" width="4" height="8" rx="2"/><rect x="6" y="5" width="4" height="9" rx="2"/></g>"#;
const FILL_CLOSED: &str = r#"<g fill="white" stroke="white" stroke-width="2"><rect x="4" y="10" width="17" height="10" rx="5"/><rect x="6" y="8" width="13" height="6" rx="2"/><rect x="18" y="10" width="3" height="5" rx="1.5"/></g>"#;

/// 先画白色的粗线、再填白、最后画黑色的细线:在深色和浅色背景上都看得见
fn outlined(svg: &str, fill: &str) -> String {
    let body_start = svg.find("<g id=\"p\">").unwrap_or(0);
    let body_end = svg.rfind("</svg>").unwrap_or(svg.len());
    let head = &svg[..body_start];
    let body = &svg[body_start..body_end];
    let white = body.replacen("<g id=\"p\">", "<g stroke=\"white\" stroke-width=\"4.2\">", 1);
    let black = body.replacen("<g id=\"p\">", "<g stroke=\"black\" stroke-width=\"1.9\">", 1);
    format!("{head}{white}{fill}{black}</svg>")
}

/// 画成 `size`×`size` 的 BGRA(未预乘 alpha,自上而下)
pub fn render_bgra(hand: Hand, size: u32) -> Option<Vec<u8>> {
    let svg = match hand {
        Hand::Open => outlined(HAND_OPEN, FILL_OPEN),
        Hand::Closed => outlined(HAND_CLOSED, FILL_CLOSED),
    };
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    // 留一圈边,白边不被裁掉
    let scale = size as f32 / 24.0 * 0.88;
    let offset = size as f32 * 0.06;
    let t = resvg::tiny_skia::Transform::from_row(scale, 0., 0., scale, offset, offset);
    resvg::render(&tree, t, &mut pixmap.as_mut());
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        out.extend_from_slice(&[c.blue(), c.green(), c.red(), c.alpha()]);
    }
    Some(out)
}

fn create(hand: Hand, size: i32) -> Option<HCURSOR> {
    let bgra = render_bgra(hand, size as u32)?;
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // 自上而下
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color: HBITMAP = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(color.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        // 有 alpha 的光标,掩码图全 0 即可
        let mask_bits = vec![0u8; ((size as usize).div_ceil(16) * 2) * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let icon = ICONINFO {
            fIcon: false.into(),
            // 热点在掌心
            xHotspot: (size / 2) as u32,
            yHotspot: (size / 2) as u32,
            hbmMask: mask,
            hbmColor: color,
        };
        let cursor = CreateIconIndirect(&icon);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        cursor.ok().map(|h: HICON| HCURSOR(h.0))
    }
}

/// 当前要用的光标;不换时为 None
fn wanted(hwnd: HWND) -> Option<HCURSOR> {
    let hand = match WANT.load(Ordering::Relaxed) {
        1 => Hand::Open,
        2 => Hand::Closed,
        _ => return None,
    };
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let size = unsafe { GetSystemMetricsForDpi(SM_CXCURSOR, dpi) }.max(16);
    let key = (hand as u8, size);
    let mut cache = CACHE.lock().ok()?;
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(h) = map.get(&key) {
        return Some(HCURSOR(*h as *mut _));
    }
    let h = create(hand, size)?;
    map.insert(key, h.0 as isize);
    Some(h)
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SETCURSOR
        && (lparam.0 & 0xFFFF) as u32 == HTCLIENT
        && let Some(c) = wanted(hwnd)
    {
        unsafe { SetCursor(Some(c)) };
        return LRESULT(1);
    }
    let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    // gpui 在鼠标移动、以及自己的"光标改了"消息里会设回箭头:之后再换回抓手
    if (msg == WM_MOUSEMOVE || msg >= WM_USER)
        && let Some(c) = wanted(hwnd)
    {
        unsafe { SetCursor(Some(c)) };
    }
    r
}

/// 给窗口挂上子类。每个窗口调用一次。
pub fn install(window: isize) -> bool {
    unsafe { SetWindowSubclass(HWND(window as *mut _), Some(subclass_proc), SUBCLASS_ID, 0).as_bool() }
}

/// 设定要不要换成抓手。改了就立即生效;改回 None 时,下一次鼠标移动由 gpui 设回原来的光标。
pub fn set(window: isize, hand: Option<Hand>) {
    let v = match hand {
        None => 0,
        Some(Hand::Open) => 1,
        Some(Hand::Closed) => 2,
    };
    if WANT.swap(v, Ordering::Relaxed) != v
        && let Some(c) = wanted(HWND(window as *mut _))
    {
        unsafe { SetCursor(Some(c)) };
    }
}

/// 现在要的抓手(调试状态用)
pub fn current() -> Option<Hand> {
    match WANT.load(Ordering::Relaxed) {
        1 => Some(Hand::Open),
        2 => Some(Hand::Closed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a04_hands_render() {
        for hand in [Hand::Open, Hand::Closed] {
            for size in [32, 48, 64] {
                let px = render_bgra(hand, size).expect("画得出来");
                assert_eq!(px.len(), (size * size * 4) as usize);
                let opaque = px.chunks(4).filter(|p| p[3] > 200).count();
                let dark = px.chunks(4).filter(|p| p[3] > 200 && p[0] < 60).count();
                let white = px.chunks(4).filter(|p| p[3] > 200 && p[0] > 200).count();
                let total = (size * size) as usize;
                // 有手的形状,不是空的、也不是一整块
                assert!(opaque > total / 12 && opaque < total * 2 / 3, "{hand:?} {size}: {opaque}/{total}");
                assert!(dark > 0 && white > 0, "{hand:?} {size}:黑线 {dark},白边 {white}");
            }
        }
    }
}

