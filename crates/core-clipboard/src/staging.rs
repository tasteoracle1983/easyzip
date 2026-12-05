//! 剪贴板暂存：按条目解压到临时目录，并负责生命周期管理。
//!
//! 目录：`%LOCALAPPDATA%\EasyZip\clip\<session-id>\...`
//! 每个 session 对应一次 Ctrl+C，内部保持归档里的相对路径结构。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use core_archive::open_reader;

/// 默认保留 5 分钟，交给用户完成粘贴。
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// 默认总量上限 2 GB，超出按最旧优先淘汰。
pub const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub struct ClipStaging {
    root: PathBuf,
}

impl ClipStaging {
    /// 默认根目录：`%LOCALAPPDATA%\EasyZip\clip`。
    ///
    /// 优先级：`EASYZIP_CLIP_DIR` 环境变量 → `%LOCALAPPDATA%` → 系统临时目录。
    /// 受限环境下自动回退，保证复制功能不中断。
    pub fn new() -> Result<Self> {
        if let Some(dir) = std::env::var_os("EASYZIP_CLIP_DIR") {
            return Self::with_root(PathBuf::from(dir));
        }
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let root = PathBuf::from(base).join("EasyZip").join("clip");
            if std::fs::create_dir_all(&root).is_ok() {
                return Ok(Self { root });
            }
        }
        Self::with_root(std::env::temp_dir().join("EasyZip").join("clip"))
    }

    /// 指定根目录（测试用）。
    pub fn with_root(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("无法创建剪贴板暂存目录：{}", root.display()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 把归档里的若干条目解压到新 session，返回可供 CF_HDROP 使用的真实路径。
    ///
    /// `entries` 可以是文件或目录；目录会连同其下所有条目一起解压。
    pub fn stage(
        &self,
        archive: &Path,
        entries: &[PathBuf],
        password: Option<&str>,
    ) -> Result<Vec<PathBuf>> {
        if entries.is_empty() {
            bail!("没有选中任何条目");
        }

        let session = self.new_session_dir()?;
        let mut reader = open_reader(archive, password)?;
        let all = reader.entries();

        let mut wanted: Vec<PathBuf> = Vec::new();
        for entry in entries {
            let key = normalize(entry);
            let prefix = format!("{key}/");
            for candidate in &all {
                let cand = normalize(&candidate.relative_path);
                // 精确命中，或作为目录前缀带出全部子项（文件不会有以 "key/" 开头的子项）
                if (cand == key || cand.starts_with(&prefix))
                    && !wanted.iter().any(|p| normalize(p) == cand)
                {
                    wanted.push(candidate.relative_path.clone());
                }
            }
        }

        if wanted.is_empty() {
            bail!("归档中找不到所选条目");
        }

        // 单次遍历：solid 7Z 只解码一遍，不必为每个条目重扫整个块
        reader.extract_selected(&wanted, &session)?;

        Ok(wanted.iter().map(|rel| session.join(rel)).collect())
    }

    fn new_session_dir(&self) -> Result<PathBuf> {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        for seq in 0..1000 {
            let dir = self.root.join(format!("{stamp}-{seq}"));
            if !dir.exists() {
                std::fs::create_dir_all(&dir)?;
                return Ok(dir);
            }
        }
        bail!("无法分配剪贴板暂存目录")
    }

    /// 删除超过 `max_age` 的 session，返回删除数量。
    pub fn cleanup_older_than(&self, max_age: Duration) -> Result<usize> {
        let now = SystemTime::now();
        let mut removed = 0;
        for (dir, modified) in self.sessions()? {
            let age = now.duration_since(modified).unwrap_or_default();
            if age > max_age {
                std::fs::remove_dir_all(&dir).ok();
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 总量超过 `max_bytes` 时，从最旧的 session 开始删除。
    pub fn enforce_quota(&self, max_bytes: u64) -> Result<u64> {
        let mut sessions = self.sessions()?;
        let mut total: u64 = sessions.iter().map(|(d, _)| dir_size(d)).sum();
        if total <= max_bytes {
            return Ok(total);
        }

        // 旧的在前
        sessions.sort_by_key(|(_, t)| *t);
        for (dir, _) in sessions {
            if total <= max_bytes {
                break;
            }
            let size = dir_size(&dir);
            std::fs::remove_dir_all(&dir).ok();
            total = total.saturating_sub(size);
        }
        Ok(total)
    }

    /// 清空全部暂存（应用退出时调用）。
    pub fn clear_all(&self) -> Result<()> {
        for (dir, _) in self.sessions()? {
            std::fs::remove_dir_all(&dir).ok();
        }
        Ok(())
    }

    pub fn total_size(&self) -> u64 {
        self.sessions().map(|list| list.iter().map(|(d, _)| dir_size(d)).sum()).unwrap_or(0)
    }

    fn sessions(&self) -> Result<Vec<(PathBuf, SystemTime)>> {
        let mut out = Vec::new();
        if !self.root.exists() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let modified =
                entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((entry.path(), modified));
        }
        Ok(out)
    }
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                total += dir_size(&path);
            } else if let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_archive::{ArchiveFormat, CompressOptions, collect_files, create_writer};

    fn build_zip(dir: &Path) -> PathBuf {
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"alpha").unwrap();
        std::fs::write(src.join("sub/b.txt"), b"beta").unwrap();

        let archive = dir.join("t.zip");
        let files = collect_files(&[src]).unwrap();
        let opts = CompressOptions {
            format: ArchiveFormat::Zip,
            level: 6,
            password: None,
            volume_size: None,
        };
        let mut writer = create_writer(&archive, &opts).unwrap();
        for f in &files {
            if f.is_dir {
                writer.add_dir(&f.abs, &f.rel).unwrap();
            } else {
                writer.add_file(&f.abs, &f.rel).unwrap();
            }
        }
        writer.finish().unwrap();
        archive
    }

    #[test]
    fn stages_single_file() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = build_zip(tmp.path());
        let staging = ClipStaging::with_root(tmp.path().join("clip")).unwrap();

        let paths = staging.stage(&archive, &[PathBuf::from("src/a.txt")], None).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].is_file());
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"alpha");
    }

    #[test]
    fn stages_directory_with_children() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = build_zip(tmp.path());
        let staging = ClipStaging::with_root(tmp.path().join("clip")).unwrap();

        let paths = staging.stage(&archive, &[PathBuf::from("src")], None).unwrap();
        assert!(paths.len() >= 2, "目录应带出子项：{paths:?}");
        assert!(paths.iter().any(|p| p.ends_with("a.txt")));
        assert!(paths.iter().any(|p| p.ends_with("b.txt")));
    }

    #[test]
    fn cleanup_removes_expired_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = build_zip(tmp.path());
        let staging = ClipStaging::with_root(tmp.path().join("clip")).unwrap();

        staging.stage(&archive, &[PathBuf::from("src/a.txt")], None).unwrap();
        assert_eq!(staging.cleanup_older_than(Duration::from_secs(3600)).unwrap(), 0);
        // 任何正年龄都视为过期
        let removed = staging.cleanup_older_than(Duration::from_secs(0)).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(staging.total_size(), 0);
    }

    #[test]
    fn quota_evicts_oldest() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = build_zip(tmp.path());
        let staging = ClipStaging::with_root(tmp.path().join("clip")).unwrap();

        staging.stage(&archive, &[PathBuf::from("src/a.txt")], None).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        staging.stage(&archive, &[PathBuf::from("src/sub/b.txt")], None).unwrap();
        assert_eq!(staging.sessions().unwrap().len(), 2);

        // 配额设为 0，全部淘汰
        staging.enforce_quota(0).unwrap();
        assert_eq!(staging.sessions().unwrap().len(), 0);
    }
}
