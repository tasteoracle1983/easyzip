//! RAR 读取：基于 rarlab 官方 UnRAR 库（`unrar` crate），只读。
//!
//! - 支持 RAR4 / RAR5、加密、solid、多卷。
//! - RAR 是闭源格式，EasyZip 只提供解压端；创建/修改一律拒绝
//!   （`create_writer` / `modify_archive` 会在 Rar 分支上 bail）。
//! - 条目名仍可能是 `..\evil` 类路径，逐条 `safe_join` + `ensure_within`。

use std::path::{Path, PathBuf};use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use core_security::{ensure_within, safe_join};
use unrar::error::{Code, UnrarError, When};

use crate::{ArchiveEntry, ArchiveReader, ProgressFn, format_local, is_cancelled};

// UnRAR 库（ unrar_sys 静态编译）在 Windows 上用到注册表与加密 API，
// 但其构建脚本不声明 advapi32，需在此补链。
#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "C" {}

pub struct RarArchiveReader {
    path: PathBuf,
    password: Option<String>,
    entries: Vec<ArchiveEntry>,
}

impl RarArchiveReader {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        let password = password.map(str::to_owned);
        let entries = list_entries(path, password.as_deref())?;
        Ok(Self { path: path.to_owned(), password, entries })
    }
}

fn map_error(e: UnrarError, path: &Path, has_password: bool) -> anyhow::Error {
    let detail = format!("{} ({:?}/ {:?})", e, e.code, e.when);
    match (e.when, e.code) {
        (When::Open, Code::BadPassword | Code::MissingPassword)
        | (When::Process, Code::BadPassword | Code::MissingPassword) => {
            anyhow::anyhow!("该 RAR 归档已加密，请提供密码")
        }
        (When::Process, Code::BadData) if has_password => {
            anyhow::anyhow!("密码错误，或 RAR 数据已损坏")
        }
        (When::Open, Code::BadArchive | Code::UnknownFormat) => {
            anyhow::anyhow!("不是有效的 RAR 文件：{}", path.display())
        }
        (When::Open, Code::EOpen) => {
            anyhow::anyhow!("无法打开 RAR 文件（可能是多卷的后续卷，请打开第一卷）：{}", path.display())
        }
        _ => anyhow::anyhow!("RAR 解析失败：{detail}"),
    }
}

fn list_entries(path: &Path, password: Option<&str>) -> Result<Vec<ArchiveEntry>> {
    let mut archive = open_list(path, password).map_err(|e| map_error(e, path, password.is_some()))?;

    let mut out = Vec::new();
    loop {
        match archive
            .read_header()
            .map_err(|e| map_error(e, path, password.is_some()))?
        {
            None => break,
            Some(header) => {
                let h = header.entry();
                // UnRAR 的 file_time 是 DOS FAT 打包时间：高 16 位日期、低 16 位时间
                let ft = h.file_time;
                let (dos_date, dos_time) = (ft >> 16, ft & 0xFFFF);
                let (y, mo, d) = (
                    1980 + (dos_date >> 9) as i64,
                    ((dos_date >> 5) & 0xF) as i64,
                    (dos_date & 0x1F) as i64,
                );
                let (hh, mi) = (
                    (dos_time >> 11) as i64,
                    ((dos_time >> 5) & 0x3F) as i64,
                );
                let mtime = if mo >= 1 && mo <= 12 && d >= 1 && d <= 31 && hh < 24 && mi < 60 {
                    Some(format_local(y, mo, d, hh, mi))
                } else {
                    None
                };
                out.push(ArchiveEntry {
                    relative_path: h.filename.clone(),
                    is_dir: h.is_directory(),
                    size: h.unpacked_size,
                    compressed_size: h.unpacked_size, // UnRAR 库不暴露打包后大小，用原大小兜底
                    mtime,
                });
                archive = header.skip().map_err(|e| map_error(e, path, password.is_some()))?;
            }
        }
    }
    Ok(out)
}

fn open_list(
    path: &Path,
    password: Option<&str>,
) -> std::result::Result<unrar::OpenArchive<unrar::List, unrar::CursorBeforeHeader>, UnrarError> {
    match password {
        Some(pw) => unrar::Archive::with_password(path, pw).open_for_listing(),
        None => unrar::Archive::new(path).open_for_listing(),
    }
}

fn open_process(
    path: &Path,
    password: Option<&str>,
) -> std::result::Result<unrar::OpenArchive<unrar::Process, unrar::CursorBeforeHeader>, UnrarError>
{
    match password {
        Some(pw) => unrar::Archive::with_password(path, pw).open_for_processing(),
        None => unrar::Archive::new(path).open_for_processing(),
    }
}

/// 校验条目名安全后返回目标绝对路径。
fn checked_dest(dest_root: &Path, name: &Path) -> Result<PathBuf> {
    let rel = name.to_string_lossy().replace('\\', "/");
    let out = safe_join(dest_root, &rel)?;
    ensure_within(dest_root, &out)?;
    Ok(out)
}

/// 统一的遍历-解压驱动：`wanted` 为 None 表示全部条目。
/// 返回写入的字节总数。
fn extract_entries(
    path: &Path,
    password: Option<&str>,
    wanted: Option<&[PathBuf]>,
    dest_root: &Path,
    cancel: &Arc<AtomicBool>,
    on_progress: &ProgressFn,
) -> Result<u64> {
    std::fs::create_dir_all(dest_root)?;
    let mut archive = open_process(path, password)
        .map_err(|e| map_error(e, path, password.is_some()))?;
    let mut written = 0u64;

    loop {
        is_cancelled(cancel)?;
        match archive
            .read_header()
            .map_err(|e| map_error(e, path, password.is_some()))?
        {
            None => break,
            Some(header) => {
                // 先取出需要的字段，避免与 header 的所有权冲突
                let name = header.entry().filename.to_string_lossy().replace('\\', "/");
                let is_dir = header.entry().is_directory();
                let size = header.entry().unpacked_size;

                let hit = wanted.is_none()
                    || wanted.unwrap().iter().any(|w| {
                        w.to_string_lossy().replace('\\', "/") == name
                    });

                if !hit {
                    archive = header.skip().map_err(|e| map_error(e, path, password.is_some()))?;
                    continue;
                }

                let dest = checked_dest(dest_root, Path::new(&name))?;
                if is_dir {
                    std::fs::create_dir_all(&dest)?;
                    archive = header.skip().map_err(|e| map_error(e, path, password.is_some()))?;
                } else {
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    archive = header
                        .extract_to(&dest)
                        .map_err(|e| map_error(e, path, password.is_some()))?;
                    written += size;
                    on_progress(written, 0);
                }
            }
        }
    }
    Ok(written)
}

impl ArchiveReader for RarArchiveReader {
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
        extract_entries(
            &self.path,
            self.password.as_deref(),
            None,
            dest_root,
            &cancel,
            &on_progress,
        )?;
        Ok(())
    }

    fn extract_selected(&mut self, rels: &[PathBuf], dest_root: &Path) -> Result<u64> {
        let cancel = Arc::new(AtomicBool::new(false));
        let noop: ProgressFn = Box::new(|_, _| {});
        extract_entries(
            &self.path,
            self.password.as_deref(),
            Some(rels),
            dest_root,
            &cancel,
            &noop,
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_rar_write() {
        assert!(crate::create_writer(
            std::path::Path::new("nope.rar"),
            &crate::CompressOptions { format: crate::ArchiveFormat::Rar, ..Default::default() }
        )
        .is_err());
    }
}
