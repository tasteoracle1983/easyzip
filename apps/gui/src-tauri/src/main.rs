// 所有逻辑在 lib.rs，此文件仅作为入口（Tauri 2 推荐结构）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    easyzip_gui::run()
}
