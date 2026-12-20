@echo off
rem Launch the app detached and report whether it stays running.
start "" /b target\debug\daily_desktop.exe
timeout /t 6 /nobreak >nul
echo --- processes ---
tasklist | findstr /i daily_desktop
echo --- windows on screen ---
powershell -NoProfile -Command "Get-Process daily_desktop -ErrorAction SilentlyContinue | Select-Object Id, MainWindowTitle, @{N='Visible';E={$_.MainWindowHandle -ne 0}} | Format-Table -AutoSize"
