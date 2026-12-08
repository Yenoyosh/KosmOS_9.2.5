//! FluentWave 5.0 design tokens, interaction state, and shared pixel controls.
//! Compact proportional typography and a Breeze-inspired control language.
#![allow(dead_code)]
use core::sync::atomic::{AtomicBool,Ordering};
use crate::{console,sync::Locked};
pub use crate::fluent_layout::{Rect,Damage,Preferences,TaskbarLayout,taskbar_layout,settings_layout};
pub use crate::fluent_cursor::CursorKind;
pub const WINDOW_RADIUS: usize=4;
pub const CONTROL_RADIUS: usize=3;
pub const PADDING: usize=12;
pub static ORIGINAL: AtomicBool=AtomicBool::new(false);
pub static ACCENT: AtomicBool=AtomicBool::new(true);
pub static DARK: AtomicBool=AtomicBool::new(false);
pub static MOTION: AtomicBool=AtomicBool::new(true);
pub static DATE: AtomicBool=AtomicBool::new(true);
// Desktop files and the recycle bin are visible by default.  The setup
// wizard can run before the preference record has been loaded; starting from
// `false` in that window caused setup to persist a hidden-desktop setting.
pub static DESKTOP_ICONS: AtomicBool=AtomicBool::new(true);
pub static COMPACT_BAR: AtomicBool=AtomicBool::new(true);
pub static SNAP: AtomicBool=AtomicBool::new(true);
pub static PREFS_LOADED: AtomicBool=AtomicBool::new(false);
static DAMAGE: Locked<Damage>=Locked::new(Damage::new());

#[derive(Clone,Copy)]
pub struct Palette { pub surface:[u8;3],pub sidebar:[u8;3],pub card:[u8;3],pub text:[u8;3],pub muted:[u8;3],pub border:[u8;3],pub accent:[u8;3],pub hover:[u8;3],pub pressed:[u8;3],pub dock:[u8;3],pub danger:[u8;3] }
pub fn palette() -> Palette {
    if ORIGINAL.load(Ordering::Relaxed){return if DARK.load(Ordering::Relaxed){Palette{surface:[25,29,40],sidebar:[30,35,47],card:[23,27,37],text:[235,238,244],muted:[165,177,197],border:[62,76,100],accent:[71,144,245],hover:[42,55,77],pressed:[48,80,126],dock:[25,29,40],danger:[225,70,80]}}else{Palette{surface:[245,248,253],sidebar:[232,239,249],card:[255,255,255],text:[32,43,63],muted:[99,115,141],border:[195,208,229],accent:[44,119,232],hover:[221,234,253],pressed:[192,216,249],dock:[242,247,255],danger:[217,53,65]}};}
    if DARK.load(Ordering::Relaxed) {
        Palette {surface:[49,54,59],sidebar:[49,54,59],card:[35,38,41],text:[239,240,241],muted:[172,176,181],border:[95,98,102],accent:if ACCENT.load(Ordering::Relaxed){[61,174,233]}else{[153,169,180]},hover:[61,75,86],pressed:[47,94,120],dock:[49,54,59],danger:[218,68,83]}
    } else {
        Palette {surface:[239,240,241],sidebar:[239,240,241],card:[255,255,255],text:[35,38,41],muted:[99,104,109],border:[188,191,194],accent:if ACCENT.load(Ordering::Relaxed){[61,174,233]}else{[96,115,143]},hover:[222,237,247],pressed:[187,222,242],dock:if ACCENT.load(Ordering::Relaxed){[239,240,241]}else{[247,247,248]},danger:[217,53,65]}
    }
}
pub fn invalidate(r:Rect) { DAMAGE.lock().add(r); }
pub fn take_damage()->Damage { DAMAGE.lock().take() }
pub fn mix(a:[u8;3],b:[u8;3],t:u8)->[u8;3] { let t=t.min(255) as u16; [0usize,1,2].map(|i|((a[i] as u16*(255-t)+b[i] as u16*t)/255) as u8) }

#[derive(Clone,Copy)]
struct Hover { current:Rect,previous:Rect,step:u8,old_step:u8,down:bool,age:u8 }
static HOVER: Locked<Hover>=Locked::new(Hover{current:Rect::EMPTY,previous:Rect::EMPTY,step:0,old_step:0,down:false,age:0});
pub fn point_at(rect:Rect,down:bool) {
    let mut h=HOVER.lock();
    if h.current!=rect {
        invalidate(h.previous.expand(2)); invalidate(h.current.expand(2));
        h.previous=h.current; h.old_step=if MOTION.load(Ordering::Relaxed){h.step}else{0}; h.current=rect;
        h.step=if MOTION.load(Ordering::Relaxed){1}else{4}; h.age=0;
        invalidate(rect.expand(2));
    }
    if h.down!=down {h.down=down; invalidate(rect.expand(2));}
}
pub fn tick_hover() -> bool {
    let mut h=HOVER.lock(); let mut changed=false;
    if h.current.area()>0 && h.step<4 {h.step+=1; invalidate(h.current.expand(2)); changed=true;}
    if h.old_step>0 {h.old_step-=1; invalidate(h.previous.expand(2)); changed=true;}
    if h.current.area()>0 && h.age<10 {h.age+=1; if h.age==10 {changed=true;}}
    changed
}
pub fn tooltip_ready()->bool {let h=HOVER.lock(); h.age>=10 && !h.down}
pub fn state(rect:Rect)->(u8,bool) {let h=HOVER.lock(); if h.current==rect {(h.step.saturating_mul(64),h.down)} else if h.previous==rect {(h.old_step.saturating_mul(64),false)} else {(0,false)} }
pub fn clear_hover() {point_at(Rect::EMPTY,false);}
pub fn fill(r:Rect,c:[u8;3]) {console::gfx_fill_rect_rgb(r.x,r.y,r.w,r.h,c[0],c[1],c[2]);}
pub fn rounded(r:Rect,radius:usize,c:[u8;3],border:Option<[u8;3]>) {console::gfx_round_rect_rgb(r.x,r.y,r.w,r.h,radius,c,border);}
pub fn text(r:Rect,s:&str,c:[u8;3]) { if r.w>0 && r.h>=16 {console::gfx_draw_proportional_text_rgb_clipped(r.x,r.y+(r.h-16)/2,r.right(),s,c[0],c[1],c[2]);} }
pub fn label(r:Rect,s:&str) {text(r,s,palette().text);}
pub fn muted(r:Rect,s:&str) {text(r,s,palette().muted);}
pub fn centered(r:Rect,s:&str,c:[u8;3]) {let w=console::gfx_proportional_text_width(s);text(Rect::new(r.x+r.w.saturating_sub(w)/2,r.y,r.w.min(w),r.h),s,c);}
pub fn button(r:Rect,s:&str,active:bool) {
    let p=palette();let (a,down)=state(r);
    let base=if active {mix(p.card,p.accent,100)} else {mix(p.surface,p.card,100)};
    let c=if down {p.pressed} else {mix(base,p.hover,a)};
    rounded(r,if ORIGINAL.load(Ordering::Relaxed){7}else{CONTROL_RADIUS},c,Some(if active{p.accent}else{mix(p.border,p.accent,a/2)}));
    let rr=Rect::new(r.x+8,r.y+if down{1}else{0},r.w.saturating_sub(16),r.h);
    centered(rr,s,p.text);
}
pub fn card(r:Rect) {let p=palette();rounded(r,3,p.card,Some(p.border));}
pub fn sidebar_item(r:Rect,s:&str,active:bool) {
    let p=palette();let(a,down)=state(r);
    let c=if down {p.pressed} else {mix(if active{mix(p.sidebar,p.accent,34)}else{p.sidebar},p.hover,a)};
    rounded(r,2,if active{mix(p.sidebar,p.accent,90)}else{c},None);
    text(Rect::new(r.x+12,r.y,r.w.saturating_sub(20),r.h),s,p.text);
}
pub fn toggle(r:Rect,on:bool) {
    let p=palette();let(a,_)=state(r);let track=Rect::new(r.right().saturating_sub(50),r.y+(r.h.saturating_sub(22))/2,40,22);
    rounded(track,4,if on{mix(p.accent,p.hover,a/5)}else{p.border},None);
    let x=track.x+if on{21}else{3};rounded(Rect::new(x,track.y+3,16,16),3,if on{[255,255,255]}else{p.muted},None);
}
pub fn setting_row(r:Rect,title:&str,description:&str,value:Option<bool>) {
    let p=palette();let(a,down)=state(r);
    rounded(r,3,if down{p.pressed}else{mix(p.surface,p.hover,a)},None);
    let reserve=if value.is_some(){66}else{22};
    text(Rect::new(r.x+12,r.y+4,r.w.saturating_sub(reserve+12),20),title,p.text);
    text(Rect::new(r.x+12,r.y+24,r.w.saturating_sub(reserve+12),18),description,p.muted);
    if let Some(on)=value {toggle(r,on);} else {text(Rect::new(r.right().saturating_sub(20),r.y+8,16,24),">",p.muted);}
}

#[repr(u8)]
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Icon { Folder,Editor,Terminal,Settings,Info,Browser,Game,File,Home,Save,Copy,Paste,Cut,Trash,Back,Close,More,Power,Apps,WallpaperStore,ConnectFour }
/// Compact application marks for title bars; toolbar/task icons stay larger.
pub fn title_icon(r:Rect,kind:Icon){
    let p=palette();let x=r.x+r.w.saturating_sub(16)/2;let y=r.y+r.h.saturating_sub(16)/2;
    let blue=[61,174,233];let gray=p.text;
    match kind{
        Icon::Folder=>{fill(Rect::new(x+1,y+3,7,3),[246,194,74]);rounded(Rect::new(x+1,y+5,14,9),1,[246,194,74],None);},
        Icon::Terminal=>{rounded(Rect::new(x,y+2,16,12),1,[35,38,41],None);text(Rect::new(x+2,y,14,16),">",[239,240,241]);},
        Icon::Browser=>{rounded(Rect::new(x+1,y+1,14,14),7,blue,None);fill(Rect::new(x+7,y+2,2,12),p.card);fill(Rect::new(x+2,y+7,12,2),p.card);},
        Icon::Settings=>{for i in 0..3{let yy=y+3+i*5;fill(Rect::new(x+1,yy,14,1),gray);let xx=x+if i==1{5}else{11};rounded(Rect::new(xx-1,yy-1,3,3),1,p.sidebar,Some(gray));}},
        Icon::Apps=>{for i in 0..4{rounded(Rect::new(x+(i%2)*8,y+(i/2)*8,7,7),2,blue,None);}},
        Icon::WallpaperStore=>{rounded(Rect::new(x,y+3,16,12),2,p.card,Some(blue));fill(Rect::new(x+11,y,2,7),blue);fill(Rect::new(x+8,y+3,8,2),blue);},
        Icon::ConnectFour=>{rounded(Rect::new(x,y,16,16),2,[34,63,105],None);for i in 0..9{rounded(Rect::new(x+2+(i%3)*4,y+2+(i/3)*4,3,3),1,if i%2==0{[60,160,255]}else{[77,215,100]},None);}},
        _=>{rounded(Rect::new(x+3,y+1,10,14),1,p.card,Some(blue));for i in 0..3{fill(Rect::new(x+5,y+5+i*3,6,1),blue);}}
    }
}
pub fn icon(r:Rect,kind:Icon){if r.area()==0{return;}console::with_clip_pixels(r.x,r.y,r.w,r.h,||icon_unclipped(r,kind));}
#[path="fluent_symbols.rs"]
mod symbols;
fn icon_unclipped(r:Rect,kind:Icon){symbols::draw(r,kind);}
pub fn icon_button(r:Rect,i:Icon,active:bool) {let p=palette();let(a,down)=state(r);if a>0||active||down {rounded(r,2,if down{p.pressed}else{mix(if active{mix(p.dock,p.accent,30)}else{p.dock},p.hover,a)},None);}icon(r,i);}
pub fn logo(r:Rect) {let n=32usize.min(r.w).min(r.h);crate::picturecompress::small(DARK.load(Ordering::Relaxed),|data|{if !data.is_empty(){console::gfx_rgba_scaled(r.x+(r.w-n)/2,r.y+(r.h-n)/2,n,n,32,32,data);}});}
pub fn intro_logo(r:Rect){if r.area()>0{crate::picturecompress::intro(DARK.load(Ordering::Relaxed),|data|{if !data.is_empty(){console::gfx_rgba_scaled(r.x,r.y,r.w,r.h,192,192,data);}});}}
