import argparse, hashlib, pathlib, shutil, struct
p=argparse.ArgumentParser(description="Prepare KosmOS web update: tiny component header + changed-file payloads")
p.add_argument('image',type=pathlib.Path);p.add_argument('output',type=pathlib.Path);p.add_argument('--expect-version');a=p.parse_args()
a.output.mkdir(parents=True,exist_ok=True)
(a.output/'latest_version.txt').unlink(missing_ok=True)
b=a.image.read_bytes()
if len(b)<512 or b[510:512]!=b'\x55\xaa' or b[416:420]!=b'K64B' or b[424:428]!=b'FBV9': raise SystemExit('invalid KosmOS BIOS image')
version=struct.unpack_from('<I',b,440)[0];count=struct.unpack_from('<I',b,420)[0]
if count<4 or count*512>len(b): raise SystemExit('invalid payload sector count')
footer=b[(count-1)*512:count*512]
if footer[:8]!=b'K64SYS2\0' or footer[36:44]!=b'SYSTEM64': raise SystemExit('SYSTEM/64 footer missing')
root=a.image.parent/'SYSTEM'/'64';kernel=root/'hoch.elf';boot=root/'ich.bin'
if not kernel.is_file() or not boot.is_file(): raise SystemExit(f'missing {root}/hoch.elf or ich.bin; build the image first')
k=kernel.read_bytes();i=boot.read_bytes()
if struct.unpack_from('<I',footer,8)[0]!=version: raise SystemExit('image/footer version mismatch')
boot_lba,boot_len=struct.unpack_from('<II',footer,12)
kernel_len=struct.unpack_from('<I',footer,24)[0]
boot_sum,kernel_sum=struct.unpack_from('<II',footer,28)
if len(k)!=kernel_len or len(i)!=boot_len or sum(k)&0xffffffff!=kernel_sum or sum(i)&0xffffffff!=boot_sum: raise SystemExit('stale SYSTEM/64 build components')
if i[-4:]!=struct.pack('<I',version): raise SystemExit('ich.bin release tag mismatch')
if b[boot_lba*512:boot_lba*512+boot_len]!=i: raise SystemExit('ich.bin differs from embedded image')
if not k.startswith(b'\x7fELF\x02\x01'): raise SystemExit('invalid ELF64 kernel')
first_cluster=struct.unpack_from('<I',footer,20)[0];data_start=struct.unpack_from('<I',footer,48)[0];spc=footer[56];original_boot_lba=struct.unpack_from('<I',footer,64)[0]
fat_kernel_lba=data_start+(first_cluster-2)*spc;kernel_sectors=(len(k)+511)//512
if first_cluster<2 or not spc or fat_kernel_lba<0 or fat_kernel_lba+kernel_sectors>=count: raise SystemExit('invalid kernel slot')
if b[fat_kernel_lba*512:fat_kernel_lba*512+len(k)]!=k: raise SystemExit('hoch.elf differs from embedded FAT kernel')
ver=f'{version>>24}.{version>>16&255}.{version&65535}'
if a.expect_version and ver!=a.expect_version: raise SystemExit(f'image version {ver}, expected {a.expect_version}')
kernel_header=(
    'KOSMOS-HOCHELF-1\n'
    f'version={ver}\n'
    f'size={len(k)}\n'
    f'sha256={hashlib.sha256(k).hexdigest()}\n'
    f'original_boot_lba={original_boot_lba}\n'
    f'fat_kernel_lba={fat_kernel_lba}\n'
    f'kernel_sectors={kernel_sectors}\n'
)
boot_header=(
    'KOSMOS-ICHBIN-1\n'
    f'version={ver}\n'
    f'size={len(i)}\n'
    f'sha256={hashlib.sha256(i).hexdigest()}\n'
)
a.output.mkdir(parents=True,exist_ok=True)
(a.output/'latest.img').unlink(missing_ok=True)
shutil.copyfile(kernel,a.output/'hoch.elf');shutil.copyfile(boot,a.output/'ich.bin')
(a.output/'hoch.elf.header').write_text(kernel_header,encoding='ascii',newline='\n')
(a.output/'ich.bin.header').write_text(boot_header,encoding='ascii',newline='\n')
(a.output/'latest_version.txt').write_text(ver+'\n',encoding='ascii',newline='\n')
print(f'Prepared KosmOS {ver} in {a.output}')
print('Upload: hoch.elf, hoch.elf.header, ich.bin, ich.bin.header, then latest_version.txt LAST.')
