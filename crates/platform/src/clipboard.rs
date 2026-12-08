//! 剪贴板:序号(用来判断内容是否更新)和读取文本。

use std::time::Duration;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

const CF_UNICODETEXT: u32 = 13;

/// 剪贴板序号。内容每变化一次,序号就增加。
pub fn sequence() -> u32 {
    // SAFETY: 无参数、无副作用的系统调用。
    unsafe { GetClipboardSequenceNumber() }
}

/// 剪贴板一直被别的程序占用,打不开
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

/// 读取剪贴板里的文本。没有文本格式时返回 `Ok(None)`;剪贴板一直被别的程序占用时返回 `Err(Busy)`。
/// 只读,不写剪贴板。
pub fn read_text() -> Result<Option<String>, Busy> {
    // SAFETY: 按文档顺序调用:打开 → 取句柄 → 锁定读取 → 解锁 → 关闭。
    // 读取长度以 GlobalSize 为上限,不越界。
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return Ok(None);
        }
        // 刚复制完时,剪贴板可能还被源程序或别的监听者占着,稍等重试
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !opened {
            return Err(Busy);
        }
        let text = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let global = HGLOBAL(handle.0);
            let ptr = GlobalLock(global) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max = GlobalSize(global) / 2;
            let mut len = 0;
            while len < max && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(global);
            Some(s)
        })();
        let _ = CloseClipboard();
        Ok(text)
    }
}

/// 等剪贴板序号变得与 `before` 不同,最多等 `timeout`。返回是否变了。
///
/// 用法:Ctrl+C+C 触发时,目标程序可能还没完成复制;
/// 触发前记下序号,触发后等它变化再读取文本。
pub fn wait_for_change(before: u32, timeout: Duration) -> bool {
    let start = std::time::Instant::now();
    loop {
        if sequence() != before {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------- 保存和恢复整个剪贴板(第 10 阶段 D2,模拟复制用) ----------------

/// 原来的内容存不下的原因(A-12 的 `clipboard_unsaveable`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsaveable {
    /// 剪贴板打不开
    Busy,
    /// 全部格式加起来超过上限
    TooBig(usize),
    /// 有无法复制的格式(GDI 句柄、拿不到数据的延迟渲染)
    Format(u32),
}

/// 保存下来的剪贴板:每个格式的原始字节(按枚举的顺序)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub formats: Vec<(u32, Vec<u8>)>,
}

/// 保存的上限(A-12)
pub const SAVE_LIMIT: usize = 16 * 1024 * 1024;

const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_PALETTE: u32 = 9;
const CF_DIB: u32 = 8;
const CF_ENHMETAFILE: u32 = 14;
const CF_DIBV5: u32 = 17;
const CF_OWNERDISPLAY: u32 = 0x80;
const CF_DSPBITMAP: u32 = 0x82;
const CF_DSPMETAFILEPICT: u32 = 0x83;
const CF_DSPENHMETAFILE: u32 = 0x8E;

/// 不是全局内存的格式(GDI 句柄)
fn is_handle_format(f: u32) -> bool {
    matches!(f, CF_BITMAP | CF_METAFILEPICT | CF_PALETTE | CF_ENHMETAFILE | CF_OWNERDISPLAY | CF_DSPBITMAP | CF_DSPMETAFILEPICT | CF_DSPENHMETAFILE)
}

/// 句柄格式里,系统能由别的格式合成出来的:有 DIB 时位图和调色板会自动合成,不用存
fn synthesized_from(f: u32, all: &[u32]) -> bool {
    matches!(f, CF_BITMAP | CF_PALETTE) && (all.contains(&CF_DIB) || all.contains(&CF_DIBV5))
}

fn open_retry() -> bool {
    for _ in 0..10 {
        // SAFETY: 打开剪贴板;成功后由调用方关闭
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// 保存剪贴板的全部格式(A-12)
pub fn save_all() -> Result<Saved, Unsaveable> {
    use windows::Win32::System::DataExchange::EnumClipboardFormats;
    if !open_retry() {
        return Err(Unsaveable::Busy);
    }
    // SAFETY: 剪贴板已打开;每个句柄只在打开期间读取,读取长度以 GlobalSize 为上限
    let r = unsafe {
        (|| {
            let mut all = Vec::new();
            let mut f = 0;
            loop {
                f = EnumClipboardFormats(f);
                if f == 0 {
                    break;
                }
                all.push(f);
            }
            let mut saved = Saved::default();
            let mut total = 0usize;
            for &f in &all {
                if is_handle_format(f) {
                    if synthesized_from(f, &all) {
                        continue;
                    }
                    return Err(Unsaveable::Format(f));
                }
                let Ok(h) = GetClipboardData(f) else { return Err(Unsaveable::Format(f)) };
                let global = HGLOBAL(h.0);
                let size = GlobalSize(global);
                total += size;
                if total > SAVE_LIMIT {
                    return Err(Unsaveable::TooBig(total));
                }
                let ptr = GlobalLock(global) as *const u8;
                if ptr.is_null() {
                    if size == 0 {
                        saved.formats.push((f, Vec::new()));
                        continue;
                    }
                    return Err(Unsaveable::Format(f));
                }
                let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
                let _ = GlobalUnlock(global);
                saved.formats.push((f, bytes));
            }
            Ok(saved)
        })()
    };
    // SAFETY: 关闭上面打开的剪贴板
    unsafe {
        let _ = CloseClipboard();
    }
    r
}

/// "不要记入剪贴板历史""不要上传"的两个系统格式(A-14)
pub fn no_history_formats() -> [(u32, Vec<u8>); 2] {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::core::w;
    // SAFETY: 注册(或取得已注册的)格式编号
    let (a, b) = unsafe {
        (RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")))
    };
    [(a, 0u32.to_le_bytes().to_vec()), (b, vec![0u8])]
}

/// 把一段文字放进剪贴板(AI 改句的"应用":先放进去再模拟粘贴)。
/// 同时写上"不要记入剪贴板历史"的两个格式;之后通常会用 [`restore`] 换回原来的内容。
pub fn write_text(text: &str) -> Result<(), String> {
    let mut bytes: Vec<u8> = text
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    bytes.shrink_to_fit();
    restore(&Saved {
        formats: vec![(CF_UNICODETEXT, bytes)],
    })
}

/// 恢复(A-14、A-15):清空后把每个格式原样写回,再加上"不记历史"的两个格式;原来是空的就只清空。
pub fn restore(saved: &Saved) -> Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
    if !open_retry() {
        return Err("剪贴板打不开".into());
    }
    // SAFETY: 剪贴板已打开;每块内存分配后写入再交给系统,失败时自己释放
    let r = unsafe {
        (|| {
            EmptyClipboard().map_err(|e| e.to_string())?;
            if saved.formats.is_empty() {
                return Ok(());
            }
            let extra = no_history_formats();
            for (f, bytes) in saved.formats.iter().chain(extra.iter()) {
                let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
                let ptr = GlobalLock(mem) as *mut u8;
                if ptr.is_null() {
                    let _ = GlobalFree(Some(mem));
                    return Err("锁定内存失败".to_string());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                let _ = GlobalUnlock(mem);
                if SetClipboardData(*f, Some(HANDLE(mem.0))).is_err() {
                    let _ = GlobalFree(Some(mem));
                }
            }
            Ok(())
        })()
    };
    // SAFETY: 关闭上面打开的剪贴板
    unsafe {
        let _ = CloseClipboard();
    }
    r
}

/// 读某个格式的原始字节(检查程序用:恢复之后逐字节比较)
pub fn read_format(f: u32) -> Option<Vec<u8>> {
    if !open_retry() {
        return None;
    }
    // SAFETY: 剪贴板已打开,读取长度以 GlobalSize 为上限
    let r = unsafe {
        (|| {
            let h = GetClipboardData(f).ok()?;
            let global = HGLOBAL(h.0);
            let size = GlobalSize(global);
            let ptr = GlobalLock(global) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(ptr, size).to_vec();
            let _ = GlobalUnlock(global);
            Some(v)
        })()
    };
    unsafe {
        let _ = CloseClipboard();
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_formats() {
        assert!(is_handle_format(CF_BITMAP) && is_handle_format(CF_ENHMETAFILE));
        assert!(!is_handle_format(13) && !is_handle_format(CF_DIB) && !is_handle_format(0xC123));
        assert!(synthesized_from(CF_BITMAP, &[CF_DIB, CF_BITMAP]));
        assert!(!synthesized_from(CF_BITMAP, &[CF_BITMAP]));
        assert!(!synthesized_from(CF_ENHMETAFILE, &[CF_DIB]));
    }
}
