@echo off
rem Build the one-file installer: release app, then the installer that embeds it.
if not exist dist mkdir dist
set PATH=C:\Users\i\.cargo\bin;%PATH%
rem The installer embeds target\release\daily_desktop.exe with include_bytes!.
rem Run the two builds separately: in a single cargo run the installer can be
rem judged fresh before the app is rebuilt, shipping a stale payload.
cargo build --release --bin daily_desktop
cargo build --release --bin installer
copy /y target\release\installer.exe "dist\WonderfulIndonesiaWallpaper-Setup.exe" >nul
dir dist /b
