Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\daily_desktop.exe"
Start-Sleep -Seconds 8
Get-Content "$env:LOCALAPPDATA\DailyDesktop\diag.txt" -ErrorAction SilentlyContinue
Write-Output "---"
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\measure-window.ps1" -Mode plain
