//! Lossless RGB565 assets and installed KWP1 packages. Only the active wallpaper is decoded.
use alloc::{vec::Vec,format};
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicU64,Ordering};
use sha2::{Digest,Sha256};
pub const CHOICE_COUNT:usize=4;
pub const NAMES:[&str;CHOICE_COUNT]=["ColorWave","Gull","Saturn-Hexagon","Mystic Mountain"];
pub const ADDON_BASE:usize=100;
pub const PREFS_PATH:&str="/SYSTEM/userinfo/wallpaper.cfg";
const ASSETS:[(&[u8],usize,usize);5]=[
 (include_bytes!("../assets/wallpaper_dark.kwp"),960,600),
 (include_bytes!("../assets/wallpaper_light.kwp"),960,600),
 (include_bytes!("../assets/wallpaper_gull.kwp"),960,540),
 (include_bytes!("../assets/wallpaper_saturn.kwp"),960,540),
 (include_bytes!("../assets/wallpaper_mystic.kwp"),800,450),
];
// Independent compressed setup previews: shared stream was larger for these images.
const PREVIEWS:[&[u8];5]=[
 include_bytes!("../assets/wallpaper_dark.preview.z"),
 include_bytes!("../assets/wallpaper_light.preview.z"),
 include_bytes!("../assets/wallpaper_gull.preview.z"),
 include_bytes!("../assets/wallpaper_saturn.preview.z"),
 include_bytes!("../assets/wallpaper_mystic.preview.z"),
];
struct Cache{index:usize,data:Vec<u8>,w:usize,h:usize}
static CACHE:SpinLock<Cache>=SpinLock::new(Cache{index:usize::MAX,data:Vec::new(),w:0,h:0});
static DECODE_TSC:AtomicU64=AtomicU64::new(0);
fn index(choice:usize,dark:bool)->usize{match choice{1..=3=>choice+1,_=>if dark{0}else{1}}}
pub fn preview(choice:usize,dark:bool)->Vec<u8>{crate::image_decode::inflate_zlib(PREVIEWS[index(choice,dark)],11520).unwrap_or_default()}
pub fn compressed_bytes()->usize{ASSETS.iter().map(|(bytes,_,_)|bytes.len()).sum::<usize>()+PREVIEWS.iter().map(|b|b.len()).sum::<usize>()}
pub fn cache_bytes()->usize{CACHE.lock().data.capacity()}
pub fn last_decode_tsc()->u64{DECODE_TSC.load(Ordering::Relaxed)}
fn decode_pixels(mode:u8,body:&[u8],w:usize,h:usize)->Option<Vec<u8>>{
 let size=w.checked_mul(h)?.checked_mul(2)?;if size==0||size>1920*1080*2{return None;}
 let mut raw=crate::image_decode::inflate_zlib(body,size).ok()?;if raw.len()!=size{return None;}
 match mode{0=>{},1|2=>{for y in 0..h{for x in 0..w{let p=(y*w+x)*2;let prev=if mode==1&&x>0{Some(p-2)}else if mode==2&&y>0{Some(p-w*2)}else{None};if let Some(q)=prev{let v=u16::from_le_bytes([raw[p],raw[p+1]]).wrapping_add(u16::from_le_bytes([raw[q],raw[q+1]]));raw[p..p+2].copy_from_slice(&v.to_le_bytes());}}}},_=>return None}
 Some(raw)
}
fn decode(i:usize)->Option<Vec<u8>>{let (packed,w,h)=ASSETS[i];let (&mode,body)=packed.split_first()?;decode_pixels(mode,body,w,h)}
pub fn decode_package(data:&[u8])->Option<(Vec<u8>,usize,usize)>{
 if data.len()<49||!data.starts_with(b"KWP1")||data[9..12]!=[0,0,0]{return None;}
 let w=u16::from_le_bytes([data[4],data[5]]) as usize;let h=u16::from_le_bytes([data[6],data[7]]) as usize;
 if w==0||w>1920||h==0||h>1080{return None;}
 let len=u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;if len!=w*h*2{return None;}
 let raw=decode_pixels(data[8],&data[48..],w,h)?;if Sha256::digest(&raw).as_slice()!=&data[16..48]{return None;}Some((raw,w,h))
}
pub fn activate_addon(id:usize)->Result<(),&'static str>{
 if id>999999{return Err("Invalid wallpaper ID");}let path=format!("/USER/WALLPAPERS/pctr_{}.kwp",id);
 let m=crate::storage::file_meta(&path).map_err(|_|"Wallpaper not installed")?;if m.len==0||m.len as usize>5*1024*1024{return Err("Invalid KWP size");}
 let mut data=Vec::new();data.try_reserve_exact(m.len as usize).map_err(|_|"Wallpaper RAM limit")?;data.resize(m.len as usize,0);
 if crate::storage::read_file(&path,&mut data).ok()!=Some(data.len()){return Err("KWP read failed");}
 let (raw,w,h)=decode_package(&data).ok_or("KWP validation failed")?;
 *CACHE.lock()=Cache{index:ADDON_BASE+id,data:raw,w,h};crate::console::WALLPAPER_CHOICE.store(ADDON_BASE+id,Ordering::SeqCst);Ok(())
}
pub fn save_choice()->Result<(),crate::storage::FsError>{
 let _=crate::storage::mkdir("/SYSTEM");let _=crate::storage::mkdir("/SYSTEM/userinfo");let choice=crate::console::WALLPAPER_CHOICE.load(Ordering::Relaxed);
 let value=if choice>=ADDON_BASE{format!("addon:{}",choice-ADDON_BASE)}else{format!("{}",choice.min(CHOICE_COUNT-1))};crate::storage::write_file(PREFS_PATH,value.as_bytes())
}
pub fn load_choice(){let mut b=[0u8;32];let mut choice=3;if let Ok(n)=crate::storage::read_file(PREFS_PATH,&mut b){if let Ok(s)=core::str::from_utf8(&b[..n]){if let Some(id)=s.strip_prefix("addon:").and_then(|v|v.parse::<usize>().ok()){if activate_addon(id).is_ok(){return;}}else if let Ok(v)=s.parse::<usize>(){if v<CHOICE_COUNT{choice=v;}}}}crate::console::WALLPAPER_CHOICE.store(choice,Ordering::Relaxed);}
pub fn with_pixels<R>(choice:usize,dark:bool,f:impl FnOnce(&[u8],usize,usize)->R)->R{
 let mut cache=CACHE.lock();if choice>=ADDON_BASE&&cache.index==choice{return f(&cache.data,cache.w,cache.h);}
 let i=index(if choice>=ADDON_BASE{3}else{choice},dark);
 if cache.index!=i{cache.data=Vec::new();let begin=unsafe{core::arch::x86_64::_rdtsc()};cache.data=decode(i).unwrap_or_default();cache.index=i;cache.w=ASSETS[i].1;cache.h=ASSETS[i].2;DECODE_TSC.store(unsafe{core::arch::x86_64::_rdtsc()}.saturating_sub(begin),Ordering::Relaxed);}
 f(&cache.data,cache.w,cache.h)
}
#[cfg(test)]mod tests{use super::*;#[test]fn all_assets_decode(){for i in 0..ASSETS.len(){assert_eq!(decode(i).unwrap().len(),ASSETS[i].1*ASSETS[i].2*2);assert_eq!(crate::image_decode::inflate_zlib(PREVIEWS[i],11520).unwrap().len(),11520);}}}
