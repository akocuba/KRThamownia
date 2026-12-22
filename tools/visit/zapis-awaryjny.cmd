@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0zapis-awaryjny.ps1" %*
exit /b %ERRORLEVEL%
