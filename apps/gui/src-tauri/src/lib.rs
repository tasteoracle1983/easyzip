//! Tauri 2 应用层：归档浏览、压缩/解压任务、进度事件、右键菜单与剪贴板。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, State, Theme, WindowEvent};
use tauri_plugin_notification::NotificationExt;

use core_archive::{
    ArchiveFormat, CompressOptions, ModifyRequest, collect_files, modify_archive, open_reader,
};

#[derive(Debug, Serialize, Clone)]
pub struct TaskUpdate {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub done: u64,
    pub total: u64,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ArchiveView {
    pub path: String,
    pub name: String,
    pub entries: Vec<EntryView>,
    pub total_size: u64,
    pub encrypted: bool,
}

#[derive(Debug, Serialize)]
pub struct EntryView {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub compressed_size: u64,
    pub mtime: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CompressRequest {
    pub paths: Vec<String>,
    pub output: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default = "default_level")]
    pub level: i64,
    /// zip / 7z；省略时按输出扩展名推断
    #[serde(default)]
    pub format: Option<String>,
    /// 分卷大小（字节，仅 7z）；省略/None = 不分卷
    #[serde(default)]
    pub volume_size: Option<u64>,
    /// 排除规则（glob，匹配相对路径或文件名；目录命中整棵剪掉）
    #[serde(default)]
    pub excludes: Option<Vec<String>>,
}

fn default_level() -> i64 {
    6
}

#[derive(Debug, Deserialize)]
pub struct ExtractRequest {
    pub archive: String,
    pub dest: String,
    #[serde(default)]
    pub password: Option<String>,
}

/// 空格预览的数据载荷。文本直接给字符串；二进制给 data URL。
#[derive(Debug, Serialize)]
pub struct PreviewView {
    /// text | image | video | audio | pdf | office | unsupported
    pub kind: String,
    pub name: String,
    /// kind=text 时的内容（可能截断）
    pub text: Option<String>,
    /// 二进制内容的 data URL
    pub data_url: Option<String>,
    /// 内容是否被截断
    pub truncated: bool,
    /// 文件大小（字节）
    pub size: u64,
    /// 已落盘的预览源文件路径（供高保真转换使用）
    pub staging_path: Option<String>,
}

const PREVIEW_TEXT_MAX: u64 = 4 * 1024 * 1024;

/// 预览协议的进程级随机令牌：URL 必须携带正确 token 才能读取预览缓存，
/// 防止本机其他进程探测 http://preview.localhost。
fn preview_token() -> &'static String {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let mut h1 = std::collections::hash_map::RandomState::new().build_hasher();
        let mut h2 = std::collections::hash_map::RandomState::new().build_hasher();
        h1.write_u128(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        );
        h2.write_u128(std::process::id() as u128);
        format!("{:016x}{:016x}", h1.finish(), h2.finish())
    })
}

/// 预览缓存根目录（与 preview_entry 的 staging 目录一致）
fn preview_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("EasyZip").join("preview"))
        .unwrap_or_else(|| std::env::temp_dir().join("EasyZip").join("preview"))
}

fn preview_mime(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        _ => "application/octet-stream",
    }
}

fn preview_kind(ext: &str) -> &'static str {
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" => "image",
        "mp4" | "m4v" | "webm" | "mov" | "mkv" => "video",
        "mp3" | "wav" | "ogg" | "oga" | "flac" | "m4a" => "audio",
        "pdf" => "pdf",
        "docx" | "xlsx" | "pptx" => "office",
        "ofd" => "ofd",
        "txt" | "md" | "markdown" | "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "json"
        | "jsonc" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "csv" | "log" | "xml"
        | "html" | "htm" | "css" | "scss" | "sh" | "bat" | "ps1" | "c" | "h" | "cpp" | "hpp"
        | "java" | "go" | "sql" | "diff" | "patch" | "env" | "vue" | "svelte" | "kt" | "swift"
        | "rb" | "php" | "lua" | "r" | "gradle" | "properties" | "asm" | "dockerfile" => "text",
        _ => "unsupported",
    }
}

#[tauri::command]
async fn preview_entry(
    archive: String,
    password: Option<String>,
    entry: String,
) -> Result<PreviewView, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<PreviewView, String> {
        let name = Path::new(&entry)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| entry.clone());
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let kind = preview_kind(&ext).to_string();

        let root = std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("EasyZip").join("preview"))
            .unwrap_or_else(|| std::env::temp_dir().join("EasyZip").join("preview"));
        let staging = core_clipboard::ClipStaging::with_root(root).map_err(|e| e.to_string())?;
        let paths = staging
            .stage(Path::new(&archive), &[PathBuf::from(&entry)], password.as_deref())
            .map_err(|e| e.to_string())?;
        let path = paths.into_iter().next().ok_or_else(|| core_i18n::tr("preview.unavailable"))?;
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let staging_path = path.to_string_lossy().to_string();

        if kind == "text" {
            let truncated = size > PREVIEW_TEXT_MAX;
            let bytes = if truncated {
                std::fs::read(&path)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .take(PREVIEW_TEXT_MAX as usize)
                    .collect::<Vec<_>>()
            } else {
                std::fs::read(&path).map_err(|e| e.to_string())?
            };
            let text = String::from_utf8_lossy(&bytes).into_owned();
            return Ok(PreviewView {
                kind,
                name,
                text: Some(text),
                data_url: None,
                truncated,
                size,
                staging_path: Some(staging_path),
            });
        }

        if kind == "unsupported" {
            return Ok(PreviewView {
                kind,
                name,
                text: None,
                data_url: None,
                truncated: false,
                size,
                staging_path: Some(staging_path),
            });
        }

        // 大文件不再限制：预览走自定义协议流式加载，无需整文件进 IPC。
        Ok(PreviewView {
            kind,
            name,
            text: None,
            data_url: Some(preview_url(&path)),
            truncated: false,
            size,
            staging_path: Some(staging_path),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 对路径段做极简 percent-encoding（保留字母数字与 -_.~）
fn urlencoding_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 生成指定预览缓存文件的 preview 协议 URL
fn preview_url(path: &Path) -> String {
    let rel = path
        .strip_prefix(preview_root())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        });
    format!(
        "http://preview.localhost/{}/{}",
        preview_token(),
        rel.split('/').map(urlencoding_encode).collect::<Vec<_>>().join("/")
    )
}

#[derive(Debug, Serialize)]
pub struct FidelityView {
    /// 转换出的 PDF（preview 协议 URL，可直接 fetch）
    pub pdf_url: String,
    /// 本次是否命中缓存
    pub cached: bool,
}

/// 高保真转换的并发防抖：同一缓存 key 同时只允许一个转换。
fn fidelity_inflight() -> &'static Mutex<std::collections::HashSet<String>> {
    static S: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    S.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// 转换脚本版本号：脚本行为变更时 +1，使旧缓存自动失效。
const FIDELITY_CACHE_VERSION: u32 = 3;

/// 按扩展名返回（转换脚本类型, COM ProgID 候选列表）。
/// 优先 MS Office，找不到时依次尝试 WPS 对应组件。
fn fidelity_family(ext: &str) -> Option<(&'static str, &'static str)> {
    match ext {
        "doc" | "docx" => Some(("word", "Word.Application;KWPS.Application;WPS.Application")),
        "xls" | "xlsx" => Some(("excel", "Excel.Application;KET.Application;ET.Application")),
        "ppt" | "pptx" => Some(("ppt", "PowerPoint.Application;KWPP.Application;WPP.Application")),
        _ => None,
    }
}

/// COM 转 PDF 脚本。路径经环境变量传入，避免命令行转义问题。
/// 退出码 3 = 本机没有可用的 Office/WPS 组件。
fn fidelity_ps_script(family: &str) -> &'static str {
    match family {
        // 注意：Word 导出后进程常自行崩溃，Quit/Close 可能抛 RPC 异常——
        // 全部吞掉，成功与否由 Rust 侧检查 PDF 是否产出。
        "word" => {
            r#"
$ErrorActionPreference = 'Stop'
$app = $null
foreach ($p in ($env:EZ_PROGIDS -split ';')) { try { $app = New-Object -ComObject $p; break } catch {} }
if (-not $app) { [Environment]::Exit(3) }
try {
  $app.DisplayAlerts = 0
  $doc = $app.Documents.Open($env:EZ_SRC, $false, $true)
  $doc.ExportAsFixedFormat($env:EZ_DST, 17)
  $doc.Close($false)
} catch {}
try { $app.Quit() } catch {}
"#
        }
        // Excel：横向纸张 + 适应一页宽（Zoom=false 后 FitToPagesWide 才生效），
        // 否则宽表会被分页切成多段竖条，第一页只见前三列。
        "excel" => {
            r#"
$ErrorActionPreference = 'Stop'
$app = $null
foreach ($p in ($env:EZ_PROGIDS -split ';')) { try { $app = New-Object -ComObject $p; break } catch {} }
if (-not $app) { [Environment]::Exit(3) }
try {
  $app.DisplayAlerts = $false
  $wb = $app.Workbooks.Open($env:EZ_SRC, 0, $true)
  foreach ($ws in @($wb.Worksheets)) {
    if ($ws.Visible -eq -1) {
      $ws.PageSetup.Zoom = $false
      $ws.PageSetup.Orientation = 2
      $ws.PageSetup.FitToPagesWide = 1
      $ws.PageSetup.FitToPagesTall = 0
    }
  }
  $wb.ExportAsFixedFormat(0, $env:EZ_DST, 0, $false, $true)
  $wb.Close($false)
} catch {}
try { $app.Quit() } catch {}
"#
        }
        // PowerPoint 的 ExportAsFixedFormat 枚举参数在 PS COM 晚绑定下无法传裸 int，
        // 改用 SaveAs(dst, 32)（ppSaveAsPDF）。
        "ppt" => {
            r#"
$ErrorActionPreference = 'Stop'
$app = $null
foreach ($p in ($env:EZ_PROGIDS -split ';')) { try { $app = New-Object -ComObject $p; break } catch {} }
if (-not $app) { [Environment]::Exit(3) }
try {
  $pres = $app.Presentations.Open($env:EZ_SRC, $true, $false, $false)
  $pres.SaveAs($env:EZ_DST, 32)
  $pres.Close()
} catch {}
try { $app.Quit() } catch {}
"#
        }
        _ => "",
    }
}

/// Office 高保真预览：调用本机 Office/WPS 把 doc/docx/xls/xlsx/ppt/pptx 精确排版导出成 PDF。
/// 结果缓存在 preview 根目录 fidelity/ 下，key 由 文件名+大小+mtime 派生。
#[tauri::command]
async fn office_fidelity_preview(source: String, name: String) -> Result<FidelityView, String> {
    tauri::async_runtime::spawn_blocking(move || office_fidelity_impl(&source, &name))
        .await
        .map_err(|e| e.to_string())?
}

/// Office 原生秒开预览：对 staging 落盘文件做 Rust 纯解析（docx/xlsx/pptx），
/// 返回结构化 JSON。加密/旧格式/损坏/超限返回 Err，由前端降级到富渲染或高保真层。
#[tauri::command]
async fn quick_office_preview(source: String, name: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "docx" | "xlsx" | "pptx") {
            return Err("quick.unsupported".to_string());
        }
        let path = Path::new(&source);
        if !path.exists() {
            return Err(core_i18n::tr("preview.stale").to_string());
        }
        core_formats::read_office(path, &ext)
            .map(|doc| serde_json::to_value(doc).unwrap_or_default())
            .map_err(|e| match e {
                core_formats::OfficeError::Protected => {
                    core_i18n::tr("quick.protected").to_string()
                }
                core_formats::OfficeError::TooLarge => core_i18n::tr("quick.toolarge").to_string(),
                core_formats::OfficeError::Malformed => {
                    core_i18n::tr("quick.malformed").to_string()
                }
                other => other.to_string(),
            })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn office_fidelity_impl(source: &str, name: &str) -> Result<FidelityView, String> {
    use std::hash::{Hash, Hasher};

    let src = Path::new(source);
    let meta = std::fs::metadata(src).map_err(|_| core_i18n::tr("preview.stale"))?;
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let Some((family, progids)) = fidelity_family(&ext) else {
        return Err(core_i18n::trf("fidelity.unsupported", &[("ext", &ext)]));
    };
    let script = fidelity_ps_script(family);

    // 缓存 key：脚本版本 + 文件名 + 大小 + mtime 秒（脚本行为变更时旧缓存自动失效）
    let mut h = std::collections::hash_map::DefaultHasher::new();
    FIDELITY_CACHE_VERSION.hash(&mut h);
    name.hash(&mut h);
    meta.len().hash(&mut h);
    if let Ok(modified) = meta.modified()
        && let Ok(d) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        d.as_secs().hash(&mut h);
    }
    let key = format!("{:016x}", h.finish());

    let dir = preview_root().join("fidelity");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let pdf = dir.join(format!("{key}.pdf"));
    let tmp = dir.join(format!("{key}.partial.pdf"));

    if pdf.exists() && std::fs::metadata(&pdf).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(FidelityView { pdf_url: preview_url(&pdf), cached: true });
    }

    // 同一文件不允许并发转换
    let mut inflight = fidelity_inflight().lock().unwrap();
    if !inflight.insert(key.clone()) {
        return Err(core_i18n::tr("fidelity.busy").to_string());
    }
    drop(inflight);

    let result = run_fidelity_conversion(script, progids, src, &tmp);
    if result.is_err() {
        // 清理残留的半成品，避免误当缓存
        let _ = std::fs::remove_file(&tmp);
    }
    fidelity_inflight().lock().unwrap().remove(&key);
    result?;
    std::fs::rename(&tmp, &pdf).map_err(|e| e.to_string())?;
    Ok(FidelityView { pdf_url: preview_url(&pdf), cached: false })
}

fn run_fidelity_conversion(
    script: &str,
    progids: &str,
    src: &Path,
    dst: &Path,
) -> Result<(), String> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    // CREATE_NO_WINDOW：后台转换不弹黑色控制台窗口
    #[cfg(windows)]
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut cmd = Command::new("powershell.exe");
    let cmd = cmd
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("EZ_SRC", src)
        .env("EZ_DST", dst)
        .env("EZ_PROGIDS", progids)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    let cmd = cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .spawn()
        .map_err(|e| core_i18n::trf("fidelity.err.powershell", &[("err", &e.to_string())]))?;

    // 转换大文件可能要十几秒，给 3 分钟上限
    let deadline = Instant::now() + Duration::from_secs(180);
    let status;
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => {
                status = Some(s);
                break;
            }
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(core_i18n::tr("fidelity.timeout").to_string());
            }
            None => std::thread::sleep(Duration::from_millis(150)),
        }
    }
    let status = status.expect("循环退出时必有状态");

    if status.code() == Some(3) {
        return Err(core_i18n::tr("fidelity.no_office").to_string());
    }

    // 关键：Word 导出后进程常自行崩溃，PowerShell 退出时会被 COM 清理拖垮
    // （非零退出码 + stderr 为空）。成功与否只看 PDF 是否真的产出。
    let output_ok = std::fs::metadata(dst).map(|m| m.len() > 0).unwrap_or(false);
    if output_ok {
        return Ok(());
    }

    // 真失败：尽量给出可读的原因。stderr 可能是本地编码（GBK），按字节读再 lossy 解码。
    let stderr_bytes = child
        .stderr
        .take()
        .map(|mut s| {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut s, &mut buf);
            buf
        })
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&stderr_bytes);
    let tail = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(&core_i18n::tr("fidelity.unknown_err"))
        .to_string();
    if !status.success() {
        return Err(core_i18n::trf("fidelity.convert_failed", &[("err", &tail)]));
    }
    Err(core_i18n::tr("fidelity.no_pdf").to_string())
}

#[derive(Default)]
pub struct Tasks {
    cancel: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl Tasks {
    fn register(&self, id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.cancel.lock().unwrap().insert(id.to_string(), Arc::clone(&flag));
        flag
    }

    fn finish(&self, id: &str) {
        self.cancel.lock().unwrap().remove(id);
    }

    fn cancel(&self, id: &str) {
        if let Some(flag) = self.cancel.lock().unwrap().get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct RecentFile {
    items: Vec<String>,
}

fn recent_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("recent.json"))
}

fn load_recent(app: &AppHandle) -> Vec<String> {
    let Some(path) = recent_path(app) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<RecentFile>(&text).map(|r| r.items).unwrap_or_default()
}

fn push_recent(app: &AppHandle, archive: &str) {
    let mut items = load_recent(app);
    items.retain(|p| p != archive);
    items.insert(0, archive.to_string());
    items.truncate(8);
    if let Some(path) = recent_path(app)
        && let Ok(text) = serde_json::to_string_pretty(&RecentFile { items })
    {
        let _ = std::fs::write(path, text);
    }
}

fn emit(app: &AppHandle, update: TaskUpdate) {
    sync_taskbar_progress(app, &update);
    let _ = app.emit("task://update", update);
}

/// 120ms 节流的任务进度上报（多阶段回调共用同一个节流时钟）。
fn throttled_task_update(
    app: &AppHandle,
    last: &Mutex<Instant>,
    id: &str,
    title: &str,
    kind: &str,
    done: u64,
    total: u64,
) {
    let mut g = match last.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if g.elapsed() < Duration::from_millis(120) {
        return;
    }
    *g = Instant::now();
    drop(g);
    let _ = app.emit(
        "task://update",
        TaskUpdate {
            id: id.to_string(),
            title: title.to_string(),
            kind: kind.to_string(),
            status: "running".into(),
            done,
            total,
            message: None,
        },
    );
}

/// 打开归档并返回条目清单（不落盘）。
#[tauri::command]
async fn open_archive(
    app: AppHandle,
    path: String,
    password: Option<String>,
) -> Result<ArchiveView, String> {
    let path_clone = path.clone();
    let view = tauri::async_runtime::spawn_blocking(move || -> Result<ArchiveView, String> {
        let archive = PathBuf::from(&path_clone);
        let reader = open_reader(&archive, password.as_deref()).map_err(|e| e.to_string())?;
        let entries = reader
            .entries()
            .into_iter()
            .map(|e| EntryView {
                path: e.relative_path.to_string_lossy().replace('\\', "/"),
                is_dir: e.is_dir,
                size: e.size,
                compressed_size: e.compressed_size,
                mtime: e.mtime,
            })
            .collect::<Vec<_>>();
        let total_size = entries.iter().map(|e| e.size).sum();
        let name = archive
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path_clone.clone());
        Ok(ArchiveView { path: path_clone.clone(), name, entries, total_size, encrypted: false })
    })
    .await
    .map_err(|e| e.to_string())??;

    push_recent(&app, &path);
    Ok(view)
}

#[tauri::command]
fn recent_archives(app: AppHandle) -> Vec<String> {
    load_recent(&app).into_iter().filter(|p| Path::new(p).is_file()).collect()
}

/// 嵌套归档临时目录注册表：跟踪已解出的内层包，返回外层时清理。
#[derive(Clone, Default)]
pub struct NestedTemp(pub Arc<Mutex<Vec<PathBuf>>>);

fn nested_root() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .map(|base| PathBuf::from(base).join("EasyZip").join("nested"))
}

/// 打开归档内部的压缩包（嵌套浏览）：把内层条目解到临时目录后按普通归档打开。
/// 内层包自身加密暂不支持（以无密码打开，解压时报错引导）。
#[tauri::command]
async fn open_nested_archive(
    nested: State<'_, NestedTemp>,
    archive: String,
    entry: String,
    password: Option<String>,
    entry_password: Option<String>,
) -> Result<ArchiveView, String> {
    let outer_name = file_name(&archive);
    let entry_display = entry.rsplit('/').next().unwrap_or(entry.as_str()).to_string();
    let nested = Arc::clone(&nested.0);
    tauri::async_runtime::spawn_blocking(move || -> Result<ArchiveView, String> {
        let outer = PathBuf::from(&archive);
        let mut reader = open_reader(&outer, password.as_deref()).map_err(|e| e.to_string())?;
        let root = nested_root().ok_or_else(|| "无法定位临时目录".to_string())?;
        let dir = root.join(format!("nested-{}", next_id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        reader.extract_one(Path::new(&entry), &dir).map_err(|e| e.to_string())?;
        let inner = dir.join(&entry);
        let inner_reader =
            open_reader(&inner, entry_password.as_deref()).map_err(|e| e.to_string())?;
        let entries = inner_reader
            .entries()
            .into_iter()
            .map(|e| EntryView {
                path: e.relative_path.to_string_lossy().replace('\\', "/"),
                is_dir: e.is_dir,
                size: e.size,
                compressed_size: e.compressed_size,
                mtime: e.mtime,
            })
            .collect::<Vec<_>>();
        let total_size = entries.iter().map(|e| e.size).sum();
        if let Ok(mut g) = nested.lock() {
            g.retain(|p| p.exists());
            g.push(dir);
        }
        Ok(ArchiveView {
            path: inner.to_string_lossy().into_owned(),
            name: format!("{outer_name} ▸ {entry_display}"),
            entries,
            total_size,
            encrypted: false,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 返回外层归档时清理对应内层包的临时目录。
#[tauri::command]
fn cleanup_nested(nested: State<'_, NestedTemp>, path: String) {
    let p = PathBuf::from(&path);
    if let Ok(mut g) = nested.0.lock() {
        g.retain(|dir| {
            if p.starts_with(dir) {
                let _ = std::fs::remove_dir_all(dir);
                false
            } else {
                true
            }
        });
    }
}

#[tauri::command]
fn list_dir(path: String) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(&path).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        out.push(entry.path().to_string_lossy().to_string());
    }
    out.sort();
    Ok(out)
}

/// 启动解压任务，进度通过 `task://update` 推送。
#[tauri::command]
async fn start_extract(
    app: AppHandle,
    tasks: State<'_, Tasks>,
    req: ExtractRequest,
) -> Result<String, String> {
    let id = format!("extract-{}", next_id());
    let flag = tasks.register(&id);
    let app_handle = app.clone();
    let task_id = id.clone();

    emit(
        &app,
        TaskUpdate {
            id: id.clone(),
            title: core_i18n::trf("task.extract_name", &[("name", &file_name(&req.archive))]),
            kind: "extract".into(),
            status: "running".into(),
            done: 0,
            total: 0,
            message: None,
        },
    );

    std::thread::spawn(move || {
        let start = Instant::now();
        let last = std::cell::Cell::new(Instant::now());
        let result = (|| -> anyhow::Result<()> {
            let mut reader = open_reader(Path::new(&req.archive), req.password.as_deref())?;
            let total: u64 = reader.entries().iter().map(|e| e.size).sum();
            let app2 = app_handle.clone();
            let tid = task_id.clone();
            let title = core_i18n::trf("task.extract_name", &[("name", &file_name(&req.archive))]);
            reader.extract_all(
                Path::new(&req.dest),
                flag,
                Box::new(move |done, total| {
                    if last.get().elapsed() >= Duration::from_millis(120) || done == total {
                        last.set(Instant::now());
                        let _ = app2.emit(
                            "task://update",
                            TaskUpdate {
                                id: tid.clone(),
                                title: title.clone(),
                                kind: "extract".into(),
                                status: "running".into(),
                                done,
                                total,
                                message: None,
                            },
                        );
                    }
                }),
            )?;
            let _ = total;
            Ok(())
        })();

        let elapsed = start.elapsed().as_secs_f64();
        match result {
            Ok(()) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title: core_i18n::tr("task.extract").into(),
                    kind: "extract".into(),
                    status: "done".into(),
                    done: 1,
                    total: 1,
                    message: Some(core_i18n::trf(
                        "task.elapsed",
                        &[("t", &format!("{elapsed:.1}"))],
                    )),
                },
            ),
            Err(e) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title: core_i18n::tr("task.extract").into(),
                    kind: "extract".into(),
                    status: "failed".into(),
                    done: 0,
                    total: 1,
                    message: Some(e.to_string()),
                },
            ),
        }
        app_handle.state::<Tasks>().finish(&task_id);
    });

    Ok(id)
}

/// 启动压缩任务。
#[tauri::command]
async fn start_compress(
    app: AppHandle,
    tasks: State<'_, Tasks>,
    req: CompressRequest,
) -> Result<String, String> {
    let id = format!("compress-{}", next_id());
    let flag = tasks.register(&id);
    let app_handle = app.clone();
    let task_id = id.clone();

    emit(
        &app,
        TaskUpdate {
            id: id.clone(),
            title: core_i18n::trf("task.compress_to", &[("dest", &file_name(&req.output))]),
            kind: "compress".into(),
            status: "running".into(),
            done: 0,
            total: 0,
            message: None,
        },
    );

    std::thread::spawn(move || {
        let start = Instant::now();
        let title = core_i18n::trf("task.compress_to", &[("dest", &file_name(&req.output))]);

        let result = (|| -> anyhow::Result<()> {
            let inputs: Vec<PathBuf> = req.paths.iter().map(PathBuf::from).collect();
            let files = core_archive::collect_files_excluding(
                &inputs,
                req.excludes.as_deref().unwrap_or(&[]),
            )?;
            let total: u64 = files.iter().map(|f| f.size).sum();
            let options = CompressOptions {
                format: resolve_format(req.format.as_deref(), Some(&req.output)),
                level: req.level,
                password: req.password.clone(),
                volume_size: req.volume_size,
            };

            // 进度按「已读源字节」上报，交给归档库在压缩过程中回调
            let last = Arc::new(Mutex::new(Instant::now()));
            let progress: core_archive::ByteProgress = {
                let app = app_handle.clone();
                let id = task_id.clone();
                let title = title.clone();
                let last = Arc::clone(&last);
                Arc::new(move |done: u64| {
                    let mut guard = match last.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    if guard.elapsed() < Duration::from_millis(120) {
                        return;
                    }
                    *guard = Instant::now();
                    drop(guard);
                    let _ = app.emit(
                        "task://update",
                        TaskUpdate {
                            id: id.clone(),
                            title: title.clone(),
                            kind: "compress".into(),
                            status: "running".into(),
                            done,
                            total,
                            message: None,
                        },
                    );
                })
            };

            core_archive::create_archive_from_files(
                Path::new(&req.output),
                &options,
                &files,
                Some(progress),
                &flag,
            )?;
            Ok(())
        })();

        let elapsed = start.elapsed().as_secs_f64();
        match result {
            Ok(()) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title: title.clone(),
                    kind: "compress".into(),
                    status: "done".into(),
                    done: 1,
                    total: 1,
                    message: Some(core_i18n::trf(
                        "task.elapsed",
                        &[("t", &format!("{elapsed:.1}"))],
                    )),
                },
            ),
            Err(e) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title,
                    kind: "compress".into(),
                    status: "failed".into(),
                    done: 0,
                    total: 1,
                    message: Some(e.to_string()),
                },
            ),
        }
        app_handle.state::<Tasks>().finish(&task_id);
    });

    Ok(id)
}

#[tauri::command]
fn cancel_task(tasks: State<'_, Tasks>, id: String) {
    tasks.cancel(&id);
}

#[derive(Debug, Deserialize)]
pub struct ConvertRequest {
    pub archive: String,
    /// 目标格式：zip / 7z / zst
    pub format: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default = "default_level")]
    pub level: i64,
}

#[derive(Debug, Serialize)]
pub struct ConvertResult {
    pub dest: String,
    pub size: u64,
}

/// 归档格式互转：临时目录展开 → 重收集 → 写入目标格式。
/// 接入任务中心：转换进度（展开/写入两阶段）实时上报，可取消。
#[tauri::command]
async fn convert_archive(
    app: AppHandle,
    tasks: State<'_, Tasks>,
    req: ConvertRequest,
) -> Result<ConvertResult, String> {
    let id = format!("convert-{}", next_id());
    let flag = tasks.register(&id);
    let app_handle = app.clone();
    let task_id = id.clone();
    let src_name = file_name(&req.archive);

    tauri::async_runtime::spawn_blocking(move || -> Result<ConvertResult, String> {
        let start = Instant::now();
        let title = core_i18n::trf("task.convert", &[("name", src_name.as_str())]);
        emit(
            &app_handle,
            TaskUpdate {
                id: task_id.clone(),
                title: title.clone(),
                kind: "convert".into(),
                status: "running".into(),
                done: 0,
                total: 0,
                message: None,
            },
        );

        let result = (|| -> Result<ConvertResult, String> {
            let fmt = req.format.to_ascii_lowercase();
            let format = resolve_format(Some(&fmt), None);
            if format.is_read_only() {
                return Err(
                    core_i18n::tr("cli.err.unsupported_format").replace("{f}", format.extension())
                );
            }
            let src = Path::new(&req.archive);
            let stem = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".into());
            // zst 目标固定 tar-in-zstd 布局：a.zip → a.tar.zst
            let dest_ext = if fmt == "zst" { "tar.zst" } else { &fmt };
            let dest = unique_path(&src.with_file_name(format!("{stem}.{dest_ext}")));
            let options = CompressOptions {
                format,
                level: req.level,
                password: None, // 目标包不加密；密码只用于打开源包
                volume_size: None,
            };

            // 进度节流：展开阶段与写入阶段共用同一套 120ms 节流
            let last = Arc::new(Mutex::new(Instant::now()));
            let prog = core_archive::ConvertProgress {
                extract: Some(Arc::new({
                    let app2 = app_handle.clone();
                    let tid2 = task_id.clone();
                    let title2 = title.clone();
                    let last = Arc::clone(&last);
                    move |done, total| {
                        throttled_task_update(&app2, &last, &tid2, &title2, "convert", done, total);
                    }
                })),
                write: Some(Arc::new({
                    let app2 = app_handle.clone();
                    let tid2 = task_id.clone();
                    let title2 = title.clone();
                    let last = Arc::clone(&last);
                    move |done| {
                        throttled_task_update(&app2, &last, &tid2, &title2, "convert", done, 0);
                    }
                })),
                cancel: flag,
            };
            let size = core_archive::convert_archive(
                src,
                &dest,
                &options,
                req.password.as_deref(),
                &[],
                Some(&prog),
            )
            .map_err(|e| e.to_string())?;
            Ok(ConvertResult { dest: dest.to_string_lossy().into_owned(), size })
        })();

        let elapsed = start.elapsed().as_secs_f64();
        match &result {
            Ok(_v) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title: title.clone(),
                    kind: "convert".into(),
                    status: "done".into(),
                    done: 1,
                    total: 1,
                    message: Some(core_i18n::trf(
                        "task.elapsed",
                        &[("t", &format!("{elapsed:.1}"))],
                    )),
                },
            ),
            Err(e) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title: title.clone(),
                    kind: "convert".into(),
                    status: "failed".into(),
                    done: 0,
                    total: 1,
                    message: Some(e.clone()),
                },
            ),
        }
        app_handle.state::<Tasks>().finish(&task_id);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 计算文件 SHA-256（64KB 分块流式读取，兼容大文件）。
/// 进度接入任务中心；哈希值仍同步返回给调用方。
#[tauri::command]
async fn archive_sha256(
    app: AppHandle,
    tasks: State<'_, Tasks>,
    path: String,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let id = format!("hash-{}", next_id());
    let _flag = tasks.register(&id);
    let app_handle = app.clone();
    let task_id = id.clone();
    let name = file_name(&path);

    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let start = Instant::now();
        let title = core_i18n::trf("task.hash", &[("name", name.as_str())]);
        let total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        emit(
            &app_handle,
            TaskUpdate {
                id: task_id.clone(),
                title: title.clone(),
                kind: "hash".into(),
                status: "running".into(),
                done: 0,
                total,
                message: None,
            },
        );

        let result = (|| -> Result<String, String> {
            let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 64 * 1024];
            let mut done: u64 = 0;
            let mut last = Instant::now();
            loop {
                let n = std::io::Read::read(&mut f, &mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                done += n as u64;
                if last.elapsed() >= Duration::from_millis(120) {
                    last = Instant::now();
                    let _ = app_handle.emit(
                        "task://update",
                        TaskUpdate {
                            id: task_id.clone(),
                            title: title.clone(),
                            kind: "hash".into(),
                            status: "running".into(),
                            done,
                            total,
                            message: None,
                        },
                    );
                }
            }
            let digest = hasher.finalize();
            Ok(digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
        })();

        let elapsed = start.elapsed().as_secs_f64();
        match &result {
            Ok(_) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title,
                    kind: "hash".into(),
                    status: "done".into(),
                    done: total,
                    total,
                    message: Some(core_i18n::trf(
                        "task.elapsed",
                        &[("t", &format!("{elapsed:.1}"))],
                    )),
                },
            ),
            Err(e) => emit(
                &app_handle,
                TaskUpdate {
                    id: task_id.clone(),
                    title,
                    kind: "hash".into(),
                    status: "failed".into(),
                    done: 0,
                    total: 1,
                    message: Some(e.clone()),
                },
            ),
        }
        app_handle.state::<Tasks>().finish(&task_id);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn reveal_in_explorer(path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path))
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(core_i18n::tr("task.windows_only").into())
    }
}
/// 设置窗口标题栏（非客户区）主题，跟随前端浅色/深色选择。
/// `None` 表示跟随系统。Windows 上 Tauri 会调用 DWM 沉浸式深色模式，
/// 只影响标题栏，不改 WebView 背景（后者曾因 Mica 属性导致白屏）。
#[tauri::command]
fn set_window_theme(window: tauri::Window, mode: String) -> Result<(), String> {
    let theme = match mode.as_str() {
        "dark" => Some(Theme::Dark),
        "light" => Some(Theme::Light),
        _ => None, // system
    };
    window.set_theme(theme).map_err(|e| e.to_string())
}

/// GUI 启动意图：右键菜单以 `--open` 或 `--extract` 启动。
#[derive(Debug, Serialize)]
pub struct LaunchIntent {
    /// `--open <path>`：打开归档浏览
    pub open: Option<String>,
    /// `--extract <path>`：启动后直接进入解压向导（弹目录选择框）
    pub extract: Option<String>,
    /// `--compress <paths...>`：启动后预填待压缩文件，打开压缩向导
    pub compress: Vec<String>,
}

/// 解析 GUI 启动参数为结构化意图（首参裸路径 = 打开归档，Windows 默认打开方式场景）。
fn parse_intent_args(args: &[String]) -> LaunchIntent {
    let mut intent = LaunchIntent { open: None, extract: None, compress: Vec::new() };
    if args.len() > 1 && !args[1].starts_with('-') {
        intent.open = Some(args[1].clone());
    }
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--open" if i + 1 < args.len() => {
                intent.open = Some(args[i + 1].clone());
                i += 2;
            }
            "--extract" if i + 1 < args.len() => {
                intent.extract = Some(args[i + 1].clone());
                i += 2;
            }
            "--compress" => {
                i += 1;
                while i < args.len() && !args[i].starts_with("--") {
                    intent.compress.push(args[i].clone());
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    intent
}

/// 读取 GUI 启动参数（右键"用 EasyZip 打开 / 解压文件 / 添加到压缩文件…"传入）。
#[tauri::command]
fn take_launch_intent() -> LaunchIntent {
    let args: Vec<String> = std::env::args().collect();
    parse_intent_args(&args)
}

// ============================================================
// 设置：常驻后台 / 开机自启 / 拖放行为（持久化到 app_data_dir）
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// 常驻后台：关闭窗口最小化到任务栏，程序继续运行（全局热键始终可用）
    #[serde(default)]
    pub resident: bool,
    /// 全局热键开关：读剪贴板文件列表，就地压缩/解压
    #[serde(default = "default_true")]
    pub hotkey_enabled: bool,
    /// 全局热键组合（如 "Ctrl+Alt+Z"），None = 默认 Ctrl+Alt+Z
    #[serde(default)]
    pub hotkey: Option<String>,
    /// 后端语言（通知/托盘菜单），"zh-CN" / "en-US"；None = 跟随系统
    #[serde(default)]
    pub lang: Option<String>,
    /// 开机自启
    #[serde(default)]
    pub autostart: bool,
    /// 拖放压缩记住的格式（zip / 7z）
    #[serde(default)]
    pub last_format: Option<String>,
    /// 拖放压缩记住的压缩级别（0-9）
    #[serde(default)]
    pub last_level: Option<i64>,
}

fn default_true() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            resident: false,
            hotkey_enabled: true,
            hotkey: None,
            lang: None,
            autostart: false,
            last_format: None,
            last_level: None,
        }
    }
}

/// 当前生效的全局热键字符串（tauri global-shortcut 描述格式，小写）。
pub fn current_hotkey() -> String {
    let s = current_settings().hotkey.unwrap_or_else(|| "Ctrl+Alt+Z".into());
    s.trim().to_ascii_lowercase()
}

/// 展示用热键文本（"Ctrl+Alt+Z"）。
pub fn current_hotkey_display() -> String {
    let s = current_hotkey();
    let mut parts: Vec<String> = s
        .split('+')
        .map(|p| if p.len() == 1 { p.to_uppercase() } else { capitalize_first(p) })
        .collect();
    let key = parts.pop().unwrap_or_default();
    parts.sort_by_key(|m| match m.to_lowercase().as_str() {
        "ctrl" => 0,
        "alt" => 1,
        "shift" => 2,
        _ => 3,
    });
    parts.push(key);
    parts.join("+")
}

fn capitalize_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// 把设置里的语言应用到全局 i18n（None = 跟随系统）。
fn apply_lang_setting(lang: &Option<String>) {
    core_i18n::set_lang(lang.as_deref().map(core_i18n::Lang::from_code));
}

fn settings_lock() -> &'static RwLock<AppSettings> {
    static S: std::sync::OnceLock<RwLock<AppSettings>> = std::sync::OnceLock::new();
    S.get_or_init(|| RwLock::new(AppSettings::default()))
}

fn settings_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("settings.json"))
}

fn load_settings_from_disk(app: &AppHandle) -> AppSettings {
    settings_file(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn persist_settings(app: &AppHandle, s: &AppSettings) {
    if let Some(path) = settings_file(app)
        && let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(s)
    {
        let _ = std::fs::write(&path, json);
    }
}

fn current_settings() -> AppSettings {
    settings_lock().read().unwrap_or_else(|p| p.into_inner()).clone()
}

fn resident_enabled() -> bool {
    current_settings().resident
}

/// 显示并聚焦主窗口（供托盘点击 / 单实例二次启动等场景复用）。
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// 创建系统托盘图标：左键单击显示/收起主窗口，右键菜单含打开与退出。
/// 常驻模式下关闭窗口会隐藏到托盘；非常驻时托盘仅作为快捷入口。
fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{TrayIconBuilder, TrayIconEvent};

    let open = MenuItem::with_id(app, "tray-open", core_i18n::tr("tray.open"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", core_i18n::tr("tray.quit"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;

    TrayIconBuilder::with_id("easyzip-tray")
        .icon(
            app.default_window_icon()
                .cloned()
                .ok_or_else(|| tauri::Error::AssetNotFound("default window icon".into()))?,
        )
        .tooltip(core_i18n::trf("tray.tooltip", &[("hotkey", current_hotkey_display().as_str())]))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-open" => show_main_window(app),
            "tray-quit" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.close();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main")
                    && win.is_visible().unwrap_or(false)
                    && win.is_focused().unwrap_or(false)
                {
                    // 已在前台：左键再次点击则收起到托盘
                    let _ = win.hide();
                } else {
                    show_main_window(app);
                }
            }
        })
        .build(app)?;
    Ok(())
}

#[tauri::command]
fn get_settings() -> AppSettings {
    current_settings()
}

#[tauri::command]
fn set_settings(app: AppHandle, settings: AppSettings) -> Result<(), String> {
    // 开机自启立即生效
    use tauri_plugin_autostart::ManagerExt as _;
    let autolaunch = app.autolaunch();
    let applied = if settings.autostart {
        autolaunch.enable().map_err(|e| e.to_string())
    } else {
        autolaunch.disable().map_err(|e| e.to_string())
    };
    applied?;

    // 全局热键开关立即生效
    let hotkey_changed = current_settings().hotkey_enabled != settings.hotkey_enabled
        || current_settings().hotkey != settings.hotkey;
    if hotkey_changed {
        apply_hotkey_registration(&app, settings.hotkey_enabled);
    }

    // 后端语言立即生效
    apply_lang_setting(&settings.lang);

    persist_settings(&app, &settings);
    *settings_lock().write().unwrap_or_else(|p| p.into_inner()) = settings.clone();
    let _ = app.emit("settings://changed", &settings);
    Ok(())
}

/// 前端视图声明的拖放归属：browse = 浏览归档中（拖放=添加进包），app = 常规。
static DROP_SCOPE: std::sync::OnceLock<Mutex<String>> = std::sync::OnceLock::new();

#[tauri::command]
fn set_drop_scope(scope: String) {
    let lock = DROP_SCOPE.get_or_init(|| Mutex::new("app".into()));
    *lock.lock().unwrap_or_else(|p| p.into_inner()) = scope;
}

fn drop_scope_is_browse() -> bool {
    let guard = DROP_SCOPE
        .get_or_init(|| Mutex::new("app".into()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    *guard == "browse"
}

// ============================================================
// 全局热键 Ctrl+Alt+Z：读剪贴板 CF_HDROP → 就地压缩/解压
// （Windows 禁止直接把文件投掷到任务栏按钮——系统级限制，没有
//   GetDropTargetFromWindow，任务栏无法转发 Drop 到目标窗口；
//   全局热键 + 剪贴板是「无感就地压缩/解压」的可靠通道）
// ============================================================

/// 读取剪贴板中的文件路径列表（资源管理器 Ctrl+C 复制的文件）。
///
/// 铁律：这里绝不能调 DragFinish——GetClipboardData 返回的 HDROP 内存归剪贴板所有，
/// DragFinish 会 GlobalFree 这块共享内存，第一次读取后剪贴板数据即被毁，
/// 之后每次按热键都读出 0 个文件（表现为「第一次成功，后面全不行」）。
#[cfg(windows)]
fn clipboard_file_paths() -> Vec<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    let mut out = Vec::new();
    unsafe {
        // 剪贴板可能被其他程序短暂占用，重试 5 次
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        if !opened {
            return out;
        }
        if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
            let hdrop = HDROP(h.0 as _);
            // 0xFFFFFFFF 表示查询条目总数
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            for i in 0..count {
                let n = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; n + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                out.push(OsString::from_wide(&buf[..n]).into());
            }
            // 不释放、不 DragFinish：剪贴板数据归剪贴板所有，CloseClipboard 即可
        }
        let _ = CloseClipboard();
    }
    out
}

/// 热键动作：剪贴板无文件时通知引导；否则后台线程复用 handle_drop 就地分类执行。
fn handle_hotkey(app: &AppHandle) {
    #[cfg(windows)]
    {
        let paths = clipboard_file_paths();
        if paths.is_empty() {
            desktop_notify(
                app,
                core_i18n::tr("hotkey.title"),
                &core_i18n::trf(
                    "notify.hotkey_no_files",
                    &[("hotkey", current_hotkey_display().as_str())],
                ),
            );
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || handle_drop(&app, paths));
    }
}

/// 按设置注册 / 注销全局热键（默认 Ctrl+Alt+Z，可在设置中自定义）。
fn apply_hotkey_registration(app: &AppHandle, enabled: bool) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt as _;
    let _ = app.global_shortcut().unregister_all();
    if enabled {
        let _ = app.global_shortcut().register(current_hotkey().as_str());
    }
}

// ============================================================
// 任务栏拖放引擎：分类（压缩/解压）→ 后台执行 → toast + 任务栏进度
// ============================================================

// ============================================================
// 原生拖放分类执行：仅服务顶层 OLE 目标（缩略图投掷路径）
// 主页拖放已交还前端，无感压缩/解压主通道是全局热键 Ctrl+Alt+Z
// ============================================================

/// 顶层 OLE drop target 的处理入口。返回 true 表示已接管处理。
fn process_native_drop(app: &AppHandle, paths: &[PathBuf]) -> bool {
    if !resident_enabled() || paths.is_empty() {
        return false;
    }
    // 浏览归档视图（含最小化状态）→ 让给前端"添加进包"，语义与可见时一致
    let main = app.get_webview_window("main");
    let visible = main.as_ref().map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
    if visible && drop_scope_is_browse() {
        return false;
    }
    // 来自任务栏的拖放：恢复窗口让用户看到进度条与结果
    if let Some(w) = main.as_ref()
        && w.is_minimized().unwrap_or(false)
    {
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    let app = app.clone();
    let owned = paths.to_vec();
    std::thread::spawn(move || handle_drop(&app, owned));
    true
}

fn is_archive_file(p: &Path) -> bool {
    // tar 系：兼顾 .tar.gz 这类双扩展名（extension() 只取 gz）
    let name_lower = p
        .file_name()
        .map(|n| n.to_ascii_lowercase().to_string_lossy().into_owned())
        .unwrap_or_default();
    if ["tar.gz", "tar.bz2", "tar.xz", "tar.zst"].iter().any(|e| name_lower.ends_with(e)) {
        return true;
    }
    // 7z 分卷：.7z.001 ... .7z.999
    if name_lower.len() >= 8 {
        let (base, seq) = name_lower.split_at(name_lower.len() - 3);
        if seq.bytes().all(|c| c.is_ascii_digit()) && base.ends_with(".7z.") {
            return true;
        }
    }
    matches!(
        p.extension().map(|e| e.to_ascii_lowercase().to_string_lossy().into_owned()).as_deref(),
        Some("zip")
            | Some("7z")
            | Some("rar")
            | Some("tar")
            | Some("tgz")
            | Some("tbz2")
            | Some("tbz")
            | Some("txz")
            | Some("tzst")
            | Some("zst")
    )
}

/// 顶层窗口 OLE 拖放目标：接收「拖到任务栏图标」的投递。
///
/// WebView2 的拖放目标注册在**子 HWND**（wry EnumChildWindows 注入），而任务栏缩略图
/// 的投递只会落到**顶层窗口**的已注册 drop target 上——不注册就收不到任务栏拖放
/// （表现为拖上去只是恢复窗口，文件被丢弃）。直接拖到可见窗口时命中子 HWND，
/// 仍走 wry 原有管线，本目标不会被触发，因此无双重处理。
#[cfg(windows)]
mod taskbar_drop {
    use super::process_native_drop;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::ptr;
    use std::sync::OnceLock;
    use tauri::{AppHandle, Manager};
    use windows::Win32::Foundation::{HWND, POINTL};
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, IDropTarget, IDropTarget_Impl, RegisterDragDrop,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
    use windows::core::{Ref, implement};

    static APP: OnceLock<AppHandle> = OnceLock::new();

    /// 在主窗口顶层 HWND 上注册 OLE drop target（进程存续期一直有效）。
    pub fn install(app: &AppHandle) {
        let Some(win) = app.get_webview_window("main") else {
            return;
        };
        let Ok(hwnd) = win.hwnd() else {
            return;
        };
        if APP.set(app.clone()).is_err() {
            return;
        }
        let target: IDropTarget = TopDropTarget.into();
        // 注册后故意泄漏 COM 对象：应用全生命周期都要接收任务栏拖放
        if unsafe { RegisterDragDrop(HWND(hwnd.0), &target) }.is_ok() {
            std::mem::forget(target);
        }
    }

    unsafe fn extract_paths(data_obj: &Ref<'_, IDataObject>) -> Vec<PathBuf> {
        unsafe {
            let Some(obj) = data_obj.as_ref() else {
                return Vec::new();
            };
            let fmt = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            let Ok(medium) = obj.GetData(&fmt) else {
                return Vec::new();
            };
            let hdrop = HDROP(medium.u.hGlobal.0 as _);
            // 0xFFFFFFFF 表示查询条目总数
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let n = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; n + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                out.push(OsString::from_wide(&buf[..n]).into());
            }
            DragFinish(hdrop);
            out
        }
    }

    #[implement(IDropTarget)]
    struct TopDropTarget;

    #[allow(non_snake_case)]
    impl IDropTarget_Impl for TopDropTarget_Impl {
        fn DragEnter(
            &self,
            _pDataObj: Ref<'_, IDataObject>,
            _grfKeyState: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdwEffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            unsafe { *pdwEffect = DROPEFFECT_COPY };
            Ok(())
        }

        fn DragOver(
            &self,
            _grfKeyState: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdwEffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            unsafe { *pdwEffect = DROPEFFECT_COPY };
            Ok(())
        }

        fn DragLeave(&self) -> windows::core::Result<()> {
            Ok(())
        }

        fn Drop(
            &self,
            pDataObj: Ref<'_, IDataObject>,
            _grfKeyState: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            _pdwEffect: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            let paths = unsafe { extract_paths(&pDataObj) };
            if paths.is_empty() {
                return Ok(());
            }
            if let Some(app) = APP.get() {
                process_native_drop(app, &paths);
            }
            Ok(())
        }
    }
}

/// 命名冲突：在扩展名前追加 (1) (2) (3)…
fn unique_path(candidate: &Path) -> PathBuf {
    if !candidate.exists() {
        return candidate.to_path_buf();
    }
    let stem = candidate
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    let ext = candidate.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = candidate.parent().unwrap_or(Path::new("."));
    for i in 1u32.. {
        let name =
            if ext.is_empty() { format!("{stem}({i})") } else { format!("{stem}({i}).{ext}") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    unreachable!()
}

fn desktop_notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

fn is_password_error(msg: &str) -> bool {
    msg.contains("加密") || msg.contains("密码") || msg.to_lowercase().contains("password")
}

/// 拖放入口：分类为「解压」或「压缩」并后台执行。
fn handle_drop(app: &AppHandle, paths: Vec<PathBuf>) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists()).collect();
    if paths.is_empty() {
        return;
    }
    // 只考虑同一目录的场景；跨目录时以第一项所在目录为准
    let dir = paths[0].parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let all_archives = paths.iter().all(|p| is_archive_file(p));

    if all_archives {
        let _total = paths.len();
        let mut ok = 0usize;
        let mut failed = 0usize;
        let mut first_err = String::new();
        for p in &paths {
            match extract_drop(app, p, &dir) {
                Ok(()) => ok += 1,
                Err(e) => {
                    failed += 1;
                    if first_err.is_empty() {
                        first_err = e;
                    }
                }
            }
        }
        if failed == 0 {
            desktop_notify(
                app,
                core_i18n::tr("notify.extract_done"),
                &core_i18n::trf("notify.extract_done_batch", &[("n", ok.to_string().as_str())]),
            );
        } else {
            desktop_notify(
                app,
                core_i18n::tr("notify.extract_result"),
                &core_i18n::trf(
                    "notify.batch_result",
                    &[
                        ("ok", ok.to_string().as_str()),
                        ("failed", failed.to_string().as_str()),
                        ("err", first_err.as_str()),
                    ],
                ),
            );
        }
    } else {
        compress_drop(app, &paths, &dir);
    }
}

/// 解压一个拖入的压缩包：根目录判定 → 临时目录解压 → 原子落位。
fn extract_drop(app: &AppHandle, archive: &Path, dir: &Path) -> Result<(), String> {
    let stem = archive
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());

    // 打开归档（加密 7Z 会在这一步失败）
    let mut reader = open_reader(archive, None).map_err(|e| e.to_string())?;
    let entries = reader.entries();

    // 根目录判定：所有条目共享同一个顶层目录（分隔符归一化），且顶层无散文件
    let mut root: Option<String> = None;
    let mut has_root = !entries.is_empty();
    for e in &entries {
        let rel = e.relative_path.to_string_lossy().replace('\\', "/");
        let first = rel.split('/').next().unwrap_or("").trim();
        if first.is_empty() {
            has_root = false;
            break;
        }
        match &root {
            None => root = Some(first.to_string()),
            Some(r) if r.eq_ignore_ascii_case(first) => {}
            _ => {
                has_root = false;
                break;
            }
        }
    }
    if entries.is_empty() {
        has_root = false;
    }

    // 落位策略：有根目录且目标根不存在 → 直接解入当前目录；否则建唯一文件夹
    let staging_root = dir.join(format!(".{}-{}", stem, next_id()));
    let final_target = if has_root {
        let root_dir = dir.join(root.as_deref().unwrap_or(&stem));
        if root_dir.exists() {
            // 根目录已存在（避免合并覆盖）：解到唯一的 <压缩包名> 文件夹
            let _ = std::fs::create_dir_all(&staging_root);
            DropPlacement::Folder(staging_root.clone(), unique_path(&dir.join(&stem)))
        } else {
            DropPlacement::Root(staging_root.clone(), root_dir)
        }
    } else {
        let _ = std::fs::create_dir_all(&staging_root);
        DropPlacement::Folder(staging_root.clone(), unique_path(&dir.join(&stem)))
    };

    let id = format!("extract-{}", next_id());
    let flag = Arc::new(AtomicBool::new(false));
    app.state::<Tasks>().register(&id);
    let app2 = app.clone();
    let tid = id.clone();
    let title =
        core_i18n::trf("task.extract_name", &[("name", &file_name(&archive.to_string_lossy()))]);
    let _ = app.emit(
        "task://update",
        TaskUpdate {
            id: tid.clone(),
            title: title.clone(),
            kind: "extract".into(),
            status: "running".into(),
            done: 0,
            total: 0,
            message: None,
        },
    );
    desktop_notify(
        app,
        core_i18n::tr("notify.extract_start"),
        &file_name(&archive.to_string_lossy()),
    );

    let result = (|| -> anyhow::Result<()> {
        let _total: u64 = entries.iter().map(|e| e.size).sum();
        let last = Mutex::new(Instant::now());
        let app3 = app2.clone();
        let tid3 = tid.clone();
        let title3 = title.clone();
        reader.extract_all(
            match &final_target {
                DropPlacement::Root(s, _) | DropPlacement::Folder(s, _) => s,
            },
            flag.clone(),
            Box::new(move |done, total| {
                let mut g = match last.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if g.elapsed() < Duration::from_millis(120) && done != total {
                    return;
                }
                *g = Instant::now();
                drop(g);
                let _ = app3.emit(
                    "task://update",
                    TaskUpdate {
                        id: tid3.clone(),
                        title: title3.clone(),
                        kind: "extract".into(),
                        status: "running".into(),
                        done,
                        total,
                        message: None,
                    },
                );
            }),
        )?;
        Ok(())
    })();

    let outcome = match result {
        Err(e) if is_password_error(&e.to_string()) => {
            let _ = std::fs::remove_dir_all(staging_path(&final_target));
            app.state::<Tasks>().finish(&id);
            desktop_notify(
                app,
                core_i18n::tr("notify.encrypted_title"),
                core_i18n::tr("notify.encrypted_body"),
            );
            return Err(e.to_string());
        }
        Err(e) => Err(e.to_string()),
        Ok(()) => Ok(()),
    };

    match outcome {
        Err(e) => {
            let _ = std::fs::remove_dir_all(staging_path(&final_target));
            let _ = app.emit(
                "task://update",
                TaskUpdate {
                    id: tid,
                    title,
                    kind: "extract".into(),
                    status: "failed".into(),
                    done: 0,
                    total: 1,
                    message: Some(e.clone()),
                },
            );
            app.state::<Tasks>().finish(&id);
            Err(e)
        }
        Ok(()) => {
            // 原子落位
            let place = match &final_target {
                DropPlacement::Root(s, target) => {
                    // 把 staging 里的根目录逐项移动到目标位置
                    let children = std::fs::read_dir(s).map_err(|e| e.to_string())?;
                    for child in children.flatten() {
                        let _ = std::fs::rename(child.path(), target);
                    }
                    let _ = std::fs::remove_dir(s);
                    Ok(target.clone())
                }
                DropPlacement::Folder(s, target) => {
                    std::fs::rename(s, target).map(|()| target.clone()).map_err(|e| e.to_string())
                }
            };
            app.state::<Tasks>().finish(&id);
            let _ = app.emit(
                "task://update",
                TaskUpdate {
                    id: tid,
                    title,
                    kind: "extract".into(),
                    status: if place.is_ok() { "done" } else { "failed" }.into(),
                    done: 1,
                    total: 1,
                    message: None,
                },
            );
            place
                .map(|_| ())
                .map_err(|e| core_i18n::trf("task.place_failed", &[("err", e.as_str())]))
        }
    }
}

enum DropPlacement {
    /// staging 解压完成后，把其中的根目录移到 target
    Root(PathBuf, PathBuf),
    /// staging 整体重命名为 target
    Folder(PathBuf, PathBuf),
}

fn staging_path(p: &DropPlacement) -> &Path {
    match p {
        DropPlacement::Root(s, _) | DropPlacement::Folder(s, _) => s,
    }
}

/// 拖入普通文件（或混合）→ 就地压缩成新包。
fn compress_drop(app: &AppHandle, paths: &[PathBuf], dir: &Path) {
    let settings = current_settings();
    let format = settings
        .last_format
        .as_deref()
        .filter(|f| {
            f.eq_ignore_ascii_case("zip")
                || f.eq_ignore_ascii_case("7z")
                || f.eq_ignore_ascii_case("zst")
        })
        .map(|f| f.to_ascii_lowercase())
        .unwrap_or_else(|| "zip".into());
    let level = settings.last_level.unwrap_or(6).clamp(0, 9);

    let base = paths[0]
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    // zst：单文件 → 裸帧 .zst；多文件/目录 → tar-in-zstd .tar.zst
    let ext = if format == "zst" {
        if paths.len() == 1 && paths[0].is_file() { "zst" } else { "tar.zst" }
    } else {
        &format
    };
    let output = unique_path(&dir.join(format!("{base}.{ext}")));

    let id = format!("compress-{}", next_id());
    let flag = Arc::new(AtomicBool::new(false));
    app.state::<Tasks>().register(&id);
    let app2 = app.clone();
    let tid = id.clone();
    let title = core_i18n::trf(
        "task.compress_to",
        &[("dest", file_name(&output.to_string_lossy()).as_str())],
    );
    let _ = app.emit(
        "task://update",
        TaskUpdate {
            id: tid.clone(),
            title: title.clone(),
            kind: "compress".into(),
            status: "running".into(),
            done: 0,
            total: 0,
            message: None,
        },
    );
    desktop_notify(
        app,
        core_i18n::tr("notify.compress_start"),
        &core_i18n::trf(
            "notify.files_to",
            &[
                ("n", paths.len().to_string().as_str()),
                ("dest", file_name(&output.to_string_lossy()).as_str()),
            ],
        ),
    );

    let inputs: Vec<PathBuf> = paths.to_vec();
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<()> {
            let files = collect_files(&inputs)?;
            let total: u64 = files.iter().map(|f| f.size).sum();
            let options = CompressOptions {
                format: if format == "7z" { ArchiveFormat::SevenZ } else { ArchiveFormat::Zip },
                level,
                password: None,
                volume_size: None,
            };
            let last = Mutex::new(Instant::now());
            let app3 = app2.clone();
            let tid3 = tid.clone();
            let title3 = title.clone();
            let progress: core_archive::ByteProgress = Arc::new(move |done: u64| {
                let mut g = match last.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if g.elapsed() < Duration::from_millis(120) {
                    return;
                }
                *g = Instant::now();
                drop(g);
                let _ = app3.emit(
                    "task://update",
                    TaskUpdate {
                        id: tid3.clone(),
                        title: title3.clone(),
                        kind: "compress".into(),
                        status: "running".into(),
                        done,
                        total,
                        message: None,
                    },
                );
            });
            core_archive::create_archive_from_files(
                &output,
                &options,
                &files,
                Some(progress),
                &flag,
            )?;
            Ok(())
        })();

        let done_status = if result.is_ok() { "done" } else { "failed" };
        let _ = app2.emit(
            "task://update",
            TaskUpdate {
                id: tid.clone(),
                title: title.clone(),
                kind: "compress".into(),
                status: done_status.into(),
                done: 1,
                total: 1,
                message: result.as_ref().err().map(|e| e.to_string()),
            },
        );
        app2.state::<Tasks>().finish(&tid);
        match result {
            Ok(()) => {
                let size = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
                desktop_notify(
                    &app2,
                    core_i18n::tr("notify.compress_done"),
                    &core_i18n::trf(
                        "notify.generated_in_place",
                        &[
                            ("name", file_name(&output.to_string_lossy()).as_str()),
                            ("kind", human_size(size).as_str()),
                        ],
                    ),
                );
            }
            Err(e) => {
                // 清理半成品
                let _ = std::fs::remove_file(&output);
                desktop_notify(&app2, core_i18n::tr("notify.compress_failed"), &e.to_string());
            }
        }
    });
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

/// 任务栏进度条：跟随任务事件更新（Windows 任务栏原生进度）。
fn sync_taskbar_progress(app: &AppHandle, update: &TaskUpdate) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let state = match update.status.as_str() {
        "running" if update.total > 0 => ProgressBarState {
            status: Some(ProgressBarStatus::Normal),
            progress: Some(((update.done.saturating_mul(100)) / update.total).min(100)),
        },
        _ => ProgressBarState { status: Some(ProgressBarStatus::None), progress: None },
    };
    let _ = win.set_progress_bar(state);
}

/// 压缩格式：显式指定优先，其次看输出扩展名，默认 zip。
fn resolve_format(explicit: Option<&str>, output: Option<&str>) -> ArchiveFormat {
    match explicit {
        Some(f) if f.eq_ignore_ascii_case("7z") => ArchiveFormat::SevenZ,
        Some(f) if f.eq_ignore_ascii_case("zst") || f.eq_ignore_ascii_case("zstd") => {
            ArchiveFormat::Zstd
        }
        Some(_) => ArchiveFormat::Zip,
        None => match output.and_then(|o| Path::new(o).extension()).and_then(|e| e.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("7z") => ArchiveFormat::SevenZ,
            Some(ext) if ext.eq_ignore_ascii_case("zst") => ArchiveFormat::Zstd,
            _ => ArchiveFormat::Zip,
        },
    }
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

/// 从归档复制条目：暂存到 `%LOCALAPPDATA%\EasyZip\clip`，再用 CF_HDROP 写入剪贴板。
#[tauri::command]
async fn copy_entries(
    archive: String,
    entries: Vec<String>,
    password: Option<String>,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        let staging = core_clipboard::ClipStaging::new().map_err(|e| e.to_string())?;
        // 先腾空间：过期清理 + 配额
        let _ = staging.cleanup_older_than(core_clipboard::DEFAULT_MAX_AGE);
        let _ = staging.enforce_quota(core_clipboard::DEFAULT_MAX_BYTES);

        let rels: Vec<PathBuf> = entries.into_iter().map(PathBuf::from).collect();
        let staged = staging
            .stage(Path::new(&archive), &rels, password.as_deref())
            .map_err(|e| e.to_string())?;
        let count = staged.len();
        core_clipboard::copy_files_to_clipboard(&staged).map_err(|e| e.to_string())?;
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 解压选中的条目到指定目录（目录会连同其子孙一起解压）。
#[tauri::command]
async fn extract_entries(
    archive: String,
    password: Option<String>,
    entries: Vec<String>,
    dest: String,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        let mut reader =
            open_reader(Path::new(&archive), password.as_deref()).map_err(|e| e.to_string())?;
        // 选中目录时，把它下面的所有条目也展开，否则只会解压目录条目本身
        let wanted: Vec<PathBuf> = reader
            .entries()
            .iter()
            .filter(|e| {
                let path = e.relative_path.to_string_lossy().replace('\\', "/");
                entries.iter().any(|sel| {
                    let sel = sel.replace('\\', "/").trim_end_matches('/').to_string();
                    path == sel || path.starts_with(&format!("{sel}/"))
                })
            })
            .map(|e| e.relative_path.clone())
            .collect();
        if wanted.is_empty() {
            return Err(core_i18n::tr("task.no_matching").into());
        }
        let count = wanted.len();
        reader.extract_selected(&wanted, Path::new(&dest)).map_err(|e| e.to_string())?;
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 把归档内条目解压到专用目录，并用系统默认程序打开。
/// 使用独立的 opened 目录（不参与 5 分钟剪贴板清理），避免打开中的文档被删。
/// 直接在后端打开，绕开前端 opener 插件的 ACL scope 限制。
#[tauri::command]
async fn open_entry(
    app: AppHandle,
    archive: String,
    password: Option<String>,
    entry: String,
) -> Result<(), String> {
    let path = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("EasyZip").join("opened"))
            .unwrap_or_else(|| std::env::temp_dir().join("EasyZip").join("opened"));
        let staging = core_clipboard::ClipStaging::with_root(root).map_err(|e| e.to_string())?;
        let paths = staging
            .stage(Path::new(&archive), &[PathBuf::from(&entry)], password.as_deref())
            .map_err(|e| e.to_string())?;
        paths
            .into_iter()
            .next()
            .map(|p| p.to_string_lossy().to_string())
            .ok_or_else(|| core_i18n::tr("task.no_usable_files").to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_path(path, None::<String>).map_err(|e| e.to_string())
}

/// 向现有归档添加本地文件/目录：prefix 是归档内的目标目录（"" 表示根目录）。
#[tauri::command]
async fn add_entries(
    archive: String,
    password: Option<String>,
    paths: Vec<String>,
    prefix: String,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        let base = Path::new(&archive).to_path_buf();
        let add = paths
            .into_iter()
            .map(|p| {
                let abs = PathBuf::from(&p);
                let name = abs
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .ok_or_else(|| core_i18n::trf("preview.err.no_file_name", &[("p", &p)]))?;
                let rel = if prefix.trim().is_empty() {
                    PathBuf::from(&name)
                } else {
                    Path::new(prefix.trim_end_matches('/')).join(&name)
                };
                Ok((abs, rel))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let req = ModifyRequest { archive: base, password, add, remove: vec![] };
        modify_archive(&req).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 从归档删除条目（目录会连同子孙一起删）。
#[tauri::command]
async fn remove_entries(
    archive: String,
    password: Option<String>,
    entries: Vec<String>,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        let req = ModifyRequest {
            archive: Path::new(&archive).to_path_buf(),
            password,
            add: vec![],
            remove: entries.into_iter().map(PathBuf::from).collect(),
        };
        modify_archive(&req).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 剪贴板暂存占用（字节）。
#[tauri::command]
fn clip_usage() -> Result<u64, String> {
    let staging = core_clipboard::ClipStaging::new().map_err(|e| e.to_string())?;
    Ok(staging.total_size())
}

#[tauri::command]
fn clean_clip() -> Result<u64, String> {
    let staging = core_clipboard::ClipStaging::new().map_err(|e| e.to_string())?;
    staging.cleanup_older_than(core_clipboard::DEFAULT_MAX_AGE).map_err(|e| e.to_string())?;
    Ok(staging.total_size())
}

#[tauri::command]
fn clean_clip_all() -> Result<u64, String> {
    let staging = core_clipboard::ClipStaging::new().map_err(|e| e.to_string())?;
    staging.clear_all().map_err(|e| e.to_string())?;
    Ok(staging.total_size())
}

fn next_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(Instant::now);
    (start.elapsed().as_millis() << 16) + seq as u128
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // single-instance 必须最先注册：常驻模式下二次启动（双击压缩包/右键菜单动词）
        // 聚焦已有窗口并把启动意图完整转发给主实例
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
            // 完整解析 --open/--extract/--compress 与裸路径；只转发首个路径会丢意图
            // （表现为右键"添加到压缩文件…"只弹窗口不出向导）
            let intent = parse_intent_args(&argv);
            let _ = app.emit("single-instance://intent", &intent);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        // 全局热键：Ctrl+Alt+Z 读剪贴板文件就地压缩/解压
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        handle_hotkey(app);
                    }
                })
                .build(),
        )
        .manage(Tasks::default())
        .manage(NestedTemp::default())
        // 常驻后台：关闭窗口隐藏到系统托盘（程序继续运行，全局热键随时可用；
        // 从托盘左键或右键菜单可重新打开）。主页拖放仍透传给前端；
        // 无感压缩/解压由全局热键 Ctrl+Alt+Z（读剪贴板）承担
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && resident_enabled()
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .register_uri_scheme_protocol("preview", |_ctx, request| {
            // URL 形如 http://preview.localhost/<token>/<相对路径...>
            let uri = request.uri();
            let segs: Vec<String> = uri
                .path()
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    // percent-decode
                    let mut bytes = Vec::new();
                    let mut chars = s.bytes();
                    while let Some(b) = chars.next() {
                        if b == b'%' {
                            let hi = chars.next().unwrap_or(b'0');
                            let lo = chars.next().unwrap_or(b'0');
                            let hex = format!("{}{}", hi as char, lo as char);
                            bytes.push(u8::from_str_radix(&hex, 16).unwrap_or(b'%'));
                        } else {
                            bytes.push(b);
                        }
                    }
                    String::from_utf8_lossy(&bytes).into_owned()
                })
                .collect();
            let bad = |msg: &str| {
                tauri::http::Response::builder().status(403).body(msg.as_bytes().to_vec()).unwrap()
            };
            if segs.first().map(String::as_str) != Some(preview_token().as_str()) {
                return bad("forbidden");
            }
            // 安全拼接到预览缓存根目录，禁止路径穿越
            let root = preview_root();
            let mut target = root.clone();
            for seg in &segs[1..] {
                if seg == ".." {
                    return bad("forbidden");
                }
                target.push(seg);
            }
            let Ok(canonical) = target.canonicalize() else {
                return bad("not found");
            };
            if !canonical.starts_with(root.canonicalize().unwrap_or(root.clone())) {
                return bad("forbidden");
            }
            let Ok(bytes) = std::fs::read(&canonical) else {
                return bad("not found");
            };
            let ext = canonical
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            tauri::http::Response::builder()
                .header("Content-Type", preview_mime(&ext))
                .header("Cache-Control", "no-store")
                // 预览页运行在 http://tauri.localhost，跨源 fetch 此协议需 CORS 放行
                .header("Access-Control-Allow-Origin", "*")
                .body(bytes)
                .unwrap()
        })
        .setup(|app| {
            spawn_clip_janitor();
            // 启动时把磁盘设置载入内存缓存，并应用语言设置
            let loaded = load_settings_from_disk(app.handle());
            apply_lang_setting(&loaded.lang);
            *settings_lock().write().unwrap_or_else(|p| p.into_inner()) = loaded;
            // 清掉上次会话遗留的嵌套浏览临时目录
            if let Some(root) = nested_root() {
                let _ = std::fs::remove_dir_all(root);
            }
            // 按设置注册全局热键（Ctrl+Alt+Z）
            apply_hotkey_registration(app.handle(), current_settings().hotkey_enabled);
            // 顶层窗口注册 OLE drop target：接收「拖到任务栏图标」的投递
            #[cfg(windows)]
            taskbar_drop::install(app.handle());
            // 系统托盘：左键开关窗口，右键菜单；常驻模式下关闭窗口隐藏到托盘
            setup_tray(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_archive,
            open_nested_archive,
            cleanup_nested,
            recent_archives,
            list_dir,
            start_extract,
            start_compress,
            cancel_task,
            convert_archive,
            archive_sha256,
            reveal_in_explorer,
            copy_entries,
            extract_entries,
            open_entry,
            preview_entry,
            office_fidelity_preview,
            quick_office_preview,
            add_entries,
            remove_entries,
            clip_usage,
            clean_clip,
            clean_clip_all,
            set_window_theme,
            take_launch_intent,
            get_settings,
            set_settings,
            set_drop_scope,
        ])
        .build(tauri::generate_context!())
        .expect(core_i18n::tr("err.gui_launch_failed"));

    app.run(|_, event| {
        // 退出时只清理过期项，避免删掉用户刚复制的文件
        if let tauri::RunEvent::Exit = event
            && let Ok(staging) = core_clipboard::ClipStaging::new()
        {
            let _ = staging.cleanup_older_than(core_clipboard::DEFAULT_MAX_AGE);
        }
    });
}

/// 每 60 秒清理一次过期暂存并执行配额淘汰。
fn spawn_clip_janitor() {
    std::thread::spawn(|| {
        let Ok(staging) = core_clipboard::ClipStaging::new() else {
            return;
        };
        loop {
            std::thread::sleep(Duration::from_secs(60));
            let _ = staging.cleanup_older_than(core_clipboard::DEFAULT_MAX_AGE);
            let _ = staging.enforce_quota(core_clipboard::DEFAULT_MAX_BYTES);
        }
    });
}
