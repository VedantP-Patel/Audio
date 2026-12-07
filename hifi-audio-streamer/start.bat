@echo off
setlocal
pushd "%~dp0" >nul
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0start.ps1" %*
set "EXIT_CODE=%ERRORLEVEL%"
popd >nul
if not "%EXIT_CODE%"=="0" (
    echo.
    echo Hi-Fi Audio Streamer exited with code %EXIT_CODE%.
    pause
)
exit /b %EXIT_CODE%
