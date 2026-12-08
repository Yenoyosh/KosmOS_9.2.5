"""Host-side source checks, not a Rust or firmware build."""
from pathlib import Path
import re, math
r=Path(__file__).resolve().parents[2]
def t(p):return (r/p).read_text(encoding='utf-8')
v=t('kernel/src/version.rs');s=t('kernel/src/storage.rs');u=t('kernel/src/updater.rs');e=t('kernel/src/paged_edt.rs');w=t('kernel/src/wallpaper_store.rs');f=t('kernel/src/fluent_shell.rs')
ver=re.search(r'TEXT: &str = "([0-9.]+)"',v).group(1)
a,b,c=map(int,ver.split('.'))
assert f'0x{(a<<24)|(b<<16)|c:08x}' in v
assert f'version = "{ver}"' in t('kernel/Cargo.toml')
assert math.ceil((16+640*137)/512)==172
assert 'MAX_ENTRIES: usize = 640' in s and 'HEADER_SECTORS: u32 = 172' in s
assert 'MAX_USER_FILE_BYTES: usize = 5 * 1024 * 1024' in s
assert 'allocate_extent(&header,sectors)' in s and 'write_file_stream' in s
assert 'PAGE:usize=16*1024' in e and 'self.read_raw(offset,out)' in e
assert 'commit_system64_set' in u and 'USB installation required' in u
assert 'UTV1' not in u and not (r/'boot/update_recovery.asm').exists()
assert '10*1024*1024' in u and 'FBV9' in t('boot/bootloader.asm')
assert 'Job::Remove' in w and 'RECEIVED' in w and 'Previous' in w
assert 'WALLPAPER_DROPDOWN' in f
assert 'KOSMFS V9' in t('kernel/src/login_flow.rs').upper()
assert f'ACTIVE ich.bin: {ver}' in t('boot/fileboot_loader.asm')
assert f'Preloader {ver}' in t('boot/stage2.asm')
print('PASS: release identity, source wiring for V9 filesystem, paged EDT, component-only update and wallpaper store')
