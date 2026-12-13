@echo off
rem E7 Lab Hydrator command line for terminals: waits for the app, so
rem PowerShell pipes, redirects and $LASTEXITCODE work. Same as
rem e7-lab-hydrator.exe cli <arguments>.
"%~dp0e7-lab-hydrator.exe" cli %*
exit /b %ERRORLEVEL%
