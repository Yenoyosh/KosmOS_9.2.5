//! F2 screenshot support. Captures the visible framebuffer and stores a valid
//! RGB PNG under /USER/SHOTS without requiring zlib/PNG crates.
#![allow(dead_code)]
use alloc::{format, string::String, vec::Vec};

fn crc32(data:&[u8])->u32{let mut c=0xffff_ffffu32;for &b in data{c^=b as u32;for _ in 0..8{let m=0u32.wrapping_sub(c&1);c=(c>>1)^(0xedb8_8320&m);}}!c}
fn adler32(data:&[u8])->u32{let mut a=1u32;let mut b=0u32;for &x in data{a=(a+x as u32)%65521;b=(b+a)%65521;}(b<<16)|a}
fn be32(out:&mut Vec<u8>,v:u32){out.extend_from_slice(&v.to_be_bytes());}
fn chunk(out:&mut Vec<u8>,kind:&[u8;4],data:&[u8]){be32(out,data.len()as u32);let start=out.len();out.extend_from_slice(kind);out.extend_from_slice(data);be32(out,crc32(&out[start..]));}
fn png_rgb(w:usize,h:usize,rgb:&[u8])->Option<Vec<u8>>{
    if w==0||h==0||rgb.len()!=w.checked_mul(h)?.checked_mul(3)?||w>u32::MAX as usize||h>u32::MAX as usize{return None;}
    let row=w.checked_mul(3)?.checked_add(1)?;let raw_len=row.checked_mul(h)?;let mut raw=Vec::with_capacity(raw_len);
    for y in 0..h{raw.push(0);let o=y*w*3;raw.extend_from_slice(&rgb[o..o+w*3]);}
    // zlib stream using legal uncompressed DEFLATE blocks. Screenshot PNGs are
    // larger than compressed PNGs but deterministic and very cheap to encode.
    let blocks=(raw.len()+65534)/65535;let mut z=Vec::with_capacity(raw.len()+2+blocks*5+4);z.extend_from_slice(&[0x78,0x01]);let mut p=0usize;
    while p<raw.len(){let n=(raw.len()-p).min(65535);let final_block=p+n==raw.len();z.push(if final_block{1}else{0});let n16=n as u16;z.extend_from_slice(&n16.to_le_bytes());z.extend_from_slice(&(!n16).to_le_bytes());z.extend_from_slice(&raw[p..p+n]);p+=n;}
    z.extend_from_slice(&adler32(&raw).to_be_bytes());drop(raw);
    let mut out=Vec::with_capacity(z.len()+64);out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr=[0u8;13];ihdr[..4].copy_from_slice(&(w as u32).to_be_bytes());ihdr[4..8].copy_from_slice(&(h as u32).to_be_bytes());ihdr[8]=8;ihdr[9]=2;chunk(&mut out,b"IHDR",&ihdr);chunk(&mut out,b"IDAT",&z);chunk(&mut out,b"IEND",b"");Some(out)
}
fn ensure_dir(path:&str)->bool{match crate::storage::mkdir(path){Ok(())|Err(crate::storage::FsError::AlreadyExists)=>true,_=>false}}
fn next_path()->Option<String>{for i in 1..=9999u16{let p=format!("/USER/SHOTS/SHOT{:04}.png",i);if crate::storage::file_meta(&p).is_err(){return Some(p);}}None}
pub fn capture()->Result<String,&'static str>{
    if !ensure_dir("/USER")||!ensure_dir("/USER/SHOTS"){return Err("Screenshot folder could not be created");}
    let mut rgb=Vec::new();let Some((w,h))=crate::console::screenshot_rgb(&mut rgb)else{return Err("Framebuffer format cannot be captured");};
    let png=png_rgb(w,h,&rgb).ok_or("PNG encoding failed")?;drop(rgb);let path=next_path().ok_or("Screenshot name limit reached")?;
    crate::storage::write_file(&path,&png).map_err(|_|"Screenshot write failed")?;Ok(path)
}
