@echo off
setlocal
cd /d "%~dp0\.."
if not exist uefi_asm_boot\BOOTX64.EFI (
  echo Missing uefi_asm_boot\BOOTX64.EFI. Run uefi_asm_boot\build_asm_uefi.bat first.
  exit /b 1
)
if not exist EFI\BOOT mkdir EFI\BOOT
copy /Y uefi_asm_boot\BOOTX64.EFI EFI\BOOT\BOOTX64.EFI
if errorlevel 1 exit /b 1
echo Installed experimental ASM BOOTX64.EFI to EFI\BOOT\BOOTX64.EFI
