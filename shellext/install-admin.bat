@echo off
setlocal
cd /d "%~dp0"

net session >nul 2>&1
if %errorlevel% neq 0 (
  echo Requesting administrator privileges, please click Yes on the UAC prompt...
  powershell.exe -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)

echo Installing RustZip Win11 context menu as Administrator
echo.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-admin.ps1"

echo.
echo === Install log ===
if exist "%~dp0install-admin.log" type "%~dp0install-admin.log"
echo.
pause
