//! 7Z 读取：流式解压，solid block 友好，路径仍走 core-security 校验。
//!
//! 与 ZIP 不同，7Z 的条目名是 UTF-16 存储，不存在 GBK 乱码问题；
//! 但条目名同样可能是 `..\evil` 或绝对路径（CVE-2026-61725 类样本），
//! 所以仍然逐条 `safe_join` + `ensure_within`。

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use core_security::{ensure_within, safe_join};
use sevenz_rust2::{ArchiveReader as SevenZReader, Error as SevenZError, Password};

use crate::{ArchiveEntry, ArchiveReader, ProgressFn, civil_from_days, format_local};

/// NT FILETIME（100ns since 1601-01-01）→ 格式化本地时间字符串。
/// 7Z 的 NT 时间是真实 UTC；按本地存储习惯先转 UNIX 秒再转日期分量直接展示。
fn format_nt_time(nt: u64) -> Option<String> {
    let secs = nt / 10_000_000;
    let unix = i64::try_from(secs).ok()?.checked_sub(11_644_473_600)?;
    if unix <= 0 {
        return None;
    }
    let days = unix.div_euclid(86_400);
    let rem = unix.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    Some(format_local(y, mo, d, (rem / 3600) as i64, ((rem % 3600) / 60) as i64))
}

pub struct SevenZArchiveReader {
    inner: SevenZReader<File>,
    entries: Vec<ArchiveEntry>,
}

impl SevenZArchiveReader {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        let password = Password::from(password.unwrap_or(""));
        let inner = SevenZReader::open(path, password).map_err(|e| map_error(e, path))?;

        let entries = inner
            .archive()
            .files
            .iter()
            .map(|e| ArchiveEntry {
                relative_path: PathBuf::from(e.name.replace('\\', "/")),
                is_dir: e.is_directory,
                size: e.size,
                compressed_size: e.compressed_size,
                mtime: if e.has_last_modified_date {
                    format_nt_time(u64::from(e.last_modified_date()))
                } else {
                    None
                },
            })
            .collect::<Vec<_>>();

        Ok(Self { inner, entries })
    }
}

fn map_error(e: SevenZError, path: &Path) -> anyhow::Error {
    use SevenZError as E;
    match e {
        E::PasswordRequired => anyhow::anyhow!("该 7Z 归档已加密，请提供密码"),
        E::MaybeBadPassword(_) => anyhow::anyhow!("密码错误，或 7Z 数据已损坏"),
        E::BadSignature(_) => anyhow::anyhow!("不是有效的 7Z 文件：{}", path.display()),
        E::UnsupportedVersion { major, minor } => {
            anyhow::anyhow!("7Z 格式版本不受支持：{major}.{minor}")
        }
        E::UnsupportedCompressionMethod(method) => {
            anyhow::anyhow!("7Z 使用了不支持的压缩算法：{method}")
        }
        E::MaxMemLimited { max_kb, actaul_kb } => anyhow::anyhow!(
            "7Z 解码需要 {actaul_kb} KB 内存，超出上限 {max_kb} KB（可用更大的内存预算重试）"
        ),
        E::EntryLimitExceeded { max, actual } => {
            anyhow::anyhow!("7Z 声明了 {actual} 个条目，超出上限 {max}")
        }
        other => anyhow::anyhow!("7Z 解析失败：{other}"),
    }
}

/// 单条目落盘：返回写入字节数。任何不安全的路径都会在写盘之前被拒绝。
fn write_entry(
    entry: &sevenz_rust2::ArchiveEntry,
    reader: &mut dyn Read,
    dest_root: &Path,
) -> Result<u64> {
    let name = entry.name.replace('\\', "/");
    let out = safe_join(dest_root, &name)?;
    ensure_within(dest_root, &out)?;

    if entry.is_directory {
        std::fs::create_dir_all(&out)?;
        return Ok(0);
    }

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut writer = BufWriter::with_capacity(64 * 1024, File::create(&out)?);
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        written += n as u64;
    }
    writer.flush()?;
    Ok(written)
}

fn normalize(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

impl ArchiveReader for SevenZArchiveReader {
    fn entries(&self) -> Vec<ArchiveEntry> {
        self.entries.clone()
    }

    fn extract_one(&mut self, rel: &Path, dest_root: &Path) -> Result<u64> {
        self.extract_selected(std::slice::from_ref(&rel.to_path_buf()), dest_root)
    }

    fn extract_all(
        &mut self,
        dest_root: &Path,
        cancel: Arc<AtomicBool>,
        on_progress: ProgressFn,
    ) -> Result<()> {
        std::fs::create_dir_all(dest_root)?;
        let total: u64 = self.entries.iter().map(|e| e.size).sum();
        let mut done = 0u64;
        let mut failure: Option<anyhow::Error> = None;

        let result = self.inner.for_each_entries(|entry, reader| {
            if cancel.load(Ordering::Relaxed) {
                return Err(SevenZError::Other("操作已取消".into()));
            }
            match write_entry(entry, reader, dest_root) {
                Ok(n) => {
                    done += n;
                    on_progress(done, total);
                    Ok(true)
                }
                Err(e) => {
                    failure = Some(e);
                    Err(SevenZError::Other("解压条目失败，详见上层错误".into()))
                }
            }
        });

        if let Some(e) = failure {
            return Err(e);
        }
        result.map_err(|e| match e {
            SevenZError::Other(msg) if msg.contains("操作已取消") => anyhow::anyhow!("{msg}"),
            other => map_error(other, Path::new("<7z>")),
        })?;
        Ok(())
    }

    /// solid 归档只解码一遍：未选中的条目读空即丢弃，选中条目落盘。
    fn extract_selected(&mut self, rels: &[PathBuf], dest_root: &Path) -> Result<u64> {
        if rels.is_empty() {
            bail!("没有选中任何条目");
        }
        std::fs::create_dir_all(dest_root)?;
        let wanted: std::collections::HashSet<String> = rels.iter().map(|p| normalize(p)).collect();

        let mut written = 0u64;
        let mut matched = 0usize;
        let mut failure: Option<anyhow::Error> = None;

        let result = self.inner.for_each_entries(|entry, reader| {
            let name = entry.name.replace('\\', "/");
            let is_dir = entry.is_directory;
            // 目录命中同样要建出来，否则空目录会丢
            if !wanted.contains(&name)
                && !(is_dir && wanted.iter().any(|w| name.starts_with(&format!("{w}/"))))
            {
                return Ok(true);
            }
            matched += 1;
            match write_entry(entry, reader, dest_root) {
                Ok(n) => {
                    written += n;
                    Ok(true)
                }
                Err(e) => {
                    failure = Some(e);
                    Err(SevenZError::Other("提取条目失败，详见上层错误".into()))
                }
            }
        });

        if let Some(e) = failure {
            return Err(e);
        }
        result.map_err(|e| map_error(e, Path::new("<7z>")))?;

        if matched == 0 {
            bail!("归档中找不到所选条目");
        }
        Ok(written)
    }
}
