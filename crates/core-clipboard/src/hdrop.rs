//! CF_HDROP 正确实现（修正 v1.0 的 DROPFILES 结构错误）。
//!
//! DROPFILES 只有 4 个字段（pFiles/pt/fNC/fWide，共 20 字节）。
//! 没有 effects 字段；DROPEFFECT_COPY 属于拖放 API，不属于剪贴板结构。

use std::ptr;

use anyhow::Result;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::HSTRING;

#[repr(C)]
#[derive(Clone, Copy)]
struct DropFiles {
    p_files: u32,
    x: u32,
    y: u32,
    f_nc: i32,
    f_wide: i32,
}

pub fn copy_files_to_clipboard(files: &[std::path::PathBuf]) -> Result<()> {
    if files.is_empty() {
        anyhow::bail!("剪贴板文件列表不能为空");
    }

    let mut paths_w: Vec<u16> = Vec::new();
    for path in files {
        let wide = HSTRING::from(path.as_os_str());
        // HSTRING 解引用为 &[u16]（windows-rs 0.62）
        paths_w.extend_from_slice(&wide);
        paths_w.push(0);
    }
    paths_w.push(0); // 双 NUL 结尾

    unsafe {
        OpenClipboard(None)?;
        if let Err(e) = EmptyClipboard() {
            let _ = CloseClipboard();
            return Err(e.into());
        }

        let header_size = std::mem::size_of::<DropFiles>() as u32;
        let total = header_size as usize + paths_w.len() * 2;
        let hglb = GlobalAlloc(GMEM_MOVEABLE, total)?;
        let p = GlobalLock(hglb) as *mut u8;

        let df = DropFiles { p_files: header_size, x: 0, y: 0, f_nc: 0, f_wide: 1 };
        ptr::write_unaligned(p as *mut DropFiles, df);
        ptr::copy_nonoverlapping(
            paths_w.as_ptr() as *const u8,
            p.add(header_size as usize),
            paths_w.len() * 2,
        );

        let _ = GlobalUnlock(hglb);

        // SetClipboardData 接受 Option<HANDLE>；成功后所有权转移给系统，不得 GlobalFree
        if let Err(e) = SetClipboardData(CF_HDROP.0.into(), Some(HANDLE(hglb.0))) {
            let _ = CloseClipboard();
            return Err(e.into());
        }
        CloseClipboard()?;
    }

    Ok(())
}

/// 读取剪贴板里当前的文件列表（供诊断/验证使用）。
pub fn read_files_from_clipboard() -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    unsafe {
        OpenClipboard(None)?;
        let result = (|| -> Result<()> {
            let handle = match GetClipboardData(CF_HDROP.0.into()) {
                Ok(h) => h,
                Err(_) => return Ok(()),
            };
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len as usize + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                out.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result?;
    }
    Ok(out)
}

/// 验证路径可转 UTF-16。
#[cfg(test)]
fn hstring_from_path(path: &std::path::Path) -> Vec<u16> {
    HSTRING::from(path.as_os_str()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_to_wide() {
        let w = hstring_from_path(std::path::Path::new("C:/tmp/中文.txt"));
        assert!(w.len() > 5);
    }

    #[test]
    fn dropfiles_layout() {
        assert_eq!(std::mem::size_of::<DropFiles>(), 20);
    }
}
