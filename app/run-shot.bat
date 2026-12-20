@echo off
set "TGT=target\debug"
"%TGT%\imgstat.exe" shots\now.png
"%TGT%\daily_desktop.exe" --screenshot "%CD%\shots\now.png"
"%TGT%\imgstat.exe" shots\now.png
