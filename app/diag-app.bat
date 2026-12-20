@echo off
taskkill /F /IM daily_desktop.exe 2>nul
start "" target\debug\daily_desktop.exe
timeout /t 8 /nobreak >nul
type "%LOCALAPPDATA%\DailyDesktop\diag.txt"
