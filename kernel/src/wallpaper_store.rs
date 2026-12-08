//! Small, bounded HTTPS wallpaper catalog. Network work runs outside the Shell lock.
use alloc::{format,string::{String,ToString},vec::Vec};
use core::sync::atomic::{AtomicBool,AtomicUsize,AtomicU64,Ordering};
use crate::{fluent as f,spinlock::SpinLock,storage as fs};
use f::Rect;
use sha2::{Digest,Sha256};
const HOST:&str="minispiele.org";
const BASE:&str="/kosmos/addon/store/wallpapers/";
const DIR:&str="/USER/WALLPAPERS";
const LOCAL_INDEX:&str="/USER/WALLPAPERS/installed.txt";
const HUMOR_PATH:&str="/SYSTEM/userinfo/storehumor.cfg";
const MAX_PACKAGE:usize=5*1024*1024;
const MAX_ITEMS:usize=256;
static HUMOR:AtomicBool=AtomicBool::new(true);
static BUSY:AtomicBool=AtomicBool::new(false);
static TOTAL:AtomicUsize=AtomicUsize::new(0);
static RECEIVED:AtomicUsize=AtomicUsize::new(0);
static LAST_PAINT:AtomicU64=AtomicU64::new(u64::MAX);
static INSTALLED:SpinLock<Vec<(usize,String)>>=SpinLock::new(Vec::new());
fn tr(de:&'static str,en:&'static str)->&'static str{crate::shell::ui_translate(de,en)}
pub fn installed_count()->usize{INSTALLED.lock().len()}
pub fn installed_at(n:usize,f:impl FnOnce(usize,&str)){if let Some((id,name))=INSTALLED.lock().get(n){f(*id,name);}}
pub fn installed_id(n:usize)->Option<usize>{INSTALLED.lock().get(n).map(|p|p.0)}
pub fn choose(id:usize){queue(Job::Activate(id));}
fn reload_installed(){let mut list=Vec::new();for id in installed_ids(){if local(id){if let Ok(bytes)=read(&file("dscrptn",id,"txt"),4096){if let Some(item)=parse(&bytes,id){list.push((id,item.name));}}}}*INSTALLED.lock()=list;}
fn progress_paint(){let t=crate::networkhandle::clock_ticks();if LAST_PAINT.swap(t,Ordering::Relaxed)!=t{crate::shell::update_progress_paint();}}

#[derive(Clone,Copy)]enum Job{Refresh,Details(usize),Install(usize),Activate(usize),Remove(usize),Offline}
static JOB:SpinLock<Option<Job>>=SpinLock::new(None);
struct Item{id:usize,name:String,author:String,license:String,description:String,size:usize,hash:[u8;32]}
struct State{ids:Vec<usize>,pos:usize,item:Option<Item>,thumb:Option<crate::image_decode::DecodedImage>,message:String,offline:bool}
static S:SpinLock<State>=SpinLock::new(State{ids:Vec::new(),pos:0,item:None,thumb:None,message:String::new(),offline:false});
pub fn humor()->bool{HUMOR.load(Ordering::Relaxed)}
pub fn load_prefs(){let mut b=[0];if fs::read_file(HUMOR_PATH,&mut b).ok()==Some(1){HUMOR.store(b[0]!=0,Ordering::Relaxed);}reload_installed();}
pub fn toggle_humor(){let value=!HUMOR.load(Ordering::Relaxed);HUMOR.store(value,Ordering::Relaxed);let _=fs::mkdir("/SYSTEM/userinfo");let _=fs::write_file(HUMOR_PATH,&[value as u8]);}
fn file(prefix:&str,id:usize,ext:&str)->String{format!("{}/{}_{}.{}",DIR,prefix,id,ext)}
fn read(path:&str,cap:usize)->Result<Vec<u8>,&'static str>{let m=fs::file_meta(path).map_err(|_|"File not found")?;let n=m.len as usize;if n>cap{return Err("File too large");}let mut b=Vec::new();b.try_reserve_exact(n).map_err(|_|"RAM limit")?;b.resize(n,0);if fs::read_file(path,&mut b).ok()!=Some(n){return Err("Read failed");}Ok(b)}
fn download(name:&str,cap:usize)->Result<Vec<u8>,&'static str>{let path=format!("{}{}",BASE,name);let mut b=Vec::new();let tracked=name.starts_with("pctr_");if tracked{RECEIVED.store(0,Ordering::Relaxed);TOTAL.store(cap,Ordering::Relaxed);progress_paint();}let n=crate::https::download_get(HOST,&path,cap,|chunk|{if b.len()+chunk.len()>cap||b.try_reserve(chunk.len()).is_err(){return false;}b.extend_from_slice(chunk);if tracked{RECEIVED.store(b.len(),Ordering::Relaxed);progress_paint();}true}).map_err(|_|"HTTPS download failed (check network/server)")?;if n!=b.len(){return Err("Incomplete download");}Ok(b)}
fn ids(data:&[u8])->Vec<usize>{let mut out=Vec::new();if let Ok(s)=core::str::from_utf8(data){for l in s.lines(){if let Ok(id)=l.trim().parse::<usize>(){if id<=999999&&!out.contains(&id)&&out.len()<MAX_ITEMS{out.push(id);}}}}out.sort_unstable();out}
fn installed_ids()->Vec<usize>{read(LOCAL_INDEX,4096).map(|v|ids(&v)).unwrap_or_default()}
fn write_index(ids:&[usize])->Result<(),&'static str>{let mut s=String::new();for id in ids{s.push_str(&format!("{}\n",id));}fs::write_file(LOCAL_INDEX,s.as_bytes()).map_err(|_|"Cannot save installed catalog")}
fn parse(data:&[u8],id:usize)->Option<Item>{let s=core::str::from_utf8(data).ok()?;let field=|key:&str|s.lines().find_map(|l|{let(k,v)=l.split_once('=')?;if k==key{Some(v.trim())}else{None}});if field("id")?.parse::<usize>().ok()?!=id||field("format")?!="KWP1"{return None;}let size=field("size")?.parse::<usize>().ok()?;if size<49||size>MAX_PACKAGE{return None;}let h=field("sha256")?.as_bytes();if h.len()!=64{return None;}let mut hash=[0;32];for i in 0..32{hash[i]=u8::from_str_radix(core::str::from_utf8(&h[i*2..i*2+2]).ok()?,16).ok()?;}let name=field("name")?;if name.is_empty()||name.len()>160{return None;}Some(Item{id,name:name.to_string(),author:field("author")?.to_string(),license:field("license")?.to_string(),description:field("description").unwrap_or("").to_string(),size,hash})}
fn local(id:usize)->bool{fs::file_meta(&file("pctr",id,"kwp")).is_ok()}
fn details(id:usize,offline:bool)->Result<(),&'static str>{
 let data=if offline{read(&file("dscrptn",id,"txt"),4096)?}else{download(&format!("dscrptn_{}.txt",id),4096).or_else(|_|read(&file("dscrptn",id,"txt"),4096))?};
 let item=parse(&data,id).ok_or("Invalid wallpaper metadata")?;
 let thumbnail=if offline{read(&file("thumb",id,"jpg"),8192)}else{download(&format!("thumb_{}.jpg",id),8192).or_else(|_|read(&file("thumb",id,"jpg"),8192))};
 let thumb=thumbnail.ok().and_then(|b|crate::image_decode::decode_jpeg(&b).ok()).filter(|v|v.width<=160&&v.height<=120);
 let mut s=S.lock();s.item=Some(item);s.thumb=thumb;s.message=String::from("Ready");Ok(())
}
fn install(id:usize)->Result<(),&'static str>{
 if fs::using_ram_fallback(){return Err("Persistent KosmFS required");}let old_ids=installed_ids();if !old_ids.contains(&id)&&old_ids.len()>=MAX_ITEMS{return Err("Installed catalog full");}if local(id)&&old_ids.contains(&id){return Ok(());}
 let meta=download(&format!("dscrptn_{}.txt",id),4096)?;let item=parse(&meta,id).ok_or("Invalid metadata")?;
 let used=fs::used_bytes().map_err(|_|"KosmFS not ready")?;if fs::CONFIGURED_STORAGE_BYTES.saturating_sub(used)<item.size as u64+65536{return Err("Not enough storage");}
 let packed=download(&format!("pctr_{}.kwp",id),item.size)?;if packed.len()!=item.size||Sha256::digest(&packed).as_slice()!=&item.hash[..]{return Err("Package SHA-256 mismatch");}
 if crate::wallpaper::decode_package(&packed).is_none(){return Err("Invalid KWP1 payload");}
 let _=fs::mkdir("/USER");let _=fs::mkdir(DIR);let p=file("pctr",id,"kwp");let m=file("dscrptn",id,"txt");
 fs::write_file(&m,&meta).map_err(|_|"Metadata write failed")?;
 fs::write_file(&p,&packed).map_err(|_|"KWP write failed")?;
 if fs::verify_file_sha256(&p,packed.len(),&item.hash).is_err(){let _=fs::delete_file(&p);return Err("Stored package verification failed");}
 if let Ok(t)=download(&format!("thumb_{}.jpg",id),8192){let _=fs::write_file(&file("thumb",id,"jpg"),&t);}
 let mut a=installed_ids();if !a.contains(&id){if a.len()>=MAX_ITEMS{return Err("Installed catalog full");}a.push(id);a.sort_unstable();write_index(&a)?;}Ok(())
}
fn refresh(offline:bool)->Result<(),&'static str>{let mut list=installed_ids();if !offline{let remote=download("index.txt",4096)?;for id in ids(&remote){if !list.contains(&id)&&list.len()<MAX_ITEMS{list.push(id);}}list.sort_unstable();}let first=list.first().copied();{let mut s=S.lock();s.ids=list;s.pos=0;s.item=None;s.thumb=None;s.offline=offline;s.message=String::from(if first.is_some(){"Loading details"}else{"No wallpapers in catalog"});}if let Some(id)=first{details(id,offline)?;}Ok(())}
fn queue(j:Job){if BUSY.load(Ordering::Acquire){return;}let mut q=JOB.lock();if q.is_none(){*q=Some(j);S.lock().message=String::from("Queued...");}}
pub fn open(){queue(Job::Refresh);}
fn remove(id:usize)->Result<(),&'static str>{
 let mut ids=installed_ids();if !ids.contains(&id){return Err("Not installed");}
 if crate::console::WALLPAPER_CHOICE.load(Ordering::Relaxed)==crate::wallpaper::ADDON_BASE+id{
    crate::console::WALLPAPER_CHOICE.store(3,Ordering::SeqCst);
    if crate::wallpaper::save_choice().is_err(){crate::console::WALLPAPER_CHOICE.store(crate::wallpaper::ADDON_BASE+id,Ordering::SeqCst);return Err("Wallpaper preference write failed");}
 }
 let old=ids.clone();ids.retain(|v|*v!=id);write_index(&ids)?;
 match fs::delete_file(&file("pctr",id,"kwp")){Ok(())|Err(fs::FsError::NotFound)=>{},Err(_)=>{let _=write_index(&old);return Err("Delete failed");}}
 let _=fs::delete_file(&file("dscrptn",id,"txt"));let _=fs::delete_file(&file("thumb",id,"jpg"));Ok(())
}
pub fn poll(){
 if BUSY.load(Ordering::Acquire)||crate::updater::busy()||crate::browser::navigation_active()||crate::webaccess::busy()||crate::https::transaction_active()||crate::media::loading(){return;}
 let job={JOB.lock().take()};let Some(j)=job else{return;};BUSY.store(true,Ordering::Release);TOTAL.store(0,Ordering::Relaxed);RECEIVED.store(0,Ordering::Relaxed);S.lock().message=String::from("Working...");crate::shell::update_progress_paint();
 let r=match j{Job::Refresh=>refresh(false).or_else(|_|refresh(true)),Job::Offline=>refresh(true),Job::Details(id)=>{let off=S.lock().offline;details(id,off)},Job::Install(id)=>install(id),Job::Activate(id)=>crate::wallpaper::activate_addon(id).and_then(|_|crate::wallpaper::save_choice().map_err(|_|"Wallpaper preference write failed")),Job::Remove(id)=>remove(id)};
 if matches!(j,Job::Install(_)|Job::Remove(_)|Job::Offline){reload_installed();}
 let offline=S.lock().offline;if r.is_ok()&&matches!(j,Job::Remove(_))&&offline{let _=refresh(true);}
 S.lock().message=String::from(r.err().unwrap_or("Ready"));BUSY.store(false,Ordering::Release);crate::fluent::invalidate(crate::fluent::Rect::new(0,0,4096,2160));
}
fn rect(r:Rect,n:usize)->Rect{let count=if n<4{4}else{3};let w=r.w.saturating_sub(20+4*(count-1))/count;let i=if n<4{n}else{n-4};Rect::new(r.x+10+i*(w+4),if n<4{r.y+8}else{r.bottom().saturating_sub(32)},w,26)}
fn message(en:&str)->&str{match en{
 "Ready"=>tr("Bereit","Ready"),"Working..."=>tr("Verarbeite...","Working..."),"Queued..."=>tr("Warteschlange...","Queued..."),"Loading details"=>tr("Lade Details","Loading details"),"No wallpapers in catalog"=>tr("Keine Wallpaper im Katalog","No wallpapers in catalog"),"File not found"=>tr("Datei nicht gefunden","File not found"),"File too large"=>tr("Datei zu gross","File too large"),"RAM limit"=>tr("RAM-Limit","RAM limit"),"Read failed"=>tr("Lesefehler","Read failed"),"HTTPS download failed (check network/server)"=>tr("HTTPS-Download fehlgeschlagen","HTTPS download failed (check network/server)"),"Incomplete download"=>tr("Download unvollstaendig","Incomplete download"),"Cannot save installed catalog"=>tr("Katalog nicht gespeichert","Cannot save installed catalog"),"Invalid wallpaper metadata"|"Invalid metadata"=>tr("Ungueltige Metadaten","Invalid metadata"),"Persistent KosmFS required"=>tr("KosmFS auf SSD erforderlich","Persistent KosmFS required"),"Installed catalog full"=>tr("Katalog voll","Installed catalog full"),"KosmFS not ready"=>tr("KosmFS nicht bereit","KosmFS not ready"),"Not enough storage"=>tr("Nicht genug Speicher","Not enough storage"),"Package SHA-256 mismatch"=>tr("SHA-256 stimmt nicht","Package SHA-256 mismatch"),"Invalid KWP1 payload"=>tr("Ungueltiges KWP1-Paket","Invalid KWP1 payload"),"Metadata write failed"|"KWP write failed"=>tr("Schreiben fehlgeschlagen","Write failed"),"Stored package verification failed"=>tr("Paketpruefung fehlgeschlagen","Stored package verification failed"),"Wallpaper preference write failed"=>tr("Einstellung nicht gespeichert","Wallpaper preference write failed"),"Delete failed"=>tr("Loeschen fehlgeschlagen","Delete failed"),"Not installed"=>tr("Nicht installiert","Not installed"),_=>en}}
pub fn draw(r:Rect){let p=f::palette();f::fill(r,p.surface);let s=S.lock();let labels=[tr("Online","Refresh online"),tr("Installiert","Installed"),tr("Zurueck","Previous"),tr("Weiter","Next"),if humor(){tr("Kaufen 0,00 EUR","Buy 0.00 EUR")}else{tr("Herunterladen","Download")},tr("Aktivieren","Use wallpaper"),tr("Deinstallieren","Uninstall")];
 for (i,label) in labels.iter().enumerate(){f::button(rect(r,i),label,i==4);}
 f::muted(Rect::new(r.x+10,r.y+38,r.w.saturating_sub(20),20),message(&s.message));
 if let Some(item)=&s.item{let label=format!("ID {} | {} / {}",item.id,s.pos+1,s.ids.len());f::muted(Rect::new(r.x+10,r.y+59,r.w.saturating_sub(20),18),&label);f::label(Rect::new(r.x+10,r.y+78,r.w.saturating_sub(20),20),&item.name);let y=r.y+100;if let Some(img)=&s.thumb{crate::image_present::draw_rgba(r.x+12,y,96,54,img.width,img.height,&img.pixels);}let tx=r.x+120;let tw=r.w.saturating_sub(130);f::text(Rect::new(tx,y,tw,18),&item.description,p.text);f::muted(Rect::new(tx,y+19,tw,18),&item.license);f::muted(Rect::new(tx,y+38,tw,18),&item.author);let label=format!("{} KiB | {}",item.size.div_ceil(1024),if INSTALLED.lock().iter().any(|(id,_)|*id==item.id){tr("Installiert","Installed")}else{tr("Nicht installiert","Not installed")});f::label(Rect::new(r.x+10,y+58,r.w.saturating_sub(20),20),&label);}
 let total=TOTAL.load(Ordering::Relaxed);if total>0&&BUSY.load(Ordering::Relaxed){let got=RECEIVED.load(Ordering::Relaxed).min(total);let bar=Rect::new(r.x+10,r.bottom().saturating_sub(46),r.w.saturating_sub(20),8);f::fill(bar,p.border);f::fill(Rect::new(bar.x,bar.y,bar.w*got/total,bar.h),p.accent);let label=format!("{}% - {} / {} KiB",got*100/total,got/1024,total.div_ceil(1024));f::muted(Rect::new(bar.x,bar.y.saturating_sub(19),bar.w,18),&label);}else if humor()&&r.h>=240{f::muted(Rect::new(r.x+10,r.bottom().saturating_sub(58),r.w.saturating_sub(20),22),tr("Jetzt 0,00 EUR! 50% Rabatt!","Buy for EUR 0.00! 50% off!"));}
}
pub fn click(r:Rect,x:usize,y:usize){if BUSY.load(Ordering::Acquire)||JOB.lock().is_some(){return;}let Some(n)=(0..7).find(|&n|rect(r,n).contains(x,y))else{return;};let j=match n{0=>Some(Job::Refresh),1=>Some(Job::Offline),2|3=>{let mut s=S.lock();if s.ids.is_empty(){None}else{let pos=if n==2{(s.pos+s.ids.len()-1)%s.ids.len()}else{(s.pos+1)%s.ids.len()};s.pos=pos;s.item=None;s.thumb=None;Some(Job::Details(s.ids[pos]))}},_=>{let s=S.lock();s.item.as_ref().map(|i|match n{4=>Job::Install(i.id),5=>Job::Activate(i.id),_=>Job::Remove(i.id)})}};if let Some(j)=j{queue(j);}}
