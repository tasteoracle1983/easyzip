# Repack and sign the updated MSIX package. Run without admin.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$logPath = Join-Path $root "repack.log"
$lines = @()
function Log($m) { $script:lines += $m; Write-Output $m }
function Save { Set-Content -Path $logPath -Value $script:lines -Encoding UTF8 }

try {
  $sdk = "C:\Program Files (x86)\Windows Kits\10"
  $sdkver = Get-ChildItem "$sdk\Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1
  $makeappx = "$sdk\bin\$($sdkver.Name)\x64\makeappx.exe"
  $signtool = "$sdk\bin\$($sdkver.Name)\x64\signtool.exe"
  $staging = Join-Path $root "staging"
  $msix = Join-Path $root "build\EasyZip.ContextMenu.msix"

  Log "PACK"
  if (Test-Path $msix) { Remove-Item $msix -Force }
  Push-Location $root
  & $makeappx pack /d $staging /p $msix /o 2>&1 | ForEach-Object { Log $_ }
  if ($LASTEXITCODE -ne 0) { Pop-Location; throw "makeappx failed $LASTEXITCODE" }
  Pop-Location
  Log "MSIX_OK size=$((Get-Item $msix).Length)"

  Log "SIGN"
  & $signtool sign /fd SHA256 /s My /n "EasyZip Local Development" $msix 2>&1 | ForEach-Object { Log $_ }
  if ($LASTEXITCODE -ne 0) { throw "signtool failed $LASTEXITCODE" }
  Log "SIGNED"
  Save
} catch {
  Log "ERROR: $($_.Exception.Message)"
  Save
  Write-Error $_.Exception.Message
}
