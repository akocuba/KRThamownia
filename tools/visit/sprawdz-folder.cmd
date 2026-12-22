@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0sprawdz-folder.ps1" %*
set KOD=%ERRORLEVEL%
pause
exit /b %KOD%
