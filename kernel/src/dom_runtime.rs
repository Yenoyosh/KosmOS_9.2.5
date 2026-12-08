//! Mutable DOM/property overlay for source-backed HTML nodes.
//! Attribute and form-value changes are bounded and live outside the immutable
//! network body, so JavaScript can modify the page without rewriting HTTP data.
#![allow(dead_code)]

use crate::spinlock::SpinLock;

const ENTRY_CAP:usize=768;
const NAME_CAP:usize=40;
const VALUE_CAP:usize=2048;

#[derive(Clone,Copy)]
struct Entry{used:bool,node:u16,name:[u8;NAME_CAP],name_len:u8,value:[u8;VALUE_CAP],value_len:u16,removed:bool}
impl Entry{const fn empty()->Self{Self{used:false,node:u16::MAX,name:[0;NAME_CAP],name_len:0,value:[0;VALUE_CAP],value_len:0,removed:false}}}
struct Runtime{entries:[Entry;ENTRY_CAP],next:usize}
impl Runtime{const fn new()->Self{Self{entries:[Entry::empty();ENTRY_CAP],next:0}}}
static RUNTIME:SpinLock<Runtime>=SpinLock::new(Runtime::new());

pub fn reset(){let mut r=RUNTIME.lock();r.entries=[Entry::empty();ENTRY_CAP];r.next=0;}
fn name_eq(e:&Entry,name:&[u8])->bool{e.name_len as usize==name.len()&&e.name[..e.name_len as usize].eq_ignore_ascii_case(name)}
fn slot_for(r:&Runtime,node:u16,name:&[u8])->Option<usize>{let mut i=0usize;while i<ENTRY_CAP{let e=&r.entries[i];if e.used&&e.node==node&&name_eq(e,name){return Some(i);}i+=1;}None}
pub fn set(node:u16,name:&[u8],value:&[u8])->bool{
    if name.is_empty(){return false;}let mut r=RUNTIME.lock();let idx=slot_for(&r,node,name).unwrap_or_else(||{let i=r.next%ENTRY_CAP;r.next=(r.next+1)%ENTRY_CAP;i});let mut e=Entry::empty();e.used=true;e.node=node;let nl=name.len().min(NAME_CAP);e.name[..nl].copy_from_slice(&name[..nl]);e.name_len=nl as u8;let vl=value.len().min(VALUE_CAP);e.value[..vl].copy_from_slice(&value[..vl]);e.value_len=vl as u16;r.entries[idx]=e;true
}
pub fn remove(node:u16,name:&[u8])->bool{let mut r=RUNTIME.lock();if let Some(i)=slot_for(&r,node,name){r.entries[i].removed=true;return true;}let idx=r.next%ENTRY_CAP;r.next=(r.next+1)%ENTRY_CAP;let mut e=Entry::empty();e.used=true;e.node=node;e.removed=true;let nl=name.len().min(NAME_CAP);e.name[..nl].copy_from_slice(&name[..nl]);e.name_len=nl as u8;r.entries[idx]=e;true}
pub fn get_copy(node:u16,name:&[u8],out:&mut[u8])->Option<usize>{let r=RUNTIME.lock();let i=slot_for(&r,node,name)?;let e=&r.entries[i];if e.removed{return None;}let n=(e.value_len as usize).min(out.len());out[..n].copy_from_slice(&e.value[..n]);Some(n)}
pub fn contains_override(node:u16,name:&[u8])->Option<bool>{let r=RUNTIME.lock();let i=slot_for(&r,node,name)?;Some(!r.entries[i].removed)}
pub fn set_value(node:u16,value:&[u8])->bool{set(node,b"value",value)}
pub fn value_copy(node:u16,out:&mut[u8])->Option<usize>{get_copy(node,b"value",out)}
pub fn set_checked(node:u16,checked:bool){if checked{let _=set(node,b"checked",b"");}else{let _=remove(node,b"checked");}}
pub fn checked(node:u16)->Option<bool>{contains_override(node,b"checked")}
