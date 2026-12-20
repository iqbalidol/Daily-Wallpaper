@echo off
rem OneDrive blocks writes inside app\target, so swap the real folder for a
rem junction (folder shortcut) to a local drive, where the build works.
if exist target_real goto have_real
if exist target (
  move target target_real >nul
)
:have_real
if not exist target (
  mklink /J target C:\Users\i\AppData\Local\dailydesktop-target >nul
)
echo target is now:
dir /AL . | findstr /i target
