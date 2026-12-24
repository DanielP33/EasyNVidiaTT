@echo off
setlocal
powershell.exe -NoLogo -NoProfile -File "%~dp0Compress-Textures.ps1" %*
exit /b %ERRORLEVEL%
