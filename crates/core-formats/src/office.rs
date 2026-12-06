//! OOXML（docx/xlsx/pptx）原生快速预览解析。
//!
//! 设计原则（借鉴主流预览器的工程实践，代码为独立实现）：
//! - 受限读取：每个 XML 部件有字节上限，zip 炸弹只会得到截断的预览
//! - 永不信任包内容：防 XXE（未知实体原样保留、不解引用）、部件数/预览量设上限
//! - 解析失败一律返回错误，由调用方降级到富渲染层，绝不 panic

use serde::Serialize;
use std::io::{Read, Seek};
use std::path::Path;
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Error)]
pub enum OfficeError {
    #[error("file too large for quick preview")]
    TooLarge,
    #[error("password protected or legacy binary office file")]
    Protected,
    #[error("malformed office package")]
    Malformed,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
}

// ---------- 上限（防 zip 炸弹 / 内存失控） ----------
const MAX_FILE: u64 = 50 * 1024 * 1024;
const MAX_PART: usize = 4 * 1024 * 1024;
const MAX_STYLES: usize = 2 * 1024 * 1024;
const MAX_META: usize = 1024 * 1024;
const MAX_SHARED: usize = 4 * 1024 * 1024;
const MAX_PARTS: usize = 50_000;
const MAX_BLOCKS: usize = 800;
const MAX_TEXT: usize = 200_000;
const MAX_TABLE_ROWS: usize = 300;
const MAX_CELL_CHARS: usize = 500;
const MAX_SHEET_ROWS: usize = 500;
const MAX_SHEET_COLS: usize = 60;
const MAX_SHEETS: usize = 8;
const MAX_SLIDES: usize = 300;
const MAX_SLIDE_LINES: usize = 60;
const MAX_THUMB: usize = 4 * 1024 * 1024;

// ---------- 输出结构 ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub italic: bool,
}

impl Span {
    fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), bold: false, italic: false }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type")]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Paragraph { spans: Vec<Span> },
    ListItem { depth: u8, spans: Vec<Span> },
    Table { rows: Vec<Vec<String>> },
    PageBreak,
    Image,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocxDoc {
    pub blocks: Vec<Block>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Cell {
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub numeric: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
    pub more_rows: bool,
    pub more_cols: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct XlsxBook {
    pub sheets: Vec<Sheet>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Slide {
    pub title: String,
    /// (缩进层级 0-8, 文本)
    pub lines: Vec<(u8, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PptxDeck {
    pub slides: Vec<Slide>,
    /// docProps/thumbnail 的原始字节（jpeg/png）；JSON 序列化为 base64 字符串（无则空串）
    #[serde(serialize_with = "serialize_thumbnail")]
    pub thumbnail: Vec<u8>,
    pub thumbnail_is_png: bool,
}

fn serialize_thumbnail<S: serde::Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&base64_encode(v))
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum OfficeDoc {
    Docx(DocxDoc),
    Xlsx(XlsxBook),
    Pptx(PptxDeck),
}

// ---------- 入口 ----------

/// OLE 复合文档魔数（旧二进制 doc/xls/ppt 或加密 OOXML 的容器）
const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// 按扩展名解析 Office 文件。加密包/旧格式返回 `Protected`，调用方降级。
pub fn read_office(path: &Path, ext: &str) -> Result<OfficeDoc, OfficeError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE {
        return Err(OfficeError::TooLarge);
    }
    let mut head = [0u8; 8];
    let mut f = std::fs::File::open(path)?;
    f.read_exact(&mut head)?;
    if head == OLE_MAGIC {
        return Err(OfficeError::Protected);
    }
    if &head[..2] != b"PK" {
        return Err(OfficeError::Malformed);
    }
    let mut zip = ZipArchive::new(f)?;
    if zip.len() > MAX_PARTS {
        return Err(OfficeError::TooLarge);
    }
    match ext {
        "docx" => Ok(OfficeDoc::Docx(read_docx(&mut zip)?)),
        "xlsx" => Ok(OfficeDoc::Xlsx(read_xlsx(&mut zip)?)),
        "pptx" => Ok(OfficeDoc::Pptx(read_pptx(&mut zip)?)),
        _ => Err(OfficeError::Malformed),
    }
}

// ---------- 通用工具 ----------

/// 读取 zip 部件，超出 cap 视为截断（读 cap+1 字节探测）。
fn read_part<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    cap: usize,
) -> Result<(Vec<u8>, bool), OfficeError> {
    match zip.by_name(name) {
        Ok(f) => {
            let mut out = Vec::new();
            let mut take = f.take(cap as u64 + 1);
            take.read_to_end(&mut out)?;
            let truncated = out.len() > cap;
            out.truncate(cap);
            Ok((out, truncated))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok((Vec::new(), false)),
        Err(e) => Err(e.into()),
    }
}

/// 手写 XML 实体反转义：标准实体 + 数字/十六进制字符引用。
/// 未知实体不解引用（防 XXE），原样保留为普通文本。
fn xml_unescape(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw).into_owned();
    if !s.contains('&') {
        return s;
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(semi) = tail.find(';') {
            let ent = &tail[1..semi];
            let replacement: Option<String> = match ent {
                "amp" => Some('&'.to_string()),
                "lt" => Some('<'.to_string()),
                "gt" => Some('>'.to_string()),
                "quot" => Some('"'.to_string()),
                "apos" => Some('\''.to_string()),
                _ => {
                    if let Some(num) = ent.strip_prefix('#') {
                        let code = if let Some(hex) =
                            num.strip_prefix('x').or_else(|| num.strip_prefix('X'))
                        {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            num.parse::<u32>().ok()
                        };
                        code.and_then(char::from_u32).map(|c| c.to_string())
                    } else {
                        None
                    }
                }
            };
            if let Some(r) = replacement {
                out.push_str(&r);
                rest = &tail[semi + 1..];
                continue;
            }
        }
        // 无法识别：保留原样
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// 标签名是否等于 local（忽略命名空间前缀 w:/a:/x: 等）
fn local_eq(name: &[u8], local: &[u8]) -> bool {
    if name == local {
        return true;
    }
    if name.len() > local.len() {
        let idx = name.len() - local.len();
        return name[idx - 1] == b':' && &name[idx..] == local;
    }
    false
}

/// 属性 key 是否等于 local（忽略 r:id / mc:Ignorable 等前缀）
fn attr_local_eq(key: &[u8], local: &[u8]) -> bool {
    local_eq(key, local)
}

fn attr_val(a: &quick_xml::events::attributes::Attribute) -> String {
    xml_unescape(&a.value)
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn parse_xml(bytes: &[u8]) -> quick_xml::Reader<&[u8]> {
    let mut r = quick_xml::Reader::from_reader(bytes);
    {
        let cfg = r.config_mut();
        cfg.expand_empty_elements = true;
        // 空白文本事件丢弃：避免元素间格式化空白污染正文/提前触发单元格解码
        cfg.trim_text(true);
        // 容忍截断产生的不配对结束标签
        cfg.check_end_names = false;
        cfg.allow_unmatched_ends = true;
    }
    r
}

// ---------- docx ----------

/// styles.xml → styleId → 标题级别（1-4，>4 归为 4）。
/// 优先样式名（heading N / 标题 N / Title），其次 outlineLvl。
fn docx_heading_levels(styles: &[u8]) -> std::collections::HashMap<String, u8> {
    let mut map = std::collections::HashMap::new();
    if styles.is_empty() {
        return map;
    }
    let mut reader = parse_xml(styles);
    let mut buf = Vec::new();
    let mut cur_id = String::new();
    let mut cur_level: u8 = 0;
    let mut cur_name = String::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(ref e))
            | Ok(quick_xml::events::Event::Empty(ref e)) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"style") {
                    cur_id.clear();
                    cur_level = 0;
                    cur_name.clear();
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"styleId") {
                            cur_id = attr_val(&a);
                        }
                    }
                } else if local_eq(n, b"name") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            cur_name = attr_val(&a).to_lowercase();
                        }
                    }
                } else if local_eq(n, b"outlineLvl") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            // outlineLvl 0 = 一级标题
                            cur_level = attr_val(&a).parse::<u8>().unwrap_or(9).saturating_add(1);
                        }
                    }
                }
            }
            Ok(quick_xml::events::Event::End(ref e)) => {
                if local_eq(e.name().as_ref(), b"style") {
                    if !cur_id.is_empty() {
                        let name_level = (1..=6u8)
                            .find(|&n| {
                                cur_name.contains(&format!("heading {n}"))
                                    || cur_name.contains(&format!("标题 {n}"))
                                    || cur_name.contains(&format!("标题{n}"))
                            })
                            .or_else(|| {
                                if cur_name.contains("title") && !cur_name.contains("subtitle") {
                                    Some(1)
                                } else {
                                    None
                                }
                            });
                        let level = name_level.or_else(|| {
                            if (1..=6).contains(&cur_level) { Some(cur_level) } else { None }
                        });
                        if let Some(l) = level {
                            map.insert(cur_id.clone(), l.min(4));
                        }
                    }
                    cur_id.clear();
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn read_docx<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<DocxDoc, OfficeError> {
    let (styles, _) = read_part(zip, "word/styles.xml", MAX_STYLES)?;
    let headings = docx_heading_levels(&styles);
    let (doc, mut truncated) = read_part(zip, "word/document.xml", MAX_PART)?;
    if doc.is_empty() {
        return Err(OfficeError::Malformed);
    }

    let mut blocks: Vec<Block> = Vec::new();
    let mut total_chars = 0usize;

    let mut reader = parse_xml(&doc);
    let mut buf = Vec::new();

    // 段落状态
    let mut spans: Vec<Span> = Vec::new();
    let mut run_bold = false;
    let mut run_italic = false;
    let mut para_style = String::new();
    let mut para_is_list = false;
    let mut para_list_depth: u8 = 0;
    let mut para_page_break = false;
    let mut para_image = false;
    let mut para_open = false; // 当前确有 <w:p> 元素开着（区别于表格边界触发的收口）
    // 表格状态
    let mut tbl_depth = 0usize;
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell = String::new();
    let mut skip_depth = 0usize; // txbxContent / Fallback 内部跳过

    loop {
        if blocks.len() >= MAX_BLOCKS || total_chars > MAX_TEXT {
            truncated = true;
            break;
        }
        buf.clear();
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => {
                truncated = true;
                break;
            }
        };
        match ev {
            quick_xml::events::Event::Start(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if skip_depth > 0 {
                    if local_eq(n, b"txbxContent")
                        || local_eq(n, b"Fallback")
                        || local_eq(n, b"tbl")
                    {
                        skip_depth += 1;
                    }
                    continue;
                }
                if local_eq(n, b"txbxContent") || local_eq(n, b"Fallback") {
                    skip_depth = 1;
                    continue;
                }
                if local_eq(n, b"p") {
                    para_open = true;
                } else if local_eq(n, b"pStyle") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            para_style = attr_val(&a);
                        }
                    }
                } else if local_eq(n, b"r") {
                    run_bold = false;
                    run_italic = false;
                } else if local_eq(n, b"b") {
                    run_bold = true;
                } else if local_eq(n, b"i") {
                    run_italic = true;
                } else if local_eq(n, b"numPr") {
                    para_is_list = true;
                } else if local_eq(n, b"ilvl") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            para_list_depth = attr_val(&a).parse::<u8>().unwrap_or(0);
                        }
                    }
                } else if local_eq(n, b"tbl") {
                    flush_para(
                        &mut blocks,
                        &mut spans,
                        &headings,
                        &mut para_style,
                        para_is_list,
                        para_list_depth,
                        para_page_break,
                        para_image,
                        para_open,
                        tbl_depth,
                    );
                    para_is_list = false;
                    para_list_depth = 0;
                    para_page_break = false;
                    para_image = false;
                    para_open = false;
                    if tbl_depth == 0 {
                        tbl_rows.clear();
                    }
                    tbl_depth += 1;
                } else if local_eq(n, b"tr") && tbl_depth == 1 {
                    cur_row.clear();
                } else if local_eq(n, b"tc") && tbl_depth == 1 {
                    cur_cell.clear();
                } else if (local_eq(n, b"drawing")
                    || local_eq(n, b"pict")
                    || local_eq(n, b"object"))
                    && tbl_depth == 0
                {
                    para_image = true;
                }
            }
            quick_xml::events::Event::Empty(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if skip_depth > 0 {
                    continue;
                }
                if local_eq(n, b"pStyle") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            para_style = attr_val(&a);
                        }
                    }
                } else if local_eq(n, b"b") {
                    run_bold = true;
                } else if local_eq(n, b"i") {
                    run_italic = true;
                } else if local_eq(n, b"numPr") {
                    para_is_list = true;
                } else if local_eq(n, b"ilvl") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"val") {
                            para_list_depth = attr_val(&a).parse::<u8>().unwrap_or(0);
                        }
                    }
                } else if local_eq(n, b"br") {
                    let is_page = e
                        .attributes()
                        .flatten()
                        .any(|a| attr_local_eq(a.key.as_ref(), b"type") && attr_val(&a) == "page");
                    if is_page {
                        para_page_break = true;
                    }
                } else if local_eq(n, b"pageBreakBefore") {
                    para_page_break = true;
                } else if (local_eq(n, b"drawing")
                    || local_eq(n, b"pict")
                    || local_eq(n, b"object"))
                    && tbl_depth == 0
                {
                    para_image = true;
                }
            }
            quick_xml::events::Event::Text(ref t) => {
                if skip_depth > 0 {
                    continue;
                }
                let text = xml_unescape(&t);
                if text.is_empty() {
                    continue;
                }
                if tbl_depth == 1 {
                    cur_cell.push_str(&text);
                } else if tbl_depth == 0 {
                    total_chars += text.chars().count();
                    if let Some(last) = spans.last_mut() {
                        if last.bold == run_bold && last.italic == run_italic {
                            last.text.push_str(&text);
                            continue;
                        }
                    }
                    spans.push(Span { text, bold: run_bold, italic: run_italic });
                }
            }
            quick_xml::events::Event::End(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if skip_depth > 0 {
                    if local_eq(n, b"txbxContent")
                        || local_eq(n, b"Fallback")
                        || local_eq(n, b"tbl")
                    {
                        skip_depth -= 1;
                    }
                    continue;
                }
                if local_eq(n, b"p") {
                    flush_para(
                        &mut blocks,
                        &mut spans,
                        &headings,
                        &mut para_style,
                        para_is_list,
                        para_list_depth,
                        para_page_break,
                        para_image,
                        para_open,
                        tbl_depth,
                    );
                    para_is_list = false;
                    para_list_depth = 0;
                    para_page_break = false;
                    para_image = false;
                    para_open = false;
                } else if local_eq(n, b"tc") && tbl_depth == 1 {
                    let cell_text = cur_cell.split_whitespace().collect::<Vec<_>>().join(" ");
                    cur_row.push(truncate_chars(&cell_text, MAX_CELL_CHARS));
                    cur_cell.clear();
                } else if local_eq(n, b"tr") && tbl_depth == 1 {
                    if tbl_rows.len() < MAX_TABLE_ROWS {
                        tbl_rows.push(std::mem::take(&mut cur_row));
                    }
                    cur_row.clear();
                } else if local_eq(n, b"tbl") {
                    tbl_depth -= 1;
                    if tbl_depth == 0 && !tbl_rows.is_empty() {
                        blocks.push(Block::Table { rows: tbl_rows.clone() });
                        tbl_rows.clear();
                    }
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }

    Ok(DocxDoc { blocks, truncated })
}

/// 段落收口：表格内（tbl_depth>0）不产出块；正文按 列表/标题/普通 分类。
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn flush_para(
    blocks: &mut Vec<Block>,
    spans: &mut Vec<Span>,
    headings: &std::collections::HashMap<String, u8>,
    para_style: &mut String,
    para_is_list: bool,
    para_list_depth: u8,
    para_page_break: bool,
    para_image: bool,
    para_open: bool,
    tbl_depth: usize,
) {
    if tbl_depth == 0 {
        if para_page_break {
            blocks.push(Block::PageBreak);
        }
        if !spans.is_empty() {
            if para_is_list {
                blocks.push(Block::ListItem {
                    depth: para_list_depth.min(4),
                    spans: std::mem::take(spans),
                });
            } else if let Some(l) = headings.get(para_style.as_str()).copied() {
                blocks.push(Block::Heading { level: l, spans: std::mem::take(spans) });
            } else {
                blocks.push(Block::Paragraph { spans: std::mem::take(spans) });
            }
            if para_image {
                blocks.push(Block::Image);
            }
        } else if para_image {
            blocks.push(Block::Image);
        } else if para_open && !para_page_break {
            // 显式空段 = 空行；连续空行折叠为一个
            let is_blank = |b: &Block| matches!(b, Block::Paragraph { spans } if spans.len() == 1 && spans[0].text.is_empty());
            if !blocks.last().is_some_and(is_blank) {
                blocks.push(Block::Paragraph { spans: vec![Span::plain("")] });
            }
        }
    }
    spans.clear();
    para_style.clear();
}

// ---------- xlsx ----------

/// Excel 日期序列号 → (ISO 日期串, 时间串或空)。
/// 1900 幽灵日（serial 60）归入 1900-03-01，预览可接受。
fn excel_serial_to_datetime(serial: f64) -> (String, String) {
    let days = serial.floor() as i64;
    let frac = serial - serial.floor();
    let unix_days = if days >= 61 { days - 25569 } else { days - 25568 };
    civil_from_unix_days_and_frac(unix_days, frac)
}

fn civil_from_unix_days_and_frac(unix_days: i64, frac: f64) -> (String, String) {
    // Howard Hinnant civil_from_days
    let z = unix_days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let date_str = format!("{y:04}-{m:02}-{d:02}");
    let total_secs = (frac * 86_400.0).round() as i64;
    let time_str = if total_secs > 0 {
        format!("{:02}:{:02}:{:02}", total_secs / 3600, (total_secs % 3600) / 60, total_secs % 60)
    } else {
        String::new()
    };
    (date_str, time_str)
}

/// 数字格式分类：General / 日期 / 时间 / 百分比
#[derive(PartialEq, Clone, Copy)]
enum FmtKind {
    General,
    Date,
    Time,
    Percent,
}

fn classify_format(code: &str) -> FmtKind {
    let c = code.to_lowercase();
    if c.contains('%') {
        return FmtKind::Percent;
    }
    let date_tokens = ["yy", "dd", "d/m", "m/d", "yyyy", "年", "月", "日"];
    let time_tokens = ["hh", "ss", "[m]", "[h]", "时", "分", "秒"];
    let is_date = date_tokens.iter().any(|t| c.contains(t));
    let is_time = time_tokens.iter().any(|t| c.contains(t)) || c.contains(':');
    if is_time && !is_date {
        return FmtKind::Time;
    }
    if is_date {
        return FmtKind::Date;
    }
    FmtKind::General
}

/// 内置数字格式 id（ECMA-376 §18.8.30 子集）
fn builtin_kind(id: u32) -> Option<FmtKind> {
    let kind = match id {
        9 | 10 => FmtKind::Percent,
        14..=17 | 22 | 27..=36 | 50..=58 => FmtKind::Date,
        18..=21 | 45..=47 => FmtKind::Time,
        _ => return None,
    };
    Some(kind)
}

struct XlsxStyles {
    /// cellXfs 里的 numFmtId 列表
    xf_fmt_ids: Vec<u32>,
    /// 自定义数字格式 id → 代码
    custom: std::collections::HashMap<u32, String>,
}

fn read_xlsx_styles(bytes: &[u8]) -> XlsxStyles {
    let mut st = XlsxStyles { xf_fmt_ids: Vec::new(), custom: std::collections::HashMap::new() };
    let mut reader = parse_xml(bytes);
    let mut buf = Vec::new();
    let mut in_cell_xfs = false;
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(ref e))
            | Ok(quick_xml::events::Event::Empty(ref e)) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"cellXfs") {
                    in_cell_xfs = true;
                } else if local_eq(n, b"xf") && in_cell_xfs {
                    let mut fmt_id = 0u32;
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"numFmtId") {
                            fmt_id = attr_val(&a).parse().unwrap_or(0);
                        }
                    }
                    st.xf_fmt_ids.push(fmt_id);
                } else if local_eq(n, b"numFmt") {
                    let mut id = 0u32;
                    let mut code = String::new();
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"numFmtId") {
                            id = attr_val(&a).parse().unwrap_or(0);
                        } else if attr_local_eq(a.key.as_ref(), b"formatCode") {
                            code = attr_val(&a);
                        }
                    }
                    st.custom.insert(id, code);
                }
            }
            Ok(quick_xml::events::Event::End(ref e)) => {
                if local_eq(e.name().as_ref(), b"cellXfs") {
                    in_cell_xfs = false;
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    st
}

fn col_index_from_ref(r: &[u8]) -> usize {
    let mut idx = 0usize;
    for &b in r {
        if b.is_ascii_uppercase() {
            idx = idx * 26 + (b - b'A' + 1) as usize;
        } else {
            break;
        }
    }
    idx.saturating_sub(1)
}

fn format_number(v: f64) -> String {
    if v.abs() < 1e15 && v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn read_xlsx<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<XlsxBook, OfficeError> {
    // 共享字符串
    let (ss_bytes, _ss_trunc) = read_part(zip, "xl/sharedStrings.xml", MAX_SHARED)?;
    let mut shared: Vec<String> = Vec::new();
    if !ss_bytes.is_empty() {
        let mut reader = parse_xml(&ss_bytes);
        let mut buf = Vec::new();
        let mut cur = String::new();
        let mut in_si = false;
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(ref e)) => {
                    if local_eq(e.name().as_ref(), b"si") {
                        in_si = true;
                        cur.clear();
                    }
                }
                Ok(quick_xml::events::Event::Text(ref t)) => {
                    if in_si {
                        cur.push_str(&xml_unescape(&t));
                    }
                }
                Ok(quick_xml::events::Event::End(ref e)) => {
                    if local_eq(e.name().as_ref(), b"si") {
                        if shared.len() < 60_000 {
                            shared.push(truncate_chars(&cur, MAX_CELL_CHARS));
                        }
                        in_si = false;
                    }
                }
                Ok(quick_xml::events::Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    // styles
    let (styles_bytes, _) = read_part(zip, "xl/styles.xml", MAX_STYLES)?;
    let styles = if styles_bytes.is_empty() {
        XlsxStyles { xf_fmt_ids: Vec::new(), custom: std::collections::HashMap::new() }
    } else {
        read_xlsx_styles(&styles_bytes)
    };

    // workbook：sheet 名 + rId
    let (wb_bytes, _) = read_part(zip, "xl/workbook.xml", MAX_META)?;
    if wb_bytes.is_empty() {
        return Err(OfficeError::Malformed);
    }
    let mut sheet_list: Vec<(String, String)> = Vec::new(); // (name, rId)
    {
        let mut reader = parse_xml(&wb_bytes);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(ref e))
                | Ok(quick_xml::events::Event::Empty(ref e)) => {
                    if local_eq(e.name().as_ref(), b"sheet") {
                        let mut name = String::new();
                        let mut rid = String::new();
                        for a in e.attributes().flatten() {
                            if attr_local_eq(a.key.as_ref(), b"name") {
                                name = attr_val(&a);
                            } else if attr_local_eq(a.key.as_ref(), b"id") {
                                // 命中 r:id（也兼容裸 id）；sheetId 因无冒号不会被误匹配
                                rid = attr_val(&a);
                            }
                        }
                        sheet_list.push((name, rid));
                    }
                }
                Ok(quick_xml::events::Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    // rels: rId → target
    let (rels_bytes, _) = read_part(zip, "xl/_rels/workbook.xml.rels", MAX_META)?;
    let rel_map = read_rels(&rels_bytes);

    let mut book = XlsxBook { sheets: Vec::new() };
    for (name, rid) in sheet_list.iter().take(MAX_SHEETS) {
        let part = resolve_rel(
            &rel_map,
            rid,
            "xl",
            format!("xl/worksheets/sheet{}.xml", book.sheets.len() + 1),
        );
        let (sh_bytes, sh_trunc) = read_part(zip, &part, MAX_PART)?;
        let mut sheet = parse_sheet(&sh_bytes, sh_trunc, &shared, &styles);
        sheet.name = name.clone();
        book.sheets.push(sheet);
    }
    Ok(book)
}

/// 解析 .rels：Id → Target
fn read_rels(bytes: &[u8]) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    if bytes.is_empty() {
        return map;
    }
    let mut reader = parse_xml(bytes);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(ref e))
            | Ok(quick_xml::events::Event::Empty(ref e)) => {
                if local_eq(e.name().as_ref(), b"Relationship") {
                    let mut id = String::new();
                    let mut target = String::new();
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"Id") {
                            id = attr_val(&a);
                        } else if attr_local_eq(a.key.as_ref(), b"Target") {
                            target = attr_val(&a);
                        }
                    }
                    map.insert(id, target);
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

/// rel target → 包内部件路径（root 前缀 + 回退默认值）
fn resolve_rel(
    rel_map: &std::collections::HashMap<String, String>,
    rid: &str,
    root: &str,
    fallback: String,
) -> String {
    let target = rel_map.get(rid).cloned().unwrap_or_default();
    if target.is_empty() {
        return fallback;
    }
    let t = target.trim_start_matches('/');
    if t.starts_with(root) { t.to_string() } else { format!("{root}/{t}") }
}

fn parse_sheet(bytes: &[u8], truncated: bool, shared: &[String], styles: &XlsxStyles) -> Sheet {
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut more_cols = false;
    let mut reader = parse_xml(bytes);
    let mut buf = Vec::new();
    let mut in_row = false;
    let mut cur_row: Vec<(usize, Cell)> = Vec::new();
    // 当前待完成单元格上下文：<c> 的 (列索引, 类型, 样式, 已读值)
    let mut pending: Option<(usize, String, usize, Option<Cell>)> = None;

    loop {
        if rows.len() >= MAX_SHEET_ROWS {
            break;
        }
        buf.clear();
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => break,
        };
        match ev {
            quick_xml::events::Event::Start(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"row") {
                    in_row = true;
                    cur_row.clear();
                } else if local_eq(n, b"c") && in_row {
                    let mut cell_ref = String::new();
                    let mut cell_type = String::new();
                    let mut style_idx = 0usize;
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"r") {
                            cell_ref = attr_val(&a);
                        } else if attr_local_eq(a.key.as_ref(), b"t") {
                            cell_type = attr_val(&a);
                        } else if attr_local_eq(a.key.as_ref(), b"s") {
                            style_idx = attr_val(&a).parse().unwrap_or(0);
                        }
                    }
                    pending =
                        Some((col_index_from_ref(cell_ref.as_bytes()), cell_type, style_idx, None));
                }
            }
            quick_xml::events::Event::Text(ref t) => {
                if let Some((_, ctype, sidx, slot)) = &mut pending {
                    let text = xml_unescape(&t);
                    *slot = Some(finish_cell(&text, ctype, *sidx, shared, styles));
                }
            }
            quick_xml::events::Event::End(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"c") && in_row {
                    if let Some((col, ctype, sidx, slot)) = pending.take() {
                        let cell =
                            slot.unwrap_or_else(|| finish_cell("", &ctype, sidx, shared, styles));
                        cur_row.push((col, cell));
                    }
                } else if local_eq(n, b"row") {
                    in_row = false;
                    flush_row(&mut rows, &mut cur_row, &mut more_cols);
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }

    let more_rows = truncated || rows.len() >= MAX_SHEET_ROWS;
    Sheet { name: String::new(), rows, more_rows, more_cols, truncated }
}

fn flush_row(rows: &mut Vec<Vec<Cell>>, cur_row: &mut Vec<(usize, Cell)>, more_cols: &mut bool) {
    if rows.len() >= MAX_SHEET_ROWS || cur_row.is_empty() {
        cur_row.clear();
        return;
    }
    if !cur_row.iter().any(|(_, c)| !c.text.is_empty()) {
        cur_row.clear();
        return;
    }
    let mut out: Vec<Cell> = Vec::new();
    let mut prev = 0usize;
    for (idx, cell) in std::mem::take(cur_row) {
        if idx >= MAX_SHEET_COLS {
            *more_cols = true;
            break;
        }
        for _ in prev..idx {
            out.push(Cell { text: String::new(), numeric: false });
        }
        out.push(cell);
        prev = idx + 1;
    }
    rows.push(out);
}

fn finish_cell(
    raw: &str,
    ctype: &str,
    style_idx: usize,
    shared: &[String],
    styles: &XlsxStyles,
) -> Cell {
    let fmt_id = styles.xf_fmt_ids.get(style_idx).copied().unwrap_or(0);
    let kind = builtin_kind(fmt_id).unwrap_or_else(|| {
        styles.custom.get(&fmt_id).map(|c| classify_format(c)).unwrap_or(FmtKind::General)
    });
    let (text, numeric) = match ctype {
        "s" => {
            let idx: usize = raw.trim().parse().unwrap_or(usize::MAX);
            (shared.get(idx).cloned().unwrap_or_default(), false)
        }
        "inlineStr" => (raw.to_string(), false),
        "b" => (if raw.trim() == "1" { "TRUE".into() } else { "FALSE".into() }, false),
        "d" => (raw.to_string(), false),
        "str" | "e" => (raw.to_string(), false),
        _ => {
            let v: f64 = raw.trim().parse().unwrap_or(f64::NAN);
            if v.is_nan() {
                (raw.to_string(), false)
            } else {
                match kind {
                    FmtKind::General => (format_number(v), true),
                    FmtKind::Percent => (
                        format!("{:.2}", v * 100.0)
                            .trim_end_matches('0')
                            .trim_end_matches('.')
                            .to_string()
                            + "%",
                        true,
                    ),
                    FmtKind::Date => {
                        let (d, t) = excel_serial_to_datetime(v);
                        let s = if t.is_empty() { d } else { format!("{d} {t}") };
                        (s, false)
                    }
                    FmtKind::Time => {
                        let total = (v.fract() * 86_400.0).round() as i64;
                        (
                            format!(
                                "{:02}:{:02}:{:02}",
                                total / 3600,
                                (total % 3600) / 60,
                                total % 60
                            ),
                            false,
                        )
                    }
                }
            }
        }
    };
    Cell { text: truncate_chars(&text, MAX_CELL_CHARS), numeric }
}

// ---------- pptx ----------

fn read_pptx<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<PptxDeck, OfficeError> {
    // 缩略图
    let mut thumbnail = Vec::new();
    let mut thumbnail_is_png = false;
    for name in ["docProps/thumbnail.jpeg", "docProps/thumbnail.jpg", "docProps/thumbnail.png"] {
        let (bytes, _) = read_part(zip, name, MAX_THUMB)?;
        if !bytes.is_empty() {
            thumbnail_is_png = name.ends_with(".png");
            thumbnail = bytes;
            break;
        }
    }

    let (pres_bytes, _) = read_part(zip, "ppt/presentation.xml", MAX_META)?;
    if pres_bytes.is_empty() {
        return Err(OfficeError::Malformed);
    }
    // 放映顺序：sldIdLst → sldId 的 r:id（有前缀的 id 属性）
    let mut slide_rids: Vec<String> = Vec::new();
    {
        let mut reader = parse_xml(&pres_bytes);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(ref e))
                | Ok(quick_xml::events::Event::Empty(ref e)) => {
                    if local_eq(e.name().as_ref(), b"sldId") {
                        for a in e.attributes().flatten() {
                            // r:id 带冒号前缀；原生 id（数字）无冒号，不匹配
                            if a.key.as_ref().contains(&b':')
                                && attr_local_eq(a.key.as_ref(), b"id")
                            {
                                slide_rids.push(attr_val(&a));
                            }
                        }
                    }
                }
                Ok(quick_xml::events::Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    let (rels_bytes, _) = read_part(zip, "ppt/_rels/presentation.xml.rels", MAX_META)?;
    let rel_map = read_rels(&rels_bytes);

    let mut slides = Vec::new();
    for rid in slide_rids.iter().take(MAX_SLIDES) {
        let part =
            resolve_rel(&rel_map, rid, "ppt", format!("ppt/slides/slide{}.xml", slides.len() + 1));
        let (sl_bytes, _) = read_part(zip, &part, MAX_PART)?;
        slides.push(parse_slide(&sl_bytes));
    }

    Ok(PptxDeck { slides, thumbnail, thumbnail_is_png })
}

fn parse_slide(bytes: &[u8]) -> Slide {
    let mut title = String::new();
    let mut lines: Vec<(u8, String)> = Vec::new();
    if bytes.is_empty() {
        return Slide { title, lines };
    }
    let mut reader = parse_xml(bytes);
    let mut buf = Vec::new();
    let mut in_title_shape = false;
    let mut cur_para = String::new();
    let mut cur_lvl: u8 = 0;
    let mut total = 0usize;
    let mut started_shape = false;

    loop {
        if lines.len() >= MAX_SLIDE_LINES || total > MAX_TEXT {
            break;
        }
        buf.clear();
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => break,
        };
        match ev {
            quick_xml::events::Event::Start(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"sp") {
                    started_shape = true;
                    in_title_shape = false;
                } else if started_shape && local_eq(n, b"ph") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"type") {
                            let t = attr_val(&a);
                            in_title_shape = t == "title" || t == "ctrTitle";
                        }
                    }
                } else if local_eq(n, b"p") {
                    cur_para.clear();
                    cur_lvl = 0;
                } else if local_eq(n, b"pPr") {
                    for a in e.attributes().flatten() {
                        if attr_local_eq(a.key.as_ref(), b"lvl") {
                            cur_lvl = attr_val(&a).parse::<u8>().unwrap_or(0).min(8);
                        }
                    }
                }
            }
            quick_xml::events::Event::Text(ref t) => {
                let text = xml_unescape(&t);
                total += text.chars().count();
                cur_para.push_str(&text);
            }
            quick_xml::events::Event::End(ref e) => {
                let qn = e.name();
                let n = qn.as_ref();
                if local_eq(n, b"p") {
                    let text = cur_para.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !text.is_empty() {
                        if in_title_shape && title.is_empty() {
                            title = truncate_chars(&text, 300);
                        } else {
                            lines.push((cur_lvl, truncate_chars(&text, 500)));
                        }
                    }
                    cur_para.clear();
                    cur_lvl = 0;
                } else if local_eq(n, b"sp") {
                    started_shape = false;
                    in_title_shape = false;
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    Slide { title, lines }
}

// ---------- base64（缩略图用，避免额外依赖） ----------

pub fn base64_encode(data: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TBL[(n >> 18) as usize & 63] as char);
        out.push(TBL[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TBL[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[n as usize & 63] as char } else { '=' });
    }
    out
}

// ---------- 测试 ----------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // 直接拼字节，避免依赖 quick-xml 的序列化 feature
    fn w(s: &mut Vec<u8>, tag: &[u8]) {
        s.extend_from_slice(b"<");
        s.extend_from_slice(tag);
        s.extend_from_slice(b">");
    }
    fn we(s: &mut Vec<u8>, tag: &[u8]) {
        s.extend_from_slice(b"</");
        s.extend_from_slice(tag);
        s.extend_from_slice(b">");
    }

    fn build_zip(parts: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            for (name, data) in parts {
                zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zw.write_all(&data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    fn docx_xml(body: &str) -> Vec<u8> {
        let mut x = Vec::new();
        w(&mut x, b"w:document");
        w(&mut x, b"w:body");
        x.extend_from_slice(body.as_bytes());
        we(&mut x, b"w:body");
        we(&mut x, b"w:document");
        x
    }

    fn para(style: Option<&str>, text: &str) -> String {
        let mut s = String::from("<w:p>");
        if let Some(st) = style {
            s.push_str(&format!(r#"<w:pPr><w:pStyle w:val="{st}"/></w:pPr>"#));
        }
        s.push_str(&format!("<w:r><w:t>{text}</w:t></w:r></w:p>"));
        s
    }

    #[test]
    fn docx_headings_paragraphs() {
        let body = format!(
            "{}{}{}{}",
            para(Some("Heading1"), "第一章"),
            para(None, "普通段落，含&quot;实体&quot;"),
            para(Some("Heading2"), "第一节"),
            para(Some("Title"), "文档标题")
        );
        let zip = build_zip(vec![
            ("word/document.xml", docx_xml(&body)),
            (
                "word/styles.xml",
                r#"<w:styles>
                    <w:style w:styleId="Heading1"><w:name w:val="heading 1"/><w:outlineLvl w:val="0"/></w:style>
                    <w:style w:styleId="Heading2"><w:name w:val="heading 2"/></w:style>
                    <w:style w:styleId="Title"><w:name w:val="Title"/></w:style>
                </w:styles>"#.as_bytes().to_vec(),
            ),
        ]);
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let doc = read_docx(&mut z).unwrap();
        assert_eq!(doc.blocks.len(), 4);
        assert!(
            matches!(&doc.blocks[0], Block::Heading { level: 1, spans } if spans[0].text == "第一章")
        );
        assert!(
            matches!(&doc.blocks[1], Block::Paragraph { spans } if spans[0].text.contains("含\"实体\""))
        );
        assert!(matches!(&doc.blocks[2], Block::Heading { level: 2, .. }));
        assert!(matches!(&doc.blocks[3], Block::Heading { level: 1, .. }));
    }

    #[test]
    fn docx_bold_italic_list_table() {
        let body = "<w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>要点</w:t></w:r></w:p>".to_string()
            + "<w:p><w:r><w:b/><w:t>粗</w:t></w:r><w:r><w:i/><w:t>斜</w:t></w:r></w:p>"
            + "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>甲</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>乙</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>丙</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>丁</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let zip = build_zip(vec![("word/document.xml", docx_xml(&body))]);
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let doc = read_docx(&mut z).unwrap();
        assert!(
            matches!(&doc.blocks[0], Block::ListItem { depth: 0, spans } if spans[0].text == "要点")
        );
        match &doc.blocks[1] {
            Block::Paragraph { spans } => {
                assert_eq!(spans.len(), 2);
                assert!(spans[0].bold && !spans[0].italic);
                assert!(spans[1].italic && !spans[1].bold);
            }
            other => panic!("expected paragraph, got {other:?}"),
        }
        match &doc.blocks[2] {
            Block::Table { rows } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0], vec!["甲", "乙"]);
                assert_eq!(rows[1], vec!["丙", "丁"]);
            }
            other => panic!("expected table, got {other:?}"),
        }
    }

    #[test]
    fn docx_blank_paragraphs_collapsed() {
        let body = para(None, "第一段").to_string()
            + &para(None, "")
            + &para(None, "")
            + &para(None, "第二段");
        let zip = build_zip(vec![("word/document.xml", docx_xml(&body))]);
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let doc = read_docx(&mut z).unwrap();
        let blanks = doc.blocks.iter().filter(|b| matches!(b, Block::Paragraph { spans } if spans.len()==1 && spans[0].text.is_empty())).count();
        assert_eq!(blanks, 1, "连续空段应折叠为一个，实际 blocks={:?}", doc.blocks);
    }

    fn xlsx_parts(rows_xml: &str) -> Vec<(&'static str, Vec<u8>)> {
        let wb = r#"<workbook><sheets>
            <sheet name="数据" sheetId="1" r:id="rId1"/>
            <sheet name="空表" sheetId="2" r:id="rId2"/>
        </sheets></workbook>"#;
        let rels = r#"<Relationships>
            <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
            <Relationship Id="rId2" Target="worksheets/sheet2.xml"/>
        </Relationships>"#;
        let shared = r#"<sst><si><t>名称</t></si><si><t>昆明</t></si></sst>"#;
        let styles = r#"<styleSheet>
            <numFmts><numFmt numFmtId="176" formatCode="yyyy&quot;年&quot;m&quot;月&quot;"/></numFmts>
            <cellXfs count="3">
                <xf numFmtId="0"/><xf numFmtId="176"/><xf numFmtId="14"/>
            </cellXfs>
        </styleSheet>"#;
        let sheet1 = format!("<worksheet><sheetData>{rows_xml}</sheetData></worksheet>");
        vec![
            ("xl/workbook.xml", wb.as_bytes().to_vec()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes().to_vec()),
            ("xl/sharedStrings.xml", shared.as_bytes().to_vec()),
            ("xl/styles.xml", styles.as_bytes().to_vec()),
            ("xl/worksheets/sheet1.xml", sheet1.into_bytes()),
            ("xl/worksheets/sheet2.xml", b"<worksheet><sheetData/></worksheet>".to_vec()),
        ]
    }

    #[test]
    fn xlsx_grid_shared_dates() {
        let rows = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>"#
            .to_string()
            + r#"<row r="2"><c r="A2"><v>1234.5</v></c><c r="B2" t="s"><v>0</v></c></row>"#
            + r#"<row r="3"><c r="A3" s="1"><v>46023.25</v></c><c r="B3" s="2"><v>46023</v></c></row>"#
            + r#"<row r="4"><c r="A4" t="inlineStr"><is><t>内联</t></is></c></row>"#;
        let zip = build_zip(xlsx_parts(&rows));
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let book = read_xlsx(&mut z).unwrap();
        assert_eq!(book.sheets.len(), 2);
        assert_eq!(book.sheets[0].name, "数据");
        assert_eq!(book.sheets[1].name, "空表");
        let s = &book.sheets[0];
        assert_eq!(s.rows[0][0].text, "名称");
        assert_eq!(s.rows[0][1].text, "昆明");
        assert_eq!(s.rows[1][0].text, "1234.5");
        assert!(s.rows[1][0].numeric);
        // 46023 = 2026-01-01（Excel serial 自 1900 起算）
        assert!(s.rows[2][0].text.starts_with("2026-01-01"), "got {}", s.rows[2][0].text);
        assert!(s.rows[2][0].text.contains("06:00"), "got {}", s.rows[2][0].text);
        assert!(s.rows[2][1].text.starts_with("2026-01-01"));
        assert_eq!(s.rows[3][0].text, "内联");
    }

    #[test]
    fn xlsx_empty_value_cells() {
        let rows = r#"<row r="1"><c r="A1" t="s"/><c r="B1"><v/></c></row>"#;
        let zip = build_zip(xlsx_parts(rows));
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let book = read_xlsx(&mut z).unwrap();
        // 全空行不输出
        assert_eq!(book.sheets[0].rows.len(), 0);
    }

    #[test]
    fn pptx_slide_order_title_lines() {
        let slide1 = r#"<p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>封面标题</a:t></a:r></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld>"#;
        let slide2 = r#"<p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="ctrTitle"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>章节页</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr/></p:nvPr></p:nvSpPr>
            <p:txBody>
                <a:p><a:r><a:t>第一点</a:t></a:r></a:p>
                <a:p><a:pPr lvl="1"/><a:r><a:t>子项目</a:t></a:r></a:p>
            </p:txBody></p:sp>
        </p:spTree></p:cSld>"#;
        // 放映顺序：slide2 在前（rId1 → slide2）
        let zip = build_zip(vec![
            (
                "ppt/presentation.xml",
                r#"<presentation><p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></presentation>"#.as_bytes().to_vec(),
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="slides/slide2.xml"/><Relationship Id="rId2" Target="slides/slide1.xml"/></Relationships>"#.as_bytes().to_vec(),
            ),
            ("docProps/thumbnail.jpeg", vec![0xFF, 0xD8, 0xFF, 0xE0]),
            ("ppt/slides/slide1.xml", format!("<p:sld>{slide1}</p:sld>").into_bytes()),
            ("ppt/slides/slide2.xml", format!("<p:sld>{slide2}</p:sld>").into_bytes()),
        ]);
        let mut z = ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let deck = read_pptx(&mut z).unwrap();
        assert_eq!(deck.slides.len(), 2);
        assert_eq!(deck.slides[0].title, "章节页");
        assert_eq!(
            deck.slides[0].lines,
            vec![(0u8, "第一点".to_string()), (1, "子项目".to_string())]
        );
        assert_eq!(deck.slides[1].title, "封面标题");
        assert!(!deck.thumbnail.is_empty());
        assert!(!deck.thumbnail_is_png);
    }

    #[test]
    fn ole_magic_rejected() {
        let dir = std::env::temp_dir().join(format!("ezfmt_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("legacy.docx");
        std::fs::write(&p, [0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]).unwrap();
        let err = read_office(&p, "docx").unwrap_err();
        assert!(matches!(err, OfficeError::Protected));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unescape_handles_entities_and_cjk() {
        assert_eq!(xml_unescape(b"a&lt;b&amp;c&gt;d"), "a<b&c>d");
        assert_eq!(xml_unescape("&#20013;&#x56FD;".as_bytes()), "中国");
        assert_eq!(xml_unescape(b"&unknown;tail"), "&unknown;tail");
        assert_eq!(xml_unescape("昆明 &amp; 大理".as_bytes()), "昆明 & 大理");
    }

    #[test]
    fn base64_known_vectors() {
        assert_eq!(base64_encode(b"any carnal pleasure"), "YW55IGNhcm5hbCBwbGVhc3VyZQ==");
        assert_eq!(base64_encode(&[0xFF, 0xD8, 0xFF, 0xE0]), "/9j/4A==");
    }

    #[test]
    fn col_ref_index() {
        assert_eq!(col_index_from_ref(b"A1"), 0);
        assert_eq!(col_index_from_ref(b"C4"), 2);
        assert_eq!(col_index_from_ref(b"AA10"), 26);
    }

    #[test]
    fn builtin_dates() {
        assert_eq!(excel_serial_to_datetime(1.0).0, "1900-01-01");
        assert_eq!(excel_serial_to_datetime(43831.0).0, "2020-01-01");
    }
}
