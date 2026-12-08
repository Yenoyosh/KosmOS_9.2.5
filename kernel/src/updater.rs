//! Component-only FileUpdate. Incompatible layouts require USB installation.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8,AtomicU32,AtomicU64,AtomicBool,Ordering};
use crate::storage as disk;
use sha2::{Digest,Sha256};
const HOST:&str="minispiele.org";
const FILE_KERNEL_HEADER:&str="/kosmos/updates/hoch.elf.header";
const FILE_BOOT_HEADER:&str="/kosmos/updates/ich.bin.header";
const FILE_KERNEL:&str="/kosmos/updates/hoch.elf";
const FILE_BOOT:&str="/kosmos/updates/ich.bin";
const LOCAL_KERNEL_HEADER:&str="/SYSTEM/64/hoch.elf.header";
const LOCAL_BOOT_HEADER:&str="/SYSTEM/64/ich.bin.header";
const LOCAL_COMMIT:&str="/SYSTEM/64/yo.shi";
const FILEBOOT_ABI:u32=0x3142464B; // "KFB1"; stable across compatible FileUpdates
static PROGRESS:AtomicU32=AtomicU32::new(0);
static BUSY:AtomicBool=AtomicBool::new(false);
static UI:AtomicBool=AtomicBool::new(false);
static LAST_UI:AtomicU64=AtomicU64::new(0);
static LAST_PAINT:AtomicU64=AtomicU64::new(0);
static REQUEST:AtomicU8=AtomicU8::new(0);
static STATE:AtomicU8=AtomicU8::new(0);
static VERSION:AtomicU32=AtomicU32::new(0);
static FILE_REASON:AtomicU8=AtomicU8::new(0);
pub fn fallback_reason()->&'static str{match FILE_REASON.load(Ordering::Relaxed){1=>"No component headers",2=>"Installed FAT kernel slot differs",3=>"Local SYSTEM/64 unavailable",_=>""}}

pub fn busy()->bool{BUSY.load(Ordering::Acquire)}
pub fn progress()->usize{PROGRESS.load(Ordering::Relaxed)as usize}
pub fn available_version()->u32{VERSION.load(Ordering::Relaxed)}
/// Called outside network/storage locks, including DNS/TCP/TLS waits.
pub fn service_ui(){
    if !busy()||UI.load(Ordering::Relaxed){return;}
    let now=crate::networkhandle::clock_ticks();
    if now.saturating_sub(LAST_UI.load(Ordering::Relaxed))<1{return;}
    if UI.swap(true,Ordering::Acquire){return;}
    LAST_UI.store(now,Ordering::Relaxed);
    crate::shell::poll();
    if now.saturating_sub(LAST_PAINT.load(Ordering::Relaxed))>=5{
        LAST_PAINT.store(now,Ordering::Relaxed);crate::shell::update_progress_paint();
    }
    UI.store(false,Ordering::Release);
}
pub fn status()->&'static str{let(de,en)=match STATE.load(Ordering::Relaxed){
    1=>("Version wird geprueft ...","Checking version ..."),
    2=>("KosmOS ist aktuell","KosmOS is up to date"),
    3=>("Neue Version verfuegbar","New version available"),
    4=>("FileUpdate: Header pruefen / geaenderte SYSTEM/64-Dateien laden ...","FileUpdate: checking header / downloading changed SYSTEM/64 files ..."),
    5=>("Inkompatibles Layout: USB-Installation erforderlich","Incompatible layout: USB installation required"),
    6=>("Download fehlgeschlagen; erneut versuchen","Download failed; retry"),
    9=>("SSD-Schreib-/Prueffehler","SSD write/verification failed"),
    11=>("Update-Header ungueltig oder beschaedigt","Invalid or damaged update header"),
    13=>("Dateien auf SSD schreiben und pruefen ...","Writing and verifying files on disk ..."),
    12=>("Update installiert. Einfach neu starten.","Update installed. Simply restart."),
    _=>("Noch nicht auf Updates geprueft","Updates have not been checked yet")};crate::shell::ui_translate(de,en)}
pub fn request(download:bool){if !busy(){let _=REQUEST.compare_exchange(0,if download{2}else{1},Ordering::AcqRel,Ordering::Relaxed);}}
pub fn parse_version(bytes:&[u8])->Option<u32>{let text=core::str::from_utf8(bytes).ok()?.trim().trim_start_matches('v');let mut it=text.split('.');let a=it.next()?.parse::<u8>().ok()?;let b=it.next()?.parse::<u8>().ok()?;let c=it.next()?.parse::<u16>().ok()?;if it.next().is_some(){return None;}Some((a as u32)<<24|(b as u32)<<16|c as u32)}
fn check()->Result<u32,()>{
    for attempt in 0..3{
        let mut b=[0;64];let mut pos=0;
        match crate::https::download_get(HOST,"/kosmos/updates/latest_version.txt",64,|chunk|{if pos+chunk.len()>b.len(){return false;}b[pos..pos+chunk.len()].copy_from_slice(chunk);pos+=chunk.len();true}){
            Ok(_)=>return parse_version(&b[..pos]).ok_or(()),
            Err(_)=>{if attempt<2{crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();}}
        }
    }
    Err(())
}
fn word(b:&[u8],p:usize)->u32{u32::from_le_bytes(b[p..p+4].try_into().unwrap())}
#[derive(Clone,Copy)]
struct KernelUpdateHeader{version:u32,size:usize,hash:[u8;32],original_boot_lba:u32,fat_kernel_lba:u32,kernel_sectors:u32}
#[derive(Clone,Copy)]
struct BootUpdateHeader{version:u32,size:usize,hash:[u8;32]}
fn line_value<'a>(text:&'a str,key:&str)->Option<&'a str>{for line in text.lines(){if let Some(v)=line.strip_prefix(key){return Some(v.trim());}}None}
fn dec_usize(s:&str)->Option<usize>{let mut n=0usize;if s.is_empty(){return None;}for b in s.bytes(){if !b.is_ascii_digit(){return None;}n=n.checked_mul(10)?.checked_add((b-b'0')as usize)?;}Some(n)}
fn hex32(s:&str)->Option<[u8;32]>{if s.len()!=64{return None;}let mut o=[0u8;32];let b=s.as_bytes();fn h(c:u8)->Option<u8>{match c{b'0'..=b'9'=>Some(c-b'0'),b'a'..=b'f'=>Some(c-b'a'+10),b'A'..=b'F'=>Some(c-b'A'+10),_=>None}}for i in 0..32{o[i]=(h(b[i*2])?<<4)|h(b[i*2+1])?;}Some(o)}
fn parse_kernel_header(bytes:&[u8])->Option<KernelUpdateHeader>{let text=core::str::from_utf8(bytes).ok()?;if !text.starts_with("KOSMOS-HOCHELF-1\n"){return None;}Some(KernelUpdateHeader{version:parse_version(line_value(text,"version=")?.as_bytes())?,size:dec_usize(line_value(text,"size=")?)?,hash:hex32(line_value(text,"sha256=")?)?,original_boot_lba:dec_usize(line_value(text,"original_boot_lba=")?)?.try_into().ok()?,fat_kernel_lba:dec_usize(line_value(text,"fat_kernel_lba=")?)?.try_into().ok()?,kernel_sectors:dec_usize(line_value(text,"kernel_sectors=")?)?.try_into().ok()?})}
fn parse_boot_header(bytes:&[u8])->Option<BootUpdateHeader>{let text=core::str::from_utf8(bytes).ok()?;if !text.starts_with("KOSMOS-ICHBIN-1\n"){return None;}Some(BootUpdateHeader{version:parse_version(line_value(text,"version=")?.as_bytes())?,size:dec_usize(line_value(text,"size=")?)?,hash:hex32(line_value(text,"sha256=")?)?})}
fn fetch_small(path:&str,out:&mut[u8])->Result<usize,()>{let mut pos=0usize;crate::https::download_get(HOST,path,out.len(),|c|{if pos+c.len()>out.len(){return false;}out[pos..pos+c.len()].copy_from_slice(c);pos+=c.len();true}).map_err(|_|())?;Ok(pos)}
fn fetch_component(path:&str,size:usize,hash:[u8;32],base:u32,span:u32)->Result<Vec<u8>,()>{if size==0||size>10*1024*1024{return Err(());}let mut out=Vec::new();out.try_reserve_exact(size).map_err(|_|())?;let mut got=0usize;crate::https::download_get(HOST,path,size,|c|{if got+c.len()>size{return false;}out.extend_from_slice(c);got+=c.len();PROGRESS.store(base+((got as u64*span as u64/size as u64)as u32),Ordering::Relaxed);service_ui();true}).map_err(|_|())?;if out.len()!=size||Sha256::digest(&out)[..]!=hash{return Err(());}Ok(out)}
fn verify_kos_file(path:&str,size:usize,hash:[u8;32])->Result<(),()>{disk::verify_file_sha256(path,size,&hash).map_err(|_|())}
const PAIRS:[(&str,&str);5]=[
    ("/SYSTEM/64/hoch.elf.new","/SYSTEM/64/hoch.elf"),
    ("/SYSTEM/64/ich.bin.new","/SYSTEM/64/ich.bin"),
    ("/SYSTEM/64/hoch.elf.header.new",LOCAL_KERNEL_HEADER),
    ("/SYSTEM/64/ich.bin.header.new",LOCAL_BOOT_HEADER),
    ("/SYSTEM/64/yo.shi.new",LOCAL_COMMIT),
];
fn stage(path:&str,data:&[u8],hash:[u8;32])->Result<(),()>{
    STATE.store(13,Ordering::Relaxed);crate::shell::update_progress_paint();
    disk::write_file(path,data).map_err(|_|())?;
    disk::update_flush().map_err(|_|())?;
    verify_kos_file(path,data.len(),hash)?;Ok(())
}
fn stage_small(path:&str,data:&[u8])->Result<(),()>{let hash:[u8;32]=Sha256::digest(data).into();stage(path,data,hash)}
fn file_update(version:u32)->Result<bool,()>{
    FILE_REASON.store(0,Ordering::Relaxed);
    if disk::using_ram_fallback()||!disk::is_v9_format().unwrap_or(false){FILE_REASON.store(3,Ordering::Relaxed);return Ok(false);}
    let mut mbr=[0u8;512];disk::read_installed_boot_sector(0,&mut mbr).map_err(|_|())?;
    let count=word(&mbr,420);
    if count<4||count>disk::BOOT_PAYLOAD_MAX_SECTORS||&mbr[424..428]!=b"FBV9"{FILE_REASON.store(2,Ordering::Relaxed);return Ok(false);}
    let mut footer=[0u8;512];disk::read_installed_boot_sector(count-1,&mut footer).map_err(|_|())?;
    if &footer[..8]!=b"K64SYS2\0"||&footer[36..44]!=b"SYSTEM64"{FILE_REASON.store(2,Ordering::Relaxed);return Ok(false);}
    let installed_size=word(&footer,24) as usize;
    let cluster=word(&footer,20);
    let Some(installed_fat_lba)=cluster.checked_sub(2).and_then(|n|n.checked_mul(footer[56] as u32)).and_then(|n|n.checked_add(word(&footer,48)))else{FILE_REASON.store(2,Ordering::Relaxed);return Ok(false);};
    let installed_boot_lba=word(&footer,64);
    let mut kb=[0u8;512];let kn=match fetch_small(FILE_KERNEL_HEADER,&mut kb){Ok(n)=>n,Err(_)=>{FILE_REASON.store(1,Ordering::Relaxed);return Err(());}};
    let mut bb=[0u8;512];let bn=fetch_small(FILE_BOOT_HEADER,&mut bb)?;
    STATE.store(11,Ordering::Relaxed);
    let k=parse_kernel_header(&kb[..kn]).ok_or(())?;let b=parse_boot_header(&bb[..bn]).ok_or(())?;
    if k.version!=version||b.version!=version||b.size<4||b.size>65024{return Err(());}
    if k.original_boot_lba!=installed_boot_lba||k.fat_kernel_lba!=installed_fat_lba||k.kernel_sectors as usize!=installed_size.div_ceil(512)||k.size!=installed_size||k.size!=10*1024*1024{FILE_REASON.store(2,Ordering::Relaxed);return Ok(false);}
    for &(_,path) in &PAIRS{if disk::file_meta(path).is_err(){FILE_REASON.store(3,Ordering::Relaxed);return Ok(false);}}
    for &(tmp,_) in &PAIRS{match disk::delete_file(tmp){Ok(())|Err(disk::FsError::NotFound)=>{},Err(_)=>{STATE.store(9,Ordering::Relaxed);return Err(());}}}
    let mut pairs:Vec<(&str,&str)>=Vec::new();pairs.try_reserve_exact(5).map_err(|_|())?;
    // Download and stage one component at a time; no simultaneous kernel/loader buffers.
    if verify_kos_file(PAIRS[0].1,k.size,k.hash).is_err(){
        STATE.store(4,Ordering::Relaxed);let data=fetch_component(FILE_KERNEL,k.size,k.hash,50,700)?;
        stage(PAIRS[0].0,&data,k.hash)?;pairs.push(PAIRS[0]);
    }
    if verify_kos_file(PAIRS[1].1,b.size,b.hash).is_err(){
        STATE.store(4,Ordering::Relaxed);let data=fetch_component(FILE_BOOT,b.size,b.hash,750,150)?;
        if data[data.len()-4..]!=version.to_le_bytes(){STATE.store(11,Ordering::Relaxed);return Err(());}
        stage(PAIRS[1].0,&data,b.hash)?;pairs.push(PAIRS[1]);
    }
    PROGRESS.store(920,Ordering::Relaxed);
    stage_small(PAIRS[2].0,&kb[..kn])?;pairs.push(PAIRS[2]);
    stage_small(PAIRS[3].0,&bb[..bn])?;pairs.push(PAIRS[3]);
    let mut marker=[0u8;12];marker[..4].copy_from_slice(&FILEBOOT_ABI.to_le_bytes());marker[4..8].copy_from_slice(&version.to_le_bytes());marker[8..12].copy_from_slice(&1u32.to_le_bytes());
    stage_small(PAIRS[4].0,&marker)?;pairs.push(PAIRS[4]);
    // Publish only after every staged file is verified. No MBR/preloader writes.
    disk::commit_system64_set(&pairs).map_err(|_|())?;disk::update_flush().map_err(|_|())?;
    PROGRESS.store(1000,Ordering::Relaxed);Ok(true)
}
pub fn poll(){
    let task=REQUEST.swap(0,Ordering::AcqRel);if task==0{return;}
    if crate::webaccess::busy(){let _=REQUEST.compare_exchange(0,task,Ordering::AcqRel,Ordering::Relaxed);return;}
    BUSY.store(true,Ordering::Release);STATE.store(1,Ordering::Relaxed);PROGRESS.store(0,Ordering::Relaxed);crate::shell::update_progress_paint();let result=(||{let v=check()?;VERSION.store(v,Ordering::Relaxed);if v<=crate::version::IMAGE_TAG{STATE.store(2,Ordering::Relaxed);return Ok(());}STATE.store(3,Ordering::Relaxed);if task==2{STATE.store(4,Ordering::Relaxed);crate::shell::update_progress_paint();if file_update(v)?{PROGRESS.store(1000,Ordering::Relaxed);STATE.store(12,Ordering::Relaxed);}else{STATE.store(5,Ordering::Relaxed);}}Ok::<(),()>(())})();if result.is_err(){let state=STATE.load(Ordering::Relaxed);if state==13{STATE.store(9,Ordering::Relaxed);}else if state<7{STATE.store(6,Ordering::Relaxed);}}BUSY.store(false,Ordering::Release);crate::fluent::invalidate(crate::fluent::Rect::new(0,0,4096,2160));}
