@echo off
setlocal EnableExtensions

set "ROOT=%~dp0"
cd /d "%ROOT%"

echo [1/4] Installing UI dependencies...
call npm --prefix ui ci
if errorlevel 1 goto :failed

echo [2/4] Building UI...
call npm --prefix ui run build
if errorlevel 1 goto :failed

echo [3/4] Building Rust release...
cargo build --release -p net-worker --features custom-protocol
if errorlevel 1 goto :failed

set "EXE=%ROOT%target\release\net-worker.exe"
set "DLL=%ROOT%target\release\WebView2Loader.dll"
if not exist "%EXE%" goto :missing_exe
if not exist "%DLL%" goto :missing_dll

if not exist "%ROOT%release" mkdir "%ROOT%release"

echo [4/4] Copying files to release...
copy /Y "%EXE%" "%ROOT%release\net-worker.exe" >nul
if errorlevel 1 goto :failed
copy /Y "%DLL%" "%ROOT%release\WebView2Loader.dll" >nul
if errorlevel 1 goto :failed

echo.
echo Build complete:
echo   %ROOT%release\net-worker.exe
echo   %ROOT%release\WebView2Loader.dll
echo.
pause
exit /b 0

:missing_exe
echo [ERROR] Build output not found: %EXE%
goto :failed

:missing_dll
echo [ERROR] WebView2Loader.dll not found: %DLL%
goto :failed

:failed
echo.
echo Build failed. Check the error above and close net-worker if it is running.
echo.
pause
exit /b 1
