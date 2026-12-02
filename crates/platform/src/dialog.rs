//! 系统的选文件对话框。gpui 自带的 `prompt_for_paths` 不能设文件类型,这里自己调 `IFileOpenDialog`。
//!
//! 对话框是模态的,会在里面转消息循环。必须在界面线程上、且不在任何实体的更新中调用
//! (gpui 自己也是放进前台任务里调用的)。

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR};

/// 一种文件类型:显示的名字和匹配模式(如 `*.mdx`,多个用分号隔开)
pub struct FileType<'a> {
    pub name: &'a str,
    pub pattern: &'a str,
}

/// 选一个或多个已存在的文件。`types` 的第一项是默认的类型。取消时返回 `Ok(None)`。
pub fn open_files(owner: isize, title: &str, types: &[FileType], multiple: bool) -> Result<Option<Vec<PathBuf>>, String> {
    let err = |e: windows::core::Error| format!("打不开选文件对话框:{e}");
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).map_err(err)?;
        let mut options = FOS_FILEMUSTEXIST;
        if multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        dialog.SetOptions(options).map_err(err)?;
        dialog.SetTitle(&HSTRING::from(title)).map_err(err)?;
        // 字符串要活到 SetFileTypes 返回
        let names: Vec<HSTRING> = types.iter().map(|t| HSTRING::from(t.name)).collect();
        let patterns: Vec<HSTRING> = types.iter().map(|t| HSTRING::from(t.pattern)).collect();
        let specs: Vec<COMDLG_FILTERSPEC> = names
            .iter()
            .zip(&patterns)
            .map(|(n, p)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(p.as_ptr()) })
            .collect();
        if !specs.is_empty() {
            dialog.SetFileTypes(&specs).map_err(err)?;
            dialog.SetFileTypeIndex(1).map_err(err)?;
        }
        let owner = (owner != 0).then_some(HWND(owner as *mut _));
        if dialog.Show(owner).is_err() {
            return Ok(None); // 取消
        }
        let results = dialog.GetResults().map_err(err)?;
        let count = results.GetCount().map_err(err)?;
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item = results.GetItemAt(i).map_err(err)?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(err)?;
            let path = name.to_string().map_err(|e| format!("路径不是有效的文字:{e}"));
            windows::Win32::System::Com::CoTaskMemFree(Some(name.0 as *const _));
            paths.push(PathBuf::from(path?));
        }
        Ok((!paths.is_empty()).then_some(paths))
    }
}
