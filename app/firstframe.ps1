Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Remove-Item "$env:LOCALAPPDATA\DailyDesktop\ctor.txt" -ErrorAction SilentlyContinue
Remove-Item "$env:LOCALAPPDATA\DailyDesktop\firstframe.txt" -ErrorAction SilentlyContinue
Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\daily_desktop.exe"
Start-Sleep -Seconds 7
Write-Output "=== ctor.txt ==="
if (Test-Path "$env:LOCALAPPDATA\DailyDesktop\ctor.txt") { Get-Content "$env:LOCALAPPDATA\DailyDesktop\ctor.txt" } else { Write-Output "(none)" }
Write-Output "=== firstframe.txt ==="
if (Test-Path "$env:LOCALAPPDATA\DailyDesktop\firstframe.txt") { Get-Content "$env:LOCALAPPDATA\DailyDesktop\firstframe.txt" } else { Write-Output "(none - never reached update)" }
