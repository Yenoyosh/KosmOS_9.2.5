#!/usr/bin/env python3
"""Validate two built web release directories BEFORE publishing.
Checks actual release bytes and the FileBoot geometry required by the kernel.
Does not replace a real boot test.
"""
from pathlib import Path
import hashlib,sys

def load(p, name, magic, ver):
    lines=(p/(name+'.header')).read_text().splitlines()
    assert lines[0]==magic, (p,name,'header magic')
    h=dict(x.split('=',1) for x in lines[1:] if '=' in x)
    data=(p/name).read_bytes()
    assert h['version']==ver and int(h['size'])==len(data), (p,name,'version/size')
    assert h['sha256']==hashlib.sha256(data).hexdigest(), (p,name,'hash')
    if name=='ich.bin':
        a,b,c=map(int,ver.split('.'))
        assert data[-4:]==((a<<24)|(b<<16)|c).to_bytes(4,'little'),(p,'loader tag')
    return h

def main():
    if len(sys.argv)!=3: raise SystemExit('Usage: python tools/check_update_pair.py <old/UPLOAD> <new/UPLOAD>')
    a,b=map(Path,sys.argv[1:]); kh=[];bh=[]
    versions=[(p/'latest_version.txt').read_text().strip() for p in (a,b)]
    assert tuple(map(int,versions[1].split('.')))>tuple(map(int,versions[0].split('.'))), 'new version must be newer'
    for p,v in zip((a,b),versions):
        kh.append(load(p,'hoch.elf','KOSMOS-HOCHELF-1',v));bh.append(load(p,'ich.bin','KOSMOS-ICHBIN-1',v))
    assert kh[0]['sha256']!=kh[1]['sha256'],'kernel hash did not change'
    assert bh[0]['sha256']!=bh[1]['sha256'],'loader hash did not change'
    for key in ('size','original_boot_lba','fat_kernel_lba','kernel_sectors'):
        assert kh[0][key]==kh[1][key],f'FileUpdate incompatible geometry ({key}): {kh[0][key]} vs {kh[1][key]}; use a fresh USB installation instead'
    print('PASS: actual component hashes and versions differ, FileBoot slot geometry matches. Ready for hardware FileUpdate test.')
if __name__=='__main__':main()
