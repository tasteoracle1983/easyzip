# EasyZip Win11 context menu - administrator installer.
# Must run elevated (LocalMachine certificate import requires admin).
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$logPath = Join-Path $root "install-admin.log"
$lines = @()
function Log($m) { $script:lines += $m; Write-Output $m }
function Save { Set-Content -Path $logPath -Value $script:lines -Encoding UTF8 }

try {
  $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  if (-not $admin) { throw "Run as administrator (right-click -> Run as administrator)" }
  Log "ADMIN_OK"

  $cer = Join-Path $root "build\easyzip-dev.cer"
  $msix = Join-Path $root "build\EasyZip.ContextMenu.msix"
  $staging = Join-Path $root "staging"
  $certName = "CN=EasyZip Local Development"

  if (-not (Test-Path $cer)) { throw "Missing cert: $cer" }
  if (-not (Test-Path $msix)) { throw "Missing MSIX: $msix" }
  if (-not (Test-Path (Join-Path $staging "AppxManifest.xml"))) { throw "Missing staging content" }

  Log "IMPORT_CERT"
  certutil.exe -addstore Root $cer 2>&1 | ForEach-Object { Log $_ }
  certutil.exe -addstore TrustedPeople $cer 2>&1 | ForEach-Object { Log $_ }
  $rootCert = Get-ChildItem Cert:\LocalMachine\Root | Where-Object { $_.Subject -eq $certName } | Select-Object -First 1
  if (-not $rootCert) { throw "Cert not imported to LocalMachine\Root" }
  Log "CERT_OK thumb=$($rootCert.Thumbprint)"

  Log "CLEAN_OLD_REG"
  $guids = @(
    "11111111-2222-3333-4444-555555555551",
    "11111111-2222-3333-4444-555555555552",
    "11111111-2222-3333-4444-555555555553",
    "11111111-2222-3333-4444-555555555554"
  )
  foreach ($g in $guids) {
    $clsidKey = "HKCU:\Software\Classes\CLSID\{$g}"
    if (Test-Path $clsidKey) { Remove-Item -Path $clsidKey -Recurse -Force -ErrorAction SilentlyContinue }
  }
  foreach ($ext in @("zip", "7z")) {
    foreach ($verb in @("EasyZip.Open", "EasyZip.ExtractDialog", "EasyZip.ExtractToFolder", "EasyZip.ExtractHere")) {
      $vk = "HKCU:\Software\Classes\.$ext\shell\$verb"
      if (Test-Path $vk) { Remove-ItemProperty -Path $vk -Name "ExplorerCommandHandler" -ErrorAction SilentlyContinue }
    }
  }
  Log "OLD_REG_CLEANED"

  $existing = Get-AppxPackage -Name "EasyZip.ContextMenu" -ErrorAction SilentlyContinue
  if ($existing) {
    Log "REMOVE_OLD_PACKAGE $($existing.PackageFullName)"
    Remove-AppxPackage -Package $existing.PackageFullName -ErrorAction Stop
  }

  Log "ADD_PACKAGE"
  Add-AppxPackage -Path $msix -ExternalLocation $staging -ErrorAction Stop
  $pkg = Get-AppxPackage -Name "EasyZip.ContextMenu" -ErrorAction Stop
  Log "PACKAGE_OK $($pkg.PackageFullName)"

  Log "RESTART_EXPLORER"
  Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 2
  Start-Process explorer.exe
  Start-Sleep -Seconds 5
  Log "DONE - right-click a .zip to check the top-level menu"
  Save
} catch {
  Log "ERROR: $($_.Exception.Message)"
  Save
  Write-Error $_.Exception.Message
}
