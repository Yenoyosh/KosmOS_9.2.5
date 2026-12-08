//! Image presentation dispatch. Prefer an accelerated GPU blit when a backend
//! reports it is ready; otherwise use the composited CPU framebuffer scaler.
#![allow(dead_code)]
use core::sync::atomic::{AtomicU8,Ordering};
static LAST:AtomicU8=AtomicU8::new(0); // 1 GPU, 2 CPU
pub fn draw_rgba(x:usize,y:usize,w:usize,h:usize,sw:usize,sh:usize,data:&[u8]){
    if crate::futro_gpu::blit_rgba_scaled(x,y,w,h,sw,sh,data){LAST.store(1,Ordering::Release);return;}
    crate::console::gfx_rgba_scaled(x,y,w,h,sw,sh,data);LAST.store(2,Ordering::Release);
}
pub fn draw_rgba_smooth(x:usize,y:usize,w:usize,h:usize,sw:usize,sh:usize,data:&[u8]){
    // GPU backend currently has no quality-select flag; use the deterministic
    // CPU bilinear path so tiny YouTube storyboard tiles are not block-scaled.
    crate::console::gfx_rgba_scaled_smooth(x,y,w,h,sw,sh,data);LAST.store(2,Ordering::Release);
}
pub fn last_backend()->&'static str{match LAST.load(Ordering::Acquire){1=>"GPU",2=>"CPU framebuffer fallback",_=>"not used"}}
