$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$project = Split-Path -Parent $root
$staging = Join-Path $root "staging"
$buildDir = Join-Path $root "build"
$logPath = Join-Path $root "deploy.log"
$lines = @()
function Log($m) { $script:lines += $m; Write-Output $m }
function Save { Set-Content -Path $logPath -Value $script:lines -Encoding UTF8 }

$sdk = "C:\Program Files (x86)\Windows Kits\10"
$sdkver = Get-ChildItem "$sdk\Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1
$makeappx = "$sdk\bin\$($sdkver.Name)\x64\makeappx.exe"
$signtool = "$sdk\bin\$($sdkver.Name)\x64\signtool.exe"
$certName = "CN=RustZip Local Development"
$msix = Join-Path $buildDir "EasyZip.ContextMenu.msix"

try {
  # 1. 构建 DLL（若不存在或源码更新）
  $dll = Join-Path $buildDir "EasyZipShellExt.dll"
  $srcTs = (Get-Item (Join-Path $root "EasyZipShellExt.cpp")).LastWriteTime
  if (-not (Test-Path $dll) -or (Get-Item $dll).LastWriteTime -lt $srcTs) {
    Log "BUILD_DLL"
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "build-dll.ps1") | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "DLL build failed" }
  }

  # 2. 准备 staging：DLL + manifest + assets + 路径配置 + CLI/GUI exe
  Log "STAGING"
  New-Item -ItemType Directory -Force -Path (Join-Path $staging "Assets") | Out-Null
  Copy-Item (Join-Path $root "AppxManifest.xml") (Join-Path $staging "AppxManifest.xml") -Force
  Copy-Item (Join-Path $root "build\EasyZipShellExt.dll") (Join-Path $staging "EasyZipShellExt.dll") -Force
  Get-ChildItem (Join-Path $root "Assets") -File | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $staging "Assets\$($_.Name)") -Force
  }

  # 路径优先级：本机已安装目录（最稳定，不怕 target-dir 迁移）> D 盘构建缓存 > 项目内 target
  $installed = Join-Path $env:LOCALAPPDATA "EasyZip"
  $candidates = @(
    @{ cli = (Join-Path $installed "easyzip.exe");     gui = (Join-Path $installed "easyzip-gui.exe") },
    @{ cli = "D:\rustzip-target\release\easyzip.exe";  gui = "D:\rustzip-target\release\easyzip-gui.exe" },
    @{ cli = (Join-Path $project "target\release\easyzip.exe"); gui = (Join-Path $project "target\release\easyzip-gui.exe") }
  )
  $found = $candidates | Where-Object { (Test-Path $_.cli) -and (Test-Path $_.gui) } | Select-Object -First 1
  if (-not $found) {
    throw "缺少 release exe，请先构建：cargo build --release -p easyzip-cli -p easyzip-gui --features custom-protocol"
  }
  $cliExe = $found.cli
  $guiExe = $found.gui
  # 路径配置：DLL 运行时读取，UTF-8 无 BOM 一行
  [System.IO.File]::WriteAllText((Join-Path $staging "easyzip-cli.txt"), $cliExe, (New-Object System.Text.UTF8Encoding($false)))
  [System.IO.File]::WriteAllText((Join-Path $staging "easyzip-gui.txt"), $guiExe, (New-Object System.Text.UTF8Encoding($false)))
  # Application Executable 指向 CLI（包要求一个入口 exe）
  Copy-Item $cliExe (Join-Path $staging "easyzip.exe") -Force
  Log "cli=$cliExe"
  Log "gui=$guiExe"

  # 3. 自签名证书（若不存在）
  Log "CERT"
  $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $certName } | Select-Object -First 1
  if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type Custom -Subject $certName `
      -KeyUsage DigitalSignature -FriendlyName "EasyZip Local Development" `
      -CertStoreLocation "Cert:\CurrentUser\My" -KeyExportPolicy NonExportable `
      -KeySpec Signature -KeyLength 2048 -NotAfter (Get-Date).AddYears(5)
    Log "created cert thumbprint=$($cert.Thumbprint)"
  } else {
    Log "cert exists thumbprint=$($cert.Thumbprint)"
  }
  # 导入公钥到 TrustedPeople（本机信任）
  $cerPath = Join-Path $buildDir "easyzip-dev.cer"
  Export-Certificate -Cert $cert -FilePath $cerPath -Type CERT -Force | Out-Null
  Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\CurrentUser\TrustedPeople" -ErrorAction SilentlyContinue | Out-Null
  # MSIX 要求根证书在受信任的根证书颁发机构；certutil 静默导入（避免 UI 弹窗）
  & certutil.exe -addstore -user Root $cerPath 2>&1 | ForEach-Object { Log $_ }
  Log "cert trusted"

  # 4. 打包 MSIX
  Log "PACK"
  if (Test-Path $msix) { Remove-Item $msix -Force }
  Push-Location $root
  & $makeappx pack /d $staging /p $msix /o 2>&1 | ForEach-Object { Log $_ }
  if ($LASTEXITCODE -ne 0) { Pop-Location; throw "makeappx failed with $LASTEXITCODE" }
  Pop-Location
  Log "MSIX_OK size=$((Get-Item $msix).Length)"

  # 5. 签名（DLL + MSIX）
  # 注意：signtool /n "EasyZip Local Development" 会匹配到错误的证书（0x8007000b），
  # 必须用 /sha1 明确指定 CN=RustZip Local Development 的证书指纹
  $signCert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $certName } | Select-Object -First 1
  Log "SIGN"
  & $signtool sign /fd SHA256 /sha1 $signCert.Thumbprint $msix 2>&1 | ForEach-Object { Log $_ }
  if ($LASTEXITCODE -ne 0) { throw "signtool MSIX failed with $LASTEXITCODE" }
  Log "SIGNED"

  # 6. 去掉经典菜单 CLSID 掩码（避免干扰现代菜单）
  $classicKey = "HKCU:\Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}"
  if (Test-Path $classicKey) { Remove-Item -Path $classicKey -Recurse -Force; Log "classic-menu mask removed" }

  # 7. 注册 Sparse MSIX（ExternalLocation 指向 staging）
  Log "ADD_PACKAGE"
  $existing = Get-AppxPackage -Name "EasyZip.ContextMenu" -ErrorAction SilentlyContinue
  if ($existing) { Remove-AppxPackage -Package $existing.PackageFullName -ErrorAction SilentlyContinue }
  Add-AppxPackage -Path $msix -ExternalLocation $staging -ErrorAction Stop
  Log "PACKAGE_REGISTERED"
  $pkg = Get-AppxPackage -Name "EasyZip.ContextMenu"
  Log "package=$($pkg.PackageFullName)"

  # 8. 重启 Explorer
  Log "RESTART_EXPLORER"
  Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 2
  Start-Process explorer.exe
  Start-Sleep -Seconds 4
  Log "DONE"
  Save
} catch {
  Log "ERROR: $($_.Exception.Message)"
  Log "AT: $($_.InvocationInfo.PositionMessage)"
  Save
  throw
}
