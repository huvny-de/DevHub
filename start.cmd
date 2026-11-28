@echo off
rem Double-click to build (if needed), install and open DevHub.
rem Options: start.cmd -Rebuild ^| -Dev ^| -Autostart ^| -NoAutostart
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\start.ps1" %*
if errorlevel 1 pause
