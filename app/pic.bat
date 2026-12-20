@echo off
rem Usage: pic.bat <image> [--grid]  (image relative to app\)
"%~dp0target\debug\imgstat.exe" %2 "%~dp0%1"
