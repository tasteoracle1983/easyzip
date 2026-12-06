//! core-formats：Office OOXML 原生快速预览解析。
//!
//! 输出结构化数据（块/网格/幻灯片），渲染交由 UI 层。
//! 解析失败一律返回错误，绝不 panic；所有读取有字节上限。

mod office;

pub use office::{
    Block, Cell, DocxDoc, OfficeDoc, OfficeError, PptxDeck, Sheet, Slide, Span, XlsxBook,
    base64_encode, read_office,
};
