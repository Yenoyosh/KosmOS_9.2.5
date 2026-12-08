//! FluentWave desktop actions and rendering, sharing kernel state with the shell.
//! The shared command dispatcher remains in the shell during incremental modularization.
#[path = "desktop_regress.rs"]
mod regress;
#[cfg(test)]
#[path="fluent_theme_tests.rs"]
mod theme_tests;
pub(super) fn fluent_run_regress(shell: &mut Shell, caller: usize) { regress::run(shell, caller); }
use super::*;
use crate::fluent as fw;
use fw::{Rect,Icon,CursorKind};
use core::fmt::Write;
use core::ops::Deref;
use core::sync::atomic::{AtomicBool,AtomicU8};
use crate::sync::LockedGuard;
#[path = "yoshu_assistant.rs"]
mod yoshu_assistant;
use yoshu_assistant::{yoshu_open,yoshu_enter,yoshu_setup_tick,yoshu_ball,yoshu_tick,yoshu_input_dirty};
pub(super) fn yoshu_draw(win:&DesktopWindow){yoshu_assistant::yoshu_draw(win);}

// The dialog edits a private frozen value; the shared clock keeps running.
pub(super) static TIME_EDIT_FREEZE:AtomicBool=AtomicBool::new(false);
pub(super) static TIME_EDIT_H:AtomicU8=AtomicU8::new(0);
pub(super) static TIME_EDIT_M:AtomicU8=AtomicU8::new(0);
pub(super) static TIME_EDIT_S:AtomicU8=AtomicU8::new(0);
const PREFS_PATH:&str="/SYSTEM/userinfo/breeze.cfg";
const PREFS_BACKUP:&str="/SYSTEM/userinfo/breeze.bak";
const WINDOW_SPEED_PATH:&str="/SYSTEM/userinfo/window_speed.cfg";
static WINDOW_SPEED_MS:AtomicUsize=AtomicUsize::new(180);
#[derive(Clone,Copy)]
struct WindowReveal {id:u8,close:bool,start_tsc:u64,start_tick:u64,percent:usize}
static WINDOW_REVEAL:Locked<Option<WindowReveal>>=Locked::new(None);
fn animation_speed_ms()->usize{WINDOW_SPEED_MS.load(Ordering::Relaxed)}
fn load_window_speed(){
    let mut b=[0u8;1];
    if let Ok(1)=storage::read_file(WINDOW_SPEED_PATH,&mut b) {
        WINDOW_SPEED_MS.store(match b[0]{b'1'=>100,b'3'=>300,_=>180},Ordering::Relaxed);
    }
}
fn save_window_speed()->Result<(),FsError>{
    let _=storage::mkdir("/SYSTEM");let _=storage::mkdir("/SYSTEM/userinfo");
    let value=match animation_speed_ms(){100=>b'1',300=>b'3',_=>b'2'};
    storage::write_file(WINDOW_SPEED_PATH,&[value])
}
fn reveal_start(id:u8,close:bool){
    if !fw::MOTION.load(Ordering::Relaxed){return;}
    *WINDOW_REVEAL.lock()=Some(WindowReveal{id,close,start_tsc:hires_tsc(),start_tick:crate::networkhandle::clock_ticks(),percent:if close{100}else{0}});
}
fn reveal_progress(r:WindowReveal)->usize{
    let mhz=INTRO_MHZ.load(Ordering::Relaxed);
    let ms=if mhz>0{hires_tsc().saturating_sub(r.start_tsc)/(mhz.saturating_mul(1000).max(1))}
        else{crate::networkhandle::clock_ticks().saturating_sub(r.start_tick).saturating_mul(50)};
    let pct=(ms as usize).saturating_mul(100)/animation_speed_ms().max(1);
    if r.close {100usize.saturating_sub(pct.min(100))} else {pct.min(100)}
}
fn advance_reveal(shell:&mut Shell){
    let current=*WINDOW_REVEAL.lock();
    let Some(mut r)=current else{return;};
    let new_pct=if fw::MOTION.load(Ordering::Relaxed){reveal_progress(r)}else{if r.close{0}else{100}};
    if let Some(i)=window_index(shell,r.id){
        if new_pct!=r.percent {fw::invalidate(frame(&shell.desktop.windows[i]).expand(10));r.percent=new_pct;}
        if (r.close&&r.percent==0)||(!r.close&&r.percent==100){
            *WINDOW_REVEAL.lock()=None;
            if r.close{let f=frame(&shell.desktop.windows[i]);desktop_force_close_window(shell,i);fw::invalidate(f.expand(10));fluent_invalidate_taskbar();}
        }else{*WINDOW_REVEAL.lock()=Some(r);}
    }else{*WINDOW_REVEAL.lock()=None;}
}
const WALLPAPER_PREFS_PATH:&str="/SYSTEM/userinfo/wallpaper.cfg";
static WALLPAPER_DROPDOWN:AtomicBool=AtomicBool::new(false);
fn load_wallpaper(){crate::wallpaper::load_choice();crate::wallpaper_store::load_prefs();}
fn save_wallpaper()->Result<(),FsError>{crate::wallpaper::save_choice()}

const EMPTY_META:NodeMeta=NodeMeta{name:[0;PATH_LEN],len:0,is_dir:false};
const DESKTOP_PATH:&str="/USER/DESKTOP";
// 0 = permanent Recycle Bin icon, 1.. = a cached Explorer directory entry.
const NOTHING_SELECTED:usize=usize::MAX;
static DESKTOP_SELECTED:AtomicUsize=AtomicUsize::new(NOTHING_SELECTED);
static DESKTOP_DIRS_READY:AtomicBool=AtomicBool::new(false);
static DESKTOP_LAST_INDEX:AtomicUsize=AtomicUsize::new(NOTHING_SELECTED);
static DESKTOP_LAST_TICK:AtomicU64=AtomicU64::new(0);


struct TextBuf<const N:usize>{data:[u8;N],len:usize}
impl<const N:usize> TextBuf<N>{fn new()->Self{Self{data:[0;N],len:0}} fn as_str(&self)->&str{core::str::from_utf8(&self.data[..self.len]).unwrap_or("")}}
impl<const N:usize> core::fmt::Write for TextBuf<N>{
    fn write_str(&mut self,s:&str)->core::fmt::Result{
        let mut n=s.len().min(N.saturating_sub(self.len));while !s.is_char_boundary(n){n-=1;}
        self.data[self.len..self.len+n].copy_from_slice(&s.as_bytes()[..n]);self.len+=n;Ok(())
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum App{Explorer,Editor,Terminal,Settings,Info,Browser,Game,TicTacToe,Yoshu,Other}
#[derive(Clone,Copy)]
struct TaskEntry{app:App,id:u8,start:bool}
const EMPTY_TASK:TaskEntry=TaskEntry{app:App::Other,id:0,start:false};
fn app_for(kind:DesktopWindowKind)->App{match kind{DesktopWindowKind::FilePicker=>App::Explorer,DesktopWindowKind::Editor=>App::Editor,DesktopWindowKind::Shell=>App::Terminal,DesktopWindowKind::Settings=>App::Settings,DesktopWindowKind::Info=>App::Info,DesktopWindowKind::Browser=>App::Browser,DesktopWindowKind::Tetris=>App::Game,_=>App::Other}}
fn app_icon(app:App)->Icon{match app{App::Explorer=>Icon::Folder,App::Editor=>Icon::Editor,App::Terminal=>Icon::Terminal,App::Settings=>Icon::Settings,App::Info=>Icon::Info,App::Browser=>Icon::Browser,App::TicTacToe|App::Game=>Icon::Game,App::Yoshu=>Icon::Info,App::Other=>Icon::Apps}}
fn app_label(app:App)->&'static str{match app{App::Explorer=>tr("Explorer","Explorer"),App::Editor=>"EDT",App::Terminal=>tr("Terminal","Terminal"),App::Settings=>tr("Einstellungen","Settings"),App::Info=>tr("Systeminfo","System info"),App::Browser=>tr("Browser","Browser"),App::TicTacToe=>"Tic-Tac-Toe",App::Game=>"Tetris",App::Yoshu=>"Yoshu",App::Other=>tr("Weitere Apps","More Apps")}}
fn screen()->Rect{let(w,h)=console::pixel_dimensions().unwrap_or((640,480));Rect::new(0,0,w,h)}
fn bar_layout(count:usize)->fw::TaskbarLayout{let s=screen();fw::taskbar_layout(s.w,s.h,count,UI_BATTERY_SHOWN.load(Ordering::Relaxed),fw::COMPACT_BAR.load(Ordering::Relaxed))}
fn frame(w:&DesktopWindow)->Rect{Rect::new(w.x*8,w.y*16,w.w*8,w.h*16)}
fn body(w:&DesktopWindow)->Rect{let f=frame(w);Rect::new(f.x+8,f.y+36,f.w.saturating_sub(16),f.h.saturating_sub(48))}
fn browser_media_body(w:&DesktopWindow)->Rect{let f=frame(w);Rect::new(f.x+8,f.y+144,f.w.saturating_sub(16),f.h.saturating_sub(160))}
fn window_index(shell:&Shell,id:u8)->Option<usize>{shell.desktop.windows.iter().position(|w|w.open&&w.terminal_id==id)}
fn top_window(shell:&Shell,x:usize,y:usize)->Option<usize>{(0..shell.desktop.windows.len()).rev().find(|&i|{let w=&shell.desktop.windows[i];w.open&&!w.minimized&&frame(w).contains(x,y)})}
fn task_entries(shell:&Shell)->([TaskEntry;12],usize){
    let mut e=[EMPTY_TASK;12];e[0]=TaskEntry{app:App::Other,id:0,start:true};
    for (i,app) in [App::Explorer,App::Editor,App::Terminal,App::Settings].iter().enumerate(){e[i+1]=TaskEntry{app:*app,id:0,start:false};}
    let mut n=5;let(order,count)=desktop_taskbar_order(shell);
    for &idx in &order[..count]{let w=&shell.desktop.windows[idx];let app=if w.kind==DesktopWindowKind::Info&&w.ui_page==9{App::Yoshu}else if w.kind==DesktopWindowKind::Info&&w.ui_page==10{App::TicTacToe}else{app_for(w.kind)};
        if let Some(slot)=(1..5).find(|&i|e[i].app==app&&e[i].id==0){e[slot].id=w.terminal_id;}
        else if n<e.len(){e[n]=TaskEntry{app,id:w.terminal_id,start:false};n+=1;}
    }
    (e,n)
}
// Desktop entrance plays on top of the ordinary renderer; it does not touch
// the cursor save/restore path and it never blocks hardware input polling.
static INTRO_TICK:AtomicU64=AtomicU64::new(u64::MAX);
static INTRO_TSC:AtomicU64=AtomicU64::new(0);
static INTRO_MHZ:AtomicU64=AtomicU64::new(0);
fn hires_tsc()->u64{unsafe{core::arch::x86_64::_rdtsc()}}
fn intro_elapsed_millis()->Option<u64>{
    let mhz=INTRO_MHZ.load(Ordering::Relaxed);
    let start=INTRO_TSC.load(Ordering::Relaxed);
    if mhz==0||start==0{return None;}
    Some(hires_tsc().saturating_sub(start)/(mhz*1000))
}
static INTRO_SECONDS:AtomicUsize=AtomicUsize::new(0);
const INTRO_DURATION_PATH:&str="/SYSTEM/userinfo/intro_sec.cfg";
const INTRO_TICKS_PER_SECOND:u64=20;
fn load_intro_seconds(){
    let mut buf=[0u8;4];
    if let Ok(n)=storage::read_file(INTRO_DURATION_PATH,&mut buf){
        if n>0 && (b'0'..=b'5').contains(&buf[0]){
            INTRO_SECONDS.store((buf[0]-b'0') as usize,Ordering::Relaxed);
        }
    }
}
fn save_intro_seconds()->Result<(),FsError>{
    let _=storage::mkdir("/SYSTEM");let _=storage::mkdir("/SYSTEM/userinfo");
    let value=b'0'+INTRO_SECONDS.load(Ordering::Relaxed).min(5) as u8;
    storage::write_file(INTRO_DURATION_PATH,&[value])?;
    let mut check=[0u8;2];
    if storage::read_file(INTRO_DURATION_PATH,&mut check)?!=1||check[0]!=value{return Err(FsError::Io);}
    Ok(())
}
fn intro_ticks()->u64{INTRO_SECONDS.load(Ordering::Relaxed).clamp(1,5) as u64*INTRO_TICKS_PER_SECOND}
static AUDIO_OPEN:AtomicBool=AtomicBool::new(false);
static AUDIO_PROGRESS:AtomicUsize=AtomicUsize::new(0);
static AUDIO_DRAG_DIRTY:AtomicBool=AtomicBool::new(false);
static NET_OPEN:AtomicBool=AtomicBool::new(false);
pub(super) fn fluent_begin_startup(){
    if INTRO_SECONDS.load(Ordering::Relaxed)==0||!fw::MOTION.load(Ordering::Relaxed){INTRO_TICK.store(u64::MAX,Ordering::SeqCst);fw::invalidate(screen());return;}
    INTRO_TSC.store(hires_tsc(),Ordering::Relaxed);
    INTRO_MHZ.store(crate::cpuhandle::current_clock_mhz().unwrap_or(0) as u64,Ordering::Relaxed);
    INTRO_TICK.store(crate::networkhandle::clock_ticks(),Ordering::SeqCst);
    fw::invalidate(screen());
}
fn intro_active()->bool{
    if INTRO_SECONDS.load(Ordering::Relaxed)==0||!fw::MOTION.load(Ordering::Relaxed){return false;}
    let t=INTRO_TICK.load(Ordering::Relaxed);
    t!=u64::MAX && match intro_elapsed_millis(){Some(ms)=>ms<(INTRO_SECONDS.load(Ordering::Relaxed).clamp(1,5) as u64*1000),None=>crate::networkhandle::clock_ticks().saturating_sub(t)<intro_ticks()}
}
fn draw_intro(){
    let sc=screen();if sc.w==0||sc.h==0{return;}
    let total=intro_ticks().max(1);
    let elapsed=crate::networkhandle::clock_ticks().saturating_sub(INTRO_TICK.load(Ordering::Relaxed)).min(total);
    let phase=if let Some(ms)=intro_elapsed_millis(){(ms.saturating_mul(1000)/(INTRO_SECONDS.load(Ordering::Relaxed).clamp(1,5) as u64*1000)).min(1000) as usize}else{(elapsed.saturating_mul(1000)/total) as usize};
    let light_login=!fw::DARK.load(Ordering::Relaxed);
    fw::fill(sc,if light_login{[237,245,255]}else{[2,4,12]});
    // Soft flowing neon waves behind the enlarged logo; no FPU or input-blocking wait.
    for layer in 0..4usize{
        let tint=[[21,95,182],[28,154,220],[102,77,212],[190,71,170]][layer];
        let mid=sc.h/2+layer*19+sc.h/9;
        for x in (0..sc.w).step_by(10){
            let wave=(x/5+(elapsed as usize)*2+layer*36)%160;
            let signed=if wave<80{wave as isize-40}else{120-wave as isize};
            let y=(mid as isize+signed/2).clamp(0,sc.h.saturating_sub(3) as isize) as usize;
            fw::fill(Rect::new(x,y,10.min(sc.w-x),2),tint);
        }
    }
    // Non-linear, slow zoom ending at nearly the available screen height.
    let ease=(phase as u64).saturating_mul(phase as u64).saturating_mul(3000u64.saturating_sub(2*phase as u64))/1_000_000;
    let target=(sc.w*82/100).min(sc.h*80/100).max(48);
    let start=target.min(100);
    let side=start+(target-start)*ease.min(1000) as usize/1000;
    let x=sc.w.saturating_sub(side)/2;let y=sc.h.saturating_sub(side)/2;
    // Low-cost glow: thin nested rings, NOT eight huge opaque area fills.
    // The previous full-area halo was a major FPS bottleneck on the FUTRO.
    let light=!fw::DARK.load(Ordering::Relaxed);
    let rings=if light {
        [[212,227,249],[189,212,242],[157,193,240],[131,172,232],[112,156,225]]
    }else{
        [[21,36,65],[36,62,103],[70,102,146],[127,164,204],[202,225,247]]
    };
    for (i,color) in rings.iter().enumerate(){
        let gap=(5-i)*13;
        let outer=Rect::new(x.saturating_sub(gap),y.saturating_sub(gap),
            side.saturating_add(2*gap),side.saturating_add(2*gap)).intersect(sc);
        if outer.w>4 && outer.h>4 {
            // Four thin borders: O(perimeter) instead of O(area).
            fw::fill(Rect::new(outer.x,outer.y,outer.w,2),*color);
            fw::fill(Rect::new(outer.x,outer.bottom().saturating_sub(2),outer.w,2),*color);
            fw::fill(Rect::new(outer.x,outer.y,2,outer.h),*color);
            fw::fill(Rect::new(outer.right().saturating_sub(2),outer.y,2,outer.h),*color);
        }
    }
    fw::intro_logo(Rect::new(x,y,side,side));
    let caption=Rect::new(sc.w.saturating_sub(360)/2,sc.h.saturating_sub(42),360.min(sc.w),24);
    fw::centered(caption,"KosmOS",if light_login{[33,75,137]}else{[209,225,250]});
}
fn audio_panel_base()->Rect{let b=bar_layout(0);let s=screen();let w=228usize.min(s.w.saturating_sub(16));Rect::new(b.sound.right().saturating_sub(w).min(s.w.saturating_sub(w+6)),b.bar.y.saturating_sub(146),w,136)}
fn audio_panel()->Rect{let r=audio_panel_base();let p=AUDIO_PROGRESS.load(Ordering::Relaxed).min(100);let h=r.h*p/100;Rect::new(r.x,r.bottom().saturating_sub(h),r.w,h)}
fn audio_track()->Rect{let r=audio_panel_base();Rect::new(r.x+18,r.y+75,r.w.saturating_sub(36),20)}
fn network_panel()->Rect{let b=bar_layout(0);let s=screen();let w=254usize.min(s.w.saturating_sub(16));Rect::new(b.network.right().saturating_sub(w).min(s.w.saturating_sub(w+6)),b.bar.y.saturating_sub(113),w,103)}
fn draw_status_panels(){
    let p=fw::palette();let r=audio_panel();
    if r.h>6{
        fw::rounded(r,10,p.surface,Some(p.border));
        if AUDIO_PROGRESS.load(Ordering::Relaxed)>=85{
            fw::label(Rect::new(r.x+15,r.y+12,r.w.saturating_sub(30),22),tr("Lautstärke","Volume"));
            let volume=crate::snddrv::volume();let track=audio_track();
            fw::rounded(track,10,p.border,None);
            if volume>0{fw::rounded(Rect::new(track.x,track.y,track.w*volume as usize/100,track.h),9,p.accent,None);}
            let knob_center=track.x+6+(track.w.saturating_sub(12))*volume as usize/100;
            fw::rounded(Rect::new(knob_center.saturating_sub(6),track.y+3,12,14),6,p.text,None);
            let mut val=TextBuf::<36>::new();let _=write!(val,"{}%",volume);
            fw::label(Rect::new(r.x+18,r.y+101,80,20),val.as_str());
            fw::muted(Rect::new(r.x+100,r.y+101,r.w.saturating_sub(110),20),tr("PC-Speaker","PC speaker"));
        }
    }
    if NET_OPEN.load(Ordering::Relaxed){
        let r=network_panel();fw::rounded(r,3,p.surface,Some(p.border));
        fw::label(Rect::new(r.x+12,r.y+10,r.w-24,24),"Ethernet");
        let (detected,initialized,link_up)=crate::ntwdrv::taskbar_link_snapshot();
        fw::muted(Rect::new(r.x+12,r.y+38,r.w-24,18),if !detected{tr("Nicht erkannt (PCI)","Not detected (PCI)")}else if !initialized{tr("Treiber nicht bereit","Driver not ready")}else if !link_up{tr("Kabel / Link fehlt","Link down")}else{tr("Verbindung bereit","Link ready")});
        fw::muted(Rect::new(r.x+12,r.y+64,r.w-24,18),"Terminal: ntw / ntw rescan");
    }
}
fn menu_rect()->Rect{let s=screen();let b=bar_layout(0).bar;let w=432usize.min(s.w.saturating_sub(24));let h=372usize.min(b.y.saturating_sub(20));Rect::new(12,b.y.saturating_sub(h+10),w,h)}
fn start_tile(m:Rect,i:usize)->Rect{let width=m.w.saturating_sub(36)/2;Rect::new(m.x+12+(i%2)*(width+12),m.y+64+(i/2)*48,width,40)}
fn start_footer(m:Rect,i:usize)->Rect{let gap=5;let w=m.w.saturating_sub(24+gap*3)/4;Rect::new(m.x+12+i*(w+gap),m.bottom().saturating_sub(50),w,34)}
fn title_control(w:&DesktopWindow,c:usize)->Rect{let f=frame(w);Rect::new(f.right().saturating_sub(96)+c*32,f.y,32,28)}
fn status_text(w:&DesktopWindow)->&str{core::str::from_utf8(&w.editor_status[..w.editor_status_len.min(w.editor_status.len())]).unwrap_or("")}
fn status(shell:&mut Shell,idx:usize,msg:&str){if idx<shell.desktop.windows.len(){desktop_editor_set_status(&mut shell.desktop.windows[idx],msg);fw::invalidate(frame(&shell.desktop.windows[idx]).expand(8));}}

// Password/login is displayed before the desktop reads the theme preferences.
// Load only the tiny preferences record here; no folder creation or GUI allocations.
pub(super) fn fluent_load_login_theme() {
    let mut bytes=[0u8;16];
    for path in [PREFS_PATH,PREFS_BACKUP] {
        if let Ok(16)=storage::read_file(path,&mut bytes) {
            if let Some(prefs)=fw::Preferences::decode(&bytes) {
                fw::DARK.store(prefs.dark,Ordering::SeqCst);
                DESKTOP_BLACK_GUI.store(prefs.dark,Ordering::SeqCst);
                return;
            }
        }
    }
}
pub(super) fn fluent_load_preferences(){
    if fw::PREFS_LOADED.swap(true,Ordering::SeqCst){return;}
    let mut data=[0u8;16];let mut prefs=None;
    for path in [PREFS_PATH,PREFS_BACKUP]{if let Ok(16)=storage::read_file(path,&mut data){prefs=fw::Preferences::decode(&data);if prefs.is_some(){break;}}}
    if prefs.is_none(){
        // Retain input, desktop and motion preferences from previous releases;
        // apply the new light/compact appearance only on the first migration.
        for path in ["/SYSTEM/userinfo/fluentwave.cfg","/SYSTEM/userinfo/fluentwave.bak"]{
            if let Ok(16)=storage::read_file(path,&mut data){if let Some(mut old)=fw::Preferences::decode(&data){old.dark=false;old.compact_bar=true;prefs=Some(old);break;}}
        }
    }
    SETTINGS_START_SHELL.store(load_start_mode_shell_only(),Ordering::Relaxed);
    crate::snddrv::load_volume();
    load_intro_seconds();
    load_window_speed();
    crate::tls_clock::load_adjustment();
    let mut style=[0];if storage::read_file("/SYSTEM/userinfo/style.cfg",&mut style).is_ok(){fw::ORIGINAL.store(style[0]==1,Ordering::Relaxed);}
    load_wallpaper();
    let p=prefs.unwrap_or(fw::Preferences::DEFAULT);
    DESKTOP_BLACK_GUI.store(p.dark,Ordering::SeqCst);DESKTOP_WALLPAPER_ACCENT.store(p.accent,Ordering::SeqCst);
    fw::DARK.store(p.dark,Ordering::SeqCst);fw::ACCENT.store(p.accent,Ordering::Relaxed);fw::MOTION.store(p.motion,Ordering::SeqCst);fw::DATE.store(p.show_date,Ordering::SeqCst);
    fw::DESKTOP_ICONS.store(p.desktop_icons,Ordering::SeqCst);PRIMARY_MOUSE_RIGHT.store(p.primary_right,Ordering::SeqCst);
    fw::COMPACT_BAR.store(p.compact_bar,Ordering::SeqCst);fw::SNAP.store(p.snap,Ordering::SeqCst);
    // Filesystem may not be writable yet at boot. Retry periodically in fluent_tick.
    fluent_ensure_desktop_dirs();
    refresh_fluent_battery();
}
fn fluent_ensure_desktop_dirs(){
    if DESKTOP_DIRS_READY.load(Ordering::Relaxed){return;}
    let result=(||->Result<(),FsError>{
        match storage::mkdir("/USER"){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(e)}
        match storage::mkdir(DESKTOP_PATH){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(e)}
        crate::fluent_recycle::init()?;
        Ok(())
    })();
    if result.is_ok(){DESKTOP_DIRS_READY.store(true,Ordering::Relaxed);invalidate_listings();fw::invalidate(screen());}
}
fn save_preferences()->Result<(),FsError>{
    let p=fw::Preferences{dark:DESKTOP_BLACK_GUI.load(Ordering::Relaxed),accent:wallpaper_accent_enabled(),motion:fw::MOTION.load(Ordering::Relaxed),show_date:fw::DATE.load(Ordering::Relaxed),desktop_icons:fw::DESKTOP_ICONS.load(Ordering::Relaxed),primary_right:PRIMARY_MOUSE_RIGHT.load(Ordering::Relaxed),compact_bar:fw::COMPACT_BAR.load(Ordering::Relaxed),snap:fw::SNAP.load(Ordering::Relaxed)};
    let _=storage::mkdir("/SYSTEM");let _=storage::mkdir("/SYSTEM/userinfo");
    let mut old=[0u8;16];if let Ok(16)=storage::read_file(PREFS_PATH,&mut old){if fw::Preferences::decode(&old).is_some(){storage::write_file(PREFS_BACKUP,&old)?;}}
    let bytes=p.encode();storage::write_file(PREFS_PATH,&bytes)?;
    let mut check=[0u8;16];if storage::read_file(PREFS_PATH,&mut check)?!=16||check!=bytes{return Err(FsError::Io);}Ok(())
}
fn theme_changed(shell:&mut Shell){
    fw::DARK.store(DESKTOP_BLACK_GUI.load(Ordering::Relaxed),Ordering::SeqCst);fw::ACCENT.store(wallpaper_accent_enabled(),Ordering::Relaxed);fw::clear_hover();
    let(cols,rows)=console::dimensions().unwrap_or((80,30));let bottom=fluent_work_bottom_cell(rows);
    for w in &mut shell.desktop.windows {w.editor_last_view_line=usize::MAX;if !w.open{continue;}if w.maximized{w.x=0;w.y=0;w.w=cols;w.h=bottom;}else{w.w=w.w.min(cols);w.h=w.h.min(bottom);w.x=w.x.min(cols.saturating_sub(w.w));w.y=w.y.min(bottom.saturating_sub(w.h));}}
    fw::invalidate(screen());desktop_mark_dirty(DESKTOP_DIRTY_FULL);
}

// Cached listings avoid repeated scans on hover. Navigation/file mutations
// invalidate the cache; the next access reloads the affected directory.
// Cache storage is static; returning a 12 KiB Listing by value on every
// desktop repaint used to grow the small kernel stack until a triple fault.
struct Listing{owner:u8,path:[u8;PATH_LEN],path_len:usize,entries:alloc::vec::Vec<NodeMeta>,labels:alloc::vec::Vec<[u8;48]>,count:usize,error:Option<FsError>,valid:bool}
impl Listing{const fn empty()->Self{Self{owner:0,path:[0;PATH_LEN],path_len:0,entries:alloc::vec::Vec::new(),labels:alloc::vec::Vec::new(),count:0,error:None,valid:false}}}
static LISTINGS:Locked<[Listing;6]>=Locked::new([const { Listing::empty() };6]);
struct ListingGuard { cache: LockedGuard<'static, [Listing; 6]>, index: usize }
impl Deref for ListingGuard {
    type Target = Listing;
    fn deref(&self)->&Listing { &self.cache[self.index] }
}
fn directory(w:&DesktopWindow)->&str{if w.editor_path_len==0{"/"}else{core::str::from_utf8(&w.editor_path[..w.editor_path_len.min(PATH_LEN)]).unwrap_or("/")}}
fn invalidate_listings(){for l in LISTINGS.lock().iter_mut(){l.valid=false;}}
fn listing_for_path(path:&str,owner:u8)->ListingGuard{
    let mut cache=LISTINGS.lock();
    let i=cache.iter().position(|l|l.owner==owner).or_else(||cache.iter().position(|l|!l.valid)).unwrap_or(owner as usize%6);
    if !cache[i].valid||cache[i].owner!=owner||cache[i].path_len!=path.len()||&cache[i].path[..cache[i].path_len]!=path.as_bytes(){
        let l=&mut cache[i];
        l.owner=owner;l.path.fill(0);l.path_len=path.len().min(PATH_LEN);
        l.path[..l.path_len].copy_from_slice(&path.as_bytes()[..l.path_len]);
        l.entries.clear();l.labels.clear();
        if l.entries.try_reserve_exact(storage::MAX_ENTRIES).is_err()||l.labels.try_reserve_exact(storage::MAX_ENTRIES).is_err(){l.count=0;l.error=Some(FsError::NoSpace);l.valid=true;return ListingGuard{cache,index:i};}
        l.entries.resize(storage::MAX_ENTRIES,EMPTY_META);l.labels.resize(storage::MAX_ENTRIES,[0;48]);
        l.count=0;l.error=None;l.valid=false;
        match storage::list_dir(path,&mut l.entries){Ok(n)=>l.count=n.min(storage::MAX_ENTRIES),Err(e)=>l.error=Some(e)}
        if crate::fluent_recycle::is_trash(path) && l.error.is_none(){
            let mut dst=0usize;
            for j in 0..l.count {
                let e=l.entries[j];let name=entry_name(&e.name);
                if !crate::fluent_recycle::is_item(name){continue;}
                let mut original=[0u8;PATH_LEN];
                if let Some(n)=crate::fluent_recycle::original_name(name,&mut original){
                    let p=core::str::from_utf8(&original[..n]).unwrap_or("");
                    let basename=p.rsplit('/').next().unwrap_or(name);
                    let len=basename.len().min(48);
                    l.labels[dst][..len].copy_from_slice(&basename.as_bytes()[..len]);
                }
                l.entries[dst]=e;dst+=1;
            }
            l.count=dst;
        }
        l.valid=true;
    }
    ListingGuard{cache,index:i}
}
fn listing(w:&DesktopWindow)->ListingGuard{listing_for_path(directory(w),w.terminal_id)}
fn desktop_listing()->ListingGuard{listing_for_path(DESKTOP_PATH,250)}
fn file_display_name<'a>(l:&'a Listing,index:usize)->&'a str{
    let b=&l.labels[index];let len=b.iter().position(|&c|c==0).unwrap_or(b.len());
    if len>0{core::str::from_utf8(&b[..len]).unwrap_or("?")}else{entry_name(&l.entries[index].name)}
}
// One item renderer is shared by Explorer grid and wallpaper icons.
fn file_tile(r:Rect,entry:NodeMeta,label:&str,selected:bool,grid:bool,desktop:bool){
    let p=fw::palette();let(a,down)=fw::state(r);
    if selected||a>0||down {fw::rounded(r,7,if down{p.pressed}else{fw::mix(if selected{fw::mix(p.card,p.accent,65)}else{p.card},p.hover,a)},None);}
    let icon=if entry.is_dir{Icon::Folder}else{Icon::File};
    if grid {
        fw::icon(Rect::new(r.x+(r.w.saturating_sub(28))/2,r.y+7,28,28),icon);
        // Center the *visible* file name under its icon, like Explorer.
        // Truncate by glyph width before measuring the centered label; otherwise
        // labels were left-aligned, and long UTF-8 names clipped mid-glyph.
        let title=Rect::new(r.x+4,r.y+40,r.w.saturating_sub(8),22);
        let max_width=title.w.saturating_sub(4);
        let shown=if console::gfx_proportional_text_width(label)<=max_width {
            label
        } else {
            let mut cut=TextBuf::<PATH_LEN>::new();
            let mut used=0usize;
            let ellipsis=console::gfx_proportional_text_width("...");
            for ch in label.chars() {
                let mut b=[0u8;4];let t=ch.encode_utf8(&mut b);
                let pixels=console::gfx_proportional_text_width(t);
                if used.saturating_add(pixels).saturating_add(ellipsis)>max_width {break;}
                if cut.write_str(t).is_err() {break;}
                used=used.saturating_add(pixels);
            }
            let _=cut.write_str("...");
            // TextBuf cannot be borrowed outside this arm: draw it directly.
            if desktop{desktop_label(title,cut.as_str());}else{fw::centered(title,cut.as_str(),p.text);}
            ""
        };
        if !shown.is_empty(){if desktop{desktop_label(title,shown);}else{fw::centered(title,shown,p.text);}}
    }else{
        fw::icon(Rect::new(r.x+6,r.y+r.h.saturating_sub(24)/2,24,24),icon);
        fw::text(Rect::new(r.x+38,r.y,r.w.saturating_sub(112),r.h),label,p.text);
        let mut size=TextBuf::<24>::new();if entry.is_dir{let _=size.write_str(tr("Ordner","Folder"));}else{let _=write!(size,"{} B",entry.len);}
        fw::text(Rect::new(r.right().saturating_sub(74),r.y,68,r.h),size.as_str(),p.muted);
    }
}
fn desktop_icon_rect(index:usize)->Rect{
    let bottom=bar_layout(0).bar.y;let rows=bottom.saturating_sub(28)/84;
    let rows=rows.max(1);Rect::new(12+(index/rows)*108,12+(index%rows)*84,100,78)
}
fn desktop_label(r:Rect,label:&str){
    fw::centered(Rect::new(r.x+1,r.y+1,r.w,r.h),label,[30,32,35]);
    fw::centered(r,label,[255,255,255]);
}
fn desktop_icon_at(x:usize,y:usize)->Option<usize>{
    let list=desktop_listing();for i in 0..(list.count+1).min(33){let r=desktop_icon_rect(i);if r.x<screen().w&&r.y<bar_layout(0).bar.y&&r.contains(x,y){return Some(i);}}None
}
fn draw_desktop_file_view(){
    let list=desktop_listing();let p=fw::palette();let selected=DESKTOP_SELECTED.load(Ordering::Relaxed);
    let trash=desktop_icon_rect(0);
    if console::clip_intersects(trash.x,trash.y,trash.w,trash.h){
        if selected==0{fw::rounded(trash,8,fw::mix(p.card,p.accent,65),None);}
        fw::icon(Rect::new(trash.x+34,trash.y+8,32,32),Icon::Trash);
        desktop_label(Rect::new(trash.x+3,trash.y+43,trash.w.saturating_sub(6),21),tr("Papierkorb","Recycle Bin"));
    }
    for i in 0..list.count.min(32){let r=desktop_icon_rect(i+1);if console::clip_intersects(r.x,r.y,r.w,r.h){file_tile(r,list.entries[i],file_display_name(&list,i),selected==i+1,true,true);}}
}
#[derive(Clone,Copy)]
struct ExplorerLayout{nav:Rect,toolbar:[Rect;8],breadcrumb:Rect,list:Rect,status:Rect,row_h:usize}
fn explorer_layout(w:&DesktopWindow)->ExplorerLayout{
    let b=body(w);let nav_w=140usize.min(b.w/3);let mut toolbar=[Rect::EMPTY;8];
    for i in 0..8{toolbar[i]=Rect::new(b.x+4+i*30,b.y+2,28,28);}
    let inline=b.w>=500;let content_y=b.y+if inline{38}else{72};
    let breadcrumb=if inline{Rect::new(b.x+252,b.y+2,b.w.saturating_sub(260),28)}else{Rect::new(b.x+4,b.y+36,b.w.saturating_sub(8),28)};
    let nav=Rect::new(b.x,content_y,nav_w,b.bottom().saturating_sub(content_y+28));
    let list=Rect::new(b.x+nav_w+1,content_y,b.w.saturating_sub(nav_w+1),b.bottom().saturating_sub(content_y+28));
    let status=Rect::new(b.x+8,b.bottom().saturating_sub(24),b.w.saturating_sub(16),20);
    ExplorerLayout{nav,toolbar,breadcrumb,list,status,row_h:26}
}
#[derive(Clone,Copy)]
struct Crumb { rect:Rect,start:usize,end:usize }
fn breadcrumbs(w:&DesktopWindow)->([Crumb;16],usize){
    let l=explorer_layout(w);let path=directory(w);
    let empty=Crumb{rect:Rect::EMPTY,start:0,end:0};let mut out=[empty;16];
    let mut n=0usize;let mut x=l.breadcrumb.x+6;let right=l.breadcrumb.right().saturating_sub(6);
    let mut start=0usize;
    for end in core::iter::once(1usize).chain(path.char_indices().filter_map(|(i,c)|if c=='/'&&i>0{Some(i)}else{None})).chain(core::iter::once(path.len())){
        if end<=start||n>=out.len()||x+24>right{continue;}
        let text=&path[start..end];let width=(console::gfx_proportional_text_width(text)+18).max(28).min(right.saturating_sub(x));
        out[n]=Crumb{rect:Rect::new(x,l.breadcrumb.y+2,width,l.breadcrumb.h.saturating_sub(4)),start,end};n+=1;x+=width+8;
        start=end;if path.as_bytes().get(start)==Some(&b'/'){start+=1;}
    }
    (out,n)
}
fn explorer_nav(l:ExplorerLayout,i:usize)->Rect{Rect::new(l.nav.x+4,l.nav.y+8+i*34,l.nav.w.saturating_sub(8),30)}
fn entry_rect(w:&DesktopWindow,l:ExplorerLayout,index:usize)->Rect{
    if index<w.ui_scroll{return Rect::EMPTY;}let n=index-w.ui_scroll;
    if w.ui_grid {let cols=(l.list.w/104).max(1);Rect::new(l.list.x+(n%cols)*104,l.list.y+28+(n/cols)*76,98,70).intersect(l.list)}
    else {Rect::new(l.list.x,l.list.y+26+n*l.row_h,l.list.w,l.row_h).intersect(l.list)}
}
fn visible_entries(w:&DesktopWindow)->usize{let l=explorer_layout(w);if w.ui_grid{(l.list.w/104).max(1)*(l.list.h.saturating_sub(28)/76).max(1)}else{(l.list.h.saturating_sub(26)/l.row_h).max(1)}}
fn explorer_path(w:&DesktopWindow,idx:usize,out:&mut[u8;PATH_LEN])->Result<usize,FsError>{let l=listing(w);if idx>=l.count{return Err(FsError::NotFound);}let p=join_path(directory(w),entry_name(&l.entries[idx].name),out)?;Ok(p.len())}

#[derive(Clone,Copy)]
enum Action{None,Disabled,SoundButton,NetworkButton,SoundVolume,SoundMute,WallpaperChoice(u8,usize),LanguageChoice(u8,usize),DesktopItem(usize),PerfExport(u8),Start,Task(usize),StartApp(usize),MenuFooter(usize),StartTasks,Title(u8,usize),Drag(u8),Resize(u8,u8),SettingsPage(u8,usize),SettingsRow(u8,usize),ExplorerTool(u8,usize),ExplorerNav(u8,usize),ExplorerEntry(u8,usize),Breadcrumb(u8,usize),EditorTool(u8,usize),Context(usize),Dialog(u8,usize),Body(u8),Clock,Overflow}
#[derive(Clone,Copy)]
struct Hit{rect:Rect,action:Action,cursor:CursorKind}
impl Hit{fn none()->Self{Self{rect:Rect::EMPTY,action:Action::None,cursor:CursorKind::Arrow}}fn button(r:Rect,a:Action)->Self{Self{rect:r,action:a,cursor:CursorKind::Hand}}}
fn dialog_rect(w:&DesktopWindow)->Rect{let b=body(w);let width=(if w.ui_dialog==11{560usize}else if w.ui_dialog==9{480}else{400}).min(b.w.saturating_sub(20));let height=(if w.ui_dialog==11{320usize}else if w.ui_dialog==9{260}else if w.ui_dialog==10{236}else{168}).min(b.h.saturating_sub(16));Rect::new(b.x+b.w.saturating_sub(width)/2,b.y+b.h.saturating_sub(height)/2,width,height)}
fn dialog_button(w:&DesktopWindow,i:usize)->Rect{let d=dialog_rect(w);if matches!(w.ui_dialog,9|11){return Rect::new(d.right().saturating_sub(108),d.bottom().saturating_sub(44),96.min(d.w.saturating_sub(24)),32);}let count=if matches!(w.ui_dialog,6|8){3}else{2};let width=d.w.saturating_sub(24+(count-1)*8)/count;Rect::new(d.x+12+i*(width+8),d.bottom().saturating_sub(44),width,32)}
fn time_field_rect(w:&DesktopWindow,i:usize)->Rect{let d=dialog_rect(w);Rect::new(d.x+22+i*116,d.y+74,100,42)}
fn editor_tool(w:&DesktopWindow,i:usize)->Rect{let f=frame(w);Rect::new(f.x+8+i*88,f.y+64,80,28)}
fn context_rect(shell:&Shell)->Rect{let s=screen();let width=228usize.min(s.w.saturating_sub(16));let height=if shell.desktop.ui_context_owner==0{316}else{284};let bottom=bar_layout(0).bar.y;Rect::new(shell.desktop.context_px.min(s.w.saturating_sub(width+8)),shell.desktop.context_py.min(bottom.saturating_sub(height+8)),width,height)}
fn context_row(r:Rect,i:usize)->Rect{Rect::new(r.x+6,r.y+6+i*30,r.w.saturating_sub(12),28)}
const START_APPS:[App;8]=[App::Explorer,App::Editor,App::Terminal,App::Settings,App::Browser,App::Yoshu,App::Game,App::Other];
fn current_action_hit(shell:&Shell,x:usize,y:usize)->Hit{
    if AUDIO_PROGRESS.load(Ordering::Relaxed)>=85 && audio_panel().contains(x,y){
        return Hit::button(audio_panel(),if audio_track().expand(8).contains(x,y){Action::SoundVolume}else{Action::SoundMute});
    }
    if NET_OPEN.load(Ordering::Relaxed)&&network_panel().contains(x,y){return Hit::button(network_panel(),Action::NetworkButton);}
    if shell.desktop.context_menu {
        let r=context_rect(shell);if r.contains(x,y){let count=if shell.desktop.ui_context_owner==0{if DESKTOP_SELECTED.load(Ordering::Relaxed)!=NOTHING_SELECTED&&DESKTOP_SELECTED.load(Ordering::Relaxed)>0{9}else{10}}else{9};for i in 0..count{let row=context_row(r,i);if row.contains(x,y){return if context_enabled(shell,i){Hit::button(row,Action::Context(i))}else{Hit{rect:Rect::EMPTY,action:Action::Disabled,cursor:CursorKind::Arrow}};}}return Hit{rect:Rect::EMPTY,action:Action::Disabled,cursor:CursorKind::Arrow};}
    }
    let(_e,n)=task_entries(shell);let tb=bar_layout(n);
    if tb.bar.contains(x,y){for i in 0..tb.count{if tb.icons[i].contains(x,y){return Hit::button(tb.icons[i],if i==0{Action::Start}else{Action::Task(i)});}}
        if tb.overflow.contains(x,y){return Hit::button(tb.overflow,Action::Overflow);}
        if tb.network.contains(x,y){return Hit::button(tb.network,Action::NetworkButton);}
        if tb.sound.contains(x,y){return Hit::button(tb.sound,Action::SoundButton);}
        if tb.clock.contains(x,y){return Hit::button(tb.clock,Action::Clock);}return Hit::none();}
    if shell.desktop.start_menu_open {
        let m=menu_rect();if m.contains(x,y){for i in 0..8{let r=start_tile(m,i);if r.bottom()<=m.bottom().saturating_sub(76)&&r.contains(x,y){return Hit::button(r,Action::StartApp(i));}}
            for i in 0..4{let r=start_footer(m,i);if r.contains(x,y){return Hit::button(r,Action::MenuFooter(i));}}
            let r=Rect::new(m.x+12,m.bottom().saturating_sub(78),m.w.saturating_sub(24),22);if r.contains(x,y){return Hit::button(r,Action::StartTasks);}return Hit::none();}
    }
    if let Some(idx)=top_window(shell,x,y){let w=&shell.desktop.windows[idx];let id=w.terminal_id;let f=frame(w);
        if w.ui_dialog!=0 {let count=if matches!(w.ui_dialog,9|11){1}else if matches!(w.ui_dialog,6|8){3}else{2};for i in 0..count{let r=dialog_button(w,i);if r.contains(x,y){let choice=if w.ui_dialog==10{3+i}else{i};return Hit::button(r,Action::Dialog(id,choice));}}if w.ui_dialog==10{for i in 0..3{let r=time_field_rect(w,i);if r.contains(x,y){return Hit::button(r,Action::Dialog(id,10+i));}}}
            return Hit{rect:Rect::EMPTY,action:Action::Body(id),cursor:if dialog_rect(w).contains(x,y){CursorKind::Text}else{CursorKind::Arrow}};}
        for i in 0..3{let r=title_control(w,i);if r.contains(x,y){return Hit::button(r,Action::Title(id,i));}}
        // Resize only on actual edges, not a huge area overlapping document text.
        if !w.maximized {
            let mut edges=0u8;if x<f.x+5{edges|=1;}if x>=f.right().saturating_sub(5){edges|=2;}
            if y<f.y+4{edges|=4;}if y>=f.bottom().saturating_sub(5){edges|=8;}
            if edges!=0 {let shape=match edges{1|2=>CursorKind::ResizeH,4|8=>CursorKind::ResizeV,5|10=>CursorKind::ResizeNWSE,_=>CursorKind::ResizeNESW};return Hit{rect:Rect::EMPTY,action:Action::Resize(id,edges),cursor:shape};}
        }
        if y<f.y+28{return Hit{rect:Rect::EMPTY,action:Action::Drag(id),cursor:CursorKind::Arrow};}
        match w.kind{
            DesktopWindowKind::Settings=>{let l=fw::settings_layout(body(w));if WALLPAPER_DROPDOWN.load(Ordering::Relaxed){if let Some(r)=wallpaper_dropdown_rect(w){if r.contains(x,y){let choice=((y-r.y)/22).min(wallpaper_rows()-1);return Hit::button(Rect::new(r.x,r.y+choice*22,r.w,22),Action::WallpaperChoice(id,choice));}}}if LANG_DROPDOWN.load(Ordering::Relaxed){if let Some(r)=language_dropdown_rect(w){if r.contains(x,y){let choice=((y-r.y)/28).min(2);return Hit::button(Rect::new(r.x,r.y+choice*28,r.w,28),Action::LanguageChoice(id,choice));}}}for i in 0..8{if l.nav[i].contains(x,y){return Hit::button(l.nav[i],Action::SettingsPage(id,i));}}
                let actions=settings_actions(w.ui_page);for row in 0..l.visible_rows{let a=w.ui_scroll+row;if a<actions.len()&&l.rows[row].contains(x,y){return Hit::button(l.rows[row],Action::SettingsRow(id,actions[a]));}}},
            DesktopWindowKind::FilePicker=>{let l=explorer_layout(w);for i in 0..8{if l.toolbar[i].contains(x,y){return Hit::button(l.toolbar[i],Action::ExplorerTool(id,i));}}
                for i in 0..4{let r=explorer_nav(l,i);if r.contains(x,y){return Hit::button(r,Action::ExplorerNav(id,i));}}
                let(crumbs,count)=breadcrumbs(w);for c in &crumbs[..count]{if c.rect.contains(x,y){return Hit::button(c.rect,Action::Breadcrumb(id,c.end));}}
                let list=listing(w);for i in w.ui_scroll..list.count.min(w.ui_scroll+visible_entries(w)){let r=entry_rect(w,l,i);if r.contains(x,y){return Hit::button(r,Action::ExplorerEntry(id,i));}}},
            DesktopWindowKind::Editor=>{for i in 0..3{let r=editor_tool(w,i);if r.contains(x,y){return Hit::button(r,Action::EditorTool(id,i));}}
                if y>=desktop_editor_content_top(w)*16&&y<f.bottom().saturating_sub(16){return Hit{rect:Rect::EMPTY,action:Action::Body(id),cursor:CursorKind::Text};}},
            DesktopWindowKind::Info=>{if w.ui_page==8{let r=performance_export_rect(w);if r.contains(x,y){return Hit::button(r,Action::PerfExport(id));}}},
            DesktopWindowKind::Shell=>{if body(w).contains(x,y){return Hit{rect:Rect::EMPTY,action:Action::Body(id),cursor:CursorKind::Text};}},
            DesktopWindowKind::Browser=>{
                if y/16==w.y+3{for (off,width) in [(0,4),(5,4),(10,8),(19,6),(26,5),(32,6),(39,5),(45,5),(51,10)]{let r=Rect::new((w.x+1+off)*8,(w.y+3)*16,width*8,16);if r.contains(x,y){return Hit::button(r,Action::Body(id));}}}
                if y/16==w.y+5{return Hit{rect:Rect::EMPTY,action:Action::Body(id),cursor:CursorKind::Text};}
            },
            _=>{}
        }
        return Hit{rect:Rect::EMPTY,action:Action::Body(id),cursor:CursorKind::Arrow};
    }
    if fw::DESKTOP_ICONS.load(Ordering::Relaxed){if let Some(i)=desktop_icon_at(x,y){return Hit::button(desktop_icon_rect(i),Action::DesktopItem(i));}}
    Hit::none()
}

// Small built-in vector status icons: no external fonts and no image files.
fn draw_net_icon(r:Rect,color:[u8;3]){
    let x=r.x+6;let y=r.y+10;
    fw::fill(Rect::new(x+8,y+2,3,9),color);
    fw::fill(Rect::new(x,y+10,20,2),color);
    for (dx,dy) in [(0,10),(17,10),(8,0)]{
        fw::rounded(Rect::new(x+dx,y+dy,6,6),3,color,None);
    }
}
fn draw_speaker_icon(r:Rect,color:[u8;3],muted:bool){
    let x=r.x+5;let y=r.y+12;
    fw::fill(Rect::new(x,y+4,6,8),color);
    for i in 0..15usize{
        let wide=if i<7 {7-i} else {i-7};
        fw::fill(Rect::new(x+6+wide/3,y+i,3,1),color);
    }
    if muted{
        for i in 0..11{fw::fill(Rect::new(x+18+i/2,y+2+i,2,2),color);}
    }else{
        fw::fill(Rect::new(x+17,y+3,2,12),color);
        fw::fill(Rect::new(x+21,y+5,2,8),color);
    }
}
pub(super) fn fluent_draw_taskbar(shell:&Shell){
    let (entries,n)=task_entries(shell);let t=bar_layout(n);let p=fw::palette();
    if !console::clip_intersects(t.bar.x,t.bar.y,t.bar.w,t.bar.h){return;}
    // Opaque full-width base restores every status/icon pixel, including the
    // bottom partial text row. No wallpaper corner cutting or stale dock cache.
    fw::fill(t.bar,p.dock);fw::fill(Rect::new(0,t.bar.y,t.bar.w,1),p.border);
    for i in 0..t.count {
        let e=entries[i];let r=t.icons[i];
        if e.start {let(a,down)=fw::state(r);if a>0||down||shell.desktop.start_menu_open{fw::rounded(r,7,if down{p.pressed}else{fw::mix(p.dock,p.hover,a.max(if shell.desktop.start_menu_open{180}else{0}))},None);}fw::logo(r);}
        else {
            let active=window_index(shell,e.id).map(|idx|shell.desktop.active==Some(idx)&&!shell.desktop.windows[idx].minimized).unwrap_or(false);
            if e.app==App::Yoshu{fw::rounded(r,7,if active{p.hover}else{p.dock},None);yoshu_ball(r.inset(9),false);}else{fw::icon_button(r,app_icon(e.app),active);}
            if e.id!=0 {fw::fill(Rect::new(r.x+8,t.bar.bottom().saturating_sub(3),r.w.saturating_sub(16),2),if active{p.accent}else{p.muted});}
        }
    }
    if t.overflow.area()>0 {fw::icon_button(t.overflow,Icon::More,false);}
    let mut time=*b"--:--";if let Some((h,m))=rtc_time_mez(){time=[b'0'+h/10,b'0'+h%10,b':',b'0'+m/10,b'0'+m%10];}
    let value=core::str::from_utf8(&time).unwrap_or("--:--");
    let clock_width=console::gfx_proportional_text_width(value);
    let date=fw::DATE.load(Ordering::Relaxed);
    let y=t.bar.y+if date{5}else{(t.bar.h.saturating_sub(16))/2};
    fw::text(Rect::new(t.clock.right().saturating_sub(clock_width+2),y,clock_width+2,18),value,p.text);
    if date {let mut d=TextBuf::<16>::new();if let Some((day,month,year))=rtc_date_mez(){let _=write!(d,"{:02}.{:02}.{:04}",day,month,year);}else{let _=d.write_str("--.--.----");}
        let w=console::gfx_proportional_text_width(d.as_str());fw::text(Rect::new(t.clock.right().saturating_sub(w+2),t.bar.y+21,w+2,17),d.as_str(),p.muted);
    }
    // Status icons use read-only hardware state; never trigger a rescan while drawing.
    let (detected,_,link_up)=crate::ntwdrv::taskbar_link_snapshot();
    let net_color=if !detected{p.danger}else if !link_up{p.muted}else{[78,198,132]};
    fw::rounded(t.network,6,if NET_OPEN.load(Ordering::Relaxed){p.hover}else{p.dock},None);
    draw_net_icon(t.network,net_color);
    let vol=crate::snddrv::volume();
    fw::rounded(t.sound,6,if AUDIO_OPEN.load(Ordering::Relaxed){p.hover}else{p.dock},None);
    draw_speaker_icon(t.sound,p.text,vol==0);
    if t.battery.area()>0 {
        let mut label=TextBuf::<12>::new();let v=UI_BATTERY_PERCENT.load(Ordering::Relaxed);if v<=100{let _=write!(label,"{}%{}",v,if UI_BATTERY_CHARGING.load(Ordering::Relaxed){" +"}else{""});}else{let _=label.write_str(tr("Akku --","Battery --"));}
        fw::centered(t.battery,label.as_str(),p.muted);
    }
}

pub(super) fn fluent_draw_start(shell:&Shell){
    if !shell.desktop.start_menu_open{return;}let m=menu_rect();if !console::clip_intersects(m.x,m.y,m.w,m.h){return;}
    let p=fw::palette();console::gfx_soft_shadow(m.x,m.y,m.w,m.h,12);fw::rounded(m,4,p.surface,Some(p.border));
    fw::logo(Rect::new(m.x+16,m.y+12,32,32));fw::label(Rect::new(m.x+60,m.y+10,m.w-76,22),"KosmOS");
    fw::muted(Rect::new(m.x+60,m.y+30,m.w-76,18),if shell.desktop.ui_start_tasks{tr("Geoeffnete Fenster","Open windows")}else{"FluentWave"});
    let(order,count)=desktop_taskbar_order(shell);
    for i in 0..8 {let r=start_tile(m,i);if r.bottom()>m.bottom().saturating_sub(76){continue;}
        let app=if shell.desktop.ui_start_tasks {if i>=count{continue;}if shell.desktop.windows[order[i]].kind==DesktopWindowKind::Info&&shell.desktop.windows[order[i]].ui_page==9{App::Yoshu}else{app_for(shell.desktop.windows[order[i]].kind)}}else{START_APPS[i]};
        let(a,down)=fw::state(r);if a>0||down{fw::rounded(r,3,if down{p.pressed}else{fw::mix(p.surface,p.hover,a)},None);}if app==App::Yoshu{yoshu_ball(Rect::new(r.x+8,r.y+6,28,28),false);}else{fw::icon(Rect::new(r.x+8,r.y+6,28,28),app_icon(app));}
        let label=app_label(app);
        fw::text(Rect::new(r.x+44,r.y,r.w.saturating_sub(52),r.h),label,p.text);
    }
    let switch=Rect::new(m.x+12,m.bottom().saturating_sub(78),m.w.saturating_sub(24),22);
    fw::button(switch,if shell.desktop.ui_start_tasks{tr("< Angeheftet","< Pinned")}else{tr("Alle Fenster >","All windows >")},false);
    for i in 0..4 {fw::button(start_footer(m,i),match i{0=>if DESKTOP_BLACK_GUI.load(Ordering::Relaxed){tr("Hell","Light")}else{tr("Dunkel","Dark")},1=>tr("Energie sparen","Power save"),2=>tr("Neustart","Restart"),_=>tr("Ausschalten","Shut down")},false);}
}

static WALLPAPER_PAGE:AtomicUsize=AtomicUsize::new(0);
const ADDON_PAGE_SIZE:usize=4;
fn wallpaper_rows()->usize{let n=crate::wallpaper_store::installed_count();let page=WALLPAPER_PAGE.load(Ordering::Relaxed).min(n.saturating_sub(1)/ADDON_PAGE_SIZE);4+n.saturating_sub(page*ADDON_PAGE_SIZE).min(ADDON_PAGE_SIZE)+if n>ADDON_PAGE_SIZE{2}else{0}}
static LANG_DROPDOWN: AtomicBool = AtomicBool::new(false);
fn wallpaper_dropdown_rect(win:&DesktopWindow)->Option<Rect>{
    if win.ui_page!=1{return None;}
    let l=fw::settings_layout(body(win));
    let row=settings_actions(1).iter().position(|&a|a==27)?;
    if row<win.ui_scroll||row-win.ui_scroll>=l.visible_rows{return None;}
    let r=l.rows[row-win.ui_scroll];
    let h=22*wallpaper_rows();let y=if r.bottom().saturating_add(h)<=body(win).bottom(){r.bottom().saturating_sub(2)}else{r.y.saturating_sub(h).max(body(win).y)};
    Some(Rect::new(r.x+8,y,r.w.saturating_sub(16),h))
}
const SETTINGS_DE:[&str;8]=["System","Design","Taskleiste","Maus","Tastatur","Energie","Speicher","Info"];
const SETTINGS_EN:[&str;8]=["System","Design","Taskbar","Mouse","Keyboard","Power","Storage","About"];
fn language_dropdown_rect(win:&DesktopWindow)->Option<Rect> {
    if win.ui_page!=0 || win.ui_scroll>4 { return None; }
    let l=fw::settings_layout(body(win));
    let items=settings_actions(0);
    let row=items.iter().position(|&a|a==0)?;
    if row < win.ui_scroll { return None; }
    let local=row-win.ui_scroll;
    if local>=l.visible_rows { return None; }
    let r=l.rows[local];
    Some(Rect::new(r.x+8,r.bottom().saturating_sub(2),r.w.saturating_sub(16),84))
}
fn settings_actions(page:usize)->&'static[usize]{match page{0=>&[0,28,112,113,115,13,114,110,100,1,9,2],1=>&[111,4,5,27,122,20,29,26,121],2=>&[21,22,23,24,25],3=>&[6],4=>&[3,10],5=>&[7,8,13,14],6=>&[101,100],_=>&[100,10,11,116,117,118,119,120]}}
pub(super) fn fluent_update_invalidate(shell:&Shell){
    for w in &shell.desktop.windows{
        if !w.open||w.minimized{continue;}if w.kind==DesktopWindowKind::Info&&w.ui_page==13{fw::invalidate(body(w));continue;}if w.kind!=DesktopWindowKind::Settings||w.ui_page!=0{continue;}
        let layout=fw::settings_layout(body(w));
        for(index,action)in settings_actions(0).iter().enumerate(){
            if matches!(*action,112|113)&&index>=w.ui_scroll&&index-w.ui_scroll<layout.visible_rows{fw::invalidate(layout.rows[index-w.ui_scroll]);}
        }
    }
}
fn setting_title(a:usize)->&'static str{match a{122=>tr("Wallpaper Add-ons","Wallpaper Add-ons"),121=>tr("Humorvolle Store-Werbung","Humorous store ads"),111=>"FluentWave",112=>tr("Auf Updates prüfen","Check for updates"),113=>tr("Update herunterladen","Download update"),114=>"Tic-Tac-Toe",115=>tr("Update-Anleitung","Update instructions"),28=>tr("Uhrzeit einstellen", "Set time"),30=>"",31=>"",110=>tr("Performance Monitor","Performance Monitor"),0=>tr("Sprache","Language"),1=>tr("Start in Shell-Modus","Start in shell mode"),2=>tr("Erweiterte Berechtigung","Extended permissions"),3=>tr("Schrift","Typography"),4=>tr("Dunkles Design","Dark appearance"),5=>tr("Wallpaper-Akzent","Wallpaper accent"),6=>tr("Primäre Taste rechts","Right primary button"),7=>tr("Akku unter 3%: ausschalten","Battery below 3%: shut down"),8=>tr("Akku bis 25%: Strom sparen","Battery at 25%: power saving"),9=>tr("CPU- und RAM-Schutz","CPU and RAM protection"),10=>tr("Terminal öffnen","Open Terminal"),11=>tr("EDT öffnen","Open EDT"),13=>tr("Neu starten","Restart"),14=>tr("Herunterfahren","Shut down"),20=>tr("Animationen","Animations"),29=>tr("Fensteranimation: Tempo","Window reveal speed"),21=>tr("Datum in der Taskleiste","Date in taskbar"),22=>tr("Kompakte Taskleiste","Compact taskbar"),23=>tr("Dateien auf dem Desktop","Files on desktop"),24=>tr("Fenster am Rand einrasten","Snap windows at edges"),25=>tr("Systemklänge","System sounds"),26=>tr("Desktop-Startanimation","Desktop startup animation"),27=>tr("Hintergrundbild","Wallpaper"),100=>tr("Systeminformationen","System information"),101=>tr("Explorer öffnen","Open Explorer"),116=>"Mystic Mountain",117=>"Rho Ophiuchi",118=>tr("Pferdekopfnebel","Horsehead Nebula"),119=>tr("Möwe","Gull"),120=>"ColorWave / Saturn",_=>""}}
fn setting_description(a:usize)->&'static str{match a{122=>tr("Installierte und weitere Wallpaper","Installed and additional wallpapers"),121=>tr("Werbeparodie ein- oder ausschalten","Toggle free purchase parody"),111=>if fw::ORIGINAL.load(Ordering::Relaxed){"FluentWave (Original)"}else{"FluentWave (Breeze)"},112=>crate::updater::status(),113=>crate::updater::status(),114=>tr("Zu zweit oder gegen KI","Two players or AI"),115=>tr("So installierst du das geladene Update","How to install the downloaded update"),28=>tr("Stunden, Minuten und Sekunden eingeben","Enter hours, minutes and seconds"),30=>tr("Eine Stunde von der Hardwareclock abziehen","Subtract one hour from hardware clock"),31=>tr("Eine Stunde zur Hardwareclock addieren","Add one hour to hardware clock"),110=>tr("RAM, CPU-MHz und Temperatur","RAM, CPU MHz and temperature"),0=>if LANG_TS.load(Ordering::Relaxed){"Taushiro / TS (experimental)"}else if LANG_US.load(Ordering::Relaxed){"English / US"}else{"Deutsch / DE"},1=>tr("Alternativ den Desktop direkt starten","Alternatively start directly in desktop"),2=>tr("Bestehende Perms-Einstellung","Existing permissions setting"),3=>tr("Unveraendert aus .075; Konsole separat","Unchanged from .075; console separate"),4=>tr("Apps, Taskleiste und ColorWave","Apps, taskbar and ColorWave"),5=>tr("Blaue Akzente passend zu ColorWave","Blue accents matching ColorWave"),6=>tr("Keine Änderung am HID-Treiber","Does not alter the HID driver"),7|8=>tr("Vorhandene Akku-Schutzregeln","Existing battery protection rules"),9=>tr("Vorhandene Schutzfunktionen","Existing protection functions"),20=>tr("Fenster-Reveal und Hover; AUS = sofort","Window reveal and hover; OFF = instant"),29=>match animation_speed_ms(){100=>"Schnell: 100 ms",300=>"Langsam: 300 ms",_=>"Normal: 180 ms"},21=>tr("Uhrzeit bleibt immer voll sichtbar","Clock always remains fully visible"),22=>tr("40 statt 48 Pixel Hoehe","40 instead of 48 pixels tall"),23=>tr("Dateiansicht auf dem Wallpaper","Show file view over wallpaper"),24=>tr("Linker/rechter Rand oder oben","Left/right edge or top edge"),25=>tr("PC-Speaker, Lautstärke rechts unten","PC speaker, volume in taskbar"),27=>match crate::console::WALLPAPER_CHOICE.load(Ordering::Relaxed){1=>tr("Möwe","Gull"),2=>"Saturn-Hexagon",3=>"Mystic Mountain",v if v>=crate::wallpaper::ADDON_BASE=>"Wallpaper Add-on",_=>tr("FluentWave (automatisch)","FluentWave (automatic)")},26=>match INTRO_SECONDS.load(Ordering::Relaxed){0=>tr("Aus - klicken für 1 s","Off - click for 1 s"),1=>tr("1 Sekunde - klicken für 2","1 second - click for 2"),2=>tr("2 Sekunden - klicken für 3","2 seconds - click for 3"),3=>tr("3 Sekunden - klicken für 4","3 seconds - click for 4"),4=>tr("4 Sekunden - klicken für 5","4 seconds - click for 5"),_=>tr("5 Sekunden - klicken zum Abschalten","5 seconds - click to disable")},116=>"NASA / ESA / STScI - CC BY 4.0",117=>"NASA / ESA / CSA / STScI - CC BY 4.0",118=>"ESA / Euclid / NASA - CC BY-SA 3.0 IGO",119=>"Lee Karney / USFWS - Public Domain",120=>"/SYSTEM/credits.txt",_=>tr("Öffnen / ausführen","Open / run")}}
fn setting_value(shell:&Shell,a:usize)->Option<bool>{match a{121=>Some(crate::wallpaper_store::humor()),1=>Some(SETTINGS_START_SHELL.load(Ordering::Relaxed)),2=>Some(shell.perms_inf),4=>Some(DESKTOP_BLACK_GUI.load(Ordering::Relaxed)),5=>Some(wallpaper_accent_enabled()),6=>Some(PRIMARY_MOUSE_RIGHT.load(Ordering::Relaxed)),7=>Some(crate::batteryhandle::critical_shutdown_enabled()),8=>Some(crate::batteryhandle::power_save_threshold_enabled()),9=>Some(protect::cpu_enabled()||protect::ram_enabled()),20=>Some(fw::MOTION.load(Ordering::Relaxed)),21=>Some(fw::DATE.load(Ordering::Relaxed)),22=>Some(fw::COMPACT_BAR.load(Ordering::Relaxed)),23=>Some(fw::DESKTOP_ICONS.load(Ordering::Relaxed)),24=>Some(fw::SNAP.load(Ordering::Relaxed)),25=>Some(crate::snddrv::volume()>0),_=>None}}

pub(super) fn fluent_draw_settings(win:&DesktopWindow,perms_inf:bool){
    let b=body(win);let l=fw::settings_layout(b);let p=fw::palette();
    fw::fill(l.sidebar,p.sidebar);fw::label(Rect::new(l.sidebar.x+12,l.sidebar.y+6,l.sidebar.w.saturating_sub(24),26),tr("Einstellungen","Settings"));
    for i in 0..8 {fw::sidebar_item(l.nav[i],tr(SETTINGS_DE[i],SETTINGS_EN[i]),win.ui_page==i);}
    let page=win.ui_page.min(7);
    fw::label(Rect::new(l.main.x,l.main.y+4,l.main.w,26),tr(SETTINGS_DE[page],SETTINGS_EN[page]));
    let mut details=TextBuf::<120>::new();
    match page {
        0=>{let cores=cpuhandle::logical_core_count();let ram=crate::ramhandle::total_bytes().unwrap_or(0)/(1024*1024);let _=write!(details,"x86_64  /  {} Kerne  /  {} MiB RAM",cores,ram);},
        1=>{let _=details.write_str("ColorWave  /  FluentWave 5.0");},
        2=>{let _=details.write_str(tr("Start, Apps und Uhr in einer ruhigen Leiste","Start, apps and clock in one clean panel"));},
        3=>{let _=details.write_str(tr("Cursor wechseln automatisch mit dem Kontext","Cursors change automatically with context"));},
        4=>{let _=details.write_str("F2 Screenshot  /  Shift+F2 Rename  /  Strg+C, X, V");},
        5=>{let _=details.write_str(if power_save_mode_active(){tr("Stromsparmodus aktiv","Power saving active")}else{tr("Normalbetrieb","Normal operation")});},
        6=>{let _=write!(details,"{}",storage::active_drive_name());},
        _=>{let _=details.write_str("KosmOS 9.2.5  /  FluentWave Ultimate");},
    }
    fw::muted(Rect::new(l.main.x,l.main.y+30,l.main.w,20),details.as_str());
    let actions=settings_actions(page);
    for row in 0..l.visible_rows {
        let i=win.ui_scroll+row;if i>=actions.len(){break;}let action=actions[i];
        // Avoid taking SHELL while already rendering under its lock.
        let value=match action{2=>Some(perms_inf),_=>setting_value_without_shell(action)};
        let mut update_label=TextBuf::<100>::new();
        let description=if action==112&&crate::updater::available_version()>0{let v=crate::updater::available_version();let _=write!(update_label,"{} / {}.{}.{}",crate::updater::status(),v>>24,(v>>16)&255,v&65535);update_label.as_str()}else{setting_description(action)};
        fw::setting_row(l.rows[row],setting_title(action),description,value);
        if action==113{let q=crate::updater::progress();if q>0{let r=l.rows[row];fw::fill(Rect::new(r.x+12,r.bottom()-3,r.w.saturating_sub(24)*q/1000,2),p.accent);}}

    }
    if page==6 && actions.len()<l.visible_rows {
        let row=l.rows[actions.len()];let mut info=TextBuf::<80>::new();
        match SETTINGS_USED_BYTES.load(Ordering::Relaxed){used if used!=u64::MAX=>{let _=write!(info,"{} / {} MiB",used/(1024*1024),storage::CONFIGURED_STORAGE_BYTES/(1024*1024));},_=>{let _=info.write_str(tr("Dateisystem nicht bereit","File system not ready"));}}
        fw::card(row);fw::label(row.inset(10),info.as_str());
    }
    let footer=Rect::new(l.main.x,b.bottom().saturating_sub(22),l.main.w,20);
    fw::muted(footer,if win.editor_status_len>0{status_text(win)}else{tr("Änderungen werden nach Moeglichkeit gespeichert","Changes are saved when storage is available")});
    if WALLPAPER_DROPDOWN.load(Ordering::Relaxed){if let Some(r)=wallpaper_dropdown_rect(win){
        console::gfx_soft_shadow(r.x,r.y,r.w,r.h,6);
        fw::rounded(r,7,p.surface,Some(p.border));
        for (idx,label) in [tr("FluentWave (Dark/Light)","FluentWave (Dark/Light)"),tr("Möwe","Gull"),"Saturn-Hexagon","Mystic Mountain"].iter().enumerate(){
            let item=Rect::new(r.x+4,r.y+idx*22,r.w.saturating_sub(8),21);
            fw::sidebar_item(item,label,crate::console::WALLPAPER_CHOICE.load(Ordering::Relaxed)==idx);
        }
        let n=crate::wallpaper_store::installed_count();let page=WALLPAPER_PAGE.load(Ordering::Relaxed).min(n.saturating_sub(1)/ADDON_PAGE_SIZE);let count=n.saturating_sub(page*ADDON_PAGE_SIZE).min(ADDON_PAGE_SIZE);
        for i in 0..count{crate::wallpaper_store::installed_at(page*ADDON_PAGE_SIZE+i,|id,name|{fw::sidebar_item(Rect::new(r.x+4,r.y+(4+i)*22,r.w.saturating_sub(8),21),name,crate::console::WALLPAPER_CHOICE.load(Ordering::Relaxed)==crate::wallpaper::ADDON_BASE+id);});}
        if n>ADDON_PAGE_SIZE{for(i,label)in [tr("< Zurueck","< Previous"),tr("Weiter >","Next >")].iter().enumerate(){fw::sidebar_item(Rect::new(r.x+4,r.y+(4+count+i)*22,r.w.saturating_sub(8),21),label,false);}}
    }}
    if LANG_DROPDOWN.load(Ordering::Relaxed){if let Some(r)=language_dropdown_rect(win){
        console::gfx_soft_shadow(r.x,r.y,r.w,r.h,8);
        fw::rounded(r,6,p.surface,Some(p.border));
        for (idx,name) in ["Deutsch / DE","English / US","Taushiro / TS (experimental)"].iter().enumerate(){
            let item=Rect::new(r.x+4,r.y+idx*28,r.w.saturating_sub(8),27);
            fw::sidebar_item(item,name,match idx{0=>!LANG_TS.load(Ordering::Relaxed)&&!LANG_US.load(Ordering::Relaxed),1=>LANG_US.load(Ordering::Relaxed),_=>LANG_TS.load(Ordering::Relaxed)});
        }
    }}
}
fn setting_value_without_shell(a:usize)->Option<bool>{match a{121=>Some(crate::wallpaper_store::humor()),1=>Some(SETTINGS_START_SHELL.load(Ordering::Relaxed)),4=>Some(DESKTOP_BLACK_GUI.load(Ordering::Relaxed)),5=>Some(wallpaper_accent_enabled()),6=>Some(PRIMARY_MOUSE_RIGHT.load(Ordering::Relaxed)),7=>Some(crate::batteryhandle::critical_shutdown_enabled()),8=>Some(crate::batteryhandle::power_save_threshold_enabled()),9=>Some(protect::cpu_enabled()||protect::ram_enabled()),20=>Some(fw::MOTION.load(Ordering::Relaxed)),21=>Some(fw::DATE.load(Ordering::Relaxed)),22=>Some(fw::COMPACT_BAR.load(Ordering::Relaxed)),23=>Some(fw::DESKTOP_ICONS.load(Ordering::Relaxed)),24=>Some(fw::SNAP.load(Ordering::Relaxed)),25=>Some(crate::snddrv::volume()>0),_=>None}}

pub(super) fn fluent_draw_explorer(win:&DesktopWindow){
    let l=explorer_layout(win);let p=fw::palette();
    let tools=[Icon::Back,Icon::Home,Icon::Folder,Icon::File,Icon::Copy,Icon::Paste,Icon::Cut,Icon::More];
    for i in 0..tools.len(){let (a,down)=fw::state(l.toolbar[i]);if a>0||down{fw::rounded(l.toolbar[i],3,if down{p.pressed}else{fw::mix(p.surface,p.hover,a)},Some(p.border));}fw::icon(l.toolbar[i].inset(2),if crate::fluent_recycle::is_trash(directory(win))&&i==4{Icon::Back}else if crate::fluent_recycle::is_trash(directory(win))&&i==6{Icon::Trash}else{tools[i]});}
    fw::fill(l.list,p.card);
    fw::rounded(l.breadcrumb,3,p.card,Some(p.border));
    let(crumbs,count)=breadcrumbs(win);let path=directory(win);
    for (i,c) in crumbs[..count].iter().enumerate(){let(a,down)=fw::state(c.rect);if a>0||down{fw::rounded(c.rect,4,if down{p.pressed}else{fw::mix(p.sidebar,p.hover,a)},None);}fw::text(c.rect.inset(3),&path[c.start..c.end],p.text);if i+1<count{fw::muted(Rect::new(c.rect.right(),c.rect.y,8,c.rect.h),">");}}

    fw::fill(l.nav,p.sidebar);fw::fill(Rect::new(l.nav.right(),l.nav.y,1,l.nav.h),p.border);
    for(i,s)in[tr("Start","Home"),"/games","/SYSTEM",tr("Aktualisieren","Refresh")].iter().enumerate(){fw::sidebar_item(explorer_nav(l,i),s,false);}
    if console::clip_intersects(l.list.x,l.list.y,l.list.w,l.list.h){
        let data=listing(win);
        fw::muted(Rect::new(l.list.x+8,l.list.y,l.list.w,22),tr("Name","Name"));
        if let Some(err)=data.error{fw::muted(Rect::new(l.list.x+8,l.list.y+36,l.list.w.saturating_sub(16),40),desktop_fs_error(err));}
        else if data.count==0{fw::muted(Rect::new(l.list.x+8,l.list.y+36,l.list.w.saturating_sub(16),40),tr("Dieser Ordner ist leer","This folder is empty"));}
        else {
            for idx in win.ui_scroll..data.count.min(win.ui_scroll+visible_entries(win)){
                let r=entry_rect(win,l,idx);if r.h<20{continue;}let entry=data.entries[idx];let name=entry_name(&entry.name);
                let _=name;
                file_tile(r,entry,file_display_name(&data,idx),win.ui_selected==idx,win.ui_grid,false);
            }
        }
    }
    if win.editor_status_len>0{fw::muted(l.status,status_text(win));}
    else{let list=listing(win);let mut msg=TextBuf::<80>::new();let _=write!(msg,"{} {}  /  {}",list.count,tr("Einträge","items"),tr("Doppelklick oeffnet - Shift+F2 benennt um - F2 Screenshot","Double-click opens - Shift+F2 renames - F2 screenshot"));fw::muted(l.status,msg.as_str());}
}

fn context_enabled(shell:&Shell,choice:usize)->bool{
    if shell.desktop.ui_context_owner==0{
        let selected=DESKTOP_SELECTED.load(Ordering::Relaxed);
        if selected!=NOTHING_SELECTED && selected>0{return choice!=4||shell.desktop.clipboard_path_len>0;}
        return choice!=3||shell.desktop.clipboard_path_len>0;
    }
    let Some(i)=window_index(shell,shell.desktop.ui_context_owner)else{return false;};
    let w=&shell.desktop.windows[i];
    if matches!(choice,0|1|2|3|7){return w.ui_selected<listing(w).count;}
    choice!=4||shell.desktop.clipboard_path_len>0
}
fn fluent_draw_context(shell:&Shell){
    if !shell.desktop.context_menu{return;}let r=context_rect(shell);let p=fw::palette();console::gfx_soft_shadow(r.x,r.y,r.w,r.h,9);fw::rounded(r,3,p.surface,Some(p.border));
    let full=["Öffnen","Umbenennen","Kopieren","Ausschneiden","Einfügen","Neue Datei","Neuer Ordner","Loeschen","Abbrechen"];
    let full_en=["Open","Rename","Copy","Cut","Paste","New file","New folder","Delete","Cancel"];
    let root=["Explorer öffnen","Neue Datei","Neuer Ordner","Einfügen","Einstellungen","Papierkorb","Leistung","Aktualisieren","Hell / Dunkel","Abbrechen"];
    let root_en=["Open Explorer","New file","New folder","Paste","Settings","Recycle Bin","Performance","Refresh","Light / Dark","Cancel"];
    let selected=DESKTOP_SELECTED.load(Ordering::Relaxed);
    let selected_root=shell.desktop.ui_context_owner==0&&selected!=NOTHING_SELECTED&&selected>0;
    let count=if shell.desktop.ui_context_owner==0{if selected_root{full.len()}else{root.len()}}else{full.len()};
    for i in 0..count{let row=context_row(r,i);let label=if shell.desktop.ui_context_owner==0&&!selected_root{tr(root[i],root_en[i])}else{tr(full[i],full_en[i])};if context_enabled(shell,i){fw::sidebar_item(row,label,false);}else{fw::text(Rect::new(row.x+12,row.y,row.w.saturating_sub(20),row.h),label,fw::mix(p.surface,p.muted,160));}}
}
fn draw_dialog_input(win:&DesktopWindow,r:Rect){
    let p=fw::palette();fw::rounded(r,5,p.card,Some(p.accent));let area=r.inset(7);
    let value=core::str::from_utf8(&win.input[..win.input_len.min(DESKTOP_INPUT_CAP)]).unwrap_or("");
    let mut cursor=win.cursor.min(value.len());while cursor>0&&!value.is_char_boundary(cursor){cursor-=1;}
    let mut start=0usize;
    while start<cursor&&console::gfx_proportional_text_width(&value[start..cursor])+3>area.w{start+=value[start..].chars().next().map(char::len_utf8).unwrap_or(1);}
    if win.ui_input_all{fw::rounded(r.inset(4),3,fw::mix(p.card,p.accent,80),None);}
    console::with_clip_pixels(area.x,area.y,area.w,area.h,||{
        console::gfx_draw_proportional_text_rgb(area.x,area.y,&value[start..],p.text[0],p.text[1],p.text[2]);
        let caret=console::gfx_proportional_text_width(&value[start..cursor]);fw::fill(Rect::new(area.x+caret,area.y,1,16),p.text);
    });
}
fn fluent_draw_dialog(w:&DesktopWindow){
    if w.ui_dialog==0{return;}let d=dialog_rect(w);let p=fw::palette();console::gfx_soft_shadow(d.x,d.y,d.w,d.h,10);fw::rounded(d,4,p.surface,Some(p.border));
    if w.ui_dialog==11{
        fw::label(Rect::new(d.x+14,d.y+10,d.w.saturating_sub(28),26),tr("KosmOS aktualisieren","Update KosmOS"));
        let lines=if LANG_US.load(Ordering::Relaxed){["Check for updates and download.","After a successful FileUpdate: simply restart.","Incompatible layout: back up and install from USB."]}else{["Nach Updates suchen und herunterladen.","Nach erfolgreichem FileUpdate: Einfach neu starten.","Bei inkompatiblem Layout: sichern und per USB installieren."]};
        for (i,line) in lines.iter().enumerate(){fw::muted(Rect::new(d.x+14,d.y+47+i*29,d.w.saturating_sub(28),24),line);}
        fw::button(dialog_button(w,0),"OK",true);return;
    }
    if w.ui_dialog==9{
        fw::label(Rect::new(d.x+12,d.y+10,d.w.saturating_sub(24),26),tr("Diese Seite meldet","This page says"));
        let mut bytes=[0u8;256];let n=crate::kosmjs::last_alert_copy(&mut bytes);
        let message=core::str::from_utf8(&bytes[..n]).unwrap_or("?");
        let mut line=TextBuf::<256>::new();let mut y=d.y+43;
        for ch in message.chars(){
            let mut utf=[0u8;4];let encoded=ch.encode_utf8(&mut utf);
            if ch=='\n'||console::gfx_proportional_text_width(line.as_str())+console::gfx_proportional_text_width(encoded)>d.w.saturating_sub(28){
                fw::text(Rect::new(d.x+12,y,d.w.saturating_sub(24),19),line.as_str(),p.text);line=TextBuf::new();y+=20;
                if y+19>d.bottom().saturating_sub(48){break;}
            }
            if ch!='\n'{let _=line.write_str(encoded);}
        }
        if y+19<=d.bottom().saturating_sub(48){fw::text(Rect::new(d.x+12,y,d.w.saturating_sub(24),19),line.as_str(),p.text);}
        fw::button(dialog_button(w,0),"OK",true);return;
    }
    if w.ui_dialog==10{
        fw::label(Rect::new(d.x+16,d.y+10,d.w.saturating_sub(32),26),tr("Manuelle Uhrzeit","Manual time"));
        fw::muted(Rect::new(d.x+16,d.y+40,d.w.saturating_sub(32),20),tr("Zeitfelder bearbeiten: HH-MM-SS","Edit time fields: HH-MM-SS"));
        let value=&w.input[..w.input_len.min(8)];
        for i in 0..3{let r=time_field_rect(w,i);let selected=if w.cursor<2{0}else if w.cursor<5{1}else{2};fw::rounded(r,6,p.card,Some(if selected==i{p.accent}else{p.border}));let a=i*3;let b=(a+2).min(value.len());let text=core::str::from_utf8(value.get(a..b).unwrap_or(b"--")).unwrap_or("--");fw::centered(r,text,p.text);}
        fw::button(dialog_button(w,0),tr("Übernehmen","Apply"),true);fw::button(dialog_button(w,1),tr("Abbrechen","Cancel"),false);return;
    }
    let title=match w.ui_dialog{7=>tr("Papierkorb wirklich leeren?","Empty Recycle Bin?"),8=>tr("Skript öffnen","Open script"),1=>tr("Umbenennen","Rename"),2=>tr("Neuer Ordner","New folder"),3=>tr("Neue Datei","New file"),4=>tr("Wirklich loeschen?","Delete this item?"),5=>tr("Speichern unter","Save as"),6=>tr("Änderungen speichern?","Save changes?"),_=>tr("Bestätigen","Confirm")};
    fw::label(Rect::new(d.x+12,d.y+10,d.w.saturating_sub(24),26),title);
    if matches!(w.ui_dialog,1|2|3|5){
        let input=Rect::new(d.x+12,d.y+46,d.w.saturating_sub(24),32);draw_dialog_input(w,input);
    }else{fw::muted(Rect::new(d.x+12,d.y+44,d.w.saturating_sub(24),24),if w.ui_dialog==6{tr("Ungespeicherter Text bleibt bis zur Auswahl erhalten.","Unsaved text is kept until you choose.")}else if w.ui_dialog==8{tr("Bearbeiten oder ausführen?","Edit or run?")}else if w.ui_dialog==7{tr("Alle Papierkorb-Dateien endgültig löschen?","Permanently delete all recycled files?")}else{tr("Diese Aktion entfernt die Datei bzw. den Ordner.","This action removes the file or folder.")});}
    if w.editor_status_len>0{fw::muted(Rect::new(d.x+12,d.y+82,d.w.saturating_sub(24),20),status_text(w));}
    if w.ui_dialog==6 {for(i,text)in[tr("Speichern","Save"),tr("Verwerfen","Discard"),tr("Abbrechen","Cancel")].iter().enumerate(){fw::button(dialog_button(w,i),text,i==0);}}
    else if w.ui_dialog==8 {for(i,text)in[tr("Bearbeiten","Edit"),tr("Ausführen","Run"),tr("Abbrechen","Cancel")].iter().enumerate(){fw::button(dialog_button(w,i),text,i==0);}}
    else {fw::button(dialog_button(w,0),if matches!(w.ui_dialog,4|7){tr("Löschen","Delete")}else{tr("Bestätigen","Confirm")},true);fw::button(dialog_button(w,1),tr("Abbrechen","Cancel"),false);}
}

// Desktop status widget: view-only, built from the same measurements as the
// Performance Monitor. Paint underneath ordinary windows, never over controls.
fn fluent_draw_desktop_status_widget(){
    let s=screen();if s.w<680 || s.h<390{return;}
    let p=fw::palette();let w=260usize;let h=187usize;
    let r=Rect::new(s.w.saturating_sub(w+18),20,w,h);
    if !console::clip_intersects(r.x,r.y,r.w,r.h){return;}
    console::gfx_soft_shadow(r.x,r.y,r.w,r.h,8);
    fw::rounded(r,12,p.surface,Some(p.border));
    fw::label(Rect::new(r.x+14,r.y+10,w-28,22),tr("Systemstatus","System status"));
    let reserved=MON_RAM_RESERVED.load(Ordering::Relaxed)/1048576;
    let peak=MON_RAM_PEAK.load(Ordering::Relaxed)/1048576;
    let mhz=MON_CPU_MHZ.load(Ordering::Relaxed);
    let temp=MON_TEMPERATURE.load(Ordering::Relaxed);
    for i in 0..4 {
        let row=Rect::new(r.x+12+(i%2)*120,r.y+43+(i/2)*50,114,45);
        fw::rounded(row,7,p.card,Some(p.border));
        let label=match i {0=>"RAM",1=>"Peak",2=>if MON_CPU_LIVE.load(Ordering::Relaxed){tr("CPU live","CPU live")}else{tr("CPU Basis","CPU base")},_=>tr("Temperatur","Temperature")};
        fw::muted(Rect::new(row.x+7,row.y+3,row.w-14,17),label);
        let mut value=TextBuf::<32>::new();
        match i {
            0=>{let _=write!(value,"{} MiB",reserved);},
            1=>{let _=write!(value,"{} MiB",peak);},
            2=>{if mhz==0{let _=value.write_str("N/A");}else{let _=write!(value,"{} MHz",mhz);}},
            _=>{if temp==u64::MAX{let _=value.write_str("N/A");}else{let _=write!(value,"{} C",temp/1000);}},
        }
        fw::text(Rect::new(row.x+7,row.y+23,row.w-14,20),value.as_str(),p.text);
    }
    fw::muted(Rect::new(r.x+14,r.y+146,w-28,18),"GPU");
    fw::text(Rect::new(r.x+14,r.y+163,w-28,20),crate::futro_gpu::status(),p.text);
}
fn draw_scene(shell:&Shell,skip:Option<u8>){
    if crate::media::fullscreen(){crate::media::draw_fullscreen();return;}
    if intro_active(){draw_intro();return;}
    let s=screen();let(cols,rows)=console::dimensions().unwrap_or((80,30));
    console::clear_cells_region(0,0,cols,rows);console::gfx_colorwave_rect(0,0,s.w,s.h);
    if fw::DESKTOP_ICONS.load(Ordering::Relaxed){draw_desktop_file_view();}
    // Measurements are available in Performance Monitor.
    let cwd=cwd_str(shell);
    for(i,w)in shell.desktop.windows.iter().enumerate(){if !w.open||w.minimized||skip==Some(w.terminal_id){continue;}let f=frame(w).expand(8);if !console::clip_intersects(f.x,f.y,f.w,f.h){continue;}
        let reveal=*WINDOW_REVEAL.lock();
        let height=match reveal {
            Some(r) if r.id==w.terminal_id =>frame(w).h.saturating_mul(r.percent)/100,
            _=>frame(w).h,
        };
        if height>0 {
            let window_rect=frame(w);
            // Shadows belong outside the window's content clip. Drawing them
            // inside that clip discarded every shadow pixel on the desktop.
            console::gfx_soft_shadow(window_rect.x,window_rect.y,window_rect.w,height,4);
            console::with_clip_pixels(window_rect.x,window_rect.y,window_rect.w,height,||{
                draw_window(w,shell.desktop.active==Some(i),cols,rows,cwd,&shell.tetris,shell.desktop.selected_entry,shell.perms_inf);
                fluent_draw_dialog(w);
            });
        }
    }
    fluent_draw_start(shell);fluent_draw_context(shell);fluent_draw_taskbar(shell);
    draw_status_panels();
    if crate::batteryhandle::critical_shutdown_pending(){draw_critical_battery_popup(cols,rows);}
    if let Some((label,r))=*TOOLTIP_LINGER.lock(){
        let alpha=TOOLTIP_OPACITY.load(Ordering::Relaxed).min(255) as u8;
        if alpha>0 {
            let p=fw::palette();
            let tint=fw::mix(p.surface,p.sidebar,alpha);
            fw::rounded(r,6,tint,Some(fw::mix(p.surface,p.border,alpha)));
            fw::centered(r,label,fw::mix(tint,p.text,alpha));
        }
    }
}
fn present_rect(shell:&Shell,r:Rect){
    let r=r.intersect(screen());if r.area()==0{return;}
    console::begin_bulk_draw();let _=console::desktop_backbuffer_begin_pixels(r.x,r.y,r.w,r.h);
    console::with_clip_pixels(r.x,r.y,r.w,r.h,||{draw_scene(shell,None);});
    console::desktop_backbuffer_present();console::end_bulk_draw();
}
pub(super) fn fluent_render_full(){
    if crate::scrndrv::energy_saver_active(){return;}
    // IRQ1/IRQ12 handlers only queue raw bytes. Interrupts MUST stay
    // enabled across a potentially slow software framebuffer composition:
    // otherwise the i8042 loses bytes before the 512-byte queue sees them.
    let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
    fw::DARK.store(DESKTOP_BLACK_GUI.load(Ordering::Relaxed),Ordering::Relaxed);apply_desktop_font();desktop_apply_text_colors();
    desktop_clear_dirty_rects(&mut shell);let _=desktop_take_dirty();let _=desktop_take_dirty_line();let _=fw::take_damage();
    present_rect(&shell,screen());
}
pub(super) fn fluent_render_dirty(){
    if crate::scrndrv::energy_saver_active(){return;}
    // Collect damage under the shell lock, then release it between rectangles.
    // This lets native USB keyboard reports be collected even during sustained
    // desktop redraws. No GUI work is done by the actual hardware IRQ handlers.
    let damage = {
        let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
        if shell.desktop.dragging.is_some()&&shell.desktop.ui_drag_cached{return;}
        let flags=desktop_take_dirty();let mut damage=fw::take_damage();
        if flags&DESKTOP_DIRTY_FULL!=0 {damage=fw::Damage::new();damage.add(screen());}
        else {
            for(on,x,y,w,h)in[(shell.desktop.dirty_rect_active,shell.desktop.dirty_x,shell.desktop.dirty_y,shell.desktop.dirty_w,shell.desktop.dirty_h),(shell.desktop.dirty2_active,shell.desktop.dirty2_x,shell.desktop.dirty2_y,shell.desktop.dirty2_w,shell.desktop.dirty2_h),(shell.desktop.dirty3_active,shell.desktop.dirty3_x,shell.desktop.dirty3_y,shell.desktop.dirty3_w,shell.desktop.dirty3_h),(shell.desktop.dirty4_active,shell.desktop.dirty4_x,shell.desktop.dirty4_y,shell.desktop.dirty4_w,shell.desktop.dirty4_h)]{if on{damage.add(Rect::new(x*8,y*16,w*8,h*16));}}
            if flags&DESKTOP_DIRTY_WINDOWS!=0 {if let Some(i)=shell.desktop.active{damage.add(frame(&shell.desktop.windows[i]).expand(8));}}
            if flags&(DESKTOP_DIRTY_FILES|DESKTOP_DIRTY_LOGO)!=0&&fw::DESKTOP_ICONS.load(Ordering::Relaxed){let s=screen();damage.add(Rect::new(0,0,s.w,bar_layout(0).bar.y));}
            if flags&DESKTOP_DIRTY_LINE!=0 {let _=desktop_take_dirty_line();damage.add(bar_layout(0).bar);}
        }
        desktop_clear_dirty_rects(&mut shell);
        fw::DARK.store(DESKTOP_BLACK_GUI.load(Ordering::Relaxed),Ordering::Relaxed);apply_desktop_font();desktop_apply_text_colors();
        damage
    };
    for r in &damage.rects[..damage.len] {
        {
            let shell=SHELL.lock();
            if shell.mode!=ShellMode::Desktop { return; }
            present_rect(&shell,*r);
        }
        // Never hold SHELL while dispatching USB events. They enqueue keys
        // for the next fluent_poll() iteration and cannot deadlock the GUI.
        crate::usb_hid::poll();
        crate::interrupts::dispatch_queued_keyboard(96);
    }
}
pub(super) fn fluent_redraw_window(idx:usize){
    cpu_interrupts::without_interrupts(||{let shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}if let Some(w)=shell.desktop.windows.get(idx){if w.open&&!w.minimized{fw::invalidate(frame(w).expand(8));}}});

}
pub(super) fn fluent_redraw_settings_live(idx:usize){
    cpu_interrupts::without_interrupts(||{let shell=SHELL.lock();if let Some(w)=shell.desktop.windows.get(idx){if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Settings&&matches!(w.ui_page,0|5|6|7){fw::invalidate(body(w));}}});
}

pub(super) fn fluent_invalidate_taskbar(){fw::invalidate(bar_layout(0).bar);}
pub(super) fn fluent_invalidate_workspace(){fw::invalidate(screen());}
pub(super) fn fluent_work_bottom_cell(rows:usize)->usize{(bar_layout(0).bar.y/16).min(rows.saturating_sub(1))}
pub(super) fn fluent_adjust_opened(shell:&mut Shell,idx:usize){
    if idx>=shell.desktop.windows.len(){return;}
    let(cols,rows)=console::dimensions().unwrap_or((80,30));let bottom=fluent_work_bottom_cell(rows);
    let w=&mut shell.desktop.windows[idx];
    let (want_w,want_h)=match w.kind{DesktopWindowKind::Settings=>(88,30),DesktopWindowKind::FilePicker=>(90,30),DesktopWindowKind::Editor=>(82,29),DesktopWindowKind::Shell=>(80,26),_=>(w.w.max(56),w.h.max(20))};
    w.w=want_w.min(cols.saturating_sub(4)).max(12);w.h=want_h.min(bottom.saturating_sub(2)).max(8);
    w.x=((cols.saturating_sub(w.w))/2+idx).min(cols.saturating_sub(w.w));
    w.y=(2+idx).min(bottom.saturating_sub(w.h));
    if w.kind==DesktopWindowKind::FilePicker{w.ui_selected=usize::MAX;w.ui_scroll=0;}
    let id=w.terminal_id;
    reveal_start(id,false);
}
fn focus(shell:&mut Shell,idx:usize)->usize{
    if shell.desktop.active==Some(idx)&&!shell.desktop.windows[idx].minimized{return idx;}
    if let Some(old)=shell.desktop.active{if old<shell.desktop.windows.len(){fw::invalidate(frame(&shell.desktop.windows[old]).expand(8));}}
    let i=desktop_raise_window(shell,idx);shell.desktop.windows[i].minimized=false;
    fw::invalidate(frame(&shell.desktop.windows[i]).expand(8));fluent_invalidate_taskbar();i
}
fn clear_menus(shell:&mut Shell){
    if shell.desktop.start_menu_open{fw::invalidate(menu_rect().expand(10));shell.desktop.start_menu_open=false;shell.desktop.start_menu_closing=false;fluent_invalidate_taskbar();}
    if shell.desktop.context_menu{fw::invalidate(context_rect(shell).expand(10));shell.desktop.context_menu=false;}
}
fn open_app(shell:&mut Shell,app:App){
    clear_menus(shell);
    match app{App::Explorer=>desktop_open_file_picker(shell),App::Editor=>new_editor(shell),App::Terminal=>desktop_open_terminal(shell),App::Settings=>desktop_open_settings_window(shell),App::Info=>desktop_open_info_window(shell),App::Browser=>desktop_open_browser_window(shell),App::TicTacToe=>open_info_page(shell,10),App::Game=>desktop_open_tetris(shell),App::Yoshu=>yoshu_open(shell,false),App::Other=>open_info_page(shell,12)}
    fluent_invalidate_taskbar();
}
fn new_editor(shell:&mut Shell){
    if !protect::allow_editor(){return;}
    let Some(i)=shell.desktop.windows.iter().position(|w|!w.open)else{return;};let id=desktop_alloc_task_id(shell);if !edt_register(id,crate::paged_edt::Document::new()){return;}
    shell.desktop.windows[i]=DesktopWindow{open:true,kind:DesktopWindowKind::Editor,terminal_id:id,w:82,h:29,..DesktopWindow::empty()};
    desktop_editor_set_status(&mut shell.desktop.windows[i],tr("Neues Dokument - Strg+S speichert","New document - Ctrl+S saves"));
    shell.desktop.active=Some(i);desktop_mark_window_opened(shell,i);
}
fn show_error(shell:&mut Shell,i:usize,e:FsError){status(shell,i,match e{FsError::NoDisk=>tr("Dateisystem nicht bereit.","File system is not ready."),FsError::Io=>tr("Laufwerksfehler. Quelle bleibt erhalten.","Drive error. Source is preserved."),FsError::InvalidName=>tr("Ungültiger Name/Pfad (KosmFS-V7: 48, V8/V9: 128 Byte).","Invalid path (KosmFS V7: 48, V8/V9: 128 bytes)."),FsError::NotFound=>tr("Datei/Ordner nicht gefunden.","File or folder was not found."),FsError::NoSpace=>tr("Nicht genug Speicher bzw. Verzeichniseintraege.","Not enough space or directory entries."),FsError::BufferTooSmall=>tr("Datei ist zu gross für Desktop-EDT (5 MiB).","File exceeds Desktop EDT capacity (5 MiB)."),FsError::AlreadyExists=>tr("Ziel existiert bereits. Nichts überschrieben.","Target already exists. Nothing overwritten."),FsError::NotDirectory=>tr("Pfad ist kein Ordner.","Path is not a directory."),FsError::IsDirectory=>tr("Dies ist ein Ordner.","This is a directory.")});}
fn may_write(shell:&Shell,path:&str)->bool{shell.perms_inf||!is_system_path(path)}
fn navigate(shell:&mut Shell,i:usize,path:&str){
    match storage::is_dir(path) { Ok(true)=>{}, Ok(false)=>{show_error(shell,i,FsError::NotDirectory);return;}, Err(e)=>{show_error(shell,i,e);return;} }
    if path.len()>PATH_LEN{show_error(shell,i,FsError::InvalidName);return;}
    let w=&mut shell.desktop.windows[i];w.editor_path.fill(0);w.editor_path[..path.len()].copy_from_slice(path.as_bytes());w.editor_path_len=path.len();w.ui_scroll=0;w.ui_selected=usize::MAX;w.editor_status_len=0;
    invalidate_listings();fw::invalidate(frame(w));
}
fn go_parent(shell:&mut Shell,i:usize){let w=shell.desktop.windows[i];let path=directory(&w);let at=path.rfind('/').unwrap_or(0);let parent=if at==0{"/"}else{&path[..at]};navigate(shell,i,parent);}
// Keep the cached directory listing strictly inside a separate stack frame.
// The old nested stack (Explorer listing + EDT open) could exhaust the
// small kernel stack and cause a reset/triple fault on the FUTRO.
#[derive(Clone, Copy)]
struct ExplorerOpenTarget {
    path:[u8;PATH_LEN], path_len:usize, meta:NodeMeta, in_trash:bool,
}
#[inline(never)]
fn prepare_explorer_open(w:&DesktopWindow)->Result<Option<ExplorerOpenTarget>,FsError>{
    let list=listing(w);
    if w.ui_selected>=list.count{return Ok(None);}
    let meta=list.entries[w.ui_selected];
    let mut path=[0u8;PATH_LEN];
    let len=join_path(directory(w),entry_name(&meta.name),&mut path)?.len();
    Ok(Some(ExplorerOpenTarget{path,path_len:len,meta,
        in_trash:crate::fluent_recycle::is_trash(directory(w))}))
}
#[inline(never)]
fn open_selected(shell:&mut Shell,i:usize){
    // By the time EDT/navigate/restore runs, the large Listing has been dropped.
    let selected=match prepare_explorer_open(&shell.desktop.windows[i]){
        Ok(Some(value))=>value,
        Ok(None)=>return,
        Err(e)=>{show_error(shell,i,e);return;},
    };
    let path=match core::str::from_utf8(&selected.path[..selected.path_len]){
        Ok(path)=>path,
        Err(_)=>{show_error(shell,i,FsError::InvalidName);return;},
    };
    if shell.desktop.windows[i].ui_page==90 && !selected.meta.is_dir {
        if crate::browser_upload::choose(path){crate::webaccess::form_refresh();}
        desktop_force_close_window(shell,i);
        if let Some(bi)=(0..shell.desktop.windows.len()).rev().find(|&j|shell.desktop.windows[j].open&&shell.desktop.windows[j].kind==DesktopWindowKind::Browser){shell.desktop.active=Some(bi);fw::invalidate(frame(&shell.desktop.windows[bi]));}
        return;
    }
    if selected.in_trash {
        match crate::fluent_recycle::restore(entry_name(&selected.meta.name)){
            Ok(())=>{invalidate_listings();status(shell,i,tr("Datei wiederhergestellt","File restored"));fw::invalidate(screen());},
            Err(e)=>show_error(shell,i,e),
        }
    }else if selected.meta.is_dir{navigate(shell,i,path);}
    else{open_file_path(shell,path,selected.meta);}
}
fn open_explorer_at(shell:&mut Shell,path:&str)->Option<usize>{
    open_app(shell,App::Explorer);
    let i=shell.desktop.active?;
    if !shell.desktop.windows[i].open || shell.desktop.windows[i].kind!=DesktopWindowKind::FilePicker{return None;}
    navigate(shell,i,path);
    if directory(&shell.desktop.windows[i])==path{Some(i)}else{None}
}
fn open_file_path(shell:&mut Shell,path:&str,meta:NodeMeta){
    if meta.is_dir {let _=open_explorer_at(shell,path);return;}
    if path.ends_with(".png")||path.ends_with(".PNG"){
        if crate::file_apps::open_png(path).is_ok(){open_app(shell,App::Info);if let Some(i)=shell.desktop.active{shell.desktop.windows[i].ui_page=11;fw::invalidate(frame(&shell.desktop.windows[i]));}}
        else if let Some(i)=shell.desktop.active{status(shell,i,tr("PNG konnte nicht geöffnet werden.","Could not open PNG."));}
        return;
    }
    if path.ends_with(".avi")||path.ends_with(".AVI"){if crate::media::open_local(path).is_ok(){crate::media::set_fullscreen(true);fw::invalidate(screen());}return;}
    if path.ends_with(".zip")||path.ends_with(".ZIP"){
        let result=crate::zip_extract::extract(path);
        invalidate_listings();
        if let Some(i)=shell.desktop.active{
            if shell.desktop.windows[i].open{
                status(shell,i,match result{Ok(_)=>tr("ZIP entpackt.","ZIP extracted."),Err(e)=>e});
                fw::invalidate(frame(&shell.desktop.windows[i]));
            }
        }
        return;
    }
    if path.ends_with(".xc")||path.ends_with(".XC")||path.ends_with(".run")||path.ends_with(".RUN"){
        // Never execute a script from double-click without explicit confirmation.
        // Desktop icons may have no active Explorer window: create one for the modal.
        let active=shell.desktop.active.filter(|&i|shell.desktop.windows[i].open);
        let owner=if let Some(i)=active {i} else {
            desktop_open_file_picker(shell);
            let Some(i)=shell.desktop.active else{return;};i
        };
        if path.len()>DESKTOP_INPUT_CAP {status(shell,owner,tr("Pfad zu lang.","Path too long."));return;}
        let w=&mut shell.desktop.windows[owner];w.ui_dialog=8;w.input.fill(0);
        w.input[..path.len()].copy_from_slice(path.as_bytes());w.input_len=path.len();
        w.cursor=path.len();w.ui_input_all=false;
        fw::invalidate(frame(w));
    }
    else if meta.len as usize<=EDITOR_CAP {let _=desktop_open_editor_window(shell,path);}
}
#[inline(never)]
fn desktop_file_entry(idx:usize,out:&mut [u8;PATH_LEN])->Result<(usize,NodeMeta),FsError>{
    // IMPORTANT: Listing is huge. It MUST be dropped before opening another window;
    // keeping it on the kernel stack across open_explorer_at caused a triple fault.
    let list=desktop_listing();if idx>=list.count {return Err(FsError::NotFound);}
    let meta=list.entries[idx];
    let len=join_path(DESKTOP_PATH,entry_name(&meta.name),out)?.len();
    Ok((len,meta))
}
#[inline(never)]
fn desktop_file_path(idx:usize,out:&mut [u8;PATH_LEN])->Result<usize,FsError>{
    desktop_file_entry(idx,out).map(|(len,_)|len)
}
#[inline(never)]
fn open_desktop_item(shell:&mut Shell,item:usize){
    if item==0 {let _=open_explorer_at(shell,crate::fluent_recycle::trash_path());return;}
    let mut out=[0u8;PATH_LEN];
    // The selected directory listing is no longer alive during window creation.
    let Ok((len,meta))=desktop_file_entry(item-1,&mut out)else{return;};
    if let Ok(path)=core::str::from_utf8(&out[..len]){open_file_path(shell,path,meta);}
}
fn desktop_clipboard(shell:&mut Shell,item:usize,cut:bool){
    if item==0||item==NOTHING_SELECTED{return;}
    let mut out=[0u8;PATH_LEN];if let Ok(n)=desktop_file_path(item-1,&mut out){shell.desktop.clipboard_path=out;shell.desktop.clipboard_path_len=n;shell.desktop.clipboard_cut=cut;}
}
fn explorer_on_desktop(shell:&mut Shell,item:usize,dialog:Option<u8>){
    let Some(i)=open_explorer_at(shell,DESKTOP_PATH) else{return;};
    shell.desktop.windows[i].ui_selected=if item>0&&item!=NOTHING_SELECTED {item-1}else{usize::MAX};
    if let Some(k)=dialog {begin_dialog(shell,i,k);}
}
fn desktop_paste(shell:&mut Shell){if let Some(i)=open_explorer_at(shell,DESKTOP_PATH){paste_selection(shell,i);}}

fn copy_selection(shell:&mut Shell,i:usize,cut:bool){let w=shell.desktop.windows[i];let mut bytes=[0u8;PATH_LEN];match explorer_path(&w,w.ui_selected,&mut bytes){Ok(n)=>{shell.desktop.clipboard_path=bytes;shell.desktop.clipboard_path_len=n;shell.desktop.clipboard_cut=cut;status(shell,i,if cut{tr("Zum Verschieben markiert.","Marked for moving.")}else{tr("Pfad in Zwischenablage.","Path copied to clipboard.")});},Err(e)=>show_error(shell,i,e)}}
fn paste_selection(shell:&mut Shell,i:usize){
    let srcbuf=shell.desktop.clipboard_path;let n=shell.desktop.clipboard_path_len.min(PATH_LEN);if n==0{status(shell,i,tr("Zwischenablage ist leer.","Clipboard is empty."));return;}
    let src=core::str::from_utf8(&srcbuf[..n]).unwrap_or("");let name=src.rsplit('/').next().unwrap_or("");let w=shell.desktop.windows[i];let mut target=[0u8;PATH_LEN];
    let dst=match join_path(directory(&w),name,&mut target){Ok(p)=>p,Err(e)=>{show_error(shell,i,e);return;}};
    if !may_write(shell,dst)||(shell.desktop.clipboard_cut&&!may_write(shell,src)){status(shell,i,ui_msg_save_protected());return;}
    console::cursor_set_shape(CursorKind::Busy);
    let result=if shell.desktop.clipboard_cut{storage::rename_path_checked(src,dst)}else{storage::copy_path_checked(src,dst)};
    console::cursor_set_shape(CursorKind::Arrow);
    match result{Ok(())=>{if shell.desktop.clipboard_cut{shell.desktop.clipboard_path_len=0;shell.desktop.clipboard_cut=false;}invalidate_listings();status(shell,i,tr("Fertig - Quelldaten bzw. Ziel geprueft.","Completed - data checked."));fw::invalidate(screen());},Err(e)=>show_error(shell,i,e)}
}
fn begin_dialog(shell:&mut Shell,i:usize,kind:u8){
    let w=shell.desktop.windows[i];if matches!(kind,1|4)&&w.ui_selected>=listing(&w).count{return;}
    let mut text=TextBuf::<128>::new();if kind==1{let l=listing(&w);let _=write!(text,"{}",entry_name(&l.entries[w.ui_selected].name));}else if kind==5{let _=write!(text,"/untitled.txt");}
    crate::snddrv::play(crate::snddrv::Sound::Notify);
    let target=&mut shell.desktop.windows[i];target.ui_dialog=kind;target.ui_input_all=matches!(kind,1|5);target.input.fill(0);target.input[..text.len].copy_from_slice(&text.data[..text.len]);target.input_len=text.len;target.cursor=text.len;target.editor_status_len=0;fw::invalidate(frame(target));
}
fn begin_time_dialog(shell:&mut Shell,i:usize){
    let Some((h,m,sec))=crate::tls_clock::time()else{return;};
    TIME_EDIT_H.store(h,Ordering::Relaxed);TIME_EDIT_M.store(m,Ordering::Relaxed);TIME_EDIT_S.store(sec,Ordering::Relaxed);TIME_EDIT_FREEZE.store(true,Ordering::SeqCst);
    let mut text=TextBuf::<128>::new();let _=write!(text,"{:02}-{:02}-{:02}",h,m,sec);let target=&mut shell.desktop.windows[i];target.ui_dialog=10;target.ui_input_all=false;target.input.fill(0);target.input[..text.len].copy_from_slice(&text.data[..text.len]);target.input_len=text.len;target.cursor=0;target.editor_status_len=0;crate::snddrv::play(crate::snddrv::Sound::Notify);fw::invalidate(frame(target));
}
pub(super) fn fluent_request_close(shell:&mut Shell,i:usize){
    if i>=shell.desktop.windows.len()||!shell.desktop.windows[i].open{return;}
    if shell.desktop.windows[i].kind==DesktopWindowKind::Editor&&shell.desktop.windows[i].editor_dirty{begin_dialog(shell,i,6);return;}
    let old=frame(&shell.desktop.windows[i]);
    if fw::MOTION.load(Ordering::Relaxed) {
        reveal_start(shell.desktop.windows[i].terminal_id,true);
        fw::invalidate(old.expand(10));
    }else{
        desktop_force_close_window(shell,i);fw::invalidate(old.expand(10));fluent_invalidate_taskbar();
    }
    if shell.desktop.active.is_none(){if let Some(next)=(0..shell.desktop.windows.len()).rev().find(|&n|shell.desktop.windows[n].open&&!shell.desktop.windows[n].minimized){shell.desktop.active=Some(next);fw::invalidate(frame(&shell.desktop.windows[next]));}}
}
pub(super) fn fluent_save_editor(shell:&mut Shell,i:usize){
    if i>=shell.desktop.windows.len(){return;}
    let w=shell.desktop.windows[i];if w.editor_path_len==0{begin_dialog(shell,i,5);return;}
    let path=directory(&w);if !may_write(shell,path){status(shell,i,ui_msg_save_protected());return;}
    console::cursor_set_shape(CursorKind::Busy);
    let result=edt_save(&w,path);
    console::cursor_set_shape(CursorKind::Arrow);
    match result{Ok(())=>{shell.desktop.windows[i].editor_dirty=false;shell.desktop.windows[i].ui_dialog=0;invalidate_listings();status(shell,i,ui_msg_saved());if w.ui_close_after_save{shell.desktop.windows[i].ui_close_after_save=false;fluent_request_close(shell,i);}},Err(e)=>show_error(shell,i,e)}
}
fn dialog_action(shell:&mut Shell,i:usize,choice:usize){
    let w=shell.desktop.windows[i];let kind=w.ui_dialog;
    if kind==11{shell.desktop.windows[i].ui_dialog=0;fw::invalidate(frame(&w));return;}
    if kind==9{crate::kosmjs::dismiss_alert();shell.desktop.windows[i].ui_dialog=0;fw::invalidate(frame(&w));return;}
    if kind==10{
        if (10..13).contains(&choice){shell.desktop.windows[i].cursor=choice-10;if choice==10{shell.desktop.windows[i].cursor=0;}else if choice==11{shell.desktop.windows[i].cursor=3;}else{shell.desktop.windows[i].cursor=6;}fw::invalidate(frame(&w));return;}
        if choice==4{TIME_EDIT_FREEZE.store(false,Ordering::SeqCst);shell.desktop.windows[i].ui_dialog=0;fw::invalidate(frame(&w));return;}
        if choice==3{
            let b=&w.input[..w.input_len.min(8)];let digit=|p:usize|->Option<u8>{b.get(p).and_then(|c|if c.is_ascii_digit(){Some(*c-b'0')}else{None})};
            let (Some(h0),Some(h1),Some(m0),Some(m1),Some(s0),Some(s1))=(digit(0),digit(1),digit(3),digit(4),digit(6),digit(7))else{status(shell,i,tr("Bitte HH-MM-SS vollständig eingeben.","Enter a complete HH-MM-SS value."));return;};
            let h=h0*10+h1;let m=m0*10+m1;let s=s0*10+s1;if h>23||m>59||s>59{status(shell,i,tr("Ungültige Uhrzeit.","Invalid time."));return;}
            // Set an absolute correction against the raw CMOS time. Never add
            // a delta to the previous correction and never wrap to the
            // shortest path: 03:27 -> 20:21 must become exactly 20:21.
            let result=crate::tls_clock::set_time(h,m,s);
            TIME_EDIT_FREEZE.store(false,Ordering::SeqCst);shell.desktop.windows[i].ui_dialog=0;
            status(shell,i,if result.is_ok(){tr("Uhrzeit gespeichert.","Time saved.")}else{tr("Zeit gesetzt; Speichern fehlgeschlagen.","Time set; saving failed.")});fw::invalidate(screen());return;
        }
    }
    if choice==if matches!(kind,6|8){2}else{1}{shell.desktop.windows[i].ui_dialog=0;shell.desktop.windows[i].ui_close_after_save=false;fw::invalidate(frame(&w));return;}
    if kind==8 {
        let path=core::str::from_utf8(&w.input[..w.input_len.min(DESKTOP_INPUT_CAP)]).unwrap_or("");
        let mut owned=[0u8;PATH_LEN];let len=path.len().min(PATH_LEN);
        owned[..len].copy_from_slice(&path.as_bytes()[..len]);
        shell.desktop.windows[i].ui_dialog=0;fw::invalidate(frame(&w));
        if let Ok(path)=core::str::from_utf8(&owned[..len]){
            if choice==0 {if !desktop_open_editor_window(shell,path){status(shell,i,tr("EDT konnte Datei nicht öffnen.","EDT could not open the file."));}}
            else if path.ends_with(".xc")||path.ends_with(".XC") {desktop_open_xc_window(shell,path);}
            else {desktop_open_run_window(shell,path);}
        }
        return;
    }
    if kind==6{if choice==1{shell.desktop.windows[i].editor_dirty=false;fluent_request_close(shell,i);}else{shell.desktop.windows[i].ui_close_after_save=true;fluent_save_editor(shell,i);}return;}
    let typed=core::str::from_utf8(&w.input[..w.input_len.min(DESKTOP_INPUT_CAP)]).unwrap_or("");
    if matches!(kind,1|2|3)&&(!valid_leaf(typed)){show_error(shell,i,FsError::InvalidName);return;}
    let mut target=[0u8;PATH_LEN];let mut source=[0u8;PATH_LEN];
    let mut protected=false;
    let result=(||->Result<(),FsError>{
        if kind==7{crate::fluent_recycle::empty()?;return Ok(());}
        if kind==4{let n=explorer_path(&w,w.ui_selected,&mut source)?;let p=core::str::from_utf8(&source[..n]).map_err(|_|FsError::InvalidName)?;if !may_write(shell,p){protected=true;return Err(FsError::InvalidName);}return if crate::fluent_recycle::is_trash(directory(&w)){
            crate::fluent_recycle::permanently_remove(entry_name(&listing(&w).entries[w.ui_selected].name))
        }else{crate::fluent_recycle::move_to_trash(p)};}
        if kind==5{
            if !typed.starts_with('/')||typed.len()>PATH_LEN{return Err(FsError::InvalidName);}
            if !may_write(shell,typed){protected=true;return Err(FsError::InvalidName);}
            // Save-as never silently replaces an existing file.
            match storage::file_meta(typed){Ok(_)=>return Err(FsError::AlreadyExists),Err(FsError::NotFound)=>{},Err(e)=>return Err(e)}
            edt_save(&w,typed)?;
            let t=&mut shell.desktop.windows[i];t.editor_path.fill(0);t.editor_path[..typed.len()].copy_from_slice(typed.as_bytes());t.editor_path_len=typed.len();t.editor_dirty=false;return Ok(());
        }
        let dst=join_path(directory(&w),typed,&mut target)?;if !may_write(shell,dst){protected=true;return Err(FsError::InvalidName);}
        match kind{1=>{let n=explorer_path(&w,w.ui_selected,&mut source)?;let src=core::str::from_utf8(&source[..n]).map_err(|_|FsError::InvalidName)?;if !may_write(shell,src){protected=true;return Err(FsError::InvalidName);}storage::rename_path_checked(src,dst)},2=>storage::mkdir(dst),3=>{match storage::file_meta(dst){Ok(_)=>Err(FsError::AlreadyExists),Err(FsError::NotFound)=>storage::write_file(dst,b""),Err(e)=>Err(e)}},_=>Err(FsError::InvalidName)}
    })();
    match result{Ok(())=>{let close=shell.desktop.windows[i].ui_close_after_save;shell.desktop.windows[i].ui_dialog=0;shell.desktop.windows[i].ui_selected=usize::MAX;invalidate_listings();status(shell,i,tr("Fertig.","Done."));fw::invalidate(screen());if close{shell.desktop.windows[i].ui_close_after_save=false;fluent_request_close(shell,i);}},Err(e)=>{if protected{status(shell,i,ui_msg_save_protected());}else{show_error(shell,i,e);}}}
}
fn valid_leaf(s:&str)->bool{!s.is_empty()&&s!="."&&s!=".."&&s.len()<=PATH_LEN&&!s.chars().any(|c|c<' '||matches!(c,'/'|'\\'|' '))}

fn settings_action(shell:&mut Shell,id:u8,action:usize){
    let Some(i)=window_index(shell,id)else{return;};
    match action {
        111=>{fw::ORIGINAL.fetch_xor(true,Ordering::SeqCst);let _=storage::write_file("/SYSTEM/userinfo/style.cfg",&[fw::ORIGINAL.load(Ordering::Relaxed)as u8]);theme_changed(shell);return;},
        112|113=>{crate::updater::request(action==113);status(shell,i,tr("Update-Auftrag gestartet.","Update request started."));fw::invalidate(frame(&shell.desktop.windows[i]));return;},
        115=>{begin_dialog(shell,i,11);return;},
        116..=120=>{let _=desktop_open_editor_window(shell,"/SYSTEM/credits.txt");fw::invalidate(screen());return;},
        122=>{crate::wallpaper_store::open();open_info_page(shell,13);fw::invalidate(screen());return;},
        121=>{crate::wallpaper_store::toggle_humor();fw::invalidate(screen());return;},
        114=>{desktop_open_info_window(shell);if let Some(n)=shell.desktop.active{shell.desktop.windows[n].ui_page=10;}fw::invalidate(screen());return;},
        28=>{
            begin_time_dialog(shell,i);return;
        },
        26=>{
            let duration=INTRO_SECONDS.load(Ordering::Relaxed).min(5);
            INTRO_SECONDS.store(if duration==5{0}else{duration+1},Ordering::Relaxed);
            if let Err(_)=save_intro_seconds(){status(shell,i,tr("Dauer nur in dieser Sitzung gesetzt.","Duration stored for this session only."));}
            fw::invalidate(frame(&shell.desktop.windows[i]));return;
        },
        3=>{status(shell,i,tr("Schrift und Rasterizer aus .075 bleiben unveraendert.","Font and rasterizer from .075 are unchanged."));return;},
        20=>{fw::MOTION.fetch_xor(true,Ordering::SeqCst);fw::clear_hover();},
        29=>{let next=match animation_speed_ms(){100=>180,180=>300,_=>100};WINDOW_SPEED_MS.store(next,Ordering::Relaxed);let _=save_window_speed();},
        21=>{fw::DATE.fetch_xor(true,Ordering::SeqCst);},
        22=>{fw::COMPACT_BAR.fetch_xor(true,Ordering::SeqCst);},
        23=>{fw::DESKTOP_ICONS.fetch_xor(true,Ordering::SeqCst);},
        24=>{fw::SNAP.fetch_xor(true,Ordering::SeqCst);},
        25=>{let next=if crate::snddrv::volume()>0{0}else{65};crate::snddrv::set_volume(next);crate::snddrv::persist_volume();fluent_invalidate_taskbar();},
        100=>{open_app(shell,App::Info);return;},101=>{open_app(shell,App::Explorer);return;},110=>{open_performance_monitor(shell);return;},
        11=>{open_app(shell,App::Editor);return;},
        _=>desktop_settings_click(shell,action),
    }
    if action==1{SETTINGS_START_SHELL.store(load_start_mode_shell_only(),Ordering::Relaxed);}
    if matches!(action,4|5|21|22|23){theme_changed(shell);}
    match save_preferences(){Ok(())=>{if let Some(i)=window_index(shell,id){status(shell,i,tr("Einstellungen gespeichert.","Settings saved."));}},Err(_)=>{if let Some(i)=window_index(shell,id){status(shell,i,tr("Aktiv für diese Sitzung; Speichern nicht möglich.","Applied for this session; could not save."));}}}
    if let Some(i)=window_index(shell,id){fw::invalidate(frame(&shell.desktop.windows[i]));}
}
fn toggle_start(shell:&mut Shell,tasks:bool){
    let open=!shell.desktop.start_menu_open||tasks!=shell.desktop.ui_start_tasks;clear_menus(shell);
    shell.desktop.ui_start_tasks=tasks;shell.desktop.start_menu_open=open;shell.desktop.start_menu_anim=START_MENU_ANIM_STEPS;shell.desktop.start_menu_closing=false;
    fw::invalidate(menu_rect().expand(10));fluent_invalidate_taskbar();
}
fn restore_maximized_for_drag(shell:&mut Shell,i:usize,x:usize,y:usize){
    if !shell.desktop.windows[i].maximized{return;}
    desktop_toggle_maximize_window(shell,i);let b=bar_layout(0).bar;let w=&mut shell.desktop.windows[i];
    w.x=x.saturating_sub(w.w*4).min(screen().w.saturating_sub(w.w*8))/8;
    w.y=y.saturating_sub(16).min(b.y.saturating_sub(w.h*16))/16;
}
fn begin_drag(shell:&mut Shell,i:usize,x:usize,y:usize){
    restore_maximized_for_drag(shell,i,x,y);let w=shell.desktop.windows[i];
    shell.desktop.dragging=Some(i);shell.desktop.resizing=None;
    shell.desktop.drag_dx=x.saturating_sub(w.x*8);shell.desktop.drag_dy=y.saturating_sub(w.y*16);
    shell.desktop.ui_drag_target=[w.x*8,w.y*16];shell.desktop.ui_drag_cached=false;shell.desktop.ui_drag_prepare=true;
    fw::clear_hover();console::cursor_set_shape(CursorKind::Move);
}
fn commit_drag(shell:&mut Shell,i:usize,x:usize,y:usize){
    let old=frame(&shell.desktop.windows[i]);let target=shell.desktop.ui_drag_target;let mut w=shell.desktop.windows[i];
    w.x=(target[0]+4)/8;w.y=(target[1]+8)/16;
    let(cols,rows)=console::dimensions().unwrap_or((80,30));let bottom=fluent_work_bottom_cell(rows);w.x=w.x.min(cols.saturating_sub(w.w));w.y=w.y.min(bottom.saturating_sub(w.h));
    shell.desktop.windows[i]=w;
    if fw::SNAP.load(Ordering::Relaxed){
        if y<8{desktop_toggle_maximize_window(shell,i);}
        else if x<8||x+8>=screen().w{
            let w=&mut shell.desktop.windows[i];w.restore_x=w.x;w.restore_y=w.y;w.restore_w=w.w;w.restore_h=w.h;
            w.x=if x<8{0}else{cols/2};w.y=0;w.w=cols-cols/2;w.h=bottom;
        }
    }
    console::desktop_drag_cache_end();fw::invalidate(screen());shell.desktop.ui_drag_prepare=false;shell.desktop.ui_drag_cached=false;shell.desktop.dragging=None;
    fw::invalidate(old.expand(10));fw::invalidate(Rect::new(target[0],target[1],old.w,old.h).expand(10));fw::invalidate(frame(&shell.desktop.windows[i]).expand(10));
}
fn resize_window(shell:&mut Shell,i:usize,x:usize,y:usize){
    let old=frame(&shell.desktop.windows[i]);let start=shell.desktop.ui_resize_origin;let pointer=shell.desktop.ui_resize_pointer;let edges=shell.desktop.ui_resize_edges;
    let dx=x as isize-pointer[0] as isize;let dy=y as isize-pointer[1] as isize;let b=bar_layout(0).bar;
    let maxw=screen().w.min(160*8);let maxh=b.y.min(64*16);
    let settings=shell.desktop.windows[i].kind==DesktopWindowKind::Settings;
    let minw=(if settings{480usize}else{320usize}).min(maxw);let minh=(if settings{352usize}else{224usize}).min(maxh);
    let mut left=start[0];let mut top=start[1];let mut right=start[0]+start[2];let mut bottom=start[1]+start[3];
    if edges&1!=0{left=(start[0] as isize+dx).max(0) as usize;left=left.min(right.saturating_sub(minw));}
    if edges&2!=0{right=(right as isize+dx).max((left+minw) as isize) as usize;right=right.min(maxw);}
    if edges&4!=0{top=(start[1] as isize+dy).max(0) as usize;top=top.min(bottom.saturating_sub(minh));}
    if edges&8!=0{bottom=(bottom as isize+dy).max((top+minh) as isize) as usize;bottom=bottom.min(maxh);}
    let w=&mut shell.desktop.windows[i];w.x=left/8;w.y=top/16;w.w=(right/8).saturating_sub(w.x).max(12);w.h=(bottom/16).saturating_sub(w.y).max(8);
    w.editor_view_line=w.editor_view_line.min(desktop_editor_max_scroll(w));
    let new=frame(w);if old!=new{fw::invalidate(old.expand(10).union(new.expand(10)));}
}
fn dispatch_action(shell:&mut Shell,action:Action,x:usize,y:usize){
    match action{
        Action::Disabled=>{},
        Action::SoundButton=>{
            AUDIO_OPEN.fetch_xor(true,Ordering::SeqCst);
            NET_OPEN.store(false,Ordering::Relaxed);
            fw::invalidate(audio_panel_base().expand(8));fluent_invalidate_taskbar();
        },
        Action::NetworkButton=>{
            NET_OPEN.fetch_xor(true,Ordering::SeqCst);
            AUDIO_OPEN.store(false,Ordering::Relaxed);
            fw::invalidate(network_panel().expand(8));fw::invalidate(audio_panel_base().expand(8));fluent_invalidate_taskbar();
        },
        Action::SoundMute=>{let v=if crate::snddrv::volume()==0{65}else{0};crate::snddrv::set_volume(v);crate::snddrv::persist_volume();fw::invalidate(audio_panel_base());fluent_invalidate_taskbar();},
        Action::SoundVolume=>{
            let t=audio_track();let v=((x.saturating_sub(t.x+6)*100)/t.w.saturating_sub(12).max(1)).min(100) as u8;
            crate::snddrv::set_volume(v);fw::invalidate(audio_panel_base());fluent_invalidate_taskbar();
        },
        Action::Start=>toggle_start(shell,false),Action::Overflow=>toggle_start(shell,true),
        Action::StartTasks=>{shell.desktop.ui_start_tasks=!shell.desktop.ui_start_tasks;fw::invalidate(menu_rect());},
        Action::Task(slot)=>{let(e,n)=task_entries(shell);if slot>=n{return;}let task=e[slot];clear_menus(shell);if let Some(i)=window_index(shell,task.id){if shell.desktop.active==Some(i)&&!shell.desktop.windows[i].minimized{let old=frame(&shell.desktop.windows[i]);desktop_minimize_window(shell,i);fw::invalidate(old.expand(10));}else{focus(shell,i);}}else{open_app(shell,task.app);}},
        Action::StartApp(slot)=>{if shell.desktop.ui_start_tasks{let(order,count)=desktop_taskbar_order(shell);if slot<count{let i=order[slot];clear_menus(shell);focus(shell,i);}}else{open_app(shell,START_APPS[slot.min(7)]);}},
        Action::MenuFooter(n)=>{clear_menus(shell);match n{0=>{DESKTOP_BLACK_GUI.fetch_xor(true,Ordering::SeqCst);theme_changed(shell);let _=save_preferences();},1=>crate::scrndrv::enter_energy_saver(),2=>reboot(),_=>shutdown()}},
        Action::Clock=>{open_app(shell,App::Settings);if let Some(i)=shell.desktop.active{shell.desktop.windows[i].ui_page=2;}},
        Action::Title(id,button)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);clear_menus(shell);let old=frame(&shell.desktop.windows[i]);match button{0=>desktop_minimize_window(shell,i),1=>desktop_toggle_maximize_window(shell,i),_=>fluent_request_close(shell,i)}fw::invalidate(old.expand(10));if shell.desktop.windows[i].open{fw::invalidate(frame(&shell.desktop.windows[i]).expand(10));}}},
        Action::Drag(id)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);clear_menus(shell);let now=crate::networkhandle::clock_ticks();if shell.desktop.ui_last_title==id&&now.saturating_sub(shell.desktop.ui_last_title_tick)<=8{desktop_toggle_maximize_window(shell,i);fw::invalidate(screen());shell.desktop.ui_last_title=0;}else{shell.desktop.ui_last_title=id;shell.desktop.ui_last_title_tick=now;begin_drag(shell,i,x,y);}}},
        Action::Resize(id,edges)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);clear_menus(shell);let r=frame(&shell.desktop.windows[i]);shell.desktop.ui_resize_edges=edges;shell.desktop.ui_resize_origin=[r.x,r.y,r.w,r.h];shell.desktop.ui_resize_pointer=[x,y];shell.desktop.resizing=Some(i);shell.desktop.dragging=None;}},
        Action::SettingsPage(id,page)=>{LANG_DROPDOWN.store(false,Ordering::Relaxed);WALLPAPER_DROPDOWN.store(false,Ordering::Relaxed);if let Some(i)=window_index(shell,id){let i=focus(shell,i);shell.desktop.windows[i].ui_page=page;shell.desktop.windows[i].ui_scroll=0;shell.desktop.windows[i].editor_status_len=0;fw::invalidate(frame(&shell.desktop.windows[i]));}},
        Action::SettingsRow(id,a)=>{if let Some(i)=window_index(shell,id){focus(shell,i);}if a==0{WALLPAPER_DROPDOWN.store(false,Ordering::Relaxed);LANG_DROPDOWN.store(!LANG_DROPDOWN.load(Ordering::Relaxed),Ordering::Relaxed);fw::invalidate(screen());}
            else if a==27{LANG_DROPDOWN.store(false,Ordering::Relaxed);WALLPAPER_PAGE.store(0,Ordering::Relaxed);WALLPAPER_DROPDOWN.fetch_xor(true,Ordering::Relaxed);fw::invalidate(screen());}
            else{WALLPAPER_DROPDOWN.store(false,Ordering::Relaxed);LANG_DROPDOWN.store(false,Ordering::Relaxed);settings_action(shell,id,a);}},
        Action::WallpaperChoice(id,choice)=>{
            if let Some(i)=window_index(shell,id){focus(shell,i);}
            if choice>=4{let n=crate::wallpaper_store::installed_count();let page=WALLPAPER_PAGE.load(Ordering::Relaxed).min(n.saturating_sub(1)/ADDON_PAGE_SIZE);let count=n.saturating_sub(page*ADDON_PAGE_SIZE).min(ADDON_PAGE_SIZE);if choice<4+count{if let Some(addon)=crate::wallpaper_store::installed_id(page*ADDON_PAGE_SIZE+choice-4){crate::wallpaper_store::choose(addon);}WALLPAPER_DROPDOWN.store(false,Ordering::Relaxed);}else{let next=if choice==4+count{page.saturating_sub(1)}else{(page+1).min(n.saturating_sub(1)/ADDON_PAGE_SIZE)};WALLPAPER_PAGE.store(next,Ordering::Relaxed);}fw::invalidate(screen());return;}
            crate::console::WALLPAPER_CHOICE.store(choice,Ordering::SeqCst);
            WALLPAPER_DROPDOWN.store(false,Ordering::Relaxed);
            if save_wallpaper().is_err(){if let Some(i)=window_index(shell,id){status(shell,i,tr("Hintergrund nur in dieser Sitzung","Wallpaper for this session only"));}}
            fw::invalidate(screen());desktop_mark_dirty(DESKTOP_DIRTY_FULL);
        },
        Action::LanguageChoice(id,lang)=>{if let Some(i)=window_index(shell,id){focus(shell,i);}select_ui_language(shell,lang as u8);LANG_DROPDOWN.store(false,Ordering::Relaxed);fw::invalidate(screen());},
        Action::ExplorerTool(id,a)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);
            if crate::fluent_recycle::is_trash(directory(&shell.desktop.windows[i])) && matches!(a,4|6){
                let w=shell.desktop.windows[i];
                if a==4 {
                    // Copy only the selected leaf while holding LISTINGS.
                    // Recycle restore may itself invalidate LISTINGS.
                    let mut name=[0u8;PATH_LEN];
                    let n={let list=listing(&w);if w.ui_selected>=list.count{0}else{
                        let bytes=entry_name(&list.entries[w.ui_selected].name).as_bytes();
                        name[..bytes.len()].copy_from_slice(bytes);bytes.len()
                    }};
                    if n>0 {if let Ok(leaf)=core::str::from_utf8(&name[..n]){
                        match crate::fluent_recycle::restore(leaf){
                            Ok(())=>{invalidate_listings();fw::invalidate(screen());status(shell,i,tr("Wiederhergestellt","Restored"));},Err(e)=>show_error(shell,i,e)
                        }
                    }}
                } else {begin_dialog(shell,i,7);}
                return;
            }
            match a{0=>go_parent(shell,i),1=>navigate(shell,i,"/"),2=>begin_dialog(shell,i,2),3=>begin_dialog(shell,i,3),4=>copy_selection(shell,i,false),5=>paste_selection(shell,i),6=>copy_selection(shell,i,true),_=>{shell.desktop.windows[i].ui_grid=!shell.desktop.windows[i].ui_grid;shell.desktop.windows[i].ui_scroll=0;fw::invalidate(frame(&shell.desktop.windows[i]));}}}},
        Action::ExplorerNav(id,a)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);if a==3{invalidate_listings();fw::invalidate(frame(&shell.desktop.windows[i]));}else{navigate(shell,i,["/","/games","/SYSTEM"][a.min(2)]);}}},
        Action::Breadcrumb(id,end)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);let w=shell.desktop.windows[i];let path=directory(&w);if end==0{go_parent(shell,i);}else{navigate(shell,i,&path[..end.min(path.len())]);}}},
        Action::ExplorerEntry(id,item)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);shell.desktop.windows[i].ui_selected=item;fw::invalidate(body(&shell.desktop.windows[i]));let now=crate::networkhandle::clock_ticks();if shell.desktop.ui_last_file==id&&shell.desktop.ui_last_file_entry==item&&now.saturating_sub(shell.desktop.ui_last_file_tick)<=8{open_selected(shell,i);shell.desktop.ui_last_file=0;}else{shell.desktop.ui_last_file=id;shell.desktop.ui_last_file_entry=item;shell.desktop.ui_last_file_tick=now;}}},
        Action::EditorTool(id,a)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);match a{0=>fluent_save_editor(shell,i),1=>desktop_editor_copy_selection(shell,i),_=>desktop_editor_paste_clipboard(shell,i)}fw::invalidate(frame(&shell.desktop.windows[i]));}},
        Action::Dialog(id,choice)=>{if let Some(i)=window_index(shell,id){let i=focus(shell,i);dialog_action(shell,i,choice);}},
        Action::Context(choice)=>{
            if !context_enabled(shell,choice){return;}
            let owner=shell.desktop.ui_context_owner;clear_menus(shell);
            if owner==0{
                let selected=DESKTOP_SELECTED.load(Ordering::Relaxed);
                if selected!=NOTHING_SELECTED && selected>0{
                    match choice{
                        0=>open_desktop_item(shell,selected),
                        1=>explorer_on_desktop(shell,selected,Some(1)),
                        2=>desktop_clipboard(shell,selected,false),
                        3=>desktop_clipboard(shell,selected,true),
                        4=>desktop_paste(shell),
                        5=>explorer_on_desktop(shell,NOTHING_SELECTED,Some(3)),
                        6=>explorer_on_desktop(shell,NOTHING_SELECTED,Some(2)),
                        7=>explorer_on_desktop(shell,selected,Some(4)),_=>{}
                    }
                }else{match choice{
                    0=>{open_app(shell,App::Explorer);if let Some(i)=shell.desktop.active{navigate(shell,i,DESKTOP_PATH);}},
                    1=>explorer_on_desktop(shell,NOTHING_SELECTED,Some(3)),
                    2=>explorer_on_desktop(shell,NOTHING_SELECTED,Some(2)),
                    3=>desktop_paste(shell),
                    4=>open_app(shell,App::Settings),
                    5=>open_desktop_item(shell,0),
                    6=>open_performance_monitor(shell),
                    7=>{invalidate_listings();fw::invalidate(screen());},
                    8=>{DESKTOP_BLACK_GUI.fetch_xor(true,Ordering::SeqCst);theme_changed(shell);let _=save_preferences();},_=>{}
                }}
            }
            else if let Some(i)=window_index(shell,owner){let i=focus(shell,i);match choice{0=>open_selected(shell,i),1=>begin_dialog(shell,i,1),2=>copy_selection(shell,i,false),3=>copy_selection(shell,i,true),4=>paste_selection(shell,i),5=>begin_dialog(shell,i,3),6=>begin_dialog(shell,i,2),7=>begin_dialog(shell,i,4),_=>{}}}
        },
        Action::Body(id)=>{if let Some(i)=window_index(shell,id){
            if shell.desktop.windows[i].kind==DesktopWindowKind::Info&&shell.desktop.windows[i].ui_page==10{crate::tic_tac_toe::click(body(&shell.desktop.windows[i]),x,y);fw::invalidate(frame(&shell.desktop.windows[i]));return;}
            if shell.desktop.windows[i].kind==DesktopWindowKind::Info{
                let page=shell.desktop.windows[i].ui_page;let area=body(&shell.desktop.windows[i]);
                if page==13{crate::wallpaper_store::click(area,x,y);fw::invalidate(area);return;}
                if page==14{crate::connect_four::click(area,x,y);fw::invalidate(area);return;}
                if page==15||page==16||page==11{crate::file_apps::click(area,x,y,page==16);fw::invalidate(area);return;}
                if page==0&&credits_rect(&shell.desktop.windows[i]).contains(x,y){let _=desktop_open_editor_window(shell,"/SYSTEM/credits.txt");fw::invalidate(screen());return;}
                if page==12{
                    let mut pick=None;for n in 0..8{if more_app_rect(&shell.desktop.windows[i],n).contains(x,y){pick=Some(n);break;}}
                    if let Some(n)=pick{match n{0=>open_performance_monitor(shell),1=>{crate::file_apps::reset(false);open_info_page(shell,15);},2=>{crate::file_apps::reset(true);open_info_page(shell,16);},3=>{open_app(shell,App::Info);},4=>open_app(shell,App::TicTacToe),5=>{crate::wallpaper_store::open();open_info_page(shell,13);},6=>open_info_page(shell,14),_=>{desktop_open_terminal(shell);if let Some(wi)=shell.desktop.active{if shell.desktop.windows[wi].kind==DesktopWindowKind::Shell{desktop_window_push_line(&mut shell.desktop.windows[wi],"network");desktop_execute_command(shell,wi,"network",0);}}}}}return;
                }
            }
        }if let Some(i)=window_index(shell,id){let i=focus(shell,i);let w=shell.desktop.windows[i];if w.ui_dialog!=0{return;}
            if w.kind==DesktopWindowKind::Editor&&y>=desktop_editor_content_top(&w)*16&&y<frame(&w).bottom().saturating_sub(32){let at=desktop_editor_index_at(&w,x/8,y/16);let w=&mut shell.desktop.windows[i];w.editor_cursor=at;w.editor_sel_anchor=at;w.editor_sel_cursor=at;w.editor_select_active=false;w.editor_mouse_dragging=true;fw::invalidate(body(w));}
            else if w.kind==DesktopWindowKind::Browser{if y/16==w.y+3{desktop_browser_toolbar_click(shell,i,x/8);}else{desktop_browser_body_click(shell,i,x,y);}fw::invalidate(frame(&shell.desktop.windows[i]));}
        }},
        Action::PerfExport(id)=>{
            if let Some(i)=window_index(shell,id){let i=focus(shell,i);
                match export_performance_csv(){Ok(())=>status(shell,i,tr("CSV in /USER gespeichert","CSV saved in /USER")),Err(e)=>show_error(shell,i,e)}
            }
        },
        Action::DesktopItem(item)=>{
            clear_menus(shell);
            // Clicking the wallpaper deliberately transfers keyboard focus from windows.
            shell.desktop.active=None;DESKTOP_SELECTED.store(item,Ordering::Relaxed);
            let now=crate::networkhandle::clock_ticks();
            let is_double=DESKTOP_LAST_INDEX.load(Ordering::Relaxed)==item&&now.saturating_sub(DESKTOP_LAST_TICK.load(Ordering::Relaxed))<=8;
            DESKTOP_LAST_INDEX.store(if is_double{NOTHING_SELECTED}else{item},Ordering::Relaxed);DESKTOP_LAST_TICK.store(now,Ordering::Relaxed);
            if is_double{open_desktop_item(shell,item);}fw::invalidate(screen());
        },
        Action::None=>{clear_menus(shell);DESKTOP_SELECTED.store(NOTHING_SELECTED,Ordering::Relaxed);shell.desktop.active=None;fw::invalidate(screen());},
    }
}

static POINTER_QUEUE:Locked<crate::fluent_input::PointerQueue>=Locked::new(crate::fluent_input::PointerQueue::new());
#[derive(Clone,Copy)]struct QueuedKey{event:InputEvent,repeat:bool}
const EMPTY_KEY:QueuedKey=QueuedKey{event:InputEvent::Printable('\0'),repeat:false};
struct KeyQueue{data:[QueuedKey;384],len:usize}
static KEY_QUEUE:Locked<KeyQueue>=Locked::new(KeyQueue{data:[EMPTY_KEY;384],len:0});
static KEY_QUEUE_OVERFLOWS:AtomicUsize=AtomicUsize::new(0);
pub fn fluent_keyboard_overflows()->usize { KEY_QUEUE_OVERFLOWS.load(Ordering::Relaxed) }
pub(super) fn fluent_enqueue_pointer(left:bool,right:bool,wheel:i8){if let Some((x,y))=console::mouse_pixel_pos(){POINTER_QUEUE.lock().push(crate::fluent_input::PointerEvent{x,y,left,right,wheel});}}
pub(super) fn fluent_enqueue_key(event:InputEvent){
    let mut q=KEY_QUEUE.lock();
    if q.len<q.data.len(){let i=q.len;q.data[i]=QueuedKey{event,repeat:crate::input::repeat_dispatch()};q.len+=1;}
    else {KEY_QUEUE_OVERFLOWS.fetch_add(1,Ordering::Relaxed);}
}
#[derive(Clone,Copy)]struct FluentFileDrag{path:[u8;PATH_LEN],len:usize,start_x:usize,start_y:usize,moved:bool}
static FILE_DRAG:Locked<Option<FluentFileDrag>>=Locked::new(None);
fn file_drag_begin(shell:&Shell,a:Action,x:usize,y:usize){
 let mut path=[0u8;PATH_LEN];let len=match a{
  Action::ExplorerEntry(id,item)=>{let Some(i)=window_index(shell,id)else{return;};if shell.desktop.windows[i].kind!=DesktopWindowKind::FilePicker{return;}explorer_path(&shell.desktop.windows[i],item,&mut path).ok().unwrap_or(0)},
  Action::DesktopItem(item) if item>0&&item!=NOTHING_SELECTED=>desktop_file_path(item-1,&mut path).ok().unwrap_or(0),
  _=>0};if len==0{return;}*FILE_DRAG.lock()=Some(FluentFileDrag{path,len,start_x:x,start_y:y,moved:false});
}
fn file_drag_motion(x:usize,y:usize){let mut d=FILE_DRAG.lock();if let Some(v)=d.as_mut(){if x.abs_diff(v.start_x)>5||y.abs_diff(v.start_y)>5{v.moved=true;console::cursor_set_shape(CursorKind::Move);}}}
fn file_drag_target(shell:&Shell,x:usize,y:usize,out:&mut[u8;PATH_LEN])->Option<usize>{
    // Prefer geometry from the top Explorer window over generic hit-testing.
    // This makes drops work even when the release lands between text/icon hit
    // rectangles and avoids recursively locking the Explorer listing cache.
    if let Some(i)=top_window(shell,x,y){let w=shell.desktop.windows[i];if w.kind==DesktopWindowKind::FilePicker{
        let l=explorer_layout(&w);
        for n in 0..3{if explorer_nav(l,n).expand(6).contains(x,y){let target=match n{0=>"/",1=>"/games",2=>"/SYSTEM",_=>return None};let len=target.len();out[..len].copy_from_slice(target.as_bytes());return Some(len);}}
        let list=listing(&w);for item in w.ui_scroll..list.count.min(w.ui_scroll+visible_entries(&w)){if !list.entries[item].is_dir{continue;}let r=entry_rect(&w,l,item).expand(14);if r.contains(x,y){let name=entry_name(&list.entries[item].name);return join_path(directory(&w),name,out).ok().map(|p|p.len());}}
        if l.list.expand(8).contains(x,y){let d=directory(&w);let n=d.len().min(PATH_LEN);out[..n].copy_from_slice(&d.as_bytes()[..n]);return Some(n);}
    }}
    let hit=current_action_hit(shell,x,y).action;match hit{
      Action::ExplorerNav(_,a)=>{let target=match a{0=>"/",1=>"/games",2=>"/SYSTEM",_=>return None};let n=target.len().min(PATH_LEN);out[..n].copy_from_slice(&target.as_bytes()[..n]);Some(n)},
      Action::ExplorerEntry(id,item)=>{let i=window_index(shell,id)?;let w=shell.desktop.windows[i];if w.kind!=DesktopWindowKind::FilePicker{return None;}let list=listing(&w);if item<list.count&&list.entries[item].is_dir{let name=entry_name(&list.entries[item].name);return join_path(directory(&w),name,out).ok().map(|p|p.len());}let d=directory(&w);let n=d.len().min(PATH_LEN);out[..n].copy_from_slice(&d.as_bytes()[..n]);Some(n)},
      Action::Body(id)=>{let i=window_index(shell,id)?;let w=shell.desktop.windows[i];if w.kind!=DesktopWindowKind::FilePicker{return None;}let d=directory(&w);let n=d.len().min(PATH_LEN);out[..n].copy_from_slice(&d.as_bytes()[..n]);Some(n)},
      Action::DesktopItem(item)=>{if item>0&&item!=NOTHING_SELECTED{let mut p=[0u8;PATH_LEN];if let Ok((n,m))=desktop_file_entry(item-1,&mut p){if m.is_dir{out[..n].copy_from_slice(&p[..n]);return Some(n);}}}let n=DESKTOP_PATH.len().min(PATH_LEN);out[..n].copy_from_slice(&DESKTOP_PATH.as_bytes()[..n]);Some(n)},
      Action::None=>{if top_window(shell,x,y).is_none(){let n=DESKTOP_PATH.len().min(PATH_LEN);out[..n].copy_from_slice(&DESKTOP_PATH.as_bytes()[..n]);Some(n)}else{None}},_=>None}
}

fn file_drag_drop(shell:&mut Shell,x:usize,y:usize){let Some(d)=FILE_DRAG.lock().take()else{return;};if !d.moved{return;}let srcbuf=d.path;let src=core::str::from_utf8(&srcbuf[..d.len]).unwrap_or("");if src.is_empty(){return;}let mut dir=[0u8;PATH_LEN];let Some(dn)=file_drag_target(shell,x,y,&mut dir)else{return;};let target_dir=core::str::from_utf8(&dir[..dn]).unwrap_or("");let leaf=src.rsplit('/').next().unwrap_or("");if target_dir.is_empty()||leaf.is_empty(){return;}let mut dstbuf=[0u8;PATH_LEN];let Ok(dst)=join_path(target_dir,leaf,&mut dstbuf)else{return;};if src==dst{return;}if !may_write(shell,src)||!may_write(shell,dst){return;}if storage::rename_path_checked(src,dst).is_ok(){invalidate_listings();DESKTOP_SELECTED.store(NOTHING_SELECTED,Ordering::Relaxed);fw::invalidate(screen());}
}
fn process_pointer(shell:&mut Shell,e:crate::fluent_input::PointerEvent){
    // The sound slider tracks the pointer independently of window drags.
    if e.left && AUDIO_PROGRESS.load(Ordering::Relaxed)>=85&&audio_track().expand(10).contains(e.x,e.y){
        let r=audio_track();let v=((e.x.saturating_sub(r.x+6)*100)/r.w.saturating_sub(12).max(1)).min(100)as u8;
        if crate::snddrv::volume()!=v{crate::snddrv::set_volume(v);AUDIO_DRAG_DIRTY.store(true,Ordering::Relaxed);fw::invalidate(audio_panel_base());fluent_invalidate_taskbar();}
        shell.mouse_left_prev=true;return;
    }
    if !e.left&&shell.mouse_left_prev&&AUDIO_DRAG_DIRTY.swap(false,Ordering::Relaxed){crate::snddrv::persist_volume();}
    let pressed=e.left&&!shell.mouse_left_prev;let right_pressed=e.right&&!shell.mouse_right_prev;
    shell.mouse_left_prev=e.left;shell.mouse_right_prev=e.right;
    if crate::media::fullscreen(){if pressed{let _=crate::media::fullscreen_pointer(e.x,e.y);fw::invalidate(screen());}return;}

    if let Some(i)=shell.desktop.dragging{
        let w=shell.desktop.windows[i];let b=bar_layout(0).bar;
        shell.desktop.ui_drag_target=[e.x.saturating_sub(shell.desktop.drag_dx).min(screen().w.min(1280).saturating_sub(w.w*8)),e.y.saturating_sub(shell.desktop.drag_dy).min(b.y.min(1024).saturating_sub(w.h*16))];
        if !e.left{commit_drag(shell,i,e.x,e.y);}else{console::cursor_set_shape(CursorKind::Move);}return;
    }
    if let Some(i)=shell.desktop.resizing{resize_window(shell,i,e.x,e.y);if !e.left{shell.desktop.resizing=None;}return;}
    if let Some(idx)=shell.desktop.dragging_entry{
        if e.left{let _=desktop_mouse_drag(shell,e.x/8,e.y/16);console::cursor_set_shape(CursorKind::Move);}
        else{if shell.desktop.dragging_entry_moved{desktop_drop_entry(shell,idx,e.x/8,e.y/16);invalidate_listings();}shell.desktop.dragging_entry=None;shell.desktop.dragging_entry_moved=false;fw::invalidate(screen());console::cursor_set_shape(CursorKind::Arrow);}
        return;
    }
    if e.wheel!=0{
        if let Some(i)=top_window(shell,e.x,e.y){let w=shell.desktop.windows[i];if w.ui_dialog==0{
            let steps=usize::from(e.wheel.unsigned_abs()).min(8);match w.kind{
                DesktopWindowKind::Editor=>{let delta=(steps*3) as isize*if e.wheel>0{-1}else{1};desktop_editor_scroll(&mut shell.desktop.windows[i],delta);},
                DesktopWindowKind::Shell=>desktop_shell_scroll(&mut shell.desktop.windows[i],(steps*3) as isize*if e.wheel>0{1}else{-1}),
                DesktopWindowKind::Settings=>{let l=fw::settings_layout(body(&w));let max=settings_actions(w.ui_page).len().saturating_sub(l.visible_rows);shell.desktop.windows[i].ui_scroll=if e.wheel>0{w.ui_scroll.saturating_sub(steps)}else{w.ui_scroll.saturating_add(steps).min(max)};},
                DesktopWindowKind::FilePicker=>{let max=listing(&w).count.saturating_sub(visible_entries(&w));let step=if w.ui_grid{(explorer_layout(&w).list.w/104).max(1)*steps}else{steps*3};shell.desktop.windows[i].ui_scroll=if e.wheel>0{w.ui_scroll.saturating_sub(step)}else{w.ui_scroll.saturating_add(step).min(max)};},
                DesktopWindowKind::Browser=>{shell.desktop.windows[i].editor_view_line=if e.wheel>0{w.editor_view_line.saturating_sub(steps*3)}else{w.editor_view_line.saturating_add(steps*3)};},DesktopWindowKind::Info=>{shell.desktop.windows[i].shell_scroll=if e.wheel>0{w.shell_scroll.saturating_sub(steps*3)}else{w.shell_scroll.saturating_add(steps*3).min(w.line_count.saturating_sub(1))};},_=>{}
            }fw::invalidate(body(&w));
        }}return;
    }
    if right_pressed{
        clear_menus(shell);let mut owner=0;
        if let Some(i)=top_window(shell,e.x,e.y){let i=focus(shell,i);let w=shell.desktop.windows[i];if w.ui_dialog!=0||w.kind!=DesktopWindowKind::FilePicker{return;}owner=w.terminal_id;
            if let Action::ExplorerEntry(_,item)=current_action_hit(shell,e.x,e.y).action{shell.desktop.windows[i].ui_selected=item;}else{shell.desktop.windows[i].ui_selected=usize::MAX;}
        }
        if owner==0{
            DESKTOP_SELECTED.store(desktop_icon_at(e.x,e.y).unwrap_or(NOTHING_SELECTED),Ordering::Relaxed);
            fw::invalidate(screen());
        }
        shell.desktop.ui_context_owner=owner;shell.desktop.context_px=e.x;shell.desktop.context_py=e.y;shell.desktop.context_menu=true;fw::invalidate(context_rect(shell).expand(10));return;
    }
    let mut hit=current_action_hit(shell,e.x,e.y);
    if pressed {
        if let Some(i)=shell.desktop.active{
            let w=shell.desktop.windows[i];
            if w.open&&w.ui_dialog!=0 && !matches!(hit.action,Action::Dialog(_,_)|Action::SoundButton|Action::SoundVolume|Action::SoundMute|Action::NetworkButton){
                crate::snddrv::play(crate::snddrv::Sound::Dialog);fw::invalidate(dialog_rect(&w));return;
            }
        }
        if shell.desktop.context_menu&&!context_rect(shell).contains(e.x,e.y){clear_menus(shell);hit=current_action_hit(shell,e.x,e.y);}
        if shell.desktop.start_menu_open&&!menu_rect().contains(e.x,e.y)&&!bar_layout(0).bar.contains(e.x,e.y){clear_menus(shell);hit=current_action_hit(shell,e.x,e.y);}
        file_drag_begin(shell,hit.action,e.x,e.y);fw::point_at(hit.rect,true);dispatch_action(shell,hit.action,e.x,e.y);
    }else if e.left{file_drag_motion(e.x,e.y);
        if let Some(i)=shell.desktop.active{let w=shell.desktop.windows[i];if w.kind==DesktopWindowKind::Editor&&w.editor_mouse_dragging{
            let top=desktop_editor_content_top(&w)*16;let bottom=(w.y+w.h-2)*16;if e.y<top{desktop_editor_scroll(&mut shell.desktop.windows[i],-1);}else if e.y>=bottom{desktop_editor_scroll(&mut shell.desktop.windows[i],1);}
            let w=&mut shell.desktop.windows[i];let at=desktop_editor_index_at(w,e.x/8,e.y/16);w.editor_cursor=at;w.editor_sel_cursor=at;w.editor_select_active=at!=w.editor_sel_anchor;fw::invalidate(body(w));
        }}
    }else{file_drag_drop(shell,e.x,e.y);for w in &mut shell.desktop.windows{w.editor_mouse_dragging=false;}}
    if shell.desktop.dragging.is_none()&&shell.desktop.resizing.is_none(){let hit=current_action_hit(shell,e.x,e.y);fw::point_at(hit.rect,e.left);console::cursor_set_shape(hit.cursor);}
}

pub(super) fn fluent_draw_window_chrome(win:&DesktopWindow,active:bool){
    let r=frame(win);let p=fw::palette();
    fw::rounded(r,if fw::ORIGINAL.load(Ordering::Relaxed){10}else{4},p.surface,Some(p.border));
    fw::rounded(Rect::new(r.x+1,r.y+1,r.w.saturating_sub(2),28),4,p.sidebar,None);
    fw::fill(Rect::new(r.x+1,r.y+14,r.w.saturating_sub(2),14),p.sidebar);
    fw::fill(Rect::new(r.x+10,r.y+28,r.w.saturating_sub(20),1),p.border);
    if win.kind==DesktopWindowKind::Info&&win.ui_page==9{yoshu_ball(Rect::new(r.x+14,r.y+5,24,24),false);}else{fw::title_icon(Rect::new(r.x+7,r.y,22,28),if win.kind==DesktopWindowKind::Info{match win.ui_page{10=>Icon::Game,12=>Icon::Apps,13=>Icon::WallpaperStore,14=>Icon::ConnectFour,15=>Icon::File,16=>Icon::Folder,_=>app_icon(app_for(win.kind))}}else{app_icon(app_for(win.kind))});}
    let mut title=TextBuf::<80>::new();let name=if win.kind==DesktopWindowKind::Info&&win.ui_page==13{"Wallpaper Store"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==14{"Vier Gewinnt - Yrengo"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==15{"PNG Viewer"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==16{"ZIP Extractor"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==12{tr("Weitere Apps","More Apps")}else if win.kind==DesktopWindowKind::Info&&win.ui_page==11{"PNG Viewer"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==10{"Tic-Tac-Toe"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==9{"Yoshu Assistant"}else if win.kind==DesktopWindowKind::Info&&win.ui_page==8{tr("Leistungsmonitor","Performance Monitor")}else{app_label(app_for(win.kind))};
    let _=write!(title,"{}{}",name,if win.editor_dirty{" *"}else{""});
    if fw::ORIGINAL.load(Ordering::Relaxed){fw::text(Rect::new(r.x+34,r.y,r.w.saturating_sub(145),28),title.as_str(),p.text);}else{fw::centered(Rect::new(r.x+104,r.y,r.w.saturating_sub(208),28),title.as_str(),if active{p.text}else{p.muted});}
    for n in 0..3{
        let button=title_control(win,n);let (a,down)=fw::state(button);
        if a>0||down{let c=if n==2{fw::mix(p.sidebar,p.danger,if down{255}else{a})}else if down{p.pressed}else{fw::mix(p.sidebar,p.hover,a)};fw::rounded(button.inset(5),3,c,None);}
        let color=if n==2&&(a>0||down){[255,255,255]}else{p.text};let cx=button.x+button.w/2;let cy=button.y+14;
        let line=|x1:isize,y1:isize,x2:isize,y2:isize|console::gfx_draw_ui_line_rgb(x1,y1,x2,y2,color[0],color[1],color[2]);
        match n{0=>{line(cx as isize-4,cy as isize-2,cx as isize,cy as isize+2);line(cx as isize,cy as isize+2,cx as isize+4,cy as isize-2);},1=>{let d=if win.maximized{-1}else{1};line(cx as isize-4,cy as isize+2*d,cx as isize,cy as isize-2*d);line(cx as isize,cy as isize-2*d,cx as isize+4,cy as isize+2*d);},_=>{line(cx as isize-4,cy as isize-4,cx as isize+4,cy as isize+4);line(cx as isize+4,cy as isize-4,cx as isize-4,cy as isize+4);}}
    }
}

fn open_info_page(shell:&mut Shell,page:usize){if !shell.desktop.windows.iter().any(|w|!w.open){return;}desktop_open_info_window(shell);if let Some(i)=shell.desktop.active{if shell.desktop.windows[i].kind==DesktopWindowKind::Info{shell.desktop.windows[i].ui_page=page;fw::invalidate(frame(&shell.desktop.windows[i]));}}}
pub(super) fn credits_rect(win:&DesktopWindow)->Rect{let b=body(win);Rect::new(b.right().saturating_sub(104),b.y+2,96,26)}
fn more_app_rect(win:&DesktopWindow,i:usize)->Rect{
    let b=body(win);let gap=10usize;let cols=2usize;let cw=b.w.saturating_sub(gap*3)/cols;let ch=b.h.saturating_sub(74).saturating_sub(gap*3)/4;
    Rect::new(b.x+gap+(i%cols)*(cw+gap),b.y+54+(i/cols)*(ch+gap),cw,ch)
}
pub(super) fn fluent_draw_more_apps(win:&DesktopWindow){
    let b=body(win);let p=fw::palette();fw::label(Rect::new(b.x+12,b.y+10,b.w.saturating_sub(24),24),tr("Weitere Apps","More Apps"));
    fw::muted(Rect::new(b.x+12,b.y+32,b.w.saturating_sub(24),18),tr("Werkzeuge und Diagnose","Utilities and diagnostics"));
    let labels=[tr("Leistungsmonitor","Performance Monitor"),"PNG Viewer","ZIP Extractor",tr("Systeminfo","System Info"),"Tic-Tac-Toe","Wallpaper Store","Vier Gewinnt",tr("Netzwerkdiagnose","Network Diagnostics")];
    for i in 0..8{let r=more_app_rect(win,i);let(a,down)=fw::state(r);let bg=if down{p.pressed}else{fw::mix(p.surface,p.hover,a)};fw::rounded(r,6,bg,Some(p.border));fw::icon(Rect::new(r.x+12,r.y+18,30,30),match i{0|3=>Icon::Info,1=>Icon::File,2=>Icon::Folder,4=>Icon::Game,5=>Icon::WallpaperStore,6=>Icon::ConnectFour,_=>Icon::Terminal});fw::text(Rect::new(r.x+52,r.y+8,r.w.saturating_sub(62),r.h.saturating_sub(16)),labels[i],p.text);}
}

pub(super) fn fluent_draw_editor(win:&DesktopWindow,active:bool){
    let f=frame(win);let p=fw::palette();let path=if win.editor_path_len==0{tr("Unbenannt","Untitled")}else{directory(win)};
    fw::muted(Rect::new(f.x+12,f.y+42,f.w.saturating_sub(24),20),path);
    for (i,s) in [tr("Speichern","Save"),tr("Kopieren","Copy"),tr("Einfügen","Paste")].iter().enumerate(){fw::button(editor_tool(win,i),s,i==0);}
    let left=win.x+1;let right=win.x+win.w-2;let top=desktop_editor_content_top(win);let bottom=win.y+win.h-3;
    let width=win.w.saturating_sub(2).max(1);let first=win.editor_view_line;let last=first+bottom.saturating_sub(top);
    let selection=desktop_editor_selection_range(win);let(mut visual_row,mut i)=edt_row_start(win,first,width);let mut col=0usize;let mut caret=None;
    // The fixed document cell geometry is deliberately unchanged; toolbar,
    // status and titles use the working .075 proportional UI renderer.
    while i<=win.editor_len&&visual_row<=last {
        let next=if i<win.editor_len{edt_decode(win,i)}else{None};
        if col>=width&&next.map(|d|d.ch!='\n').unwrap_or(true){visual_row+=1;col=0;}
        if active&&i==win.editor_cursor&&visual_row>=first&&visual_row<=last{caret=Some((left+col.min(width-1),top+visual_row-first));}
        let Some(ch)=next else{break;};
        if ch.ch=='\n'{visual_row+=1;col=0;i+=ch.byte_len;continue;}
        if visual_row>=first&&visual_row<=last{
            let x=left+col;let y=top+visual_row-first;
            if let Some((a,b))=selection{if i>=a&&i<b{fw::fill(Rect::new(x*8,y*16,8,16),fw::mix(p.surface,p.accent,90));}}
            console::set_cell(x,y,Some(ch.ch));
        }
        col+=1;i+=ch.byte_len;
    }
    if let Some((x,y))=caret{if x<=right&&y<=bottom{gui_draw_text_caret(x,y);}}
    let footer=Rect::new(f.x+8,f.bottom().saturating_sub(29),f.w.saturating_sub(16),22);fw::fill(footer,p.sidebar);
    let(line,column)=desktop_editor_cursor_line_col(win);let mut msg=TextBuf::<128>::new();
    if win.editor_status_len>0{let _=write!(msg,"{}  |  ",status_text(win));}
    let _=write!(msg,"Ln {}, Col {}  /  {} B{}",line+1,column+1,win.editor_len,if win.editor_dirty{tr("  - geaendert","  - modified")}else{""});
    fw::muted(Rect::new(footer.x+6,footer.y,footer.w.saturating_sub(12),footer.h),msg.as_str());
}

fn rtc_date_mez()->Option<(u8,u8,u16)>{crate::tls_clock::date()}

pub(super) fn fluent_key_event(event:InputEvent)->bool{
    let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return false;}
    let Some(i)=shell.desktop.active else{
        let sel=DESKTOP_SELECTED.load(Ordering::Relaxed);
        if sel!=NOTHING_SELECTED {
            match event {
                InputEvent::Enter=>open_desktop_item(&mut shell,sel),
                InputEvent::CtrlC=>desktop_clipboard(&mut shell,sel,false),
                InputEvent::CtrlK=>desktop_clipboard(&mut shell,sel,true),
                InputEvent::CtrlV=>desktop_paste(&mut shell),
                _=>{}
            }
        }else if event==InputEvent::CtrlV {desktop_paste(&mut shell);}
        return true;
    };
    // Ordinary EDT/Terminal/Browser typing is handled by process_desktop_event.
    // Avoid cloning the multi-KiB DesktopWindow on every single keystroke.
    let active=&shell.desktop.windows[i];
    if active.open && !active.minimized && active.ui_dialog==0
        && matches!(active.kind,DesktopWindowKind::Shell|DesktopWindowKind::Editor|DesktopWindowKind::Browser) {
        return false;
    }
    let w=shell.desktop.windows[i];if !w.open||w.minimized{return true;}
    if w.ui_dialog!=0{
        // Script chooser is not a text editor: never mutate its hidden path.
        if matches!(w.ui_dialog,8|9) {
            if event==InputEvent::Enter||(w.ui_dialog==9&&event==InputEvent::Printable(' ')) { dialog_action(&mut shell,i,0); }
            return true;
        }
        if w.ui_dialog==10{
            match event{
                InputEvent::Enter=>dialog_action(&mut shell,i,3),
                InputEvent::Printable(ch) if ch.is_ascii_digit()=>{let d=ch as u8-b'0';let w=&mut shell.desktop.windows[i];let mut c=w.cursor.min(7);if c==2||c==5{c+=1;}if c<8{w.input[c]=b'0'+d;w.cursor=if c==1||c==4||c==7{c+1}else{c+1};if w.cursor==2||w.cursor==5{w.cursor+=1;}}},
                InputEvent::Backspace=>{let w=&mut shell.desktop.windows[i];let mut c=w.cursor.min(8);if c==3||c==6{c-=1;}if c>0{c-=1;if c==2||c==5{c-=1;}if c<8{w.input[c]=b'0';w.cursor=c;}}},
                InputEvent::Left=>{let w=&mut shell.desktop.windows[i];let mut c=w.cursor.min(8);if c>0{c-=1;if c==2||c==5{c-=1;}w.cursor=c;}},
                InputEvent::Right=>{let w=&mut shell.desktop.windows[i];let mut c=w.cursor.min(7);if c==1||c==4||c==7{c+=1;}else{c+=1;}if c==2||c==5{c+=1;}w.cursor=c.min(8);},_=>{}
            }
            fw::invalidate(frame(&shell.desktop.windows[i]));return true;
        }
        match event{
            InputEvent::Enter=>dialog_action(&mut shell,i,0),
            InputEvent::Printable(ch) if matches!(w.ui_dialog,1|2|3|5)=>{if ch.is_control(){return true;}
                let w=&mut shell.desktop.windows[i];if w.ui_input_all{w.input_len=0;w.cursor=0;w.ui_input_all=false;}
                let mut utf=[0u8;4];let encoded=ch.encode_utf8(&mut utf).as_bytes();let at=w.cursor.min(w.input_len);let end=w.input_len;
                if end+encoded.len()<w.input.len(){w.input.copy_within(at..end,at+encoded.len());w.input[at..at+encoded.len()].copy_from_slice(encoded);w.input_len+=encoded.len();w.cursor=at+encoded.len();}
            },
            InputEvent::Backspace=>{let w=&mut shell.desktop.windows[i];if w.ui_input_all{w.input_len=0;w.cursor=0;w.ui_input_all=false;}else if w.cursor>0{let start=crate::text::prev_char_boundary(&w.input[..w.input_len],w.cursor);let end=w.input_len;let at=w.cursor;w.input.copy_within(at..end,start);w.input_len-=at-start;w.cursor=start;}},
            InputEvent::CtrlC=>{if w.ui_input_all{let n=w.input_len.min(DESKTOP_TEXT_CLIP_CAP);shell.desktop.text_clipboard[..n].copy_from_slice(&w.input[..n]);shell.desktop.text_clipboard_len=n;}},
            InputEvent::CtrlV=>{let text=shell.desktop.text_clipboard;let n=shell.desktop.text_clipboard_len.min(text.len());let w=&mut shell.desktop.windows[i];if w.ui_input_all{w.input_len=0;w.cursor=0;w.ui_input_all=false;}let value=core::str::from_utf8(&text[..n]).unwrap_or("");for ch in value.chars(){if ch.is_control(){continue;}let mut bytes=[0u8;4];let enc=ch.encode_utf8(&mut bytes).as_bytes();if w.input_len+enc.len()>=w.input.len(){break;}let at=w.cursor;let end=w.input_len;w.input.copy_within(at..end,at+enc.len());w.input[at..at+enc.len()].copy_from_slice(enc);w.input_len+=enc.len();w.cursor+=enc.len();}},
            InputEvent::Left=>{let w=&mut shell.desktop.windows[i];w.ui_input_all=false;w.cursor=crate::text::prev_char_boundary(&w.input[..w.input_len],w.cursor);},
            InputEvent::Right=>{let w=&mut shell.desktop.windows[i];w.ui_input_all=false;w.cursor=crate::text::next_char_boundary(&w.input[..w.input_len],w.cursor);},_=>{}
        }
        if shell.desktop.windows[i].open {
            if matches!(event,InputEvent::Printable(_)|InputEvent::Backspace|InputEvent::Left|InputEvent::Right)
                && matches!(w.ui_dialog,1|2|3|5) {
                let d=dialog_rect(&shell.desktop.windows[i]);
                fw::invalidate(Rect::new(d.x+12,d.y+46,d.w.saturating_sub(24),32));
            } else {fw::invalidate(frame(&shell.desktop.windows[i]));}
        }
        return true;
    }
    if event==InputEvent::CtrlH{return false;}
    if w.kind==DesktopWindowKind::FilePicker{
        if event==InputEvent::Enter {open_selected(&mut shell,i);return true;}
        let list_count=listing(&w).count;match event{
            InputEvent::Backspace=>go_parent(&mut shell,i),
            InputEvent::CtrlC=>copy_selection(&mut shell,i,false),InputEvent::CtrlV|InputEvent::CtrlK=>paste_selection(&mut shell,i),
            InputEvent::Up|InputEvent::Down|InputEvent::Left|InputEvent::Right=>{if list_count>0{let cols=if w.ui_grid{(explorer_layout(&w).list.w/104).max(1)}else{1};let step=if matches!(event,InputEvent::Up|InputEvent::Down){cols}else{1};let current=if w.ui_selected<list_count{w.ui_selected}else{0};let selected=if w.ui_selected>=list_count{0}else if matches!(event,InputEvent::Up|InputEvent::Left){current.saturating_sub(step)}else{current.saturating_add(step).min(list_count-1)};let visible=visible_entries(&w).max(1);let target=&mut shell.desktop.windows[i];target.ui_selected=selected;if selected<target.ui_scroll{target.ui_scroll=selected;}else if selected>=target.ui_scroll+visible{target.ui_scroll=selected+1-visible;}}},_=>{}
        }
        if shell.desktop.windows[i].open{fw::invalidate(body(&shell.desktop.windows[i]));}return true;
    }
    if w.kind==DesktopWindowKind::Info && w.ui_page==9 {
        match event {
            InputEvent::Printable(ch)=>{if !ch.is_control(){let mut bytes=[0u8;4];let b=ch.encode_utf8(&mut bytes).as_bytes();let w=&mut shell.desktop.windows[i];if w.input_len+b.len()<w.input.len(){w.input[w.input_len..w.input_len+b.len()].copy_from_slice(b);w.input_len+=b.len();}}},
            InputEvent::Backspace=>{let w=&mut shell.desktop.windows[i];if w.input_len>0{w.input_len=crate::text::prev_char_boundary(&w.input[..w.input_len],w.input_len);}},
            InputEvent::Enter=>yoshu_enter(&mut shell,i),
            _=>{}
        }
        if matches!(event,InputEvent::Printable(_)|InputEvent::Backspace){yoshu_input_dirty(&shell.desktop.windows[i]);}
        else{fw::invalidate(body(&shell.desktop.windows[i]));}return true;
    }
    if w.kind==DesktopWindowKind::Info{
        match event{InputEvent::Up=>shell.desktop.windows[i].shell_scroll=w.shell_scroll.saturating_sub(1),InputEvent::Down=>shell.desktop.windows[i].shell_scroll=w.shell_scroll.saturating_add(1).min(w.line_count.saturating_sub(1)),InputEvent::CtrlH=>return false,_=>{}}
        fw::invalidate(body(&w));return true;
    }
    if w.kind==DesktopWindowKind::Settings{
        match event{InputEvent::Left=>{shell.desktop.windows[i].ui_page=w.ui_page.saturating_sub(1);shell.desktop.windows[i].ui_scroll=0;},InputEvent::Right=>{shell.desktop.windows[i].ui_page=(w.ui_page+1).min(7);shell.desktop.windows[i].ui_scroll=0;},InputEvent::Up=>shell.desktop.windows[i].ui_scroll=w.ui_scroll.saturating_sub(1),InputEvent::Down=>{let max=settings_actions(w.ui_page).len().saturating_sub(fw::settings_layout(body(&w)).visible_rows);shell.desktop.windows[i].ui_scroll=(w.ui_scroll+1).min(max);},_=>{}}
        fw::invalidate(body(&shell.desktop.windows[i]));return true;
    }
    false
}
fn shortcut(shell:&mut Shell,s:crate::input::UiShortcut){
    use crate::input::UiShortcut as S;
    // Shortcuts finish an in-progress cached drag before changing window order.
    if let Some(i)=shell.desktop.dragging{let(x,y)=console::mouse_pixel_pos().unwrap_or((0,0));commit_drag(shell,i,x,y);}
    if s==S::StartMenu{toggle_start(shell,false);return;}
    if s==S::Yoshu{yoshu_open(shell,false);return;}
    if s==S::Screenshot{let _=crate::screenshot::capture();return;}
    if s==S::Escape{if crate::media::fullscreen(){crate::media::set_fullscreen(false);fw::invalidate(screen());return;}if shell.desktop.start_menu_open||shell.desktop.context_menu{clear_menus(shell);return;}if let Some(i)=shell.desktop.active{let w=&mut shell.desktop.windows[i];if w.ui_dialog!=0{if w.ui_dialog==9{crate::kosmjs::dismiss_alert();}if w.ui_dialog==10{TIME_EDIT_FREEZE.store(false,Ordering::SeqCst);}w.ui_dialog=0;w.ui_close_after_save=false;fw::invalidate(frame(w));}w.editor_mouse_dragging=false;}shell.desktop.resizing=None;return;}
    if s==S::NextWindow{let (order,count)=desktop_taskbar_order(shell);if count>0{let current=shell.desktop.active.and_then(|i|order[..count].iter().position(|&n|n==i)).unwrap_or(count-1);let i=order[(current+1)%count];clear_menus(shell);focus(shell,i);}return;}
    let Some(i)=shell.desktop.active else{
        let selected=DESKTOP_SELECTED.load(Ordering::Relaxed);
        if selected!=NOTHING_SELECTED && selected>0 {
            match s {S::Rename=>explorer_on_desktop(shell,selected,Some(1)),S::Cut=>desktop_clipboard(shell,selected,true),_=>{}}
        }
        return;
    };let w=shell.desktop.windows[i];if !w.open{return;}
    if w.ui_dialog==9{if s==S::CloseWindow{dialog_action(shell,i,0);}return;}
    if w.ui_dialog!=0&&s==S::Cut {if w.ui_input_all{let n=w.input_len.min(DESKTOP_TEXT_CLIP_CAP);shell.desktop.text_clipboard[..n].copy_from_slice(&w.input[..n]);shell.desktop.text_clipboard_len=n;let w=&mut shell.desktop.windows[i];w.input_len=0;w.cursor=0;w.ui_input_all=false;fw::invalidate(frame(w));}return;}
    match s{
        S::CloseWindow=>fluent_request_close(shell,i),
        S::Rename if w.kind==DesktopWindowKind::FilePicker=>begin_dialog(shell,i,1),
        S::Cut if w.kind==DesktopWindowKind::FilePicker=>copy_selection(shell,i,true),
        S::Cut if w.kind==DesktopWindowKind::Editor=>{desktop_editor_copy_selection(shell,i);desktop_editor_delete_selection(&mut shell.desktop.windows[i]);fw::invalidate(frame(&shell.desktop.windows[i]));},
        S::SelectAll=>{let w=&mut shell.desktop.windows[i];if w.ui_dialog!=0{w.ui_input_all=true;}else if w.kind==DesktopWindowKind::Editor{w.editor_sel_anchor=0;w.editor_sel_cursor=w.editor_len;w.editor_select_active=w.editor_len>0;}fw::invalidate(frame(w));},_=>{}
    }
}

fn tooltip_for(shell:&Shell)->Option<(&'static str,Rect)>{
    if !fw::tooltip_ready()||shell.desktop.start_menu_open||shell.desktop.context_menu||shell.desktop.dragging.is_some()||shell.desktop.resizing.is_some(){return None;}
    let(x,y)=console::mouse_pixel_pos()?;let hit=current_action_hit(shell,x,y);
    let text=match hit.action{Action::Task(i)=>{let(e,n)=task_entries(shell);if i<n{app_label(e[i].app)}else{""}},Action::Start=>"KosmOS",Action::ExplorerTool(_,i)=>[tr("Zurück","Back"),tr("Start","Home"),tr("Neuer Ordner","New folder"),tr("Neue Datei","New file"),tr("Kopieren","Copy"),tr("Einfügen","Paste"),tr("Ausschneiden","Cut"),tr("Ansicht","View")][i.min(7)],Action::Title(_,0)=>tr("Minimieren","Minimize"),Action::Title(_,1)=>tr("Maximieren / Wiederherstellen","Maximize / Restore"),Action::Title(_,2)=>tr("Schließen","Close"),_=>""};
    if text.is_empty(){return None;}let s=screen();let width=console::gfx_proportional_text_width(text)+24;let b=bar_layout(0).bar;let y=if hit.rect.y>=b.y{b.y.saturating_sub(36)}else{hit.rect.bottom()+6};
    Some((text,Rect::new(hit.rect.x.min(s.w.saturating_sub(width+4)),y.min(b.y.saturating_sub(32)),width,30)))
}
static TOOLTIP_OPACITY:AtomicUsize=AtomicUsize::new(0);
static TOOLTIP_LINGER:Locked<Option<(&'static str,Rect)>>=Locked::new(None);
fn sync_tooltip(shell:&mut Shell){
    let wanted=tooltip_for(shell);
    let r=wanted.map(|(_,r)|r).unwrap_or(Rect::EMPTY);
    let previous=shell.desktop.ui_tooltip;
    if r!=previous {fw::invalidate(previous.expand(2));fw::invalidate(r.expand(2));shell.desktop.ui_tooltip=r;}
    let old_alpha=TOOLTIP_OPACITY.load(Ordering::Relaxed);
    let alpha=if wanted.is_some(){old_alpha.saturating_add(64).min(255)}else{old_alpha.saturating_sub(64)};
    if let Some(item)=wanted{*TOOLTIP_LINGER.lock()=Some(item);}
    let displayed={*TOOLTIP_LINGER.lock()};
    if old_alpha!=alpha {
        TOOLTIP_OPACITY.store(alpha,Ordering::Relaxed);
        if let Some((_,rect))=displayed{fw::invalidate(rect.expand(2));}
    }
    if alpha==0 && wanted.is_none(){*TOOLTIP_LINGER.lock()=None;}
}
// Hit testing and window motion never probe firmware or storage for battery
// information. Refresh once per second on the main loop, then use atomics.
// Performance Monitor 1.0. The RAM value is explicitly BOOT-MAP RESERVED RAM;
// Heap requested-byte accounting is separate from the boot memory map. No fabricated CPU load.
static MON_RAM_RESERVED:AtomicU64=AtomicU64::new(0);
static MON_RAM_PEAK:AtomicU64=AtomicU64::new(0);
static MON_CPU_MHZ:AtomicUsize=AtomicUsize::new(0);
static MON_CPU_LIVE:AtomicBool=AtomicBool::new(false);
static MON_TEMPERATURE:AtomicU64=AtomicU64::new(u64::MAX);
// each record: reserved MiB, MHz, temperature (0.1 C, 0xffff unknown).
static MON_SAMPLES:Locked<([u16;48],[u16;48],[u16;48],usize,usize)>=Locked::new(([0u16;48],[0u16;48],[u16::MAX;48],0,0));
fn monitor_sample(){
    let ram=crate::ramhandle::used_bytes().unwrap_or(0);
    MON_RAM_RESERVED.store(ram,Ordering::Relaxed);
    MON_RAM_PEAK.fetch_max(ram,Ordering::Relaxed);
    let (mhz,live)=crate::cpuhandle::clock_sample().unwrap_or((0,false));
    let mhz=mhz as usize;
    MON_CPU_MHZ.store(mhz,Ordering::Relaxed);
    MON_CPU_LIVE.store(live,Ordering::Relaxed);
    let temperature=crate::thermal::temperature_millic();
    MON_TEMPERATURE.store(temperature.map(|x|x as u64).unwrap_or(u64::MAX),Ordering::Relaxed);
    let mut history=MON_SAMPLES.lock();let index=history.3;
    history.0[index]=(ram/1048576).min(u16::MAX as u64) as u16;
    history.1[index]=mhz.min(u16::MAX as usize) as u16;
    history.2[index]=temperature.map(|t|(t.max(0) as u32/100).min((u16::MAX as u32 - 1)) as u16).unwrap_or(u16::MAX);
    history.3=(index+1)%48;history.4=(history.4+1).min(48);
}
fn open_performance_monitor(shell:&mut Shell){
    open_app(shell,App::Info);
    if let Some(i)=shell.desktop.active{if shell.desktop.windows[i].open && shell.desktop.windows[i].kind==DesktopWindowKind::Info{shell.desktop.windows[i].ui_page=8;fw::invalidate(frame(&shell.desktop.windows[i]));}}
    monitor_sample();
}
pub(super) fn fluent_draw_performance(win:&DesktopWindow){
    let b=body(win);let p=fw::palette();if b.w<100||b.h<100{return;}
    fw::button(performance_export_rect(win),tr("CSV exportieren","Export CSV"),false);
    fw::label(Rect::new(b.x+12,b.y+5,b.w.saturating_sub(24),26),tr("Systemleistung","System performance"));
    fw::muted(Rect::new(b.x+12,b.y+31,b.w.saturating_sub(24),20),tr("Live-Messwerte aus dem Kernel","Live measurements from the kernel"));
    let gap=10;let width=b.w.saturating_sub(36+gap)/2;let cols=2;let card_h=76;
    let reserved=MON_RAM_RESERVED.load(Ordering::Relaxed);
    let peak=MON_RAM_PEAK.load(Ordering::Relaxed);
    let total=crate::ramhandle::total_bytes().unwrap_or(0);
    let mhz=MON_CPU_MHZ.load(Ordering::Relaxed);
    let temp=MON_TEMPERATURE.load(Ordering::Relaxed);
    for i in 0..4{
        let r=Rect::new(b.x+12+(i%cols)*(width+gap),b.y+64+(i/cols)*(card_h+10),width,card_h);
        if r.right()>b.right()||r.bottom()>b.bottom(){continue;}
        fw::card(r);
        let title=match i{0=>tr("RAM reserviert","Reserved RAM"),1=>tr("Reservierungs-Peak","Reserved peak"),2=>if mhz==0{tr("CPU-Takt","CPU clock")}else if MON_CPU_LIVE.load(Ordering::Relaxed){tr("CPU-Takt (live)","CPU clock (live)")}else{tr("CPU-Basistakt","CPU base clock")},_=>tr("CPU-Temperatur","CPU temperature")};
        fw::muted(Rect::new(r.x+10,r.y+6,r.w.saturating_sub(20),22),title);
        let mut value=TextBuf::<48>::new();match i{
            0=>{let _=write!(value,"{} MiB / {} MiB",reserved/1048576,total/1048576);},
            1=>{let _=write!(value,"{} MiB",peak/1048576);},
            2=>{if mhz>0{let _=write!(value,"{} MHz",mhz);}else{let _=value.write_str("N/A");}},
            _=>{if temp!=u64::MAX{let _=write!(value,"{}.{:01} °C",temp/1000,(temp%1000)/100);}else{let _=value.write_str("N/A");}},
        }
        fw::label(Rect::new(r.x+10,r.y+32,r.w.saturating_sub(20),28),value.as_str());
    }
    let graph_y=b.y+64+2*(card_h+10)+8;
    if graph_y+80<b.bottom(){
        let area=Rect::new(b.x+12,graph_y,b.w.saturating_sub(24),92);
        fw::card(area);fw::muted(Rect::new(area.x+10,area.y+5,area.w.saturating_sub(20),20),tr("RAM-Reservierung (letzte 48 Messungen)","RAM reserved (last 48 samples)"));
        let history=MON_SAMPLES.lock();let count=history.4;
        if count>1{
            let mut highest=1u16;for i in 0..count{highest=highest.max(history.0[i]);}
            let height=48usize;let width=area.w.saturating_sub(26).max(1);
            for j in 1..count{
                let a=(history.3+48-count+j-1)%48;let d=(history.3+48-count+j)%48;
                let x1=area.x+13+(j-1)*width/47;let x2=area.x+13+j*width/47;
                let y1=area.y+75-(history.0[a] as usize*height/highest as usize);
                let y2=area.y+75-(history.0[d] as usize*height/highest as usize);
                console::gfx_draw_line_rgb(x1 as isize,y1 as isize,x2 as isize,y2 as isize,p.accent[0],p.accent[1],p.accent[2]);
            }
        }
    }
    fw::muted(Rect::new(b.x+12,b.bottom().saturating_sub(45),b.w.saturating_sub(24),20),crate::futro_gpu::status());
    let mut heap=TextBuf::<96>::new();
    #[cfg(target_os="none")] {let (used,peak,cap)=crate::tls_heap::usage();let _=write!(heap,"Heap: {} / {} KiB; peak {} KiB",used/1024,cap/1024,peak/1024);}
    #[cfg(not(target_os="none"))] let _=heap.write_str("Boot memory map (host test)");
    fw::muted(Rect::new(b.x+12,b.bottom().saturating_sub(23),b.w.saturating_sub(24),20),if win.editor_status_len>0{status_text(win)}else{heap.as_str()});
}
fn performance_export_rect(w:&DesktopWindow)->Rect{let b=body(w);Rect::new(b.right().saturating_sub(132),b.y+5,120,30)}
fn export_performance_csv()->Result<(),FsError>{
    let history=MON_SAMPLES.lock();
    let mut csv=TextBuf::<2048>::new();let _=csv.write_str("sample,reserved_mib,cpu_mhz,temp_deci_c\n");
    for i in 0..history.4{
        let idx=(history.3+48-history.4+i)%48;
        if history.2[idx]==u16::MAX{
            let _=write!(csv,"{},{},{},NA\n",i,history.0[idx],history.1[idx]);
        }else{
            let _=write!(csv,"{},{},{},{}\n",i,history.0[idx],history.1[idx],history.2[idx]);
        }
    }
    drop(history);
    for i in 0..100 {
        let mut path=TextBuf::<32>::new();let _=write!(path,"/USER/perf{:02}.csv",i);
        let p=path.as_str();
        // Never overwrite the user's old measurements.
        match storage::file_meta(p){Ok(_)=>continue,Err(FsError::NotFound)=>return storage::write_file(p,csv.as_str().as_bytes()),Err(e)=>return Err(e)}
    }
    Err(FsError::NoSpace)
}

static UI_BATTERY_SHOWN:AtomicBool=AtomicBool::new(false);
static UI_BATTERY_PERCENT:AtomicUsize=AtomicUsize::new(usize::MAX);
static UI_BATTERY_CHARGING:AtomicBool=AtomicBool::new(false);
fn refresh_fluent_battery(){
    let state=crate::batteryhandle::refresh_cached();
    let shown=desktop_is_vm()||state.present||state.percent.is_some();
    let percent=state.percent.map(usize::from).unwrap_or(usize::MAX);
    let old_shown=UI_BATTERY_SHOWN.swap(shown,Ordering::Relaxed);
    let old_percent=UI_BATTERY_PERCENT.swap(percent,Ordering::Relaxed);
    let old_charge=UI_BATTERY_CHARGING.swap(state.charging,Ordering::Relaxed);
    if let Some(p)=state.percent{update_power_save_from_battery(p,state.charging);}
    if old_shown!=shown||old_percent!=percent||old_charge!=state.charging{fluent_invalidate_taskbar();}
}
static SETTINGS_START_SHELL:AtomicBool=AtomicBool::new(false);
static SETTINGS_USED_BYTES:AtomicU64=AtomicU64::new(u64::MAX);
static LAST_CLOCK_MINUTE:AtomicUsize=AtomicUsize::new(usize::MAX);
static MEDIA_LAST_GEN:AtomicU64=AtomicU64::new(0);
/// Present media independently of the 20-Hz desktop timer. media::poll() uses
/// a 33-ms TSC cadence; this path therefore permits ~30-Hz presentation while
/// keeping normal keyboard/mouse dispatch ahead of the expensive redraw.
pub(super) fn fluent_media_poll_fast(){
    if crate::scrndrv::energy_saver_active()||!crate::media::active(){return;}
    let generation=crate::media::presentation_generation();
    if generation==MEDIA_LAST_GEN.load(Ordering::Relaxed){return;}
    let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
    MEDIA_LAST_GEN.store(generation,Ordering::Relaxed);
    if crate::media::fullscreen(){fw::invalidate(screen());}
    else{for w in &shell.desktop.windows{if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Browser{let r=browser_media_body(w);if r.w>0&&r.h>0{fw::invalidate(r);}}}}
    drop(shell);
    fluent_render_dirty();
}
pub(super) fn fluent_tick(){
    if crate::scrndrv::energy_saver_active(){return;}
    let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
    yoshu_setup_tick(&mut shell);
    yoshu_tick(&mut shell);
    fw::tick_hover();sync_tooltip(&mut shell);
    let current=crate::networkhandle::clock_ticks();
    if intro_active(){fw::invalidate(screen());}else{crate::picturecompress::clear_intro();if INTRO_TICK.load(Ordering::Relaxed)!=u64::MAX {
        INTRO_TICK.store(u64::MAX,Ordering::SeqCst);fw::invalidate(screen());
    }}
    // Sliding panels animate in 20%-steps; only their small rectangles redraw.
    let progress=AUDIO_PROGRESS.load(Ordering::Relaxed);
    let opening=AUDIO_OPEN.load(Ordering::Relaxed);
    let next=if opening{(progress+20).min(100)}else{progress.saturating_sub(20)};
    if next!=progress{AUDIO_PROGRESS.store(next,Ordering::Relaxed);fw::invalidate(audio_panel_base().expand(8));}
    let _=current;
    if shell.desktop.click_ticks%20==0 {
        fluent_ensure_desktop_dirs();
        refresh_fluent_battery();
        monitor_sample();
        if shell.desktop.windows.iter().any(|w|w.open&&!w.minimized&&w.kind==DesktopWindowKind::Info&&w.ui_page==8){
            for w in &shell.desktop.windows{if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Info&&w.ui_page==8{fw::invalidate(body(w));}}
        }
        let minute=rtc_time_mez().map(|(h,m)|h as usize*60+m as usize).unwrap_or(usize::MAX-1);
        if LAST_CLOCK_MINUTE.swap(minute,Ordering::Relaxed)!=minute{fluent_invalidate_taskbar();}
        if shell.desktop.windows.iter().any(|w|w.open&&!w.minimized&&w.kind==DesktopWindowKind::Settings&&w.ui_page==6){SETTINGS_USED_BYTES.store(storage::used_bytes().unwrap_or(u64::MAX),Ordering::Relaxed);}
    }
}
static LAST_FRAME_TICK:AtomicU64=AtomicU64::new(u64::MAX);
static LAST_FRAME_TSC:AtomicU64=AtomicU64::new(0);
pub(super) fn fluent_poll(){
    if crate::scrndrv::energy_saver_active(){return;}
    {let mut s=SHELL.lock();fluent_sync_browser_alert(&mut s);}
    // Prioritize queued keystrokes over expensive pointer repaint work.
    let (keys,n)={let mut q=KEY_QUEUE.lock();let n=q.len;q.len=0;(q.data,n)};
    KEY_BATCH_ACTIVE.store(true,Ordering::Relaxed);
    for k in &keys[..n]{crate::input::set_repeat_dispatch(k.repeat);let desktop={SHELL.lock().mode==ShellMode::Desktop};if desktop{process_desktop_event(k.event);if matches!(k.event,InputEvent::Enter){invalidate_listings();}}else{handle_event(k.event);}crate::input::set_repeat_dispatch(false);}
    KEY_BATCH_ACTIVE.store(false,Ordering::Relaxed);
    if crate::webaccess::form_flush_reflow(false){
        let shell=SHELL.lock();if shell.mode==ShellMode::Desktop{for w in &shell.desktop.windows{if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Browser&&w.ui_page==1{fw::invalidate(body(w));}}}
    }
    let (pointer_events,pn)=POINTER_QUEUE.lock().drain();
    {let mut shell=SHELL.lock();if shell.mode==ShellMode::Desktop{for e in &pointer_events[..pn]{process_pointer(&mut shell,*e);}}}
    let bits=crate::input::take_shortcuts();
    {
        let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
        use crate::input::UiShortcut as S;
        for s in [S::Rename,S::Cut,S::Escape,S::SelectAll,S::NextWindow,S::CloseWindow,S::StartMenu,S::Yoshu,S::Screenshot]{if bits&(1usize<<(s as u8))!=0{shortcut(&mut shell,s);}}
        sync_tooltip(&mut shell);
        advance_reveal(&mut shell);
    }
    let prepare={let s=SHELL.lock();s.desktop.ui_drag_prepare&&s.desktop.dragging.is_some()};
    if prepare {
        fluent_render_full();
        let mut shell=SHELL.lock();
        if let Some(i)=shell.desktop.dragging{
            let w=shell.desktop.windows[i];let r=frame(&w);let b=bar_layout(0).bar;
            let captured=console::desktop_drag_cache_capture_window(r.x,r.y,r.w,r.h,b.y);
            if captured{
                console::begin_bulk_draw();let s=screen();
                if console::desktop_backbuffer_begin_pixels(0,0,s.w,s.h){console::with_clip_pixels(0,0,s.w,s.h,||draw_scene(&shell,Some(w.terminal_id)));shell.desktop.ui_drag_cached=console::desktop_drag_cache_capture_background();}
                if !shell.desktop.ui_drag_cached{console::desktop_backbuffer_cancel();}
                console::end_bulk_draw();
            }
            shell.desktop.ui_drag_prepare=false;
        }
    }
    let dragging={let shell=SHELL.lock();shell.desktop.dragging.map(|i|(i,shell.desktop.ui_drag_target,shell.desktop.ui_drag_cached))};
    if let Some((i,target,cached))=dragging {
        if cached&&console::desktop_drag_cache_present(target[0],target[1]){return;}
        // Oversized/unusual framebuffer: keep complete-content live rendering,
        // coalesced to the most recent pointer position. Never fall back to an outline.
        let mut shell=SHELL.lock();shell.desktop.ui_drag_cached=false;console::desktop_drag_cache_end();let old=frame(&shell.desktop.windows[i]);let w=&mut shell.desktop.windows[i];w.x=target[0]/8;w.y=target[1]/16;let new=frame(w);if new!=old{fw::invalidate(old.expand(10).union(new.expand(10)));}
    }
    // At 20 PIT Hz, one composite per tick is sufficient for UI text/hover.
    // Renderless main-loop iterations keep reading USB reports promptly; each
    // new key still updates the backing desktop state immediately.
    let now=crate::networkhandle::clock_ticks();
    let mhz=INTRO_MHZ.load(Ordering::Relaxed);
    // 30 FPS while animating (with a measured TSC clock), otherwise fall
    // back to the old reliable 20 Hz PIT gate. Clean frames cost no redraw.
    if mhz>0 {
        let t=hires_tsc();let prev=LAST_FRAME_TSC.load(Ordering::Relaxed);
        let budget=(mhz.saturating_mul(1_000_000)/30).max(1);
        if t.saturating_sub(prev)>=budget {
            LAST_FRAME_TSC.store(t,Ordering::Relaxed);
            if intro_active(){fw::invalidate(screen());}
            fluent_render_dirty();
        }
    } else if LAST_FRAME_TICK.swap(now,Ordering::Relaxed)!=now {
        fluent_render_dirty();
    }
}

pub(super) fn fluent_draw_scene_clipped(shell:&Shell,x:usize,y:usize,w:usize,h:usize){
    console::with_clip_pixels(x*8,y*16,w*8,h*16,||draw_scene(shell,None));
}

// Yoshu is maintained in its own module, not inline in FluentWave.

pub(super) fn fluent_save_setup_appearance(dark:bool,motion:bool,wallpaper:usize)->Result<(),FsError>{
 DESKTOP_BLACK_GUI.store(dark,Ordering::Relaxed);fw::DARK.store(dark,Ordering::Relaxed);
 fw::MOTION.store(motion,Ordering::Relaxed);console::WALLPAPER_CHOICE.store(wallpaper.min(crate::wallpaper::CHOICE_COUNT-1),Ordering::Relaxed);
 // Setup has no desktop-icon toggle; keep the standard desktop useful even
 // when this is the first preference write of a fresh installation.
 fw::DESKTOP_ICONS.store(true,Ordering::Relaxed);
 save_preferences()?;save_wallpaper()
}

// The existing window-modal routing blocks clicks/typing underneath the alert.
pub(super) fn fluent_sync_browser_alert(shell:&mut Shell){
 if shell.mode!=ShellMode::Desktop{return;}
 if !crate::kosmjs::alert_pending(){
  for w in &mut shell.desktop.windows{if w.kind==DesktopWindowKind::Browser&&w.ui_dialog==9{w.ui_dialog=0;fw::invalidate(frame(w));}}
  return;
 }
 if shell.desktop.windows.iter().any(|w|w.open&&w.kind==DesktopWindowKind::Browser&&w.ui_dialog==9){return;}
 if let Some(i)=shell.desktop.windows.iter().rposition(|w|w.open&&!w.minimized&&w.kind==DesktopWindowKind::Browser){
  let i=focus(shell,i);shell.desktop.windows[i].ui_dialog=9;fw::invalidate(frame(&shell.desktop.windows[i]));
 }
}

#[cfg(test)] mod browser_dialog_tests {
 use super::*;
 #[test] fn js_updates_keep_scroll_and_alert_is_modal(){
  use bootloader_api::info::{FrameBuffer,FrameBufferInfo,PixelFormat};
  let(sw,sh)=(1024usize,768usize);let pixels=std::boxed::Box::leak(std::vec![0u8;sw*sh*4].into_boxed_slice());let ptr=pixels.as_mut_ptr();
  unsafe{console::init(FrameBuffer::new(ptr as u64,FrameBufferInfo{byte_len:sw*sh*4,width:sw,height:sh,pixel_format:PixelFormat::Rgb,bytes_per_pixel:4,stride:sw}));}
  fw::DARK.store(false,Ordering::Relaxed);LANG_US.store(false,Ordering::Relaxed);
  crate::browser::navigate("about:parsertest");
  let mut source=[0u8;8192];let n=crate::webaccess::body_copy(0,&mut source);let src=&source[..n];
  let (update,alert)={let d=crate::dom::lock();let mut update=None;let mut alert=None;
   for i in 0..d.node_len{match crate::dom::find_attr(&d,i as u16,b"onclick",src){Some(b"showValues()")=>update=Some(i as u16),Some(b"alertTest()")=>alert=Some(i as u16),_=>{}}}(update.unwrap(),alert.unwrap())};
  {
   let mut shell=SHELL.lock();shell.mode=ShellMode::Desktop;shell.auth_state=AuthState::Ready;
   for w in &mut shell.desktop.windows{*w=DesktopWindow::empty();}
   shell.desktop.windows[0]=DesktopWindow{open:true,kind:DesktopWindowKind::Browser,x:4,y:3,w:116,h:40,terminal_id:1,editor_view_line:7,ui_page:1,..DesktopWindow::empty()};shell.desktop.active=Some(0);
   desktop_browser_set_address(&mut shell.desktop.windows[0],"about:parsertest");shell.desktop.windows[0].editor_view_line=7;
   crate::webaccess::form_focus_node(update);desktop_browser_form_activate(&mut shell,0);
   assert_eq!(shell.desktop.windows[0].editor_view_line,7);assert!(!crate::kosmjs::alert_pending());
   let mut rendered=[0u8;8192];let len=crate::browser_engine::rendered_copy(0,&mut rendered);
   assert!(core::str::from_utf8(&rendered[..len]).unwrap().contains("Eingabe: KosmOS"));
   let lines=crate::browser_engine::visual_len();
   crate::webaccess::form_focus_node(alert);desktop_browser_form_activate(&mut shell,0);
   assert_eq!(shell.desktop.windows[0].editor_view_line,7);assert_eq!(shell.desktop.windows[0].ui_dialog,9);
   assert_eq!(crate::browser_engine::visual_len(),lines);assert!(crate::kosmjs::alert_pending());
   let w=shell.desktop.windows[0];let ok=dialog_button(&w,0);assert!(matches!(current_action_hit(&shell,ok.x+8,ok.y+8).action,Action::Dialog(1,0)));
   let d=dialog_rect(&w);assert!(matches!(current_action_hit(&shell,d.x+5,d.y+5).action,Action::Body(1)));
   let b=console::desktop_backbuffer_begin_full();console::begin_bulk_draw();console::gfx_colorwave_rect(0,0,sw,sh);draw_window(&w,true,sw/8,sh/16,"/",&shell.tetris,0,false);fluent_draw_dialog(&w);console::end_bulk_draw();if b{console::desktop_backbuffer_present();}
   if let Ok(dir)=std::env::var("KOSMOS_RENDER_DIR"){let bytes=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)};let mut out=std::format!("P6\n{} {}\n255\n",sw,sh).into_bytes();for px in bytes.chunks_exact(4){out.extend_from_slice(&px[..3]);}std::fs::write(std::format!("{dir}/browser-alert.ppm"),out).unwrap();}
  }
  let before={SHELL.lock().desktop.windows[0].input};
  assert!(fluent_key_event(InputEvent::Printable('x')));assert!(fluent_key_event(InputEvent::Backspace));
  {let s=SHELL.lock();assert_eq!(s.desktop.windows[0].input,before);assert_eq!(s.desktop.windows[0].ui_dialog,9);}
  assert!(fluent_key_event(InputEvent::Enter));
  {let s=SHELL.lock();assert_eq!(s.desktop.windows[0].ui_dialog,0);assert_eq!(s.desktop.windows[0].editor_view_line,7);}
  assert!(!crate::kosmjs::alert_pending());
  // An empty alert still opens and the pointer OK path dismisses it.
  {let mut d=crate::dom::lock();crate::kosmjs::execute_event_handler(src,&mut d,b"alert('')");}
  {let mut s=SHELL.lock();fluent_sync_browser_alert(&mut s);assert_eq!(s.desktop.windows[0].ui_dialog,9);dialog_action(&mut s,0,0);assert_eq!(s.desktop.windows[0].ui_dialog,0);s.mode=ShellMode::Shell;}
  assert!(!crate::kosmjs::alert_pending());
 }
}
