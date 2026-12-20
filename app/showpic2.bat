@echo off
rem Run from app\: showpic2.bat   -> analyses attachments\picture-2.png
cd ..
cd attachments
set IMG=%CD%\picture-2.png
cd /d %~dp0
target\debug\imgstat.exe %1 "%IMG%"
