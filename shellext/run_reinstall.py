import subprocess
r = subprocess.run(
    ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
     r"C:\Users\TasteOracle\WorkBuddy\2026-11-28-21-06-52\rustzip\shellext\reinstall-rar.ps1"],
    capture_output=True, text=True, timeout=180)
print("rc:", r.returncode)
print(r.stdout[-800:])
print("ERR:", r.stderr[-800:])
