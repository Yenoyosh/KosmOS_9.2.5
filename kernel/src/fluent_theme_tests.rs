//! Render the real desktop renderer into a host framebuffer for visual QA.
use super::*;
#[test]
fn render_desktop_theme(){
    use bootloader_api::info::{FrameBuffer,FrameBufferInfo,PixelFormat};
    let(sw,sh)=(1280usize,800usize);
    let pixels=std::boxed::Box::leak(std::vec![0u8;sw*sh*4].into_boxed_slice());let ptr=pixels.as_mut_ptr();
    unsafe{console::init(FrameBuffer::new(ptr as u64,FrameBufferInfo{byte_len:sw*sh*4,width:sw,height:sh,pixel_format:PixelFormat::Rgb,bytes_per_pixel:4,stride:sw}));}
    TIME_EDIT_FREEZE.store(true,Ordering::Relaxed);TIME_EDIT_H.store(16,Ordering::Relaxed);TIME_EDIT_M.store(20,Ordering::Relaxed);
    fw::DATE.store(false,Ordering::Relaxed);fw::COMPACT_BAR.store(true,Ordering::Relaxed);fw::DESKTOP_ICONS.store(true,Ordering::Relaxed);
    INTRO_TICK.store(u64::MAX,Ordering::Relaxed);INTRO_SECONDS.store(0,Ordering::Relaxed);
    {
        let mut lists=LISTINGS.lock();
        lists[0]=Listing::empty();lists[0].owner=250;lists[0].path_len=DESKTOP_PATH.len();lists[0].path[..DESKTOP_PATH.len()].copy_from_slice(DESKTOP_PATH.as_bytes());lists[0].valid=true;
        let l=&mut lists[1];*l=Listing::empty();l.owner=1;l.path[0]=b'/';l.path_len=1;l.valid=true;
        for(i,(name,dir,size))in [("SYSTEM",true,0),("USER",true,0),("games",true,0),("Notizen.txt",false,1024)].iter().enumerate(){
            l.entries[i]=EMPTY_META;l.entries[i].name[..name.len()].copy_from_slice(name.as_bytes());l.entries[i].is_dir=*dir;l.entries[i].len=*size;
        }l.count=4;
    }
    let mut shell=SHELL.lock();shell.mode=ShellMode::Desktop;shell.auth_state=AuthState::Ready;
    for w in &mut shell.desktop.windows{*w=DesktopWindow::empty();}
    shell.desktop.windows[0]=DesktopWindow{open:true,kind:DesktopWindowKind::FilePicker,x:7,y:4,w:100,h:34,terminal_id:1,..DesktopWindow::empty()};
    shell.desktop.windows[1]=DesktopWindow{open:true,kind:DesktopWindowKind::Settings,x:64,y:16,w:88,h:29,terminal_id:2,ui_page:1,..DesktopWindow::empty()};
    shell.desktop.active=Some(1);
    for case in 0..5{
        let dark=case==1||case==2;fw::ORIGINAL.store(case==2,Ordering::Relaxed);
        if case==3{shell.desktop.windows[0].kind=DesktopWindowKind::Shell;shell.desktop.windows[0].line_count=1;let text=b"Aa Bb Cc gypq 0123456789 -> Baseline";shell.desktop.windows[0].lines[0][..text.len()].copy_from_slice(text);shell.desktop.windows[0].line_lens[0]=text.len();shell.desktop.windows[1].kind=DesktopWindowKind::Info;shell.desktop.windows[1].ui_page=10;}
        if case==4{shell.desktop.windows[1].kind=DesktopWindowKind::Settings;shell.desktop.windows[1].ui_page=0;begin_time_dialog(&mut shell,1);}

        fw::DARK.store(dark,Ordering::Relaxed);DESKTOP_BLACK_GUI.store(dark,Ordering::Relaxed);
        apply_desktop_font();desktop_apply_text_colors();console::begin_bulk_draw();let buffered=console::desktop_backbuffer_begin_full();draw_scene(&shell,None);console::end_bulk_draw();if buffered{console::desktop_backbuffer_present();}
        if let Ok(dir)=std::env::var("KOSMOS_RENDER_DIR"){
            let bytes=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)};
            let mut out=std::format!("P6\n{sw} {sh}\n255\n").into_bytes();for p in bytes.chunks_exact(4){out.extend_from_slice(&p[..3]);}
            std::fs::write(std::format!("{dir}/desktop-{}.ppm",match case{0=>"light",1=>"dark",2=>"original",3=>"game-terminal",_=>"clock"}),out).unwrap();
        }
    }
    TIME_EDIT_FREEZE.store(false,Ordering::Relaxed);fw::ORIGINAL.store(false,Ordering::Relaxed);
}
