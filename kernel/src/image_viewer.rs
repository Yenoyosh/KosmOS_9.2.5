//! Simple KosmOS image viewer used by Explorer for PNG files.
#![allow(dead_code)]
use alloc::{vec::Vec,string::String};
use crate::spinlock::SpinLock;
struct Viewer{active:bool,w:usize,h:usize,pixels:Vec<u8>,path:String}
static V:SpinLock<Viewer>=SpinLock::new(Viewer{active:false,w:0,h:0,pixels:Vec::new(),path:String::new()});
pub fn open(path:&str)->Result<(),&'static str>{
 let m=crate::storage::file_meta(path).map_err(|_|"PNG not found")?;if m.len as usize>12*1024*1024{return Err("PNG exceeds 12 MiB viewer limit");}
 let mut b=Vec::new();b.resize(m.len as usize,0);let n=crate::storage::read_file(path,&mut b).map_err(|_|"PNG read failed")?;b.truncate(n);
 let img=crate::image_decode::decode_png(&b).map_err(|_|"PNG decode failed/unsupported PNG variant")?;
 *V.lock()=Viewer{active:true,w:img.width,h:img.height,pixels:img.pixels,path:String::from(path)};Ok(())
}
pub fn close(){let mut v=V.lock();v.active=false;v.pixels.clear();v.path.clear();v.w=0;v.h=0;}
pub fn draw(x:usize,y:usize,w:usize,h:usize){let v=V.lock();if !v.active||v.w==0||v.h==0||v.pixels.is_empty(){return;}crate::console::gfx_fill_rect_rgb(x,y,w,h,24,24,28);let mut dw=w.saturating_sub(16).max(1);let mut dh=v.h.saturating_mul(dw)/v.w.max(1);if dh>h.saturating_sub(16){dh=h.saturating_sub(16).max(1);dw=v.w.saturating_mul(dh)/v.h.max(1);}let dx=x+(w-dw)/2;let dy=y+(h-dh)/2;crate::image_present::draw_rgba(dx,dy,dw,dh,v.w,v.h,&v.pixels);}
