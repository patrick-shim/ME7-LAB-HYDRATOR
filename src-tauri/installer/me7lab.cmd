@echo off
rem Microsoft ME7 Lab Hydrator command line for terminals: waits for the app, so
rem PowerShell pipes, redirects and $LASTEXITCODE work. Same as
rem me7-lab-hydrator.exe cli <arguments>.
"%~dp0me7-lab-hydrator.exe" cli %*
exit /b %ERRORLEVEL%
