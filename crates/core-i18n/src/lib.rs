//! Rust 侧中英文案表：CLI 输出、GUI 后端通知、右键动词标签共用。
//!
//! 设计：
//! - `Lang` + 静态目录 `t(lang, key)`；占位符 `{name}` 由 `tf` 替换。
//! - 全局语言（`set_lang`/`lang`）：CLI 启动时按系统 locale 探测，
//!   GUI 启动/设置变更时按 settings.json 的 `lang` 设置。
//! - 右键动词在注册时按系统 locale 选标签（install-time 决定，非运行时）。

use std::sync::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    ZhCn,
    EnUs,
}

impl Lang {
    /// 从 BCP-47 / locale 代码解析（"zh"、"zh-CN"、"en_US"…），未知回退 EnUs。
    pub fn from_code(s: &str) -> Self {
        let s = s.replace('_', "-").to_ascii_lowercase();
        if s.starts_with("zh") { Lang::ZhCn } else { Lang::EnUs }
    }

    /// 探测系统 UI 语言。探测失败回退 ZhCn（主要用户群）。
    pub fn detect_system() -> Self {
        sys_locale::get_locale().map(|l| Lang::from_code(&l)).unwrap_or(Lang::ZhCn)
    }
}

static LANG: RwLock<Option<Lang>> = RwLock::new(None);

/// 设置全局语言（None = 重置为系统探测）。
pub fn set_lang(lang: Option<Lang>) {
    let value = lang.unwrap_or_else(Lang::detect_system);
    *LANG.write().unwrap_or_else(|p| p.into_inner()) = Some(value);
}

/// 当前全局语言（未设置时探测系统）。
pub fn lang() -> Lang {
    LANG.read().unwrap_or_else(|p| p.into_inner()).unwrap_or_else(Lang::detect_system)
}

/// 取当前全局语言的文案。
pub fn tr(key: &'static str) -> &'static str {
    t(lang(), key)
}

/// 取当前全局语言的文案并替换 `{name}` 占位符。
pub fn trf(key: &'static str, args: &[(&str, &str)]) -> String {
    tf(lang(), key, args)
}

/// 按语言取文案并替换 `{name}` 占位符。
pub fn tf(lang: Lang, key: &'static str, args: &[(&str, &str)]) -> String {
    let mut s = t(lang, key).to_string();
    for (name, value) in args {
        s = s.replace(&format!("{{{name}}}"), value);
    }
    s
}

/// 静态目录。查不到返回 key 本身（便于发现漏配）。
pub fn t(lang: Lang, key: &'static str) -> &'static str {
    match (lang, key) {
        // —— 通用 ——
        (Lang::ZhCn, "app.name") => "EasyZip",
        (Lang::EnUs, "app.name") => "EasyZip",
        (Lang::ZhCn, "err.only_windows") => "仅支持 Windows",
        (Lang::EnUs, "err.only_windows") => "Windows only",
        (Lang::ZhCn, "err.unknown") => "未知错误",
        (Lang::EnUs, "err.unknown") => "Unknown error",
        (Lang::ZhCn, "task.cancelled") => "操作已取消",
        (Lang::EnUs, "task.cancelled") => "Operation cancelled",

        // —— CLI：进度与退出 ——
        (Lang::ZhCn, "cli.progress") => "进度 {pct}%  {done}/{total}  {speed}/s  剩余 {eta}",
        (Lang::EnUs, "cli.progress") => "Progress {pct}%  {done}/{total}  {speed}/s  ETA {eta}",
        (Lang::ZhCn, "cli.progress_final") => {
            "进度 {pct}%  {done}/{total}  {speed}/s  用时 {elapsed}s"
        }
        (Lang::EnUs, "cli.progress_final") => {
            "Progress {pct}%  {done}/{total}  {speed}/s  took {elapsed}s"
        }
        (Lang::ZhCn, "cli.forced_exit") => "已强制退出",
        (Lang::EnUs, "cli.forced_exit") => "Force exited",
        (Lang::ZhCn, "cli.cancel_signal") => "收到取消信号，正在清理…（再按一次 Ctrl+C 强制退出）",
        (Lang::EnUs, "cli.cancel_signal") => {
            "Cancel received, cleaning up… (press Ctrl+C again to force quit)"
        }

        // —— CLI：压缩 ——
        (Lang::ZhCn, "cli.created") => "已创建：{dest}",
        (Lang::EnUs, "cli.created") => "Created: {dest}",
        (Lang::ZhCn, "cli.created_entries") => "已创建：{dest}（{n} 个条目）",
        (Lang::EnUs, "cli.created_entries") => "Created: {dest} ({n} entries)",
        (Lang::ZhCn, "cli.created_volumes") => "已创建：{dest} 共 {n} 卷（每卷 {size}）",
        (Lang::EnUs, "cli.created_volumes") => "Created: {dest} — {n} volume(s) ({size} each)",
        (Lang::ZhCn, "cli.err.no_files") => "没有可压缩的文件",
        (Lang::EnUs, "cli.err.no_files") => "No files to compress",
        (Lang::ZhCn, "cli.err.not_dir") => "不是有效目录：{p}",
        (Lang::EnUs, "cli.err.not_dir") => "Not a valid directory: {p}",
        (Lang::ZhCn, "cli.err.dir_empty") => "目录中没有可压缩的内容：{p}",
        (Lang::EnUs, "cli.err.dir_empty") => "Nothing to compress in directory: {p}",
        (Lang::ZhCn, "cli.err.no_dir_name") => "无法取得目录名：{p}",
        (Lang::EnUs, "cli.err.no_dir_name") => "Cannot get directory name: {p}",
        (Lang::ZhCn, "cli.err.unsupported_format") => "不支持的格式：{f}（可选 zip / 7z / zst）",
        (Lang::EnUs, "cli.err.unsupported_format") => "Unsupported format: {f} (zip / 7z / zst)",
        (Lang::ZhCn, "cli.err.volume_only_7z") => "分卷压缩仅支持 7z 格式（当前 {f}）",
        (Lang::EnUs, "cli.err.volume_only_7z") => {
            "Volumes are only supported for 7z (current: {f})"
        }
        (Lang::ZhCn, "cli.err.compress_failed") => "压缩为 {f} 失败：{err}",
        (Lang::EnUs, "cli.err.compress_failed") => "Failed to compress as {f}: {err}",
        (Lang::ZhCn, "cli.err.compress_here_failed") => "压缩当前目录为 {f} 失败：{err}",
        (Lang::EnUs, "cli.err.compress_here_failed") => {
            "Failed to compress directory as {f}: {err}"
        }
        (Lang::ZhCn, "cli.msgbox.title") => "EasyZip 压缩失败",
        (Lang::EnUs, "cli.msgbox.title") => "EasyZip compression failed",

        // —— CLI：解压 / 列表 ——
        (Lang::ZhCn, "cli.extract_done") => "解压完成：{dest}",
        (Lang::EnUs, "cli.extract_done") => "Extracted to: {dest}",
        (Lang::ZhCn, "cli.total_bytes") => "总字节：{size}",
        (Lang::EnUs, "cli.total_bytes") => "Total bytes: {size}",
        (Lang::ZhCn, "cli.list_footer") => "{n} 个条目，共 {size}",
        (Lang::EnUs, "cli.list_footer") => "{n} entries, {size} total",

        // —— CLI：剪贴板 ——
        (Lang::ZhCn, "cli.copied_clipboard") => "已复制 {n} 个文件到剪贴板",
        (Lang::EnUs, "cli.copied_clipboard") => "Copied {n} file(s) to the clipboard",
        (Lang::ZhCn, "cli.staging_dir") => "暂存目录：{p}",
        (Lang::EnUs, "cli.staging_dir") => "Staging directory: {p}",
        (Lang::ZhCn, "cli.more_files") => "… 其余 {n} 个",
        (Lang::EnUs, "cli.more_files") => "… and {n} more",
        (Lang::ZhCn, "cli.clip_count") => "剪贴板文件数：{n}",
        (Lang::EnUs, "cli.clip_count") => "Clipboard file count: {n}",
        (Lang::ZhCn, "cli.clean_done") => "清理完成：删除 {n} 个过期暂存，占用 {a} → {b}",
        (Lang::EnUs, "cli.clean_done") => "Cleanup done: removed {n} expired items, {a} → {b}",

        // —— CLI：模式与注册 ——
        (Lang::ZhCn, "cli.err.launch_gui") => "无法启动 {p}",
        (Lang::EnUs, "cli.err.launch_gui") => "Failed to launch {p}",
        (Lang::ZhCn, "cli.gui_not_found") => {
            "未找到 EasyZip GUI（easyzip-gui.exe 或 EasyZip.exe）。请先构建：cargo build --release -p easyzip-gui --features custom-protocol"
        }
        (Lang::EnUs, "cli.gui_not_found") => {
            "EasyZip GUI not found (easyzip-gui.exe or EasyZip.exe). Build first: cargo build --release -p easyzip-gui --features custom-protocol"
        }
        (Lang::ZhCn, "cli.verbs_registered") => "右键菜单已注册：{p}",
        (Lang::EnUs, "cli.verbs_registered") => "Context menu registered: {p}",
        (Lang::ZhCn, "cli.verbs_removed") => "右键菜单已移除",
        (Lang::EnUs, "cli.verbs_removed") => "Context menu removed",

        // —— 右键动词标签（注册时按系统 locale 选择）——
        (Lang::ZhCn, "verb.open") => "用 EasyZip 打开(&O)",
        (Lang::EnUs, "verb.open") => "Open with EasyZip (&O)",
        (Lang::ZhCn, "verb.extract_dialog") => "解压文件(&A)…",
        (Lang::EnUs, "verb.extract_dialog") => "Extract files (&A)…",
        (Lang::ZhCn, "verb.extract_to_folder") => "解压到「归档名」文件夹(&T)",
        (Lang::EnUs, "verb.extract_to_folder") => "Extract to \"<archive>\" folder (&T)",
        (Lang::ZhCn, "verb.extract_here") => "解压到当前文件夹(&X)",
        (Lang::EnUs, "verb.extract_here") => "Extract here (&X)",
        (Lang::ZhCn, "verb.progid_desc") => "EasyZip 归档文件",
        (Lang::EnUs, "verb.progid_desc") => "EasyZip Archive",

        // —— GUI 后端：托盘 ——
        (Lang::ZhCn, "hotkey.title") => "EasyZip 快捷键",
        (Lang::EnUs, "hotkey.title") => "EasyZip Shortcut",
        (Lang::ZhCn, "tray.open") => "打开 EasyZip",
        (Lang::EnUs, "tray.open") => "Open EasyZip",
        (Lang::ZhCn, "tray.quit") => "退出 EasyZip",
        (Lang::EnUs, "tray.quit") => "Quit EasyZip",
        (Lang::ZhCn, "tray.tooltip") => "EasyZip — {hotkey} 就地压缩/解压",
        (Lang::EnUs, "tray.tooltip") => "EasyZip — compress/extract in place with {hotkey}",

        // —— GUI 后端：任务通知 ——
        (Lang::ZhCn, "notify.compress_start") => "EasyZip 开始压缩",
        (Lang::EnUs, "notify.compress_start") => "EasyZip — Compressing",
        (Lang::ZhCn, "notify.extract_start") => "EasyZip 开始解压",
        (Lang::EnUs, "notify.extract_start") => "EasyZip — Extracting",
        (Lang::ZhCn, "notify.compress_done") => "EasyZip 压缩完成",
        (Lang::EnUs, "notify.compress_done") => "EasyZip — Compression complete",
        (Lang::ZhCn, "notify.compress_failed") => "EasyZip 压缩失败",
        (Lang::EnUs, "notify.compress_failed") => "EasyZip — Compression failed",
        (Lang::ZhCn, "notify.extract_done") => "EasyZip 解压完成",
        (Lang::EnUs, "notify.extract_done") => "EasyZip — Extraction complete",
        (Lang::ZhCn, "notify.extract_result") => "EasyZip 解压结果",
        (Lang::EnUs, "notify.extract_result") => "EasyZip — Extraction result",
        (Lang::ZhCn, "notify.extract_done_batch") => "{n} 个压缩包已就地解压（原目录）",
        (Lang::EnUs, "notify.extract_done_batch") => "{n} archive(s) extracted in place",
        (Lang::ZhCn, "notify.encrypted_title") => "EasyZip：压缩包已加密",
        (Lang::EnUs, "notify.encrypted_title") => "EasyZip: Archive is encrypted",
        (Lang::ZhCn, "notify.encrypted_body") => {
            "点击任务栏图标打开 EasyZip，打开压缩包后输入密码解压"
        }
        (Lang::EnUs, "notify.encrypted_body") => {
            "Open EasyZip from the taskbar, open the archive, and enter its password to extract"
        }
        (Lang::ZhCn, "notify.hotkey_no_files") => {
            "剪贴板里没有文件：先在资源管理器选中文件按 Ctrl+C 复制，再按 {hotkey}。"
        }
        (Lang::EnUs, "notify.hotkey_no_files") => {
            "No files in the clipboard: select files in Explorer, press Ctrl+C, then {hotkey}."
        }
        (Lang::ZhCn, "notify.generated_in_place") => "{name}（{kind}）已生成在原目录",
        (Lang::EnUs, "notify.generated_in_place") => {
            "{name} ({kind}) created in the original directory"
        }
        (Lang::ZhCn, "notify.files_to") => "{n} 个文件 → {dest}",
        (Lang::EnUs, "notify.files_to") => "{n} file(s) → {dest}",
        (Lang::ZhCn, "notify.batch_result") => "{ok} 个成功，{failed} 个失败：{err}",
        (Lang::EnUs, "notify.batch_result") => "{ok} succeeded, {failed} failed: {err}",
        (Lang::ZhCn, "task.compress_to") => "压缩 → {dest}",
        (Lang::EnUs, "task.compress_to") => "Compress → {dest}",
        (Lang::ZhCn, "task.extract_name") => "解压 {name}",
        (Lang::EnUs, "task.extract_name") => "Extract {name}",
        (Lang::ZhCn, "task.encrypted_tag") => "加密",
        (Lang::EnUs, "task.encrypted_tag") => "Encrypted",
        (Lang::ZhCn, "task.password_tag") => "密码",
        (Lang::EnUs, "task.password_tag") => "Password",
        (Lang::ZhCn, "task.no_matching") => "没有匹配的条目可解压",
        (Lang::EnUs, "task.no_matching") => "No matching entries to extract",
        (Lang::ZhCn, "task.no_usable_files") => "解压后没有可用文件",
        (Lang::EnUs, "task.no_usable_files") => "No usable files after extraction",
        (Lang::ZhCn, "task.extract") => "解压",
        (Lang::EnUs, "task.extract") => "Extract",
        (Lang::ZhCn, "task.windows_only") => "仅支持 Windows",
        (Lang::EnUs, "task.windows_only") => "Windows only",
        (Lang::ZhCn, "task.place_failed") => "解压落位失败：{err}",
        (Lang::EnUs, "task.place_failed") => "Failed to place extracted files: {err}",
        (Lang::ZhCn, "task.convert") => "转换 {name}",
        (Lang::EnUs, "task.convert") => "Converting {name}",
        (Lang::ZhCn, "task.hash") => "校验 {name}",
        (Lang::EnUs, "task.hash") => "Hashing {name}",
        (Lang::ZhCn, "task.elapsed") => "用时 {t}s",
        (Lang::EnUs, "task.elapsed") => "took {t}s",

        // —— GUI 后端：预览 / 高保真 ——
        (Lang::ZhCn, "preview.unavailable") => "预览文件不可用",
        (Lang::EnUs, "preview.unavailable") => "Preview file unavailable",
        (Lang::ZhCn, "preview.stale") => "预览源文件已失效，请重新打开预览",
        (Lang::EnUs, "preview.stale") => "Preview source is stale; reopen the preview",
        (Lang::ZhCn, "fidelity.no_office") => {
            "本机未检测到 Microsoft Office 或 WPS，无法进行高保真预览"
        }
        (Lang::EnUs, "fidelity.no_office") => {
            "Microsoft Office or WPS not found; high-fidelity preview unavailable"
        }
        (Lang::ZhCn, "fidelity.timeout") => "转换超时（3 分钟），可继续使用快速预览",
        (Lang::EnUs, "fidelity.timeout") => {
            "Conversion timed out (3 min); use the quick preview instead"
        }
        (Lang::ZhCn, "fidelity.busy") => "此文件正在转换中，请稍候",
        (Lang::EnUs, "fidelity.busy") => "This file is already being converted; please wait",
        (Lang::ZhCn, "fidelity.unsupported") => "此格式（.{ext}）暂不支持高保真预览",
        (Lang::EnUs, "fidelity.unsupported") => "High-fidelity preview is not supported for .{ext}",
        (Lang::ZhCn, "fidelity.no_pdf") => "Office 未输出 PDF 文件，可能不兼容此文档",
        (Lang::EnUs, "fidelity.no_pdf") => {
            "Office did not produce a PDF; the document may be incompatible"
        }
        (Lang::ZhCn, "fidelity.convert_failed") => "Office 转换失败：{err}",
        (Lang::EnUs, "fidelity.convert_failed") => "Office conversion failed: {err}",
        (Lang::ZhCn, "fidelity.err.powershell") => "无法启动 PowerShell：{err}",
        (Lang::EnUs, "fidelity.err.powershell") => "Failed to launch PowerShell: {err}",
        (Lang::ZhCn, "fidelity.unknown_err") => "未知错误",
        (Lang::EnUs, "fidelity.unknown_err") => "Unknown error",
        (Lang::ZhCn, "preview.err.no_file_name") => "无法取得文件名：{p}",
        (Lang::EnUs, "preview.err.no_file_name") => "Cannot get file name: {p}",
        (Lang::ZhCn, "quick.protected") => "文件已加密或为旧版二进制 Office 格式，改用高保真预览",
        (Lang::EnUs, "quick.protected") => {
            "File is encrypted or a legacy binary Office file; falling back to high-fidelity"
        }
        (Lang::ZhCn, "quick.toolarge") => "文件过大，已跳过快速解析，改用高保真预览",
        (Lang::EnUs, "quick.toolarge") => {
            "File too large for quick parse; falling back to high-fidelity"
        }
        (Lang::ZhCn, "quick.malformed") => "文件结构异常，改用高保真预览",
        (Lang::EnUs, "quick.malformed") => "Malformed file; falling back to high-fidelity",
        (Lang::ZhCn, "err.gui_launch_failed") => "EasyZip GUI 启动失败",
        (Lang::EnUs, "err.gui_launch_failed") => "EasyZip GUI failed to start",

        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zh_en_lookup() {
        assert_eq!(t(Lang::ZhCn, "cli.created"), "已创建：{dest}");
        assert_eq!(t(Lang::EnUs, "cli.created"), "Created: {dest}");
    }

    #[test]
    fn placeholder_replacement() {
        let s = tf(Lang::EnUs, "cli.list_footer", &[("n", "3"), ("size", "1.2 MB")]);
        assert_eq!(s, "3 entries, 1.2 MB total");
    }

    #[test]
    fn locale_codes() {
        assert_eq!(Lang::from_code("zh-CN"), Lang::ZhCn);
        assert_eq!(Lang::from_code("en_US"), Lang::EnUs);
        assert_eq!(Lang::from_code("fr-FR"), Lang::EnUs);
    }

    #[test]
    fn unknown_key_returns_key() {
        assert_eq!(t(Lang::ZhCn, "no.such.key"), "no.such.key");
    }
}
