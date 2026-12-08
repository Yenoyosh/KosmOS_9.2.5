//! Shared native framebuffer setup surface; no shell lock or disk I/O here.
use crate::console;
use core::sync::atomic::{AtomicBool,AtomicU64,AtomicUsize,Ordering};
pub const TEXT:[u8;3]=[28,43,66];
pub const MUTED:[u8;3]=[99,115,138];
pub const BLUE:[u8;3]=[29,110,231];
pub const CARD:[u8;3]=[250,252,255];
static DARK:AtomicBool=AtomicBool::new(false);
pub fn set_dark(dark:bool){DARK.store(dark,Ordering::Relaxed);}
pub fn text_color()->[u8;3]{if DARK.load(Ordering::Relaxed){[237,242,251]}else{TEXT}}
pub fn muted()->[u8;3]{if DARK.load(Ordering::Relaxed){[170,185,207]}else{MUTED}}
pub fn card()->[u8;3]{if DARK.load(Ordering::Relaxed){[28,36,50]}else{CARD}}
pub fn input_color()->[u8;3]{if DARK.load(Ordering::Relaxed){[37,48,65]}else{[255;3]}}
static ACTIVE:AtomicBool=AtomicBool::new(false);
static NEXT:AtomicU64=AtomicU64::new(0);
static INTERVAL:AtomicU64=AtomicU64::new(40_000_000);
static CALIBRATED:AtomicBool=AtomicBool::new(false);
static LAST_LABEL:AtomicU64=AtomicU64::new(0);
static SHOWN:AtomicUsize=AtomicUsize::new(usize::MAX);
static FRACTION:AtomicUsize=AtomicUsize::new(0);
static STAGE:AtomicUsize=AtomicUsize::new(0);
pub fn text(x:usize,y:usize,s:&str,c:[u8;3]) {console::gfx_draw_proportional_text_rgb(x,y,s,c[0],c[1],c[2]);}
pub fn geometry()->(usize,usize,usize,usize){let(sw,sh)=console::pixel_dimensions().unwrap_or((800,600));let w=sw.saturating_sub(48).min(900);let h=sh.saturating_sub(40).min(540);((sw-w)/2,(sh-h)/2,w,h)}
pub fn begin()->bool {
 let(sw,sh)=console::pixel_dimensions().unwrap_or((800,600));let(x,y,w,h)=geometry();
 let b=console::desktop_backbuffer_begin_full();console::begin_bulk_draw();
 console::clear_text_layer();
 for yy in 0..sh {let t=(yy*18/sh.max(1))as u8;console::gfx_fill_rect_rgb(0,yy,sw,1,if DARK.load(Ordering::Relaxed){15+t/2}else{220+t/2},if DARK.load(Ordering::Relaxed){24+t/2}else{233+t/2},if DARK.load(Ordering::Relaxed){40}else{249});}
 console::gfx_soft_shadow(x,y,w,h,18);
 console::gfx_round_rect_rgb(x,y,w,h,18,card(),Some([228,235,245]));
 text(x+28,y+24,"KosmOS",text_color());text(x+w.saturating_sub(28+console::gfx_proportional_text_width("FluentWave Setup")),y+24,"FluentWave Setup",muted());
 b
}
pub fn end(b:bool){console::end_bulk_draw();if b{console::desktop_backbuffer_present();}}
pub fn button(x:usize,y:usize,w:usize,s:&str,primary:bool,focused:bool){
 console::gfx_round_rect_rgb(x,y,w,40,9,if primary{BLUE}else{input_color()},Some(if focused{BLUE}else{[220,230,243]}));
 let tw=console::gfx_proportional_text_width(s);text(x+w.saturating_sub(tw)/2,y+12,s,if primary{[255;3]}else{text_color()});
}
// One bounded calibration before copying; no IRQ, AP or scheduler dependency.
fn ticks()->u64 {unsafe{core::arch::x86_64::_rdtsc()}}
fn calibrate(){
 if CALIBRATED.swap(true,Ordering::Relaxed){return;}
 #[cfg(not(test))] {
  let t=ticks();
  if crate::interrupts::pci_probe_wait_ms(20){
   let elapsed=ticks().saturating_sub(t);
   if elapsed>100_000 {INTERVAL.store(elapsed.saturating_mul(5)/3,Ordering::Relaxed);}
  }
 }
}
pub fn start(stage:usize){if stage==1{ACTIVE.store(false,Ordering::Relaxed);return;}set_dark(false);calibrate();STAGE.store(stage,Ordering::Relaxed);FRACTION.store(0,Ordering::Relaxed);ACTIVE.store(true,Ordering::Relaxed);NEXT.store(0,Ordering::Relaxed);SHOWN.store(usize::MAX,Ordering::Relaxed);draw(true);}
pub fn progress(done:u64,total:u64){if !ACTIVE.load(Ordering::Relaxed){start(0);}let p=if total==0{0}else{(done.saturating_mul(1000)/total).min(999)as usize};FRACTION.store(p,Ordering::Relaxed);pulse();}
pub fn stage(stage:usize){STAGE.store(stage,Ordering::Relaxed);draw(true);}
pub fn is_active()->bool{ACTIVE.load(Ordering::Relaxed)}
pub fn stop(){ACTIVE.store(false,Ordering::Relaxed);}
pub fn pulse(){if ACTIVE.load(Ordering::Relaxed){draw(false);}}
// Called only between completed copy chunks, never from low-level I/O waits.
// Skip missed frames rather than delaying I/O or trying to catch up.
fn draw(force:bool){
 let started=ticks();if !force&&started<NEXT.load(Ordering::Relaxed){return;}
 let interval=INTERVAL.load(Ordering::Relaxed).max(1);let f=started/interval;
 let(x,y,w,h)=geometry();let(cx,cy)=(x+w/2,y+h/2-24);
 let b=if force{begin()}else{let b=console::desktop_backbuffer_begin_region_pixels(cx-36,cy-36,72,72);console::begin_bulk_draw();console::gfx_fill_rect_rgb(cx-36,cy-36,72,72,CARD[0],CARD[1],CARD[2]);b};
 const R:[(isize,isize);32]=[(0,-32),(6,-31),(12,-30),(18,-27),(23,-23),(27,-18),(30,-12),(31,-6),(32,0),(31,6),(30,12),(27,18),(23,23),(18,27),(12,30),(6,31),(0,32),(-6,31),(-12,30),(-18,27),(-23,23),(-27,18),(-30,12),(-31,6),(-32,0),(-31,-6),(-30,-12),(-27,-18),(-23,-23),(-18,-27),(-12,-30),(-6,-31)];
 for i in 0..32 {let age=(i+32-(f as usize%32))%32;let a=if age<23{24}else{50+(age-23)*25};let c=[(235*(255-a)/255+29*a/255)as u8,(241*(255-a)/255+110*a/255)as u8,(250*(255-a)/255+231*a/255)as u8];let(dx,dy)=R[i];console::gfx_round_rect_rgb((cx as isize+dx-3)as usize,(cy as isize+dy-3)as usize,6,6,3,c,None);}
 end(b);
 let p=FRACTION.load(Ordering::Relaxed);
 let label_due=force||(p!=SHOWN.load(Ordering::Relaxed)&&started.saturating_sub(LAST_LABEL.load(Ordering::Relaxed))>=interval.saturating_mul(3));
 if label_due {
 let width=520.min(w.saturating_sub(24));let lx=x+(w-width)/2;
 let b=console::desktop_backbuffer_begin_region_pixels(lx,cy+60,width,24);console::begin_bulk_draw();
 console::gfx_fill_rect_rgb(lx,cy+60,width,24,CARD[0],CARD[1],CARD[2]);
 let mut buf=Label{bytes:[0;96],len:0};use core::fmt::Write;
 let _=match STAGE.load(Ordering::Relaxed){0=>write!(buf,"Kopiere Preloader/Bootdaten ({},{} %)",p/10,p%10),1=>write!(buf,""),2=>write!(buf,"Kopiere SYSTEM/64 ({},{} %)",p/10,p%10),_=>write!(buf,"Installation wird abgeschlossen …")};
 let label=core::str::from_utf8(&buf.bytes[..buf.len]).unwrap_or("");let tw=console::gfx_proportional_text_width(label);text(x+w.saturating_sub(tw)/2,cy+65,label,TEXT);end(b);
 SHOWN.store(p,Ordering::Relaxed);LAST_LABEL.store(started,Ordering::Relaxed);
 }
 if force{let b=console::desktop_backbuffer_begin_region_pixels(x+12,cy+94,w.saturating_sub(24),24);console::begin_bulk_draw();
 let note="Bitte lass den USB-Stick eingesteckt.";let nw=console::gfx_proportional_text_width(note);text(x+w.saturating_sub(nw)/2,cy+99,note,MUTED);end(b);}
 // Rendering gets at most roughly 1% of elapsed cycles during sustained copying.
 // This is a skipped-frame budget, never a sleep in the storage path.
 let cost=ticks().saturating_sub(started);
 NEXT.store(started.saturating_add(if force{interval}else{interval.max(cost.saturating_mul(100))}),Ordering::Relaxed);
}
struct Label{bytes:[u8;96],len:usize}
impl core::fmt::Write for Label{fn write_str(&mut self,s:&str)->core::fmt::Result{if self.len+s.len()>96{return Err(core::fmt::Error);}self.bytes[self.len..self.len+s.len()].copy_from_slice(s.as_bytes());self.len+=s.len();Ok(())}}

#[cfg(test)] mod animation_tests {
 use super::*;
 #[test] fn skipped_updates_do_not_paint_and_animation_preserves_surroundings(){
  use bootloader_api::info::{FrameBuffer,FrameBufferInfo,PixelFormat};
  let(sw,sh)=(800usize,600usize);
  let pixels=std::boxed::Box::leak(std::vec![0u8;sw*sh*4].into_boxed_slice());let ptr=pixels.as_mut_ptr();
  unsafe{console::init(FrameBuffer::new(ptr as u64,FrameBufferInfo{byte_len:sw*sh*4,width:sw,height:sh,pixel_format:PixelFormat::Rgb,bytes_per_pixel:4,stride:sw}));}
  start(0);FRACTION.store(374,Ordering::Relaxed);draw(true);
  let before=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)}.to_vec();
  NEXT.store(u64::MAX,Ordering::Relaxed);
  for _ in 0..10_000{pulse();}
  assert_eq!(&before[..],unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)});
  assert_eq!(NEXT.load(Ordering::Relaxed),u64::MAX);
  NEXT.store(0,Ordering::Relaxed);draw(false);
  let after=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)};
  let(x,y,w,h)=geometry();let(cx,cy)=(x+w/2,y+h/2-24);
  for yy in 0..sh{for xx in 0..sw{if xx<cx-36||xx>=cx+36||yy<cy-36||yy>=cy+36{let i=(yy*sw+xx)*4;assert_eq!(&before[i..i+4],&after[i..i+4],"unexpected redraw at {xx},{yy}");}}}
  stop();
 }
}
