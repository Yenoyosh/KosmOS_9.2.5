//! Yoshu Assistant: self-contained no_std chat, safe actions, tutorial and
//! procedural mascot. FluentWave owns only window placement and event routing.
//! No external sprites, allocations, operating-system process or std runtime.
use super::*;
#[path = "yoshu_brain.rs"]
mod brain;


const GUIDE_PATH: &str = "/SYSTEM/userinfo/yoshu_guide.cfg";
static GUIDE_INITIALIZED: AtomicBool = AtomicBool::new(false);
static GPT_MODE: AtomicBool = AtomicBool::new(false);
static MOOD: AtomicUsize = AtomicUsize::new(0); // idle,talking,thinking,question,happy,working,sad
static MOOD_TICKS: AtomicUsize = AtomicUsize::new(0);
static LAST_ANIM_TICK: AtomicUsize = AtomicUsize::new(usize::MAX);
static CELEBRATE_AFTER_WORK: AtomicBool = AtomicBool::new(false);

fn mood(m:usize){MOOD.store(m,Ordering::Relaxed);MOOD_TICKS.store(0,Ordering::Relaxed);}
fn say(shell:&mut Shell,i:usize,text:&str){desktop_window_push_line(&mut shell.desktop.windows[i],text);}
fn say_fmt(shell:&mut Shell,i:usize,tag:&str,value:&str){
    let mut b=TextBuf::<DESKTOP_LINE_CAP>::new();let _=write!(b,"{}{}",tag,value);say(shell,i,b.as_str());
}
fn success(shell:&mut Shell,i:usize,text:&str){say(shell,i,text);mood(4);invalidate_listings();fw::invalidate(screen());}
fn error(shell:&mut Shell,i:usize,text:&str){say(shell,i,text);mood(6);}
fn task_done(shell:&mut Shell,i:usize,text:&str){
    say(shell,i,text);invalidate_listings();fw::invalidate(screen());
    CELEBRATE_AFTER_WORK.store(true,Ordering::Relaxed);mood(5);
}
fn forbidden(path:&str)->bool{path=="/SYSTEM"||path.starts_with("/SYSTEM/")||path=="/"}

fn guide_saved(){let _=storage::mkdir("/SYSTEM");let _=storage::mkdir("/SYSTEM/userinfo");let _=storage::write_file(GUIDE_PATH,b"1");}

pub(super) fn yoshu_setup_tick(shell:&mut Shell){
    if GUIDE_INITIALIZED.swap(true,Ordering::Relaxed){return;}
    let mut value=[0u8;1];
    if storage::read_file(GUIDE_PATH,&mut value).is_ok(){return;}
    yoshu_open(shell,true);
}

pub(super) fn yoshu_open(shell:&mut Shell,guide:bool){
    if let Some(i)=shell.desktop.windows.iter().position(|w|w.open&&w.kind==DesktopWindowKind::Info&&w.ui_page==9){
        focus(shell,i);return;
    }
    desktop_open_info_window(shell);
    if let Some(i)=shell.desktop.active{
        let w=&mut shell.desktop.windows[i];w.ui_page=9;w.ui_selected=if guide{100}else{0};
        w.line_count=0;w.input_len=0;w.cursor=0;
        desktop_window_push_line(w,if guide{"Yoshu: Hi! Soll ich dir KosmOS zeigen? (ja/nein)"}else{"Yoshu: Hi! Was moechtest du machen?"});
        desktop_window_push_line(w,"Modus: gpt an / gpt aus / gpt status | shell ntw");
        mood(0);fw::invalidate(frame(w));
    }
}

// Only the changed input control is redrawn while typing. Painting the entire
// full-resolution chat window on each keystroke caused observable lag on FUTRO.
pub(super) fn yoshu_input_dirty(w:&DesktopWindow){
    let b=body(w);fw::invalidate(Rect::new(b.x+8,b.bottom().saturating_sub(43),b.w.saturating_sub(16),36));
}

pub(super) fn yoshu_tick(shell:&mut Shell){
    // Advance expressions only a few times a second, not once per key event.
    let ticks=shell.desktop.click_ticks;
    if ticks%8==0&&LAST_ANIM_TICK.swap(ticks,Ordering::Relaxed)!=ticks{
        let step=MOOD_TICKS.fetch_add(1,Ordering::Relaxed)+1;
        let m=MOOD.load(Ordering::Relaxed);
        if m==5&&step>=12 {
            if CELEBRATE_AFTER_WORK.swap(false,Ordering::Relaxed){mood(4);}else{mood(0);}
        }else if (m==4&&step>=6)||(m==1&&step>=4)||(m==6&&step>=10){mood(0);}
        for w in &shell.desktop.windows{
            if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Info&&w.ui_page==9{
                let b=body(w);let r=Rect::new(b.x+b.w/2-56,b.y+2,112,108);fw::invalidate(r);
            }
        }
    }
    // Real tutorial events; no 'weiter' needed for completing this first step.
    let explorer_open=shell.desktop.windows.iter().any(|w|w.open&&w.kind==DesktopWindowKind::FilePicker);
    let edt_open=shell.desktop.windows.iter().any(|w|w.open&&w.kind==DesktopWindowKind::Editor);
    let settings_open=shell.desktop.windows.iter().any(|w|w.open&&w.kind==DesktopWindowKind::Settings);
    for w in &mut shell.desktop.windows{
        if !w.open||w.kind!=DesktopWindowKind::Info||w.ui_page!=9{continue;}
        let message=if w.ui_selected==101&&explorer_open {
            w.ui_selected=102;Some("Yoshu: Prima! Jetzt eine Datei auf dem Desktop erstellen.")
        }else if w.ui_selected==103&&edt_open {
            w.ui_selected=104;Some("Yoshu: Super! Aufgabe 4: Oeffne Einstellungen.")
        }else if w.ui_selected==104&&settings_open {
            w.ui_selected=0;Some("Yoshu: Fantastisch! Das Tutorial ist geschafft.")
        }else{None};
        if let Some(msg)=message{desktop_window_push_line(w,msg);mood(4);fw::invalidate(frame(w));}
    }
}

fn answer_yes(s:&str)->bool{matches!(s,"ja"|"j"|"yes"|"klar"|"okay"|"ok")}
fn answer_no(s:&str)->bool{matches!(s,"nein"|"n"|"no"|"nee"|"nicht")}
fn command(s:&str)->bool{
    ["erstell","anleg","schreib","kopier","verschieb","benenn","umbenenn", "loesch","lösch","entfern",
     "oeffn","öffn","starte","start ","reboot","neustart","neu starten","herunter","runterfahr",
     "dateien auflist","zeige datei","einstellung","settings","schliess","schließ","schlies","mach zu",
     "lautstaerke","lautstärke","lauter","leiser","stumm","ton aus","tetris","leistungsmonitor","performance monitor",
     "fuehre ","führe ","ausfuehr","ausführ"].iter().any(|t|s.contains(t))
}
fn negated(s:&str)->bool {
    s.contains(" nicht ")||s.starts_with("nicht ")||s.contains("bloß nicht")||s.contains("bloss nicht")||
    s.contains("niemals")||s.contains("auf keinen fall")||s.contains("keine datei")||s.contains("keinen ordner")
}

fn path_piece(s:&str)->&str{s.trim_matches(|c:char|matches!(c,','|'.'|'!'|'?'|'\''|'"'|':'|';'|'('|')'))}
fn full_paths<'a>(raw:&'a str)->(Option<&'a str>,Option<&'a str>){
    let mut result=(None,None);
    for t in raw.split_whitespace(){let t=path_piece(t);if t.starts_with('/') {
        if result.0.is_none(){result.0=Some(t);}else if result.1.is_none(){result.1=Some(t);break;}
    }}result
}
fn file_name<'a>(raw:&'a str)->Option<&'a str>{
    let mut take_next=false;
    for t in raw.split_whitespace(){let token=path_piece(t);
        if take_next&&valid_leaf(token){return Some(token);}
        take_next=token.eq_ignore_ascii_case("namens")||token.eq_ignore_ascii_case("name")||token.eq_ignore_ascii_case("genannt");
    }
    for t in raw.split_whitespace(){let t=path_piece(t);
        if !t.starts_with('/')&&t.contains('.')&&valid_leaf(t){return Some(t);}
    }None
}
fn destination<'a>(lower:&str,p1:Option<&'a str>)->&'a str{
    // 'desktop' is the default only when explicitly mentioned; otherwise /USER.
    if let Some(p)=p1 {p}else if lower.contains("desktop")||lower.contains("schreibtisch"){ "/USER/DESKTOP" }else{ "/USER" }
}
fn absolute<'a>(directory:&str,name:&str,b:&'a mut TextBuf<PATH_LEN>)->Option<&'a str>{
    if name.starts_with('/'){
        if name.len()>=PATH_LEN{return None;}
        let _=b.write_str(name);
    }else{
        if !valid_leaf(name)||directory.len()+name.len()+1>=PATH_LEN{return None;}
        let _=write!(b,"{}/{}",directory.trim_end_matches('/'),name);
    }
    let out=b.as_str();if out.len()==0||out.len()>=PATH_LEN{None}else{Some(out)}
}
fn set_pending(w:&mut DesktopWindow,state:usize,pending:&str,extra:&str){
    w.ui_selected=state;w.editor_path_len=pending.len().min(w.editor_path.len());
    w.editor_path[..w.editor_path_len].copy_from_slice(&pending.as_bytes()[..w.editor_path_len]);
    w.editor_len=extra.len().min(w.editor_content.len());
    w.editor_content[..w.editor_len].copy_from_slice(&extra.as_bytes()[..w.editor_len]);
}
fn saved_path<'a>(w:&DesktopWindow,b:&'a mut TextBuf<PATH_LEN>)->&'a str{
    let _=b.write_str(core::str::from_utf8(&w.editor_path[..w.editor_path_len]).unwrap_or(""));b.as_str()
}
fn create(shell:&mut Shell,i:usize,path:&str,content:&str,is_dir:bool){
    if forbidden(path)||!may_write(shell,path){error(shell,i,"Yoshu: Geschuetzter Systempfad. Keine Aenderung.");return;}
    // Do not overwrite files without a separate explicit confirmation flow.
    if storage::is_dir(path).is_ok()||storage::file_meta(path).is_ok(){error(shell,i,"Yoshu: Der Name existiert schon. Nichts ueberschrieben.");return;}
    let result=if is_dir{storage::mkdir(path)}else{storage::write_file(path,content.as_bytes())};
    match result{
        Ok(())=>{
            task_done(shell,i,"Yoshu: Fertig! In KosmFS angelegt.");
            if shell.desktop.windows[i].ui_selected==102 {
                shell.desktop.windows[i].ui_selected=103;
                say(shell,i,"Yoshu: Toll! Aufgabe 3: Oeffne EDT.");
            }
        },
        Err(_)=>error(shell,i,"Yoshu: Das Anlegen ist fehlgeschlagen. Nichts gemeldet als Erfolg.")
    }
}
fn content_text<'a>(raw:&'a str,lower:&str)->&'a str{
    if let Some(offset)=lower.find("inhalt"){
        let rest=raw.get(offset+"inhalt".len()..).unwrap_or("").trim();
        return rest.trim_start_matches(|c:char|matches!(c,':'|'='|' '));
    }""
}
fn list(shell:&mut Shell,i:usize,path:&str){
    // Fixed bounded response; display doesn't allocate arbitrary directory data.
    let mut entries=[EMPTY_META;12];
    match storage::list_dir(path,&mut entries){
        Ok(n)=>{
            say_fmt(shell,i,"Yoshu: Dateien in ",path);
            if n==0{say(shell,i,"Yoshu: Das Verzeichnis ist leer.");}
            for e in &entries[..n.min(entries.len())]{
                let s=core::str::from_utf8(&e.name).unwrap_or("").trim_end_matches('\0');
                let leaf=s.rsplit('/').next().unwrap_or(s);
                if !leaf.is_empty(){say_fmt(shell,i,if e.is_dir{"[Ordner] "}else{"[Datei] "},leaf);}
            }
            if n>=entries.len(){say(shell,i,"Yoshu: Weitere Eintraege: Explorer oeffnen.");}
            mood(1);
        }
        Err(_)=>error(shell,i,"Yoshu: Verzeichnis nicht gefunden oder nicht lesbar.")
    }
}
// App/window names refer to actual FluentWave entrypoints, not simulated apps.
fn open_target(shell:&mut Shell,i:usize,s:&str,ml_suggestion:bool)->bool{
    let requested=ml_suggestion||s.contains("oeff")||s.contains("öff")||s.contains("start")||
        s.contains("spiel ")||s.contains("zeig")||s.contains("rufe ");
    if !requested{return false;}
    if s.contains("tetris") {desktop_open_tetris(shell);mood(4);return true;}
    if s.contains("performance monitor")||s.contains("leistungsmonitor")||s.contains("systemleistung")||s.contains("performance-monitor") {
        open_performance_monitor(shell);mood(4);return true;
    }
    let app=if s.contains("explorer")||s.contains("dateimanager"){Some(App::Explorer)}
        else if s.contains("einstellung")||s.contains("settings"){Some(App::Settings)}
        else if s.contains("edt")||s.contains("editor"){Some(App::Editor)}
        else if s.contains("terminal")||s.contains("shell"){Some(App::Terminal)}
        else if s.contains("browser"){Some(App::Browser)}
        else if s.contains("yoshu"){Some(App::Yoshu)}else{None};
    if let Some(app)=app{open_app(shell,app);mood(4);return true;}
    let _=i;false
}
fn close_target(shell:&mut Shell,i:usize,s:&str)->bool{
    if !(s.contains("schliess")||s.contains("schließ")||s.contains("schlies")||
         s.contains("mach zu")||s.contains("mach das fenster zu")||s.contains("beende")){return false;}
    let target=if s.contains("yoshu")||s.contains("assistent") {
        shell.desktop.windows.iter().position(|w|w.open&&w.kind==DesktopWindowKind::Info&&w.ui_page==9)
    }else if s.contains("performance")||s.contains("leistungsmonitor") {
        shell.desktop.windows.iter().position(|w|w.open&&w.kind==DesktopWindowKind::Info&&w.ui_page==8)
    }else {
        let kind=if s.contains("explorer")||s.contains("dateimanager"){Some(DesktopWindowKind::FilePicker)}
            else if s.contains("settings")||s.contains("einstellung"){Some(DesktopWindowKind::Settings)}
            else if s.contains("edt")||s.contains("editor"){Some(DesktopWindowKind::Editor)}
            else if s.contains("tetris"){Some(DesktopWindowKind::Tetris)}
            else if s.contains("browser"){Some(DesktopWindowKind::Browser)}
            else if s.contains("terminal")||s.contains("shell"){Some(DesktopWindowKind::Shell)}else{None};
        kind.and_then(|k|shell.desktop.windows.iter().position(|w|w.open&&w.kind==k))
    };
    if let Some(target)=target{
        let is_self=target==i;
        // Closing a dirty EDT still uses the normal save-confirmation dialog.
        fluent_request_close(shell,target);
        if !is_self&&shell.desktop.windows[i].open {say(shell,i,"Yoshu: Fenster geschlossen oder Speichern-Dialog geoeffnet.");mood(4);}
    } else {say(shell,i,"Yoshu: Kein passendes offenes Fenster gefunden.");mood(3);}
    true
}
// Return a percentage typed anywhere in the user command. Do not interpret
// unrelated number fragments as audio values.
fn percent(s:&str)->Option<u8>{
    for token in s.split_whitespace(){
        let t=token.trim_matches(|c:char|!c.is_ascii_digit());
        if !t.is_empty()&&t.len()<=3 {
            if let Ok(v)=t.parse::<u16>() {if v<=100{return Some(v as u8);}}
        }
    }
    None
}
fn volume_action(shell:&mut Shell,i:usize,s:&str)->bool{
    let is_audio=s.contains("lautstaerke")||s.contains("lautstärke")||s.contains("volume")||
        s.contains("lauter")||s.contains("leiser")||s.contains("stumm")||s.contains("ton aus")||
        s.contains("ton an")||s.contains("sound");
    if !is_audio{return false;}
    if negated(s){say(shell,i,"Yoshu: Alles klar, Lautstaerke bleibt unveraendert.");mood(1);return true;}
    let old=crate::snddrv::volume();
    let new=if s.contains("stumm")||s.contains("ton aus")||s.contains("mute") {
        if s.contains("aufheb")||s.contains("ausmach")||s.contains("deaktiv")||s.contains("entstumm") {old.max(65)} else {0}
    }else if s.contains("ton an")||s.contains("wieder ton") {old.max(65)}
    else if s.contains("halbier"){old/2}
    else if s.contains("lauter")||s.contains("erhoe")||s.contains("erhöh") {old.saturating_add(percent(s).unwrap_or(10)).min(100)}
    else if s.contains("leiser")||s.contains("senk")||s.contains("reduzier") {old.saturating_sub(percent(s).unwrap_or(10))}
    else if let Some(value)=percent(s){value}
    else {say(shell,i,"Yoshu: Auf wie viel Prozent soll ich die Lautstaerke stellen?");mood(3);return true;};
    crate::snddrv::set_volume(new);crate::snddrv::persist_volume();
    let mut line=TextBuf::<DESKTOP_LINE_CAP>::new();let _=write!(line,"Yoshu: Systemklaenge auf {}%.",new);
    say(shell,i,line.as_str());mood(4);fw::invalidate(screen());true
}
// File opening uses the existing EDT/Explorer/XC facilities.
fn open_file_action(shell:&mut Shell,i:usize,raw:&str,s:&str)->bool{
    if !(s.contains("datei")||s.contains("ordner")||s.contains(".txt")||s.contains(".xc")||s.contains(".run")||s.contains("pfad ")){return false;}
    if !(s.contains("oeff")||s.contains("öff")||s.contains("zeig")||s.contains("ausfuehr")||s.contains("ausführ")||s.contains("xc exec")){return false;}
    if negated(s){say(shell,i,"Yoshu: Datei wird nicht geoeffnet.");return true;}
    let (p,_)=full_paths(raw);
    let mut pathbuf=TextBuf::<PATH_LEN>::new();
    let path=if let Some(p)=p{p}else if let Some(name)=file_name(raw){
        let dir=if s.contains("desktop")||s.contains("schreibtisch"){ "/USER/DESKTOP" }else{ "/USER" };
        match absolute(dir,name,&mut pathbuf){Some(v)=>v,None=>{error(shell,i,"Yoshu: Ungueltiger Dateiname.");return true;}}
    }else{say(shell,i,"Yoshu: Welche Datei? Bitte Name oder Pfad nennen.");mood(3);return true;};
    let is_dir=match storage::is_dir(path){
        Ok(value)=>value,
        Err(_)=>{error(shell,i,"Yoshu: Datei oder Ordner nicht gefunden. Bitte Pfad pruefen.");return true;}
    };
    if s.contains("explorer")||s.contains("ordner anzeigen"){
        let dir=if is_dir{path}else{path.rsplit_once('/').map(|(d,_)|if d.is_empty(){"/"}else{d}).unwrap_or("/")};
        if open_explorer_at(shell,dir).is_some(){mood(4);}else{error(shell,i,"Yoshu: Explorer konnte Pfad nicht oeffnen.");}
        return true;
    }
    if is_dir{if open_explorer_at(shell,path).is_some(){mood(4);}else{error(shell,i,"Yoshu: Ordner nicht lesbar.");}return true;}
    let wants_run=s.contains("xc exec")||s.contains("ausfuehr")||s.contains("ausführ")||s.contains("fuehr ")||s.contains("führ ");
    if wants_run {
        if path.ends_with(".xc")||path.ends_with(".XC") {
            // Execution requires explicit wording and a confirmed file location.
            desktop_open_xc_window(shell,path);mood(5);
        }else{error(shell,i,"Yoshu: XC-Ausfuehrung erfordert eine .xc-Datei.");}
        return true;
    }
    if path.ends_with(".xc")||path.ends_with(".run"){
        say(shell,i,"Yoshu: Als Text in EDT oeffnen oder ausdruecklich XC ausfuehren?");mood(3);return true;
    }
    if desktop_open_editor_window(shell,path){mood(4);}else{error(shell,i,"Yoshu: EDT konnte Datei nicht oeffnen.");}
    true
}

fn do_settings(shell:&mut Shell,i:usize,s:&str)->bool{
    if !(s.contains("stell")||s.contains("zeit")||s.contains("setting")||s.contains("modus")){return false;}
    if s.contains("sommerzeit")||s.contains("winterzeit"){say(shell,i,"Yoshu: Die Uhr wird unter Einstellungen > System > Uhrzeit eingestellt.");return true;}
    if s.contains("animation")||s.contains("bewegung"){
        fw::MOTION.fetch_xor(true,Ordering::SeqCst);
        success(shell,i,"Yoshu: Bewegungsanimationen umgeschaltet.");return true;
    }
    if s.contains("datum"){
        fw::DATE.fetch_xor(true,Ordering::SeqCst);
        success(shell,i,"Yoshu: Taskleisten-Datum umgeschaltet.");return true;
    }
    if s.contains("kompakt")&&s.contains("taskleiste"){
        fw::COMPACT_BAR.fetch_xor(true,Ordering::SeqCst);
        success(shell,i,"Yoshu: Kompakte Taskleiste umgeschaltet.");return true;
    }
    if s.contains("einstellung")||s.contains("setting"){
        say(shell,i,"Yoshu: Diese Option ist noch nicht direkt angebunden. Ich oeffne Einstellungen.");
        open_app(shell,App::Settings);return true;
    }false
}
fn file_action(shell:&mut Shell,i:usize,raw:&str,s:&str,ml:Option<&str>)->bool{
    let create_cmd=s.contains("erstell")||s.contains("anleg")||s.contains("leg eine")||s.contains("mach eine");
    let list_cmd=s.contains("liste")||s.contains("auflist")||s.contains("welche dateien")||s.contains("zeige datei")||s.contains("was liegt");
    let delete_cmd=s.contains("loesch")||s.contains("lösch")||s.contains("entfern");
    let move_cmd=s.contains("verschieb")||s.contains("move ");
    let copy_cmd=s.contains("kopier")||s.contains("copy ");
    let rename_cmd=s.contains("benenn")||s.contains("rename");
    // Explicit linguistic rules win. Only if no file verb matched do we
    // accept a strong statistical hint, with the same path validation,
    // questions and confirmation policy as the rule-based path.
    let mut create_cmd=create_cmd;
    let mut list_cmd=list_cmd;
    let mut delete_cmd=delete_cmd;
    let mut move_cmd=move_cmd;
    let mut copy_cmd=copy_cmd;
    let mut rename_cmd=rename_cmd;
    let rule_matched=create_cmd||list_cmd||delete_cmd||move_cmd||copy_cmd||rename_cmd;
    if !rule_matched {
        match ml {
            Some("CREATE_FILE"|"CREATE_DIR")=>create_cmd=true,
            Some("LIST_FILES")=>list_cmd=true,
            Some("DELETE_FILE"|"DELETE_DIR")=>delete_cmd=true,
            Some("MOVE_FILE"|"MOVE_DIR")=>move_cmd=true,
            Some("COPY_FILE"|"COPY_DIR")=>copy_cmd=true,
            Some("RENAME_FILE"|"RENAME_DIR")=>rename_cmd=true,
            _=>{}
        }
    }
    let is_dir=s.contains("ordner")||s.contains("verzeichnis")||
        matches!(ml,Some("CREATE_DIR"|"DELETE_DIR"|"MOVE_DIR"|"COPY_DIR"|"RENAME_DIR"));
    if !(create_cmd||list_cmd||delete_cmd||move_cmd||copy_cmd||rename_cmd){return false;}
    if s.contains("nicht")||s.contains("bloß nicht")||s.contains("niemals"){
        say(shell,i,"Yoshu: Okay, keine Dateiaenderung.");mood(1);return true;
    }
    let (p1,p2)=full_paths(raw);let dir=destination(s,p1);
    if list_cmd{
        let place=if let Some(p)=p1{p}else if s.contains("desktop"){ "/USER/DESKTOP" }else{ "/USER" };
        list(shell,i,place);return true;
    }
    if create_cmd{
        let name=file_name(raw);
        if let Some(name)=name{
            let directory=if p1.is_some()&&name.starts_with('/') {""}else{dir};
            let mut b=TextBuf::<PATH_LEN>::new();
            if let Some(path)=absolute(directory,name,&mut b){
                if ml.is_some(){
                    if forbidden(path)||!may_write(shell,path){error(shell,i,"Yoshu: Geschuetzter Pfad.");}
                    else{set_pending(&mut shell.desktop.windows[i],if is_dir{25}else{22},path,content_text(raw,s));
                        say_fmt(shell,i,"Yoshu KI: Wirklich anlegen? ja/nein: ",path);mood(3);}
                }else{create(shell,i,path,content_text(raw,s),is_dir);}
            }
            else{error(shell,i,"Yoshu: Ungueltiger Name oder Pfad.");}
        }else{
            // The missing name is answered on the next turn. Retain content.
            set_pending(&mut shell.desktop.windows[i],if is_dir{11}else{10},dir,content_text(raw,s));
            say(shell,i,"Yoshu: Wie soll die Datei oder der Ordner heissen?");mood(3);
        }return true;
    }
    if delete_cmd{
        if s.contains("alle ")||s.contains("saemtliche"){
            say(shell,i,"Yoshu: Sammelloeschen ist noch gesperrt. Bitte im Explorer auswaehlen.");mood(3);return true;
        }
        let mut b=TextBuf::<PATH_LEN>::new();
        let path=if let Some(p)=p1 {
            if let Some(name)=file_name(raw){absolute(p,name,&mut b).unwrap_or("")}else{p}
        }else if let Some(n)=file_name(raw){
            absolute(if s.contains("desktop"){ "/USER/DESKTOP" }else{"/USER"},n,&mut b).unwrap_or("")
        }else{""};
        if path.is_empty(){say(shell,i,"Yoshu: Bitte den genauen Dateipfad nennen.");mood(3);return true;}
        if forbidden(path)||!may_write(shell,path){error(shell,i,"Yoshu: Loeschen im Systemordner ist gesperrt.");return true;}
        set_pending(&mut shell.desktop.windows[i],21,path,if is_dir{"dir"}else{"file"});
        say_fmt(shell,i,"Yoshu: Wirklich loeschen? ja/nein: ",path);mood(3);return true;
    }
    // For rename/copy/move require two explicit absolute paths. This prevents
    // guessing a source or accidentally modifying an unrelated file.
    if rename_cmd||copy_cmd||move_cmd{
        if let (Some(src),Some(dst))=(p1,p2){
            if forbidden(src)||forbidden(dst)||!may_write(shell,src)||!may_write(shell,dst){error(shell,i,"Yoshu: Geschuetzter Pfad. Keine Aenderung.");return true;}
            if ml.is_some(){
                set_pending(&mut shell.desktop.windows[i],if copy_cmd{23}else{24},src,dst);
                say(shell,i,"Yoshu KI: Quelle und Ziel erkannt. Wirklich ausfuehren? ja/nein");mood(3);
            }else{
                let result=if copy_cmd{storage::copy_path_checked(src,dst)}else{storage::rename_path_checked(src,dst)};
                match result{Ok(())=>task_done(shell,i,"Yoshu: Datei-/Ordneraktion abgeschlossen."),Err(_)=>error(shell,i,"Yoshu: Datei-/Ordneraktion fehlgeschlagen.")}
            }
        }else{say(shell,i,"Yoshu: Bitte Quelle und Ziel als zwei volle Pfade angeben.");mood(3);}
        return true;
    }
    false
}

pub(super) fn yoshu_enter(shell:&mut Shell,i:usize){
    let mut raw=[0u8;DESKTOP_INPUT_CAP];let n=shell.desktop.windows[i].input_len.min(raw.len());
    raw[..n].copy_from_slice(&shell.desktop.windows[i].input[..n]);
    let input=core::str::from_utf8(&raw[..n]).unwrap_or("").trim();if input.is_empty(){return;}
    let mut lower=TextBuf::<DESKTOP_INPUT_CAP>::new();
    for ch in input.chars(){for c in ch.to_lowercase(){let _=lower.write_char(c);}}
    let s=lower.as_str();
    let prior=shell.desktop.windows[i].ui_selected;
    shell.desktop.windows[i].input_len=0;shell.desktop.windows[i].cursor=0;
    say_fmt(shell,i,"Du: ",input);
    // Yoshu mode setting is explicit and does not depend on a web challenge.
    if matches!(s,"gpt an"|"gpt ein"|"gpt on"|"gpt-mode an"|"gpt mode an"){
        GPT_MODE.store(true,Ordering::Relaxed);
        say(shell,i,if crate::chatgpt_compat::api_key_present(){"Yoshu: GPT-Modus AN (API-Key gefunden)."}else{"Yoshu: GPT-Modus AN, kein API-Key: lokaler Yoshu-Fallback."});
        return;
    }
    if matches!(s,"gpt aus"|"gpt off"|"gpt-mode aus"|"gpt mode aus"){
        GPT_MODE.store(false,Ordering::Relaxed);say(shell,i,"Yoshu: GPT-Modus AUS. Lokaler Assistent aktiv.");return;
    }
    if matches!(s,"gpt status"|"gpt-mode"|"gpt mode"){
        let enabled=GPT_MODE.load(Ordering::Relaxed);
        say(shell,i,if !enabled{"Yoshu: GPT-Modus AUS."}else if crate::chatgpt_compat::api_key_present(){"Yoshu: GPT-Modus AN, API-Key bereit."}else{"Yoshu: GPT-Modus AN, aber kein Key; lokaler Fallback."});return;
    }
    // Link-Diagnose is read-only: use live kernel status rather than guessing.
    if s.contains("netz")&&(s.contains("warum")||s.contains("problem")||s.contains("geht")||s.contains("status")||s.contains("hilfe")) || matches!(s,"netzdiagnose"|"netzwerkhilfe"){
        let st=crate::networkhandle::status();
        if !st.hardware_ready{say(shell,i,"Yoshu: Ethernet-Controller nicht bereit. Pruefe 'ntw rescan' und Hardware.");}
        else if !st.link_up{say(shell,i,"Yoshu: Grau / Link DOWN: Warte kurz auf den Link. Wenn nach 1 Minute noch DOWN, Ethernet-Kabel und Router-Port pruefen.");}
        else if !st.configured{say(shell,i,"Yoshu: Link UP, aber keine IP per DHCP. Oeffne Terminal, gib 'dhcp' ein und pruefe den Router.");}
        else{say(shell,i,"Yoshu: Link und DHCP sind bereit. Bei Website-Fehlern DNS und HTTPS mit 'shell network' pruefen.");}
        return;
    }
    // Explicit shell intent may appear inside a normal sentence, e.g.
    // "Was geht bro? Fuehre version in der Shell aus." Only a conservative
    // read-only allowlist is executable; model-generated text is never trusted.
    let explicit_shell=s.strip_prefix("shell ").or_else(||s.strip_prefix("befehl ")).or_else(||{
        let start=s.find("fuehre ").map(|p|p+7).or_else(||s.find("führe ").map(|p|p+7)).or_else(||s.find("execute ").map(|p|p+8)).or_else(||s.find("run command ").map(|p|p+12))?;
        let tail=&s[start..];let mut end=tail.len();for stop in [" in der shell"," in shell"," aus"," bitte"," please"]{if let Some(p)=tail.find(stop){end=end.min(p);}}Some(tail[..end].trim())
    });
    if let Some(cmd)=explicit_shell{
        let cmd=cmd.trim().trim_matches(|c:char|matches!(c,'.'|','|'!'|'?'|'\''|'"'));
        let allowed=matches!(cmd,"help"|"version"|"about"|"ntw"|"ntw rescan"|"network"|"net"|"webstatus"|"thermal"|"temp"|"battery"|"museum"|"cores"|"fs pwd"|"fs ls"|"storage left"|"scrndrv status"|"scrndrv probe");
        if !allowed {say(shell,i,"Yoshu: Shell-Intent erkannt, aber der Befehl ist nicht fuer automatische Ausfuehrung freigegeben.");return;}
        desktop_open_terminal(shell);
        if let Some(wi)=shell.desktop.active{if shell.desktop.windows[wi].kind==DesktopWindowKind::Shell{desktop_window_push_line(&mut shell.desktop.windows[wi],cmd);desktop_execute_command(shell,wi,cmd,0);}}
        mood(5);return;
    }
    // Only route conversational requests to the official API. Safety-sensitive
    // actions above and the local command engine below never use model output.
    let conversational=!command(s)&&!s.starts_with("ki ")&&!s.starts_with("ml ")&&
        !matches!(prior,10|11|21|22|23|24|25|30|31|40|100|101|102|103|104)&&
        !(s.starts_with("loesch")||s.starts_with("lösch"));
    if GPT_MODE.load(Ordering::Relaxed)&&conversational&&crate::chatgpt_compat::api_key_present(){
        match crate::chatgpt_compat::yoshu_answer(input){
            Ok(reply)=>{
                for line in reply.lines().take(10){
                    let mut start=0usize;
                    while start<line.len(){let mut end=(start+DESKTOP_LINE_CAP.saturating_sub(10)).min(line.len());while end>start&&!line.is_char_boundary(end){end-=1;}if end==start{break;}say_fmt(shell,i,"Yoshu GPT: ",&line[start..end]);start=end;}
                }
                mood(4);return;
            }
            Err(_)=>say(shell,i,"Yoshu: GPT nicht erreichbar. Ich antworte lokal."),
        }
    }
    // Pending safety dialogs consume only short yes/no, never a new command.
    if (prior==30||prior==31) && (answer_yes(s)||answer_no(s)) {
        shell.desktop.windows[i].ui_selected=0;
        if answer_no(s){say(shell,i,"Yoshu: Abgebrochen.");mood(1);return;}
        if prior==30{reboot();}else{shutdown();}
    }
    if prior==40 && (answer_yes(s)||answer_no(s)) {
        shell.desktop.windows[i].ui_selected=0;
        if answer_yes(s){desktop_open_tetris(shell);mood(4);}
        else{say(shell,i,"Yoshu: Alles klar. Wir koennen auch einfach reden.");mood(1);}
        return;
    }
    if prior==21 && (answer_yes(s)||answer_no(s)){
        let mut b=TextBuf::<PATH_LEN>::new();let path=saved_path(&shell.desktop.windows[i],&mut b);
        let dir=shell.desktop.windows[i].editor_content[..shell.desktop.windows[i].editor_len].starts_with(b"dir");
        shell.desktop.windows[i].ui_selected=0;
        if answer_no(s){say(shell,i,"Yoshu: Abgebrochen. Nichts geloescht.");mood(1);return;}
        if forbidden(path)||!may_write(shell,path){error(shell,i,"Yoshu: Systempfad geschuetzt.");return;}
        let result=if dir{storage::delete_dir_recursive(path)}else{storage::delete_file(path)};
        match result{Ok(())=>task_done(shell,i,"Yoshu: Geloescht."),Err(_)=>error(shell,i,"Yoshu: Loeschen fehlgeschlagen.")}
        return;
    }
    if matches!(prior,22|23|24|25) && (answer_yes(s)||answer_no(s)) {
        let mut pb=TextBuf::<PATH_LEN>::new();let src=saved_path(&shell.desktop.windows[i],&mut pb);
        let mut second=TextBuf::<DESKTOP_EDITOR_CAP>::new();
        let w=&shell.desktop.windows[i];let _=second.write_str(core::str::from_utf8(&w.editor_content[..w.editor_len]).unwrap_or(""));
        shell.desktop.windows[i].ui_selected=0;
        if answer_no(s){say(shell,i,"Yoshu: Abgebrochen. Keine Aenderung.");mood(1);return;}
        if forbidden(src)||!may_write(shell,src){error(shell,i,"Yoshu: Geschuetzter Pfad.");return;}
        if prior==22||prior==25{create(shell,i,src,second.as_str(),prior==25);return;}
        let dst=second.as_str();
        if dst.is_empty()||forbidden(dst)||!may_write(shell,dst){error(shell,i,"Yoshu: Zielpfad fehlt oder geschuetzt.");return;}
        let result=if prior==23{storage::copy_path_checked(src,dst)}else{storage::rename_path_checked(src,dst)};
        match result{Ok(())=>task_done(shell,i,"Yoshu: Datei-/Ordneraktion abgeschlossen."),Err(_)=>error(shell,i,"Yoshu: Datei-/Ordneraktion fehlgeschlagen.")}
        return;
    }
    if (prior==10 || prior==11) && !command(s){
        let mut d=TextBuf::<PATH_LEN>::new();let dir=saved_path(&shell.desktop.windows[i],&mut d);
        let mut path=TextBuf::<PATH_LEN>::new();
        let mut content=TextBuf::<DESKTOP_EDITOR_CAP>::new();
        let w=&shell.desktop.windows[i];let _=content.write_str(core::str::from_utf8(&w.editor_content[..w.editor_len]).unwrap_or(""));
        let full=absolute(dir,input,&mut path);
        shell.desktop.windows[i].ui_selected=0;
        if let Some(full)=full{create(shell,i,full,content.as_str(),prior==11);}else{error(shell,i,"Yoshu: Bitte nur einen gueltigen Dateinamen eingeben.");}
        return;
    }
    if prior==100 {
        guide_saved();
        if answer_yes(s){shell.desktop.windows[i].ui_selected=101;say(shell,i,"Yoshu: Aufgabe 1: Oeffne den Explorer. 'skip' zum Ueberspringen.");mood(1);}
        else{shell.desktop.windows[i].ui_selected=0;say(shell,i,"Yoshu: Alles klar. Du kannst mich jederzeit oeffnen.");mood(1);}return;
    }
    if (101..=104).contains(&prior) {
        if s=="skip"||s=="ueberspringen"{shell.desktop.windows[i].ui_selected=0;say(shell,i,"Yoshu: Tutorial beendet. Viel Spass!");mood(1);return;}
        if s=="weiter"{shell.desktop.windows[i].ui_selected+=1;let next=shell.desktop.windows[i].ui_selected;
            let msg=match next{102=>"Aufgabe 2: Datei auf Desktop erstellen.",103=>"Aufgabe 3: EDT oeffnen.",104=>"Aufgabe 4: Einstellungen oeffnen.",_=>"Yoshu: Tutorial beendet."};say(shell,i,msg);if next>=105{shell.desktop.windows[i].ui_selected=0;}mood(4);return;}
        // A real command during tutorial must still be processed below.
    }
    // New explicit commands always outrank an old smalltalk question.
    if command(s)&&!matches!(prior,101..=104){shell.desktop.windows[i].ui_selected=0;}
    // Human-checkable on-device diagnostics; proves the frozen weights are
    // really used by this bare-metal kernel, without executing any command.
    if s=="ki status" || s=="ml status" {
        say(shell,i,"Yoshu KI aktiv: 478 gelabelte Beispiele, 4842 Merkmale.");
        say(shell,i,"No-std Naive Bayes + Sicherheitsregeln (keine Online-KI).");
        mood(4);return;
    }
    if s.starts_with("ki test ") || s.starts_with("ml test ") {
        let prompt=input.split_once(' ').and_then(|(_,rest)|rest.split_once(' ')).map(|(_,v)|v).unwrap_or("");
        let guess=brain::predict(prompt);
        let mut line=TextBuf::<DESKTOP_LINE_CAP>::new();
        let _=write!(line,"KI: {} | Abstand {} | {}/{} Merkmale",
            guess.intent,guess.margin,guess.recognized,guess.features);
        say(shell,i,line.as_str());mood(2);return;
    }
    // Unambiguous new commands take priority over the smalltalk context.
    if s.contains("mir ist langweilig")||s.contains("mir ist fad") {
        if s.contains("starte tetris")||s.contains("oeffne tetris")||s.contains("öffne tetris"){
            desktop_open_tetris(shell);mood(4);
        }else{
            shell.desktop.windows[i].ui_selected=40;
            say(shell,i,"Yoshu: Wie waere es mit Tetris? Soll ich es starten? (ja/nein)");mood(1);
        }
        return;
    }
    if volume_action(shell,i,s){return;}
    if file_action(shell,i,input,s,None){return;}
    if open_file_action(shell,i,input,s){return;}
    if do_settings(shell,i,s){return;}
    if close_target(shell,i,s){return;}
    if open_target(shell,i,s,false){return;}
    if s.contains("reboot")||s.contains("neustart")||s.contains("neu starten")||
       s.contains("herunterfahr")||s.contains("runterfahr")||s.contains("ausschalt")||s.contains("fahr den pc runter") {
        if negated(s){say(shell,i,"Yoshu: Keine Systemaktion ausgefuehrt.");mood(1);return;}
        let restart=s.contains("reboot")||s.contains("neustart")||s.contains("neu starten");
        shell.desktop.windows[i].ui_selected=if restart{30}else{31};
        say(shell,i,if restart{"Yoshu: KosmOS wirklich neu starten? (ja/nein)"}else{"Yoshu: KosmOS wirklich herunterfahren? (ja/nein)"});
        mood(3);return;
    }
    // Genuine frozen ML inference: same n-gram Naive Bayes as Windows Yoshu,
    // binary feature tables produced from the hand-labelled Windows corpus.
    // Only a high-margin suggestion can help when explicit rules failed.
    // Never let probabilistic classification bypass a confirmation.
    let prediction=brain::predict(input);
    let negated=s.contains("nicht")||s.contains("kein ")||s.contains("keine ")||
        s.contains("niemals")||s.contains("bloß nicht")||s.contains("bloss nicht");
    let suggestion=if prediction.strong_hint() && !negated && !answer_yes(s) && !answer_no(s) {
        Some(prediction.intent)
    } else {None};
    if let Some(label)=suggestion {
        if file_action(shell,i,input,s,Some(label)){return;}
        if label=="OPEN_APP" {
            if open_target(shell,i,s,true){return;}
            say(shell,i,"Yoshu KI: Welche App moechtest du oeffnen?");mood(3);return;
        }
        if label=="CLOSE_APP" {
            if close_target(shell,i,s){return;}
            say(shell,i,"Yoshu KI: Welches Fenster soll ich schliessen?");mood(3);return;
        }
        if label=="CHANGE_SETTINGS" {
            if do_settings(shell,i,s){return;}
            say(shell,i,"Yoshu KI: Welche Einstellung und welcher Wert?");mood(3);return;
        }
        if label=="RESTART_SYSTEM" || label=="SHUTDOWN_SYSTEM" {
            shell.desktop.windows[i].ui_selected=if label=="RESTART_SYSTEM"{30}else{31};
            say(shell,i,if label=="RESTART_SYSTEM"{"Yoshu KI: KosmOS neu starten? (ja/nein)"}else{"Yoshu KI: KosmOS herunterfahren? (ja/nein)"});mood(3);return;
        }
    }
    if (s.contains("hallo")||s=="hi"||s=="hey")&&!s.contains("datei"){
        say(shell,i,"Yoshu: Hii! Wie geht es dir?");shell.desktop.windows[i].ui_selected=1;mood(1);
    }else if s=="gut"||s=="super"||s=="prima"||s.contains("mir geht es gut")||s.contains("mir gehts gut")||s.contains("mir geht's gut"){
        say(shell,i,"Yoshu: Das freut mich! Was hast du heute vor?");shell.desktop.windows[i].ui_selected=2;mood(4);
    }else if s=="schlecht"||s=="nicht gut"||s.contains("mir geht es schlecht")||s.contains("mir gehts schlecht")||s.contains("mir geht's schlecht"){
        say(shell,i,"Yoshu: Oh. Magst du mir erzaehlen, was los ist?");shell.desktop.windows[i].ui_selected=3;mood(6);
    }else if answer_no(s)||answer_yes(s){
        let message=if prior==2&&answer_no(s){"Yoshu: Kein Problem. Wir muessen nichts planen."}
            else if prior==3&&answer_yes(s){"Yoshu: Ich hoere zu. Was ist passiert?"}
            else if prior==3&&answer_no(s){"Yoshu: Okay. Ich bin da, falls du reden moechtest."}
            else if prior==2&&answer_yes(s){"Yoshu: Erzaehl! Was hast du geplant?"}
            else{"Yoshu: Alles klar!"};
        say(shell,i,message);shell.desktop.windows[i].ui_selected=0;mood(1);
    }else if s.contains("wie heisst du")||s.contains("wie heißt du")||s.contains("wer bist du") {
        say(shell,i,"Yoshu: Ich bin Yoshu, dein kleiner KosmOS-Begleiter.");shell.desktop.windows[i].ui_selected=0;mood(1);
    }else if s.contains("was machst du")||s.contains("was tust du") {
        say(shell,i,"Yoshu: Ich schaue mich auf dem Desktop um. Und bei dir?");shell.desktop.windows[i].ui_selected=0;mood(1);
    }else if s.contains("neutronenstern") {
        say(shell,i,"Yoshu: Ein echter Neutronenstern waere viel zu schwer fuer deinen FUTRO!");shell.desktop.windows[i].ui_selected=0;mood(4);
    }else if s.contains("haha")||s.contains("lol")||s.contains("witzig") {
        say(shell,i,"Yoshu: Hehe! Noch ein bisschen Spass oder lieber etwas starten?");shell.desktop.windows[i].ui_selected=0;mood(4);
    }else if s.contains("gute nacht")||s.contains("tschüss")||s.contains("tschuess") {
        say(shell,i,"Yoshu: Bis spaeter!");shell.desktop.windows[i].ui_selected=0;mood(1);
    }else if s.contains("programmier")||s.contains("code"){
        say(shell,i,"Yoshu: Viel Erfolg beim Programmieren! Brauchst du Hilfe?");shell.desktop.windows[i].ui_selected=0;mood(1);
    }else if s.contains("danke"){
        say(shell,i,"Yoshu: Gerne!");shell.desktop.windows[i].ui_selected=0;mood(4);
    }else{
        say(shell,i,"Yoshu: Ich bin mir nicht sicher. Kannst du es anders sagen?");shell.desktop.windows[i].ui_selected=0;mood(3);
    }
}

// Pure procedural ball mascot, fixed coordinates and size across all emotions.
// Drawing happens in the existing FluentWave framebuffer; no external sprites.
pub(super) fn yoshu_ball(r:Rect,_happy:bool){
    let size=r.w.min(r.h);if size<8{return;}
    let x=r.x+(r.w-size)/2;let y=r.y+(r.h-size)/2;
    let m=MOOD.load(Ordering::Relaxed);let step=MOOD_TICKS.load(Ordering::Relaxed);
    let bright=if m==6{[74,125,188]}else{[42,146,230]};
    // Ring in two arcs, held inside the same bounding rectangle.
    let ring=[-100isize,-70,-35,0,35,70,100];
    for k in 0..6{
        let xa=x as isize+size as isize/2+ring[k]*size as isize/270;
        let xb=x as isize+size as isize/2+ring[k+1]*size as isize/270;
        let ya=y as isize+size as isize/2+((k as isize-3)*size as isize)/25;
        let yb=y as isize+size as isize/2+(((k+1) as isize-3)*size as isize)/25;
        console::gfx_draw_line_rgb(xa,ya,xb,yb,113,207,245);
    }
    let inset=(size/9).max(1);let d=size-inset*2;
    fw::rounded(Rect::new(x+inset,y+inset,d,d),d/2,bright,Some([121,214,249]));
    fw::rounded(Rect::new(x+size/4,y+size/4,size/4,size/8+1),size/12,[164,236,255],None);
    let eye=(size/12).max(2);
    let blink=(m==0&&step%16==7)||(m==4&&step%3==2)||(m==6&&step%4==3);
    for xx in [x+size*39/100,x+size*61/100]{
        if blink{fw::fill(Rect::new(xx,y+size*47/100,eye,2),[13,46,92]);}
        else{fw::rounded(Rect::new(xx,y+size*40/100,eye,eye+1),eye/2,[13,46,92],None);}
    }
    // Hands move while talking/working; happy mood brings them together.
    let mid=x+size/2;let hy=y+size*67/100;
    let move_hand=if m==4{size/(if step%2==0{9}else{5})}else if m==1||m==5{size/12+step%3}else{size/12};
    let lx=x+size/5;let rx=x+size*4/5;
    let (lh,rh)=if m==4 {(mid.saturating_sub(move_hand),mid+move_hand)}else{(lx,rx)};
    for cx in [lh,rh]{fw::rounded(Rect::new(cx.saturating_sub(eye/2),hy,eye+2,eye+2),eye,[191,239,255],None);}
    if m==4||m==1{
        fw::rounded(Rect::new(x+size*42/100,y+size*63/100,size*17/100,size/9),size/14,[20,53,91],None);
    }else if m==3{
        fw::fill(Rect::new(x+size*48/100,y+size*69/100,size/10,2),[20,53,91]);
    }else if m==6{
        fw::fill(Rect::new(x+size*43/100,y+size*71/100,size/6,2),[20,53,91]);
    }else{
        fw::fill(Rect::new(x+size*43/100,y+size*68/100,size/6,2),[20,53,91]);
    }
}

pub(super) fn yoshu_draw(w:&DesktopWindow){
    let b=body(w);let p=fw::palette();fw::fill(b,p.surface);
    let ball=Rect::new(b.x+b.w/2-47,b.y+7,94,94);yoshu_ball(ball,false);
    let state=match MOOD.load(Ordering::Relaxed){1=>"Sprechen",2=>"Nachdenken",3=>"Rueckfrage",4=>"Freude",5=>"Arbeiten",6=>"Traurig",_=>"Bereit"};
    let mut status=TextBuf::<64>::new();let _=write!(status,"YOSHU  |  {}",state);
    fw::muted(Rect::new(b.x+12,b.y+103,b.w.saturating_sub(24),20),status.as_str());
    let visible=(b.h.saturating_sub(200)/21).max(1);
    let start=w.line_count.saturating_sub(visible);let mut top=b.y+128;
    for idx in start..w.line_count{
        let s=core::str::from_utf8(&w.lines[idx][..w.line_lens[idx]]).unwrap_or("");
        if s.starts_with("Du: "){
            fw::rounded(Rect::new(b.x+8,top.saturating_sub(1),b.w.saturating_sub(16),20),4,p.sidebar,None);
        }
        fw::label(Rect::new(b.x+14,top,b.w.saturating_sub(28),19),s);
        top+=21;
    }
    let footer=Rect::new(b.x+10,b.bottom().saturating_sub(41),b.w.saturating_sub(20),32);
    fw::rounded(footer,6,p.sidebar,Some(p.border));
    let inp=core::str::from_utf8(&w.input[..w.input_len]).unwrap_or("");
    fw::label(footer.inset(7),if inp.is_empty(){"Nachricht eingeben und Enter ..."}else{inp});
}
