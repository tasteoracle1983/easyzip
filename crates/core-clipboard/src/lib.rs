//! Windows 文件剪贴板（一期方案 A）。
//!
//! 流程：把选中条目解压到 `%LOCALAPPDATA%\EasyZip\clip\<id>`，
//! 再用 `CF_HDROP` 把这些**真实路径**写入剪贴板。
//!
//! 事实：`SetClipboardData(CF_HDROP, 非NULL hGlobal)` 成功后所有权归系统，
//! 源进程退出后剪贴板内容依然有效；需要保活的是**临时文件**，不是句柄。

#[cfg(windows)]
mod hdrop;
mod staging;

#[cfg(windows)]
pub use hdrop::{copy_files_to_clipboard, read_files_from_clipboard};

#[cfg(not(windows))]
pub fn read_files_from_clipboard() -> anyhow::Result<Vec<std::path::PathBuf>> {
    anyhow::bail!("文件剪贴板仅支持 Windows")
}

#[cfg(not(windows))]
pub fn copy_files_to_clipboard(_files: &[std::path::PathBuf]) -> anyhow::Result<()> {
    anyhow::bail!("文件剪贴板仅支持 Windows")
}

pub use staging::{ClipStaging, DEFAULT_MAX_AGE, DEFAULT_MAX_BYTES};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_compiles() {
        // 平台相关实现在 hdrop.rs 中验证，暂存逻辑见 staging.rs
    }
}
