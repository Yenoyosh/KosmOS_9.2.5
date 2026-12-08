"""Lossless shared/independent compression of related RGBA images; select smaller package."""
from pathlib import Path
import hashlib, json, zlib, struct
root=Path(__file__).resolve().parents[1]; a=root/'kernel/assets'
report={}
for label,pat in [('logo32','kosmos_logo_{}_32.rgba'),('intro192','kosmos_intro_{}_192.rgba')]:
 d=(a/pat.format('dark')).read_bytes();l=(a/pat.format('light')).read_bytes();assert len(d)==len(l)
 n=len(d)//4
 dp=[d[i::4] for i in range(4)];lp=[l[i::4] for i in range(4)]
 zd=zlib.compress(b''.join(dp),9);zl=zlib.compress(b''.join(lp),9)
 independent=struct.pack('<I',len(zd))+zd+zl
 shared=zlib.compress(b''.join(dp[:3]+lp[:3]+dp[3:]+lp[3:]),9)
 mode,payload=min([(3,independent),(2,shared)],key=lambda p:len(p[1]));packed=b'PCP1'+struct.pack('<IB',len(d),mode)+payload
 if mode==2:
  raw=zlib.decompress(payload);planes=[raw[i*n:(i+1)*n] for i in range(8)];dp2=planes[:3]+planes[6:7];lp2=planes[3:6]+planes[7:8]
 else:
  k=struct.unpack_from('<I',payload)[0];r1=zlib.decompress(payload[4:4+k]);r2=zlib.decompress(payload[4+k:]);dp2=[r1[i*n:(i+1)*n] for i in range(4)];lp2=[r2[i*n:(i+1)*n] for i in range(4)]
 assert bytes(v for pix in zip(*dp2) for v in pix)==d and bytes(v for pix in zip(*lp2) for v in pix)==l
 (a/f'{label}.pcp').write_bytes(packed);report[label]={'raw_bytes':len(d)+len(l),'independent_bytes':len(independent)+9,'shared_bytes':len(shared)+9,'package_bytes':len(packed),'mode':mode,'dark_sha256':hashlib.sha256(d).hexdigest(),'light_sha256':hashlib.sha256(l).hexdigest()};print(label,report[label])
(a/'picturecompress_manifest.json').write_text(json.dumps(report,indent=2)+'\n')
