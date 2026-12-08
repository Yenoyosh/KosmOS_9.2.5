param([Parameter(Mandatory=$true)][string]$Image)
$ErrorActionPreference = 'Stop'
try {
  $bytes=[IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Image).ProviderPath)
  if($bytes.Length -ne 67108864) {throw 'Wrong size (expected 64 MiB)'}
  if($bytes[510] -ne 85 -or $bytes[511] -ne 170) {throw 'No MBR signature'}
  $ascii=[Text.Encoding]::ASCII
  if($ascii.GetString($bytes,432,8) -ne 'KOSUSB82') {throw 'Wrong UEFI install marker'}
  if($ascii.GetString($bytes,444,2) -ne 'K8') {throw 'Wrong version magic'}
  if([BitConverter]::ToUInt32($bytes,440) -ne 0x08090005) {throw 'Wrong version code'}
  if($ascii.GetString($bytes,416,4) -ne 'K64B') {throw 'Missing copy length signature'}
  if($bytes[450] -ne 12) {throw 'Not MBR FAT32-LBA'}
  $start=[BitConverter]::ToUInt32($bytes,454)
  $count=[BitConverter]::ToUInt32($bytes,458)
  $sectors=[BitConverter]::ToUInt32($bytes,420)
  if($start -ne 2048 -or $count -lt 65536 -or $sectors -ne $start+$count -or $sectors -ge 131072) {
    throw 'FAT32 partition may overlap the KosmFS reserved region'
  }
  if($ascii.GetString($bytes,($start*512+82),5) -ne 'FAT32') {throw 'Missing FAT32 BPB signature'}
  Write-Host "UEFI raw image VERIFIED: 64MiB; FAT32 end LBA $sectors; marker KOSUSB82; KosmOS 8.9.9."
  exit 0
} catch {
  Write-Error $_
  exit 2
}
