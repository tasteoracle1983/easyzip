//! 轻量级中英文案表（M0 骨架，M5 接入 rust-i18n）。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    ZhCn,
    EnUs,
}

pub fn t(lang: Lang, key: &'static str) -> &'static str {
    match (lang, key) {
        (Lang::ZhCn, "app.name") => "EasyZip",
        (Lang::EnUs, "app.name") => "EasyZip",
        (Lang::ZhCn, "action.compress") => "压缩",
        (Lang::EnUs, "action.compress") => "Compress",
        (Lang::ZhCn, "action.extract") => "解压",
        (Lang::EnUs, "action.extract") => "Extract",
        (Lang::ZhCn, "task.done") => "完成",
        (Lang::EnUs, "task.done") => "Done",
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zh_en() {
        assert_eq!(t(Lang::ZhCn, "action.compress"), "压缩");
        assert_eq!(t(Lang::EnUs, "action.compress"), "Compress");
    }
}
