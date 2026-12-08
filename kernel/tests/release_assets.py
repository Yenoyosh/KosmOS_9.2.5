from pathlib import Path
import hashlib,struct,zlib,json,sys,tempfile
from PIL import Image
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'addonstore'))
from build_wallpaper import unpack,build
out=ROOT/'addonstore/output'
def check_package(path):
 p=path.read_bytes(); magic,w,h,mode,n,digest=struct.unpack_from('<4sHHB3xI32s',p)
 assert magic==b'KWP1' and n==w*h*2
 assert hashlib.sha256(unpack(bytes([mode])+p[48:],w,h)).digest()==digest
 return w,h
for id in [0,1]:
 p=out/f'pctr_{id}.kwp';meta=dict(l.split('=',1) for l in (out/f'dscrptn_{id}.txt').read_text().splitlines())
 assert int(meta['id'])==id and int(meta['size'])==p.stat().st_size
 assert hashlib.sha256(p.read_bytes()).hexdigest()==meta['sha256']
 assert check_package(p)==(int(meta['width']),int(meta['height']))
 thumb=out/f'thumb_{id}.jpg';assert Image.open(thumb).size==(96,54) and thumb.stat().st_size<1024
 print('PASS KWP1',id,check_package(p),p.stat().st_size,'thumbnail',thumb.stat().st_size)
assert (out/'index.txt').read_text().split()==['0','1']
with tempfile.TemporaryDirectory() as t:
 t=Path(t);i=t/'test.png';Image.new('RGB',(16,12),(30,99,70)).save(i)
 for id in (3,42):
  build(i,id,'Test','Author','Test','https://example.org','Test',t/'output',16,12)
  assert check_package(t/'output'/f'pctr_{id}.kwp')==(16,12)
 assert (t/'output/index.txt').read_text().split()==['3','42']
print('PASS sparse IDs 3 and 42')
a=ROOT/'kernel/assets';m=json.loads((a/'picturecompress_manifest.json').read_text())
for name,v in m.items():
 p=(a/f'{name}.pcp').read_bytes();assert p[:4]==b'PCP1' and len(p)==v['package_bytes'];n=struct.unpack_from('<I',p,4)[0]//4
 if p[8]==2:
  raw=zlib.decompress(p[9:]);planes=[raw[i*n:(i+1)*n] for i in range(8)];dp=planes[:3]+planes[6:7];lp=planes[3:6]+planes[7:8]
 else:
  assert p[8]==3;k=struct.unpack_from('<I',p,9)[0];r1=zlib.decompress(p[13:13+k]);r2=zlib.decompress(p[13+k:]);dp=[r1[i*n:(i+1)*n] for i in range(4)];lp=[r2[i*n:(i+1)*n] for i in range(4)]
 for planes,key in [(dp,'dark_sha256'),(lp,'light_sha256')]:assert hashlib.sha256(bytes(v for pix in zip(*planes) for v in pix)).hexdigest()==v[key]
 assert len(p)==min(v['shared_bytes'],v['independent_bytes'])
 print('PASS PictureCompress',name,len(p),'raw',v['raw_bytes'],'mode',p[8])
assert '(c)' in (ROOT/'credits.txt').read_text() and '\u00a9' not in (ROOT/'credits.txt').read_text()
print('PASS credits and generated assets (host Python only)')
