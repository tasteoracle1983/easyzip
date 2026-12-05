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
4. 把 MSIX 载荷（`shellext\staging` + `shellext\build\EasyZip.ContextMenu.msix`）拷入 `apps/gui/src-tauri/shellext/`（tauri.conf.json 的 `bundle.resources`），缺失时仅警告——安装包将只含经典右键菜单；
5. `npm run tauri build`：beforeBuildCommand 重建前端 + 内嵌资源，cargo release（custom-protocol），NSIS 打包；bundle 目录只保留最新的 setup.exe；
6. 若设置了 `SIGN_PFX_PATH` / `SIGN_PFX_PASSWORD` 环境变量，用 signtool 签 CLI exe 与 setup.exe。

配置位于 `apps/gui/src-tauri/tauri.conf.json` 的 `bundle` 段：
`targets: ["nsis"]`、`externalBin: ["binaries/easyzip"]`、
`resources: ["shellext/*", "shellext/Assets/*"]`、
`windows.nsis.installerHooks: "./installer-hooks.nsh"`。

产物：`<workspace-target>/release/bundle/nsis/EasyZip_<version>-x64-setup.exe`
（v1.0.0 约 6.5 MB，其中约 2 MB 为内置的 MSIX 稀疏包载荷）。

## 3. 右键菜单：安装即注册，卸载即清理

NSIS 钩子（`apps/gui/src-tauri/installer-hooks.nsh`）已实现自动化：

- **POSTINSTALL**：
  1. 运行包内 `easyzip.exe register-context-menu`，自动写入 HKCU
     ProgID（`EasyZip.Archive`）+ zip/7z/rar 动词 + OpenWithProgids，无需管理员；
  2. 运行 `$INSTDIR\shellext\register-msix.ps1` 注册内置的稀疏 MSIX 包
     （`Add-AppxPackage -ExternalLocation`）。签名证书不受信任的机器上注册失败
     会被容忍（脚本 exit 1 被忽略），用户仍有「显示更多选项」中的经典菜单——
     接入 SignPath 正式签名后此路径将全平台生效。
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
- [ ] `cargo test --workspace`（当前 61 个）
- [ ] `npm run build`
- [ ] `npm run tauri build` 产出 NSIS 安装包（约 6.5 MB）
- [ ] 全新安装后：主页拖 zip 可浏览、拖文件可压缩、任务中心有进度
- [ ] 全新安装后：`Get-AppxPackage EasyZip.ContextMenu` 存在且 `Status=Ok`，Win11 一级菜单可见
- [ ] 设置页切换中英文 / 主题，重启后保持
- [ ] 注册右键菜单后，文件多选一次生成一个包；`.zip` / `.7z` 打开正常
- [ ] 从加密包复制文件到剪贴板，资源管理器 Ctrl+V 可粘贴
- [ ] 卸载前清理右键菜单注册表项与 MSIX 包

## 7. CI

`.github/workflows/release.yml` 在推送 `v*` 标签或手动触发时：

1. fmt / clippy / test；
2. `npm ci` + `npm run tauri build`；
3. 上传 `EasyZip_*-x64-setup.exe` 为 artifact；
4. 标签推送时创建 **draft** GitHub Release 并附上安装包（人工确认后再发布）。

本机没有 NSIS 与签名证书，所以完整安装包构建应在 CI 或装好 NSIS 的机器上做。

## Win11 一级右键菜单：IExplorerCommand + Sparse MSIX（已落地）

`shellext/` 下为 C++/MSVC 实现的 `IExplorerCommand` COM DLL（`EasyZipShellExt.dll`），
提供 4 个动词：打开 / 解压文件… / 解压到「归档名」文件夹 / 解压到当前文件夹。
DLL 运行时从同目录 `easyzip-cli.txt` / `easyzip-gui.txt` 读取 CLI / GUI 绝对路径。

注册链路（全部无需管理员）：

1. 证书：`shellext/build-msix.ps1` 用 `New-SelfSignedCertificate`
   （`CN=RustZip Local Development`）自签，公钥导入 Root + TrustedPeople。
   注意 **signtool 必须用 `/sha1 <指纹>` 指定证书**——`/n` 会匹配错证书并报
   `SignerSign 0x8007 000b`；
2. 打包：`makeappx pack`（staging → `build/EasyZip.ContextMenu.msix`）+ signtool 签名；
3. 注册：`Add-AppxPackage -Path <msix> -ExternalLocation <staging>`，
   完整流程跑 `shellext/build-msix.ps1`；装完改了清单必须升 `Version` 再重装；
4. Explorer 重启后一级菜单生效；改动 staging 里的 txt 路径只需重启 Explorer。

**分发现状**：自 v1.0.0 起，签名后的 MSIX 已内置进 NSIS 安装包（`bundle.resources` +
POSTINSTALL 跑 `register-msix.ps1`），卸载/重装自动恢复。在其他未导入证书的电脑上
MSIX 注册失败会被静默容忍，退化为「显示更多选项」中的经典菜单；SignPath 正式证书
接入后该退化路径消失。

参考实现：`M2Team/NanaZip`（C++/WinRT 现代菜单）、`cjee21/IExplorerCommand-Examples`。

