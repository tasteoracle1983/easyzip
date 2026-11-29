//! RAR 只读链路测试：样本来自 unrar crate 自带的 data 目录。
//! 通过环境变量 UNRAR_DATA 指定；未设置时跳过。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use core_archive::{ArchiveFormat, detect_format, modify_archive, open_reader, ModifyRequest};

fn unrar_data() -> Option<PathBuf> {
    std::env::var("UNRAR_DATA").ok().map(PathBuf::from)
}

#[test]
fn rar_full_pipeline() {
    let Some(data) = unrar_data() else { return };

    // 普通 RAR5：探测 + 列表
    let plain = data.join("dir.rar");
    let plain = if plain.exists() { plain } else { data.join("version.rar") };
    if !plain.exists() {
        panic!("UNRAR_DATA 里没有可用样本");
    }
    assert_eq!(detect_format(&plain).unwrap(), ArchiveFormat::Rar);
    let mut r = open_reader(&plain, None).unwrap();
    let entries = r.entries();
    assert!(!entries.is_empty());
    println!("entries: {entries:?}");

    // 解压全部
    let dest = std::env::temp_dir().join(format!("easyzip-rar-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dest);
    r.extract_all(
        &dest,
        Arc::new(AtomicBool::new(false)),
        Box::new(|_, _| {}),
    )
    .unwrap();
    let extracted: Vec<_> = std::fs::read_dir(&dest).unwrap().collect();
    assert!(!extracted.is_empty(), "解压后目录不应为空");
    std::fs::remove_dir_all(&dest).unwrap();

    // 加密 RAR：列目录可以不带密码，解压必须提供正确密码
    let crypted = data.join("crypted.rar");
    if crypted.exists() {
        let mut no_pw = open_reader(&crypted, None).unwrap();
        let dest0 = std::env::temp_dir().join(format!("easyzip-rar-nopw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest0);
        let err = no_pw
            .extract_all(&dest0, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))
            .err()
            .expect("无密码解压应失败");
        assert!(err.to_string().contains("加密") || err.to_string().contains("密码"), "实际错误：{err}");

        let mut wrong = open_reader(&crypted, Some("wrong-password")).unwrap();
        let err = wrong
            .extract_all(&dest0, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))
            .err()
            .expect("错误密码解压应失败");
        std::fs::remove_dir_all(&dest0).ok();

        let mut cr = open_reader(&crypted, Some("unrar")).unwrap();
        assert!(!cr.entries().is_empty());
        let dest2 = std::env::temp_dir().join(format!("easyzip-rar-crypt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest2);
        cr.extract_all(
            &dest2,
            Arc::new(AtomicBool::new(false)),
            Box::new(|_, _| {}),
        )
        .unwrap();
        std::fs::remove_dir_all(&dest2).unwrap();
    }

    // 修改类操作必须被拒绝
    let err = modify_archive(&ModifyRequest {
        archive: plain,
        password: None,
        add: vec![],
        remove: vec!["anything".into()],
    })
    .err()
    .expect("RAR 修改应被拒绝");
    assert!(err.to_string().contains("只读"), "实际错误：{err}");
}
