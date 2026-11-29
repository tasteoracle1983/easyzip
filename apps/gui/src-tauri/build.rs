fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    // dist 内嵌资源变化时必须重编，否则 exe 里还是旧前端
    println!("cargo:rerun-if-changed=../dist/index.html");
    tauri_build::build()
}
