$cer = "C:/Users/TasteOracle/WorkBuddy/2026-11-28-21-06-52/rustzip/shellext/build/easyzip-dev.cer"
$log = "C:/Users/TasteOracle/WorkBuddy/2026-11-28-21-06-52/rustzip/shellext/import-cert.log"
"start" | Set-Content $log -Encoding UTF8
certutil.exe -addstore Root $cer 2>&1 | Add-Content $log -Encoding UTF8
certutil.exe -addstore TrustedPeople $cer 2>&1 | Add-Content $log -Encoding UTF8
"done" | Add-Content $log -Encoding UTF8
