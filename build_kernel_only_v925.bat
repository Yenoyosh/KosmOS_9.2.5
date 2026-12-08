@echo off
setlocal
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -Command "$v=Get-Content 'kernel\src\version.rs' -Raw; $c=Get-Content 'kernel\Cargo.toml' -Raw; if($v -notmatch 'PATCH:\s*u32\s*=\s*5' -or $v -notmatch 'TEXT:\s*&str\s*=\s*\"9\.2\.5\"' -or $c -notmatch 'version\s*=\s*\"9\.2\.5\"'){Write-Error 'Wrong KosmOS source version. Extract 9.2.5 into a CLEAN folder; do not build from an older tree.'; exit 13}"
if errorlevel 1 (pause & exit /b 13)
echo Checking KosmOS 9.2.5 kernel...
cargo build -p kernel --target x86_64-unknown-none --release
if errorlevel 1 (echo Kernel compilation failed.& pause & exit /b 1)
echo Kernel build OK.
pause
