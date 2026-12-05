//! HKCU 注册表实现（无需管理员权限）。

use std::path::{Path, PathBuf};

use anyhow::Result;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::{CLASSIC_MENU_KEY, VERB_PATHS};

/// ProgID：让 EasyZip 出现在"打开方式"列表并带图标。
const PROG_ID: &str = "EasyZip.Archive";

/// 解析图标来源：CLI exe 无图标资源，优先用同目录的 GUI exe。
/// `easyzip-gui.exe` 内含 Tauri 打包的 icon.ico（实测 2 个图标资源）。
fn resolve_icon(cli: &Path) -> String {
    let src = find_gui(cli).unwrap_or_else(|| cli.to_path_buf());
    format!("{},0", src.to_string_lossy())
}

/// 查找同目录的 GUI exe：cargo 直编产物是 `easyzip-gui.exe`，
/// tauri 打包器产物是 `EasyZip.exe`（取 productName），两者都兼容。
fn find_gui(cli: &Path) -> Option<PathBuf> {
    for name in ["easyzip-gui.exe", "EasyZip.exe"] {
        let p = cli.with_file_name(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// 注册 ProgID + OpenWithProgids，使 EasyZip 出现在"打开方式"列表且带图标。
fn register_progid(cli: &Path, icon: &str, open_cmd: &str, desc: &str) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let classes = hkcu.open_subkey("Software\\Classes")?;

    let (prog, _) = classes.create_subkey(PROG_ID)?;
    prog.set_value("", &desc)?;
    // 关键：DefaultIcon 必须是子键，其默认值为 "path,0"。
    // 之前写成 prog 下的命名值，导致资源管理器/打开方式显示通用图标。
    let (default_icon, _) = prog.create_subkey("DefaultIcon")?;
    default_icon.set_value("", &icon)?;
    // "打开方式"列表的图标取自 command 指向的 exe。CLI exe 无图标资源，
    // 因此用有图标的 GUI exe 直接打开（GUI 支持 --open 参数）。
    let gui_exe = find_gui(cli).unwrap_or_else(|| cli.to_path_buf());
    let open_target_is_gui = gui_exe.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.eq_ignore_ascii_case("easyzip-gui.exe") || n.eq_ignore_ascii_case("EasyZip.exe")
    });
    let progid_open = if open_target_is_gui {
        format!("\"{}\" --open \"%1\"", gui_exe.to_string_lossy())
    } else {
        open_cmd.to_string()
    };
    let (open, _) = prog.create_subkey("shell\\open\\command")?;
    open.set_value("", &progid_open)?;

    for ext in ["zip", "7z", "rar"] {
        let (owp, _) = classes.create_subkey(format!(".{ext}\\OpenWithProgids"))?;
        // REG_DWORD 0 表示"可选关联"，不抢默认打开方式
        owp.set_value(PROG_ID, &0u32)?;
    }

    // 刷新 Shell 图标缓存，让新图标立即出现在资源管理器与"打开方式"列表
    refresh_shell_icons();
    Ok(())
}

/// 通知 Shell 关联变更并刷新图标缓存。
#[cfg(windows)]
fn refresh_shell_icons() {
    unsafe extern "system" {
        fn SHChangeNotify(
            event: i32,
            flags: u32,
            item1: *const std::ffi::c_void,
            item2: *const std::ffi::c_void,
        );
    }
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) }
}

#[cfg(not(windows))]
fn refresh_shell_icons() {}

/// 注册一个 shell 动词。`position` 控制排序，`separator_before` 在其上方加分隔线。
fn set_verb(
    parent_path: &str,
    verb: &str,
    label: &str,
    command: &str,
    icon: &str,
    position: Option<&str>,
    separator_before: bool,
) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let parent = hkcu.create_subkey(parent_path)?.0;
    let (key, _) = parent.create_subkey(verb)?;
    key.set_value("", &label)?;
    key.set_value("MUIVerb", &label)?;
    key.set_value("Icon", &icon)?;
    if let Some(pos) = position {
        key.set_value("Position", &pos)?;
    }
    if separator_before {
        key.set_value("SeparatorBefore", &"")?;
    }
    let (cmd, _) = key.create_subkey("command")?;
    cmd.set_value("", &command)?;
    Ok(())
}

/// 从当前可执行文件解析出随安装包一起分发的 CLI 路径。
///
/// 开发时调用方传的是 `target/debug/easyzip.exe`，直接用即可；
/// 发布后 GUI 会传 `easyzip-gui.exe`，此时必须改用同目录的 `easyzip.exe`，
/// 否则右键菜单会指向一个会被卸载/移动的路径。
fn resolve_cli(exe: &Path) -> PathBuf {
    let is_gui = exe.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.eq_ignore_ascii_case("easyzip-gui.exe") || n.eq_ignore_ascii_case("EasyZip.exe")
    });
    if is_gui {
        let sibling = exe.with_file_name("easyzip.exe");
        if sibling.is_file() {
            return sibling;
        }
    }
    exe.to_path_buf()
}

pub fn register(exe: &Path) -> Result<()> {
    let exe = resolve_cli(exe);
    let exe_str = exe.to_string_lossy().to_string();
    let icon = resolve_icon(&exe);
    // 动词标签按系统 UI 语言选择（注册时机一次性决定，菜单刷新即生效）
    let lang = core_i18n::Lang::detect_system();
    let label = |key| core_i18n::t(lang, key);
    // 压缩动词由 MSIX 包的一级菜单独家提供；传统注册表只在"显示更多选项"里
    // 重复出现，且无法按文件类型过滤（会在 zip 上错误显示），故不再注册。

    // —— 归档文件的四个动词（对齐 WinRAR 的右键布局）——
    // 用 EasyZip 打开 → 启动 GUI 浏览
    let open = format!("\"{exe_str}\" gui --open \"%1\"");
    // 解压文件(A)… → 启动 GUI 并弹目录选择框
    let extract_dialog = format!("\"{exe_str}\" gui --extract \"%1\"");
    // 解压到「归档名」文件夹 → 默认行为
    let extract_folder = format!("\"{exe_str}\" cli extract \"%1\"");
    // 解压到当前文件夹 → --here
    let extract_here = format!("\"{exe_str}\" cli extract \"%1\" --here");

    // 归档文件的四个动词，注册到 .zip / .7z / .rar（RAR 只读，无压缩动词）
    for ext in ["zip", "7z", "rar"] {
        let parent = format!("Software\\Classes\\.{ext}\\shell");
        // 归档专属动词放最上方，模拟 WinRAR 的菜单顺序
        set_verb(&parent, "EasyZip.Open", label("verb.open"), &open, &icon, Some("Top"), false)?;
        set_verb(
            &parent,
            "EasyZip.ExtractDialog",
            label("verb.extract_dialog"),
            &extract_dialog,
            &icon,
            Some("Top"),
            false,
        )?;
        set_verb(
            &parent,
            "EasyZip.ExtractToFolder",
            label("verb.extract_to_folder"),
            &extract_folder,
            &icon,
            Some("Top"),
            false,
        )?;
        set_verb(
            &parent,
            "EasyZip.ExtractHere",
            label("verb.extract_here"),
            &extract_here,
            &icon,
            Some("Top"),
            false,
        )?;
    }

    // "打开方式"列表：ProgID + 图标
    register_progid(&exe, &icon, &open, label("verb.progid_desc"))?;

    Ok(())
}

pub fn unregister() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for path in VERB_PATHS {
        let _ = hkcu.delete_subkey_all(path);
    }
    // 清理 ProgID 与"打开方式"列表项
    let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\{PROG_ID}"));
    if let Ok(classes) = hkcu.open_subkey("Software\\Classes") {
        for ext in ["zip", "7z", "rar"] {
            if let Ok(owp) = classes.open_subkey(format!(".{ext}\\OpenWithProgids")) {
                let _ = owp.delete_value(PROG_ID);
            }
        }
    }
    Ok(())
}

/// 是否启用了 Win11 经典右键菜单（HKCU CLSID 掩码）。
pub fn is_classic_menu_enabled() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey(CLASSIC_MENU_KEY).is_ok()
}

/// 切换 Win11 经典右键菜单。
///
/// Win11 现代右键菜单只接受带包身份的 IExplorerCommand COM，纯注册表动词
/// 必然落到"显示更多选项"。写入这个 HKCU CLSID 掩码可让 Explorer 回退到
/// 经典菜单，EasyZip 的动词就能直接出现在一级菜单。无需管理员权限。
/// 注意：部分新版 Win11（25H2/26H2）已屏蔽此法；且需重启 Explorer 生效。
pub fn set_classic_menu(enabled: bool) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let (_, _) = hkcu.create_subkey(CLASSIC_MENU_KEY)?;
    } else {
        // 只删除这个 CLSID 项，不碰其他注册表
        let parent = hkcu.open_subkey("Software\\Classes\\CLSID")?;
        let _ = parent.delete_subkey_all("{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}");
    }
    Ok(())
}
