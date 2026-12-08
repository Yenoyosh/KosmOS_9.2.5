@echo off
setlocal
cd /d "%~dp0"
echo Building KosmOS v9.2.5 hardware UEFI boot files and raw installer image...
rustup target add x86_64-unknown-none
if errorlevel 1 goto :fail
rustup target add x86_64-unknown-uefi
if errorlevel 1 goto :fail
cargo clean -p xtask
if errorlevel 1 exit /b 1
cargo xtask build-usb-uefi-image --release
if errorlevel 1 goto :fail
set "IMG=target\release\kosmosv9-usb-uefi.img"
set "FILES=target\release\UEFI_USB_FILES"
if not exist "%IMG%" goto :fail
if not exist "%FILES%\EFI\BOOT\BOOTX64.EFI" goto :fail
if not exist "%FILES%\bootloader" goto :fail
if not exist "%FILES%\kernel-x86_64" goto :fail
if not exist "%FILES%\KOSUSB82.TAG" goto :fail
if not exist "%FILES%\INSTALL.K8" goto :fail
if not exist "%FILES%\BLOCKS.K8" goto :fail
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\verify_uefi_image_v810_release.ps1" -Image "%IMG%"
if errorlevel 1 goto :fail
echo.
echo Source build complete: KosmOS 9.2.5 UEFI.
echo COPY MODE (setup can INSTALL UEFI after confirmation): %FILES%
echo RAW/DD MODE (destructive internal SSD install may start): %IMG%
echo IMPORTANT: verify the UEFI image before writing it to a USB stick.
pause
exit /b 0
:fail
echo.
echo Build or image verification failed. Do NOT use this USB image.
pause
exit /b 1
