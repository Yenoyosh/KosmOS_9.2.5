@echo off
setlocal
cd /d "%~dp0"
if errorlevel 1 exit /b 1
rem Same verified BIOS build and automatic UPLOAD preparation.
rem Publish latest_version.txt LAST.
call "%~dp0build_usb_bios_stick_image.bat"
exit /b %errorlevel%
