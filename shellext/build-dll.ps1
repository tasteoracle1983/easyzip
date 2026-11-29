$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$log = Join-Path $root "build.log"
$lines = @()

function Log($m) { $script:lines += $m; Write-Output $m }

$vs = "C:/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools"
$msvc = Get-ChildItem "$vs\VC\Tools\MSVC" -Directory | Sort-Object Name -Descending | Select-Object -First 1
$sdk = "C:/Program Files (x86)/Windows Kits/10"
$sdkver = Get-ChildItem "$sdk\Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1
$cl = "$($msvc.FullName)\bin\Hostx64\x64\cl.exe"
$inc = @("$($msvc.FullName)\include", "$sdk\Include\$($sdkver.Name)\um", "$sdk\Include\$($sdkver.Name)\shared", "$sdk\Include\$($sdkver.Name)\ucrt")
$lib = @("$($msvc.FullName)\lib\x64", "$sdk\Lib\$($sdkver.Name)\um\x64", "$sdk\Lib\$($sdkver.Name)\ucrt\x64")

$env:INCLUDE = ($inc -join ";")
$env:LIB = ($lib -join ";")
Log "cl=$cl"
Log "sdkver=$($sdkver.Name)"

Push-Location $root
try {
  & $cl /nologo /utf-8 /std:c++17 /EHsc /LD /O2 /DUNICODE /D_UNICODE `
      EasyZipShellExt.cpp /link /DEF:EasyZipShellExt.def /OUT:build\EasyZipShellExt.dll `
      shell32.lib ole32.lib uuid.lib shlwapi.lib user32.lib kernel32.lib 2>&1 | ForEach-Object { Log $_ }
  if ($LASTEXITCODE -ne 0) { throw "cl failed with $LASTEXITCODE" }
} finally { Pop-Location }

$dll = Join-Path $root "build\EasyZipShellExt.dll"
if (Test-Path $dll) {
  Log "DLL_OK size=$((Get-Item $dll).Length)"
} else {
  throw "DLL not produced"
}
Set-Content -Path $log -Value $lines -Encoding UTF8
