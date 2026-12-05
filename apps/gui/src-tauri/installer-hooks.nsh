; EasyZip NSIS installer hooks (Tauri 2: bundle.windows.nsis.installerHooks)
;
; POSTINSTALL : auto-register HKCU right-click menu via the bundled CLI.
; PREUNINSTALL: full cleanup of everything we wrote outside $INSTDIR
;               (SignPath compliance: uninstall must be reversible).
;                 1) HKCU ProgID "EasyZip.Archive" + verbs + OpenWithProgids
;                 2) Win11 shell-ext CLSIDs (EasyZipShellExt.dll)
;                 3) Sparse MSIX package "EasyZip.ContextMenu" (if present)
;
; NOTE: NSIS strings delimited by '...' cannot contain inner ' characters.
;       reg delete is used per-CLSID to avoid nested quoting pitfalls.
;       Every nsExec result MUST be popped off the stack.

; ---------- helper: remove all EasyZip shell-ext CLSIDs from HKCU ----------
!macro _EasyZip_RemoveShellExtClsids
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555551}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555552}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555553}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555554}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555555}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555556}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555557}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555558}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555559}" /f'
  Pop $R0
  nsExec::Exec 'reg delete "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-55555555555a}" /f'
  Pop $R0
!macroend

!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Register ProgID + verbs under HKCU (no admin required).
  ; Verb commands resolve easyzip.exe next to the GUI at runtime.
  nsExec::ExecToLog '"$INSTDIR\easyzip.exe" register-context-menu'
  Pop $R0

  ; Win11 first-level context menu: register the bundled sparse MSIX.
  ; Tolerated failure (exit 1) = signing cert not trusted on this machine,
  ; user still gets the classic menu under "Show more options".
  nsExec::Exec 'powershell -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\shellext\register-msix.ps1"'
  Pop $R0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 1) HKCU right-click menu: ProgID + verb keys + OpenWithProgids entries
  nsExec::Exec '"$INSTDIR\easyzip.exe" unregister-context-menu'
  Pop $R0

  ; 2) Win11 ExplorerCommand CLSIDs (registered by prior dev installs)
  !insertmacro _EasyZip_RemoveShellExtClsids

  ; 3) Sparse MSIX context-menu package, ignore failure when not installed
  ; (nsExec calls CreateProcess directly, so the pipe reaches powershell verbatim)
  nsExec::Exec 'powershell -NoProfile -ExecutionPolicy Bypass -Command Get-AppxPackage EasyZip.ContextMenu | Remove-AppxPackage'
  Pop $R0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
!macroend
