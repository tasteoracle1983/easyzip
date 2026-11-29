# EasyZip

基于 Rust 的高性能、高颜值 Windows 压缩工具（Windows 10 / Windows 11）。

## 当前状态

**UI / 右键三项修复（最新）**：

- **深色标题栏**：标题栏等非客户区跟随浅色/深色主题（Tauri `set_theme`，DWM 沉浸式深色），不再出现"内容深色、标题栏白条"
- **右键图标**：右键动词与"打开方式"列表的图标改为指向 `easyzip-gui.exe,0`（CLI exe 无图标资源），并注册 `EasyZip.Archive` ProgID + `OpenWithProgids`，像 WinRAR 一样显示图标
- **Win11 一级菜单**：设置页新增「Win11 经典右键菜单」开关。注意：本机 Win11 25H2（build 26200）若该开关不生效，说明微软已在此版本屏蔽此技巧；**真正可靠的一级菜单需要 IExplorerCommand COM DLL + Sparse MSIX 包 + 代码签名**，详见 `docs/RELEASING.md`
- **类 WinRAR 右键菜单**：`.zip` / `.7z` 右键新增「用 EasyZip 打开 / 解压文件… / 解压到「归档名」文件夹 / 解压到当前文件夹」，并修复了"用 EasyZip 打开"长期不生效的 bug（GUI 此前未读取 `--open` 参数）

**M6 发布配置就绪** — 版本号 0.3.0、NSIS 打包、CLI 伴随二进制、release 右键菜单路径：

- 右键菜单注册项从 6 个增加到 **10 个**（新增 ZIP/7Z 两套压缩动词），并自动解析同目录 `easyzip.exe`，不再指向 debug 路径
- Tauri 打包包含 CLI 伴随二进制；`npm run tauri build` 生成 NSIS 安装包
- 新增 `.github/workflows/release.yml` 与 `docs/RELEASING.md`
- **未完成**：本机缺 NSIS / 代码签名证书 / 更新托管，安装包需在 CI 或装好 NSIS 的机器上生成；updater 未启用

M5 打磨（已完成）— 中英文界面、偏好持久化与交互细节：

- **语言切换**：设置页一键切换简体中文 / English，全界面文案（导航、主页、浏览、任务、设置、压缩向导、错误提示）即时生效
- **偏好持久化**：主题与语言写入 localStorage，重启后保持
- **快捷键**：`Ctrl/Cmd + O` 打开压缩包；压缩弹窗 `Esc` 关闭
- **错误提示**：统一友好化，隐藏 `os error` 噪音，给出可操作的说明
- **清理策略**：设置页区分「清理过期」（5 分钟）与「全部清理」，占用量实时刷新

M4.5 RAR 只读支持（已完成）：

- **RAR 打开/浏览/预览/解压**：基于 rarlab 官方 UnRAR 库（`unrar` crate 静态编译），支持 RAR4/RAR5、加密、solid、多卷
- **只读边界**：RAR 压缩算法为闭源专利格式，EasyZip 不支持创建/修改 RAR；浏览界面自动隐藏「添加文件 / 删除」入口
- **加密 RAR**：列目录无需密码，解压时提示"该 RAR 归档已加密，请提供密码"；路径穿越防护与其他格式一致
- **集成点**：GUI 浏览 / Quick Look 预览 / 双击打开 / 右键解压 / CLI `cli list` 与 `cli extract` 全部经由同一 `open_reader` 入口，无需额外配置

M4 7Z 支持（已完成）— ZIP / 7Z 双格式读写：

- **7Z 读写**：LZMA2、AES-256（含加密头）、非 solid 逐条压缩（进度线性、单文件提取快）
- **7Z 加密包**：无密码打开会明确提示"该归档已加密"，错误密码与正确密码分别有对应文案
- **solid 归档**：单次遍历解压，`copy-from` 只解码一遍
- **压缩进度按字节**：ZIP / 7Z 都在压缩过程中逐块上报，不再按文件个数跳变
- **格式自动推断**：GUI 压缩对话框可选 ZIP / 7Z；CLI `--output xxx.7z` 自动用 7Z
- **路径穿越防护**：7Z 条目同样过 `safe_join` + `ensure_within`（CVE-2026-61725 类样本已覆盖测试）

M3 系统集成（已完成）：

- **从压缩包复制文件**：勾选条目 → 解压到 `%LOCALAPPDATA%\EasyZip\clip\<id>` → CF_HDROP 写入剪贴板 → 资源管理器直接 Ctrl+V
  - 暂存 5 分钟自动清理，总量超 2 GB 按最旧淘汰
  - 后台每 60 秒巡检；退出时只清过期项（不删用户刚复制的）
  - 目录条目会连同子项一起带出
- **右键菜单**：HKCU 注册（无需管理员），文件/文件夹/空白处/磁盘四类位置，命令模板用 `%*` 保证多选一次成包
- **"用 EasyZip 打开"**：`cli gui --open` 转交给同目录的 `easyzip-gui.exe`
- **诊断命令**：`cli clip-info` 打印剪贴板当前文件列表，`cli clean-clip` 手动清理

界面能力（M2）：主页/归档浏览（搜索排序多选）/压缩向导/解压向导/任务中心/设置（主题 + 右键菜单 + 暂存占用）。

**31 个测试全部通过**（core-archive 15、core-security 5、core-clipboard 9、core-context 1、core-i18n 1）。

详细技术路线见 `../EasyZip开发说明书_v2.0.md`（工作目录根）。

## 目录结构

```
easyzip/
├── apps/
│   ├── cli/                 # CLI 二进制（右键菜单调用）
│   └── gui/                 # Tauri 2 + React 前端
│       ├── src-tauri/
│       └── src/
├── crates/
│   ├── core-archive/        # ZIP/7Z 读写 + RAR 只读（UnRAR 库）
│   ├── core-security/       # Zip Slip / 符号链接防护
│   ├── core-clipboard/      # CF_HDROP（一期方案 A）
│   ├── core-context/        # HKCU 右键菜单
│   └── core-i18n/           # 中英文案
└── .github/workflows/ci.yml
```

## 本地开发

前置条件：Rust 1.93+、Node.js 22+、Windows 10/11 + WebView2。

```bash
# 只编译 CLI 与核心库（不需要前端依赖）
cargo check --workspace
cargo test --workspace

# CLI 示例
cargo run -p easyzip-cli -- cli compress ./a.txt ./b.txt --format zip --output out.zip
cargo run -p easyzip-cli -- cli compress ./somedir --password pw --output enc.zip
cargo run -p easyzip-cli -- cli compress-here ./somedir
cargo run -p easyzip-cli -- cli list out.zip
cargo run -p easyzip-cli -- cli extract out.zip --dest ./out
cargo run -p easyzip-cli -- cli extract enc.zip --dest ./out --password pw
cargo run -p easyzip-cli -- cli extract out.zip --here          # 解压到归档所在文件夹
cargo run -p easyzip-cli -- gui --open out.zip                  # 打开归档浏览
cargo run -p easyzip-cli -- gui --extract out.zip               # 弹窗选目录解压
cargo run -p easyzip-cli -- cli compress ./docs --output docs.7z
cargo run -p easyzip-cli -- cli list docs.7z
cargo run -p easyzip-cli -- cli extract docs.7z --dest ./out --password pw
cargo run -p easyzip-cli -- cli copy-from out.zip "docs/readme.md"
cargo run -p easyzip-cli -- cli clip-info
cargo run -p easyzip-cli -- register-context-menu

# GUI 开发（热重载）
cd apps/gui
npm install
npm run dev          # Vite 起在 1420
# 另开终端
cargo tauri dev
```

### 直接运行（不进开发模式）

**注意**：debug 构建走 `devUrl`，必须有 Vite 在 1420 端口，否则窗口白屏报
`ERR_CONNECTION_REFUSED`。要独立运行，必须启用 `custom-protocol` feature，
让 `apps/gui/dist` 内嵌进 exe：

```bash
cd apps/gui && npm run build        # 产出 dist
cd ../..
cargo build --release -p easyzip-gui --features custom-protocol
./target/release/easyzip-gui.exe
```

> 用官方 CLI 打包时（`cargo tauri build` / `npm run tauri build`）会自动带上该 feature，
> 无需手动指定。

## 里程碑

| 阶段 | 状态 |
| --- | --- |
| M0 脚手架 | ✅ 已完成 |
| M1 ZIP 核心 | ✅ 已完成 |
| M2 GUI 主流程 | ✅ 已完成 |
| M3 系统集成 | ✅ 已完成 |
| M4 7Z 支持 | ✅ 已完成 |
| M5 打磨 | ✅ 已完成 |
| M6 发布 | ✅ 配置完成（签名/NSIS 待提供） |

## 安全

- 所有解压入口必须经过 `core-security::safe_join`（Zip Slip 防护）；
- `sevenz-rust2` 必须锁 `>= 0.21.1`（CVE-2026-61725）。

## 许可

MIT OR Apache-2.0。详见 `THIRD_PARTY_LICENSES.md`。
