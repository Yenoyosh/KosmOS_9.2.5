"""Host-side validation of exact RGB565 reconstruction and packed asset layout."""
from pathlib import Path
import hashlib, json, struct, zlib
root=Path(__file__).resolve().parents[2]
a=root/'kernel/assets';m=json.loads((a/'wallpaper_manifest.json').read_text())
raw_total=packed_total=0
for name,h in m.items():
    packed=(a/f'wallpaper_{name}.kwp').read_bytes();mode=packed[0];w=h['width'];height=h['height']
    assert len(packed)==h['compressed_bytes'] and mode==h['mode']
    data=bytearray(zlib.decompress(packed[1:]));assert len(data)==w*height*2==h['raw_bytes']
    assert mode in (0,1,2)
    # Same wrapping predictor inverse as the Rust renderer.
    if mode:
        for y in range(height):
            for x in range(w):
                p=(y*w+x)*2
                q=p-2 if mode==1 and x>0 else p-w*2 if mode==2 and y>0 else None
                if q is not None:
                    v=(int.from_bytes(data[p:p+2],'little')+int.from_bytes(data[q:q+2],'little'))&65535
                    data[p:p+2]=v.to_bytes(2,'little')
    assert hashlib.sha256(data).hexdigest()==h['sha256'],name
    preview=zlib.decompress((a/f'wallpaper_{name}.preview.z').read_bytes());assert len(preview)==h['preview_bytes']==96*60*2
    raw_total+=len(data);packed_total+=len(packed)+(a/f'wallpaper_{name}.preview.z').stat().st_size
    print(f'PASS {name}: {len(data)} -> {len(packed)} bytes (+ {len(preview)} preview), exact RGB565 SHA-256')
assert set(m)=={'dark','light','gull','saturn','mystic'}
assert packed_total<=1123912
assert m['mystic']['width']==800 and m['mystic']['height']==450
assert not list(a.glob('*_rgb565.bin'))
assert 'with_pixels' in (root/'kernel/src/console.rs').read_text()
assert 'crate::wallpaper::preview' in (root/'kernel/src/setup_ui.rs').read_text()
print(f'PASS: all five wallpaper sets: {raw_total} raw bytes -> {packed_total} packed bytes including previews')
