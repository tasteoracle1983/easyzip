//! M1 ZIP 核心集成测试。
//!
//! 覆盖：往返、AES 密码、Zip Slip、GBK 文件名、目录递归、取消、空文件、较大文件。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use core_archive::{ArchiveFormat, CompressOptions, collect_files, create_writer, open_reader};
use zip::write::SimpleFileOptions;

fn workspace_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("创建临时目录失败")
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn compress(src: &[PathBuf], dest: &Path, password: Option<&str>) {
    let files = collect_files(src).unwrap();
    let opts = CompressOptions {
        volume_size: None,
        format: ArchiveFormat::Zip,
        level: 6,
        password: password.map(|p| p.to_string()),
    };
    let mut writer = create_writer(dest, &opts).unwrap();
    for f in &files {
        if f.is_dir {
            writer.add_dir(&f.abs, &f.rel).unwrap();
        } else {
            writer.add_file(&f.abs, &f.rel).unwrap();
        }
    }
    writer.finish().unwrap();
}

fn extract(archive: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let mut reader = open_reader(archive, password)?;
    reader.extract_all(dest, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))?;
    Ok(())
}

#[test]
fn roundtrip_files_and_subdirs() {
    let tmp = workspace_dir();
    let src = tmp.path().join("src");
    write_file(&src.join("a.txt"), b"hello");
    write_file(&src.join("sub/b.bin"), &[0u8, 1, 2, 255, 254]);
    write_file(&src.join("sub/deep/c.txt"), b"deep");

    let archive = tmp.path().join("out.zip");
    compress(&[src], &archive, None);
    assert!(archive.is_file());

    let reader = open_reader(&archive, None).unwrap();
    let names: Vec<String> = reader
        .entries()
        .iter()
        .map(|e| e.relative_path.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(names.iter().any(|n| n.ends_with("a.txt")));
    assert!(names.iter().any(|n| n.ends_with("sub/b.bin")));
    assert!(names.iter().any(|n| n.ends_with("sub/deep/c.txt")));

    let dest = tmp.path().join("out");
    extract(&archive, &dest, None).unwrap();
    assert_eq!(std::fs::read(dest.join("src/a.txt")).unwrap(), b"hello");
    assert_eq!(std::fs::read(dest.join("src/sub/b.bin")).unwrap(), [0u8, 1, 2, 255, 254]);
    assert_eq!(std::fs::read(dest.join("src/sub/deep/c.txt")).unwrap(), b"deep");
}

#[test]
fn empty_file_roundtrip() {
    let tmp = workspace_dir();
    let src = tmp.path().join("empty.txt");
    std::fs::write(&src, b"").unwrap();

    let archive = tmp.path().join("empty.zip");
    compress(&[src], &archive, None);

    let dest = tmp.path().join("out");
    extract(&archive, &dest, None).unwrap();
    assert_eq!(std::fs::read(dest.join("empty.txt")).unwrap().len(), 0);
}

#[test]
fn aes_password_roundtrip_and_wrong_password() {
    let tmp = workspace_dir();
    let src = tmp.path().join("secret.txt");
    std::fs::write(&src, "机密内容 top secret".as_bytes()).unwrap();

    let archive = tmp.path().join("secret.zip");
    compress(&[src], &archive, Some("hunter2"));

    // 无密码 → 明确报错
    let err = extract(&archive, &tmp.path().join("no-pw"), None).unwrap_err();
    assert!(err.to_string().contains("密码"), "错误信息应提示密码：{err}");

    // 错误密码 → 报错
    let err = extract(&archive, &tmp.path().join("bad-pw"), Some("wrong")).unwrap_err();
    assert!(
        err.to_string().contains("解密") || err.to_string().contains("密码"),
        "错误密码应报解密失败：{err}"
    );

    // 正确密码 → 内容一致
    let dest = tmp.path().join("ok");
    extract(&archive, &dest, Some("hunter2")).unwrap();
    assert_eq!(std::fs::read(dest.join("secret.txt")).unwrap(), "机密内容 top secret".as_bytes());
}

#[test]
fn rejects_parent_traversal_entry() {
    let tmp = workspace_dir();
    let archive = tmp.path().join("evil.zip");

    // 手工构造含 ../ 条目的 ZIP
    {
        let file = std::fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default().name(b"../evil.txt");
        writer.start_file_with_options(opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.finish().unwrap();
    }

    let dest = tmp.path().join("safe");
    let err = extract(&archive, &dest, None).unwrap_err();
    assert!(
        err.to_string().contains("安全")
            || err.to_string().contains("穿越")
            || err.to_string().contains("取消"),
        "应拒绝不安全条目：{err}"
    );
    assert!(!tmp.path().join("evil.txt").exists(), "不得在根目录外落盘");
}

#[test]
fn decodes_gbk_entry_name() {
    let tmp = workspace_dir();
    let archive = tmp.path().join("gbk.zip");
    let gbk_name: &[u8] = &[0xD6, 0xD0, 0xCE, 0xC4, 0x2E, 0x74, 0x78, 0x74]; // 中文.txt

    {
        let file = std::fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default().name(gbk_name);
        writer.start_file_with_options(opts).unwrap();
        writer.write_all(b"gbk").unwrap();
        writer.finish().unwrap();
    }

    let reader = open_reader(&archive, None).unwrap();
    let names: Vec<String> =
        reader.entries().iter().map(|e| e.relative_path.to_string_lossy().to_string()).collect();
    assert_eq!(names, vec!["中文.txt".to_string()]);
}

#[test]
fn directory_tree_keeps_structure() {
    let tmp = workspace_dir();
    let src = tmp.path().join("pkg");
    write_file(&src.join("x.txt"), b"x");
    write_file(&src.join("nested/y.txt"), b"y");
    std::fs::create_dir_all(src.join("empty")).unwrap();

    let archive = tmp.path().join("pkg.zip");
    compress(std::slice::from_ref(&src), &archive, None);

    let reader = open_reader(&archive, None).unwrap();
    let entries = reader.entries();
    let names: Vec<String> =
        entries.iter().map(|e| e.relative_path.to_string_lossy().replace('\\', "/")).collect();
    assert!(
        entries.iter().any(|e| e.is_dir && e.relative_path == Path::new("pkg")),
        "应包含 pkg 目录条目：{names:?}"
    );
    assert!(names.contains(&"pkg/x.txt".to_string()), "{names:?}");
    assert!(names.contains(&"pkg/nested/y.txt".to_string()), "{names:?}");
    assert!(names.contains(&"pkg/empty/".to_string()), "嵌套空目录应保留：{names:?}");
}

#[test]
fn cancel_stops_extraction() {
    let tmp = workspace_dir();
    let src = tmp.path().join("big.txt");
    std::fs::write(&src, vec![b'a'; 1024]).unwrap();
    let archive = tmp.path().join("big.zip");
    compress(&[src], &archive, None);

    let mut reader = open_reader(&archive, None).unwrap();
    let cancel = Arc::new(AtomicBool::new(true)); // 立即取消
    let err = reader.extract_all(&tmp.path().join("out"), cancel, Box::new(|_, _| {})).unwrap_err();
    assert!(err.to_string().contains("取消"), "应报告取消：{err}");
}

#[test]
fn extracts_multimegabyte_file() {
    let tmp = workspace_dir();
    let src = tmp.path().join("large.bin");
    let data: Vec<u8> = (0..(4 * 1024 * 1024)).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();

    let archive = tmp.path().join("large.zip");
    compress(&[src], &archive, None);

    let dest = tmp.path().join("out");
    extract(&archive, &dest, None).unwrap();
    let got = std::fs::read(dest.join("large.bin")).unwrap();
    assert_eq!(got.len(), data.len());
    assert_eq!(got, data);
}
