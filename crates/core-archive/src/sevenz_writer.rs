//! 7Z 写入：LZMA2 + 可选 AES-256（含加密头），逐条独立块（非 solid）。
//!
//! 选非 solid 是有意的：
//! - 压缩进度可以按条目线性推进，不会在最后一个 solid 块上长时间停滞；
//! - 解压单个文件时不必解码整块，`copy-from` 的响应快得多。
//!
//! 代价是压缩率略低于 solid，可以用压缩级别补偿。

use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use anyhow::{Context, Result, bail};
use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, Password};

use crate::counting::{CountingReader, new_counter};
use crate::{ArchiveWriter as ArchiveWriterTrait, ByteProgress, CompressOptions};

type Inner = ArchiveWriter<BufWriter<File>>;

pub struct SevenZArchiveWriter {
    // finish() 消耗 self，用 Option 包裹以便在 &mut self 中 take
    inner: Option<Inner>,
    counter: Arc<AtomicU64>,
    on_progress: Option<ByteProgress>,
    finished: bool,
}

impl SevenZArchiveWriter {
    pub fn create(
        dest: &Path,
        options: &CompressOptions,
        on_progress: Option<ByteProgress>,
    ) -> Result<Self> {
        let file =
            File::create(dest).with_context(|| format!("无法创建归档：{}", dest.display()))?;
        let mut writer = ArchiveWriter::new(BufWriter::with_capacity(64 * 1024, file))
            .map_err(|e| anyhow::anyhow!("初始化 7Z 写入器失败：{e}"))?;

        let level = options.level.clamp(0, 9) as u32;
        let lzma2: EncoderConfiguration = Lzma2Options::from_level(level).into();
        let methods: Vec<EncoderConfiguration> = match &options.password {
            Some(password) if !password.is_empty() => {
                // 顺序与官方 compress_encrypted 一致：数据先 LZMA2 压缩，再 AES 加密
                let aes: EncoderConfiguration =
                    AesEncoderOptions::new(Password::from(password.as_str())).into();
                writer.set_encrypt_header(true);
                vec![aes, lzma2]
            }
            _ => vec![lzma2],
        };
        writer.set_content_methods(methods);

        Ok(Self { inner: Some(writer), counter: new_counter(), on_progress, finished: false })
    }

    fn entry_name(rel: &Path) -> String {
        rel.to_string_lossy().replace('\\', "/")
    }

    /// 显式写入 Windows 文件属性。
    ///
    /// sevenz-rust2 的 `from_path` 只在 Unix 上填属性，Windows 上留空。
    /// 缺了 `FILE_ATTRIBUTE_DIRECTORY(0x10)`，第三方实现（部分 7-Zip 版本、py7zr）
    /// 会把目录条目当成 0 字节文件，解压后目录变成同名文件。
    fn with_attributes(
        mut entry: sevenz_rust2::ArchiveEntry,
        abs: &Path,
        is_dir: bool,
    ) -> sevenz_rust2::ArchiveEntry {
        let mut attrs: u32 = if is_dir { 0x10 } else { 0x20 };
        if std::fs::metadata(abs).map(|m| m.permissions().readonly()).unwrap_or(false) {
            attrs |= 0x1; // 只读
        }
        entry.has_windows_attributes = true;
        entry.windows_attributes = attrs;
        entry
    }
}

impl ArchiveWriterTrait for SevenZArchiveWriter {
    fn add_file(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        if self.finished {
            bail!("归档已关闭，不能再写入");
        }
        let entry = Self::with_attributes(
            sevenz_rust2::ArchiveEntry::from_path(abs, Self::entry_name(rel)),
            abs,
            false,
        );
        let file = File::open(abs).with_context(|| format!("无法读取源文件：{}", abs.display()))?;
        let reader = CountingReader::new(
            BufReader::with_capacity(64 * 1024, file),
            Arc::clone(&self.counter),
            self.on_progress.clone(),
        );
        self.inner
            .as_mut()
            .unwrap()
            .push_archive_entry(entry, Some(reader))
            .map_err(|e| anyhow::anyhow!("写入 7Z 条目失败（{}）：{e}", abs.display()))?;
        Ok(())
    }

    /// 只写入目录条目本身；子项由调用方按 `collect_files` 的扁平清单逐个加入。
    fn add_dir(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        if self.finished {
            bail!("归档已关闭，不能再写入");
        }
        let entry = Self::with_attributes(
            sevenz_rust2::ArchiveEntry::from_path(abs, Self::entry_name(rel)),
            abs,
            true,
        );
        self.inner
            .as_mut()
            .unwrap()
            .push_archive_entry(entry, None::<File>)
            .map_err(|e| anyhow::anyhow!("写入 7Z 目录失败（{}）：{e}", abs.display()))?;
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        let writer = self.inner.take().ok_or_else(|| anyhow::anyhow!("归档已关闭"))?;
        let buffered = writer.finish().map_err(|e| anyhow::anyhow!("写入 7Z 归档失败：{e}"))?;
        let mut file =
            buffered.into_inner().map_err(|e| anyhow::anyhow!("刷新 7Z 缓冲失败：{e}"))?;
        file.flush()?;
        self.finished = true;
        Ok(())
    }
}
