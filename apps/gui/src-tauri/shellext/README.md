# shellext/

Win11 一级右键菜单用的 sparse MSIX 载荷目录。本目录的 `register-msix.ps1` 常驻仓库；
其余文件（AppxManifest.xml、EasyZipShellExt.dll、Assets\、easyzip-cli.txt / easyzip-gui.txt、
EasyZip.ContextMenu.msix）由 `scripts\package.ps1` 打包前从 `shellext\staging` +
`shellext\build\EasyZip.ContextMenu.msix` 拷入，不进 git。

MSIX 本体由 `shellext\build-msix.ps1` 构建（makeappx + signtool，证书
CN=RustZip Local Development）。CI 没有本地证书，所以 CI 产出的安装包只含
`register-msix.ps1` 占位（POSTINSTALL 探测不到 msix 直接 exit 0），只注册经典右键菜单。
