@echo off
setlocal
cd /d "%~dp0"
if errorlevel 1 exit /b 1
if exist "UPLOAD\latest_version.txt" del /q "UPLOAD\latest_version.txt"
if exist "UPLOAD\latest_version.txt" exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -Command "$v=Get-Content 'kernel\src\version.rs' -Raw; $c=Get-Content 'kernel\Cargo.toml' -Raw; if($v -notmatch 'PATCH:\s*u32\s*=\s*5' -or $v -notmatch 'TEXT:\s*&str\s*=\s*\"9\.2\.5\"' -or $c -notmatch 'version\s*=\s*\"9\.2\.5\"'){Write-Error 'Wrong KosmOS source version. Extract 9.2.5 into a CLEAN folder; do not build from an older tree.'; exit 13}"
if errorlevel 1 (pause & exit /b 13)
echo Building KosmOS v9.2.5 BIOS USB-HDD stick image...
cargo clean -p xtask
if errorlevel 1 exit /b 1
cargo xtask build-usb-bios-image --release
if errorlevel 1 (
  echo Build failed.
  pause
  exit /b 1
)

set "IMG=target\release\kosmosv9-usb-bios.img"
if not exist "%IMG%" (
  echo ERROR: Expected image is missing: %IMG%
  pause
  exit /b 1
)

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$p='%IMG%'; $b=[IO.File]::ReadAllBytes($p);" ^
  "if($b.Length -ne 67108864){Write-Error ('Wrong image size: '+$b.Length); exit 2};" ^
  "if($b[510] -ne 0x55 -or $b[511] -ne 0xAA){Write-Error 'Missing MBR signature'; exit 3};" ^
  "$m=[Text.Encoding]::ASCII.GetString($b,432,8);" ^
  "if($m -ne 'KOSUSB72'){Write-Error ('Wrong installer marker: '+$m); exit 4};" ^
  "$v=[BitConverter]::ToUInt32($b,440); if($v -ne 0x09020005){Write-Error ('Wrong image version tag: 0x'+$v.ToString('X8')); exit 5};" ^
  "$vm=[Text.Encoding]::ASCII.GetString($b,444,2); if($vm -ne 'K7'){Write-Error ('Wrong version magic: '+$vm); exit 6};" ^
  "$mag=[Text.Encoding]::ASCII.GetString($b,416,4); if($mag -ne 'K64B'){Write-Error 'Missing boot-payload marker K64B'; exit 7};" ^
  "$n=[BitConverter]::ToUInt32($b,420); if($n -lt 16 -or $n -gt 130999){Write-Error ('Invalid active boot payload sectors: '+$n); exit 8};" ^
  "Write-Host ('Verified: 64 MiB installer media, actual boot payload '+($n*512)+' bytes, version 9.2.5.')"
if errorlevel 1 (
  echo Image verification failed. Do not flash this build.
  pause
  exit /b 1
)

python prepare_update.py "%IMG%" UPLOAD --expect-version 9.2.5
if errorlevel 1 (
  echo ERROR: Update preparation failed. Do NOT publish UPLOAD.
  pause
  exit /b 1
)
echo.
echo Build and image verification OK.
echo UPLOAD prepared. Publish latest_version.txt LAST.
echo Flash this file to USB in Rufus DD/raw mode:
echo   %IMG%
pause

exit /b 0
