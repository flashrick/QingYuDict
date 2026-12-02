//! 用 UI 自动化读别的程序里选中的文字(第 10 阶段 D2,C-05):不碰剪贴板。
//!
//! 在专用的 COM 线程(MTA)上调用。每次限时;超时的结果丢弃(线程继续等它返回,
//! 期间新的请求排队;排队超过 2 个时直接回 `Timeout`)。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern, UIA_TextPatternId,
};

/// 一次读取的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiaResult {
    Text(String),
    /// 控件支持,但没有选中任何文字
    Empty,
    /// 焦点在密码框里
    Password,
    /// 控件没有文本模式
    Unsupported,
    Timeout,
    Error(String),
}

/// 一段最多读这么多字
const MAX_CHARS: i32 = 5000;
/// 鼠标下的元素往上找文本模式,最多找几层
const MAX_PARENTS: usize = 8;

struct Request {
    at: Option<(i32, i32)>,
    reply: mpsc::Sender<UiaResult>,
}

/// UI 自动化的线程
#[derive(Clone)]
pub struct Uia {
    tx: mpsc::Sender<Request>,
    queued: Arc<AtomicUsize>,
}

impl Uia {
    pub fn start() -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<Request>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let queued = Arc::new(AtomicUsize::new(0));
        let q = queued.clone();
        std::thread::Builder::new()
            .name("qy-uia".into())
            .spawn(move || {
                // SAFETY: 本线程初始化为多线程套间,建 IUIAutomation
                let automation: IUIAutomation = unsafe {
                    if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
                        let _ = ready_tx.send(Err(format!("初始化 COM 失败: {e}")));
                        return;
                    }
                    match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                        Ok(a) => a,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!("创建 UI 自动化失败: {e}")));
                            return;
                        }
                    }
                };
                let _ = ready_tx.send(Ok(()));
                while let Ok(req) = rx.recv() {
                    let r = read(&automation, req.at);
                    q.fetch_sub(1, Ordering::Relaxed);
                    let _ = req.reply.send(r);
                }
            })
            .map_err(|e| format!("启动 UI 自动化线程失败: {e}"))?;
        ready_rx.recv().map_err(|_| "UI 自动化线程意外退出".to_string())??;
        Ok(Self { tx, queued })
    }

    /// 读选中的文字。`at` 是鼠标位置(焦点元素没有文本模式时,从鼠标下的元素往上找)。
    /// 在调用方的线程上最多等 `timeout`。
    pub fn selection(&self, at: Option<(i32, i32)>, timeout: Duration) -> UiaResult {
        if self.queued.load(Ordering::Relaxed) >= 2 {
            return UiaResult::Timeout;
        }
        let (reply, rx) = mpsc::channel();
        self.queued.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(Request { at, reply }).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            return UiaResult::Error("UI 自动化线程已退出".into());
        }
        rx.recv_timeout(timeout).unwrap_or(UiaResult::Timeout)
    }
}

fn text_pattern(e: &IUIAutomationElement) -> Option<IUIAutomationTextPattern> {
    // SAFETY: COM 调用,元素有效
    unsafe { e.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }.ok()
}

fn read(a: &IUIAutomation, at: Option<(i32, i32)>) -> UiaResult {
    // SAFETY: 都是 COM 调用,对象由 windows 包管理引用计数
    unsafe {
        let focused = a.GetFocusedElement().ok();
        if let Some(f) = &focused
            && f.CurrentIsPassword().is_ok_and(|b| b.as_bool())
        {
            return UiaResult::Password;
        }
        let mut pattern = focused.as_ref().and_then(text_pattern);
        if pattern.is_none()
            && let Some((x, y)) = at
            && let Ok(mut e) = a.ElementFromPoint(POINT { x, y })
        {
            if e.CurrentIsPassword().is_ok_and(|b| b.as_bool()) {
                return UiaResult::Password;
            }
            let walker = a.RawViewWalker().ok();
            for _ in 0..MAX_PARENTS {
                if let Some(p) = text_pattern(&e) {
                    pattern = Some(p);
                    break;
                }
                match walker.as_ref().and_then(|w| w.GetParentElement(&e).ok()) {
                    Some(parent) => e = parent,
                    None => break,
                }
            }
        }
        let Some(pattern) = pattern else { return UiaResult::Unsupported };
        let ranges = match pattern.GetSelection() {
            Ok(r) => r,
            Err(e) => return UiaResult::Error(e.to_string()),
        };
        if ranges.Length().unwrap_or(0) == 0 {
            return UiaResult::Empty;
        }
        match ranges.GetElement(0).and_then(|r| r.GetText(MAX_CHARS)) {
            Ok(text) => {
                let s = text.to_string();
                if s.trim().is_empty() { UiaResult::Empty } else { UiaResult::Text(s) }
            }
            Err(e) => UiaResult::Error(e.to_string()),
        }
    }
}

/// 排查用:焦点元素、鼠标下的元素的控件类型、类名、是否支持文本模式(在调用方的线程上,自己初始化 COM)
pub fn describe(at: Option<(i32, i32)>) -> String {
    let r = std::thread::spawn(move || {
        // SAFETY: 本线程初始化 COM、建 IUIAutomation,只读查询
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let a: IUIAutomation = match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                Ok(a) => a,
                Err(e) => return format!("CoCreateInstance: {e}"),
            };
            let info = |e: &IUIAutomationElement| {
                format!(
                    "type={:?} class={:?} name={:?} text_pattern={} password={:?}",
                    e.CurrentControlType().map(|t| t.0).ok(),
                    e.CurrentClassName().map(|s| s.to_string()).ok(),
                    e.CurrentName().map(|s| s.to_string()).ok(),
                    text_pattern(e).is_some(),
                    e.CurrentIsPassword().map(|b| b.as_bool()).ok(),
                )
            };
            let mut out = String::new();
            match a.GetFocusedElement() {
                Ok(f) => out.push_str(&format!("focused: {}", info(&f))),
                Err(e) => out.push_str(&format!("focused: 错误 {e}")),
            }
            if let Some((x, y)) = at {
                match a.ElementFromPoint(POINT { x, y }) {
                    Ok(e) => out.push_str(&format!(" | at: {}", info(&e))),
                    Err(e) => out.push_str(&format!(" | at: 错误 {e}")),
                }
            }
            out
        }
    })
    .join();
    r.unwrap_or_else(|_| "线程出错".into())
}
