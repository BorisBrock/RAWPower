@echo off
rem Builds the app if something has changed, and starts it: windows_run.cmd [photo or folder]
setlocal

call "%~dp0windows_build.cmd"
if errorlevel 1 exit /b %ERRORLEVEL%
start "" "%~dp0.build\windows\release\raw-power.exe" %*
