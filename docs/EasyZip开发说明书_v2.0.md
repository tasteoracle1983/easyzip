# EasyZip 开发说明书 v2.0

> 一款基于 Rust 的高性能、高颜值桌面压缩工具：压缩 / 解压缩 / 从压缩包直接复制文件 / 集成 Windows 资源管理器右键菜单。
> 本版在 v1.0 基础上修订，结合 GitHub 可复用项目核查与 Windows 平台事实核验，收敛为 **Windows 10 / Windows 11 专用**。
> 产品已于 2026-12-05 更名为 **EasyZip**（原名 RustZip）。

| 项 | 内容 |
| --- | --- |
| 文档版本 | v2.0.9 |
| 编写日期 | 2026-11-28（最近更新 2026-12-06） |
| 产品版本 | v1.0.0（开源仓库 github.com/tasteoracle1983/easyzip） |
| 基线版本 | v1.0（2026-11-28，桌面 `RustZip开发说明书.md`） |
| 目标平台 | Windows 10（1809/17763 起，推荐 19041+）、Windows 11；x64 主力，ARM64 二期 |
| 平台范围变化 | macOS / Linux 移出本期范围（v1.0 列为二期） |
| 代号 | RustZip |
| 证据核查日期 | 2026-11-28（GitHub API / docs.rs / 微软文档 / crates.io） |

---

## 0. 本版相对 v1.0 的修订摘要

| # | v1.0 的问题 | v2.0 的处理 |
| --- | --- | --- |
| 1 | R3 验收标准写"不落地解压"，方案却是"预解压到临时目录" | 验收标准改为"**用户无需手动选择解压目标，Ctrl+C 后可直接 Ctrl+V 到资源管理器**"；一期采用方案 A，二期评估方案 B |
| 2 | `sevenz-rust2 = "0.5"` | 锁定 `>= 0.21.1`。`<= 0.21.0` 存在 **CVE-2026-61725 / GHSA-qh76-45cr-8xrc** 7z 路径穿越 |
| 3 | 风险清单第 6 条称 CF_HDROP 需剪贴板持有者进程保活 | 修正：非 NULL `hGlobal` 交给系统后**进程退出仍有效**；需保活的是方案 B 的 `IStream` |
| 4 | 5.6 注册代码 `Software\Classes\*` 下直接建子键 | 修正为 `Software\Classes\*\shell\<Verb>`；`unregister` 路径与之对齐 |
| 5 | 右键命令用 `%1` | 改为 `%*`，否则多选文件会启动 N 个进程、生成 N 个压缩包 |
| 6 | 5.5 `DROPFILES` 结构体含 `effects` 字段 | 修正：真实结构只有 `pFiles / pt / fNC / fWide` 四字段、20 字节；`DROPEFFECT` 不属于此结构 |
| 7 | 进度按 entry 计数 | 改为按字节进度，才能真正显示速度与剩余时间 |
| 8 | `arboard` 被列为剪贴板方案 | 删除：arboard 只支持文本/图片，不支持文件剪贴板；文件复制统一走 `windows-rs` |
| 9 | 未涉及系统安全语义 | 新增 Mark-of-the-Web 传播、符号链接条目处理、7z 路径穿越回归测试 |
| 10 | 无复用评估 | 新增第 3 章，给出可复核的 GitHub 候选对照与采用决定 |
| 11 | 11 周路线图偏乐观 | 调整为 13 周，并把安全测试与 Win10/11 双平台矩阵计入 |

---

## 1. 项目概述

### 1.1 产品定位

对标 Bandizip / NanaZip / 7-Zip 的交互体验，用 Rust 重写核心，追求：

- **高性能**：流式 IO、字节级进度、多文件并行压缩、大文件（≥1 GB）稳定、ZIP64 支持；
- **高颜值**：现代化 GUI、深浅主题、流畅动效、Mica 背景（Win11）、Per-Monitor DPI-Aware；
- **Windows 原生集成**：右键菜单、文件关联、资源管理器剪贴板互通、Mark-of-the-Web 传播。

### 1.2 平台基线与依据

| 约束 | 结论 | 依据 |
| --- | --- | --- |
| Windows 10 最低版本 | 1809（17763）；推荐 19041+ | Tauri 2 要求 WebView2，WebView2 自 Win10 1803 起随系统提供；NanaZip 6.0 基线为 19041 |
| Windows 11 | 全版本支持 | WebView2 内置；Mica 在 Win11 原生可用 |
| WebView2 缺失时 | 安装器内置 Evergreen Bootstrapper 引导 | Tauri 官方文档明确 WebView2 为运行时前提 |
| CPU 架构 | x64 一期；ARM64 二期 | 与 NanaZip 的平台策略对齐 |
| 权限 | 默认 per-user（HKCU + `%LOCALAPPDATA%`），不要求管理员 | 与 ArcThumb、HatchZip 的 per-user 安装实践一致 |

### 1.3 需求表（修订）

| 编号 | 需求 | 优先级 | 验收标准（v2.0） |
| --- | --- | --- | --- |
| R1 | ZIP / 7Z 压缩与解压 | P0 | 中文文件名无乱码；1 GB 文件稳定；ZIP64 可用 |
| R2 | 界面美观、现代化 | P0 | 深浅主题、动效、字节级进度；Win11 Mica，Win10 优雅降级 |
| R3 | 从压缩包复制文件到资源管理器 | P0 | **无需手动选目标目录；Ctrl+C 后可直接粘贴**（一期允许临时目录落地） |
| R4 | 右键菜单集成 | P0 | Win10 一级菜单；Win11 可接受"显示更多选项"二级菜单；多选一次成包 |
| R5 | 进度 / 速度 / 剩余时间 | P1 | 按字节计数，大文件进度条持续更新 |
| R6 | 密码压缩包（ZIP AES / 7z AES-256） | P1 | 读写双向可用；错误密码有明确提示 |
| R7 | 分卷压缩包读取 | P2 | 一期仅识别与提示，不保证跨卷流式读取 |
| R8 | 拖拽压缩 | P2 | 文件拖入窗口即建立任务 |
| R9 | Mark-of-the-Web 传播 | P1 | 解压后文件保留来源区域标识 |
| R10 | ARM64 原生构建 | P2 | 二期交付 |

### 1.4 非目标（本期）

- RAR **压缩**：UnRAR 许可明确禁止用于构建 RAR 兼容归档器；RAR 只读解压也放到二期评估；
- 云端上传、局域网共享、移动端；
- macOS / Linux 原生版本。

---

## 2. 技术选型

### 2.1 GUI 框架

| 方案 | 优点 | 缺点 | 结论 |
| --- | --- | --- | --- |
| **Tauri 2.x** | 表达力强、包体小、内存低、前端生态丰富；WebView2 在 Win10 1803+ / Win11 内置 | WebView2 为运行时前提；高级原生视觉需额外处理 | **首选** |
| Slint | 纯 Rust、性能好、有 shell extension 项目实证（ArcThumb） | 组件库与动效表达弱于 Web 栈 | 备选 |
| egui | 纯 Rust、开发快 | 高级视觉效果费力 | 备选 |
| Dioxus / WinUI 3 | 前者桌面成熟度略逊；后者 Win11 原生感最佳 | WinUI 锁定 Windows 且与"Rust 核心"叙事冲突 | 观察 |

### 2.2 压缩引擎

| crate | 用途 | 关键能力 |
| --- | --- | --- |
| `zip` 2.x | ZIP 主引擎 | `name_raw()`、`enclosed_name()`、`FileOptions::with_aes_encryption(AesMode, &str)`；ZIP64 透明处理 |
| `sevenz-rust2` **≥ 0.21.1** | 7Z 主引擎 | LZMA/LZMA2/BZip2/PPMD/COPY + BCJ 过滤器；`aes256` feature 提供 `compress_encrypted` / `decompress_with_password`；`ArchiveReader::for_each_entries` 可做单 entry 流式读取 |
| `flate2` / `zstd` | 底层流与可选格式 | 自定义 entry 处理与 Zstandard |
| `rayon` | 分文件并行压缩 | 注意 ZIP 写入是顺序流，并行用于"预压缩缓冲"阶段 |

### 2.3 系统集成（修正）

| crate | 作用 | 备注 |
| --- | --- | --- |
| `windows` (windows-rs) | CF_HDROP、CFSTR_FILEDESCRIPTOR、COM、ADS（MOTW） | 文件剪贴板唯一推荐路径 |
| `winreg` | HKCU 注册表读写 | 直接、可控；不引 `win-ctx` 也可以 |
| `win-ctx` | 右键菜单注册（可选） | 真实存在（1.4.1），但仅约 5k 下载、380 行，建议仅作参考或直接不用 |
| `walkdir` / `tokio` / `tracing` / `anyhow` | 遍历 / 异步 / 日志 / 错误 | 同 v1.0 |

> 已删除：`arboard`（不支持文件剪贴板）、`clipboard_win`（本方案统一用 windows-rs，避免两套封装）。

### 2.4 最终技术栈

```
┌─────────────────────────────────────────────────────┐
│ 前端：React 18 + TypeScript + TailwindCSS + shadcn/ui │
│       + framer-motion                                │
├─────────────────────────────────────────────────────┤
│ Bridge：Tauri 2（Command + Event）                    │
├─────────────────────────────────────────────────────┤
│ Rust core：                                          │
│   core-archive    trait 化多格式读写                  │
│   core-clipboard  CF_HDROP / 虚拟文件 IDataObject     │
│   core-context    HKCU 注册表 + 多选 %*               │
│   core-security   Zip Slip / 符号链接 / MOTW          │
│   core-i18n       中英文案                            │
├─────────────────────────────────────────────────────┤
│ CLI：clap（同一 exe 既是 GUI 也是 CLI）                │
└─────────────────────────────────────────────────────┘
```

### 2.5 关键版本基线（2026-11-28 编译实测）

> 下表为 M0/M1 实际编译并跑通测试的版本，与 v2.0 初稿的"2.x / 0.58"估计不同，
> 以本表为准。`Cargo.toml` 已按此锁定。

| 依赖 | 实测版本 | 说明 |
| --- | --- | --- |
| `tauri` / `tauri-build` | 2.13.0 / 2.x | 编译通过；运行时需 WebView2 |
| `zip` | **9.9.0** | API 与 2.x 有差异：`SimpleFileOptions` 无泛型参数、`ZipFileFlags::as_u16()`、`finish()` 消耗 self |
| `sevenz-rust2` | **0.27.0** | 满足 ≥ 0.21.1（无 CVE-2026-61725） |
| `windows` | **0.62.2** | `CF_HDROP` 在 `Win32::System::Ole`；`SetClipboardData(u32, Option<HANDLE>)` |
| `winreg` | 0.56.0 | 注册表 |
| `walkdir` / `clap` / `tracing` / `ctrlc` | 2.x / 4.6 / 0.1 / 3.x | 目录遍历、CLI、日志、取消 |
| Rust | 1.100.1 | MSVC target；需 VS 2022 Build Tools |


---

## 3. GitHub 可复用项目评估

> **本章同时作为可复核的复用评估报告。** 方法：先建立项目基线（第 1、2 章），再找出 v1.0 的能力缺口，然后检索 GitHub 候选，按"源码/文档核查（L1）→ 局部实测（L2）→ 集成验证（L3）→ 待验证/不采用（L4）"标注证据等级，最后给出采用决定。本轮**未在本地运行这些项目**，因此最高证据等级为 L1。

### 3.1 候选对照总表

| 仓库 | Stars | 许可 | 具体可复用内容 | 证据 | 决定 |
| --- | --- | --- | --- | --- | --- |
| `hasenbanck/sevenz-rust2` | 128 | Apache-2.0 | 7z 读写、AES-256、多 codec、`for_each_entries` 流式 API、`ExtractLimits` | L1（docs.rs + 仓库元数据） | **直接采用**，锁 ≥ 0.21.1 |
| `zip-rs/zip2` | 392 | MIT | ZIP 读写、`name_raw()` / `enclosed_name()` / `with_aes_encryption` | L1（docs.rs 方法签名） | **直接采用** |
| `M2Team/NanaZip` | 16,421 | NOASSERTION | 产品行为标杆：Win10/11 右键、Mica、MSIX、MOTW 默认传播、文件关联 | L1（README + 元数据） | **只借鉴交互与产品决策，不复制代码** |
| `citrussoda-com/ArcThumb` | 63 | Apache-2.0 | Rust COM shell extension 落地经验：HKCU/HKLM 双 hive 注册、`catch_unwind` 防 Explorer 崩溃、COM Surrogate 重载流程 | L1（README + 目录树） | **借鉴工程实践** |
| `cjee21/IExplorerCommand-Examples` | 20 | MIT | Win11 一级右键菜单 `IExplorerCommand` 示例 | L1（仓库元数据 + topics） | **二期参考实现** |
| `acdvs/winctx-rs` (`win-ctx`) | — | MIT | 右键菜单注册/子菜单封装，支持 `%V`、图标 | L1（crates.io + README） | **不采用**（体积与生态过小，直接用 winreg） |
| `xevrion/hatchzip` | 3,215 | Apache-2.0 | 原地解压设计、Win10/11 右键、RAR 许可处理、per-user 安装 | L1（README + 元数据） | **借鉴设计，不作依赖** |
| `ip7z/7zip` | 4,629 | 无 SPDX | 7-Zip 上游源码 | L1 | **不引入代码**，仅作格式参考 |
| `abhrajyoti-01/UnRAR` | 0 | NOASSERTION | egui 版归档管理器 | L1 | **不采用**（0 star、许可不明） |
| `hivepaas/packwing` | 6 | GPL-3.0 | 并行压缩、安全打开 | L1 | **不采用**（GPL 与分发方式冲突） |

### 3.2 逐项证据与落点

#### 3.2.1 `hasenbanck/sevenz-rust2` — 直接采用（最重要）

- 元数据：`main@576e3f1781e74d6e048eae800306496ac36186a5`，128 stars，Apache-2.0，最后推送 2026-11-28。
- 能力证据（docs.rs）：codec 表含 COPY / LZMA / LZMA2 / BROTLI / BZIP2 / DEFLATE / PPMD / LZ4 / ZSTD，BCJ 系列过滤器齐全；`Password` 类型 + `compress_encrypted` / `decompress_with_password`（feature `aes256`）；`ArchiveReader::open(path, password)` 与 `for_each_entries` 可做流式 entry 读取；`ExtractLimits` 用于不受信任压缩包。
- **安全红线**：GHSA-qh76-45cr-8xrc（CVE-2026-61725，CVSS 6.1）影响 `<= 0.21.0`，`>= 0.21.1` 修复。原因是 `decompress_impl` 直接 `dest.join(entry.name())` 无路径校验。即便升级后，**本项目仍要在 `core-security` 再包一层路径校验**。
- 本地落点：`crates/core-archive/src/sevenz.rs`，封装 `ArchiveReader::for_each_entries` 到统一的 `ArchiveReader` trait。
- 不能照搬：其 `decompress` 便捷函数不做路径校验，不能直接暴露给 UI；solid block 的 entry 解码有顺序依赖，单文件提取不能用"跳过前缀"的朴素做法。

#### 3.2.2 `zip-rs/zip2` — 直接采用

- 元数据：`master@14ded2960736eac53da02675114679892cf686b3`，392 stars，MIT，最后推送 2026-11-28。
- API 证据：`ZipFile::name_raw() -> &[u8]`（原始字节，编码未定义）、`name() -> ZipResult<Cow<str>>`（按 UTF-8 flag 或 CP437 解码）、`enclosed_name() -> Option<PathBuf>`（拒绝绝对路径与 `..`）、`mangled_name()`；`FileOptions::with_aes_encryption(AesMode, &'k str)` 受 `aes-crypto` feature 控制，`compression_level(Option<i64>)` 可用。
- 本地落点：`crates/core-archive/src/zip.rs`、`crates/core-security/src/filename.rs`。
- 不能照搬：v1.0 的 `decode_zip_name(raw, utf8_flag)` 若直接 GBK 解码会漏掉 Info-ZIP Unicode Path 额外字段（0x7075），正确顺序是"先 `name()` → 失败或可疑时用 `name_raw()` + 0x7075 → 再 GBK"。

#### 3.2.3 `M2Team/NanaZip` — 产品行为标杆

- 元数据：`main@93e5e4f76e988210f763e1b84cb0f6bb910741b5`，16,421 stars，许可 NOASSERTION（7-Zip 衍生，许可复杂），最后推送 2026-11-24。
- 证据（README）：从 7-Zip 源码 fork；NanaZip 6.0 要求 Windows 10 2004 (19041)+；支持 Win10/11 资源管理器右键菜单、MSIX 部署、Mica 效果、文件关联、XAML GUI、Per-Monitor DPI-Aware；**默认传播 Mark-of-the-Web 到所有文件**；MSIX 限制导致驱动器右键菜单仅 Win11 22H2+ 显示；找不到菜单时需重启 Explorer 进程。
- 借鉴决定：
  - 平台基线取 19041+ 作为推荐值（最低 1809 仍可运行，但功能降级）；
  - 把 **MOTW 传播**加入 P1；
  - 设置页提供"重启资源管理器"按钮；
  - Windows 11 菜单降级策略与用户沟通方式照此处理。
- 不采用代码：C++/WinRT + NOASSERTION 许可，任何源码复制都会带来许可与维护负担。

#### 3.2.4 `citrussoda-com/ArcThumb` — Rust COM 工程实践

- 元数据：`develop@3166a4af3f4950b3d4b4f74977a7952b82992860`，63 stars，Apache-2.0，最后推送 2026-11-09。
- 证据（README）：Rust 编写的 Windows 资源管理器 shell extension（`IThumbnailProvider` / `IPreviewHandler`）；默认 per-user 安装到 `%LOCALAPPDATA%\Programs\`，无需管理员，提权则装到 `%ProgramFiles%`；Windows Sandbox 等高完整性 Explorer 会忽略 HKCU CLSID；每个 COM 入口用 `catch_unwind` 包裹防止解码 panic 拖垮 Explorer / `prevhost.exe`；DLL 被 explorer / dllhost / prevhost 占用需重启这些进程才能升级；使用 windows-rs + zip / unrar / sevenz-rust / tar + Slint。
- 借鉴决定（二期做 `IExplorerCommand` 时）：
  1. COM 入口全部 `catch_unwind`；
  2. 注册/卸载走安装器调用的 CLI 子命令，安装器本身不写 CLSID；
  3. 提供 `--install` / `--uninstall` 与"重启 Explorer"入口；
  4. 卸载时 best-effort 清理 HKCU + HKLM 两处。

#### 3.2.5 `cjee21/IExplorerCommand-Examples` — 二期菜单参考

- 元数据：`main@13c90154a22c5b596efc01afa07c79ea5e79c244`，20 stars，MIT，最后推送 2026-08-20。
- 证据：仓库描述为 Windows 文件资源管理器 `IExplorerCommand` 上下文菜单扩展示例；topics 明确 `windows-10` / `windows-11` / `cppwinrt`；另有 `spakov/GenericShellEx`（2025-08）可作通用实现参考。
- 决定：二期实现 Win11 一级菜单时移植其注册结构到 windows-rs；MIT 许可允许参考结构，但仍需独立实现。

#### 3.2.6 `acdvs/winctx-rs` — 不采用

- `win-ctx` 1.4.1：2025-06 更新，约 5k 总下载、380 行代码，支持创建/编辑菜单项与子菜单，`ActivationType::{Folder, Background}`，可切换 pre-Win11 菜单；无管理员权限需求时工作正常。
- 不采用理由：v1.0 已有可直接控制的 winreg 方案；为一个注册表写操作引入小众依赖不划算。保留在参考清单中，若后续要快速做菜单原型可临时使用。

#### 3.2.7 `xevrion/hatchzip` — 借鉴设计

- 元数据：`main@b84d5ae689014fcc323187d55016eddd6f9eef9f`，3,215 stars，Apache-2.0，最后推送 2026-11-28。
- 证据（README）：ZIP/7z/RAR/tar/分卷**原地解压**——保存索引到旁文件，从归档尾部逐步提取并截断文件；Windows 10/11 x64 安装包 per-user 无需管理员并添加右键菜单，**Win11 菜单在"显示更多选项"下**；RAR 使用 UnRAR C++ 源码并随发布附 `LICENSE-UNRAR`；只解压不创建归档。
- 借鉴决定：
  1. 一期 Win11 二级菜单的用户沟通直接沿用此模式；
  2. "原地解压/节省磁盘"作为 P2 候选特性记录，不进入一期；
  3. 绝不把 UnRAR 代码用于任何写 RAR 的功能。

#### 3.2.8 明确不采用

- `ip7z/7zip`：无 SPDX 许可，源码许可复杂；仅作格式行为参考。
- `abhrajyoti-01/UnRAR`：0 star、NOASSERTION 许可，不足以支撑产品依赖。
- `hivepaas/packwing`：GPL-3.0，与计划的分发方式（闭源二进制 + NSIS 安装包）不相容。

### 3.3 许可义务清单

| 组件 | 许可 | 义务 |
| --- | --- | --- |
| zip 2.x | MIT | 保留版权声明与许可文本 |
| sevenz-rust2 | Apache-2.0 | 保留 NOTICE、许可文本；修改文件标注变更 |
| Tauri 2 / React / Tailwind | MIT / Apache-2.0 | 保留许可文本；前端依赖生成 `THIRD_PARTY_LICENSES.md` |
| NanaZip / 7-Zip | 不复制代码 | 仅借鉴交互与产品决策 |
| UnRAR（若二期启用） | UnRAR 自有许可 | 仅可解压；随发布附 `LICENSE-UNRAR`；不得用于创建 RAR 归档器 |

---

## 4. 整体架构设计

### 4.1 进程模型

**单 exe、三模式**（v1.0 为双模式）：

- **GUI 模式**：双击或"用 RustZip 打开"进入，加载 Tauri WebView；
- **CLI 模式**：右键菜单调用 `rustzip.exe cli ...`，无界面秒响应；
- **Tray 常驻模式（仅方案 B 启用）**：持有 `IDataObject` / `IStream`，Explorer 粘贴时按需读取。一期方案 A 不需要。

三者共享 `core-*` crate。

### 4.2 模块依赖图

```
        ┌──────────┐        ┌──────────┐
        │   GUI    │        │   CLI    │
        │ (tauri)  │        │  (clap)  │
        └────┬─────┘        └────┬─────┘
             └───────┬───────────┘
                     ▼
             ┌───────────────┐
             │ core-archive  │  trait: ArchiveReader/Writer
             │  ├ zip.rs     │  (zip 2.x)
             │  └ sevenz.rs  │  (sevenz-rust2 ≥0.21.1)
             └──┬─────────┬──┘
                ▼         ▼
     ┌──────────────┐  ┌──────────────┐
     │core-clipboard│  │ core-context │
     │ CF_HDROP /   │  │ HKCU 注册    │
     │ IDataObject  │  │ %* 多选      │
     └──────────────┘  └──────────────┘
                │
                ▼
     ┌──────────────────────────┐
     │ core-security            │
     │ Zip Slip / symlink / MOTW│
     └──────────────────────────┘
```

### 4.3 关键设计决策

| 决策 | 说明 |
| --- | --- |
| 归档格式抽象 | `ArchiveFormat` enum + `Reader`/`Writer` trait；新增格式只实现 trait |
| 进度上报 | 按**字节**发送 Tauri Event；前端算百分比/速度/ETA |
| 取消机制 | `Arc<AtomicBool>` + 每 64 KiB 检查一次 |
| 任务队列 | `tokio::task::JoinSet`；IO 全部 `spawn_blocking` |
| 配置存储 | `%APPDATA%\RustZip\config.toml`（`directories` crate） |
| 日志 | `tracing-appender` 按天滚动，保留 30 天 |
| 安全 | 所有解压入口强制经 `core-security` 校验；符号链接默认拒绝 |

---

## 5. 功能模块详细设计

### 5.1 压缩模块

流程同 v1.0，补充三点：

1. **路径规范化**：entry 相对路径统一 `/` 分隔符；拒绝 `..`、绝对路径与盘符前缀；
2. **并行策略**：`rayon` 并行压缩各文件到缓冲，由单一 writer 顺序落盘；避免多 writer 争用；
3. **ZIP64**：由 zip crate 自动处理，但需在 UI 对 > 4 GB 归档给出提示。

### 5.2 解压模块

1. 打开归档 → 读目录 → 前端展示文件树；
2. 目标路径由用户提供；
3. 逐个 entry 流式写出，**双重路径校验**：
   - ZIP：`ZipFile::enclosed_name()`；
   - 7z：即使 `sevenz-rust2 ≥ 0.21.1` 已修复，仍用 `canonicalize` + `starts_with(dest_root)` 再校验；
4. **符号链接**：默认拒绝，设置页可显式开启；
5. **MOTW**：解压后对每个文件写入 `Zone.Identifier` ADS（来自源归档的 MOTW 或用户设置）；
6. 密码错误中断并提示重试。

### 5.3 R3：从压缩包复制文件（核心亮点，方案已修订）

#### 5.3.1 三方案对照

| | A 临时目录 + CF_HDROP | B 虚拟文件 IDataObject | C 混合 |
| --- | --- | --- | --- |
| 落盘 | 是（临时） | 否 | 小文件否 / 大文件是 |
| 稳定性 | 高 | 中（依赖 Explorer 与进程保活） | 中 |
| 进程保活 | 不需要 | 必须常驻 | 必须常驻 |
| 复杂度 | 低 | 高 | 最高 |
| 决定 | **一期采用** | 二期评估 | 备选 |

验收标准已按方案 A 改写；这不影响用户感知（粘贴即可），但文档不得再写"不落地"。

#### 5.3.2 方案 A 流程

1. 用户选中 entry → Ctrl+C；
2. 后端解压到 `%LOCALAPPDATA%\RustZip\clip\<uuid>\`；
3. 用 `CF_HDROP` 把临时文件路径写入剪贴板；
4. 用户 Ctrl+V → Explorer 从临时目录复制到目标；
5. 清理：延迟 5 分钟 + 退出时全量清理 + 超过 2 GB 按 LRU 淘汰。

**重要事实修正**：`SetClipboardData(CF_HDROP, hGlobal)` 传入非 NULL 句柄成功后，所有权归系统，源进程退出后数据仍有效；不需要 tray 保活。要保活的是**临时文件**，不是剪贴板句柄。因此清理延迟是正确设计，风险表第 6 条应删除。

#### 5.3.3 二期方案 B 要点

- 使用 `CFSTR_FILEDESCRIPTOR` + `CFSTR_FILECONTENTS`；
- 每个 `FILEDESCRIPTOR` 对应一个 `FORMATETC.lIndex`；
- 内容用 `TYMED_ISTREAM`，`IStream` 是活对象，源进程退出后 Explorer 无法读取 → 需要 tray 常驻；
- 微软文档明确这是"传输非文件系统 Shell 对象的首选方式"，是真正的不落地。

### 5.4 右键菜单模块

**注册位置（全部 HKCU，无需管理员）**：

| 位置 | 用途 |
| --- | --- |
| `Software\Classes\*\shell\<Verb>` | 所有文件 |
| `Software\Classes\Directory\shell\<Verb>` | 文件夹 |
| `Software\Classes\Directory\Background\shell\<Verb>` | 空白区域 |
| `Software\Classes\Drive\shell\<Verb>` | 磁盘根 |

**命令模板（修正多选）**：

```
"D:\Program Files\RustZip\rustzip.exe" cli compress %* --format zip
```

`%*` 保证多选文件一次传入、生成一个压缩包；`%1` 只取第一个，属功能 bug。

**Windows 11**：注册表方式落在"显示更多选项"二级菜单；一期接受并在 README 写明，二期用 `IExplorerCommand` COM（参考 3.2.5）进入一级菜单。

**卸载**：设置页按钮 / 安装器调用 `rustzip.exe cli unregister-context-menu`，反向删除上述键；提供"重启资源管理器"入口。

### 5.5 GUI 模块

页面清单保持 v1.0（主页 / 归档浏览 / 压缩配置 / 解压配置 / 任务中心 / 设置），补充：

- Win11 用 Mica，Win10 降级为纯色背景；
- 设置页新增：右键菜单开关、重启资源管理器、MOTW 策略、符号链接策略；
- 视觉规范同 v1.0（主色 `#3B82F6`，强调 `#10B981`，圆角 10px）。

### 5.6 国际化 / 配置 / 日志

同 v1.0（`rust-i18n` / `serde+toml` / `tracing`）。

---

## 6. 核心代码修正参考

> 本节只列 v1.0 中**必须修正**的关键点，不给整段可复制代码。

### 6.1 DROPFILES 结构（修正）

```rust
#[repr(C)]
struct DropFiles {
    p_files: u32,      // 文件列表偏移 = size_of::<DropFiles>() = 20
    x: u32,
    y: u32,
    f_nc: i32,         // 0
    f_wide: i32,       // 1 = Unicode
}
// 路径列表：UTF-16，每个路径后 \0，整体再补一个 \0
// SetClipboardData(CF_HDROP, HGLOBAL) 成功后不得 GlobalFree
```

### 6.2 注册表注册（修正）

```rust
let all_files = hkcu.create_subkey("Software\\Classes\\*\\shell\\RustZip.CompressZip")?;
// command 子键：
// "D:\\Program Files\\RustZip\\rustzip.exe" cli compress %* --format zip
```

`unregister` 必须删除完全相同的路径集合。

### 6.3 字节级进度

在 `on_progress(done_bytes, total_bytes)` 中累计 entry 解压字节；前端用 `done/total` 与滑动窗口计算 B/s 与 ETA。

### 6.4 中文文件名兜底顺序

```
name() → 若 UTF-8 flag 未置位，尝试 0x7075 Unicode Path 额外字段 → name_raw() + GBK
```

### 6.5 7z 安全解压封装

```rust
let reader = ArchiveReader::open(path, Password::from(password))?;
let dest = dest_root.canonicalize()?;
reader.for_each_entries(|entry, src| {
    let out = dest.join(entry.name());       // 仍需自行校验
    let out = out.canonicalize().unwrap_or(out);
    anyhow::ensure!(out.starts_with(&dest), "unsafe entry path");
    // 流式写出并累计字节进度
    Ok(true)
})?;
```

### 6.6 CLI 多路径

```rust
Compress { paths: Vec<String>, #[arg(long, default_value = "zip")] format: String }
```

### 6.7 MOTW

写入 `Zone.Identifier` ADS（`:Zone.Identifier:$DATA`），`ZoneId=3`（Internet）；值来自归档来源或设置。

---

## 7. 开发路线图（修订）

| 里程碑 | 目标 | 周期 | 交付 |
| --- | --- | --- | --- |
| **M0** | Workspace / Tauri 空窗 / CI / Win10+Win11 双环境 | 1 周 | 可运行空壳 |
| **M1** | ZIP 核心：读写 / GBK / AES / enclosed_name / 字节进度 / 取消 | 3 周 | CLI 可用 |
| **M2** | GUI 主流程：归档浏览 + 压缩/解压向导 + 任务中心 | 3 周 | Beta |
| **M3** | 系统集成：HKCU 右键 + `%*` 多选 + CF_HDROP 复制 | 2 周 | 功能完整版 |
| **M4** | 7z：sevenz-rust2 ≥0.21.1 + solid block 进度 + CVE 回归 | 2 周 | 双格式 |
| **M5** | 打磨：i18n / 主题 / MOTW / 清理策略 / 错误提示 | 1 周 | RC |
| **M6** | 发布：NSIS + 签名 + updater + 许可清单 | 1 周 | v1.0 |

**关键路径**：M1 → M2 → M3。M4 与 M5 可视人力并行。
**较 v1.0 多 2 周**：M1 增加中文/加密用例验证，M4 增加 7z 流式进度与安全回归。

---

## 8. 工程规范

同 v1.0：`cargo fmt` + `cargo clippy -- -D warnings`；API 返回 `Result`；关键路径 `tracing`；单测覆盖率 ≥ 70%（Zip Slip、中文编码、7z CVE 用例必测）；Conventional Commits。

---

## 9. 构建、测试与发布

### 9.1 测试矩阵

| 维度 | 覆盖 |
| --- | --- |
| 系统 | Windows 10 1809、Windows 10 19041+、Windows 11 22H2+ |
| 架构 | x64（ARM64 二期） |
| 格式 | ZIP（Store/Deflate/Zstd/AES）、7z（LZMA2/BCJ/AES） |
| 安全 | `../` 穿越、绝对路径条目、7z CVE-2026-61725 PoC、符号链接条目 |
| 编码 | GBK 无 flag、UTF-8 flag、0x7075 额外字段 |
| 大文件 | 1 GB 单文件、ZIP64、取消与恢复 |

### 9.2 发布产物

- `RustZip-Setup-x64.exe`：NSIS，per-user 安装，含右键菜单注册与 WebView2 bootstrapper；
- `RustZip-Portable-x64.zip`：便携版，设置页手动注册；
- `THIRD_PARTY_LICENSES.md`：依赖许可清单。

代码签名：建议 OV 证书，降低 SmartScreen 拦截。

---

## 10. 风险清单（更新）

| # | 风险 | 应对 |
| --- | --- | --- |
| 1 | Zip Slip | ZIP 用 `enclosed_name()`；7z 升级到 ≥0.21.1 并自行 `canonicalize + starts_with` |
| 2 | 中文文件名乱码 | `name()` → 0x7075 → GBK 兜底；固定样本测试 |
| 3 | 大文件 OOM | 全程 `BufReader/BufWriter` + `io::copy`，禁止 `read_to_end` |
| 4 | 注册表权限失败 | 只写 HKCU；便携版提供重新注册按钮 |
| 5 | Win11 新右键菜单看不到 | 一期接受"显示更多选项"；二期 `IExplorerCommand` COM |
| 6 | 临时文件被提前清理导致粘贴失败 | 5 分钟延迟 + 退出清理 + LRU；UI 提示"复制内容有效期" |
| 7 | 7z 兼容性 | 采用 `sevenz-rust2` 多 codec；非标准实现记录为已知限制 |
| 8 | RAR 许可 | 明确不写 RAR；二期只读解压须附 UnRAR 许可 |
| 9 | 杀毒软件误报 | 数字签名 + 开源 + 白名单提交 |
| 10 | GUI 冻结 | 所有 IO 走 `spawn_blocking` |
| 11 | WebView2 缺失 | 安装包内置 Evergreen Bootstrapper |
| 12 | COM 扩展崩溃 Explorer（二期） | 每个 COM 入口 `catch_unwind`；参考 ArcThumb |
| 13 | MOTW 丢失导致安全降级 | 解压后写 `Zone.Identifier` ADS |
| 14 | 多选右键生成多个包 | 使用 `%*` 并测试多选场景 |

---

## 11. 决策状态

| # | 决策点 | 状态 | 结论 / 待确认 |
| --- | --- | --- | --- |
| 1 | R3 是否必须"真不落地" | **已定案（2026-11-28）** | **一期采用方案 A**：临时目录 + CF_HDROP，验收口径为"用户无需手动选目标目录，Ctrl+C 后可直接粘贴"。方案 B / A′ 留待二期评估，一期不做最小实验。 |
| 2 | 7z 是否与 ZIP 同期 | 待确认（默认） | M1 仅 ZIP，M4 加 7z；同期做则 M1 +1–2 周 |
| 3 | Win11 一级菜单是否一期做 | 待确认（默认） | 一期接受二级菜单；改一期做则新增 COM 模块 +2–3 周 |
| 4 | 投入强度 | 待确认（默认） | 按 13 周全职估算；业余开发按 1.5–2 倍估算 |

---

## 12. 附录

### 12.1 核查来源（2026-11-28）

**GitHub 仓库（固定提交）**

- `hasenbanck/sevenz-rust2` @ `576e3f1781e74d6e048eae800306496ac36186a5`
- `zip-rs/zip2` @ `14ded2960736eac53da02675114679892cf686b3`
- `M2Team/NanaZip` @ `93e5e4f76e988210f763e1b84cb0f6bb910741b5`
- `cjee21/IExplorerCommand-Examples` @ `13c90154a22c5b596efc01afa07c79ea5e79c244`
- `citrussoda-com/ArcThumb` @ `3166a4af3f4950b3d4b4f74977a7952b82992860`
- `xevrion/hatchzip` @ `b84d5ae689014fcc323187d55016eddd6f9eef9f`
- `acdvs/winctx-rs` @ `5ae0624fe34d9ded3e5d82422f3313933868c46b`

**安全公告**

- [GHSA-qh76-45cr-8xrc / CVE-2026-61725](https://github.com/hasenbanck/sevenz-rust2/security/advisories/GHSA-qh76-45cr-8xrc)

**官方文档**

- [Tauri 2 前置条件](https://v2.tauri.app/start/prerequisites/)
- [zip::read::ZipFile](https://docs.rs/zip/latest/zip/read/struct.ZipFile.html)
- [zip::write::FileOptions](https://docs.rs/zip/latest/zip/write/struct.FileOptions.html)
- [sevenz-rust2](https://docs.rs/sevenz-rust2/latest/sevenz_rust2/)
- [Windows Shell 剪贴板格式](https://learn.microsoft.com/en-us/windows/win32/shell/clipboard)

### 12.2 证据等级说明

| 等级 | 含义 | 本轮状态 |
| --- | --- | --- |
| L1 源码/文档核查 | 阅读实现、许可、文档，未运行 | 本轮所有候选均为此级 |
| L2 局部实测 | 特定版本与样本验证部分行为 | 待开发阶段执行 |
| L3 集成验证 | 接入本项目并通过回归 | 未开始 |
| L4 待验证 / 不采用 | 写清缺失证据或不匹配原因 | 见 3.2.6、3.2.8 |

### 12.3 变更日志

| 版本 | 日期 | 变更 |
| --- | --- | --- |
| v1.0 | 2026-11-28 | 首版：架构、选型、里程碑、代码示例 |
| v2.0 | 2026-11-28 | 平台收敛到 Win10/11；修正 R3 与 6 处技术错误；新增 GitHub 复用评估、安全章节与 13 周路线图 |
| v2.0.1 | 2026-11-28 | R3 一期方案定案为 A（临时目录 + CF_HDROP）；决策表更新 |
| v2.0.2 | 2026-11-28 | M0/M1 编译实测后校正依赖版本（zip 9.9.0、sevenz-rust2 0.27.0、windows 0.62.2、tauri 2.13.0） |
| v2.0.3 | 2026-11-28 | M4 落地：7Z 读写（非 solid 逐条块、AES-256 头加密、字节级进度）；`collect_files` 现包含目录条目，修复嵌套空目录丢失 |
| v2.0.4 | 2026-11-29 | M5 落地：中英文界面、主题/语言偏好持久化、友好错误提示、清理策略与快捷键打磨 |
| v2.0.5 | 2026-11-29 | M6 配置就绪：版本 0.3.0、NSIS/CLI 伴随二进制、10 个右键动词与 release 路径修正；签名与 updater 待用户提供前置条件 |
| v2.0.6 | 2026-11-29 | 标题栏跟随深色主题；修复 GUI 未读 `--open` 的 bug；`.zip`/`.7z` 新增类 WinRAR 四动词；设置页提供 Win11 经典菜单开关（COM+MSIX 正统方案需签名，暂不可行） |
| v2.0.7 | 2026-11-29 | 修复右键图标：动词 Icon 指向 `rustzip-gui.exe,0`（CLI 无图标资源），注册 `RustZip.Archive` ProgID + OpenWithProgids；记录 Win11 25H2 经典菜单开关可能失效，正统方案为 IExplorerCommand + Sparse MSIX + 签名 |
| v2.0.8 | 2026-12-05 | M6 完成：品牌更名 EasyZip；IExplorerCommand COM DLL + Sparse MSIX（自签证书）落地上线 Win11 一级菜单；7Z 分卷、tar 系只读、ZSTD 双布局、排除规则、格式互转、SHA-256、任务中心；发布 v0.3.0（NSIS + Defender 排除坑、draft release 流程） |
| v2.0.9 | 2026-12-06 | P0/P1/P2 优化全量落地：i18n 架构 v2（core-i18n）、全局热键 Ctrl+Alt+Z（剪贴板 CF_HDROP）+ 常驻托盘、并行压缩（zip 两阶段 + zstdmt）、嵌套归档浏览（含内层加密包）、真实进度（互转/哈希接任务中心可取消）、归档内文件名搜索、Office 高保真预览（Office/WPS COM 转 PDF）。版本 1.0.0：MSIX 稀疏包内置进 NSIS 安装包（POSTINSTALL 注册、卸载重装自动恢复），signtool 改用 /sha1 指定证书（/n 匹配错证书报 0x8007000b），GUI 版本号改 getVersion() 动态读取。61 测试全绿 |

---

*本文档的证据核查日期为 2026-11-28。依赖版本与安全公告会随时间变化，实施前请按 12.1 的链接复核最新版本。*
