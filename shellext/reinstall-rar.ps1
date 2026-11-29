# Reinstall updated MSIX (remove old, add new). Log to file because tool output is swallowed.
$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$log = Join-Path $root "reinstall-rar.log"
$lines = @()
function Log($m) { $script:lines += $m; Write-Output $m }

$pkg = Get-AppxPackage -Name "*EasyZip*"
foreach ($p in $pkg) {
  Log ("REMOVE " + $p.PackageFullName)
  Remove-AppxPackage -Package $p.PackageFullName 2>&1 | ForEach-Object { Log ("  " + $_) }
}
Start-Sleep -Seconds 1

$msix = Join-Path $root "build\EasyZip.ContextMenu.msix"
$staging = Join-Path $root "staging"
Log ("ADD " + $msix)
Add-AppxPackage -Path $msix -ExternalLocation $staging 2>&1 | ForEach-Object { Log ("  " + $_) }
Log ("INSTALLED: " + ((Get-AppxPackage -Name "*EasyZip*").PackageFullName))

Set-Content -Path $log -Value $script:lines -Encoding UTF8
