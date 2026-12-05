# EasyZip

<p align="center">
  <b>轻量、极速、高颜值的 Windows 压缩工具</b><br>
  ZIP / 7Z 读写 · RAR / tar 系只读 · 7Z 分卷 · Win11 右键菜单 · 全局热键无感压缩 · Office 文档高保真预览
</p>

<p align="center">
  <a href="https://github.com/tasteoracle1983/easyzip/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tasteoracle1983/easyzip/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-blue">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green">
</p>

EasyZip 用 Rust + Tauri 2 构建：安装包约 3.9 MB、原生性能、不夹带浏览器运行时依赖（复用系统 WebView2）。

## 截图

| 主页 | 归档浏览 |
| --- | --- |
| ![主页](docs/screenshots/home.png) | ![归档浏览](docs/screenshots/archive-browser.png) |

| 任务中心 | 设置 |
| --- | --- |
| ![任务中心](docs/screenshots/task-center.png) | ![设置](docs/screenshots/settings.png) |

| Win11 一级右键菜单 |
| --- |
| ![右键菜单](docs/screenshots/context-menu.png) |

## 功能

- **格式支持**：ZIP / 7Z 完整读写（LZMA2、AES-256 加密、solid）；RAR4/RAR5 只读（官方 UnRAR 库，支持加密与多卷）；tar 全家桶只读解压（tar / tar.gz / tgz / tar.bz2 / tar.xz / tar.zst 等）
- **分卷压缩**：7Z 分卷（`.7z.001/.002…`），与 7-Zip 完全兼容互通；解压时自动拼接、缺卷报错指明缺失卷名
- **资源管理器集成**：Win11 右键一级菜单（MSIX 稀疏包）+ 经典右键动词，无需管理员权限
- **智能快捷操作**：资源管理器选中文件 → `Ctrl+C` → 按 `Ctrl+Alt+Z`，就地生成压缩包；压缩包则就地解压。全程无需打开窗口，常驻后台收纳至系统托盘
- **Office 高保真预览**：docx / xlsx / pptx 双方案预览——内置快速渲染，或调用本机 Office/WPS 转 PDF 高保真呈现
- **从压缩包复制文件**：浏览界面勾选条目 → 资源管理器直接 `Ctrl+V`
- **任务中心、任务栏进度、开机自启**、中英双语、5 套配色主题 + 深浅色
- **CLI**：压缩 / 解压 / 列表 / 剪贴板提取全部可用，支持 `--volume` 分卷，脚本化友好

## 安全设计

- 所有解压入口经过 `core-security::safe_join`（Zip Slip 路径穿越防护，含符号链接）；
- `sevenz-rust2` 锁定 `>= 0.21.1`（CVE-2026-61725）；
- 加密归档的错误密码 / 未提供密码分别有明确提示。

## 安装

从 [Releases](https://github.com/tasteoracle1983/easyzip/releases) 下载 `EasyZip_*-x64-setup.exe` 安装即可（含 GUI、CLI 与右键菜单注册；卸载自动清理全部注册项）。

Windows 安装包通过 **SignPath Foundation** 的开源签名计划进行代码签名（申请审核中）。

## 从源码构建

前置条件：Rust 1.93+、Node.js 22+、Windows 10/11 + WebView2。

```powershell
# 一键出安装包（自动构建 CLI、打包 NSIS）
.\scripts\package.ps1

# 或手动：
cd apps/gui
npm install
npm run tauri build    # 产物在 src-tauri/target/release/bundle/nsis/
```

开发模式与 CLI 示例：

```bash
cargo test --workspace

cargo run -p easyzip-cli -- cli compress ./somedir --output out.7z
cargo run -p easyzip-cli -- cli extract enc.zip --dest ./out --password pw
cargo run -p easyzip-cli -- cli list out.zip

cd apps/gui && npm run dev        # 前端热重载
cargo tauri dev                   # GUI 开发模式
```

> debug 构建的 GUI 走 `devUrl`（需要 Vite 在 1420 端口）。独立运行请加 `--features easyzip-gui/custom-protocol`。详见 [docs/RELEASING.md](docs/RELEASING.md)。

## 目录结构

```
easyzip/
├── apps/
│   ├── cli/                 # CLI 二进制（右键菜单 / 脚本调用）
│   └── gui/                 # Tauri 2 + React 前端
├── crates/
│   ├── core-archive/        # ZIP/7Z 读写 + RAR/tar 系只读 + 7Z 分卷（UnRAR 库）
│   ├── core-security/       # Zip Slip / 符号链接防护
│   ├── core-clipboard/      # CF_HDROP 剪贴板集成
│   ├── core-context/        # 右键菜单注册
│   └── core-i18n/           # 中英文案
├── docs/screenshots/        # README 截图
├── shellext/                # Win11 一级菜单 COM DLL + MSIX 稀疏包
└── scripts/package.ps1      # 一键打包
```

## 隐私

EasyZip 是本地软件：**不收集、不上传任何用户数据**，无遥测、无崩溃上报、无网络请求（唯一例外是检查更新，且默认关闭）。所有设置与临时文件仅保存在本机 `%LOCALAPPDATA%\EasyZip` 与应用数据目录，卸载程序文件时自动清理，用户文档不受影响。

## 许可

采用双许可：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，任选其一。第三方组件许可见 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)。

---

<details>
<summary><b>开发日志（点击展开）</b></summary>

### M6 发布配置

- 版本号 0.3.0、NSIS 打包、CLI 伴随二进制（externalBin）、release 右键菜单路径自动解析
- NSIS 安装钩子：POSTINSTALL 自动注册右键菜单；PREUNINSTALL 清理 HKCU + 卸载 MSIX
- `.github/workflows/release.yml`：打 `v*` 标签自动出安装包；`docs/RELEASING.md` 记录签名路线

### UI / 右键修复

- **深色标题栏**：标题栏等非客户区跟随浅色/深色主题（Tauri `set_theme`，DWM 沉浸式深色）
- **右键图标**：右键动词与"打开方式"列表的图标指向 `easyzip-gui.exe,0`，并注册 `EasyZip.Archive` ProgID + `OpenWithProgids`
- **类 WinRAR 右键菜单**：`.zip` / `.7z` 右键「用 EasyZip 打开 / 解压文件… / 解压到「归档名」文件夹 / 解压到当前文件夹」，多选一次成包

### M5 打磨

- 中英文界面即时切换、主题与语言持久化、`Ctrl/Cmd+O` 快捷键
- 错误提示统一友好化；暂存区分「清理过期」与「全部清理」，占用量实时刷新

### M4.5 RAR 只读支持

- 基于 rarlab 官方 UnRAR 库（`unrar` crate 静态编译），支持 RAR4/RAR5、加密、solid、多卷
- RAR 压缩算法为闭源专利格式，EasyZip 不支持创建/修改 RAR；浏览界面自动隐藏「添加文件 / 删除」入口
- GUI 浏览 / Quick Look 预览 / 双击打开 / 右键解压 / CLI 全部经由同一 `open_reader` 入口

### M4 7Z 支持

- LZMA2、AES-256（含加密头）、非 solid 逐条压缩；压缩进度按字节逐块上报
- 路径穿越防护：7Z 条目同样过 `safe_join` + `ensure_within`（CVE-2026-61725 类样本已覆盖测试）

### M3 系统集成

- 从压缩包复制文件：解压到 `%LOCALAPPDATA%\EasyZip\clip\<id>` → CF_HDROP 写入剪贴板；暂存 5 分钟自动清理、总量超 2 GB 按最旧淘汰
- 右键菜单 HKCU 注册（无需管理员）；`cli clip-info` / `cli clean-clip` 诊断命令

### 里程碑

| 阶段 | 状态 |
| --- | --- |
| M0 脚手架 | ✅ 已完成 |
| M1 ZIP 核心 | ✅ 已完成 |
| M2 GUI 主流程 | ✅ 已完成 |
| M3 系统集成 | ✅ 已完成 |
| M4 7Z 支持 | ✅ 已完成 |
| M5 打磨 | ✅ 已完成 |
| M6 发布 | ✅ 已完成（签名：SignPath 申请中） |

</details>
