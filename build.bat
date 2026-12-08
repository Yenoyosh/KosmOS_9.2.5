@echo off
setlocal
cd /d "%~dp0"
if errorlevel 1 exit /b 1
if exist "UPLOAD\latest_version.txt" del /q "UPLOAD\latest_version.txt"
if exist "UPLOAD\latest_version.txt" exit /b 1
echo Building KosmOS 9.2.5 BIOS and UEFI outputs...
rustup target add x86_64-unknown-none
if errorlevel 1 goto :fail
rustup target add x86_64-unknown-uefi
if errorlevel 1 goto :fail
cargo clean -p xtask
if errorlevel 1 exit /b 1
cargo xtask build-all-custom --release
if errorlevel 1 goto :fail
python prepare_update.py target\release\kosmosv9-usb-bios.img UPLOAD --expect-version 9.2.5
if errorlevel 1 goto :fail
echo UPLOAD prepared. Publish latest_version.txt LAST.
echo Build finished. KosmOS 9.2.5 BIOS and UEFI outputs are ready.
exit /b 0
:fail
echo Build failed - inspect the errors above.
pause
exit /b 1
