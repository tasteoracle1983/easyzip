# 构建环境说明

## 当前状态（2026-11-28，本机实测）

| 项 | 结果 |
| --- | --- |
| Rust 工具链 | ✅ rustc/cargo 1.100.1 已安装（stable-x86_64-pc-windows-msvc） |
| MSVC 链接器 | ✅ Visual Studio 2022 Build Tools 14.44.35207 |
| crates.io 镜像 | ✅ `~/.cargo/config.toml` 已配置 rsproxy.cn |
| 完整 workspace check/test | ✅ 通过 |

## 磁盘空间（2026-11-28 23:14 重要）

本机 **C: 盘接近写满**（200 GB，可用曾降到 0）。`easyzip/target` 一度涨到 8.8 GB，
release 构建直接报 `os error 112 磁盘空间不足`。

实际处理：
1. 删除 `target/`（纯构建缓存，可重建），释放 8.8 GB → 可用约 8.8 GB；
2. 在 C: 上重新执行 release 构建，产物 11 MB，最终可用约 8.0 GB。

后续建议（任选）：
- 定期 `cargo clean`；
- 或用 `CARGO_TARGET_DIR` 把产物放到 D 盘（D: 尚有 118 GB）：

```powershell
$env:CARGO_TARGET_DIR = "D:/easyzip-target"
cargo build --release -p easyzip-gui
```

> 本项目曾尝试用 `.cargo/config.toml` 指向 D:，但当前受沙箱限制写 D: 被拒，已改回默认路径。

## M5 二次打磨（2026-11-29 00:19）

- 用 Pillow 生成正式图标：`apps/gui/src-tauri/icons/icon.ico`（16/32/48/64/128/256 多尺寸）+ `icon.png`，替换此前 1.2 KB 的纯色占位图。
- Win11 Mica：`apply_mica()` 在 `setup` 阶段对主窗口调用 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE=2)`，非 Win11 或 DWM 拒绝时静默忽略；GUI crate 增加 `windows` 依赖（feature `Win32_Graphics_Dwm`）。
- 设置页三处 `notify(String(e))` 改为 `friendlyError()`。
- 踩坑：clippy 的 `collapsible_if` 要求 Mica 里的两层 `if let` 改成 let-chain。
- 磁盘再次告急（C: 0 可用），已删除 `target/debug`（6.6 GB 可重建缓存）后恢复。

## 图标与视觉打磨（2026-11-29 00:27）

- 参考用户提供的深色回纹图，重新设计浅色科技感图标：`apps/gui/src-tauri/icons/icon.png` + 多尺寸 `icon.ico`。浅色圆角底 + 蓝青渐变四向回纹，匹配 Win11 Fluent 风格。
- ~~Win11 Mica 背景~~：实测会导致 WebView2 内容区空白（Tauri 默认窗口未配套透明/背景策略），已回退，保留新图标。
- 构建时 C: 盘曾因 `target/` 写满导致链接失败（link.exe exit 1318），删除 `target/debug`（2.8 GB）后恢复正常；当前保留 release 产物约 2.6 GB，可用约 6.6 GB。

## UI / 右键三项修复（2026-11-29 01:12）

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ |
| `cargo clippy --workspace --all-targets -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ 38 passed |
| `npm run build`（tsc + vite） | ✅ 196.91 KB JS / 14.06 KB CSS |
| release GUI（custom-protocol） | ✅ 12 MB，内嵌 `index-Bw7rbBNj.js` |
| 注册表 `.zip`/`.7z` 各 6 个动词 | ✅ 全部写入，命令指向 release CLI 布局 |
| CLI `--here` / 默认解压 | ✅ 前者到归档所在目录，后者到归档名文件夹，内容一致 |
| CDP 验证 UI 渲染 | ✅ root 有子元素、导航四个按钮齐全、body 5640 字节（上一轮白屏已彻底修复） |
| CDP 点击"深色" | ✅ `document.documentElement` 有 `dark` class，localStorage 存 `"dark"` |
| DWM 标题栏属性 | ✅ `DwmGetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE=20)` 返回 1（深色） |

白屏补充：CDP 验证时用默认 WebView profile 反复报 `0x800700AA 资源在使用中`（强杀进程残留的 profile 锁）；
改用 `WEBVIEW2_USER_DATA_FOLDER` 指向干净目录后启动正常、渲染正常。清理残留进程后用默认 profile 也能正常启动。
这是测试环境的进程残留问题，非代码缺陷。

修复内容：
1. **标题栏主题**：新增 `set_window_theme` command，前端切换浅色/深色/跟随系统时同步调用 Tauri `Window::set_theme`。这只设置 DWM 沉浸式深色（非客户区），不碰 WebView 背景——与之前导致白屏的 `DWMWA_SYSTEMBACKDROP_TYPE`（Mica）是完全不同的属性，安全。
2. **`--open` bug**：右键"用 EasyZip 打开"长期无效——GUI 从未读取 `--open` 参数。新增 `take_launch_intent` command 解析 `--open` / `--extract`，前端启动时据此打开归档或进入解压向导。
3. **类 WinRAR 菜单**：CLI `Gui` 加 `--extract`、`Extract` 加 `--here`；core-context 为 `.zip`/`.7z` 注册 6 个动词（打开 / 解压文件… / 解压到归档名文件夹 / 解压到当前文件夹 / 压缩 ZIP / 压缩 7Z），归档专属动词用 `Position=Top` 置顶。`VERB_PATHS` 20 项。
4. **Win11 一级菜单**：正统方案必须 `IExplorerCommand` COM + MSIX 包身份 + 代码签名，本机无签名证书无法完成。折中方案：设置页「Win11 经典右键菜单」开关，写 HKCU `Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32` 掩码让 Explorer 回退经典菜单，动词进一级菜单。无需管理员，需重启 Explorer 生效；25H2/26H2 可能失效，届时需 Windhawk 等工具。

踩坑：`i18n.ts` 插入文案时 Python 把中文引号里的转义吃掉，导致 TS1005；改用「」全角引号规避。

## M6 验证结果（2026-11-29 00:14）

| 检查 | 结果 |
| --- | --- |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ 37 passed |
| `npm run build` | ✅ 194.42 KB JS |
| release GUI（含 bundle 配置） | ✅ 12 MB（注意：M6 的 bundle.resources/externalBin 会导致白屏，已移除） |
| 注册表 10 个动词 | ✅ 全部写入，命令指向 `target/release/easyzip.exe` |
| GUI 名可执行文件解析 CLI | ✅ 模拟 `easyzip-gui.exe` 注册后，注册表命令指向同目录 `easyzip.exe` |

打包相关的坑：
- Tauri 2.12 的 `tauri-build` 不认识 `bundle.nsis` 字段（那是更新 CLI 的配置），会导致 `cargo check` 直接失败，已移除。
- `externalBin` 要求目标三元组后缀的文件名：`easyzip-x86_64-pc-windows-msvc.exe`；`beforeBuildCommand` 构建 CLI 后复制生成。
- tauri.conf 中的资源路径相对 `apps/gui/src-tauri`，必须是 `../../../target/release/...`。
- 本机无 NSIS 与签名证书，未生成安装包；CI 工作流已配置好，等标签推送即可产出。

## M5 验证结果（2026-11-29 00:06）

| 检查 | 结果 |
| --- | --- |
| `npm run build`（tsc + vite） | ✅ 194.42 KB JS / 13.38 KB CSS |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ **37 passed** |
| release GUI（custom-protocol） | ✅ 前端资源内嵌 |

实现要点：
- 中英文案表在 `apps/gui/src/i18n.ts`，按 key 对齐并用 `{name}` 占位符；语言写入 `localStorage`（`easyzip.lang`），模块初始化时同步读取，避免首帧闪成中文。
- 主题偏好同样用 `localStorage`（`easyzip.theme`，`usePersistedState`）。
- 错误提示统一走 `friendlyError()`：去掉 `(os error N)`，把"找不到文件/拒绝访问/密码错误"翻译成可操作提示。
- 新增 `clean_clip_all` 命令：设置页现在能区分"清理过期"（5 分钟规则）与"全部清理"。
- `Modal` 支持 Esc 关闭，全局 `Ctrl/Cmd + O` 打开压缩包选择框。

## M4 验证结果（2026-11-28 23:52）

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | ✅ |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ **37 passed**（archive 21、security 5、clipboard 7、context 1、i18n 1、其余 2） |
| 7Z 往返（含中文名 / 嵌套 / 空目录） | ✅ 条目名 `资料/中文.txt` 正确，空目录保留 |
| 7Z 加密头 | ✅ 无密码 `list` 报「该 7Z 归档已加密，请提供密码」；错误密码报「密码错误」；正确密码解压通过 |
| 7Z 路径穿越样本 | ✅ `../evil.txt` 条目被 `safe_join` 拒绝，未写出目标目录 |
| 7Z `copy-from` | ✅ 单条目暂存后 CF_HDROP 可跨进程读回 |
| 压缩进度字节回调 | ✅ 最终值等于源字节总数（ZIP/7Z 共用） |
| `--output x.7z` 格式推断 | ✅ 未传 `--format` 也生成合法 7Z（签名 `37 7A BC AF 27 1C`，版本 0.4） |
| 前端 `npm run build` | ✅ 183.94 KB JS / 13.38 KB CSS |
| **跨工具互操作**（py7zr 1.1.4） | ✅ 我们的 7Z（含加密头）被独立实现正确识别：目录 `is_directory=True`、中文名 Unicode 正确、解压字节与源文件一致 |

实现要点：
- 7Z 写入走 `ArchiveWriter::push_archive_entry`，**逐条独立块（非 solid）**：进度线性、单文件提取不必解码整块；代价是压缩率略低。
- 加密顺序与官方 `compress_encrypted` 一致：`[AES256, LZMA2]`（数据先压缩后加密），并开启加密头。
- 压缩进度用 `CountingReader` 包住源文件 `Read`，字节数累加到 `AtomicU64` 后回调；回调类型是 `Arc<dyn Fn + Send + Sync>`，所以 CLI 的节流器必须用 `Mutex<Instant>`（`Cell` 不是 `Sync`）。
- **顺带修掉的真实缺陷**：`collect_files` 过去只展开文件，**嵌套空目录在 ZIP/7Z 里都会丢**。现在它把每个目录也作为条目返回（`is_dir` 字段），写入器 `add_dir` 只写目录条目本身，避免"调用方遍历 + 写入器递归"产生重复条目。
- **跨工具兼容的坑**：`ArchiveEntry::from_path` 只在 Unix 上写 Windows 属性，Windows 上留空。缺 `FILE_ATTRIBUTE_DIRECTORY(0x10)` 时，py7zr（以及部分 7-Zip 版本）会把目录当 0 字节文件，解压后目录变成同名文件。现在写入时显式补 `0x10 / 0x20`（目录/文件），只读位保留。

## M3 验证结果（2026-11-28 23:37）

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | ✅ |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ **31 passed**（archive 15、security 5、clipboard 9、context 1、i18n 1） |
| CF_HDROP 写入后同进程读回 | ✅ 路径逐字一致、多文件计数正确 |
| **跨进程**读回（写入进程退出后） | ✅ 新进程 `cli clip-info` 读到 2 个路径且文件存在 |
| 右键菜单注册 | ✅ 6 个 HKCU 键全部写入，命令模板含 `%*` / `%V` / `%1` |
| 模拟 `%*` 多选压缩 | ✅ 一条命令生成一个 zip（位于源目录同级，按目录名命名），条目正确 |

关键设计点：
- 暂存目录优先级 `EASYZIP_CLIP_DIR` → `%LOCALAPPDATA%\EasyZip\clip` → 系统临时目录，受限环境自动降级
- 剪贴板测试必须串行（全局资源），用 `static Mutex` 加锁，否则互相 `CloseClipboard` 报错
- 退出只清理过期项，避免删掉用户刚复制、尚未粘贴的文件

## M2 GUI 验证结果（2026-11-28 23:08）

| 检查 | 结果 |
| --- | --- |
| `npm install`（npmmirror） | ✅ 136 包，10s |
| `npm run build`（tsc + vite） | ✅ dist 产出：JS 181 KB / CSS 13 KB |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo build -p easyzip-gui` | ✅ 18 MB debug exe |
| 启动冒烟 | ✅ 进程存活 6s，Tauri + WebView2 初始化正常 |
| `cargo test --workspace` | ✅ 25 passed |

### 独立运行的正确构建方式（2026-11-28 23:19 修正）

`cargo build --release -p easyzip-gui` **仍会走 devUrl**，窗口报 `ERR_CONNECTION_REFUSED`，
因为 Tauri 用 `custom-protocol` feature 控制"内嵌前端资源 / 连开发服务器"：

```bash
cargo build --release -p easyzip-gui --features custom-protocol
```

已在 `apps/gui/src-tauri/Cargo.toml` 定义：

```toml
[features]
custom-protocol = ["tauri/custom-protocol"]
```

验证内嵌成功：`grep -a -o "index-[A-Za-z0-9_-]*\.js" target/release/easyzip-gui.exe`
能打印出 `dist/assets` 里的文件名。

M2 结构：
- 后端 `apps/gui/src-tauri/src/lib.rs`：`open_archive` / `start_extract` / `start_compress` / `cancel_task` / `recent_archives` / `register_context_menu`，任务用 `Tasks{ Mutex<HashMap<id, Arc<AtomicBool>>> }` 管理，进度走 `task://update` 事件。
- 前端 `apps/gui/src`：`App.tsx`（路由 + 拖拽 + 模态）、`views/{Home,Browse,Tasks,Settings}.tsx`、`ui.tsx` 基础组件、`api.ts` 封装。
- 依赖新增：`tauri-plugin-dialog` / `tauri-plugin-opener`，`capabilities/default.json` 声明权限。

## M1 验证结果（2026-11-28 22:57）

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --workspace` | ✅ **25 个测试全部通过**（core-archive 7 单元 + 8 集成、core-security 5、clipboard 2、context 1、i18n 1、cli/gui 0） |
| CLI 目录递归 + AES 密码 + 中文文件名 | ✅ 压缩 → 列出 → 无密码报错 → 有密码解压 → 内容一致 |
| 字节级进度 / 速度 / ETA | ✅ 输出 `进度 100.0% 32 B/32 B 822 B/s 用时 0.0s` |

M1 新增能力：
- `collect_files` 递归展开输入路径，保留空目录条目
- ZIP AES-256 写入（`with_aes_encryption`）与读取（`by_index_decrypt`）
- 列表改用 `by_index_data`，加密归档无需密码即可浏览元数据
- 中文名统一走自定义解码（避免 `enclosed_name()` 的 CP437 回退破坏 GBK）
- Ctrl+C 取消（二次强退 130）

## M0 验证结果（2026-11-28 22:49）

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | ✅ 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ 通过（exit 0，仅剩"预声明依赖未引用"警告，不影响退出码） |
| `cargo test --workspace` | ✅ 15 个测试全部通过 |
| `cargo build -p easyzip-cli` | ✅ 通过 |
| CLI 冒烟：压缩→列出→解压→内容校验 | ✅ 通过（含中文内容、字节进度输出） |

修复过的编译问题（zip 9.9 / windows-rs 0.62 API 变化）：
- `SimpleFileOptions<'static, ()>` → `SimpleFileOptions`（0 泛型参数）
- `ZipFileFlags::bits()` → `as_u16()`
- `ZipWriter::finish()` 消耗 `self` → 用 `Option` 包裹 + `take()`
- `with_aes_encryption` 要求 `&'static str` → `Box::leak` 提升密码生命周期
- `CF_HDROP` 在 `Win32::System::Ole`，`SetClipboardData` 接受 `Option<HANDLE>` 且 format 参数为 `u32`
- `HSTRING` 解引用为 `&[u16]`（无 `as_wide()`）

> **安装指南见 `docs/INSTALL_VS_BUILDTOOLS.md`**（安装器已下载到 `.tools/vs_buildtools.exe`）。
> 2026-11-28 实测：自动静默安装因"根安装路径太长 + 非管理员"失败（exit 1），需手动以管理员身份安装，或改用短路径 `C:\VSBT`。

## 阻塞原因

本机没有安装 Microsoft Visual Studio Build Tools（C++ 构建工具），`link.exe` 不存在。
Rust 的 MSVC target 依赖 MSVC 链接器；GNU target 依赖 `gcc`（MinGW-w64），本机也没有。

`cargo check` 在编译 `proc-macro2` / `quote` / `thiserror` 的 build script 时就会触发链接，因此无法完成。

尝试过但失败的方案（供参考，勿重复）：
- `winget install` → 沙箱禁止写 `%LOCALAPPDATA%\Microsoft\WinGet`；
- GitHub Releases 下载 WinLibs MinGW（263 MB）→ 网络太慢，超时；
- `RUSTFLAGS="-C link-arg=-fuse-ld=lld"` → rustc 传给 MSVC link.exe 的参数格式不兼容。

## 解决方案（任选其一）

### 方案 1：安装 Visual Studio Build Tools（推荐）

1. 下载并运行 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
2. 勾选 **"使用 C++ 的桌面开发"**（Desktop development with C++）工作负载
3. 安装完成后，在新的终端中验证：

```powershell
where.exe link.exe
cargo check --workspace
cargo test --workspace
```

### 方案 2：安装 MinGW-w64 + 使用 GNU target

1. 通过 [WinLibs](https://winlibs.com/) 或 MSYS2 安装 MinGW-w64，把 `bin` 加入 PATH
2. 验证 `gcc --version`
3. 使用 GNU target 构建：

```powershell
cargo check --workspace --target x86_64-pc-windows-gnu
cargo test --workspace --target x86_64-pc-windows-gnu
```

> 注意：Tauri 2 在 Windows 上推荐使用 MSVC toolchain，GUI crate 请用方案 1。

## 安装后继续 M0 验证

```powershell
cd easyzip
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p easyzip-cli
cargo run -p easyzip-cli -- cli list --help
```
