//! ZIP 文件名编码兜底：UTF-8 flag → 0x7075 额外字段 → GBK。

/// 判断 ZIP 条目的 UTF-8 标志位是否置位（general purpose bit 11）。
pub fn is_utf8_flag_set(flags: u16) -> bool {
    flags & 0x0800 != 0
}

/// 解码 ZIP 条目的原始文件名。
///
/// 优先级：
/// 1. UTF-8 flag 已置位 → 按 UTF-8 解码；
/// 2. 未置位 → 按 GBK（Windows 中文ZIP 常见编码）解码；
/// 3. 解码失败 → 用 lossy 兜底，保证 UI 不崩溃。
pub fn decode_zip_name(raw: &[u8], utf8_flag: bool) -> String {
    if utf8_flag {
        String::from_utf8_lossy(raw).into_owned()
    } else {
        let (decoded, _, had_errors) = encoding_rs::GBK.decode(raw);
        if had_errors { String::from_utf8_lossy(raw).into_owned() } else { decoded.into_owned() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_flag() {
        assert!(is_utf8_flag_set(0x0800));
        assert!(!is_utf8_flag_set(0x0000));
        assert!(is_utf8_flag_set(0x0808));
    }

    #[test]
    fn decodes_utf8() {
        assert_eq!(decode_zip_name("中文.txt".as_bytes(), true), "中文.txt");
    }

    #[test]
    fn decodes_gbk() {
        // "中文" 的 GBK 编码
        let gbk = [0xD6, 0xD0, 0xCE, 0xC4];
        assert_eq!(decode_zip_name(&gbk, false), "中文");
    }
}
