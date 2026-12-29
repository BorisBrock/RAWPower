@echo off
rem Builds the app into .build\windows\release\. Arguments are passed on to cargo.
setlocal
cd /d "%~dp0"

set "CARGO_TARGET_DIR=%CD%\.build\windows"
cargo build --release --locked %*
exit /b %ERRORLEVEL%
