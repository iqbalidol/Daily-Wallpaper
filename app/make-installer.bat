@echo off
rem Build the one-file installer: release app, then the installer that embeds it.
if not exist dist mkdir dist
set PATH=C:\Users\i\.cargo\bin;%PATH%
cargo build --release --bin daily_desktop --bin installer
copy /y target\release\installer.exe "dist\WonderfulIndonesiaWallpaper-Setup.exe" >nul
dir dist /b
