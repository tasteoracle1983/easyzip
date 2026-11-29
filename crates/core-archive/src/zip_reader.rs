//! ZIP 读取：流式解压，enclosed_name + core-security 双重路径校验。
//!
//! 加密归档：列表使用 `by_index_data`（只读元数据，无需密码）；
//! 解压使用 `by_index_decrypt`，密码错误由 zip crate 报告。

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use core_security::{ensure_within, safe_join};
use zip::ZipArchive;

use crate::{
    ArchiveEntry, ArchiveReader, ProgressFn, decode_zip_name, format_local, is_cancelled,
    is_utf8_flag_set,
};

pub struct ZipArchiveReader {
    inner: ZipArchive<File>,
    entries: Vec<ArchiveEntry>,
    encrypted: Vec<bool>,
    password: Option<Arc<[u8]>>,
}

impl ZipArchiveReader {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("无法打开归档：{}", path.display()))?;
        let inner = ZipArchive::new(file)
            .with_context(|| format!("ZIP 结构解析失败：{}", path.display()))?;
        let mut entries = Vec::with_capacity(inner.len());
        let mut encrypted = Vec::with_capacity(inner.len());

        for i in 0..inner.len() {
            // by_index_data 只读中央目录元数据，加密条目也不需要密码
            let e = inner.by_index_data(i)?;
            // 始终用自行解码的名字：enclosed_name() 对无 UTF-8 标志的条目按 CP437 解码，
            // 会破坏中文 GBK 文件名。安全性由 core-security 的 safe_join 负责。
            let name = decode_zip_name(e.name_raw(), is_utf8_flag_set(e.flags().as_u16()));
            entries.push(ArchiveEntry {
                relative_path: Path::new(&name).to_path_buf(),
                is_dir: e.is_dir(),
                size: e.size(),
                compressed_size: e.compressed_size(),
                mtime: e.last_modified().map(|dt| {
                    // DOS 时间即本地时间语义，直接格式化，不做时区换算
                    format_local(
                        dt.year() as i64,
                        dt.month() as i64,
                        dt.day() as i64,
                        dt.hour() as i64,
                        dt.minute() as i64,
                    )
                }),
            });
            encrypted.push(e.flags().is_encrypted());
        }

        Ok(Self { inner, entries, encrypted, password: password.map(|p| Arc::from(p.as_bytes())) })
    }

    fn has_encrypted_entries(&self) -> bool {
        self.encrypted.iter().any(|&e| e)
    }

    fn extract_index(&mut self, index: usize, dest_root: &Path) -> Result<u64> {
        let entry_name = self.entries[index].relative_path.display().to_string();

        let mut f = match &self.password {
            Some(pw) => {
                let pw = Arc::clone(pw);
                self.inner
                    .by_index_decrypt(index, &pw)
                    .with_context(|| format!("解密失败（密码错误？）：{entry_name}"))?
            }
            None => {
                if self.encrypted[index] {
                    bail!("归档条目已加密，请提供密码：{entry_name}");
                }
                self.inner.by_index(index)?
            }
        };

        // 第一道：zip crate 的 enclosed_name（仅作安全判定，不用它拼路径）
        f.enclosed_name().ok_or_else(|| anyhow::anyhow!("不安全的归档条目名：{entry_name}"))?;

        // 第二道：用自行解码的名字 + core-security 词法校验（防 .. 与绝对路径）
        let out = safe_join(dest_root, &entry_name)?;
        ensure_within(dest_root, &out)?;

        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            return Ok(0);
        }

        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut writer = BufWriter::with_capacity(64 * 1024, File::create(&out)?);
        let copied = std::io::copy(&mut f, &mut writer)?;
        writer.flush()?;
        Ok(copied)
    }
}

impl ArchiveReader for ZipArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry> {
        self.entries.clone()
    }

    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64> {
        let target = rel.to_string_lossy().replace('\\', "/");
        let index = self
            .entries
            .iter()
            .enumerate()
            .find(|(_, e)| e.relative_path.to_string_lossy().replace('\\', "/") == target)
            .map(|(i, _)| i);
        let Some(index) = index else {
            bail!("归档中不存在条目：{}", rel.display());
        };
        self.extract_index(index, dest_root)
    }

    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: ProgressFn,
    ) -> Result<()> {
        if self.has_encrypted_entries() && self.password.is_none() {
            bail!("该归档包含加密条目，请提供密码");
        }

        std::fs::create_dir_all(dest_root)?;

        let total: u64 = self.entries.iter().map(|e| e.size).sum();
        let mut done: u64 = 0;

        for index in 0..self.inner.len() {
            is_cancelled(&cancel)?;
            done += self.extract_index(index, dest_root)?;
            on_progress(done, total);
        }

        Ok(())
    }
}
