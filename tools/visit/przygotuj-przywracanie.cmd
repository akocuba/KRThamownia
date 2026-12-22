@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0przygotuj-przywracanie.ps1" %*
exit /b %ERRORLEVEL%
