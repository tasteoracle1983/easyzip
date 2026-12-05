//! 7z 分卷压缩/解压（与 7-Zip 的 `.7z.001/.002/...` 切块格式完全兼容）。
//!
//! 写侧：整包先写入临时文件（复用现有压缩器/进度/取消机制），
//! finish 时按固定字节数切块为 `name.7z.001...`，再删临时文件。
//!
//! 读侧：从任一卷 `name.7z.NNN` 定位首卷 `.7z.001`，校验卷号连续后
//! 拼接为单个临时 7z，按普通 7z 打开；读取器 Drop 时删除临时文件。
//!
//! 说明：这是「切文件」而非真正的多卷流式写入，代价是压缩期间需要
//! 约 2 倍归档大小的临时空间（7-Zip 同样如此）。

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{ArchiveEntry, ArchiveReader, ArchiveWriter};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// 分卷名后缀宽度（7-Zip 惯例：3 位数字）。
const SEQ_WIDTH: usize = 3;

/// 第 N 卷路径：`<基名>.001`、`<基名>.002`……（基名含 `.7z` 扩展名，与 7-Zip 一致）。
pub fn volume_path(base: &Path, seq: usize) -> PathBuf {
    let mut s = base.as_os_str().to_owned();
    s.push(format!(".{:0width$}", seq, width = SEQ_WIDTH));
    PathBuf::from(s)
}

/// 从 `*.7z.NNN`（任意卷）解析出首卷路径；不是分卷命名时返回 None。
pub fn split_first_volume(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let dot = name.rfind('.')?;
    let seq = &name[dot + 1..];
    if seq.len() != SEQ_WIDTH || !seq.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let base = &name[..dot];
    if !base.to_ascii_lowercase().ends_with(".7z") {
        return None;
    }
    Some(path.with_file_name(format!("{base}.001")))
}

/// 把已完成的单个归档切成分卷，返回卷路径列表（含尾卷）。
///
/// `src` 是整包数据来源（临时文件）；`base` 是卷基名（目标归档名
/// `foo.7z`），产出 `foo.7z.001`、`foo.7z.002`……
/// 不足一卷的余量也产出一卷（与 7-Zip 行为一致：至少一个卷）。
pub fn split_file(src: &Path, base: &Path, volume_size: u64) -> Result<Vec<PathBuf>> {
    if volume_size == 0 {
        bail!("分卷大小必须大于 0");
    }
    let total = std::fs::metadata(src)?.len();
    let count = total.div_ceil(volume_size).max(1) as usize;

    let mut srcf =
        File::open(src).with_context(|| format!("无法打开临时归档：{}", src.display()))?;
    let mut volumes = Vec::with_capacity(count);
    for seq in 1..=count {
        let path = volume_path(base, seq);
        let mut out = BufWriter::new(
            File::create(&path).with_context(|| format!("无法创建分卷：{}", path.display()))?,
        );
        let mut remaining =
            volume_size.min(total.saturating_sub((seq - 1) as u64 * volume_size)) as usize;
        let mut buf = [0u8; 256 * 1024];
        while remaining > 0 {
            let want = remaining.min(buf.len());
            let n = srcf.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            remaining -= n;
        }
        out.flush()?;
        volumes.push(path);
    }
    Ok(volumes)
}

/// 读取 7z 起始头，计算分卷归档应有的总字节数
/// （= 32 字节签名头 + NextHeaderOffset + NextHeaderSize）。
fn expected_total_size(first_volume: &Path) -> Result<u64> {
    use std::io::Read;
    let mut h = [0u8; 32];
    let mut f = File::open(first_volume)?;
    let n = f.read(&mut h)?;
    if n < 32 || &h[..6] != b"7z\xBC\xAF\x27\x1C" {
        bail!("{} 不是有效的 7z 分卷（魔数不符）", first_volume.display());
    }
    let offset = u64::from_le_bytes(h[12..20].try_into().unwrap());
    let size = u64::from_le_bytes(h[20..28].try_into().unwrap());
    Ok(32 + offset + size)
}

/// 拼接分卷为单个临时文件，返回 (临时路径, 总字节)。
///
/// 从首卷开始检查卷号必须连续存在（001..NNN），缺卷即报错，
/// 错误信息明确指出缺失的卷文件名。
/// 完整性用 7z 起始头声明的总大小校验：即使卷号连续，
/// 拼接结果不足应有大小（如卷不齐但序号恰好连续的极端情况）也会报错。
pub fn join_volumes(first: &Path) -> Result<(PathBuf, u64)> {
    if !first.exists() {
        bail!("缺少分卷首卷：{}", first.display());
    }
    let expected = expected_total_size(first)
        .with_context(|| format!("读取分卷头信息失败：{}", first.display()))?;

    // 枚举所有连续存在的卷
    let dir = first.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = first.file_name().unwrap_or_default().to_string_lossy();
    let stem = stem.trim_end_matches(".001");
    let base = dir.join(stem);

    let mut seq = 1usize;
    let mut missing: Option<PathBuf> = None;
    let mut available: u64 = 0;
    let mut sizes: Vec<u64> = Vec::new();
    while missing.is_none() {
        let vp = volume_path(&base, seq);
        if vp.exists() {
            let s = std::fs::metadata(&vp)?.len();
            sizes.push(s);
            available += s;
            seq += 1;
        } else {
            missing = Some(vp);
        }
    }
    // 卷序号连续但数据不完整 = 中间缺卷（7z 总大小对不上）
    if available < expected {
        let miss = missing.unwrap_or_else(|| volume_path(&base, seq));
        bail!(
            "分卷不完整：缺少 {}（应有 {expected} 字节，现有 {available} 字节，缺失卷可能已删除或未拷贝）",
            miss.display()
        );
    }

    let temp = std::env::temp_dir().join(format!(
        "easyzip-join-{}-{}.7z",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64 + d.as_secs())
            .unwrap_or(0)
    ));
    let mut out = BufWriter::new(
        File::create(&temp).with_context(|| format!("无法创建拼接临时文件：{}", temp.display()))?,
    );
    let mut total: u64 = 0;
    for s in 1..seq {
        let vp = volume_path(&base, s);
        let mut f = File::open(&vp)
            .with_context(|| format!("无法读取分卷（可能被移动或删除）：{}", vp.display()))?;
        let n = std::io::copy(&mut f, &mut out)?;
        total += n;
    }
    out.flush()?;
    Ok((temp, total))
}

/// 写侧包装器：finish 时把临时整包切成分卷并清理临时文件。
pub(crate) struct SplitArchiveWriter {
    inner: Box<dyn ArchiveWriter>,
    temp: PathBuf,
    dest: PathBuf,
    volume_size: u64,
}

impl SplitArchiveWriter {
    pub(crate) fn new(
        inner: Box<dyn ArchiveWriter>,
        temp: PathBuf,
        dest: PathBuf,
        volume_size: u64,
    ) -> Self {
        Self { inner, temp, dest, volume_size }
    }
}

impl ArchiveWriter for SplitArchiveWriter {
    fn add_file(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        self.inner.add_file(abs, rel)
    }
    fn add_dir(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        self.inner.add_dir(abs, rel)
    }
    fn finish(&mut self) -> Result<()> {
        self.inner.finish()?;
        let result = split_file(&self.temp, &self.dest, self.volume_size)
            .context("切分分卷失败（请检查磁盘剩余空间是否足够容纳临时整包 + 分卷）");
        let _ = std::fs::remove_file(&self.temp);
        result?;
        Ok(())
    }
}

/// 读侧包装器：持有拼接临时文件，Drop 时删除。
pub struct SplitArchiveReader {
    inner: Box<dyn ArchiveReader>,
    temp: PathBuf,
}

impl SplitArchiveReader {
    pub(crate) fn new(inner: Box<dyn ArchiveReader>, temp: PathBuf) -> Self {
        Self { inner, temp }
    }
}

impl Drop for SplitArchiveReader {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp);
    }
}

impl ArchiveReader for SplitArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry> {
        self.inner.entries()
    }
    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64> {
        self.inner.extract_one(rel, dest_root)
    }
    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: crate::ProgressFn,
    ) -> Result<()> {
        self.inner.extract_all(dest_root, cancel, on_progress)
    }
    fn extract_selected(&mut self, rels: &[PathBuf], dest_root: &Path) -> Result<u64> {
        self.inner.extract_selected(rels, dest_root)
    }
}

/// 解析人类可读的分卷大小：`100m`、`1g`、`500k`、纯字节数。
pub fn parse_volume_size(s: &str) -> Result<u64> {
    let t = s.trim().to_ascii_lowercase();
    let (num, mult) = match t.bytes().last() {
        Some(b'k') => (&t[..t.len() - 1], 1024u64),
        Some(b'm') => (&t[..t.len() - 1], 1024 * 1024),
        Some(b'g') => (&t[..t.len() - 1], 1024 * 1024 * 1024),
        _ => (t.as_str(), 1),
    };
    let n: u64 = num
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("无法解析分卷大小「{s}」（示例：100m、1g、500k 或字节数）"))?;
    if n == 0 {
        bail!("分卷大小必须大于 0");
    }
    Ok(n * mult)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("easyzip-split-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parse_volume_size_variants() {
        assert_eq!(parse_volume_size("100m").unwrap(), 100 * 1024 * 1024);
        assert_eq!(parse_volume_size("1G").unwrap(), 1024u64 * 1024 * 1024);
        assert_eq!(parse_volume_size("500k").unwrap(), 500 * 1024);
        assert_eq!(parse_volume_size("4096").unwrap(), 4096);
        assert_eq!(parse_volume_size(" 10M ").unwrap(), 10 * 1024 * 1024);
        assert!(parse_volume_size("abc").is_err());
        assert!(parse_volume_size("0m").is_err());
    }

    #[test]
    fn split_first_volume_parsing() {
        assert_eq!(
            split_first_volume(Path::new("D:/data/pkg.7z.003")).unwrap(),
            PathBuf::from("D:/data/pkg.7z.001")
        );
        assert_eq!(
            split_first_volume(Path::new("pkg.7z.001")).unwrap(),
            PathBuf::from("pkg.7z.001")
        );
        assert!(split_first_volume(Path::new("pkg.zip.001")).is_none());
        assert!(split_first_volume(Path::new("pkg.7z")).is_none());
        assert!(split_first_volume(Path::new("pkg.7z.abc")).is_none());
    }

    #[test]
    fn split_join_roundtrip() {
        let root = tmp("roundtrip");
        let src = root.join("data.7z");
        // 1 MiB 数据，按 256 KiB 切 → 4 卷。
        // 前 32 字节构造合法的 7z 起始头，让 join_volumes 的
        // 总大小校验（32 + NextHeaderOffset + NextHeaderSize）成立。
        let total_len = 1024 * 1024u64;
        let mut data: Vec<u8> = (0..total_len).map(|i| (i as u32 * 31 % 251) as u8).collect();
        data[0..6].copy_from_slice(b"7z\xBC\xAF\x27\x1C");
        data[12..20].copy_from_slice(&(total_len - 32).to_le_bytes()); // NextHeaderOffset
        data[20..28].copy_from_slice(&0u64.to_le_bytes()); // NextHeaderSize
        std::fs::write(&src, &data).unwrap();

        let base = src.clone();
        let vols = {
            // 直接调用内部逻辑：模仿 split_file（base = src 本名）
            let total = data.len() as u64;
            let vol = 256 * 1024;
            let count = total.div_ceil(vol) as usize;
            assert_eq!(count, 4);
            let mut paths = Vec::new();
            let mut f = File::open(&src).unwrap();
            for s in 1..=count {
                let p = volume_path(&base, s);
                let mut out = BufWriter::new(File::create(&p).unwrap());
                std::io::copy(&mut (&mut f).take(vol), &mut out).unwrap();
                out.flush().unwrap();
                paths.push(p);
            }
            paths
        };
        assert_eq!(vols.len(), 4);

        let (joined, size) = join_volumes(&vols[0]).unwrap();
        assert_eq!(size, data.len() as u64);
        assert_eq!(std::fs::read(&joined).unwrap(), data);
        std::fs::remove_file(&joined).unwrap();

        // 缺卷报错：删掉 002 后要求明确指出缺哪卷
        std::fs::remove_file(&vols[1]).unwrap();
        let err = join_volumes(&vols[0]).unwrap_err().to_string();
        assert!(err.contains(".002"), "错误信息应指明缺失卷名：{err}");
        // 首卷缺失
        let miss1 = volume_path(&base, 9);
        let err2 = join_volumes(&miss1).unwrap_err().to_string();
        assert!(err2.contains("首卷"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
