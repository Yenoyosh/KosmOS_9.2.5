// Native setup controller. All input and painting run in the main loop.
struct SetupUi { fields:[[u8;AUTH_MAX_LEN];3], lens:[usize;3], focus:usize, dropdown:bool, reveal:bool, error:&'static str, dark:bool, motion:bool, wallpaper:usize }
impl SetupUi {const fn new()->Self{Self{fields:[[0;AUTH_MAX_LEN];3],lens:[0;3],focus:0,dropdown:false,reveal:false,error:"",dark:false,motion:true,wallpaper:3}}}
fn setup_screen(s:AuthState)->bool{matches!(s,AuthState::SetupChooseLanguage|AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode|AuthState::SetupAppearance|AuthState::SetupChooseInstallDir|AuthState::SetupChooseStartMode|AuthState::SetupRemoveUsbBeforeReboot|AuthState::SetupCopyFailChoice|AuthState::SetupUefiFileInstallConfirm|AuthState::SetupKosmfsEraseChoice)}
fn setup_content()->(usize,usize,usize,usize){let(x,y,w,h)=crate::setup_visual::geometry();(x+if w>=700{w*42/100}else{32},y+80,if w>=700{w*58/100-40}else{w-64},h)}
fn setup_lang()->usize{if LANG_TS.load(Ordering::Relaxed){2}else if LANG_US.load(Ordering::Relaxed){1}else{0}}
fn setup_draw(shell:&Shell){
 use crate::setup_visual as v;
 v::stop();v::set_dark(shell.setup_ui.dark);let b=v::begin();let(x,y,w,h)=v::geometry();let(fx,fy,fw,_)=setup_content();let state=shell.auth_state;
 if w>=700{crate::picturecompress::intro(false,|data|{if !data.is_empty(){console::gfx_rgba_scaled(x+w/5-72,y+h/2-88,144,144,192,192,data);}});v::text(x+40,y+h/2+65,"Der Retro-Kosmos",v::muted());}
 if w<700{v::text(x+28,y+48,"Der Retro-Kosmos",v::muted());}
 let(title,help)=match state{
 AuthState::SetupAppearance=>(tr("Darstellung","Appearance"),tr("Wähle deinen persönlichen Kosmos.","Make KosmOS your own.")),
 AuthState::SetupChooseLanguage=>(tr("Sprache auswählen","Choose your language"),tr("Wähle die Sprache für KosmOS.","Choose the language for KosmOS.")),
 AuthState::SetupAskPassword|AuthState::SetupConfirmPassword=>(tr("Passwort festlegen","Create your password"),tr("Passwort eingeben und bestätigen.","Enter and confirm your password.")),
 AuthState::SetupAskBackupCode=>(tr("Backup-Resetcode","Recovery code"),tr("Optional: zum Zurücksetzen des Passworts.","Optional: recover access if you forget your password.")),
 AuthState::SetupRemoveUsbBeforeReboot=>(tr("Installation abgeschlossen","Installation complete"),tr("USB-Stick entfernen und neu starten.","Remove the USB stick, then restart.")),
 AuthState::SetupUefiFileInstallConfirm=>(tr("KosmOS installieren","Install KosmOS"),tr("Ersetzt den Bootbereich der internen SSD.","Replaces the internal SSD boot partition.")),
 AuthState::SetupKosmfsEraseChoice=>(tr("Dateien behalten","Keep your files"),tr("Weiter behält alle vorhandenen Dateien.","Continue keeps all existing files.")),
 AuthState::SetupCopyFailChoice=>(tr("Installation fehlgeschlagen","Installation failed"),tr("Weiter startet vom Stick, ohne Installation.","Continue runs from USB without installation.")),
 _=>(tr("Laufwerk auswählen","Choose a drive"),tr("Laufwerksbuchstabe oder Nummer eingeben.","Enter a drive letter or number."))};
 v::text(fx,fy,title,v::text_color());v::text(fx,fy+36,help,v::muted());
 if state==AuthState::SetupChooseLanguage{
  let names=["Deutsch","English (US)","Taushiro"];
  v::button(fx,fy+85,fw,names[setup_lang()],false,shell.setup_ui.focus==0);
  v::text(fx+fw-24,fy+98,"v",v::BLUE);
  if shell.setup_ui.dropdown{for(i,name)in names.iter().enumerate(){v::button(fx,fy+129+i*42,fw,name,i==setup_lang(),false);}}
 }else if state==AuthState::SetupAppearance{setup_draw_appearance(shell);
 }else if matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode){
  setup_draw_fields(shell,true);
 }else if matches!(state,AuthState::SetupUefiFileInstallConfirm|AuthState::SetupKosmfsEraseChoice|AuthState::SetupChooseInstallDir){
  v::text(fx,fy+78,match state{AuthState::SetupUefiFileInstallConfirm=>"INSTALL UEFI",AuthState::SetupKosmfsEraseChoice=>"ERASE KOSMFS",_=>"C / D / 0 / 1"},v::muted());
  console::gfx_round_rect_rgb(fx,fy+104,fw,43,7,v::input_color(),Some(v::BLUE));v::text(fx+12,fy+118,core::str::from_utf8(&shell.buffer[..shell.len]).unwrap_or(""),v::text_color());
  if state==AuthState::SetupKosmfsEraseChoice{v::text(fx,fy+167,tr("ERASE KOSMFS löscht ALLE Dateien!","ERASE KOSMFS deletes ALL files!"),[182,50,58]);}
  if state==AuthState::SetupUefiFileInstallConfirm{v::text(fx,fy+167,tr("Zum Bestätigen den Text oben eingeben.","Type the text above to confirm."),v::muted());}
 }
 if !shell.setup_ui.error.is_empty(){v::text(fx,y+h-95,shell.setup_ui.error,[182,50,58]);}
 if setup_can_back(state){v::button(x+28,y+h-65,112,tr("Zurück","Back"),false,shell.setup_ui.focus==3);}
 if state==AuthState::SetupChooseLanguage{console::gfx_round_rect_rgb(x+28,y+h-65,112,40,9,[241,244,249],None);v::text(x+51,y+h-53,tr("Zurück","Back"),[171,182,199]);}
 let next=if state==AuthState::SetupRemoveUsbBeforeReboot{tr("Neu starten","Restart")}else if state==AuthState::SetupAskBackupCode&&shell.setup_ui.lens[2]==0{tr("Überspringen","Skip")}else{tr("Weiter","Continue")};v::button(x+w-168,y+h-65,140,next,true,shell.setup_ui.focus==4);
 v::end(b);
}
fn setup_back(shell:&mut Shell){
 shell.setup_ui.error="";shell.setup_ui.focus=0;shell.setup_ui.dropdown=false;
 shell.auth_state=match shell.auth_state{AuthState::SetupAskPassword|AuthState::SetupConfirmPassword=>AuthState::SetupAppearance,AuthState::SetupAppearance=>AuthState::SetupChooseLanguage,AuthState::SetupAskBackupCode=>AuthState::SetupAskPassword,AuthState::SetupUefiFileInstallConfirm=>{let _=handle_auth_input(shell,"SKIP");shell.auth_state},_=>shell.auth_state};
}
fn setup_advance(shell:&mut Shell){
 shell.setup_ui.error="";shell.setup_ui.dropdown=false;
 match shell.auth_state{
 AuthState::SetupChooseLanguage=>{shell.auth_state=AuthState::SetupAppearance;shell.setup_ui.focus=0;},
 AuthState::SetupAppearance=>{shell.auth_state=AuthState::SetupAskPassword;shell.setup_ui.focus=0;},
 AuthState::SetupAskPassword|AuthState::SetupConfirmPassword=>{
  if shell.setup_ui.lens[0]==0{shell.setup_ui.error=tr("Bitte ein Passwort eingeben.","Enter a password.");return;}
  if shell.setup_ui.lens[0]!=shell.setup_ui.lens[1]||shell.setup_ui.fields[0]!=shell.setup_ui.fields[1]{shell.setup_ui.error=tr("Die Passwörter stimmen nicht überein.","The passwords do not match.");return;}
  shell.auth_state=AuthState::SetupAskBackupCode;shell.setup_ui.focus=0;shell.setup_ui.reveal=false;
 },
 AuthState::SetupAskBackupCode=>{
  let pw=core::str::from_utf8(&shell.setup_ui.fields[0][..shell.setup_ui.lens[0]]).unwrap_or("");
  let code=core::str::from_utf8(&shell.setup_ui.fields[2][..shell.setup_ui.lens[2]]).unwrap_or("");
  if pw.is_empty()||!save_auth_password(pw)||(!code.is_empty()&&!save_backup_reset_code(code))||!save_start_mode_shell_only(false)||fluent_save_setup_appearance(shell.setup_ui.dark,shell.setup_ui.motion,shell.setup_ui.wallpaper).is_err(){shell.setup_ui.error=tr("Speichern fehlgeschlagen. Bitte erneut versuchen.","Could not save. Please try again.");return;}
  crate::hsh::encode(pw,&mut shell.auth_password);shell.auth_password_len=crate::hsh::ENCODED_LEN;
  let _=save_selected_font("sans");let _=console::set_font_style("sans");let _=storage::write_file(INTRO_MARKER_PATH,b"done\n");
  shell.setup_ui=SetupUi::new();shell.buffer.fill(0);shell.len=0;shell.cursor=0;shell.auth_state=AuthState::Ready;run_autostart_scripts(shell);enter_desktop_mode(shell);
 },
 _=>{
  let bytes=shell.buffer;let n=shell.len;let value=core::str::from_utf8(&bytes[..n]).unwrap_or("");
  let value=if shell.auth_state==AuthState::SetupCopyFailChoice{"yes"}else{value};
  let old=shell.auth_state;console::capture_begin();let _=handle_auth_input(shell,value);let mut captured=[0u8;2048];let _=console::capture_end(&mut captured);crate::setup_visual::stop();if shell.auth_state==old{shell.setup_ui.error=tr("Bitte die Eingabe prüfen.","Please check your input.");}
  shell.buffer.fill(0);shell.len=0;shell.cursor=0;
 }
 }
}
fn setup_key(shell:&mut Shell,event:InputEvent){
 let state=shell.auth_state;let old_focus=shell.setup_ui.focus;let old_error=shell.setup_ui.error;let was_empty=shell.setup_ui.lens[2]==0;
 match event{
 InputEvent::Left|InputEvent::Right|InputEvent::Up|InputEvent::Down|InputEvent::Printable(' ') if state==AuthState::SetupAppearance&&shell.setup_ui.focus<3=>{match shell.setup_ui.focus{0=>shell.setup_ui.dark=!shell.setup_ui.dark,1=>shell.setup_ui.wallpaper=(shell.setup_ui.wallpaper+1)%crate::wallpaper::CHOICE_COUNT,_=>shell.setup_ui.motion=!shell.setup_ui.motion}},
 InputEvent::Printable('\t') if state==AuthState::SetupAppearance=>{shell.setup_ui.focus=(shell.setup_ui.focus+1)%5;},
 InputEvent::Printable('\u{19}') if state==AuthState::SetupAppearance=>{shell.setup_ui.focus=(shell.setup_ui.focus+4)%5;},
 InputEvent::Enter if state==AuthState::SetupAppearance&&shell.setup_ui.focus<3=>{match shell.setup_ui.focus{0=>shell.setup_ui.dark=!shell.setup_ui.dark,1=>shell.setup_ui.wallpaper=(shell.setup_ui.wallpaper+1)%crate::wallpaper::CHOICE_COUNT,_=>shell.setup_ui.motion=!shell.setup_ui.motion}},
 InputEvent::Printable('\u{19}')=>{shell.setup_ui.focus=match shell.setup_ui.focus{0=>4,4=>3,3 if matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword)=>1,_=>0};},
 InputEvent::Printable('\t')=>{shell.setup_ui.focus=match shell.setup_ui.focus{0 if matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword)=>1,0|1=>3,3=>4,_=>0};},
 InputEvent::Up|InputEvent::Down if state==AuthState::SetupChooseLanguage=>{let d=if matches!(event,InputEvent::Up){2}else{1};select_ui_language(shell,((setup_lang()+d)%3) as u8);shell.setup_ui.dropdown=true;},
 InputEvent::Enter=>{if shell.setup_ui.dropdown{shell.setup_ui.dropdown=false;}else if shell.setup_ui.focus==3{setup_back(shell);}else if shell.setup_ui.focus==0&&matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword){shell.setup_ui.focus=1;}else{setup_advance(shell);}},
 InputEvent::Printable(ch) if !ch.is_control()=>{
  if matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode)&&shell.setup_ui.focus<2{
   let i=if state==AuthState::SetupAskBackupCode{2}else{shell.setup_ui.focus};let mut b=[0;4];let s=ch.encode_utf8(&mut b).as_bytes();let n=shell.setup_ui.lens[i];if n+s.len()<=AUTH_MAX_LEN{shell.setup_ui.fields[i][n..n+s.len()].copy_from_slice(s);shell.setup_ui.lens[i]+=s.len();shell.setup_ui.error="";}else{shell.setup_ui.error=tr("Maximale Eingabelänge erreicht.","Maximum input length reached.");}
  }else if matches!(state,AuthState::SetupUefiFileInstallConfirm|AuthState::SetupKosmfsEraseChoice|AuthState::SetupChooseInstallDir){let mut b=[0;4];let s=ch.encode_utf8(&mut b).as_bytes();let n=shell.len;if n+s.len()<shell.buffer.len(){shell.buffer[n..n+s.len()].copy_from_slice(s);shell.len+=s.len();shell.cursor=shell.len;}}
 },
 InputEvent::Backspace=>{if matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode)&&shell.setup_ui.focus<2{let i=if state==AuthState::SetupAskBackupCode{2}else{shell.setup_ui.focus};let old=shell.setup_ui.lens[i];let n=prev_char_boundary(&shell.setup_ui.fields[i][..old],old);shell.setup_ui.fields[i][n..].fill(0);shell.setup_ui.lens[i]=n;}else{let n=prev_char_boundary(&shell.buffer[..shell.len],shell.len);shell.buffer[n..].fill(0);shell.len=n;shell.cursor=n;}},
 _=>{}
 }
 if shell.setup_ui.focus==3&&!setup_can_back(shell.auth_state){shell.setup_ui.focus=4;}
 shell.cursor_visible=true;
 let partial=state==shell.auth_state&&old_focus==shell.setup_ui.focus&&old_error==shell.setup_ui.error&&was_empty==(shell.setup_ui.lens[2]==0)&&matches!(state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode);
 SETUP_REDRAW.fetch_max(if partial{1}else{2},Ordering::Relaxed);
}
fn setup_click(shell:&mut Shell,px:usize,py:usize){
 let(x,y,w,h)=crate::setup_visual::geometry();let(fx,fy,fw,_)=setup_content();
 let hit=|xx:usize,yy:usize,ww:usize,hh:usize|px>=xx&&px<xx+ww&&py>=yy&&py<yy+hh;
 if shell.auth_state==AuthState::SetupChooseLanguage{
  if shell.setup_ui.dropdown{for i in 0..3{if hit(fx,fy+129+i*42,fw,40){select_ui_language(shell,i as u8);shell.setup_ui.dropdown=false;setup_draw(shell);return;}}}
  if hit(fx,fy+85,fw,40){shell.setup_ui.dropdown=!shell.setup_ui.dropdown;setup_draw(shell);return;}
 }
 if shell.auth_state==AuthState::SetupAppearance{let cw=(fw-12)/2;
  if hit(fx,fy+64,cw,76){shell.setup_ui.dark=false;}else if hit(fx+cw+12,fy+64,cw,76){shell.setup_ui.dark=true;}
  else if hit(fx,fy+146,cw,76){shell.setup_ui.wallpaper=0;}else if hit(fx+cw+12,fy+146,cw,76){shell.setup_ui.wallpaper=1;}
  else if hit(fx,fy+230,cw,76){shell.setup_ui.wallpaper=2;}else if hit(fx+cw+12,fy+230,cw,76){shell.setup_ui.wallpaper=3;}
  else if hit(fx,fy+316,fw,40){shell.setup_ui.motion=!shell.setup_ui.motion;}
  else if hit(x+28,y+h-65,112,40){setup_back(shell);}else if hit(x+w-168,y+h-65,140,40){setup_advance(shell);}
  setup_draw(shell);return;
 }
 if setup_can_back(shell.auth_state)&&hit(x+28,y+h-65,112,40){setup_back(shell);}else if hit(x+w-168,y+h-65,140,40){setup_advance(shell);}else{
  let backup=shell.auth_state==AuthState::SetupAskBackupCode;
  if hit(fx,fy+90,fw,43){shell.setup_ui.focus=0;}
  if !backup&&hit(fx,fy+163,fw,43){shell.setup_ui.focus=1;}
  if hit(fx,fy+if backup{150}else{215},125,40){shell.setup_ui.reveal=!shell.setup_ui.reveal;}
 }
 if setup_screen(shell.auth_state){setup_draw(shell);}
}

#[cfg(test)] mod setup_tests {
 use super::*;
 #[test]fn render_wizard_and_preserve_password_on_back(){
  use bootloader_api::info::{FrameBuffer,FrameBufferInfo,PixelFormat};
  for(sw,sh)in [(1024,768),(640,480)]{
   let pixels=std::boxed::Box::leak(std::vec![0u8;sw*sh*4].into_boxed_slice());let ptr=pixels.as_mut_ptr();
   unsafe{console::init(FrameBuffer::new(ptr as u64,FrameBufferInfo{byte_len:sw*sh*4,width:sw,height:sh,pixel_format:PixelFormat::Rgb,bytes_per_pixel:4,stride:sw}));}
   let mut shell=SHELL.lock();shell.auth_state=AuthState::SetupChooseLanguage;shell.setup_ui=SetupUi::new();shell.setup_ui.dropdown=true;setup_draw(&shell);
   let dump=|name:&str|{if let Ok(dir)=std::env::var("KOSMOS_RENDER_DIR"){let bytes=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)};let mut out=std::format!("P6\n{} {}\n255\n",sw,sh).into_bytes();for px in bytes.chunks_exact(4){out.extend_from_slice(&px[..3]);}std::fs::write(std::format!("{dir}/{name}-{sw}.ppm"),out).unwrap();}};
   dump("language");setup_advance(&mut shell);assert!(shell.auth_state==AuthState::SetupAppearance);setup_draw(&shell);dump("appearance-light");shell.setup_ui.dark=true;shell.setup_ui.wallpaper=1;setup_draw(&shell);dump("appearance-dark");setup_advance(&mut shell);setup_draw(&shell);
   let before=unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)}.to_vec();
   for ch in "Test123".chars(){setup_key(&mut shell,InputEvent::Printable(ch));}
   setup_key(&mut shell,InputEvent::Printable('\t'));for ch in "Test123".chars(){setup_key(&mut shell,InputEvent::Printable(ch));}
   assert_eq!(&before[..],unsafe{core::slice::from_raw_parts(ptr,sw*sh*4)},"keystrokes must queue painting instead of redrawing");
   setup_draw(&shell);dump("password");setup_advance(&mut shell);assert!(shell.auth_state==AuthState::SetupAskBackupCode);setup_draw(&shell);dump("recovery");setup_back(&mut shell);assert_eq!(shell.setup_ui.lens,[7,7,0]);
   crate::setup_visual::start(0);crate::setup_visual::progress(374,1000);crate::setup_visual::stage(0);dump("copy");crate::setup_visual::stop();
   shell.auth_state=AuthState::SetupRemoveUsbBeforeReboot;assert!(!setup_can_back(shell.auth_state));setup_back(&mut shell);assert!(shell.auth_state==AuthState::SetupRemoveUsbBeforeReboot);setup_draw(&shell);dump("installed");
  }
 }
}

static SETUP_REDRAW:core::sync::atomic::AtomicU8=core::sync::atomic::AtomicU8::new(0);
fn setup_can_back(state:AuthState)->bool{!matches!(state,AuthState::SetupChooseLanguage|AuthState::SetupRemoveUsbBeforeReboot|AuthState::SetupKosmfsEraseChoice)}
fn setup_draw_fields(shell:&Shell,labels:bool){
 use crate::setup_visual as v;let(fx,fy,fw,_)=setup_content();let state=shell.auth_state;
  let indices:&[usize]=if state==AuthState::SetupAskBackupCode{&[2]}else{&[0,1]};
  for(row,&i)in indices.iter().enumerate(){let yy=fy+90+row*73;
   let b=if labels{false}else{let b=console::desktop_backbuffer_begin_region_pixels(fx,yy,fw,43);console::begin_bulk_draw();b};
   if labels{v::text(fx,yy-21,if i==0{tr("Passwort","Password")}else if i==1{tr("Passwort bestätigen","Confirm password")}else{tr("Resetcode (optional)","Recovery code (optional)")},v::muted());}
   console::gfx_round_rect_rgb(fx,yy,fw,43,7,v::input_color(),Some(if shell.setup_ui.focus==row{v::BLUE}else{[209,221,236]}));
   let bytes=&shell.setup_ui.fields[i][..shell.setup_ui.lens[i]];
   if shell.setup_ui.reveal{v::text(fx+12,yy+14,core::str::from_utf8(bytes).unwrap_or(""),v::text_color());}else{for n in 0..bytes.iter().filter(|&&b|b<128||b>=192).count(){console::gfx_round_rect_rgb(fx+14+n*12,yy+18,5,5,2,v::text_color(),None);}}
   if shell.setup_ui.focus==row&&shell.cursor_visible{let n=bytes.iter().filter(|&&b|b<128||b>=192).count();console::gfx_fill_rect_rgb(fx+14+n*12,yy+10,1,23,29,110,231);}
   if !labels{v::end(b);}
  }
  if labels{v::button(fx,fy+if indices.len()==2{215}else{150},125,if shell.setup_ui.reveal{tr("Verbergen","Hide")}else{tr("Anzeigen","Show")},false,false);}
}
fn setup_flush(){
 let dirty=SETUP_REDRAW.swap(0,Ordering::Relaxed);if dirty==0{return;}
 let s=SHELL.lock();if !setup_screen(s.auth_state){return;}
 if dirty==1&&matches!(s.auth_state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode){setup_draw_fields(&s,false);}else{setup_draw(&s);}
}
fn setup_preview(x:usize,y:usize,w:usize,dark:bool,wallpaper:usize,label:&str,selected:bool){
 use crate::setup_visual as v;
 console::gfx_round_rect_rgb(x,y,w,76,7,v::card(),Some(if selected{v::BLUE}else{v::muted()}));
 let data=crate::wallpaper::preview(wallpaper,dark);
 console::gfx_rgb565_preview(x+4,y+4,w-8,48,&data);
 let c=if dark{[36,43,57]}else{[250,252,255]};
 console::gfx_round_rect_rgb(x+w/4,y+12,w/2,30,3,c,None);
 console::gfx_fill_rect_rgb(x+4,y+46,w-8,6,c[0],c[1],c[2]);
 v::text(x+10,y+57,label,if selected{v::BLUE}else{v::text_color()});
}
fn setup_draw_appearance(shell:&Shell){
 use crate::setup_visual as v;let(fx,fy,fw,_)=setup_content();let cw=(fw-12)/2;let u=&shell.setup_ui;
 setup_preview(fx,fy+64,cw,false,u.wallpaper,tr("Hell","Light"),!u.dark);
 setup_preview(fx+cw+12,fy+64,cw,true,u.wallpaper,tr("Dunkel","Dark"),u.dark);
 setup_preview(fx,fy+146,cw,u.dark,0,"Colorwave",u.wallpaper==0);
 setup_preview(fx+cw+12,fy+146,cw,u.dark,1,tr("Möwe","Gull"),u.wallpaper==1);
 setup_preview(fx,fy+230,cw,u.dark,2,"Saturn-Hexagon",u.wallpaper==2);
 setup_preview(fx+cw+12,fy+230,cw,u.dark,3,"Mystic Mountain",u.wallpaper==3);
 v::button(fx,fy+316,fw,if u.motion{tr("Fensteranimationen: An","Window animations: On")}else{tr("Fensteranimationen: Aus","Window animations: Off")},u.motion,false);
}
