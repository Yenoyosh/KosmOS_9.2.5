@echo off
setlocal EnableExtensions
cd /d "%~dp0"
if not exist "target\release\UEFI_USB_FILES\EFI\BOOT\BOOTX64.EFI" (
  echo EFI files missing. Run build_usb_uefi_image.bat first.
  pause
  exit /b 1
)
set /p "DRIVE=USB-Laufwerksbuchstabe OHNE Doppelpunkt (z.B. D): "
echo(%DRIVE%|findstr /R /I "^[A-Z]$" >nul || (echo Ungueltiger Laufwerksbuchstabe.& exit /b 1)
if /I "%DRIVE%"=="C" (echo Systemlaufwerk C gesperrt.& exit /b 1)
if not exist "%DRIVE%:\" (echo Laufwerk ist nicht erreichbar.& exit /b 1)
powershell -NoProfile -Command "$v=Get-Volume -DriveLetter '%DRIVE%'; $disk=Get-Partition -DriveLetter '%DRIVE%' | Get-Disk; if($v.FileSystem -ne 'FAT32' -or $disk.BusType -ne 'USB'){exit 2}"
if errorlevel 1 (echo Ziel ist kein nachgewiesenes FAT32-USB-Laufwerk. Abbruch.& exit /b 1)
if not exist "target\release\UEFI_USB_FILES\INSTALL.K8" (echo Boot-Payload fehlt.& exit /b 1)
if not exist "target\release\UEFI_USB_FILES\KOSUSB82.TAG" (echo Installer-Marker fehlt.& exit /b 1)
echo Ziel: %DRIVE%:\
echo ACHTUNG: Es werden gleichnamige Dateien auf dem Ziellaufwerk ueberschrieben.
choice /C JN /M "Ist das wirklich der FAT32-Test-USB-Stick?"
if errorlevel 2 exit /b 1
xcopy /E /I /Y "target\release\UEFI_USB_FILES\*" "%DRIVE%:\"
if errorlevel 1 (echo Kopieren fehlgeschlagen.& exit /b 1)
powershell -NoProfile -Command "$a=(Get-FileHash 'target\release\UEFI_USB_FILES\INSTALL.K8' -Algorithm SHA256).Hash; $b=(Get-FileHash '%DRIVE%:\INSTALL.K8' -Algorithm SHA256).Hash; if($a -ne $b){exit 2}"
if errorlevel 1 (echo Installations-Payload stimmt nicht ueberein. USB NICHT BOOTEN.& exit /b 1)
echo UEFI-Dateien samt INSTALL.K8 und KOSUSB82.TAG kopiert und geprueft.
pause
