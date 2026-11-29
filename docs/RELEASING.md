# EasyZip 发布流程（M6）

本文说明如何把当前代码打成 Windows 安装包，以及签名和自动更新还缺什么。

## 1. 前提

| 依赖 | 用途 | 本机状态 |
| --- | --- | --- |
| Rust stable + `rustfmt` / `clippy` | 编译 CLI 与 GUI | ✅ 已装 |
| Visual Studio Build Tools（C++ 桌面开发） | MSVC 链接器 | ✅ 已装 |
| Node.js 22 + npm | 前端构建与 Tauri CLI | ✅ 已装 |
| WebView2 Runtime | GUI 运行时（Win10 需确认；Win11 通常自带） | ✅ 本机可用 |
| **NSIS** | Tauri 打 `.exe` 安装包 | ❌ 本机未装，需安装 |
| 代码签名证书（可选但强烈建议） | 去掉 SmartScreen 警告 | ❌ 未提供 |
| 更新服务器 + 签名密钥（可选） | 自动更新 | ❌ 未提供 |

安装 NSIS（需要管理员权限）：

```powershell
winget install --id NSIS.NSIS --accept-package-agreements --accept-source-agreements
```

> GitHub Actions 的 `windows-latest` 已带 NSIS，云端打包不需要本地安装。

## 2. 本地打安装包（推荐：一键脚本）

```powershell
.\scripts\package.ps1          # 完整流程
.\scripts\package.ps1 -SkipBuild   # 复用已有 target\release\easyzip.exe
```

脚本做的事：

1. 停掉正在运行的 easyzip-gui.exe（避免 release exe 被占用）；
2. `cargo build --release -p easyzip-cli`；
3. 把 `easyzip.exe` 复制到 `apps/gui/src-tauri/binaries/easyzip-<target-triple>.exe`（`externalBin` 约定位置，已加入 `.gitignore`）；
4. `npm run tauri build`：beforeBuildCommand 重建前端 + 内嵌资源，cargo release（custom-protocol），NSIS 打包；
5. 若设置了 `SIGN_PFX_PATH` / `SIGN_PFX_PASSWORD` 环境变量，用 signtool 签 CLI exe 与 setup.exe。

配置位于 `apps/gui/src-tauri/tauri.conf.json` 的 `bundle` 段：
`targets: ["nsis"]`、`externalBin: ["binaries/easyzip"]`、
`windows.nsis.installerHooks: "./installer-hooks.nsh"`。

产物：`target/release/bundle/nsis/EasyZip_<version>-x64-setup.exe`。

## 3. 右键菜单：安装即注册，卸载即清理

NSIS 钩子（`apps/gui/src-tauri/installer-hooks.nsh`）已实现自动化：

- **POSTINSTALL**：运行包内 `easyzip.exe register-context-menu`，自动写入 HKCU
  ProgID（`EasyZip.Archive`）+ zip/7z/rar 动词 + OpenWithProgids，无需管理员；
- **PREUNINSTALL**：
  1. `easyzip.exe unregister-context-menu` 清掉 ProgID/动词/OpenWithProgids；
  2. 删除 10 个 EasyZip shell 扩展 CLSID（HKCU）；
  3. `Remove-AppxPackage` 卸载稀疏 MSIX 包 `EasyZip.ContextMenu`（未安装则跳过）。

满足 SignPath「卸载必须可回滚」的合规要求。开发期手工注册的残留也会被清掉。

若需要在设置页手动重注册：安装目录下运行
`easyzip.exe register-context-menu`（GUI 设置页的「资源管理器集成」同样可用）。

## 4. 代码签名（计划：SignPath Foundation 免费开源签名）

项目为 MIT/Apache-2.0 公开仓库，符合 SignPath Foundation 免费签名资格（OV 级）。
发布者将显示为 SignPath Foundation；每版本需人工批准；审核周期 1–4 周。
签名 API 接入时，替换 `scripts/package.ps1` 的 PFX 占位段即可。

临时/本地签（有 PFX 时）：

```powershell
$env:SIGN_PFX_PATH = "C:\path\to\cert.pfx"
$env:SIGN_PFX_PASSWORD = "CERT_PASSWORD"
.\scripts\package.ps1
```

注意：需要签名的产物不止 setup.exe——包内 `easyzip.exe`（externalBin）、
`EasyZipShellExt.dll`、稀疏 MSIX 都要单独签，setup.exe 由 Tauri/NSIS 产出后再签。

> EV 证书自 2024 年起不再绕过 SmartScreen，与 OV 信誉积累流程相同，无需为消除
> 警告购买 EV。Azure Trusted Signing 个人仅限美国/加拿大。

## 5. 自动更新（当前未启用）

Tauri 2 自动更新需要三样东西，目前都缺：

1. 一对更新签名密钥：

   ```powershell
   cd apps/gui
   npm run tauri signer generate -- -w "$HOME/.tauri/easyzip.key"
   ```

2. 在 `tauri.conf.json` 的 `bundle` 段填 `updater.pubkey`（公钥；**私钥绝不入库**）和
   `updater.endpoints`（例如 `https://your-domain.com/latest.json`）；
3. 引入 `tauri-plugin-updater`，在 `capabilities/default.json` 加 `updater:default`，前端调用 `checkUpdate()`。

请先决定更新文件托管在哪里（GitHub Releases / 自建 CDN / 腾讯云 COS），再按上面的顺序接入。
没有这些前置条件时不建议半配置——会让构建在 `tauri build` 阶段直接失败。

## 6. 验收清单

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`（当前 37 个）
- [ ] `npm run build`
- [ ] `npm run tauri build` 产出 NSIS 安装包
- [ ] 全新安装后：主页拖 zip 可浏览、拖文件可压缩、任务中心有进度
- [ ] 设置页切换中英文 / 主题，重启后保持
- [ ] 注册右键菜单后，文件多选一次生成一个包；`.zip` / `.7z` 打开正常
- [ ] 从加密包复制文件到剪贴板，资源管理器 Ctrl+V 可粘贴
- [ ] 卸载前清理右键菜单注册表项

## 7. CI

`.github/workflows/release.yml` 在推送 `v*` 标签或手动触发时：

1. fmt / clippy / test；
2. `npm ci` + `npm run tauri build`；
3. 上传 `EasyZip_*-x64-setup.exe` 为 artifact；
4. 标签推送时创建 **draft** GitHub Release 并附上安装包（人工确认后再发布）。

本机没有 NSIS 与签名证书，所以完整安装包构建应在 CI 或装好 NSIS 的机器上做。

## Win11 一级右键菜单：ExplorerCommandHandler 方案（2026-11-29）

### 现状：已实现并注册，待用户目视确认

`shellext/` 下有 C++/MSVC 实现的 `IExplorerCommand` COM DLL（`EasyZipShellExt.dll`，139 KB），
提供 4 个动词：打开 / 解压文件… / 解压到「归档名」文件夹 / 解压到当前文件夹。

注册方式（无需管理员、无需 MSIX 签名）：
- 4 个 CLSID 注册到 `HKCU\Software\Classes\CLSID\{...}\InprocServer32`，指向 DLL
- `.zip` / `.7z` 的 4 个动词键写入 `ExplorerCommandHandler` = `{CLSID}`
- DLL 运行时从同目录 `easyzip-cli.txt` / `easyzip-gui.txt` 读取 CLI / GUI 绝对路径

验证：`CoCreateInstance(CLSID, IID_IExplorerCommand)` 返回 0x0，COM 激活与接口查询均成功。
Explorer 已重启。请用户右键一个 .zip 目视确认是否出现在一级菜单。

### 备选：Sparse MSIX（若 ExplorerCommandHandler 在 25H2 无效）

MSIX 路线在本机受限：自签名证书 `Add-AppxPackage` 报 0x800B0109（证书链不受信任）。
非管理员无法导入 LocalMachine\Root/TrustedPeople；CurrentUser\Root 导入后仍失败。
若确需 MSIX，必须由管理员权限导入证书到 LocalMachine\TrustedPeople 后再 Add-AppxPackage。

### 一键管理员安装（推荐给用户）

`shellext/以管理员身份安装菜单.bat` —— 双击后自动请求 UAC 提权，然后：
1. 导入 `build/easyzip-dev.cer` 到 LocalMachine 的 Root 与 TrustedPeople
2. 清理之前 ExplorerCommandHandler 注册表方案（避免菜单重复）
3. `Add-AppxPackage -Path build/EasyZip.ContextMenu.msix -ExternalLocation staging`
4. 重启 Explorer

结果写入 `shellext/install-admin.log`。

当前设置页的「Win11 经典右键菜单」开关通过 HKCU CLSID 掩码让 Explorer 回退到经典菜单，从而让 EasyZip 的注册表动词进一级菜单。**该技巧在 Win11 25H2（build 26200）上可能已被微软屏蔽**；若开启并重启 Explorer 后仍显示在"显示更多选项"，则必须改用正统方案：

**正统方案（IExplorerCommand + Sparse MSIX）**

Windows 11 22H2+ 的现代右键菜单只接受带包身份的 `IExplorerCommand` COM 扩展，不接受裸注册表动词。步骤：

1. 用 C++/MSVC 实现 `IExplorerCommand` COM DLL（`GetTitle` / `GetIcon` / `GetState` / `Invoke`），导出 `DllGetClassObject` / `DllCanUnloadNow`
2. 编写 Sparse MSIX 清单（`AppxManifest.xml`）：`windows.fileExplorerContextMenus` 扩展 + `com:SurrogateServer`（进程外 dllhost，崩溃不影响 Explorer）
3. 自签名证书（`New-SelfSignedCertificate` + 导入 TrustedPeople），用 `signtool.exe` 签 DLL 与 MSIX
4. `makeappx.exe pack` 打包，`Add-AppxPackage -ExternalLocation` 注册，重启 Explorer

工具链已具备（VS Build Tools 的 `cl.exe` + Windows SDK 的 `makeappx.exe`/`signtool.exe` 均已安装）。工作量约 2–3 天，且节后分发需要处理证书信任问题。

参考实现：`M2Team/NanaZip`（C++/WinRT 现代菜单）、`cjee21/IExplorerCommand-Examples`。

