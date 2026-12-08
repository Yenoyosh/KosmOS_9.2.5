//! Bounded localStorage/sessionStorage implementation for KosmJS.
//! localStorage is persisted to KosmFS as a compact text file when possible;
//! sessionStorage lives only until reboot/browser reset.
#![allow(dead_code)]

use crate::spinlock::SpinLock;

const ENTRY_CAP:usize=48;const KEY_CAP:usize=64;const VAL_CAP:usize=384;
const LOCAL_PATH:&str="/USER/.browser_local_storage";
#[derive(Clone,Copy)]struct Entry{used:bool,key:[u8;KEY_CAP],kl:u8,val:[u8;VAL_CAP],vl:u16}
impl Entry{const fn empty()->Self{Self{used:false,key:[0;KEY_CAP],kl:0,val:[0;VAL_CAP],vl:0}}}
struct Store{e:[Entry;ENTRY_CAP],loaded:bool}
impl Store{const fn new()->Self{Self{e:[Entry::empty();ENTRY_CAP],loaded:false}}}
static LOCAL:SpinLock<Store>=SpinLock::new(Store::new());
static SESSION:SpinLock<Store>=SpinLock::new(Store::new());

fn find(s:&Store,key:&[u8])->Option<usize>{let mut i=0;while i<ENTRY_CAP{let e=&s.e[i];if e.used&&e.kl as usize==key.len()&&e.key[..e.kl as usize]==*key{return Some(i);}i+=1;}None}
fn set_in(s:&mut Store,key:&[u8],val:&[u8])->bool{if key.is_empty(){return false;}let idx=find(s,key).or_else(||{let mut i=0;while i<ENTRY_CAP{if !s.e[i].used{return Some(i);}i+=1;}None});let Some(i)=idx else{return false;};let mut e=Entry::empty();e.used=true;let kl=key.len().min(KEY_CAP);e.key[..kl].copy_from_slice(&key[..kl]);e.kl=kl as u8;let vl=val.len().min(VAL_CAP);e.val[..vl].copy_from_slice(&val[..vl]);e.vl=vl as u16;s.e[i]=e;true}
fn remove_from(s:&mut Store,key:&[u8]){if let Some(i)=find(s,key){s.e[i].used=false;}}
fn get_from(s:&Store,key:&[u8],out:&mut[u8])->Option<usize>{let i=find(s,key)?;let e=&s.e[i];let n=(e.vl as usize).min(out.len());out[..n].copy_from_slice(&e.val[..n]);Some(n)}
fn clear_store(s:&mut Store){s.e=[Entry::empty();ENTRY_CAP];}

fn ensure_local_loaded(){
    let need={let s=LOCAL.lock();!s.loaded};if !need{return;}
    let mut buf=[0u8;16*1024];let n=crate::storage::read_file(LOCAL_PATH,&mut buf).unwrap_or(0);let mut s=LOCAL.lock();if s.loaded{return;}s.loaded=true;let mut p=0usize;while p<n{let line_end=buf[p..n].iter().position(|&b|b==b'\n').map(|x|p+x).unwrap_or(n);let line=&buf[p..line_end];if let Some(eq)=line.iter().position(|&b|b==b'='){let _=set_in(&mut s,&line[..eq],&line[eq+1..]);}p=line_end.saturating_add(1);}
}
fn persist_local(){
    let s=LOCAL.lock();let mut buf=[0u8;16*1024];let mut p=0usize;for e in &s.e{if !e.used{continue;}let need=e.kl as usize+1+e.vl as usize+1;if p+need>buf.len(){break;}let kl=e.kl as usize;buf[p..p+kl].copy_from_slice(&e.key[..kl]);p+=kl;buf[p]=b'=';p+=1;let vl=e.vl as usize;buf[p..p+vl].copy_from_slice(&e.val[..vl]);p+=vl;buf[p]=b'\n';p+=1;}drop(s);let _=crate::storage::mkdir("/USER");let _=crate::storage::write_file(LOCAL_PATH,&buf[..p]);
}
pub fn local_get(key:&[u8],out:&mut[u8])->Option<usize>{ensure_local_loaded();get_from(&LOCAL.lock(),key,out)}
pub fn local_set(key:&[u8],val:&[u8])->bool{ensure_local_loaded();let ok=set_in(&mut LOCAL.lock(),key,val);if ok{persist_local();}ok}
pub fn local_remove(key:&[u8]){ensure_local_loaded();remove_from(&mut LOCAL.lock(),key);persist_local();}
pub fn local_clear(){ensure_local_loaded();clear_store(&mut LOCAL.lock());persist_local();}
pub fn session_get(key:&[u8],out:&mut[u8])->Option<usize>{get_from(&SESSION.lock(),key,out)}
pub fn session_set(key:&[u8],val:&[u8])->bool{set_in(&mut SESSION.lock(),key,val)}
pub fn session_remove(key:&[u8]){remove_from(&mut SESSION.lock(),key)}
pub fn session_clear(){clear_store(&mut SESSION.lock())}
