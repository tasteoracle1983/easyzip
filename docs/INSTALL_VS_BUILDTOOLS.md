# 安装 Visual Studio Build Tools（C++ 构建工具）

## 为什么必须装

Rust 的 MSVC 工具链需要 `link.exe`（Visual Studio 的链接器）。本机目前没有，导致
`cargo check/test --workspace` 在编译 `proc-macro2`、`quote`、`thiserror` 的 build script
时全部卡在链接阶段。这是 M0 验证唯一的阻塞点。

## 一键安装（推荐，约 2–10 分钟）

已下载好的安装器：

```
C:\Users\TasteOracle\WorkBuddy\2026-11-28-21-06-52\.tools\vs_buildtools.exe
```

**步骤：**

1. 打开资源管理器，进入上面这个 `.tools` 目录；
2. 右键 `vs_buildtools.exe` → **以管理员身份运行**（UAC 弹窗点"是"）；
3. 勾选工作负载 **"使用 C++ 的桌面开发"**（Desktop development with C++）；
4. 右侧安装细节里保留默认的 **MSVC** 和 **Windows 11 SDK**；
5. 点"安装"，等它装完（可后台进行）；
6. 完成后**重新打开一个终端**（PATH 需要刷新），执行：

```powershell
where.exe link.exe
cd C:\Users\TasteOracle\WorkBuddy\2026-11-28-21-06-52\easyzip
cargo test --workspace
```

`where.exe link.exe` 能找到文件就说明成功。

## 我用命令行静默安装失败的原因（供参考）

我试过用管理员静默参数自动安装：

```cmd
vs_buildtools.exe --quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --installPath "<工作目录>/.tools/vsbuildtools"
```

结果 `exit code 1`，日志 `/tmp/dd_setup_*.log` 中关键一行：

```
Warning: 此产品的根安装路径太长。
```

两个原因叠加：

1. **路径太长**：工作目录 `...\WorkBuddy\2026-11-28-21-06-52\.tools\vsbuildtools` 超出 VS 安装器的根路径长度限制；
2. **权限不足**：当前会话不是管理员（`net session` 返回"拒绝访问"），且沙箱禁止写 `C:\Program Files`。VS 安装器需要管理员权限写系统目录并注册组件。

要用静默命令行方式，需要在**管理员命令提示符**里执行，并把路径改短：

```cmd
vs_buildtools.exe --quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --installPath "C:\VSBT"
```

（把 `C:\VSBT` 换成任意短路径。）

## 装完继续 M0 验证

```powershell
cd C:\Users\TasteOracle\WorkBuddy\2026-11-28-21-06-52\easyzip
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p easyzip-cli
cargo run -p easyzip-cli -- cli list --help
```

## 附：cargo 命令找不到（已处理）

截图里 `cargo : 无法将"cargo"项识别为 cmdlet...` 是因为 Rust 安装时用了 `--no-modify-path`，
`C:\Users\TasteOracle\.cargo\bin` 没进 PATH。已通过 `setx` 写入用户 PATH。

**当前已打开的 PowerShell 窗口不会自动刷新**。关掉这个窗口，重新打开一个 PowerShell，再执行：

```powershell
cargo --version
where.exe link.exe
```

第一条打印 `cargo 1.100.1` 即 PATH 修好；第二条仍找不到 `link.exe` 则说明 VS Build Tools 还没装好。
