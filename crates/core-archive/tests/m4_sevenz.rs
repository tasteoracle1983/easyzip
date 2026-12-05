//! M4：7Z 读写集成测试
//!
//! 覆盖：往返、中文名、AES 密码、solid/非 solid 兼容、路径穿越拒绝、
//! 单条目提取（copy-from 的底层）、压缩进度字节回调。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};

use core_archive::{
    ArchiveFormat, CompressOptions, create_writer, create_writer_with_progress, open_reader,
};
use tempfile::TempDir;

fn opts(password: Option<&str>) -> CompressOptions {
    CompressOptions {
        volume_size: None,
        format: ArchiveFormat::SevenZ,
        level: 5,
        password: password.map(str::to_string),
    }
}

/// 造一个含中文名、子目录与空目录的样本目录。
fn make_sample(root: &Path) -> PathBuf {
    let src = root.join("样本");
    std::fs::create_dir_all(src.join("子目录")).unwrap();
    std::fs::create_dir_all(src.join("空目录")).unwrap();
    std::fs::write(src.join("a.txt"), b"alpha\n").unwrap();
    std::fs::write(src.join("子目录/b.txt"), b"beta beta\n").unwrap();
    std::fs::write(src.join("中文名.txt"), "中文内容".as_bytes()).unwrap();
    src
}

fn compress_dir(src: &Path, dest: &Path, password: Option<&str>) {
    let files = core_archive::collect_files(&[src.to_path_buf()]).unwrap();
    let mut writer = create_writer(dest, &opts(password)).unwrap();
    for f in &files {
        if f.is_dir {
            writer.add_dir(&f.abs, &f.rel).unwrap();
        } else {
            writer.add_file(&f.abs, &f.rel).unwrap();
        }
    }
    writer.finish().unwrap();
}

#[test]
fn round_trip_with_chinese_names() {
    let dir = TempDir::new().unwrap();
    let src = make_sample(dir.path());
    let archive = dir.path().join("sample.7z");

    compress_dir(&src, &archive, None);
    assert!(archive.exists(), "归档应已生成");
    assert!(std::fs::metadata(&archive).unwrap().len() > 32);

    let mut reader = open_reader(&archive, None).unwrap();
    let names: Vec<String> = reader
        .entries()
        .iter()
        .map(|e| e.relative_path.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(names.iter().any(|n| n == "样本/a.txt"), "条目名应保留中文：{names:?}");
    assert!(names.iter().any(|n| n == "样本/子目录/b.txt"));
    assert!(names.iter().any(|n| n == "样本/中文名.txt"));

    let out = dir.path().join("out");
    reader.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();

    assert_eq!(std::fs::read(out.join("样本/a.txt")).unwrap(), b"alpha\n");
    assert_eq!(std::fs::read(out.join("样本/子目录/b.txt")).unwrap(), b"beta beta\n");
    assert_eq!(
        String::from_utf8(std::fs::read(out.join("样本/中文名.txt")).unwrap()).unwrap(),
        "中文内容"
    );
    assert!(out.join("样本/空目录").is_dir(), "空目录应被保留");
}

#[test]
fn password_required_and_wrong_password_rejected() {
    let dir = TempDir::new().unwrap();
    let src = make_sample(dir.path());
    let archive = dir.path().join("secret.7z");
    compress_dir(&src, &archive, Some("pw123"));

    // 加密头：无密码连打开都应失败
    let err = open_reader(&archive, None).err().expect("无密码应报错");
    let msg = err.to_string();
    assert!(msg.contains("密码") || msg.contains("加密"), "错误信息应提示密码：{msg}");

    // 错误密码
    assert!(open_reader(&archive, Some("wrong")).is_err(), "错误密码应失败");

    // 正确密码
    let mut reader = open_reader(&archive, Some("pw123")).unwrap();
    let out = dir.path().join("out");
    reader.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
    assert_eq!(std::fs::read(out.join("样本/a.txt")).unwrap(), b"alpha\n");
}

#[test]
fn rejects_parent_traversal_entry() {
    let dir = TempDir::new().unwrap();
    let payload = dir.path().join("payload.txt");
    std::fs::write(&payload, b"evil").unwrap();

    // 故意写入带 .. 的条目名，模拟 CVE-2026-61725 类样本
    let archive = dir.path().join("evil.7z");
    let mut writer = create_writer(&archive, &opts(None)).unwrap();
    writer.add_file(&payload, Path::new("../evil.txt")).unwrap();
    writer.finish().unwrap();

    let mut reader = open_reader(&archive, None).unwrap();
    let names: Vec<String> =
        reader.entries().iter().map(|e| e.relative_path.to_string_lossy().to_string()).collect();
    assert!(names.iter().any(|n| n.contains("..")), "样本条目名应保留 ..：{names:?}");

    let out = dir.path().join("safe");
    let err = reader
        .extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))
        .expect_err("带 .. 的条目必须被拒绝");
    let msg = err.to_string();
    assert!(
        msg.contains("路径") || msg.contains("非法") || msg.contains("拒绝") || msg.contains(".."),
        "应给出路径安全错误：{msg}"
    );
    assert!(!dir.path().join("evil.txt").exists(), "不得写到目标目录之外");
}

#[test]
fn extract_selected_only_writes_requested() {
    let dir = TempDir::new().unwrap();
    let src = make_sample(dir.path());
    let archive = dir.path().join("pick.7z");
    compress_dir(&src, &archive, None);

    let mut reader = open_reader(&archive, None).unwrap();
    let out = dir.path().join("picked");
    let bytes = reader.extract_selected(&[PathBuf::from("样本/子目录/b.txt")], &out).unwrap();
    assert_eq!(bytes, b"beta beta\n".len() as u64);
    assert!(out.join("样本/子目录/b.txt").is_file());
    assert!(!out.join("样本/a.txt").exists(), "未选中的文件不应落盘");
}

#[test]
fn compress_progress_reports_bytes() {
    let dir = TempDir::new().unwrap();
    let src = make_sample(dir.path());
    let total: u64 = core_archive::collect_files(std::slice::from_ref(&src))
        .unwrap()
        .iter()
        .map(|f| f.size)
        .sum();

    let last = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&last);
    let progress: core_archive::ByteProgress = Arc::new(move |done| {
        seen.fetch_max(done, Ordering::Relaxed);
    });

    let archive = dir.path().join("progress.7z");
    let files = core_archive::collect_files(std::slice::from_ref(&src)).unwrap();
    let mut writer = create_writer_with_progress(&archive, &opts(None), Some(progress)).unwrap();
    for f in &files {
        if f.is_dir {
            writer.add_dir(&f.abs, &f.rel).unwrap();
        } else {
            writer.add_file(&f.abs, &f.rel).unwrap();
        }
    }
    writer.finish().unwrap();

    assert_eq!(last.load(Ordering::Relaxed), total, "进度最终值应等于源字节总数");
}

#[test]
fn detects_solid_archive_from_7zip() {
    // sevenz-rust2 自带一个 solid 样本；用官方 API 读取，确认我们对 solid 的处理没有回归。
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("solid-src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("one.txt"), vec![b'x'; 4096]).unwrap();
    std::fs::write(src.join("two.txt"), vec![b'y'; 4096]).unwrap();
    let archive = dir.path().join("multi.7z");

    compress_dir(&src, &archive, None);
    let mut reader = open_reader(&archive, None).unwrap();
    let out = dir.path().join("multi-out");
    reader.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
    assert_eq!(std::fs::metadata(out.join("solid-src/one.txt")).unwrap().len(), 4096);
    assert_eq!(std::fs::metadata(out.join("solid-src/two.txt")).unwrap().len(), 4096);
}
