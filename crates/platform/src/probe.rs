//! 给第 2 层检查程序用的系统查询和发消息(托盘与图标验收 W 组、A-03)。
//! 程序本身不用这些;放在这里是因为只有 `platform` 可以直接调 Windows 接口。
//! 只发与真实操作走同一条路的消息(`WM_CLOSE`、托盘回调、菜单命令),不操控鼠标键盘。

use std::path::Path;

use windows::Win32::Foundation::{FreeLibrary, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HGDIOBJ};
use windows::Win32::System::LibraryLoader::{
    EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
    LoadResource, LockResource, SizeofResource,
};
use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, GetIconInfo, HICON, ICONINFO, IsZoomed, PostMessageW,
    RT_GROUP_ICON, RT_MANIFEST, RegisterWindowMessageW, SMTO_ABORTIFHUNG, SW_SHOWMINNOACTIVE, SendMessageTimeoutW,
    ShowWindow,
};
use windows::core::{BOOL, PCWSTR, w};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn hwnd(h: isize) -> HWND {
    HWND(h as _)
}

/// 按类名和标题找顶层窗口。
pub fn find_window(class: &str, title: &str) -> Option<isize> {
    let (c, t) = (wide(class), wide(title));
    // SAFETY: 两个字符串都以 0 结尾。
    unsafe { FindWindowW(PCWSTR(c.as_ptr()), PCWSTR(t.as_ptr())) }.ok().filter(|h| !h.is_invalid()).map(|h| h.0 as isize)
}

/// 投递消息(不等处理)。
pub fn post(window: isize, msg: u32, wparam: usize, lparam: isize) -> bool {
    // SAFETY: 句柄无效时调用只是失败。
    unsafe { PostMessageW(Some(hwnd(window)), msg, WPARAM(wparam), LPARAM(lparam)).is_ok() }
}

/// 发消息并等处理完,最多 5 秒;超时返回 `None`。
pub fn send(window: isize, msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    let mut result = 0usize;
    // SAFETY: 同上。
    let r = unsafe {
        SendMessageTimeoutW(hwnd(window), msg, WPARAM(wparam), LPARAM(lparam), SMTO_ABORTIFHUNG, 5000, Some(&mut result))
    };
    (r.0 != 0).then_some(result as isize)
}

/// 资源管理器有没有登记这个托盘图标(`Shell_NotifyIconGetRect`;可以从别的进程查)。
pub fn icon_registered(window: isize, uid: u32) -> bool {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd(window),
        uID: uid,
        ..Default::default()
    };
    // SAFETY: 结构体按要求填写。
    unsafe { Shell_NotifyIconGetRect(&id) }.is_ok_and(|r: RECT| r.right > r.left)
}

/// 窗口类的大图标和小图标句柄(0 表示没有)。
pub fn class_icons(window: isize) -> (isize, isize) {
    // SAFETY: 只读查询。
    unsafe {
        (GetClassLongPtrW(hwnd(window), GCLP_HICON) as isize, GetClassLongPtrW(hwnd(window), GCLP_HICONSM) as isize)
    }
}

/// 图标的像素尺寸。
pub fn icon_size(icon: isize) -> Option<(i32, i32)> {
    let mut info = ICONINFO::default();
    // SAFETY: GetIconInfo 创建的两张位图由本函数删除。
    unsafe {
        GetIconInfo(HICON(icon as _), &mut info).ok()?;
        let bmp = if info.hbmColor.is_invalid() { info.hbmMask } else { info.hbmColor };
        let mut b = BITMAP::default();
        let n = GetObjectW(HGDIOBJ(bmp.0), size_of::<BITMAP>() as i32, Some(&mut b as *mut BITMAP as *mut _));
        let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        // 只有掩码位图时,高度是两倍(上半是 AND 掩码,下半是 XOR)
        let h = if info.hbmColor.is_invalid() { b.bmHeight / 2 } else { b.bmHeight };
        (n != 0).then_some((b.bmWidth, h))
    }
}

/// 最小化,不激活别的窗口(`SW_SHOWMINNOACTIVE`),不打扰正在用电脑的人。
pub fn minimize(window: isize) {
    // SAFETY: 句柄无效时调用只是失败。
    unsafe {
        let _ = ShowWindow(hwnd(window), SW_SHOWMINNOACTIVE);
    }
}

pub fn is_maximized(window: isize) -> bool {
    // SAFETY: 只读查询。
    unsafe { IsZoomed(hwnd(window)).as_bool() }
}

/// 窗口的客户区大小(物理像素)。
pub fn client_size(window: isize) -> Option<(i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: 只读查询。
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd(window), &mut r) }.ok()?;
    Some((r.right - r.left, r.bottom - r.top))
}

/// 直接子窗口在父窗口客户区里的位置(左, 上, 右, 下),物理像素。只列可见的。
pub fn child_rects(window: isize) -> Vec<(i32, i32, i32, i32)> {
    use windows::Win32::Graphics::Gdi::MapWindowPoints;
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetAncestor, GA_PARENT, GetWindowRect, IsWindowVisible};
    struct Ctx {
        parent: HWND,
        out: Vec<(i32, i32, i32, i32)>,
    }
    unsafe extern "system" fn each(child: HWND, param: LPARAM) -> BOOL {
        // SAFETY: param 指向调用方的 Ctx;只读查询。
        unsafe {
            let ctx = &mut *(param.0 as *mut Ctx);
            if GetAncestor(child, GA_PARENT) == ctx.parent && IsWindowVisible(child).as_bool() {
                let mut r = RECT::default();
                if GetWindowRect(child, &mut r).is_ok() {
                    let mut pts = [
                        windows::Win32::Foundation::POINT { x: r.left, y: r.top },
                        windows::Win32::Foundation::POINT { x: r.right, y: r.bottom },
                    ];
                    MapWindowPoints(None, Some(ctx.parent), &mut pts);
                    ctx.out.push((pts[0].x, pts[0].y, pts[1].x, pts[1].y));
                }
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { parent: hwnd(window), out: Vec::new() };
    // SAFETY: 回调只在本调用期间使用 ctx。
    unsafe {
        let _ = EnumChildWindows(Some(hwnd(window)), Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

/// 窗口在屏幕坐标 (x, y) 处的命中测试结果(`WM_NCHITTEST`,与鼠标移上去时系统问的一样)。
/// 常用值:1 客户区、2 标题、10 左、11 右、12 上、15 下、17 右下。
pub fn hit_test(window: isize, x: i32, y: i32) -> Option<isize> {
    let lparam = ((y as u16 as isize) << 16) | (x as u16 as isize);
    send(window, 0x0084, 0, lparam)
}

/// 窗口在屏幕上的范围(左, 上, 右, 下)。
pub fn window_rect(window: isize) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: 只读查询。
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd(window), &mut r) }.ok()?;
    Some((r.left, r.top, r.right, r.bottom))
}

/// 某个进程的可见顶层窗口的标题。
pub fn window_titles(pid: u32) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    struct Ctx {
        pid: u32,
        out: Vec<String>,
    }
    unsafe extern "system" fn each(w: HWND, param: LPARAM) -> BOOL {
        // SAFETY: param 指向调用方的 Ctx;只读查询。
        unsafe {
            let ctx = &mut *(param.0 as *mut Ctx);
            let mut p = 0u32;
            GetWindowThreadProcessId(w, Some(&mut p));
            if p == ctx.pid && IsWindowVisible(w).as_bool() {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(w, &mut buf);
                ctx.out.push(String::from_utf16_lossy(&buf[..n.max(0) as usize]));
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pid, out: Vec::new() };
    // SAFETY: 回调只在本调用期间使用 ctx。
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

/// 某个进程的顶层窗口数(含隐藏的;第 6 阶段 W-24)。
pub fn top_level_count(pid: u32) -> usize {
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};
    struct Ctx {
        pid: u32,
        n: usize,
    }
    unsafe extern "system" fn each(w: HWND, param: LPARAM) -> BOOL {
        // SAFETY: param 指向调用方的 Ctx;只读查询。
        unsafe {
            let ctx = &mut *(param.0 as *mut Ctx);
            let mut p = 0u32;
            GetWindowThreadProcessId(w, Some(&mut p));
            if p == ctx.pid {
                ctx.n += 1;
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pid, n: 0 };
    // SAFETY: 回调只在本调用期间使用 ctx。
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.n
}

/// 窗口句柄是否还有效(`IsWindow`)。
pub fn is_window(window: isize) -> bool {
    // SAFETY: 只读查询。
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd(window))).as_bool() }
}

/// 窗口的扩展样式(`GWL_EXSTYLE`)。
pub fn ex_style(window: isize) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW};
    // SAFETY: 只读查询。
    unsafe { GetWindowLongPtrW(hwnd(window), GWL_EXSTYLE) }
}

/// `WS_EX_TOPMOST`
pub const WS_EX_TOPMOST: isize = 0x0000_0008;

/// 资源管理器重启时广播的消息号。
pub fn taskbar_created() -> u32 {
    // SAFETY: 参数是常量字符串。
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// 可执行文件里的资源:按数据文件载入,不执行其中的代码。
pub struct ExeResources(windows::Win32::Foundation::HMODULE);

impl ExeResources {
    pub fn open(exe: &Path) -> Option<Self> {
        let p = wide(&exe.display().to_string());
        // SAFETY: 路径以 0 结尾;按数据文件载入。
        unsafe {
            LoadLibraryExW(PCWSTR(p.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE)
                .ok()
                .map(Self)
        }
    }

    /// 某个图标组里各张图的边长(256 记为 256)。没有这个图标组时返回 `None`。
    pub fn icon_group_sizes(&self, id: u16) -> Option<Vec<u32>> {
        // SAFETY: 资源数据在模块载入期间有效;按 GRPICONDIR 的格式读,先检查长度。
        unsafe {
            let res = FindResourceW(Some(self.0), PCWSTR(id as usize as *const u16), RT_GROUP_ICON);
            if res.is_invalid() {
                return None;
            }
            let len = SizeofResource(Some(self.0), res) as usize;
            let data = LoadResource(Some(self.0), res).ok()?;
            let ptr = LockResource(data) as *const u8;
            if ptr.is_null() || len < 6 {
                return None;
            }
            let bytes = std::slice::from_raw_parts(ptr, len);
            let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
            if len < 6 + count * 14 {
                return None;
            }
            Some(
                (0..count)
                    .map(|i| match bytes[6 + i * 14] {
                        0 => 256,
                        w => u32::from(w),
                    })
                    .collect(),
            )
        }
    }

    /// 清单(manifest)资源的个数。
    pub fn manifest_count(&self) -> usize {
        unsafe extern "system" fn count(
            _m: windows::Win32::Foundation::HMODULE,
            _t: PCWSTR,
            _n: PCWSTR,
            param: isize,
        ) -> BOOL {
            // SAFETY: param 指向调用方的计数器。
            unsafe { *(param as *mut usize) += 1 };
            BOOL(1)
        }
        let mut n = 0usize;
        // SAFETY: 回调只在本调用期间使用 n 的地址。
        unsafe {
            let _ = EnumResourceNamesW(Some(self.0), RT_MANIFEST, Some(count), &mut n as *mut usize as isize);
        }
        n
    }
}

impl Drop for ExeResources {
    fn drop(&mut self) {
        // SAFETY: 模块由 open 载入。
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
