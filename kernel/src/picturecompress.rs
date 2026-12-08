//! PictureCompress: shared planar DEFLATE, with independent fallback if smaller.
use alloc::vec::Vec;
use crate::spinlock::SpinLock;
static SMALL:SpinLock<Option<Vec<u8>>>=SpinLock::new(None);
static INTRO:SpinLock<Option<Vec<u8>>>=SpinLock::new(None);
fn decode(data:&[u8],size:usize)->Option<Vec<u8>>{
    if data.len()<10||!data.starts_with(b"PCP1")||u32::from_le_bytes(data[4..8].try_into().ok()?)as usize!=size||size%4!=0{return None;}
    let n=size/4;let mut out=Vec::new();out.try_reserve_exact(size*2).ok()?;out.resize(size*2,0);
    match data[8]{
        2=>{let raw=crate::image_decode::inflate_zlib(&data[9..],size*2).ok()?;if raw.len()!=size*2{return None;}for i in 0..n{for c in 0..4{let dc=if c==3{6}else{c};let lc=if c==3{7}else{c+3};out[i*4+c]=raw[dc*n+i];out[size+i*4+c]=raw[lc*n+i];}}},
        3=>{let len=u32::from_le_bytes(data.get(9..13)?.try_into().ok()?)as usize;let end=13usize.checked_add(len)?;for (j,s) in [data.get(13..end)?,data.get(end..)?].iter().enumerate(){let raw=crate::image_decode::inflate_zlib(s,size).ok()?;if raw.len()!=size{return None;}for i in 0..n{for c in 0..4{out[j*size+i*4+c]=raw[c*n+i];}}}},
        _=>return None,
    }Some(out)
}
pub fn small<R>(dark:bool,f:impl FnOnce(&[u8])->R)->R{let mut c=SMALL.lock();if c.is_none(){*c=decode(include_bytes!("../assets/logo32.pcp"),32*32*4);}if let Some(v)=c.as_ref(){let n=32*32*4;let i=if dark{0}else{n};f(&v[i..i+n])}else{f(&[])}}
pub fn intro<R>(dark:bool,f:impl FnOnce(&[u8])->R)->R{let mut c=INTRO.lock();if c.is_none(){*c=decode(include_bytes!("../assets/intro192.pcp"),192*192*4);}if let Some(v)=c.as_ref(){let n=192*192*4;let i=if dark{0}else{n};f(&v[i..i+n])}else{f(&[])}}
pub fn clear_intro(){let mut c=INTRO.lock();if c.is_some(){*c=None;}}
#[cfg(test)]mod tests{use super::*;#[test]fn logos(){assert_eq!(decode(include_bytes!("../assets/logo32.pcp"),4096).unwrap().len(),8192);}}
