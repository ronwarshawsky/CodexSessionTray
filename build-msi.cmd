@echo off
setlocal
pushd "%~dp0" || exit /b 1
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-msi.ps1" %*
set "RESULT=%ERRORLEVEL%"
popd
exit /b %RESULT%
