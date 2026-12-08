"""Host tests: disk format model + actual prepare_update subprocess. No firmware emulation."""
from pathlib import Path
import hashlib, struct, subprocess, sys, tempfile
ROOT=Path(__file__).resolve().parents[2]
VERSION=ROOT.joinpath('kernel/src/version.rs').read_text().split('pub const TEXT: &str = "')[1].split('"')[0]
a,b,c=map(int,VERSION.split('.')); TAG=(a<<24)|(b<<16)|c

def directory_lookup(header,path,limit):
    for i in range(limit):
        p=16+i*137
        name=header[p:p+128].split(b'\0',1)[0]
        if header[p+128]==2 and name==path:
            return struct.unpack_from('<II',header,p+129)
    return None

def test_sparse():
    header=bytearray(172*512);header[:8]=b'KOSMFSV9';struct.pack_into('<H',header,8,3)
    for slot,name,start,size in [(0,b'/SYSTEM/64/yo.shi',40,12),(9,b'/SYSTEM/64/ich.bin',41,1700),(127,b'/SYSTEM/64/hoch.elf',45,12202144)]:
        p=16+slot*137;header[p:p+len(name)]=name;header[p+128]=2;struct.pack_into('<II',header,p+129,start,size)
    assert directory_lookup(header,b'/SYSTEM/64/hoch.elf',3) is None
    assert directory_lookup(header,b'/SYSTEM/64/hoch.elf',128)==(45,12202144)
    assert directory_lookup(header,b'/SYSTEM/64/ich.bin',128)==(41,1700)
    for f in ('stage2.asm','fileboot_loader.asm'):
        src=ROOT.joinpath('boot',f).read_text();assert 'mov cx, 128' in src and 'mov cx, [es:8]' not in src
    print('PASS sparse 128-slot KosmFS lookup model and both source scans')

def test_prepare():
    with tempfile.TemporaryDirectory() as d:
        d=Path(d);sysdir=d/'SYSTEM'/'64';sysdir.mkdir(parents=True)
        k=b'\x7fELF\x02\x01'+bytes(range(256))*32;i=b'FILEBOOT'*180+struct.pack('<I',TAG)
        count=64;boot_lba=40;kernel_lba=4
        img=bytearray(count*512);img[510:512]=b'\x55\xaa';img[416:420]=b'K64B';img[424:428]=b'FBV9';struct.pack_into('<I',img,420,count);struct.pack_into('<I',img,440,TAG)
        footer=memoryview(img)[(count-1)*512:];footer[:8]=b'K64SYS2\0';struct.pack_into('<7I',footer,8,TAG,boot_lba,len(i),2,len(k),sum(i)&0xffffffff,sum(k)&0xffffffff);footer[36:44]=b'SYSTEM64';struct.pack_into('<I',footer,48,kernel_lba);footer[56]=1;struct.pack_into('<I',footer,64,2)
        img[kernel_lba*512:kernel_lba*512+len(k)]=k;img[boot_lba*512:boot_lba*512+len(i)]=i
        image=d/'kosmosv9-usb-bios.img';image.write_bytes(img);(sysdir/'hoch.elf').write_bytes(k);(sysdir/'ich.bin').write_bytes(i)
        out=d/'out';args=[sys.executable,str(ROOT/'prepare_update.py'),str(image),str(out),'--expect-version',VERSION]
        subprocess.run(args,check=True,capture_output=True)
        assert len(list(out.iterdir()))==5 and (out/'latest_version.txt').read_text().strip()==VERSION
        assert 'sha256='+hashlib.sha256(k).hexdigest() in (out/'hoch.elf.header').read_text()
        assert 'sha256='+hashlib.sha256(i).hexdigest() in (out/'ich.bin.header').read_text()
        assert (out/'hoch.elf').read_bytes()==k and (out/'ich.bin').read_bytes()==i
        # Same length and additive checksum, different bytes: actual payload comparison must reject.
        corrupt=bytearray(k);corrupt[8],corrupt[9]=corrupt[9],corrupt[8];(sysdir/'hoch.elf').write_bytes(corrupt)
        assert subprocess.run(args, capture_output=True).returncode!=0
        (sysdir/'hoch.elf').write_bytes(k)
        assert subprocess.run(args[:-1]+['0.0.0'],capture_output=True).returncode!=0
    print('PASS prepare_update: all five files, hashes, stale binary rejection, version rejection')

def test_wiring():
    up=(ROOT/'kernel/src/updater.rs').read_text();st=(ROOT/'kernel/src/storage.rs').read_text();desk=(ROOT/'kernel/src/desktop_windows.rs').read_text();loader=(ROOT/'boot/fileboot_loader.asm').read_text();stage=(ROOT/'boot/stage2.asm').read_text()
    assert 'disk::commit_system64_set' in up
    assert 'disk::verify_file_sha256' in up and 'read_extent' in st
    assert 'stage_small' in up and 'LOCAL_COMMIT' in up
    assert 'jmp resident_restart_fallback' in loader and 'KERNEL READ: /SYSTEM/64/hoch.elf' in loader
    assert 'cmp eax, [expected_tag]' in stage and 'loader_version_tag dd FILEBOOT_TAG' in loader
    assert 'media_click_action(node)' in desk and 'open_page_video()' in desk
    assert 'scrndrv status' in desk and 'scrndrv::reset_display()' in desk
    print('PASS source wiring checks (not a Rust or NASM compile)')

test_sparse();test_prepare();test_wiring()
