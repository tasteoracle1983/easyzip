//! 归档修改：向现有归档添加条目、删除条目。
//!
//! ZIP / 7Z 都不支持真正的原地删除（7Z 连追加都不支持），统一采用
//! 「解压保留条目到临时目录 → 叠加新增文件 → 重新压缩 → 原子替换」的方案。
//! 密码会沿用打开时的密码重新加密，避免加密包修改后变成明文。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{ArchiveEntry, collect_files, create_writer, detect_format, open_reader};

/// 一次归档修改请求。
pub struct ModifyRequest {
    /// 归档路径
    pub archive: PathBuf,
    /// 打开归档的密码（同时用于重写时加密）
    pub password: Option<String>,
    /// 待添加的条目：(本地绝对路径, 归档内相对路径)
    pub add: Vec<(PathBuf, PathBuf)>,
    /// 待删除的归档内相对路径（目录会连同子孙一起删）
    pub remove: Vec<PathBuf>,
}

fn norm(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string()
}

fn is_under(rel: &str, ancestor: &str) -> bool {
    rel == ancestor || rel.starts_with(&format!("{ancestor}/"))
}

/// 执行修改，返回结果归档中的文件条目数。
pub fn modify_archive(req: &ModifyRequest) -> Result<usize> {
    if req.add.is_empty() && req.remove.is_empty() {
        bail!("没有任何添加或删除操作");
    }

    let format = detect_format(&req.archive)?;
    if format == crate::ArchiveFormat::Rar {
        bail!("RAR 为只读格式（版权限制），EasyZip 不支持向 RAR 归档添加或删除文件");
    }
    let mut reader = open_reader(&req.archive, req.password.as_deref())?;
    let entries: Vec<ArchiveEntry> = reader.entries();

    let removes: Vec<String> = req.remove.iter().map(|p| norm(p)).collect();
    let keep: Vec<PathBuf> = entries
        .iter()
        .filter(|e| {
            let path = norm(&e.relative_path);
            !removes.iter().any(|r| is_under(&path, r))
        })
        .map(|e| e.relative_path.clone())
        .collect();

    // 临时目录：解压保留条目 + 放置新增文件
    let staging =
        tempfile::Builder::new().prefix("easyzip-modify-").tempdir().context("创建临时目录失败")?;
    let stage_root = staging.path();

    if !keep.is_empty() {
        reader.extract_selected(&keep, stage_root)?;
    }
    drop(reader);

    // 叠加新增条目：把本地文件/目录复制到临时目录的目标相对路径下
    for (abs, rel) in &req.add {
        let target = stage_root.join(rel);
        let pending = collect_files(std::slice::from_ref(abs))?;
        for item in &pending {
            let dest = if pending.len() == 1 && !item.is_dir {
                // 单个文件直接落到目标路径（目标本身即文件名）
                target.clone()
            } else {
                // 目录 / 多文件：目标作为前缀，保留其内部结构
                target.join(&item.rel)
            };
            if item.is_dir {
                fs::create_dir_all(&dest)?;
            } else {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&item.abs, &dest)
                    .with_context(|| format!("暂存待添加文件失败：{}", item.abs.display()))?;
            }
        }
    }

    // 从临时目录重新收集待压缩条目
    let mut roots = Vec::new();
    for entry in fs::read_dir(stage_root)? {
        let entry = entry?;
        roots.push(entry.path());
    }
    let pending = collect_files(&roots)?;

    // 写入同目录下的临时归档，保证 rename 在同一卷内
    let parent = req.archive.parent().unwrap_or_else(|| Path::new("."));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_path = parent.join(format!(
        ".easyzip-modify-{}-{}.{}",
        std::process::id(),
        now,
        format.extension()
    ));

    let options = crate::CompressOptions {
        format,
        level: 6,
        password: req.password.clone(),
        volume_size: None,
    };
    {
        let mut writer = create_writer(&tmp_path, &options)?;
        for item in &pending {
            if item.is_dir {
                writer.add_dir(&item.abs, &item.rel)?;
            } else {
                writer.add_file(&item.abs, &item.rel)?;
            }
        }
        writer.finish()?;
    }

    // 原子替换：先备份原档，再移动新档，失败则回滚
    let backup = parent.join(format!(
        "{}.easyzip-backup",
        req.archive.file_name().unwrap_or_default().to_string_lossy()
    ));
    let _ = fs::remove_file(&backup);
    fs::rename(&req.archive, &backup)
        .with_context(|| format!("备份原归档失败：{}", req.archive.display()))?;
    if let Err(e) = fs::rename(&tmp_path, &req.archive) {
        let _ = fs::rename(&backup, &req.archive);
        return Err(e).with_context(|| format!("替换归档失败：{}", req.archive.display()));
    }
    let _ = fs::remove_file(&backup);

    // 返回本次操作影响的顶层条目数（用于用户提示），不是重写后归档的总条目数。
    if !req.add.is_empty() { Ok(req.add.len()) } else { Ok(req.remove.len()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompressOptions, create_writer};

    fn make_zip(path: &Path) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"aaa").unwrap();
        fs::create_dir_all(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/b.txt"), b"bbbb").unwrap();
        let files = collect_files(&[dir.path().join("a.txt"), dir.path().join("sub")]).unwrap();
        let mut w = create_writer(path, &CompressOptions::default()).unwrap();
        for f in &files {
            if f.is_dir {
                w.add_dir(&f.abs, &f.rel).unwrap();
            } else {
                w.add_file(&f.abs, &f.rel).unwrap();
            }
        }
        w.finish().unwrap();
    }

    #[test]
    fn removes_file_and_keeps_rest() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        make_zip(&archive);
        let n = modify_archive(&ModifyRequest {
            archive: archive.clone(),
            password: None,
            add: vec![],
            remove: vec![PathBuf::from("a.txt")],
        })
        .unwrap();
        assert_eq!(n, 1);
        let r = open_reader(&archive, None).unwrap();
        let paths: Vec<String> = r.entries().iter().map(|e| norm(&e.relative_path)).collect();
        assert!(!paths.contains(&"a.txt".to_string()));
        assert!(paths.contains(&"sub/b.txt".to_string()));
    }

    #[test]
    fn removes_directory_recursively() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        make_zip(&archive);
        let n = modify_archive(&ModifyRequest {
            archive: archive.clone(),
            password: None,
            add: vec![],
            remove: vec![PathBuf::from("sub")],
        })
        .unwrap();
        assert_eq!(n, 1);
        let r = open_reader(&archive, None).unwrap();
        let paths: Vec<String> = r.entries().iter().map(|e| norm(&e.relative_path)).collect();
        assert!(paths.contains(&"a.txt".to_string()));
        assert!(!paths.iter().any(|p| p.starts_with("sub")));
    }

    #[test]
    fn adds_file_with_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        make_zip(&archive);
        let src = dir.path().join("new.txt");
        fs::write(&src, b"new").unwrap();
        let n = modify_archive(&ModifyRequest {
            archive: archive.clone(),
            password: None,
            add: vec![(src, PathBuf::from("sub/new.txt"))],
            remove: vec![],
        })
        .unwrap();
        assert_eq!(n, 1);
        let r = open_reader(&archive, None).unwrap();
        let paths: Vec<String> = r.entries().iter().map(|e| norm(&e.relative_path)).collect();
        assert!(paths.contains(&"sub/new.txt".to_string()));
    }
}
