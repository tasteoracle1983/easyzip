//! tar 系读取：tar / tar.gz / tar.bz2 / tar.xz / tar.zst，只读。
//!
//! tar 是顺序流格式，无法随机访问：
//! - `entries()`：开流遍历一次收集元数据；
//! - 解压（单个/部分/全部）：重新开流顺序扫描，路过的条目按需落盘，
//!   单次遍历完成，避免多次解压开销。
//! - 符号链接/硬链接一律跳过（安全考虑，不落任何链接文件）。

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use core_security::{ensure_within, safe_join};
use tar::Archive;

use crate::{ArchiveEntry, ArchiveReader, ProgressFn, civil_from_days, format_local, is_cancelled};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TarFlavor {
    Plain,
    Gz,
    Bz2,
    Xz,
    Zst,
}

pub struct TarArchiveReader {
    path: PathBuf,
    flavor: TarFlavor,
    entries: Vec<ArchiveEntry>,
}

/// 按魔数识别压缩层；识别不出时按扩展名兜底，都不像则报错。
pub fn sniff_flavor(path: &Path) -> Result<TarFlavor> {
    use std::io::Read;
    let mut file = File::open(path)?;
    let mut head = [0u8; 300];
    let n = file.read(&mut head)?;
    let b = &head[..n];
    if n >= 2 && &b[..2] == b"\x1f\x8b" {
        return Ok(TarFlavor::Gz);
    }
    if n >= 3 && &b[..3] == b"BZh" {
        return Ok(TarFlavor::Bz2);
    }
    if n >= 6 && &b[..6] == b"\xFD7zXZ\x00" {
        return Ok(TarFlavor::Xz);
    }
    if n >= 4 && &b[..4] == b"\x28\xB5\x2F\xFD" {
        return Ok(TarFlavor::Zst);
    }
    // POSIX ustar 魔数在偏移 257；老式 v7 tar 没有魔数，靠扩展名兜底
    if n >= 262 && &b[257..262] == b"ustar" {
        return Ok(TarFlavor::Plain);
    }
    match path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()) {
        Some(ext) if ext == "tar" => Ok(TarFlavor::Plain),
        Some(ext) if ext == "tgz" => Ok(TarFlavor::Gz),
        Some(ext) if ext == "tbz2" || ext == "tbz" => Ok(TarFlavor::Bz2),
        Some(ext) if ext == "txz" => Ok(TarFlavor::Xz),
        Some(ext) if ext == "tzst" => Ok(TarFlavor::Zst),
        _ => bail!("不是 tar 系归档：{}", path.display()),
    }
}

fn open_decoder(path: &Path, flavor: TarFlavor) -> Result<Box<dyn Read + Send>> {
    let raw = File::open(path).with_context(|| format!("无法打开归档：{}", path.display()))?;
    let raw = BufReader::with_capacity(128 * 1024, raw);
    Ok(match flavor {
        TarFlavor::Plain => Box::new(raw),
        TarFlavor::Gz => Box::new(flate2::read::GzDecoder::new(raw)),
        TarFlavor::Bz2 => Box::new(bzip2::read::BzDecoder::new(raw)),
        TarFlavor::Xz => Box::new(xz2::read::XzDecoder::new(raw)),
        TarFlavor::Zst => Box::new(zstd::stream::read::Decoder::new(raw)?),
    })
}

fn fmt_mtime(secs: Option<u64>) -> Option<String> {
    let secs = i64::try_from(secs?).ok()?;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi) = (rem / 3600, (rem % 3600) / 60);
    Some(format_local(y, mo, d, h, mi))
}

impl TarArchiveReader {
    pub fn open(path: &Path, _password: Option<&str>) -> Result<Self> {
        let flavor = sniff_flavor(path)?;
        let mut entries = Vec::new();
        let mut archive = Archive::new(open_decoder(path, flavor)?);
        for entry in archive.entries()? {
            let entry = entry.with_context(|| format!("tar 结构解析失败：{}", path.display()))?;
            let p = entry.path()?.into_owned();
            let name = p.to_string_lossy().replace('\\', "/");
            if name.is_empty() {
                continue;
            }
            let is_dir = entry.header().entry_type().is_dir();
            let size = entry.header().size()?;
            entries.push(ArchiveEntry {
                relative_path: PathBuf::from(name),
                is_dir,
                size,
                // tar 无逐条目压缩率概念，压缩大小与原始大小一致
                compressed_size: size,
                mtime: fmt_mtime(entry.header().mtime().ok()),
            });
        }
        Ok(Self { path: path.to_path_buf(), flavor, entries })
    }

    /// 开流顺序扫描：对每个路过的条目调用 `on_entry`；
    /// `on_entry` 返回 Ok(false) 表示该条目不需要落盘。
    fn scan<F>(&self, mut on_entry: F) -> Result<()>
    where
        F: FnMut(&mut tar::Entry<Box<dyn Read + Send>>) -> Result<bool>,
    {
        let mut archive = Archive::new(open_decoder(&self.path, self.flavor)?);
        for entry in archive.entries()? {
            let mut entry = entry?;
            on_entry(&mut entry)?;
        }
        Ok(())
    }

    /// 安全落盘单个条目（路径校验 + 目录/文件创建）。
    fn write_entry(entry: &mut tar::Entry<Box<dyn Read + Send>>, dest_root: &Path) -> Result<u64> {
        let name = entry.path()?.to_string_lossy().replace('\\', "/");
        let ty = entry.header().entry_type();
        if ty.is_symlink() || ty == tar::EntryType::Link {
            // 安全考虑：不还原任何链接
            return Ok(0);
        }
        let out = safe_join(dest_root, &name)?;
        ensure_within(dest_root, &out)?;
        if ty.is_dir() {
            std::fs::create_dir_all(&out)?;
            return Ok(0);
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, File::create(&out)?);
        let copied = std::io::copy(entry, &mut writer)?;
        writer.flush()?;
        Ok(copied)
    }
}

impl ArchiveReader for TarArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry> {
        self.entries.clone()
    }

    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64> {
        let target = rel.to_string_lossy().replace('\\', "/");
        let mut copied = 0u64;
        let mut found = false;
        self.scan(|entry| {
            let name = entry.path()?.to_string_lossy().replace('\\', "/");
            if name == target {
                found = true;
                copied = Self::write_entry(entry, dest_root)?;
            }
            Ok(true)
        })?;
        if !found {
            bail!("归档中不存在条目：{}", rel.display());
        }
        Ok(copied)
    }

    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: ProgressFn,
    ) -> Result<()> {
        std::fs::create_dir_all(dest_root)?;
        let total: u64 = self.entries.iter().map(|e| e.size).sum();
        let mut done: u64 = 0;
        self.scan(|entry| {
            is_cancelled(&cancel)?;
            done += Self::write_entry(entry, dest_root)?;
            on_progress(done, total);
            Ok(true)
        })?;
        Ok(())
    }

    /// 覆盖默认实现：tar 顺序流，选中解压也走单次遍历。
    fn extract_selected(&mut self, rels: &[PathBuf], dest_root: &Path) -> Result<u64> {
        let targets: std::collections::HashSet<String> =
            rels.iter().map(|r| r.to_string_lossy().replace('\\', "/")).collect();
        let mut copied = 0u64;
        let mut hit = std::collections::HashSet::new();
        self.scan(|entry| {
            let name = entry.path()?.to_string_lossy().replace('\\', "/");
            if targets.contains(&name) {
                copied += Self::write_entry(entry, dest_root)?;
                hit.insert(name);
            }
            Ok(true)
        })?;
        let missing: Vec<&String> = targets.difference(&hit).collect();
        if !missing.is_empty() {
            bail!("归档中不存在条目：{}", missing[0]);
        }
        Ok(copied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArchiveFormat, detect_format};
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("easyzip-tar-{name}-{}", std::process::id()))
    }

    #[test]
    fn tar_roundtrip_list_and_extract() {
        let root = tmp("rt");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(root.join("src/sub")).unwrap();
        std::fs::write(root.join("src/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("src/sub/b.txt"), b"beta!").unwrap();

        let p = root.join("sample.tar");
        {
            let f = File::create(&p).unwrap();
            let mut tar = tar::Builder::new(f);
            tar.append_dir_all("src", root.join("src")).unwrap();
            tar.finish().unwrap();
        }
        assert_eq!(detect_format(&p).unwrap(), ArchiveFormat::Tar);

        let mut r = TarArchiveReader::open(&p, None).unwrap();
        let entries = r.entries();
        assert_eq!(entries.len(), 4, "目录 src、src/sub、文件 a.txt、b.txt");
        assert!(entries.iter().any(|e| e.relative_path == Path::new("src/a.txt")));

        let dest = root.join("out");
        let n = r.extract_one(Path::new("src/sub/b.txt"), &dest).unwrap();
        assert_eq!(n, 5);
        assert_eq!(std::fs::read(dest.join("src/sub/b.txt")).unwrap(), b"beta!");

        let dest2 = root.join("out2");
        r.extract_all(&dest2, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
        assert_eq!(std::fs::read(dest2.join("src/a.txt")).unwrap(), b"alpha");

        // 路径穿越防护：手工构造 name 为 ../evil.txt 的 tar（Builder 会拒绝 .. 路径）
        let evil = root.join("evil.tar");
        {
            use std::io::Write as _;
            let mut header = [0u8; 512];
            header[..11].copy_from_slice(b"../evil.txt");
            header[100..108].copy_from_slice(b"0000644\0"); // mode
            header[108..116].copy_from_slice(b"0000000\0"); // uid
            header[116..124].copy_from_slice(b"0000000\0"); // gid
            header[124..136].copy_from_slice(b"00000000003\0"); // size = 3
            header[136..148].copy_from_slice(b"00000000000\0"); // mtime
            header[148..156].copy_from_slice(b"        "); // chksum 占位空格
            header[156] = b'0'; // typeflag: regular
            header[257..263].copy_from_slice(b"ustar\0");
            header[263..265].copy_from_slice(b"00");
            let sum: u32 = header.iter().map(|&b| b as u32).sum();
            let chk = format!("{sum:06o}\0 ");
            header[148..156].copy_from_slice(chk.as_bytes());
            let mut f = File::create(&evil).unwrap();
            f.write_all(&header).unwrap();
            f.write_all(b"bad\0\0\0\0\0\0\0\0\0").unwrap(); // 3 字节数据补齐到 512
            f.write_all(&[0u8; 1024]).unwrap(); // 结束块 ×2
        }
        let mut er = TarArchiveReader::open(&evil, None).unwrap();
        let dest3 = root.join("out3");
        std::fs::create_dir_all(&dest3).unwrap();
        assert!(
            er.extract_all(&dest3, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).is_err()
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tar_gz_open_and_extract() {
        let root = tmp("gz2");
        std::fs::create_dir_all(&root).unwrap();
        let tar_path = root.join("s.tar");
        {
            let f = File::create(&tar_path).unwrap();
            let mut tar = tar::Builder::new(f);
            let mut h = tar::Header::new_gnu();
            h.set_size(5);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            tar.append_data(&mut h, "hello.txt", &b"hello"[..]).unwrap();
            tar.finish().unwrap();
        }
        let gz_path = root.join("s.tar.gz");
        {
            let f = File::create(&gz_path).unwrap();
            let mut enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            std::io::copy(&mut File::open(&tar_path).unwrap(), &mut enc).unwrap();
            enc.finish().unwrap();
        }
        assert_eq!(detect_format(&gz_path).unwrap(), ArchiveFormat::Tar);
        assert_eq!(sniff_flavor(&gz_path).unwrap(), TarFlavor::Gz);

        let mut r = TarArchiveReader::open(&gz_path, None).unwrap();
        assert_eq!(r.entries().len(), 1);
        let dest = root.join("out");
        r.extract_all(&dest, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
        assert_eq!(std::fs::read(root.join("out/hello.txt")).unwrap(), b"hello");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bare_gz_is_not_archive() {
        let root = tmp("bare");
        std::fs::create_dir_all(&root).unwrap();
        let gz = root.join("note.txt.gz");
        {
            let f = File::create(&gz).unwrap();
            let mut enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            enc.write_all(b"single file").unwrap();
            enc.finish().unwrap();
        }
        assert!(detect_format(&gz).is_err(), "裸 .gz 不应被识别为归档");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
