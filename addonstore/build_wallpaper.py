#!/usr/bin/env python3
"""Build downloadable KWP1 packages and tiny JPEG previews (Pillow required)."""
import argparse, hashlib, struct, zlib, pathlib, re
from PIL import Image, ImageOps

def raw565(im):
    return b''.join(struct.pack('<H', ((r>>3)<<11)|((g>>2)<<5)|(b>>3)) for r,g,b in im.convert('RGB').getdata())
def pack_raw(raw,w,h):
    values=struct.unpack('<%dH'%(w*h),raw)
    opts=[b'\x00'+zlib.compress(raw,9)]
    for mode in (1,2):
        d=bytearray(len(raw))
        for i,v in enumerate(values):
            prev=values[i-1] if mode==1 and i%w else values[i-w] if mode==2 and i>=w else 0
            struct.pack_into('<H',d,i*2,(v-prev)&65535)
        opts.append(bytes([mode])+zlib.compress(d,9))
    return min(opts,key=len)
def unpack(packed,w,h):
    mode=packed[0]; raw=bytearray(zlib.decompress(packed[1:])); assert len(raw)==w*h*2 and mode in (0,1,2)
    if mode:
        for i in range(w*h):
            j=i-1 if mode==1 and i%w else i-w if mode==2 and i>=w else None
            if j is not None: struct.pack_into('<H',raw,i*2,(struct.unpack_from('<H',raw,i*2)[0]+struct.unpack_from('<H',raw,j*2)[0])&65535)
    return bytes(raw)
def build(image,id,name,author,license,source,description,out,width=1280,height=720):
    if not 0<=id<=999999 or not 1<=width<=1920 or not 1<=height<=1080: raise ValueError('invalid ID or dimensions')
    for s in (name,author,license,source,description):
        if '\n' in s or '\r' in s: raise ValueError('metadata must be single-line')
    out.mkdir(parents=True,exist_ok=True)
    im=Image.open(image).convert('RGB'); im=ImageOps.fit(im,(width,height),Image.Resampling.LANCZOS)
    raw=raw565(im); p=pack_raw(raw,width,height); assert unpack(p,width,height)==raw
    package=struct.pack('<4sHHB3xI32s',b'KWP1',width,height,p[0],len(raw),hashlib.sha256(raw).digest())+p[1:]
    (out/f'pctr_{id}.kwp').write_bytes(package)
    thumb=ImageOps.fit(im,(96,54),Image.Resampling.LANCZOS); thumb.save(out/f'thumb_{id}.jpg',quality=35,optimize=True)
    metadata={'id':id,'name':name,'author':author,'license':license,'source':source,'description':description,'width':width,'height':height,'format':'KWP1','size':len(package),'sha256':hashlib.sha256(package).hexdigest(),'file':f'pctr_{id}.kwp','preview':f'thumb_{id}.jpg','changes':'Cropped, converted to RGB565, losslessly compressed after conversion'}
    (out/f'dscrptn_{id}.txt').write_text(''.join(f'{k}={v}\n' for k,v in metadata.items()),encoding='utf-8')
    ids=sorted(int(m.group(1)) for f in out.glob('dscrptn_*.txt') if (m:=re.fullmatch(r'dscrptn_(\d+)\.txt',f.name)) and (out/f'pctr_{m.group(1)}.kwp').is_file() and (out/f'thumb_{m.group(1)}.jpg').is_file())
    (out/'index.txt').write_text(''.join(f'{i}\n' for i in ids),encoding='ascii')
    print(f'{name}: {width}x{height}, {len(package)} bytes, thumbnail {(out/f"thumb_{id}.jpg").stat().st_size} bytes')
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('image',type=pathlib.Path);p.add_argument('id',type=int);p.add_argument('--name',required=True);p.add_argument('--author',required=True);p.add_argument('--license',required=True);p.add_argument('--source',required=True);p.add_argument('--description',default='KosmOS Universe');p.add_argument('--width',type=int,default=1280);p.add_argument('--height',type=int,default=720);p.add_argument('--output',type=pathlib.Path,default=pathlib.Path(__file__).parent/'output');a=p.parse_args();build(a.image,a.id,a.name,a.author,a.license,a.source,a.description,a.output,a.width,a.height)
