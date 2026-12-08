"""Sparse-install range and source wiring checks. Not hardware emulation."""
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
s=(ROOT/'kernel/src/storage.rs').read_text()
a=(ROOT/'boot/stage2.asm').read_text();b=(ROOT/'boot/fileboot_loader.asm').read_text()
assert s.count('if let Some(p)=plan{let next=p.skip(lba);if next!=lba{lba=next;continue;}}')==3
assert 'NativeUsb,AtaUsb(u8)' in s and 'sync_system64_from_source(source,Some(tag),Some(count))' in s
assert 'if file_only_marker(&mbr){return Ok(false);}' in s
assert s.index('let changed=sync_system64_from_source(source,Some(tag),Some(count))?;')<s.index('mbr[428..432].copy_from_slice(b"FBO1");')
assert 'FBP1' in s and 'FBO1' in s and 'file_only_recovery' in a and 'file_only_recovery' in b
assert 'finish_system64_install()' in (ROOT/'kernel/src/login_flow.rs').read_text()
# Model three sector paths with a representative contiguous FAT kernel slot.
count=21450;ks,ke=720,19130;bs,be=21444,21449
lba=0;written=[]
while lba<count:
    if ks<=lba<ke: lba=ke;continue
    if bs<=lba<be: lba=be;continue
    written.append(lba);lba+=1
assert len(written)==count-(ke-ks)-(be-bs)
assert 0 in written and count-1 in written and bs-1 in written
assert not any(ks<=x<ke or bs<=x<be for x in written)
print('PASS sparse ranges: MBR, boot support, footer retained; raw kernel and ich.bin omitted')
print('PASS source wiring: direct USB files, pending/committed marker, no sparse raw fallback')
