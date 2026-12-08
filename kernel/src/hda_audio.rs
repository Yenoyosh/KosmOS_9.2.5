//! Minimal polled Intel/AMD HD-Audio PCM output for KosmOS media playback.
//! Uses one cyclic output stream (48 kHz, 16-bit stereo) and falls back to the
//! existing PC-speaker sound engine when no HDA controller can be initialized.
#![allow(dead_code,unsafe_op_in_unsafe_fn)]
use alloc::vec::Vec;
use core::ptr::{read_volatile,write_volatile,addr_of_mut};
use crate::spinlock::SpinLock;

#[repr(C,align(128))]struct Dma([u8;65536]);
#[repr(C,align(128))]struct BdlEntry{addr:u64,len:u32,flags:u32}
#[repr(C,align(128))]struct Bdl([BdlEntry;2]);
static mut DMA:Dma=Dma([0;65536]);
static mut BDL:Bdl=Bdl([BdlEntry{addr:0,len:32768,flags:1},BdlEntry{addr:0,len:32768,flags:1}]);
const STREAM_RING_BYTES:usize=128*1024;
struct Driver{tried:bool,ready:bool,base:usize,stream:usize,codec:u8,pcm:Vec<u8>,pos:usize,last_half:u8,playing:bool,volume:u8,streaming:bool,ring:[u8;STREAM_RING_BYTES],ring_read:usize,ring_write:usize,ring_used:usize}
static D:SpinLock<Driver>=SpinLock::new(Driver{tried:false,ready:false,base:0,stream:0,codec:0,pcm:Vec::new(),pos:0,last_half:2,playing:false,volume:80,streaming:false,ring:[0;STREAM_RING_BYTES],ring_read:0,ring_write:0,ring_used:0});

unsafe fn r8(b:usize,o:usize)->u8{read_volatile((b+o)as *const u8)} unsafe fn r16(b:usize,o:usize)->u16{read_volatile((b+o)as *const u16)} unsafe fn r32(b:usize,o:usize)->u32{read_volatile((b+o)as *const u32)}
unsafe fn w8(b:usize,o:usize,v:u8){write_volatile((b+o)as *mut u8,v)} unsafe fn w16(b:usize,o:usize,v:u16){write_volatile((b+o)as *mut u16,v)} unsafe fn w32(b:usize,o:usize,v:u32){write_volatile((b+o)as *mut u32,v)}
fn pause(){unsafe{core::arch::asm!("pause",options(nomem,nostack,preserves_flags));}}
fn wait(mut f:impl FnMut()->bool)->bool{for _ in 0..2_000_000{if f(){return true}pause();}false}
fn find()->Option<(u8,u8,u8,u64)>{for bus in 0u16..256{for slot in 0u8..32{for func in 0u8..8{let id=crate::pci::read_u32(bus as u8,slot,func,0);if id==0xffff_ffff{if func==0{break}else{continue}}let c=crate::pci::read_u32(bus as u8,slot,func,8);if ((c>>24)&255)==4&&((c>>16)&255)==3{let lo=crate::pci::read_u32(bus as u8,slot,func,0x10);if lo&1==0{let typ=(lo>>1)&3;let mut bar=(lo&0xffff_fff0)as u64;if typ==2{bar|=(crate::pci::read_u32(bus as u8,slot,func,0x14)as u64)<<32;}if bar!=0{return Some((bus as u8,slot,func,bar));}}}if func==0{let h=((crate::pci::read_u32(bus as u8,slot,func,0x0c)>>16)&255)as u8;if h&0x80==0{break}}}}}None}
unsafe fn imm(base:usize,cmd:u32)->Option<u32>{if !wait(||r16(base,0x68)&1==0){return None;}w16(base,0x68,2);w32(base,0x60,cmd);w16(base,0x68,1);if !wait(||r16(base,0x68)&1==0){return None;}if r16(base,0x68)&2==0{return None;}let v=r32(base,0x64);w16(base,0x68,2);Some(v)}
fn verb12(base:usize,c:u8,n:u8,v:u16,p:u8)->Option<u32>{unsafe{imm(base,((c as u32)<<28)|((n as u32)<<20)|((v as u32)<<8)|p as u32)}}
fn verb4(base:usize,c:u8,n:u8,v:u8,p:u16)->Option<u32>{unsafe{imm(base,((c as u32)<<28)|((n as u32)<<20)|((v as u32)<<16)|p as u32)}}
fn param(base:usize,c:u8,n:u8,p:u8)->Option<u32>{verb12(base,c,n,0xF00,p)}
fn nodes(v:u32)->(u8,u8){(((v>>16)&255)as u8,(v&255)as u8)}
fn init_locked(d:&mut Driver)->bool{
 if d.ready{return true}if d.tried{return false}d.tried=true;let Some((bus,slot,func,bar))=find()else{return false;};if !crate::paging::mark_mmio_uncached(bar,0x4000){return false}let Some(base)=crate::paging::phys_to_virt(bar)else{return false;};crate::pci::update_u16(bus,slot,func,0x04,0x0006,0);
 unsafe{let g=r32(base,8);w32(base,8,g&!1);}if !wait(||unsafe{r32(base,8)&1==0}){return false}unsafe{let g=r32(base,8);w32(base,8,g|1);}if !wait(||unsafe{r32(base,8)&1!=0}){return false}
 let stat=unsafe{r16(base,0x0e)};let Some(codec)=(0u8..15).find(|c|stat&(1u16<<*c)!=0)else{return false;};let root=param(base,codec,0,4).unwrap_or(0);let(rs,rc)=nodes(root);let mut afg=0u8;for n in rs..rs.saturating_add(rc){if param(base,codec,n,5).unwrap_or(0)&0xff==1{afg=n;break}}if afg==0{return false;}
 let _=verb12(base,codec,afg,0x705,0); // audio function group -> D0
 let w=param(base,codec,afg,4).unwrap_or(0);let(ws,wc)=nodes(w);let mut outputs=0usize;
 for n in ws..ws.saturating_add(wc){
  let caps=param(base,codec,n,9).unwrap_or(0);let ty=((caps>>20)&0xf)as u8;
  let _=verb12(base,codec,n,0x705,0); // power every relevant widget
  // Select connection zero where a selector/mixer/pin exposes a connection list.
  // This is the common analog route on PC HDA codecs and avoids leaving a pin
  // disconnected after firmware hands the codec to the OS.
  if matches!(ty,2|3|4){let conn=param(base,codec,n,0x0e).unwrap_or(0)&0x7f;if conn>0{let _=verb12(base,codec,n,0x701,0);}}
  if ty==0{let _=verb4(base,codec,n,2,0x0011);let _=verb12(base,codec,n,0x706,0x10);let _=verb4(base,codec,n,3,0xb040);outputs+=1;}
  else if ty==3{let _=verb4(base,codec,n,3,0xb040);}
  else if ty==4{let _=verb12(base,codec,n,0x707,0x40);let _=verb12(base,codec,n,0x70c,0x02);let _=verb4(base,codec,n,3,0xb040);}
 }
 if outputs==0{return false;}let gcap=unsafe{r16(base,0)};let iss=((gcap>>8)&0xf)as usize;let oss=((gcap>>12)&0xf)as usize;if oss==0{return false;}let stream=0x80+iss*0x20;
 let dma_ptr=unsafe{addr_of_mut!(DMA.0)as *mut u8 as u64};let bdl_ptr=unsafe{addr_of_mut!(BDL.0)as *mut BdlEntry as u64};let Some(dp)=crate::paging::virt_to_phys(dma_ptr)else{return false};let Some(bp)=crate::paging::virt_to_phys(bdl_ptr)else{return false};if (dp>u32::MAX as u64||bp>u32::MAX as u64)&&(gcap&1)==0{return false;}unsafe{let e=addr_of_mut!(BDL.0)as *mut BdlEntry;(*e.add(0)).addr=dp;(*e.add(0)).len=32768;(*e.add(0)).flags=1;(*e.add(1)).addr=dp+32768;(*e.add(1)).len=32768;(*e.add(1)).flags=1;}
 unsafe{let c=r8(base,stream);w8(base,stream,c&!2);w8(base,stream,(c&!2)|1);}if !wait(||unsafe{r8(base,stream)&1!=0}){return false}unsafe{let c=r8(base,stream);w8(base,stream,c&!1);}if !wait(||unsafe{r8(base,stream)&1==0}){return false}
 unsafe{w32(base,stream+8,65536);w16(base,stream+0x0c,1);w16(base,stream+0x12,0x0011);w32(base,stream+0x18,bp as u32);w32(base,stream+0x1c,(bp>>32)as u32);w8(base,stream+2,0x10);}
 d.base=base;d.stream=stream;d.codec=codec;d.ready=true;true
}
fn apply_volume(dst:&mut[u8],n:usize,volume:u8){if volume>=100{return;}let gain=volume as i32;let mut i=0usize;while i+1<n{let s=i16::from_le_bytes([dst[i],dst[i+1]])as i32;let q=(s*gain/100).clamp(i16::MIN as i32,i16::MAX as i32)as i16;let b=q.to_le_bytes();dst[i]=b[0];dst[i+1]=b[1];i+=2;}}
fn ring_take(d:&mut Driver,dst:&mut[u8])->usize{let n=d.ring_used.min(dst.len());for out in &mut dst[..n]{*out=d.ring[d.ring_read];d.ring_read=(d.ring_read+1)%STREAM_RING_BYTES;}d.ring_used-=n;n}
fn fill_half(d:&mut Driver,half:usize){let start=half*32768;unsafe{let base=addr_of_mut!(DMA.0)as *mut u8;let dst=core::slice::from_raw_parts_mut(base.add(start),32768);for x in dst.iter_mut(){*x=0;}let n=if d.streaming{ring_take(d,dst)}else{let n=(d.pcm.len().saturating_sub(d.pos)).min(dst.len());if n>0{dst[..n].copy_from_slice(&d.pcm[d.pos..d.pos+n]);d.pos+=n;}n};if n>0{apply_volume(dst,n,d.volume);}}}
pub fn play_pcm_48k_stereo(pcm:Vec<u8>)->bool{let mut d=D.lock();if !init_locked(&mut d){return false;}d.streaming=false;d.ring_read=0;d.ring_write=0;d.ring_used=0;d.pcm=pcm;d.pos=0;d.last_half=2;fill_half(&mut d,0);fill_half(&mut d,1);unsafe{let c=r8(d.base,d.stream);w8(d.base,d.stream,c|2);}d.playing=true;true}
/// Start bounded 48-kHz/16-bit/stereo streaming. Compressed codecs still need a
/// real decoder before YouTube audio can feed this interface.
pub fn stream_begin_48k_stereo()->bool{let mut d=D.lock();if !init_locked(&mut d){return false;}d.pcm.clear();d.pos=0;d.streaming=true;d.ring_read=0;d.ring_write=0;d.ring_used=0;d.last_half=2;fill_half(&mut d,0);fill_half(&mut d,1);unsafe{let c=r8(d.base,d.stream);w8(d.base,d.stream,c|2);}d.playing=true;true}
/// Queue decoded PCM without allocating. Returns the number of bytes accepted.
pub fn stream_push_48k_stereo(bytes:&[u8])->usize{let mut d=D.lock();if !d.streaming||!d.ready{return 0;}let n=bytes.len().min(STREAM_RING_BYTES.saturating_sub(d.ring_used));for &b in &bytes[..n]{let w=d.ring_write;d.ring[w]=b;d.ring_write=(w+1)%STREAM_RING_BYTES;}d.ring_used+=n;n}
pub fn stream_buffered_bytes()->usize{let d=D.lock();if d.streaming{d.ring_used}else{d.pcm.len().saturating_sub(d.pos)}}
pub fn stop(){let mut d=D.lock();if d.ready{unsafe{let c=r8(d.base,d.stream);w8(d.base,d.stream,c&!2);}}d.playing=false;d.streaming=false;d.pcm.clear();d.pos=0;d.ring_read=0;d.ring_write=0;d.ring_used=0;}
pub fn set_volume(v:u8){D.lock().volume=v.min(100)}pub fn ready()->bool{D.lock().ready}pub fn playing()->bool{D.lock().playing}
pub fn poll(){let mut d=D.lock();if !d.playing||!d.ready{return;}let pos=unsafe{r32(d.base,d.stream+4)}as usize%65536;let half=if pos<32768{0}else{1};if d.last_half==2{d.last_half=half as u8;return;}if half as u8!=d.last_half{let refill=if half==0{1}else{0};fill_half(&mut d,refill);d.last_half=half as u8;}if !d.streaming&&d.pos>=d.pcm.len()&&pos<4096&&d.last_half==0{unsafe{let c=r8(d.base,d.stream);w8(d.base,d.stream,c&!2);}d.playing=false;}}
