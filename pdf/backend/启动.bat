@echo off
cd /d "%~dp0"
"%~dp0PDFComplier.exe" %*
if errorlevel 1 pause
