//! 归档解压安全边界：路径穿越（Zip Slip）与符号链接防护。
//!
//! 所有解压入口在写文件前必须经过 `safe_join`，不得直接使用归档条目的名字拼接路径。
//! 这一层是 sevenz-rust2 CVE-2026-61725 修复之外的第二道防线。

use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SecurityError {
    #[error("归档条目名包含绝对路径组件：{0}")]
    AbsolutePath(String),
    #[error("归档条目名包含父目录穿越（..）：{0}")]
    ParentTraversal(String),
    #[error("归档条目名包含盘符或前缀组件：{0}")]
    Prefix(String),
    #[error("归档条目名包含 NUL 字节")]
    NulByte,
    #[error("目标路径逃逸出解压根目录：{0}")]
    EscapedRoot(String),
}

/// 将归档条目名安全地拼接到解压根目录。
///
/// 拒绝：绝对路径、`..`、盘符前缀、NUL 字节。
/// 接受：普通组件与 `.`（会被忽略）。
pub fn safe_join(root: &Path, entry_name: &str) -> Result<PathBuf, SecurityError> {
    if entry_name.contains('\0') {
        return Err(SecurityError::NulByte);
    }

    let entry = Path::new(entry_name);
    let mut out = root.to_path_buf();

    for component in entry.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(SecurityError::ParentTraversal(entry_name.to_owned()));
            }
            Component::RootDir | Component::Prefix(_) => {
                let kind = if matches!(component, Component::RootDir) {
                    SecurityError::AbsolutePath(entry_name.to_owned())
                } else {
                    SecurityError::Prefix(entry_name.to_owned())
                };
                return Err(kind);
            }
        }
    }

    Ok(out)
}

/// 校验已经拼好的路径是否仍在根目录内（防御符号链接与规范化后的逃逸）。
///
/// 注意：此函数做**词法**校验，不解析符号链接；调用方在 Windows 上还应
/// 在创建文件前检查父目录不是 reparse point。
pub fn ensure_within(root: &Path, candidate: &Path) -> Result<(), SecurityError> {
    let a = lexically_normal(root);
    let b = lexically_normal(candidate);
    if b.starts_with(&a) {
        Ok(())
    } else {
        Err(SecurityError::EscapedRoot(candidate.display().to_string()))
    }
}

/// 纯词法路径规范化（等价 std::path 的 normalize，不访问文件系统）。
fn lexically_normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_relative_paths() {
        let root = Path::new("C:/out");
        assert_eq!(safe_join(root, "dir/a.txt").unwrap(), PathBuf::from("C:/out/dir/a.txt"));
        assert_eq!(safe_join(root, "./a.txt").unwrap(), PathBuf::from("C:/out/a.txt"));
    }

    #[test]
    fn rejects_parent_traversal() {
        let root = Path::new("C:/out");
        assert_eq!(
            safe_join(root, "../evil.txt"),
            Err(SecurityError::ParentTraversal("../evil.txt".into()))
        );
        assert_eq!(
            safe_join(root, "a/../../evil.txt"),
            Err(SecurityError::ParentTraversal("a/../../evil.txt".into()))
        );
    }

    #[test]
    fn rejects_absolute_and_prefix() {
        let root = Path::new("C:/out");
        assert!(matches!(safe_join(root, "/etc/passwd"), Err(SecurityError::AbsolutePath(_))));
        assert!(matches!(
            safe_join(root, "C:/Windows/System32/evil.dll"),
            Err(SecurityError::Prefix(_))
        ));
    }

    #[test]
    fn rejects_nul() {
        assert_eq!(safe_join(Path::new("/out"), "a\0b"), Err(SecurityError::NulByte));
    }

    #[test]
    fn ensure_within_detects_escape() {
        assert!(ensure_within(Path::new("C:/out"), Path::new("C:/out/a.txt")).is_ok());
        assert!(ensure_within(Path::new("C:/out"), Path::new("C:/evil/a.txt")).is_err());
    }
}
