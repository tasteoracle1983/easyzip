//! ZIP 写入：流式压缩，支持 Deflate / AES-256，目录递归。

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use anyhow::{Context, Result, bail};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::counting::{CountingReader, new_counter};
use crate::{ArchiveWriter, ByteProgress, CompressOptions};

pub struct ZipArchiveWriter {
    // zip 9.x 的 finish() 消耗 self，用 Option 包裹以便在 &mut self 中 take
    inner: Option<ZipWriter<BufWriter<File>>>,
    opts: SimpleFileOptions,
    counter: Arc<AtomicU64>,
    on_progress: Option<ByteProgress>,
    finished: bool,
}

impl ZipArchiveWriter {
    pub fn create(
        dest: &Path,
        options: &CompressOptions,
        on_progress: Option<ByteProgress>,
    ) -> Result<Self> {
        let file =
            File::create(dest).with_context(|| format!("无法创建归档：{}", dest.display()))?;
        let method = if options.level == 0 {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let opts = SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(Some(options.level));

        // SimpleFileOptions = FileOptions<'static, ...>，with_aes_encryption 要求 &'static str。
        // 单次压缩任务内密码只泄漏一份，进程退出即回收。
        let opts = match &options.password {
            Some(password) => {
                let leaked: &'static str = Box::leak(password.clone().into_boxed_str());
                opts.with_aes_encryption(zip::AesMode::Aes256, leaked)
            }
            None => opts,
        };

        Ok(Self {
            inner: Some(ZipWriter::new(BufWriter::with_capacity(64 * 1024, file))),
            opts,
            counter: new_counter(),
            on_progress,
            finished: false,
        })
    }

    fn add_dir_entry(&mut self, rel: &Path) -> Result<()> {
        let name = rel.to_string_lossy().replace('\\', "/");
        let name = if name.ends_with('/') { name } else { format!("{name}/") };
        let opts = self.opts;
        self.inner.as_mut().unwrap().add_directory(name, opts)?;
        Ok(())
    }
}

impl ArchiveWriter for ZipArchiveWriter {
    fn add_file(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        if self.finished {
            bail!("归档已关闭，不能再写入");
        }
        let name = rel.to_string_lossy().replace('\\', "/");
        let opts = self.opts; // SimpleFileOptions 是 Copy
        self.inner.as_mut().unwrap().start_file(name, opts)?;
        let file = File::open(abs).with_context(|| format!("无法读取源文件：{}", abs.display()))?;
        let mut reader = CountingReader::new(
            BufReader::with_capacity(64 * 1024, file),
            Arc::clone(&self.counter),
            self.on_progress.clone(),
        );
        let writer = self.inner.as_mut().unwrap();
        std::io::copy(&mut reader, writer)?;
        Ok(())
    }

    /// 写入目录条目本身。子项由 `collect_files` 展开后逐个写入，这里不再递归，
    /// 避免调用方遍历 + 写入器遍历造成重复条目。
    fn add_dir(&mut self, abs: &Path, rel: &Path) -> Result<()> {
        if self.finished {
            bail!("归档已关闭，不能再写入");
        }
        let _ = abs;
        self.add_dir_entry(rel)?;
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        let writer = self.inner.take().ok_or_else(|| anyhow::anyhow!("归档已关闭"))?;
        writer.finish()?;
        self.finished = true;
        Ok(())
    }
}
