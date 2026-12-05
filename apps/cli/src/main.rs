//! EasyZip CLI：右键菜单调用的无界面入口。
//!
//! M1：ZIP 完整读写（含 AES 密码）、目录递归、字节级进度与速度、Ctrl+C 取消。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use core_archive::{
    ArchiveFormat, ByteProgress, CompressOptions, collect_files_excluding, open_reader,
};
use core_clipboard::{ClipStaging, DEFAULT_MAX_AGE, DEFAULT_MAX_BYTES};

#[derive(Parser)]
#[command(name = "easyzip", version, about = "EasyZip - 高性能压缩工具 / Fast archiving tool")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// GUI 模式 / GUI mode
    Gui {
        #[arg(long)]
        open: Option<String>,
        /// 右键"解压文件…"：启动 GUI 后弹出目录选择框解压 / Extract via GUI with folder picker
        #[arg(long)]
        extract: Option<String>,
        /// 右键"添加到压缩文件…"：启动 GUI 并预填待压缩文件 / Compress via GUI with preselected files
        #[arg(long, num_args = 1..)]
        compress: Vec<String>,
    },
    /// CLI 模式：供右键菜单调用 / CLI mode for context menu
    Cli {
        #[command(subcommand)]
        sub: CliSub,
    },
    /// 注册右键菜单（HKCU，无需管理员）/ Register context menu (HKCU, no admin)
    RegisterContextMenu,
    /// 卸载右键菜单 / Unregister context menu
    UnregisterContextMenu,
}

#[derive(Subcommand)]
enum CliSub {
    /// 压缩多个文件/目录到单个归档（%* 多选）/ Compress files or directories into one archive
    Compress {
        #[arg(required = true)]
        paths: Vec<String>,
        /// 输出格式：zip / 7z。省略时按 --output 扩展名推断，默认 zip
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        password: Option<String>,
        #[arg(long, default_value = "6")]
        level: i64,
        #[arg(long)]
        output: Option<String>,
        /// 分卷大小（仅 7z）：如 100m、1g、500k 或字节数 / Volume size (7z only), e.g. 100m
        #[arg(long)]
        volume: Option<String>,
        /// 排除 glob 模式（可多次）：如 --exclude node_modules --exclude "*.log"
        /// Exclude glob patterns (repeatable)
        #[arg(long = "exclude")]
        excludes: Vec<String>,
    },
    /// 压缩指定目录为 <目录名>.zip（空白处右键）/ Compress a directory to <name>.zip
    CompressHere {
        path: String,
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        password: Option<String>,
        /// 排除 glob 模式（可多次）/ Exclude glob patterns (repeatable)
        #[arg(long = "exclude")]
        excludes: Vec<String>,
    },
    /// 解压归档 / Extract an archive
    Extract {
        path: String,
        #[arg(long)]
        dest: Option<String>,
        /// 解压到归档所在文件夹（右键"解压到当前文件夹"）/ Extract into the archive's folder
        #[arg(long)]
        here: bool,
        #[arg(long)]
        password: Option<String>,
    },
    /// 列出归档条目 / List archive entries
    List {
        path: String,
        #[arg(long)]
        password: Option<String>,
    },
    /// 从归档复制条目的真实文件到剪贴板 / Copy entries as real files to the clipboard
    CopyFrom {
        path: String,
        #[arg(required = true)]
        entries: Vec<String>,
        #[arg(long)]
        password: Option<String>,
    },
    /// 计算文件 SHA-256 / Compute file SHA-256
    Hash {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// 归档格式转换 / Convert archive to another format
    Convert {
        /// 源归档 / Source archive
        path: String,
        /// 目标格式：zip / 7z / zst
        #[arg(long)]
        format: String,
        #[arg(long)]
        password: Option<String>,
        /// 排除 glob 模式（可多次）/ Exclude glob patterns (repeatable)
        #[arg(long = "exclude")]
        excludes: Vec<String>,
    },
    /// 清理过期的剪贴板暂存文件 / Clean expired clipboard staging files
    CleanClip,
    /// 诊断：打印剪贴板当前的文件列表 / Print files currently in the clipboard
    ClipInfo,
}

fn parse_format(s: &str) -> Result<ArchiveFormat> {
    match s {
        "zip" => Ok(ArchiveFormat::Zip),
        "7z" => Ok(ArchiveFormat::SevenZ),
        "zst" | "zstd" => Ok(ArchiveFormat::Zstd),
        other => anyhow::bail!(core_i18n::trf("cli.err.unsupported_format", &[("f", other)])),
    }
}

/// 决定输出格式：显式 `--format` 优先，其次看 `--output` 扩展名，最后默认 zip。
fn resolve_format(format: Option<&str>, output: Option<&str>) -> Result<ArchiveFormat> {
    if let Some(f) = format {
        return parse_format(f);
    }
    if let Some(out) = output
        && let Some(ext) = Path::new(out).extension().and_then(|e| e.to_str())
    {
        if ext.eq_ignore_ascii_case("7z") {
            return Ok(ArchiveFormat::SevenZ);
        }
        if ext.eq_ignore_ascii_case("zst") {
            return Ok(ArchiveFormat::Zstd);
        }
    }
    Ok(ArchiveFormat::Zip)
}

/// 人类可读的字节大小。
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} {}", UNITS[0]) } else { format!("{value:.1} {}", UNITS[unit]) }
}

/// 进度行：百分比 + 速度 + 剩余时间，覆盖同一行。
fn render_progress(done: u64, total: u64, start: Instant, final_line: bool) {
    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    let speed = done as f64 / elapsed;
    let pct = if total == 0 { 100.0 } else { (done as f64 / total as f64 * 100.0).min(100.0) };
    let eta = if speed > 1.0 && total > done {
        let remain = (total - done) as f64 / speed;
        format!("{remain:.0}s")
    } else {
        "--".to_string()
    };

    if final_line {
        eprintln!(
            "{}",
            core_i18n::trf(
                "cli.progress_final",
                &[
                    ("pct", format!("{pct:5.1}").as_str()),
                    ("done", human_bytes(done).as_str()),
                    ("total", human_bytes(total).as_str()),
                    ("speed", human_bytes(speed as u64).as_str()),
                    ("elapsed", format!("{elapsed:.1}").as_str()),
                ]
            )
        );
    } else {
        eprint!(
            "\r{}      ",
            core_i18n::trf(
                "cli.progress",
                &[
                    ("pct", format!("{pct:5.1}").as_str()),
                    ("done", human_bytes(done).as_str()),
                    ("total", human_bytes(total).as_str()),
                    ("speed", human_bytes(speed as u64).as_str()),
                    ("eta", eta.as_str()),
                ]
            )
        );
    }
}

/// 节流：每 100ms 更新一次。
///
/// 进度回调是 `Fn + Send + Sync`（归档库可能在多线程里调用），用 `Mutex` 做内部可变。
struct Throttle {
    last: std::sync::Mutex<Instant>,
}

impl Throttle {
    fn new() -> Self {
        Self { last: std::sync::Mutex::new(Instant::now()) }
    }

    fn ready(&self) -> bool {
        let mut last = match self.last.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if last.elapsed() >= Duration::from_millis(100) {
            *last = Instant::now();
            true
        } else {
            false
        }
    }
}

/// 把字节回调接到节流后的进度渲染上（压缩时使用）。
fn make_byte_progress(throttle: Arc<Throttle>, total: u64, start: Instant) -> ByteProgress {
    Arc::new(move |done: u64| {
        if throttle.ready() {
            render_progress(done, total, start, false);
        }
    })
}

fn install_cancel_handler(flag: Arc<AtomicBool>) {
    let _ = ctrlc::set_handler(move || {
        if flag.swap(true, Ordering::SeqCst) {
            eprintln!("\n{}", core_i18n::tr("cli.forced_exit"));
            std::process::exit(130);
        }
        eprintln!("\n{}", core_i18n::tr("cli.cancel_signal"));
    });
}

/// 右键菜单场景的诊断日志：记录每次 cli compress 的调用与结果。
#[cfg(windows)]
fn menu_log(line: &str) {
    use std::io::Write;
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(local).join("EasyZip");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) =
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join("menu-compress.log"))
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "{ts} {line}");
    }
}

#[cfg(not(windows))]
fn menu_log(_line: &str) {}

/// 右键菜单是无窗口运行的，失败时弹窗让用户看到原因。
#[cfg(windows)]
fn menu_error_box(msg: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    let text: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    let cap: Vec<u16> =
        core_i18n::tr("cli.msgbox.title").encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(0, text.as_ptr(), cap.as_ptr(), 0x10);
    }
}

#[cfg(not(windows))]
fn menu_error_box(msg: &str) {
    eprintln!("{msg}");
}

/// 压缩成功后在资源管理器中打开产物所在目录并选中它，给出可见反馈。
#[cfg(windows)]
fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,{}", path.to_string_lossy());
    let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
}

#[cfg(not(windows))]
fn reveal_in_explorer(_path: &Path) {}

fn cmd_compress(
    paths: Vec<String>,
    format: Option<&str>,
    password: Option<String>,
    level: i64,
    output: Option<String>,
    volume: Option<String>,
    excludes: &[String],
) -> Result<()> {
    menu_log(&format!(
        "compress start paths={} format={:?} output={:?} volume={:?}",
        paths.len(),
        format,
        output,
        volume
    ));
    let fmt = resolve_format(format, output.as_deref())?;
    let volume_size = match &volume {
        Some(s) => Some(core_archive::parse_volume_size(s)?),
        None => None,
    };
    if volume_size.is_some() && fmt != ArchiveFormat::SevenZ {
        anyhow::bail!(core_i18n::trf("cli.err.volume_only_7z", &[("f", fmt.extension())]));
    }
    let inputs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let files = collect_files_excluding(&inputs, excludes)?;
    if files.is_empty() {
        anyhow::bail!(core_i18n::tr("cli.err.no_files"));
    }
    let total: u64 = files.iter().map(|f| f.size).sum();

    let dest = output.map(PathBuf::from).unwrap_or_else(|| {
        // 与菜单标题「添加到「<主名>.zip」」一致：放在第一个条目所在目录，
        // 用第一个条目的主名（不含扩展名）命名。
        let first = &inputs[0];
        let dir = first.parent().unwrap_or_else(|| Path::new("."));
        let base = first
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "archive".to_string());
        dir.join(format!("{base}.{}", fmt.extension()))
    });
    menu_log(&format!("  dest={}", dest.display()));

    let options = CompressOptions { format: fmt, level, password, volume_size };
    let start = Instant::now();
    let throttle = Arc::new(Throttle::new());
    let progress = make_byte_progress(Arc::clone(&throttle), total, start);
    core_archive::create_archive_from_files(
        &dest,
        &options,
        &files,
        Some(progress),
        &std::sync::atomic::AtomicBool::new(false),
    )?;
    render_progress(total, total, start, true);

    if volume_size.is_some() {
        // 分卷模式：统计 <dest名>.NNN 卷数
        let prefix = format!("{}.", dest.file_name().unwrap_or_default().to_string_lossy());
        // 相对路径（如 "voltest.7z"）的 parent() 是空串，read_dir("") 会失败 → 必须回退 "."
        let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_path_buf());
        let count = std::fs::read_dir(dir.unwrap_or_else(|| PathBuf::from(".")))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| {
                        let n = e.file_name().to_string_lossy().to_string();
                        n.len() > prefix.len()
                            && n.starts_with(&prefix)
                            && n[prefix.len()..].bytes().all(|c| c.is_ascii_digit())
                    })
                    .count()
            })
            .unwrap_or(0);
        println!(
            "{}",
            core_i18n::trf(
                "cli.created_volumes",
                &[
                    ("dest", dest.display().to_string().as_str()),
                    ("n", count.to_string().as_str()),
                    ("size", volume.unwrap().as_str())
                ]
            )
        );
    } else {
        println!(
            "{}",
            core_i18n::trf(
                "cli.created_entries",
                &[
                    ("dest", dest.display().to_string().as_str()),
                    ("n", files.len().to_string().as_str())
                ]
            )
        );
    }
    menu_log(&format!("  OK entries={} dest={}", files.len(), dest.display()));
    // 右键菜单无窗口，主动打开资源管理器并选中产物，让用户看到结果
    reveal_in_explorer(&dest);
    Ok(())
}

fn cmd_compress_here(
    path: &str,
    format: Option<&str>,
    password: Option<String>,
    excludes: &[String],
) -> Result<()> {
    let dir = PathBuf::from(path);
    if !dir.is_dir() {
        anyhow::bail!(core_i18n::trf(
            "cli.err.not_dir",
            &[("p", dir.display().to_string().as_str())]
        ));
    }
    let fmt = resolve_format(format, None)?;
    let name = dir
        .file_name()
        .with_context(|| {
            core_i18n::trf("cli.err.no_dir_name", &[("p", dir.display().to_string().as_str())])
        })?
        .to_string_lossy()
        .to_string();
    let dest =
        dir.parent().unwrap_or_else(|| Path::new(".")).join(format!("{name}.{}", fmt.extension()));

    let files = collect_files_excluding(std::slice::from_ref(&dir), excludes)?;
    if files.is_empty() {
        anyhow::bail!(core_i18n::trf(
            "cli.err.dir_empty",
            &[("p", dir.display().to_string().as_str())]
        ));
    }
    let total: u64 = files.iter().map(|f| f.size).sum();
    let options = CompressOptions { format: fmt, level: 6, password, volume_size: None };
    let start = Instant::now();
    let throttle = Arc::new(Throttle::new());
    let progress = make_byte_progress(Arc::clone(&throttle), total, start);
    core_archive::create_archive_from_files(
        &dest,
        &options,
        &files,
        Some(progress),
        &std::sync::atomic::AtomicBool::new(false),
    )?;
    render_progress(total, total, start, true);
    println!("{}", core_i18n::trf("cli.created", &[("dest", dest.display().to_string().as_str())]));
    Ok(())
}

fn cmd_extract(
    path: &str,
    dest: Option<String>,
    here: bool,
    password: Option<String>,
) -> Result<()> {
    let archive = PathBuf::from(path);
    let mut reader = open_reader(&archive, password.as_deref())?;

    let dest = dest.map(PathBuf::from).unwrap_or_else(|| {
        let parent = archive.parent().unwrap_or_else(|| Path::new("."));
        if here {
            // "解压到当前文件夹"：不建子目录，直接解压到归档所在目录
            parent.to_path_buf()
        } else {
            // 默认：解压到 <归档名> 文件夹
            let stem = archive
                .file_stem()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "extracted".to_string());
            parent.join(stem)
        }
    });

    let total: u64 = reader.entries().iter().map(|e| e.size).sum();
    let cancel = Arc::new(AtomicBool::new(false));
    install_cancel_handler(Arc::clone(&cancel));

    let start = Instant::now();
    let throttle = Throttle::new();
    reader.extract_all(
        &dest,
        cancel,
        Box::new(move |done, total| {
            if throttle.ready() || done == total {
                render_progress(done, total, start, done == total);
            }
        }),
    )?;

    println!(
        "{}",
        core_i18n::trf("cli.extract_done", &[("dest", dest.display().to_string().as_str())])
    );
    println!("{}", core_i18n::trf("cli.total_bytes", &[("size", human_bytes(total).as_str())]));
    Ok(())
}

fn cmd_list(path: &str, password: Option<String>) -> Result<()> {
    let reader = open_reader(Path::new(path), password.as_deref())?;
    let entries = reader.entries();
    let total: u64 = entries.iter().map(|e| e.size).sum();
    for entry in &entries {
        println!(
            "{}\t{:>12}\t{}",
            if entry.is_dir { "D" } else { "F" },
            entry.size,
            entry.relative_path.display()
        );
    }
    println!(
        "{}",
        core_i18n::trf(
            "cli.list_footer",
            &[("n", entries.len().to_string().as_str()), ("size", human_bytes(total).as_str())]
        )
    );
    Ok(())
}

fn cmd_copy_from(path: &str, entries: Vec<String>, password: Option<String>) -> Result<()> {
    let archive = PathBuf::from(path);
    let staging = ClipStaging::new()?;
    let rels: Vec<PathBuf> = entries.into_iter().map(PathBuf::from).collect();

    // 先清过期与超额，避免暂存目录无限增长
    let _ = staging.cleanup_older_than(DEFAULT_MAX_AGE);
    let _ = staging.enforce_quota(DEFAULT_MAX_BYTES);

    let staged = staging.stage(&archive, &rels, password.as_deref())?;
    core_clipboard::copy_files_to_clipboard(&staged)?;

    println!(
        "{}",
        core_i18n::trf("cli.copied_clipboard", &[("n", staged.len().to_string().as_str())])
    );
    println!(
        "{}",
        core_i18n::trf("cli.staging_dir", &[("p", staging.root().display().to_string().as_str())])
    );
    for p in staged.iter().take(5) {
        println!("  {}", p.display());
    }
    if staged.len() > 5 {
        println!(
            "  {}",
            core_i18n::trf("cli.more_files", &[("n", (staged.len() - 5).to_string().as_str())])
        );
    }
    Ok(())
}

fn cmd_clip_info() -> Result<()> {
    let files = core_clipboard::read_files_from_clipboard()?;
    println!("{}", core_i18n::trf("cli.clip_count", &[("n", files.len().to_string().as_str())]));
    for f in &files {
        println!("  {}  exists={}", f.display(), f.exists());
    }
    Ok(())
}

fn cmd_clean_clip() -> Result<()> {
    let staging = ClipStaging::new()?;
    let before = staging.total_size();
    let removed = staging.cleanup_older_than(DEFAULT_MAX_AGE)?;
    let after = staging.total_size();
    println!(
        "{}",
        core_i18n::trf(
            "cli.clean_done",
            &[
                ("n", removed.to_string().as_str()),
                ("a", human_bytes(before).as_str()),
                ("b", human_bytes(after).as_str()),
            ]
        )
    );
    Ok(())
}

/// 计算文件 SHA-256，输出 `<hash>  <path>`（与 sha256sum 格式兼容）。
fn cmd_hash(paths: Vec<String>) -> Result<()> {
    use sha2::Digest as _;
    use std::io::Read as _;
    for p in &paths {
        let path = PathBuf::from(p);
        if !path.is_file() {
            anyhow::bail!(core_i18n::trf(
                "cli.err.not_dir",
                &[("p", path.display().to_string().as_str())]
            ));
        }
        let mut file = std::io::BufReader::new(std::fs::File::open(&path)?);
        let mut hasher = sha2::Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let digest = hasher.finalize();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        println!("{hex}  {}", path.display());
    }
    Ok(())
}

fn main() -> Result<()> {
    // 语言：EASYZIP_LANG 显式指定 > 系统 locale
    if let Ok(l) = std::env::var("EASYZIP_LANG") {
        core_i18n::set_lang(Some(core_i18n::Lang::from_code(&l)));
    } else {
        core_i18n::set_lang(None);
    }

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    match cli.command {
        Cmd::Gui { open, extract, compress } => {
            // 右键"用 EasyZip 打开"会调用 `gui --open "<file>"`：
            // 这里转交给同目录的 easyzip-gui.exe，避免 CLI 自己弹不存在的界面。
            let exe_dir = std::env::current_exe()?
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let gui = ["easyzip-gui.exe", "EasyZip.exe"]
                .iter()
                .map(|n| exe_dir.join(n))
                .find(|p| p.is_file());
            if let Some(gui) = &gui {
                let mut cmd = std::process::Command::new(gui);
                if let Some(path) = &open {
                    cmd.arg("--open").arg(path);
                }
                if let Some(path) = &extract {
                    cmd.arg("--extract").arg(path);
                }
                if !compress.is_empty() {
                    cmd.arg("--compress");
                    for path in &compress {
                        cmd.arg(path);
                    }
                }
                cmd.spawn().with_context(|| {
                    core_i18n::trf(
                        "cli.err.launch_gui",
                        &[("p", gui.display().to_string().as_str())],
                    )
                })?;
                Ok(())
            } else {
                println!("{}", core_i18n::tr("cli.gui_not_found"));
                Ok(())
            }
        }
        Cmd::RegisterContextMenu => {
            let exe = std::env::current_exe()?;
            core_context::register(&exe)?;
            println!(
                "{}",
                core_i18n::trf(
                    "cli.verbs_registered",
                    &[("p", exe.display().to_string().as_str())]
                )
            );
            Ok(())
        }
        Cmd::UnregisterContextMenu => {
            core_context::unregister()?;
            println!("{}", core_i18n::tr("cli.verbs_removed"));
            Ok(())
        }
        Cmd::Cli { sub } => match sub {
            CliSub::Compress { paths, format, password, level, output, volume, excludes } => {
                let fmt = format.clone().unwrap_or_else(|| "zip".to_string());
                match cmd_compress(
                    paths,
                    format.as_deref(),
                    password,
                    level,
                    output,
                    volume,
                    &excludes,
                ) {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        let msg = core_i18n::trf(
                            "cli.err.compress_failed",
                            &[("f", fmt.as_str()), ("err", e.to_string().as_str())],
                        );
                        menu_log(&format!("  ERROR {msg}"));
                        menu_error_box(&msg);
                        Err(e)
                    }
                }
            }
            CliSub::CompressHere { path, format, password, excludes } => {
                let fmt = format.clone().unwrap_or_else(|| "zip".to_string());
                match cmd_compress_here(&path, format.as_deref(), password, &excludes) {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        let msg = core_i18n::trf(
                            "cli.err.compress_here_failed",
                            &[("f", fmt.as_str()), ("err", e.to_string().as_str())],
                        );
                        menu_log(&format!("  ERROR {msg}"));
                        menu_error_box(&msg);
                        Err(e)
                    }
                }
            }
            CliSub::Extract { path, dest, here, password } => {
                cmd_extract(&path, dest, here, password)
            }
            CliSub::List { path, password } => cmd_list(&path, password),
            CliSub::CopyFrom { path, entries, password } => cmd_copy_from(&path, entries, password),
            CliSub::Hash { paths } => cmd_hash(paths),
            CliSub::Convert { path, format, password, excludes } => {
                cmd_convert(&path, &format, password, &excludes)
            }
            CliSub::CleanClip => cmd_clean_clip(),
            CliSub::ClipInfo => cmd_clip_info(),
        },
    }
}

/// 归档格式转换：核心层 convert_archive（临时目录展开 → 重收集 → 写入）。
fn cmd_convert(
    path: &str,
    format: &str,
    password: Option<String>,
    excludes: &[String],
) -> Result<()> {
    let fmt = parse_format(format)?;
    let src = PathBuf::from(path);
    if !src.is_file() {
        anyhow::bail!(core_i18n::trf(
            "cli.err.not_dir",
            &[("p", src.display().to_string().as_str())]
        ));
    }
    // zst 目标固定 tar-in-zstd 布局，命名与 GUI 规则一致：a.zip → a.tar.zst
    let dest = if fmt.extension() == "zst" {
        src.with_extension("tar.zst")
    } else {
        src.with_extension(fmt.extension())
    };
    if dest == src {
        anyhow::bail!(core_i18n::trf("cli.err.unsupported_format", &[("f", fmt.extension())]));
    }

    let _total = core_archive::convert_archive(
        &src,
        &dest,
        &CompressOptions { format: fmt, level: 6, password: None, volume_size: None },
        password.as_deref(),
        excludes,
        None,
    )?;

    println!("{}", core_i18n::trf("cli.created", &[("dest", dest.display().to_string().as_str())]));
    Ok(())
}
