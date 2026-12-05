# EasyZip one-click packaging: CLI + GUI -> NSIS setup.exe
#
# Usage (from repo root):  .\scripts\package.ps1 [-SkipBuild]
#   -SkipBuild : reuse existing target\release\easyzip.exe
#
# Optional signing (placeholder for SignPath / any PFX):
#   $env:SIGN_PFX_PATH     = path to .pfx (if set, CLI exe + setup.exe are signed)
#   $env:SIGN_PFX_PASSWORD = pfx password
#   $env:SIGN_TIMESTAMP    = RFC3161 timestamp URL (default digicert)
#
# Steps performed:
#   1. stop a running easyzip-gui.exe (release exe would be locked)
#   2. cargo build --release easyzip-cli (easyzip.exe)
#   3. copy CLI to src-tauri\binaries\easyzip-<target-triple>.exe (externalBin)
#   4. npm run tauri build  -> frontend build, cargo release (custom-protocol), NSIS bundle
#      * beforeBuildCommand rebuilds frontend + inline-assets automatically
#      * NSIS hooks (installer-hooks.nsh): POSTINSTALL registers context menu,
#        PREUNINSTALL cleans HKCU + MSIX
#   5. optional signtool signing of easyzip.exe and the setup.exe

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$gui  = Join-Path $root "apps\gui"
$srcTauri = Join-Path $gui "src-tauri"
# resolve the effective target dir (respects .cargo/config.toml target-dir)
Push-Location $root
$targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
Pop-Location
$relDir = Join-Path $targetDir "release"

# 0. target triple (externalBin requires the -<triple> suffix)
$hostTriple = (rustc -vV | Select-String "^host:").ToString() -replace "^host:\s*", ""

# 1. make sure the release exe is not locked by a running instance
Get-Process easyzip-gui -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process EasyZip -ErrorAction SilentlyContinue | Stop-Process -Force

if (-not $SkipBuild) {
    # 2. build the CLI only; the GUI is built by `tauri build` (custom-protocol)
    Push-Location $root
    cargo build --release -p easyzip-cli
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build failed" }
    Pop-Location
}

# 3. place CLI where externalBin expects it
$binDir = Join-Path $srcTauri "binaries"
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
Copy-Item -Force (Join-Path $relDir "easyzip.exe") `
    (Join-Path $binDir "easyzip-$hostTriple.exe")

# 3.5 bundle the signed sparse MSIX (Win11 first-level context menu) as resources.
#     Built once by shellext\build-msix.ps1; skipped with a warning if absent.
$staging  = Join-Path $root "shellext\staging"
$msixFile = Join-Path $root "shellext\build\EasyZip.ContextMenu.msix"
if ((Test-Path $staging) -and (Test-Path $msixFile)) {
    $dst = Join-Path $srcTauri "shellext"
    New-Item -ItemType Directory -Force -Path (Join-Path $dst "Assets") | Out-Null
    Copy-Item -Force (Join-Path $staging "*") $dst
    Copy-Item -Force (Join-Path $staging "Assets\*") (Join-Path $dst "Assets")
    Copy-Item -Force $msixFile $dst
    Write-Host "Bundled MSIX: EasyZip.ContextMenu.msix -> $dst"
} else {
    Write-Warning "MSIX not found (run shellext\build-msix.ps1) - setup will only register the classic context menu"
}

# 4. full Tauri build (frontend + cargo release + NSIS bundle)
Push-Location $gui
npm run tauri build
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "tauri build failed" }
Pop-Location

$nsisDir  = Join-Path $relDir "bundle\nsis"
# keep only the freshly built setup (stale setups from older versions would
# otherwise be picked by name order and misreported below)
Get-ChildItem $nsisDir -Filter "*-setup.exe" |
    Where-Object { $_.LastWriteTime -lt (Get-Date) } |
    Sort-Object LastWriteTime -Descending |
    Select-Object -Skip 1 |
    Remove-Item -Force -ErrorAction SilentlyContinue
$setupExe = Get-ChildItem $nsisDir -Filter "*-setup.exe" |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
if (-not $setupExe) { throw "setup.exe not found in $nsisDir" }

# 5. optional signing
if ($env:SIGN_PFX_PATH) {
    $signtool = (Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter signtool.exe |
        Where-Object { $_.FullName -like "*\x64\signtool.exe" } |
        Select-Object -First 1).FullName
    if (-not $signtool) { throw "signtool.exe not found (install Windows SDK)" }
    $ts = if ($env:SIGN_TIMESTAMP) { $env:SIGN_TIMESTAMP } else { "http://timestamp.digicert.com" }
    foreach ($f in @((Join-Path $binDir "easyzip-$hostTriple.exe"), $setupExe.FullName)) {
        & $signtool sign /fd SHA256 /td SHA256 /tr $ts `
            /f $env:SIGN_PFX_PATH /p $env:SIGN_PFX_PASSWORD $f
        if ($LASTEXITCODE -ne 0) { throw "signtool failed for $f" }
    }
    Write-Host "Signed: $($setupExe.Name)"
}

Write-Host ""
Write-Host "OK: $($setupExe.FullName)"
