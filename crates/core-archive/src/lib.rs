//! 归档格式抽象层：统一 ZIP / 7Z / RAR(只读) / tar 系(只读) 的读写接口。
//!
//! - ZIP：读写、AES-256、GBK 文件名兜底、ZIP64。
//! - 7Z：读写、AES-256（含加密头）、LZMA2、solid block 流式解压、分卷（.7z.001 切块，兼容 7-Zip）。
//! - RAR：只读（官方 UnRAR 库），RAR4/RAR5、加密、多卷；
//!   版权限制不支持创建/修改。
//! - tar 系：只读 tar / tar.gz / tgz / tar.bz2 / tar.xz / tar.zst。
//!
//! 所有解压入口强制经过 core-security 的路径校验。

mod counting;
mod filename;
mod modify;
mod rar_reader;
mod sevenz_reader;
mod sevenz_writer;
mod split;
mod tar_reader;
mod zip_parallel;
mod zip_reader;
mod zip_writer;
mod zstd_reader;
mod zstd_writer;

pub use split::{join_volumes, parse_volume_size, split_file, split_first_volume};
pub use zstd_reader::ZstdArchiveReader;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub use filename::{decode_zip_name, is_utf8_flag_set};
pub use modify::{ModifyRequest, modify_archive};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    /// 只读：官方 UnRAR 库解压端。
    Rar,
    /// 只读：tar / tar.gz / tar.bz2 / tar.xz / tar.zst。
    Tar,
    /// ZSTD：单文件 = 裸 .zst 帧；目录/多文件 = tar + zst（.tar.zst）。
    Zstd,
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
            Self::Tar => "tar",
            Self::Zstd => "zst",
        }
    }

    /// 只读格式（版权或语义限制，不支持创建/修改）。
    pub fn is_read_only(self) -> bool {
        matches!(self, Self::Rar | Self::Tar)
    }
}

#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub relative_path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub compressed_size: u64,
    /// 条目最后修改时间，已格式化为 "YYYY-MM-DD HH:mm"（本地时间语义）；无法取得时为 None
    pub mtime: Option<String>,
}

/// UNIX 秒 → (年, 月, 日)（civil_from_days 算法）
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 由日期时间分量直接格式化（不做时区换算，分量即本地时间语义）
pub(crate) fn format_local(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> String {
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

#[derive(Debug, Clone)]
pub struct CompressOptions {
    pub format: ArchiveFormat,
    pub level: i64,
    pub password: Option<String>,
    /// 分卷大小（字节）。仅 7Z 支持；None = 不分卷。
    pub volume_size: Option<u64>,
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self { format: ArchiveFormat::Zip, level: 6, password: None, volume_size: None }
    }
}

pub type ProgressFn = Box<dyn Fn(u64, u64) + Send>;

/// 压缩进度回调：参数是「已读源字节」的累计值。
pub type ByteProgress = std::sync::Arc<dyn Fn(u64) + Send + Sync>;

pub trait ArchiveWriter {
    fn add_file(&mut self, abs: &Path, rel: &Path) -> Result<()>;
    fn add_dir(&mut self, abs: &Path, rel: &Path) -> Result<()>;
    fn finish(&mut self) -> Result<()>;
}

pub trait ArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry>;
    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64>;
    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: ProgressFn,
    ) -> Result<()>;

    /// 只解压指定条目。默认实现逐条调用 `extract_one`；
    /// solid 7Z 会覆盖此方法，用单次遍历完成，避免重复解码整个块。
    fn extract_selected(&mut self, rels: &[PathBuf], dest_root: &Path) -> Result<u64> {
        let mut total = 0;
        for rel in rels {
            total += self.extract_one(rel, dest_root)?;
        }
        Ok(total)
    }
}

/// 待压缩条目：绝对路径、归档内相对路径、原始大小、是否为目录。
#[derive(Debug, Clone)]
pub struct PendingFile {
    pub abs: PathBuf,
    pub rel: PathBuf,
    pub size: u64,
    pub is_dir: bool,
}

/// 递归展开待压缩路径，返回扁平的条目清单（不排除任何文件）。
pub fn collect_files(inputs: &[PathBuf]) -> Result<Vec<PendingFile>> {
    collect_files_excluding(inputs, &[])
}

/// 递归展开待压缩路径，排除匹配 glob 模式的条目。
///
/// 匹配规则：模式同时作用于**完整相对路径**与**文件名**——
/// `node_modules` 匹配任意层级的该目录（并整棵剪掉），
/// `*.log` 匹配任意层级的 log 文件。`*` 不跨目录分隔符，
/// 需要跨层用 `**`（如 `build/**/*.tmp`）。
pub fn collect_files_excluding(
    inputs: &[PathBuf],
    patterns: &[String],
) -> Result<Vec<PendingFile>> {
    use walkdir::WalkDir;

    let glob_set = if patterns.is_empty() {
        None
    } else {
        let mut builder = globset::GlobSetBuilder::new();
        for p in patterns {
            if !p.trim().is_empty() {
                builder.add(globset::Glob::new(p.trim())?);
            }
        }
        Some(builder.build()?)
    };

    let excluded = |rel: &Path, name: &str| -> bool {
        let Some(gs) = &glob_set else { return false };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        gs.is_match(rel_str.as_str()) || gs.is_match(name)
    };

    let mut out = Vec::new();

    for input in inputs {
        let name = input
            .file_name()
            .with_context(|| format!("无法取得路径的文件名：{}", input.display()))?;

        if input.is_file() {
            if excluded(Path::new(&name.to_string_lossy().as_ref()), &name.to_string_lossy()) {
                continue;
            }
            let size = std::fs::metadata(input)?.len();
            out.push(PendingFile {
                abs: input.clone(),
                rel: PathBuf::from(name),
                size,
                is_dir: false,
            });
        } else if input.is_dir() {
            out.push(PendingFile {
                abs: input.clone(),
                rel: PathBuf::from(name),
                size: 0,
                is_dir: true,
            });
            // filter_entry：命中的目录整棵剪掉，避免深挖 node_modules 之类的巨型目录
            let walker =
                WalkDir::new(input).min_depth(1).follow_links(false).into_iter().filter_entry(
                    |e| {
                        let Some(gs) = &glob_set else { return true };
                        let rel =
                            Path::new(name).join(e.path().strip_prefix(input).unwrap_or(e.path()));
                        let fname = e.file_name().to_string_lossy();
                        !(gs.is_match(rel.to_string_lossy().replace('\\', "/").as_str())
                            || gs.is_match(fname.as_ref()))
                    },
                );
            for entry in walker {
                let entry = match entry {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                let rel = Path::new(name).join(entry.path().strip_prefix(input)?);
                let is_dir = entry.file_type().is_dir();
                let size = if is_dir { 0 } else { entry.metadata()?.len() };
                out.push(PendingFile { abs: entry.path().to_path_buf(), rel, size, is_dir });
            }
        } else {
            bail!("路径不存在或不是普通文件/目录：{}", input.display());
        }
    }

    Ok(out)
}

/// 探测归档格式（按魔数优先，扩展名兜底）。
pub fn detect_format(path: &Path) -> Result<ArchiveFormat> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut magic = [0u8; 300];
    let n = file.read(&mut magic)?;
    if n >= 4 && &magic[..4] == b"PK\x03\x04" {
        return Ok(ArchiveFormat::Zip);
    }
    if n >= 6 && &magic[..6] == b"7z\xBC\xAF\x27\x1C" {
        return Ok(ArchiveFormat::SevenZ);
    }
    if n >= 7 && &magic[..7] == b"Rar!\x1A\x07" {
        return Ok(ArchiveFormat::Rar);
    }
    // tar 系：显式 ustar 魔数，或 tar 家族扩展名（压缩层由 tar_reader::sniff_flavor 细分）。
    // 注意：裸 .gz/.xz 等单文件压缩不算归档，不能只凭压缩魔数判定。
    let name_lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_tar_ext = ["tar", "tgz", "tbz2", "tbz", "txz", "tzst"]
        .iter()
        .any(|e| name_lower.ends_with(&format!(".{e}")))
        || ["tar.gz", "tar.bz2", "tar.xz", "tar.zst"].iter().any(|e| name_lower.ends_with(e));
    if (n >= 262 && &magic[257..262] == b"ustar") || is_tar_ext {
        return Ok(ArchiveFormat::Tar);
    }
    // 裸 .zst（不含 .tar.zst，上面已拦截）：单文件压缩帧
    if name_lower.ends_with(".zst") {
        return Ok(ArchiveFormat::Zstd);
    }
    match path.extension().and_then(|s| s.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("zip") => Ok(ArchiveFormat::Zip),
        Some(ext) if ext.eq_ignore_ascii_case("7z") => Ok(ArchiveFormat::SevenZ),
        Some(ext) if ext.eq_ignore_ascii_case("rar") => Ok(ArchiveFormat::Rar),
        Some(ext) if ext.eq_ignore_ascii_case("zst") => Ok(ArchiveFormat::Zstd),
        _ => bail!("无法识别归档格式：{}", path.display()),
    }
}

/// 顶层压缩入口：collect 完成后调用。
///
/// ZIP 且满足并行条件（无密码、有级别、≥4 文件、≥4MB）时走多线程路径，
/// 否则走流式写入器。两条路径的进度语义一致：按「已读源字节」累计上报。
pub fn create_archive_from_files(
    dest: &Path,
    options: &CompressOptions,
    files: &[PendingFile],
    progress: Option<ByteProgress>,
    cancel: &AtomicBool,
) -> Result<()> {
    if zip_parallel::should_parallel(options, files) {
        return zip_parallel::write_zip_parallel(dest, options, files, progress, cancel);
    }
    let mut writer = create_writer_with_progress(dest, options, progress)?;
    for f in files {
        is_cancelled(cancel)?;
        if f.is_dir {
            writer.add_dir(&f.abs, &f.rel)?;
        } else {
            writer.add_file(&f.abs, &f.rel)?;
        }
    }
    writer.finish()?;
    Ok(())
}

pub fn create_writer(path: &Path, options: &CompressOptions) -> Result<Box<dyn ArchiveWriter>> {
    create_writer_with_progress(path, options, None)
}

/// 创建写入器，并可选地按「已读源字节」上报进度。
///
/// `volume_size` 分卷仅支持 7Z：整包写入同目录临时文件，
/// finish 时切为 `<名>.7z.001...` 分卷并清理临时文件。
pub fn create_writer_with_progress(
    path: &Path,
    options: &CompressOptions,
    progress: Option<ByteProgress>,
) -> Result<Box<dyn ArchiveWriter>> {
    if options.volume_size.is_some() && options.format != ArchiveFormat::SevenZ {
        bail!("分卷压缩仅支持 7Z 格式");
    }
    // 分卷路径：整包写入同目录临时文件，finish 时切为分卷并清理临时文件
    if let Some(size) = options.volume_size {
        let temp = path.with_extension(format!(
            "7z.ezsplit-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        return Ok(Box::new(split::SplitArchiveWriter::new(
            Box::new(sevenz_writer::SevenZArchiveWriter::create(&temp, options, progress)?),
            temp,
            path.to_path_buf(),
            size,
        )));
    }
    let inner: Box<dyn ArchiveWriter> = match options.format {
        ArchiveFormat::Zip => {
            Box::new(zip_writer::ZipArchiveWriter::create(path, options, progress)?)
        }
        ArchiveFormat::SevenZ => {
            Box::new(sevenz_writer::SevenZArchiveWriter::create(path, options, progress)?)
        }
        ArchiveFormat::Zstd => {
            Box::new(zstd_writer::ZstdArchiveWriter::create(path, options, progress)?)
        }
        ArchiveFormat::Rar => bail!("RAR 为只读格式（版权限制），EasyZip 不支持创建 RAR 归档"),
        ArchiveFormat::Tar => bail!("tar 系为只读格式，EasyZip 暂不支持创建 tar 归档"),
    };
    Ok(inner)
}

pub fn open_reader(path: &Path, password: Option<&str>) -> Result<Box<dyn ArchiveReader>> {
    // 7z 分卷：从任一卷定位首卷 .7z.001，拼接为临时整包后按普通 7z 打开
    if let Some(first) = split_first_volume(path).filter(|p| p.exists()) {
        let (temp, _) = split::join_volumes(&first)?;
        let inner = sevenz_reader::SevenZArchiveReader::open(&temp, password)?;
        return Ok(Box::new(split::SplitArchiveReader::new(Box::new(inner), temp)));
    }
    match detect_format(path)? {
        ArchiveFormat::Zip => Ok(Box::new(zip_reader::ZipArchiveReader::open(path, password)?)),
        ArchiveFormat::SevenZ => {
            Ok(Box::new(sevenz_reader::SevenZArchiveReader::open(path, password)?))
        }
        ArchiveFormat::Rar => Ok(Box::new(rar_reader::RarArchiveReader::open(path, password)?)),
        ArchiveFormat::Tar => Ok(Box::new(tar_reader::TarArchiveReader::open(path, password)?)),
        ArchiveFormat::Zstd => Ok(Box::new(zstd_reader::ZstdArchiveReader::open(path)?)),
    }
}

/// 归档格式转换的进度回调集合。
pub struct ConvertProgress {
    /// 展开源归档阶段：（已完成字节，总字节）。
    /// Arc 包裹以便 Clone 转交 `extract_all` 的 `ProgressFn`。
    pub extract: Option<std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>>,
    /// 写入目标归档阶段：按「已读源字节」累计。
    pub write: Option<ByteProgress>,
    /// 取消旗标。
    pub cancel: Arc<AtomicBool>,
}

impl Default for ConvertProgress {
    fn default() -> Self {
        Self { extract: None, write: None, cancel: Arc::new(AtomicBool::new(false)) }
    }
}

/// 归档格式转换：源归档 → 临时目录展开 → 重新收集 → 目标格式写入。
///
/// 磁盘换简单：避免为每个格式实现「条目流复制」接口；临时目录在返回前清理。
/// `excludes` 作用于重新收集阶段（从源归档解出的内容里剔除）。
pub fn convert_archive(
    src: &Path,
    dest: &Path,
    options: &CompressOptions,
    password: Option<&str>,
    excludes: &[String],
    progress: Option<&ConvertProgress>,
) -> Result<u64> {
    if options.format.is_read_only() {
        bail!("目标格式 {} 为只读，不支持创建", options.format.extension());
    }
    let mut reader = open_reader(src, password)?;

    let staging = std::env::temp_dir().join(format!(
        "easyzip-convert-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&staging)?;
    let result = (|| -> Result<u64> {
        let entries = reader.entries();
        let total: u64 = entries.iter().map(|e| e.size).sum();
        let cancel = progress.map(|p| Arc::clone(&p.cancel)).unwrap_or_default();
        let extract_progress: ProgressFn = match progress.and_then(|p| p.extract.clone()) {
            Some(cb) => Box::new(move |done, t| cb(done, t)),
            None => Box::new(|_, _| {}),
        };
        reader.extract_all(&staging, Arc::clone(&cancel), extract_progress)?;

        // 以 staging 的子项为收集根，避免把临时目录名写进归档条目
        let mut roots = Vec::new();
        for e in std::fs::read_dir(&staging)? {
            roots.push(e?.path());
        }
        let files = collect_files_excluding(&roots, excludes)?;
        create_archive_from_files(
            dest,
            options,
            &files,
            progress.and_then(|p| p.write.clone()),
            &cancel,
        )?;
        Ok(total)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

pub fn is_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        bail!("操作已取消");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("easyzip-{name}-{}", std::process::id()))
    }

    #[test]
    fn detects_zip_magic() {
        let dir = tmp("magic");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fake.zip");
        std::fs::write(&p, b"PK\x03\x04rest").unwrap();
        assert_eq!(detect_format(&p).unwrap(), ArchiveFormat::Zip);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_7z_magic() {
        let dir = tmp("magic7");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fake.7z");
        std::fs::write(&p, b"7z\xBC\xAF\x27\x1Crest").unwrap();
        assert_eq!(detect_format(&p).unwrap(), ArchiveFormat::SevenZ);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collect_files_expands_directory() {
        let root = tmp("collect");
        let sub = root.join("pkg/sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(root.join("pkg/a.txt"), b"aaa").unwrap();
        std::fs::write(sub.join("b.txt"), b"bbbb").unwrap();

        let files = collect_files(&[root.join("pkg")]).unwrap();
        let file_count = files.iter().filter(|f| !f.is_dir).count();
        let dir_count = files.iter().filter(|f| f.is_dir).count();
        assert_eq!(file_count, 2);
        assert_eq!(dir_count, 2, "应包含 pkg 与 pkg/sub 两个目录条目");
        let total: u64 = files.iter().map(|f| f.size).sum();
        assert_eq!(total, 7);
        assert!(files.iter().any(|f| f.rel == Path::new("pkg/a.txt")));
        assert!(files.iter().any(|f| f.rel == Path::new("pkg/sub/b.txt")));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn collect_files_keeps_empty_directory() {
        let root = tmp("collect-empty");
        std::fs::create_dir_all(root.join("empty")).unwrap();
        let files = collect_files(&[root.join("empty")]).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].is_dir);
        assert_eq!(files[0].size, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sevenz_split_roundtrip() {
        let dir = tmp("split-rt");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("payload.bin");
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 253) as u8).collect();
        std::fs::write(&src, &data).unwrap();

        // 压缩为 7z 分卷（256 B/卷 → 应产生多卷）
        let dest = dir.join("out.7z");
        let opts = CompressOptions {
            format: ArchiveFormat::SevenZ,
            level: 0,
            password: None,
            volume_size: Some(256),
        };
        let mut w = create_writer(&dest, &opts).unwrap();
        w.add_file(&src, Path::new("payload.bin")).unwrap();
        w.finish().unwrap();

        assert!(dir.join("out.7z.001").exists(), "首卷应存在");
        assert!(dir.join("out.7z.002").exists(), "应有第二卷");
        assert!(!dest.exists(), "整包临时文件不应留在目标名上");
        // 同目录不应残留 .ezsplit 临时文件
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("ezsplit"))
            .collect();
        assert!(leftovers.is_empty(), "临时整包未清理：{leftovers:?}");

        // 缺卷应报错且指出缺失卷名
        std::fs::remove_file(dir.join("out.7z.002")).unwrap();
        let err = match open_reader(&dir.join("out.7z.001"), None) {
            Ok(_) => panic!("缺卷时不应成功打开"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains(".002"), "缺卷错误应指明缺失文件：{err}");

        // 完整链路：重建 → 分卷解压
        let mut w = create_writer(&dest, &opts).unwrap();
        w.add_file(&src, Path::new("payload.bin")).unwrap();
        w.finish().unwrap();
        let mut r = open_reader(&dir.join("out.7z.001"), None).unwrap();
        assert_eq!(r.entries().len(), 1);
        let out = dir.join("extracted");
        r.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
        assert_eq!(std::fs::read(out.join("payload.bin")).unwrap(), data);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
