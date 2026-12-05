# Register the bundled EasyZip sparse MSIX package (Win11 first-level context menu).
# Called by the NSIS POSTINSTALL hook: powershell -File "$INSTDIR\shellext\register-msix.ps1"
# Expects the MSIX payload (AppxManifest.xml, EasyZipShellExt.dll, Assets\, *.txt and
# EasyZip.ContextMenu.msix) to sit next to this script, staged by scripts\package.ps1.
# Exit codes: 0 = registered or nothing to do; 1 = registration failed
#             (typically: signing cert not trusted on this machine -> classic menu only).
$ErrorActionPreference = "Stop"

$msix = Join-Path $PSScriptRoot "EasyZip.ContextMenu.msix"
if (-not (Test-Path $msix)) { exit 0 }

try {
    $existing = Get-AppxPackage -Name "EasyZip.ContextMenu" -ErrorAction SilentlyContinue
    if ($existing) {
        Remove-AppxPackage -Package $existing.PackageFullName -ErrorAction SilentlyContinue
    }
    Add-AppxPackage -Path $msix -ExternalLocation $PSScriptRoot -ErrorAction Stop
    exit 0
} catch {
    exit 1
}
