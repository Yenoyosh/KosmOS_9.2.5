//! Bounded image decoders used by the KosmOS browser.
//! PNG: zlib/DEFLATE + PNG filters, 8-bit grayscale/RGB/indexed/GA/RGBA, non-interlaced.
//! JPEG/JPG: baseline sequential Huffman JPEG (SOF0), common 4:4:4/4:2:2/4:2:0 sampling.
//! SVG: rasterizes a practical static subset (rect/circle/ellipse/line/polyline/polygon/path).
#![allow(dead_code)]

use alloc::vec;
use alloc::vec::Vec;

const MAX_PIXELS: usize = 4_194_304;
const MAX_DEFLATE: usize = 12 * 1024 * 1024;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ImageFormat { Png, Jpeg, Svg }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum DecodeError { Unsupported, Invalid, Truncated, TooLarge, Inflate }

pub struct DecodedImage { pub width:usize, pub height:usize, pub pixels:Vec<u8>, pub format:ImageFormat }

pub fn decode(data:&[u8],hint:&[u8])->Result<DecodedImage,DecodeError>{
    if data.starts_with(b"\x89PNG\r\n\x1a\n") || contains_ci(hint,b"png") { return decode_png(data); }
    if data.starts_with(&[0xff,0xd8]) || contains_ci(hint,b"jpeg") || contains_ci(hint,b"jpg") { return decode_jpeg(data); }
    let t=trim(data);if t.starts_with(b"<svg")||t.starts_with(b"<?xml")||contains_ci(hint,b"svg"){return decode_svg(data);}
    Err(DecodeError::Unsupported)
}
fn contains_ci(h:&[u8],n:&[u8])->bool{n.len()<=h.len()&&(0..=h.len()-n.len()).any(|i|h[i..i+n.len()].eq_ignore_ascii_case(n))}
fn trim(mut s:&[u8])->&[u8]{while !s.is_empty()&&s[0].is_ascii_whitespace(){s=&s[1..];}while !s.is_empty()&&s[s.len()-1].is_ascii_whitespace(){s=&s[..s.len()-1];}s}
fn be32(s:&[u8])->Result<u32,DecodeError>{if s.len()<4{return Err(DecodeError::Truncated)}Ok(u32::from_be_bytes([s[0],s[1],s[2],s[3]]))}
fn be16(s:&[u8])->Result<u16,DecodeError>{if s.len()<2{return Err(DecodeError::Truncated)}Ok(u16::from_be_bytes([s[0],s[1]]))}

// ---------------- DEFLATE ----------------
struct Bits<'a>{s:&'a[u8],p:usize,buf:u32,n:u8}
impl<'a> Bits<'a>{fn new(s:&'a[u8])->Self{Self{s,p:0,buf:0,n:0}}fn get(&mut self,n:u8)->Result<u32,DecodeError>{while self.n<n{if self.p>=self.s.len(){return Err(DecodeError::Truncated)}self.buf|=(self.s[self.p]as u32)<<self.n;self.n+=8;self.p+=1;}let m=if n==32{u32::MAX}else{(1u32<<n)-1};let v=self.buf&m;self.buf>>=n;self.n-=n;Ok(v)}fn align(&mut self){self.buf=0;self.n=0;}}
// Canonical DEFLATE table: one lookup per code length instead of a linear scan of every symbol.
#[derive(Clone)]struct Huff{count:[u16;16],first:[u16;16],offset:[u16;16],syms:[u16;288]}
impl Huff{
 fn build(lengths:&[u8])->Result<Self,DecodeError>{
  if lengths.len()>288{return Err(DecodeError::Inflate);}
  let mut h=Self{count:[0;16],first:[0;16],offset:[0;16],syms:[0;288]};
  for &l in lengths{if l>15{return Err(DecodeError::Inflate);}if l>0{h.count[l as usize]+=1;}}
  let mut code=0u32;let mut pos=0u16;
  for len in 1..=15{code=(code+h.count[len-1] as u32)<<1;if code+h.count[len] as u32>(1u32<<len){return Err(DecodeError::Inflate);}h.first[len]=code as u16;h.offset[len]=pos;pos+=h.count[len];}
  let mut next=h.offset;
  for (sym,&l) in lengths.iter().enumerate(){if l>0{let l=l as usize;h.syms[next[l]as usize]=sym as u16;next[l]+=1;}}
  Ok(h)
 }
 fn decode(&self,b:&mut Bits)->Result<u16,DecodeError>{let mut code=0u32;for len in 1..=15{code=(code<<1)|b.get(1)?;let first=self.first[len]as u32;if code>=first&&code-first<self.count[len]as u32{return Ok(self.syms[self.offset[len]as usize+(code-first)as usize]);}}Err(DecodeError::Inflate)}
}
fn fixed()->(Huff,Huff){let mut ll=[0u8;288];for i in 0..=143{ll[i]=8}for i in 144..=255{ll[i]=9}for i in 256..=279{ll[i]=7}for i in 280..=287{ll[i]=8}let dl=[5u8;32];(Huff::build(&ll).unwrap(),Huff::build(&dl).unwrap())}
const LBASE:[usize;29]=[3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const LEXT:[u8;29]=[0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
const DBASE:[usize;30]=[1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];
const DEXT:[u8;30]=[0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13];
fn dynamic(b:&mut Bits)->Result<(Huff,Huff),DecodeError>{let hlit=b.get(5)? as usize+257;let hdist=b.get(5)? as usize+1;let hclen=b.get(4)? as usize+4;let order=[16usize,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15];let mut cl=[0u8;19];for i in 0..hclen{cl[order[i]]=b.get(3)? as u8;}let ch=Huff::build(&cl)?;let total=hlit+hdist;let mut lens=vec![0u8;total];let mut i=0;while i<total{let s=ch.decode(b)?;match s{0..=15=>{lens[i]=s as u8;i+=1},16=>{if i==0{return Err(DecodeError::Inflate)}let n=b.get(2)? as usize+3;let v=lens[i-1];for _ in 0..n{if i>=total{return Err(DecodeError::Inflate)}lens[i]=v;i+=1;}},17=>{let n=b.get(3)? as usize+3;i=i.checked_add(n).ok_or(DecodeError::TooLarge)?;if i>total{return Err(DecodeError::Inflate)}},18=>{let n=b.get(7)? as usize+11;i=i.checked_add(n).ok_or(DecodeError::TooLarge)?;if i>total{return Err(DecodeError::Inflate)}},_=>return Err(DecodeError::Inflate)}}Ok((Huff::build(&lens[..hlit])?,Huff::build(&lens[hlit..])?))}
pub(crate) fn inflate_zlib(s:&[u8],limit:usize)->Result<Vec<u8>,DecodeError>{if s.len()<6{return Err(DecodeError::Truncated)}let cmf=s[0];let flg=s[1];if cmf&0x0f!=8||(((cmf as u16)<<8)|flg as u16)%31!=0||flg&0x20!=0{return Err(DecodeError::Inflate)}let end=s.len().saturating_sub(4);let mut b=Bits::new(&s[2..end]);let mut out=Vec::new();out.try_reserve_exact(limit).map_err(|_|DecodeError::TooLarge)?;loop{let last=b.get(1)?!=0;let ty=b.get(2)?;if ty==0{b.align();let p=b.p;if p+4>b.s.len(){return Err(DecodeError::Truncated)}let len=u16::from_le_bytes([b.s[p],b.s[p+1]])as usize;let nlen=u16::from_le_bytes([b.s[p+2],b.s[p+3]]);if (len as u16)^nlen!=0xffff{return Err(DecodeError::Inflate)}b.p+=4;if b.p+len>b.s.len(){return Err(DecodeError::Truncated)}if out.len()+len>limit{return Err(DecodeError::TooLarge)}out.extend_from_slice(&b.s[b.p..b.p+len]);b.p+=len;}else if ty==1||ty==2{let(ll,dd)=if ty==1{fixed()}else{dynamic(&mut b)?};loop{let sym=ll.decode(&mut b)?;if sym<256{if out.len()>=limit{return Err(DecodeError::TooLarge)}out.push(sym as u8);}else if sym==256{break;}else if sym<=285{let li=(sym-257)as usize;let len=LBASE[li]+b.get(LEXT[li])? as usize;let ds=dd.decode(&mut b)? as usize;if ds>=30{return Err(DecodeError::Inflate)}let dist=DBASE[ds]+b.get(DEXT[ds])? as usize;if dist==0||dist>out.len()||out.len()+len>limit{return Err(DecodeError::Inflate)}for _ in 0..len{let v=out[out.len()-dist];out.push(v);}}else{return Err(DecodeError::Inflate)}}}else{return Err(DecodeError::Inflate)}if last{break;}}Ok(out)}

// ---------------- PNG ----------------
pub fn decode_png(data:&[u8])->Result<DecodedImage,DecodeError>{if !data.starts_with(b"\x89PNG\r\n\x1a\n"){return Err(DecodeError::Invalid)}let mut p=8usize;let(mut w,mut h,mut depth,mut ct,mut interlace)=(0usize,0usize,0u8,0u8,0u8);let mut idat=Vec::new();let mut pal=Vec::new();let mut trns=Vec::new();while p+12<=data.len(){let n=be32(&data[p..p+4])? as usize;let kind=&data[p+4..p+8];let a=p+8;let e=a.checked_add(n).ok_or(DecodeError::TooLarge)?;if e+4>data.len(){return Err(DecodeError::Truncated)}let chunk=&data[a..e];if kind==b"IHDR"{if n!=13{return Err(DecodeError::Invalid)}w=be32(chunk)? as usize;h=be32(&chunk[4..])? as usize;depth=chunk[8];ct=chunk[9];interlace=chunk[12];}else if kind==b"IDAT"{if idat.len()+n>MAX_DEFLATE{return Err(DecodeError::TooLarge)}idat.extend_from_slice(chunk);}else if kind==b"PLTE"{pal.extend_from_slice(chunk);}else if kind==b"tRNS"{trns.extend_from_slice(chunk);}else if kind==b"IEND"{break;}p=e+4;}if w==0||h==0||w.checked_mul(h).ok_or(DecodeError::TooLarge)?>MAX_PIXELS||depth!=8||interlace!=0{return Err(DecodeError::Unsupported)}let chans=match ct{0=>1,2=>3,3=>1,4=>2,6=>4,_=>return Err(DecodeError::Unsupported)};let stride=w.checked_mul(chans).ok_or(DecodeError::TooLarge)?;let need=h.checked_mul(stride+1).ok_or(DecodeError::TooLarge)?;let raw=inflate_zlib(&idat,need+64)?;if raw.len()<need{return Err(DecodeError::Truncated)}let mut scan=vec![0u8;stride*h];let bpp=chans;let mut ip=0usize;for y in 0..h{let f=raw[ip];ip+=1;for x in 0..stride{let a=if x>=bpp{scan[y*stride+x-bpp]}else{0};let b=if y>0{scan[(y-1)*stride+x]}else{0};let c=if y>0&&x>=bpp{scan[(y-1)*stride+x-bpp]}else{0};let v=raw[ip];ip+=1;scan[y*stride+x]=match f{0=>v,1=>v.wrapping_add(a),2=>v.wrapping_add(b),3=>v.wrapping_add(((a as u16+b as u16)/2)as u8),4=>v.wrapping_add(paeth(a,b,c)),_=>return Err(DecodeError::Invalid)};}}
let mut px=vec![0u8;w*h*4];for i in 0..w*h{let o=i*4;match ct{0=>{let g=scan[i];px[o]=g;px[o+1]=g;px[o+2]=g;px[o+3]=255},2=>{let q=i*3;px[o]=scan[q];px[o+1]=scan[q+1];px[o+2]=scan[q+2];px[o+3]=255},3=>{let idx=scan[i]as usize;let q=idx*3;if q+2>=pal.len(){return Err(DecodeError::Invalid)}px[o]=pal[q];px[o+1]=pal[q+1];px[o+2]=pal[q+2];px[o+3]=trns.get(idx).copied().unwrap_or(255)},4=>{let q=i*2;let g=scan[q];px[o]=g;px[o+1]=g;px[o+2]=g;px[o+3]=scan[q+1]},6=>{let q=i*4;px[o..o+4].copy_from_slice(&scan[q..q+4])},_=>{}}}Ok(DecodedImage{width:w,height:h,pixels:px,format:ImageFormat::Png})}
fn paeth(a:u8,b:u8,c:u8)->u8{let p=a as i32+b as i32-c as i32;let pa=(p-a as i32).abs();let pb=(p-b as i32).abs();let pc=(p-c as i32).abs();if pa<=pb&&pa<=pc{a}else if pb<=pc{b}else{c}}

// ---------------- JPEG ----------------
#[derive(Clone,Copy)]struct JHuff{bits:[u8;17],vals:[u8;256],n:usize}
impl JHuff{fn empty()->Self{Self{bits:[0;17],vals:[0;256],n:0}}fn decode(&self,b:&mut JBits)->Result<u8,DecodeError>{let mut code=0u16;let mut k=0usize;for len in 1..=16{code=(code<<1)|b.bit()? as u16;let count=self.bits[len]as usize;for j in 0..count{if k+j>=self.n{return Err(DecodeError::Invalid)}if canonical_code(&self.bits,len,k+j)==code{return Ok(self.vals[k+j]);}}k+=count;}Err(DecodeError::Invalid)}}
fn canonical_code(bits:&[u8;17],len:usize,index:usize)->u16{let mut code=0u16;let mut base=0usize;for l in 1..=len{let c=bits[l]as usize;if l==len{return code+(index-base)as u16;}code=(code+c as u16)<<1;base+=c;}code}
struct JBits<'a>{s:&'a[u8],p:usize,buf:u32,n:u8}
impl<'a> JBits<'a>{fn new(s:&'a[u8])->Self{Self{s,p:0,buf:0,n:0}}fn byte(&mut self)->Result<u8,DecodeError>{if self.p>=self.s.len(){return Err(DecodeError::Truncated)}let v=self.s[self.p];self.p+=1;if v==0xff{if self.p>=self.s.len(){return Err(DecodeError::Truncated)}let n=self.s[self.p];if n==0x00{self.p+=1;return Ok(0xff)}return Err(DecodeError::Unsupported)}Ok(v)}fn bit(&mut self)->Result<u8,DecodeError>{if self.n==0{self.buf=self.byte()? as u32;self.n=8;}self.n-=1;Ok(((self.buf>>self.n)&1)as u8)}fn get(&mut self,n:u8)->Result<u16,DecodeError>{let mut v=0u16;for _ in 0..n{v=(v<<1)|self.bit()? as u16;}Ok(v)}fn restart(&mut self)->Result<(),DecodeError>{self.n=0;self.buf=0;while self.p<self.s.len()&&self.s[self.p]==0xff{self.p+=1;}if self.p>=self.s.len(){return Err(DecodeError::Truncated)}let m=self.s[self.p];self.p+=1;if (0xd0..=0xd7).contains(&m){Ok(())}else{Err(DecodeError::Invalid)}}}
#[derive(Clone,Copy)]struct Comp{id:u8,h:u8,v:u8,tq:u8,td:u8,ta:u8,dc:i32}
impl Comp{const fn empty()->Self{Self{id:0,h:1,v:1,tq:0,td:0,ta:0,dc:0}}}
const ZZ:[usize;64]=[0,1,8,16,9,2,3,10,17,24,32,25,18,11,4,5,12,19,26,33,40,48,41,34,27,20,13,6,7,14,21,28,35,42,49,56,57,50,43,36,29,22,15,23,30,37,44,51,58,59,52,45,38,31,39,46,53,60,61,54,47,55,62,63];
const COS:[[i32;8];8]=[
[16384,16384,16384,16384,16384,16384,16384,16384],
[16069,13623,9102,3196,-3196,-9102,-13623,-16069],
[15137,6270,-6270,-15137,-15137,-6270,6270,15137],
[13623,-3196,-16069,-9102,9102,16069,3196,-13623],
[11585,-11585,-11585,11585,11585,-11585,-11585,11585],
[9102,-16069,3196,13623,-13623,-3196,16069,-9102],
[6270,-15137,15137,-6270,-6270,15137,-15137,6270],
[3196,-9102,13623,-16069,16069,-13623,9102,-3196]];
fn extend(v:u16,n:u8)->i32{if n==0{return 0}let vt=1u16<<(n-1);if v<vt{v as i32+1-(1i32<<n)}else{v as i32}}
fn idct(coef:&[i32;64],out:&mut[i16;64]){for y in 0..8{for x in 0..8{let mut sum=0i64;for v in 0..8{for u in 0..8{let cu=if u==0{11585i64}else{16384};let cv=if v==0{11585i64}else{16384};sum+=coef[v*8+u]as i64*cu*cv*COS[u][x]as i64*COS[v][y]as i64;}}let val=((sum+(1i64<<57))>>58)as i32+128;out[y*8+x]=val.clamp(0,255)as i16;}}}
fn decode_block(bits:&mut JBits,dc:&JHuff,ac:&JHuff,q:&[u16;64],pred:&mut i32)->Result<[i16;64],DecodeError>{let mut c=[0i32;64];let s=dc.decode(bits)?;let d=extend(bits.get(s)?,s);*pred+=d;c[0]=*pred*q[0]as i32;let mut k=1usize;while k<64{let rs=ac.decode(bits)?;if rs==0{break;}let r=(rs>>4)as usize;let sz=rs&15;if sz==0{if r==15{k+=16;continue}else{return Err(DecodeError::Invalid)}}k+=r;if k>=64{return Err(DecodeError::Invalid)}let v=extend(bits.get(sz)?,sz);let z=ZZ[k];c[z]=v*q[z]as i32;k+=1;}let mut o=[0i16;64];idct(&c,&mut o);Ok(o)}
/// Parse dimensions before handing untrusted compressed pixels to the decoder.
pub fn raster_dimensions(data:&[u8])->Option<(usize,usize)>{
    if data.starts_with(b"\x89PNG\r\n\x1a\n"){
        if data.get(12..16)?!=b"IHDR"{return None;}
        let w=be32(data.get(16..20)?).ok()? as usize;let h=be32(data.get(20..24)?).ok()? as usize;
        return (w>0&&h>0).then_some((w,h));
    }
    if !data.starts_with(&[0xff,0xd8]){return None;}
    let mut p=2usize;
    while p<data.len(){
        if data[p]!=0xff{return None;}
        while data.get(p)==Some(&0xff){p+=1;}
        let marker=*data.get(p)?;p+=1;
        if marker==0xda||marker==0xd9{return None;}
        if marker==0x01||marker==0xd8||matches!(marker,0xd0..=0xd7){continue;}
        let len=be16(data.get(p..p.checked_add(2)?)?).ok()? as usize;
        if len<2{return None;}let end=p.checked_add(len)?;let seg=data.get(p..end)?;
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf){
            let h=be16(seg.get(3..5)?).ok()? as usize;let w=be16(seg.get(5..7)?).ok()? as usize;
            return (w>0&&h>0).then_some((w,h));
        }
        p=end;
    }
    None
}
pub fn decode_jpeg(data:&[u8])->Result<DecodedImage,DecodeError>{
    let (w,h)=raster_dimensions(data).ok_or(DecodeError::Invalid)?;
    if w>4096||h>4096||w.checked_mul(h).map_or(true,|n|n>MAX_PIXELS){return Err(DecodeError::TooLarge);}
    // BrowserCore 8 uses zune-jpeg first. The old hand-written decoder remains
    // as an offline fallback for unusually constrained/corrupt files. This
    // fixes progressive JPEG, uncommon sampling and restart-marker corruption
    // seen on real web thumbnails/video preview frames.
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options=DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(4096).set_max_height(4096)
        .set_strict_mode(false).set_use_unsafe(false);
    let mut decoder=JpegDecoder::new_with_options(ZCursor::new(data),options);
    if let Ok(pixels)=decoder.decode(){
        if let Some((w,h))=decoder.dimensions(){
            if let Some(n)=w.checked_mul(h).filter(|&n|n>0&&n<=MAX_PIXELS){
                if pixels.len()==n*4{return Ok(DecodedImage{width:w,height:h,pixels,format:ImageFormat::Jpeg});}
                if pixels.len()==n*3||pixels.len()==n{
                    let mut rgba=Vec::new();rgba.try_reserve_exact(n*4).map_err(|_|DecodeError::TooLarge)?;
                    if pixels.len()==n*3{for p in pixels.chunks_exact(3){rgba.extend_from_slice(&[p[0],p[1],p[2],255]);}}
                    else{for g in pixels{rgba.extend_from_slice(&[g,g,g,255]);}}
                    return Ok(DecodedImage{width:w,height:h,pixels:rgba,format:ImageFormat::Jpeg});
                }
            }
        }
    }
    decode_jpeg_legacy(data)
}
fn decode_jpeg_legacy(data:&[u8])->Result<DecodedImage,DecodeError>{if data.len()<4||data[0]!=0xff||data[1]!=0xd8{return Err(DecodeError::Invalid)}let mut p=2usize;let mut qt=[[1u16;64];4];let mut haveq=[false;4];let mut hd=[JHuff::empty(),JHuff::empty(),JHuff::empty(),JHuff::empty()];let mut ha=[JHuff::empty(),JHuff::empty(),JHuff::empty(),JHuff::empty()];let mut comps=[Comp::empty();4];let mut cn=0usize;let(mut w,mut h)=(0usize,0usize);let mut scan=None;let mut restart_interval=0usize;while p+1<data.len(){while p<data.len()&&data[p]!=0xff{p+=1;}while p<data.len()&&data[p]==0xff{p+=1;}if p>=data.len(){break;}let m=data[p];p+=1;if m==0xd9{break;}if m==0x01||(0xd0..=0xd7).contains(&m){continue;}if p+2>data.len(){return Err(DecodeError::Truncated)}let len=be16(&data[p..])? as usize;if len<2||p+len>data.len(){return Err(DecodeError::Truncated)}let seg=&data[p+2..p+len];p+=len;match m{0xdb=>{let mut q=0;while q<seg.len(){let info=seg[q];q+=1;let id=(info&15)as usize;if id>=4||info>>4!=0||q+64>seg.len(){return Err(DecodeError::Unsupported)}for i in 0..64{qt[id][ZZ[i]]=seg[q+i]as u16;}haveq[id]=true;q+=64;}},0xc0=>{if seg.len()<6||seg[0]!=8{return Err(DecodeError::Unsupported)}h=be16(&seg[1..])? as usize;w=be16(&seg[3..])? as usize;cn=seg[5]as usize;if cn==0||cn>4||seg.len()<6+3*cn{return Err(DecodeError::Invalid)}for i in 0..cn{let q=6+i*3;comps[i]=Comp{id:seg[q],h:seg[q+1]>>4,v:seg[q+1]&15,tq:seg[q+2],td:0,ta:0,dc:0};if comps[i].h==0||comps[i].v==0||comps[i].tq>3{return Err(DecodeError::Invalid)}}},0xc4=>{let mut q=0;while q<seg.len(){let info=seg[q];q+=1;let class=info>>4;let id=(info&15)as usize;if id>=4||q+16>seg.len(){return Err(DecodeError::Invalid)}let mut hh=JHuff::empty();let mut total=0usize;for i in 1..=16{hh.bits[i]=seg[q+i-1];total+=hh.bits[i]as usize;}q+=16;if total>256||q+total>seg.len(){return Err(DecodeError::Invalid)}hh.vals[..total].copy_from_slice(&seg[q..q+total]);hh.n=total;q+=total;if class==0{hd[id]=hh}else if class==1{ha[id]=hh}else{return Err(DecodeError::Invalid)}}},0xda=>{if seg.is_empty(){return Err(DecodeError::Invalid)}let ns=seg[0]as usize;if seg.len()<1+2*ns+3{return Err(DecodeError::Invalid)}for i in 0..ns{let id=seg[1+i*2];let table=seg[2+i*2];let Some(ci)=(0..cn).find(|&x|comps[x].id==id)else{return Err(DecodeError::Invalid)};comps[ci].td=table>>4;comps[ci].ta=table&15;}if seg[1+2*ns]!=0||seg[2+2*ns]!=63||seg[3+2*ns]!=0{return Err(DecodeError::Unsupported)}scan=Some(p);break;},0xc2=>return Err(DecodeError::Unsupported),0xdd=>{if seg.len()!=2{return Err(DecodeError::Invalid)}restart_interval=be16(seg)? as usize;},_=>{}}}
let start=scan.ok_or(DecodeError::Invalid)?;if w==0||h==0||w.checked_mul(h).ok_or(DecodeError::TooLarge)?>MAX_PIXELS||cn==0{return Err(DecodeError::TooLarge)}for i in 0..cn{if !haveq[comps[i].tq as usize]{return Err(DecodeError::Invalid)}}let mh=(0..cn).map(|i|comps[i].h).max().unwrap_or(1)as usize;let mv=(0..cn).map(|i|comps[i].v).max().unwrap_or(1)as usize;let mcuw=mh*8;let mcuh=mv*8;let mx=(w+mcuw-1)/mcuw;let my=(h+mcuh-1)/mcuh;let mut planes:Vec<Vec<u8>>=Vec::new();let mut pw=[0usize;4];let mut ph=[0usize;4];for i in 0..cn{pw[i]=mx*comps[i].h as usize*8;ph[i]=my*comps[i].v as usize*8;planes.push(vec![0u8;pw[i]*ph[i]]);}let mut bits=JBits::new(&data[start..]);let mut mcu_since_restart=0usize;for yy in 0..my{for xx in 0..mx{for ci in 0..cn{let hs=comps[ci].h as usize;let vs=comps[ci].v as usize;for by in 0..vs{for bx in 0..hs{let td=comps[ci].td as usize;let ta=comps[ci].ta as usize;if td>=4||ta>=4{return Err(DecodeError::Invalid)}let block=decode_block(&mut bits,&hd[td],&ha[ta],&qt[comps[ci].tq as usize],&mut comps[ci].dc)?;let ox=(xx*hs+bx)*8;let oy=(yy*vs+by)*8;for yb in 0..8{let dst=(oy+yb)*pw[ci]+ox;for xb in 0..8{planes[ci][dst+xb]=block[yb*8+xb]as u8;}}}}}mcu_since_restart+=1;if restart_interval>0&&mcu_since_restart>=restart_interval&&!(yy+1==my&&xx+1==mx){bits.restart()?;for ci in 0..cn{comps[ci].dc=0;}mcu_since_restart=0;}}}
let mut px=vec![0u8;w*h*4];for y in 0..h{for x in 0..w{let mut sm=[128i32;4];for ci in 0..cn{let sx=x*comps[ci].h as usize/mh;let sy=y*comps[ci].v as usize/mv;sm[ci]=planes[ci][sy.min(ph[ci]-1)*pw[ci]+sx.min(pw[ci]-1)]as i32;}let(r,g,b)=if cn==1{(sm[0],sm[0],sm[0])}else{let yy=sm[0];let cb=sm[1]-128;let cr=sm[2]-128;(yy+((91881*cr)>>16),yy-((22554*cb+46802*cr)>>16),yy+((116130*cb)>>16))};let o=(y*w+x)*4;px[o]=r.clamp(0,255)as u8;px[o+1]=g.clamp(0,255)as u8;px[o+2]=b.clamp(0,255)as u8;px[o+3]=255;}}Ok(DecodedImage{width:w,height:h,pixels:px,format:ImageFormat::Jpeg})}

// ---------------- SVG ----------------
#[derive(Clone,Copy)]struct Paint{fill:Option<[u8;4]>,stroke:Option<[u8;4]>,sw:i32}
impl Paint{fn default()->Self{Self{fill:Some([0,0,0,255]),stroke:None,sw:1}}}
fn attr<'a>(tag:&'a[u8],name:&[u8])->Option<&'a[u8]>{let mut i=0usize;while i<tag.len(){while i<tag.len()&&tag[i].is_ascii_whitespace(){i+=1;}let s=i;while i<tag.len()&&(tag[i].is_ascii_alphanumeric()||matches!(tag[i],b'-'|b':'|b'_')){i+=1;}let e=i;while i<tag.len()&&tag[i].is_ascii_whitespace(){i+=1;}if i<tag.len()&&tag[i]==b'='{i+=1;while i<tag.len()&&tag[i].is_ascii_whitespace(){i+=1;}let q=if i<tag.len()&&(tag[i]==b'"'||tag[i]==b'\''){let x=tag[i];i+=1;x}else{0};let v=i;if q!=0{while i<tag.len()&&tag[i]!=q{i+=1;}}else{while i<tag.len()&&!tag[i].is_ascii_whitespace()&&tag[i]!=b'>'{i+=1;}}if tag[s..e].eq_ignore_ascii_case(name){return Some(&tag[v..i]);}if q!=0&&i<tag.len(){i+=1;}}else{i+=1;}}None}
fn num(v:Option<&[u8]>,d:f32)->f32{let Some(v)=v else{return d};let Ok(s)=core::str::from_utf8(trim(v))else{return d};parse_float(s).unwrap_or(d)}
fn parse_float(s:&str)->Option<f32>{let b=s.as_bytes();let mut i=0;let mut sign=1.0;if b.get(i)==Some(&b'-'){sign=-1.0;i+=1}else if b.get(i)==Some(&b'+'){i+=1}let mut v=0.0;let mut any=false;while i<b.len()&&b[i].is_ascii_digit(){v=v*10.0+(b[i]-b'0')as f32;i+=1;any=true;}if i<b.len()&&b[i]==b'.'{i+=1;let mut m=0.1;while i<b.len()&&b[i].is_ascii_digit(){v+=(b[i]-b'0')as f32*m;m*=0.1;i+=1;any=true;}}if !any{None}else{Some(v*sign)}}
fn color(v:&[u8])->Option<[u8;4]>{let x=trim(v);if x.eq_ignore_ascii_case(b"none"){return None}if x.len()==7&&x[0]==b'#'{let h=|c:u8|match c{b'0'..=b'9'=>Some(c-b'0'),b'a'..=b'f'=>Some(c-b'a'+10),b'A'..=b'F'=>Some(c-b'A'+10),_=>None};return Some([(h(x[1])?<<4)|h(x[2])?,(h(x[3])?<<4)|h(x[4])?,(h(x[5])?<<4)|h(x[6])?,255])}if x.len()==4&&x[0]==b'#'{let h=|c:u8|match c{b'0'..=b'9'=>Some(c-b'0'),b'a'..=b'f'=>Some(c-b'a'+10),b'A'..=b'F'=>Some(c-b'A'+10),_=>None};return Some([h(x[1])?*17,h(x[2])?*17,h(x[3])?*17,255])}let names:[(&[u8],[u8;4]);8]=[(b"black",[0,0,0,255]),(b"white",[255,255,255,255]),(b"red",[255,0,0,255]),(b"green",[0,128,0,255]),(b"blue",[0,0,255,255]),(b"gray",[128,128,128,255]),(b"grey",[128,128,128,255]),(b"transparent",[0,0,0,0])];for(n,c)in names{if x.eq_ignore_ascii_case(n){return Some(c)}}None}
fn paint(tag:&[u8])->Paint{let mut p=Paint::default();if let Some(v)=attr(tag,b"fill"){p.fill=color(v)}if let Some(v)=attr(tag,b"stroke"){p.stroke=color(v)}p.sw=num(attr(tag,b"stroke-width"),1.0).max(1.0)as i32;p}
fn set(px:&mut[u8],w:usize,h:usize,x:i32,y:i32,c:[u8;4]){if x<0||y<0||x>=w as i32||y>=h as i32{return}let o=(y as usize*w+x as usize)*4;let a=c[3]as u16;for k in 0..3{px[o+k]=((px[o+k]as u16*(255-a)+c[k]as u16*a+127)/255)as u8;}px[o+3]=255;}
fn line(px:&mut[u8],w:usize,h:usize,mut x0:i32,mut y0:i32,x1:i32,y1:i32,c:[u8;4],sw:i32){let dx=(x1-x0).abs();let sx=if x0<x1{1}else{-1};let dy=-(y1-y0).abs();let sy=if y0<y1{1}else{-1};let mut e=dx+dy;loop{for yy in -(sw/2)..=sw/2{for xx in -(sw/2)..=sw/2{set(px,w,h,x0+xx,y0+yy,c)}}if x0==x1&&y0==y1{break}let e2=2*e;if e2>=dy{e+=dy;x0+=sx}if e2<=dx{e+=dx;y0+=sy}}}
fn fill_rect(px:&mut[u8],w:usize,h:usize,x:i32,y:i32,rw:i32,rh:i32,c:[u8;4]){for yy in y.max(0)..(y+rh).min(h as i32){for xx in x.max(0)..(x+rw).min(w as i32){set(px,w,h,xx,yy,c)}}}
fn ellipse(px:&mut[u8],w:usize,h:usize,cx:f32,cy:f32,rx:f32,ry:f32,p:Paint){let minx=(cx-rx-2.0)as i32;let maxx=(cx+rx+2.0)as i32;let miny=(cy-ry-2.0)as i32;let maxy=(cy+ry+2.0)as i32;for y in miny..=maxy{for x in minx..=maxx{let dx=(x as f32+0.5-cx)/rx.max(0.001);let dy=(y as f32+0.5-cy)/ry.max(0.001);let d=dx*dx+dy*dy;if d<=1.0{if let Some(c)=p.fill{set(px,w,h,x,y,c)}}else if d<=1.0+(p.sw as f32*2.5/rx.max(ry).max(1.0)){if let Some(c)=p.stroke{set(px,w,h,x,y,c)}}}}}
fn points(v:&[u8])->Vec<(f32,f32)>{let Ok(s)=core::str::from_utf8(v)else{return Vec::new()};let b=s.as_bytes();let mut out=Vec::new();let mut i=0;let mut vals=Vec::new();while i<b.len(){while i<b.len()&&(b[i].is_ascii_whitespace()||b[i]==b','){i+=1}let st=i;while i<b.len()&&(b[i].is_ascii_digit()||matches!(b[i],b'.'|b'-'|b'+')){i+=1}if st<i{if let Some(v)=parse_float(&s[st..i]){vals.push(v)}}else{i+=1}}let mut j=0;while j+1<vals.len(){out.push((vals[j],vals[j+1]));j+=2}out}
fn polygon_fill(px:&mut[u8],w:usize,h:usize,pts:&[(f32,f32)],c:[u8;4]){if pts.len()<3{return}let mut ymin=h as i32;let mut ymax=0i32;for &(_,y)in pts{ymin=ymin.min(y as i32);ymax=ymax.max(y as i32)}for y in ymin.max(0)..=ymax.min(h as i32-1){let fy=y as f32+0.5;let mut xs=Vec::new();for i in 0..pts.len(){let(a,b)=(pts[i],pts[(i+1)%pts.len()]);if (a.1<=fy&&b.1>fy)||(b.1<=fy&&a.1>fy){xs.push(a.0+(fy-a.1)*(b.0-a.0)/(b.1-a.1));}}xs.sort_by(|a,b|a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));let mut k=0;while k+1<xs.len(){for x in xs[k]as i32..=xs[k+1]as i32{set(px,w,h,x,y,c)}k+=2}}}
fn parse_path(d:&[u8])->Vec<(f32,f32)>{let Ok(s)=core::str::from_utf8(d)else{return Vec::new()};let b=s.as_bytes();let mut i=0usize;let mut cmd=b'M';let(mut x,mut y)=(0f32,0f32);let mut out=Vec::new();while i<b.len(){while i<b.len()&&(b[i].is_ascii_whitespace()||b[i]==b','){i+=1}if i>=b.len(){break}if b[i].is_ascii_alphabetic(){cmd=b[i];i+=1;if cmd==b'Z'||cmd==b'z'{break}continue}let st=i;while i<b.len()&&(b[i].is_ascii_digit()||matches!(b[i],b'.'|b'-'|b'+')){i+=1}let Some(a)=parse_float(&s[st..i])else{i+=1;continue};while i<b.len()&&(b[i].is_ascii_whitespace()||b[i]==b','){i+=1}if matches!(cmd,b'H'|b'h'){x=if cmd==b'h'{x+a}else{a};out.push((x,y));continue}if matches!(cmd,b'V'|b'v'){y=if cmd==b'v'{y+a}else{a};out.push((x,y));continue}let st2=i;while i<b.len()&&(b[i].is_ascii_digit()||matches!(b[i],b'.'|b'-'|b'+')){i+=1}let Some(bb)=parse_float(&s[st2..i])else{break};if matches!(cmd,b'm'|b'l'){x+=a;y+=bb}else{x=a;y=bb}out.push((x,y));if cmd==b'M'{cmd=b'L'}else if cmd==b'm'{cmd=b'l'}}out}
pub fn decode_svg(data:&[u8])->Result<DecodedImage,DecodeError>{let mut root=None;let mut i=0usize;while i<data.len(){if data[i]==b'<'&&i+4<=data.len()&&data[i+1..].starts_with(b"svg"){let e=data[i..].iter().position(|&b|b==b'>').ok_or(DecodeError::Truncated)?+i;root=Some(&data[i..=e]);break}i+=1}let root=root.ok_or(DecodeError::Invalid)?;let(mut w,mut h)=(num(attr(root,b"width"),300.0),num(attr(root,b"height"),150.0));if let Some(vb)=attr(root,b"viewBox"){let ps=points(vb);if ps.len()>=2{w=ps[1].0.max(1.0);h=ps[1].1.max(1.0)}}let(w,h)=(w.clamp(1.0,1600.0)as usize,h.clamp(1.0,1200.0)as usize);if w*h>MAX_PIXELS{return Err(DecodeError::TooLarge)}let mut px=vec![0u8;w*h*4];let mut pos=0usize;while pos<data.len(){let Some(rel)=data[pos..].iter().position(|&b|b==b'<')else{break};let s=pos+rel;if s+1>=data.len(){break}let Some(er)=data[s..].iter().position(|&b|b==b'>')else{break};let e=s+er;let tag=&data[s..=e];let mut n=1usize;while n<tag.len()&&tag[n].is_ascii_whitespace(){n+=1}let ns=n;while n<tag.len()&&tag[n].is_ascii_alphabetic(){n+=1}let name=&tag[ns..n];let p=paint(tag);if name.eq_ignore_ascii_case(b"rect"){let x=num(attr(tag,b"x"),0.0)as i32;let y=num(attr(tag,b"y"),0.0)as i32;let rw=num(attr(tag,b"width"),0.0)as i32;let rh=num(attr(tag,b"height"),0.0)as i32;if let Some(c)=p.fill{fill_rect(&mut px,w,h,x,y,rw,rh,c)}if let Some(c)=p.stroke{line(&mut px,w,h,x,y,x+rw,y,c,p.sw);line(&mut px,w,h,x+rw,y,x+rw,y+rh,c,p.sw);line(&mut px,w,h,x+rw,y+rh,x,y+rh,c,p.sw);line(&mut px,w,h,x,y+rh,x,y,c,p.sw)}}else if name.eq_ignore_ascii_case(b"circle"){let cx=num(attr(tag,b"cx"),0.0);let cy=num(attr(tag,b"cy"),0.0);let r=num(attr(tag,b"r"),0.0);ellipse(&mut px,w,h,cx,cy,r,r,p)}else if name.eq_ignore_ascii_case(b"ellipse"){ellipse(&mut px,w,h,num(attr(tag,b"cx"),0.0),num(attr(tag,b"cy"),0.0),num(attr(tag,b"rx"),0.0),num(attr(tag,b"ry"),0.0),p)}else if name.eq_ignore_ascii_case(b"line"){if let Some(c)=p.stroke{line(&mut px,w,h,num(attr(tag,b"x1"),0.0)as i32,num(attr(tag,b"y1"),0.0)as i32,num(attr(tag,b"x2"),0.0)as i32,num(attr(tag,b"y2"),0.0)as i32,c,p.sw)}}else if name.eq_ignore_ascii_case(b"polyline")||name.eq_ignore_ascii_case(b"polygon"){let pts=attr(tag,b"points").map(points).unwrap_or_default();if name.eq_ignore_ascii_case(b"polygon"){if let Some(c)=p.fill{polygon_fill(&mut px,w,h,&pts,c)}}if let Some(c)=p.stroke{for k in 1..pts.len(){line(&mut px,w,h,pts[k-1].0 as i32,pts[k-1].1 as i32,pts[k].0 as i32,pts[k].1 as i32,c,p.sw)}if name.eq_ignore_ascii_case(b"polygon")&&pts.len()>2{line(&mut px,w,h,pts[pts.len()-1].0 as i32,pts[pts.len()-1].1 as i32,pts[0].0 as i32,pts[0].1 as i32,c,p.sw)}}}else if name.eq_ignore_ascii_case(b"path"){let pts=attr(tag,b"d").map(parse_path).unwrap_or_default();if let Some(c)=p.fill{if pts.len()>2{polygon_fill(&mut px,w,h,&pts,c)}}if let Some(c)=p.stroke{for k in 1..pts.len(){line(&mut px,w,h,pts[k-1].0 as i32,pts[k-1].1 as i32,pts[k].0 as i32,pts[k].1 as i32,c,p.sw)}}}pos=e+1;}Ok(DecodedImage{width:w,height:h,pixels:px,format:ImageFormat::Svg})}

#[cfg(test)]mod tests{use super::*;#[test]fn svg_rect(){let i=decode_svg(br#"<svg width='10' height='10'><rect x='1' y='1' width='8' height='8' fill='#ff0000'/></svg>"#).unwrap();assert_eq!((i.width,i.height),(10,10));assert_eq!(&i.pixels[(2*10+2)*4..(2*10+2)*4+3],&[255,0,0]);}}

// The JPEG inverse DCT must map a DC-only block of 80 to a constant value
// close to 138 (128 + DC/8). The old >>56 scaling yielded approximately 168.
#[cfg(test)] mod jpeg_idct_regression {
    #[test]
    fn dc_only_uses_one_eighth_normalization() {
        let mut coef=[0i32;64];coef[0]=80;
        let mut pixels=[0i16;64];super::idct(&coef,&mut pixels);
        assert!(pixels.iter().all(|&v|(v-138).abs()<=1));
    }
}

#[cfg(test)] mod raster_header_regression {
    use super::*;
    #[test] fn jpeg_sof_dimensions(){
        let jpeg=[0xff,0xd8,0xff,0xc0,0x00,0x0b,8,0x00,0x5a,0x00,0xa0,1,1,0x11,0,0xff,0xd9];
        assert_eq!(raster_dimensions(&jpeg),Some((160,90)));
        assert_eq!(raster_dimensions(&jpeg[..8]),None);
    }
}
