@echo off
taskkill /F /IM diag.exe 2>nul
taskkill /F /IM daily_desktop.exe 2>nul
start "" target\debug\diag.exe
timeout /t 5 /nobreak >nul
type "C:\Users\i\AppData\Local\DailyDesktop\bisect.txt"
echo ---window---
powershell -NoProfile -ExecutionPolicy Bypass -File probe.ps1 -Exe diag
