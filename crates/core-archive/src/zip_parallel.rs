//! ZIP 并行压缩：多线程预压缩到临时单条目 zip，再 raw_copy 汇编成最终归档。
//!
//! zip 格式的 local header 必须顺序写入，zip crate 不支持并发 append；
//! 但 `ZipWriter::raw_copy_file` 可以把已压缩的条目原样拷入（不重压缩）。
//! 因此拆成两阶段：
//! - 阶段一（CPU 密集）：N 个工作线程把各自分到的文件压缩进临时单条目 zip；
//! - 阶段二（IO 密集）：主线程按原顺序把临时包 raw_copy 汇编进最终归档。
//!
//! 限制：加密归档（AES）不走此路径——raw copy 对加密条目的元数据传递
//! 未做兼容性验证，密码路径保持流式串行；level 0（Stored）无压缩收益，也串行。

use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use tempfile::NamedTempFile;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::counting::{CountingReader, new_counter};
use crate::{ArchiveFormat, ByteProgress, CompressOptions, PendingFile};

/// 并行路径的门槛：非目录条目 ≥ 4 且总原始体积 ≥ 4MB。
/// 小任务走并行反而亏（临时文件 IO + 线程开销）。
const MIN_FILES: usize = 4;
const MIN_TOTAL: u64 = 4 * 1024 * 1024;

/// 是否满足并行压缩条件。
pub fn should_parallel(options: &CompressOptions, files: &[PendingFile]) -> bool {
    options.password.is_none()
        && options.level > 0
        && options.format == ArchiveFormat::Zip
        && files.iter().filter(|f| !f.is_dir).count() >= MIN_FILES
        && files.iter().filter(|f| !f.is_dir).map(|f| f.size).sum::<u64>() >= MIN_TOTAL
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8)
}

/// 两阶段并行写 ZIP。`progress` 语义与流式路径一致：按「已读源字节」累计上报。
pub fn write_zip_parallel(
    dest: &Path,
    options: &CompressOptions,
    files: &[PendingFile],
    progress: Option<ByteProgress>,
    cancel: &AtomicBool,
) -> Result<()> {
    let workers = worker_count();
    let counter = new_counter();

    // 阶段一：预压缩。file_slots[i] 对应 files[i] 的临时单条目 zip。
    let file_slots: Vec<Mutex<Option<NamedTempFile>>> =
        (0..files.len()).map(|_| Mutex::new(None)).collect();

    let compress_result: Result<()> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for w in 0..workers {
            let files = &files;
            let file_slots = &file_slots;
            let counter = &counter;
            let progress = &progress;
            handles.push(scope.spawn(move || -> Result<()> {
                for (i, f) in files.iter().enumerate() {
                    if f.is_dir || i % workers != w {
                        continue;
                    }
                    if cancel.load(Ordering::Relaxed) {
                        bail!("操作已取消");
                    }
                    let tmp = NamedTempFile::new()?;
                    let opts = SimpleFileOptions::default()
                        .compression_method(CompressionMethod::Deflated)
                        .compression_level(Some(options.level));
                    let name = f.rel.to_string_lossy().replace('\\', "/");
                    let src = File::open(&f.abs)
                        .with_context(|| format!("无法读取源文件：{}", f.abs.display()))?;
                    let mut zw =
                        ZipWriter::new(BufWriter::with_capacity(64 * 1024, tmp.reopen()?));
                    zw.start_file(name.clone(), opts)?;
                    let mut reader = CountingReader::new(
                        BufReader::with_capacity(64 * 1024, src),
                        std::sync::Arc::clone(counter),
                        progress.clone(),
                    );
                    std::io::copy(&mut reader, &mut zw)?;
                    let mut bw = zw.finish()?;
                    bw.flush()?;
                    *file_slots[i].lock().unwrap() = Some(tmp);
                }
                Ok(())
            }));
        }
        let mut first_err = None;
        for h in handles {
            match h.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) if first_err.is_none() => first_err = Some(e),
                Ok(Err(_)) => {}
                Err(_) if first_err.is_none() => {
                    first_err = Some(anyhow!("并行压缩线程崩溃"))
                }
                Err(_) => {}
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    });
    compress_result?;

    // 阶段二：按原顺序汇编（目录条目直接写，文件条目 raw copy，不重压缩）。
    let out = File::create(dest).with_context(|| format!("无法创建归档：{}", dest.display()))?;
    let mut writer = ZipWriter::new(BufWriter::with_capacity(64 * 1024, out));
    for (i, f) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("操作已取消");
        }
        if f.is_dir {
            let name = f.rel.to_string_lossy().replace('\\', "/");
            let name = if name.ends_with('/') { name } else { format!("{name}/") };
            writer.add_directory(name, SimpleFileOptions::default())?;
        } else {
            let mut guard = file_slots[i].lock().unwrap();
            let tmp = guard
                .take()
                .ok_or_else(|| anyhow!("并行压缩结果缺失：{}", f.rel.display()))?;
            let file = tmp.reopen()?;
            let mut archive = ZipArchive::new(file)?;
            let zf = archive.by_index(0)?;
            writer.raw_copy_file(zf)?;
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompressOptions, create_archive_from_files, open_reader};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn zip_options() -> CompressOptions {
        CompressOptions {
            format: ArchiveFormat::Zip,
            level: 6,
            password: None,
            volume_size: None,
        }
    }

    /// 6 个 1MB 可压缩文件 → 走并行路径 → 回环校验条目名与内容。
    #[test]
    fn parallel_zip_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let payload = "easyzip parallel ".repeat(64 * 1024); // ≈1MB
        let files: Vec<PendingFile> = (0..6)
            .map(|i| {
                let p = dir.path().join(format!("f{i}.txt"));
                std::fs::write(&p, &payload).unwrap();
                PendingFile {
                    abs: p,
                    rel: PathBuf::from(format!("f{i}.txt")),
                    size: payload.len() as u64,
                    is_dir: false,
                }
            })
            .collect();
        assert!(should_parallel(&zip_options(), &files));

        let dest = dir.path().join("out.zip");
        create_archive_from_files(&dest, &zip_options(), &files, None, &AtomicBool::new(false))
            .unwrap();

        let mut reader = open_reader(&dest, None).unwrap();
        let entries = reader.entries();
        assert_eq!(entries.len(), 6);
        let mut names: Vec<String> =
            entries.iter().map(|e| e.relative_path.to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, (0..6).map(|i| format!("f{i}.txt")).collect::<Vec<_>>());

        let out = dir.path().join("extracted");
        std::fs::create_dir_all(&out).unwrap();
        reader
            .extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))
            .unwrap();
        for i in 0..6 {
            let c = std::fs::read_to_string(out.join(format!("f{i}.txt"))).unwrap();
            assert_eq!(c, payload);
        }
    }

    /// 嵌套相对路径 + 目录条目混合：汇编顺序与目录结构保持一致。
    #[test]
    fn parallel_zip_with_dirs_and_nested() {
        let dir = tempfile::tempdir().unwrap();
        let payload = "nested content ".repeat(128 * 1024); // ≈1.9MB，4 个共 7.7MB 过门槛
        let mut files = Vec::new();
        std::fs::create_dir_all(dir.path().join("sub/deep")).unwrap();
        for (rel_text, _i) in
            [("sub/a.txt", 0), ("sub/deep/b.txt", 1), ("c.txt", 2), ("sub/deep/d.txt", 3)]
        {
            let p = dir.path().join(rel_text);
            std::fs::write(&p, &payload).unwrap();
            files.push(PendingFile {
                abs: p,
                rel: PathBuf::from(rel_text),
                size: payload.len() as u64,
                is_dir: false,
            });
        }
        // 插入两个目录条目（walkdir 语义：目录在子项之前）
        files.insert(
            0,
            PendingFile {
                abs: dir.path().join("sub"),
                rel: PathBuf::from("sub"),
                size: 0,
                is_dir: true,
            },
        );
        files.insert(
            2,
            PendingFile {
                abs: dir.path().join("sub/deep"),
                rel: PathBuf::from("sub/deep"),
                size: 0,
                is_dir: true,
            },
        );
        assert!(should_parallel(&zip_options(), &files));

        let dest = dir.path().join("nested.zip");
        create_archive_from_files(&dest, &zip_options(), &files, None, &AtomicBool::new(false))
            .unwrap();

        let mut reader = open_reader(&dest, None).unwrap();
        let entries = reader.entries();
        let dirs = entries.iter().filter(|e| e.is_dir).count();
        assert_eq!(dirs, 2);

        // 嵌套内容回环
        let out = dir.path().join("x");
        std::fs::create_dir_all(&out).unwrap();
        reader
            .extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {}))
            .unwrap();
        let c = std::fs::read_to_string(out.join("sub/deep/b.txt")).unwrap();
        assert_eq!(c, payload);
    }

    /// 密码/低门槛场景必须回退串行流式路径。
    #[test]
    fn should_not_parallel_with_password_or_small_task() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PendingFile> = (0..6)
            .map(|i| PendingFile {
                abs: dir.path().join(format!("s{i}.txt")),
                rel: PathBuf::from(format!("s{i}.txt")),
                size: 100,
                is_dir: false,
            })
            .collect();
        // 体积不足
        assert!(!should_parallel(&zip_options(), &files));

        let mut encrypted = zip_options();
        encrypted.password = Some("pw".into());
        assert!(!should_parallel(&encrypted, &files));
    }
}
