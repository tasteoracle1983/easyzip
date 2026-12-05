//! ZSTD 写入：单文件 = 裸 .zst 帧（与 7-Zip/标准工具互通）；
//! 目录或多文件 = tar 流 + zst 帧（.tar.zst）。
//!
//! 写入器惰性判定布局：收到第一个文件时先不落格式，只有出现
//! 第二个条目或目录条目才切换 tar 模式；finish 时若仍是未定态
//! 且只有一个文件，按裸帧输出。第一个文件用磁盘句柄缓冲，不占内存。

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{ArchiveWriter, ByteProgress, CompressOptions};

/// zstd 0.13 的 `Encoder::new` 固定产出 `Encoder<'static>`（无借用词典），可直接存储。
type ZEncoder = zstd::stream::write::Encoder<'static, File>;

enum Layout {
    /// 尚未决定；持有第一个待写文件（绝对路径、归档内名字）。
    Undecided,
    /// 裸帧：单个文件直接压缩。
    Raw {
        file: PathBuf,
        name: PathBuf,
    },
    /// tar + zst。
    Tar {
        builder: tar::Builder<ZEncoder>,
    },
    Done,
}

pub struct ZstdArchiveWriter {
    progress: Option<ByteProgress>,
    layout: Layout,
    encoder: Option<ZEncoder>,
}

impl ZstdArchiveWriter {
    pub fn create(
        path: &Path,
        options: &CompressOptions,
        progress: Option<ByteProgress>,
    ) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        // CLI/GUI 的 level 是 0-9（ZIP 语义），映射到 zstd 的 1-19（3 为默认）
        let level: i32 =
            if options.level <= 0 { 3 } else { (options.level * 2).clamp(1, 19) as i32 };
        let file = File::create(path).with_context(|| format!("无法创建：{}", path.display()))?;
        let mut encoder = zstd::stream::Encoder::new(file, level)?;
        // 多线程压缩（zstdmt）：失败不影响正确性，静默回退单线程。
        let threads =
            std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4).min(8);
        let _ = encoder.multithread(threads);
        let encoder: ZEncoder = encoder;
        Ok(Self { progress, layout: Layout::Undecided, encoder: Some(encoder) })
    }

    /// 报告「已读源字节」进度。
    fn report(&self, n: u64) {
        if let Some(cb) = &self.progress {
            cb(n);
        }
    }

    /// 进入 tar 模式：把已暂存的第一个文件写为 tar 首条目。
    fn switch_to_tar(&mut self) -> Result<()> {
        let first = match std::mem::replace(&mut self.layout, Layout::Done) {
            Layout::Undecided => None,
            Layout::Raw { file, name } => Some((file, name)),
            _ => panic!("switch_to_tar called in non-undecided state"),
        };
        let encoder = self.encoder.take().ok_or_else(|| anyhow::anyhow!("zstd 编码器已结束"))?;
        let mut builder = tar::Builder::new(encoder);
        if let Some((abs, rel)) = first {
            append_file_to_tar(&mut builder, &abs, &rel)?;
            self.report(std::fs::metadata(&abs)?.len());
        }
        self.layout = Layout::Tar { builder };
        Ok(())
    }
}

/// 把磁盘文件作为 tar 条目写入（流式读盘，不占内存）。
fn append_file_to_tar(builder: &mut tar::Builder<ZEncoder>, abs: &Path, rel: &Path) -> Result<()> {
    let mut f = File::open(abs).with_context(|| format!("无法读取源文件：{}", abs.display()))?;
    let meta = f.metadata()?;
    let mut header = tar::Header::new_gnu();
    header.set_size(meta.len());
    header.set_mode(0o644);
    header.set_mtime(
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    header.set_cksum();
    builder.append_data(&mut header, rel, &mut f)?;
    Ok(())
}

impl ArchiveWriter for ZstdArchiveWriter {
    fn add_file(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        match &mut self.layout {
            Layout::Undecided => {
                // 第一个文件：先暂存路径，等 finish 或后续条目再定格式
                self.layout = Layout::Raw { file: abs.to_path_buf(), name: rel.to_path_buf() };
                Ok(())
            }
            Layout::Raw { .. } => {
                // 第二个文件 → tar 模式，先补写第一个条目
                self.switch_to_tar()?;
                self.add_file(abs, rel)
            }
            Layout::Tar { builder } => {
                append_file_to_tar(builder, abs, rel)?;
                let n = std::fs::metadata(abs)?.len();
                self.report(n);
                Ok(())
            }
            Layout::Done => bail!("zstd 写入器已结束"),
        }
    }

    fn add_dir(&mut self, _abs: &Path, rel: &Path) -> Result<()> {
        match &mut self.layout {
            Layout::Undecided => {
                self.switch_to_tar()?;
                self.add_dir(_abs, rel)
            }
            Layout::Raw { .. } => {
                self.switch_to_tar()?;
                self.add_dir(_abs, rel)
            }
            Layout::Tar { builder } => {
                let mut header = tar::Header::new_gnu();
                header.set_size(0);
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_cksum();
                builder.append_data(&mut header, rel, std::io::empty())?;
                Ok(())
            }
            Layout::Done => bail!("zstd 写入器已结束"),
        }
    }

    fn finish(&mut self) -> Result<()> {
        match std::mem::replace(&mut self.layout, Layout::Done) {
            Layout::Undecided => {
                // 没有任何条目：输出一个空帧
            }
            Layout::Raw { file, .. } => {
                // 单文件裸帧：流式压缩（用完放回，finish 统一收尾）
                let mut encoder =
                    self.encoder.take().ok_or_else(|| anyhow::anyhow!("zstd 编码器已结束"))?;
                let mut f = File::open(&file)
                    .with_context(|| format!("无法读取源文件：{}", file.display()))?;
                let copied = std::io::copy(&mut f, &mut encoder)?;
                self.report(copied);
                self.encoder = Some(encoder);
            }
            Layout::Tar { builder } => {
                let encoder = builder.into_inner()?;
                self.encoder = Some(encoder);
            }
            Layout::Done => bail!("zstd 写入器已结束"),
        }
        let encoder = self.encoder.take().ok_or_else(|| anyhow::anyhow!("zstd 编码器已结束"))?;
        encoder.finish()?.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArchiveFormat, create_writer, open_reader};
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("easyzip-zstdw-{name}-{}", std::process::id()))
    }

    #[test]
    fn single_file_raw_roundtrip() {
        let root = tmp("raw");
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("note.txt");
        std::fs::write(&src, b"hello zstd").unwrap();

        let dest = root.join("note.txt.zst");
        let mut w = create_writer(
            &dest,
            &CompressOptions { format: ArchiveFormat::Zstd, ..Default::default() },
        )
        .unwrap();
        w.add_file(&src, Path::new("note.txt")).unwrap();
        w.finish().unwrap();

        // 产物应能被标准 zstd 解出（帧魔数 28 B5 2F FD）
        let raw = std::fs::read(&dest).unwrap();
        assert_eq!(&raw[..4], b"\x28\xB5\x2F\xFD");

        let mut r = open_reader(&dest, None).unwrap();
        let entries = r.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].relative_path, Path::new("note.txt"));
        assert_eq!(entries[0].size, 10);
        let out = root.join("out");
        r.extract_all(
            &out,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            Box::new(|_, _| {}),
        )
        .unwrap();
        assert_eq!(std::fs::read(out.join("note.txt")).unwrap(), b"hello zstd");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn directory_becomes_tar_zst() {
        let root = tmp("tar");
        std::fs::create_dir_all(root.join("pkg/sub")).unwrap();
        std::fs::write(root.join("pkg/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("pkg/sub/b.txt"), b"beta!").unwrap();

        let dest = root.join("pkg.tar.zst");
        let mut w = create_writer(
            &dest,
            &CompressOptions { format: ArchiveFormat::Zstd, ..Default::default() },
        )
        .unwrap();
        w.add_dir(&root.join("pkg"), Path::new("pkg")).unwrap();
        w.add_file(&root.join("pkg/a.txt"), Path::new("pkg/a.txt")).unwrap();
        w.add_file(&root.join("pkg/sub/b.txt"), Path::new("pkg/sub/b.txt")).unwrap();
        w.finish().unwrap();

        let mut r = open_reader(&dest, None).unwrap();
        let entries = r.entries();
        assert_eq!(entries.iter().filter(|e| !e.is_dir).count(), 2);
        let out = root.join("out");
        r.extract_all(
            &out,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            Box::new(|_, _| {}),
        )
        .unwrap();
        assert_eq!(std::fs::read(out.join("pkg/sub/b.txt")).unwrap(), b"beta!");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn write_side_level_mapping_works() {
        // level 0 → zstd 3；不 panic、产物合法
        let root = tmp("lvl");
        std::fs::create_dir_all(&root).unwrap();
        let mut f = std::fs::File::create(root.join("x.bin")).unwrap();
        f.write_all(&[0u8; 4096]).unwrap();
        let dest = root.join("x.bin.zst");
        let mut w = create_writer(
            &dest,
            &CompressOptions { format: ArchiveFormat::Zstd, level: 0, ..Default::default() },
        )
        .unwrap();
        w.add_file(&root.join("x.bin"), Path::new("x.bin")).unwrap();
        w.finish().unwrap();
        assert!(dest.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
