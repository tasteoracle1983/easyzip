//! 剪贴板写入的正确性验证：写入后立刻在同一进程读回 CF_HDROP。

#![cfg(windows)]

use std::path::PathBuf;

use core_clipboard::copy_files_to_clipboard;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::DragQueryFileW;
use windows::Win32::UI::Shell::HDROP;

use std::sync::Mutex;

/// 剪贴板是全局资源，测试必须串行，否则互相干扰。
static LOCK: Mutex<()> = Mutex::new(());

#[test]
fn writes_cf_hdrop_with_real_paths() {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("测试 文件.txt");
    std::fs::write(&file, b"hello").unwrap();

    copy_files_to_clipboard(std::slice::from_ref(&file)).expect("写入剪贴板失败");

    unsafe {
        OpenClipboard(None).expect("打开剪贴板失败");
        let handle = GetClipboardData(CF_HDROP.0.into()).expect("剪贴板没有 CF_HDROP");
        let hdrop = HDROP(handle.0);

        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        assert_eq!(count, 1, "应恰好有 1 个文件");

        let len = DragQueryFileW(hdrop, 0, None);
        let mut buf = vec![0u16; len as usize + 1];
        let written = DragQueryFileW(hdrop, 0, Some(&mut buf));
        assert_eq!(written, len);

        let got = String::from_utf16_lossy(&buf[..len as usize]);
        assert_eq!(PathBuf::from(&got), file, "路径应逐字一致");

        CloseClipboard().expect("关闭剪贴板失败");
    }
}

#[test]
fn writes_multiple_files() {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();

    copy_files_to_clipboard(&[a, b]).expect("写入剪贴板失败");

    unsafe {
        OpenClipboard(None).unwrap();
        let handle = GetClipboardData(CF_HDROP.0.into()).unwrap();
        let count = DragQueryFileW(HDROP(handle.0), 0xFFFF_FFFF, None);
        assert_eq!(count, 2);
        CloseClipboard().unwrap();
    }
}
