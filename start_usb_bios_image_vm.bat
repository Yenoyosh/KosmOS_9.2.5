@echo off
setlocal
cd /d "%~dp0"
if not exist target\release\kosmosv9-usb-bios.img (
  echo BIOS USB-HDD image missing. Building it now...
  cargo xtask build-usb-bios-image --release || exit /b 1
)
set IMG=target\release\kosmosv9-usb-bios.img
set QEMU=qemu-system-x86_64
if exist "C:\Program Files\qemu\qemu-system-x86_64.exe" set QEMU=C:\Program Files\qemu\qemu-system-x86_64.exe
if exist "C:\Program Files\QEMU\qemu-system-x86_64.exe" set QEMU=C:\Program Files\QEMU\qemu-system-x86_64.exe
if exist "C:\msys64\mingw64\bin\qemu-system-x86_64.exe" set QEMU=C:\msys64\mingw64\bin\qemu-system-x86_64.exe
"%QEMU%" -drive file=%IMG%,format=raw,if=ide -m 512M
