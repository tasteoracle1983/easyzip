//! Windows HKCU 右键菜单注册（修正 v1.0 的 \shell 路径缺失与 %1 多选问题）。

#[cfg(windows)]
mod registry;

#[cfg(windows)]
pub use registry::{is_classic_menu_enabled, register, set_classic_menu, unregister};

#[cfg(not(windows))]
pub fn register(_exe: &std::path::Path) -> anyhow::Result<()> {
    anyhow::bail!("右键菜单仅支持 Windows")
}

#[cfg(not(windows))]
pub fn unregister() -> anyhow::Result<()> {
    anyhow::bail!("右键菜单仅支持 Windows")
}

#[cfg(not(windows))]
pub fn is_classic_menu_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_classic_menu(_enabled: bool) -> anyhow::Result<()> {
    anyhow::bail!("右键菜单仅支持 Windows")
}

/// Win11 经典右键菜单开关：向该 CLSID 写入空的 InprocServer32 项可让
/// Explorer 回退到经典菜单，使普通注册表动词出现在一级菜单。
pub const CLASSIC_MENU_KEY: &str =
    "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32";

/// 所有注册的 HKCU 路径（集中管理，保证 register/unregister 对齐）。
pub const VERB_PATHS: &[&str] = &[
    // 归档文件：打开 + 三种解压。压缩动词由 MSIX 一级菜单独家提供。
    "Software\\Classes\\.zip\\shell\\EasyZip.Open",
    "Software\\Classes\\.7z\\shell\\EasyZip.Open",
    "Software\\Classes\\.zip\\shell\\EasyZip.ExtractDialog",
    "Software\\Classes\\.7z\\shell\\EasyZip.ExtractDialog",
    "Software\\Classes\\.zip\\shell\\EasyZip.ExtractToFolder",
    "Software\\Classes\\.7z\\shell\\EasyZip.ExtractToFolder",
    "Software\\Classes\\.zip\\shell\\EasyZip.ExtractHere",
    "Software\\Classes\\.7z\\shell\\EasyZip.ExtractHere",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_paths_include_shell() {
        for p in VERB_PATHS {
            assert!(p.contains("\\shell\\"), "路径缺少 shell 层级：{p}");
        }
    }

    #[test]
    fn archive_verbs_registered_for_both_formats() {
        for ext in ["zip", "7z"] {
            for verb in ["Open", "ExtractDialog", "ExtractToFolder", "ExtractHere"] {
                let expected = format!("Software\\Classes\\.{ext}\\shell\\EasyZip.{verb}");
                assert!(VERB_PATHS.contains(&expected.as_str()), "缺少 {expected}");
            }
        }
    }
}
