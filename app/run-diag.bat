@echo off
rem Run the window diagnostic and capture its output.
target\debug\diag.exe > diag-out.txt 2>&1
type diag-out.txt
