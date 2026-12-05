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

[English](README.md) | 简体中文

EasyZip 用 Rust + Tauri 2 构建：安装包约 6.5 MB（已内置 Win11 一级右键菜单的 MSIX 组件）、原生性能、不夹带浏览器运行时依赖（复用系统 WebView2）。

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

- **格式支持**：ZIP / 7Z 完整读写（LZMA2、AES-256 加密、solid）；RAR4/RAR5 只读（官方 UnRAR 库，支持加密与多卷）；tar 全家桶只读解压（tar / tar.gz / tgz / tar.bz2 / tar.xz / tar.zst 等）；Zstandard（`.zst`）裸帧与 tar-in-zstd 双布局读写
- **并行压缩**：大体积 ZIP 任务按文件多线程并行压缩，吃满多核；Zstandard 内置 `zstdmt` 多线程压缩
- **嵌套归档浏览**：双击压缩包内部的压缩文件即可就地浏览（临时解包，内层包加密时支持输入密码），关闭时自动返回外层归档
- **归档内文件名搜索**：浏览界面即时过滤，非空关键词跨全归档递归匹配（含子目录），键盘导航兼容
- **分卷压缩**：7Z 分卷（`.7z.001/.002…`），与 7-Zip 完全兼容互通；解压时自动拼接、缺卷报错指明缺失卷名
- **资源管理器集成**：Win11 右键一级菜单（MSIX 稀疏包，**安装包已内置**，卸载/重装自动注册与恢复）+ 经典右键动词，无需管理员权限
- **智能快捷操作**：资源管理器选中文件 → `Ctrl+C` → 按 `Ctrl+Alt+Z`，就地生成压缩包；压缩包则就地解压。全程无需打开窗口，常驻后台收纳至系统托盘。热键可在设置中自定义
- **排除规则**：压缩时跳过 `node_modules`、`.git`、`*.log` 等任意 glob 模式（GUI 向导与 CLI `--exclude`）
- **格式互转**：在归档浏览界面一键把包转换为 zip / 7z / tar… 等格式（带进度与取消），CLI 亦有 `convert` 命令（tar 系产物自动命名为 `.tar.zst` 等）
- **SHA-256**：归档浏览顶栏一键计算当前包校验和并复制，CLI 提供 `hash` 命令
- **Office 高保真预览**：docx / xlsx / pptx 双方案预览——内置快速渲染，或调用本机 Office/WPS 转 PDF 高保真呈现
- **从压缩包复制文件**：浏览界面勾选条目 → 资源管理器直接 `Ctrl+V`
- **任务中心、任务栏进度、开机自启**、中英双语、5 套配色主题 + 深浅色
- **CLI**：压缩 / 解压 / 列表 / 剪贴板提取 / hash / convert 全部可用，支持 `--volume` 分卷，脚本化友好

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
# 一键出安装包（自动构建 CLI、打包 NSIS；产物约 6.5 MB）
.\scripts\package.ps1

# 或手动：
cd apps/gui
npm install
npm run tauri build    # 产物在 <workspace-target>/release/bundle/nsis/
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

EasyZip 是本地软件：**不收集、不上传任何用户数据**，无遥测、无崩溃上报、无网络请求。所有设置与临时文件仅保存在本机 `%LOCALAPPDATA%\EasyZip` 与应用数据目录，卸载程序文件时自动清理，用户文档不受影响。

## 许可

采用双许可：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，任选其一。第三方组件许可见 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)。
