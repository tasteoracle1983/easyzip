//! ZSTD 读取：裸 .zst（单文件帧）与 tar-in-zst（.tar.zst）自动识别。
//!
//! - 打开时流式解出前 262 字节探测 ustar 魔数；
//!   命中 → 整体解到临时文件交给 TarArchiveReader（临时文件随 Drop 删除）；
//!   未命中 → 单条目裸帧模式，条目名 = 去掉 .zst 的文件名，大小在打开时
//!   流式扫描一次得出（解压是 CPU 密集操作，后续提取复用同一开销，可接受）。

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use core_security::{ensure_within, safe_join};

use crate::{ArchiveEntry, ArchiveReader, ProgressFn, format_local};

pub struct ZstdArchiveReader {
    src: PathBuf,
    inner: Inner,
    /// tar 模式的临时解压文件（Drop 时删除）。
    temp: Option<PathBuf>,
}

enum Inner {
    Tar(Box<crate::tar_reader::TarArchiveReader>),
    Raw { entry_name: String, size: u64, mtime: Option<String> },
}

impl Drop for ZstdArchiveReader {
    fn drop(&mut self) {
        if let Some(t) = &self.temp {
            let _ = std::fs::remove_file(t);
            if let Some(p) = t.parent() {
                let _ = std::fs::remove_dir(p); // 我们创建的一次性目录
            }
        }
    }
}

/// 剥掉 .zst 后缀得到原始文件名（无后缀可剥时补一个占位名）。
fn raw_entry_name(path: &Path) -> String {
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zst") {
        name[..name.len() - 4].to_string()
    } else {
        format!("{name}.data")
    }
}

fn fmt_src_mtime(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let secs = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    use chrono_like::days_from_civil;
    // 复用 core-archive 的 civil 算法：本地不引第三方时间库，粗略按日历日换算
    let days = (secs / 86_400) as i64;
    let rem = (secs % 86_400) as i64;
    let (y, mo, d) = days_from_civil(days);
    Some(format_local(y, mo, d, (rem / 3600) as i64, ((rem % 3600) / 60) as i64))
}

/// 极简 civil 逆运算（供 mtime 格式化；与 lib.rs 的 civil_from_days 互逆）。
mod chrono_like {
    pub fn days_from_civil(z: i64) -> (i64, i64, i64) {
        //Howard Hinnant 的 civil_from_days 逆运算
        let z = z + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 146_096) / 365;
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (if m <= 2 { y + 1 } else { y }, m, d)
    }
}

impl ZstdArchiveReader {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("无法打开归档：{}", path.display()))?;
        let mut decoder = zstd::stream::read::Decoder::new(file)?;

        // 探测 ustar 魔数（偏移 257..262）
        let mut peek = Vec::new();
        let mut buf = [0u8; 512];
        while peek.len() < 262 {
            let n = decoder.read(&mut buf)?;
            if n == 0 {
                break;
            }
            peek.extend_from_slice(&buf[..n]);
        }
        let is_tar = peek.len() >= 262 && &peek[257..262] == b"ustar";

        if is_tar {
            // 整体解到一次性临时目录再交给 tar 读取器
            let temp_dir = std::env::temp_dir().join(format!(
                "easyzip-zstd-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&temp_dir)?;
            let temp = temp_dir.join("inner.tar");
            let out = File::create(&temp)?;
            let mut writer = std::io::BufWriter::with_capacity(128 * 1024, out);
            writer.write_all(&peek)?;
            std::io::copy(&mut decoder, &mut writer)?;
            writer.flush()?;
            let tar = crate::tar_reader::TarArchiveReader::open(&temp, None)?;
            Ok(Self { src: path.to_path_buf(), inner: Inner::Tar(Box::new(tar)), temp: Some(temp) })
        } else {
            // 裸帧：流式扫描得出解压后大小
            let mut size = peek.len() as u64;
            let mut buf2 = [0u8; 64 * 1024];
            loop {
                let n = decoder.read(&mut buf2)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
            }
            Ok(Self {
                src: path.to_path_buf(),
                inner: Inner::Raw {
                    entry_name: raw_entry_name(path),
                    size,
                    mtime: fmt_src_mtime(path),
                },
                temp: None,
            })
        }
    }

    /// 裸帧解压到目标文件（路径校验同 tar 读侧）。
    fn extract_raw(&self, entry_name: &str, dest_root: &Path) -> Result<u64> {
        let out_path = safe_join(dest_root, entry_name)?;
        ensure_within(dest_root, &out_path)?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let src = File::open(&self.src)
            .with_context(|| format!("无法打开归档：{}", self.src.display()))?;
        let mut decoder = zstd::stream::read::Decoder::new(src)?;
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, File::create(&out_path)?);
        let copied = std::io::copy(&mut decoder, &mut writer)?;
        writer.flush()?;
        Ok(copied)
    }
}

impl ArchiveReader for ZstdArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry> {
        match &self.inner {
            Inner::Tar(t) => t.entries(),
            Inner::Raw { entry_name, size, mtime } => {
                vec![ArchiveEntry {
                    relative_path: PathBuf::from(entry_name),
                    is_dir: false,
                    size: *size,
                    compressed_size: std::fs::metadata(&self.src).map(|m| m.len()).unwrap_or(*size),
                    mtime: mtime.clone(),
                }]
            }
        }
    }

    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64> {
        match &mut self.inner {
            Inner::Tar(t) => t.extract_one(rel, dest_root),
            Inner::Raw { entry_name, .. } => {
                if rel.to_string_lossy().replace('\\', "/") != *entry_name {
                    bail!("归档中不存在条目：{}", rel.display());
                }
                let name = entry_name.clone();
                self.extract_raw(&name, dest_root)
            }
        }
    }

    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: ProgressFn,
    ) -> Result<()> {
        match &mut self.inner {
            Inner::Tar(t) => t.extract_all(dest_root, cancel, on_progress),
            Inner::Raw { entry_name, size, .. } => {
                crate::is_cancelled(&cancel)?;
                let (name, size) = (entry_name.clone(), *size);
                let copied = self.extract_raw(&name, dest_root)?;
                on_progress(copied, size);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArchiveFormat, detect_format};
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("easyzip-zstdr-{name}-{}", std::process::id()))
    }

    #[test]
    fn bare_zst_detection_and_roundtrip() {
        let root = tmp("bare");
        std::fs::create_dir_all(&root).unwrap();
        let dest = root.join("doc.txt.zst");
        {
            let f = File::create(&dest).unwrap();
            let mut enc = zstd::stream::write::Encoder::new(f, 3).unwrap();
            enc.write_all(b"payload-123").unwrap();
            enc.finish().unwrap();
        }
        assert_eq!(detect_format(&dest).unwrap(), ArchiveFormat::Zstd);
        let mut r = ZstdArchiveReader::open(&dest).unwrap();
        let entries = r.entries();
        assert_eq!(entries[0].relative_path, Path::new("doc.txt"));
        assert_eq!(entries[0].size, 11);
        let out = root.join("out");
        r.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
        assert_eq!(std::fs::read(out.join("doc.txt")).unwrap(), b"payload-123");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tar_in_zst_detected_and_extracted() {
        let root = tmp("tartz");
        std::fs::create_dir_all(&root).unwrap();
        // 手工造 tar-in-zst
        let tar_path = root.join("inner.tar");
        {
            let f = File::create(&tar_path).unwrap();
            let mut builder = tar::Builder::new(f);
            let mut h = tar::Header::new_gnu();
            h.set_size(6);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            builder.append_data(&mut h, "data/x.txt", &b"tarred"[..]).unwrap();
            builder.finish().unwrap();
        }
        let dest = root.join("inner.tar.zst");
        {
            let f = File::create(&dest).unwrap();
            let mut enc = zstd::stream::write::Encoder::new(f, 3).unwrap();
            std::io::copy(&mut File::open(&tar_path).unwrap(), &mut enc).unwrap();
            enc.finish().unwrap();
        }
        assert_eq!(detect_format(&dest).unwrap(), ArchiveFormat::Tar);
        // 直接走 open_reader 的统一入口也应是 tar 语义
        let mut r = crate::open_reader(&dest, None).unwrap();
        assert_eq!(r.entries().len(), 1);
        let out = root.join("out");
        r.extract_all(&out, Arc::new(AtomicBool::new(false)), Box::new(|_, _| {})).unwrap();
        assert_eq!(std::fs::read(out.join("data/x.txt")).unwrap(), b"tarred");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
