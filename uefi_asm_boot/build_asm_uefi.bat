@echo off
setlocal
cd /d "%~dp0\.."

echo Building KosmOS pure ASM BOOTX64.EFI...

echo Generating NASM logo include from Rust logo pixels...
if not exist target mkdir target
rustc tools\logo_pixels_rs_to_nasm.rs -O -o target\logo_pixels_rs_to_nasm.exe
if errorlevel 1 exit /b 1
target\logo_pixels_rs_to_nasm.exe uefi_custom_boot\src\boot_logo_pixels.rs uefi_asm_boot\logo_pixels.inc
if errorlevel 1 exit /b 1

echo Assembling...
nasm -f win64 uefi_asm_boot\bootx64.asm -o uefi_asm_boot\bootx64.obj
if errorlevel 1 exit /b 1

echo Linking EFI application...
lld-link /subsystem:efi_application /entry:efi_main /out:uefi_asm_boot\BOOTX64.EFI uefi_asm_boot\bootx64.obj
if errorlevel 1 exit /b 1

echo Done: uefi_asm_boot\BOOTX64.EFI
echo Copy this file to EFI\BOOT\BOOTX64.EFI for the experimental ASM UEFI path.
