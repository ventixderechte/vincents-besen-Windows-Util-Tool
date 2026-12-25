@echo off
rem Starts the installation script. To remove the program: Install.cmd -Remove
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install.ps1" %*
pause
