//! KosmOS Recycle Bin: in-volume rename + metadata; no heap or drivers.
//! Metadata is written BEFORE moving the file. A failed move rolls it back.
//! NOTE: KosmFS is not journaled; sudden power loss is not transactional.
use crate::storage::{self,FsError,NodeMeta,PATH_LEN};
use crate::sync::Locked;
const EMPTY_META: NodeMeta = NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false };
static TRASH_LISTING: Locked<[NodeMeta; storage::MAX_ENTRIES]> = Locked::new([EMPTY_META; storage::MAX_ENTRIES]);
const TRASH:&str="/USER/TRASH";

pub fn init()->Result<(),FsError>{
    for path in ["/USER",TRASH] {
        match storage::mkdir(path){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(e)}
    }
    Ok(())
}
fn record_path(id:usize,marker:u8)->[u8;20]{
    let mut p=[0u8;20];let prefix=b"/USER/TRASH/";p[..prefix.len()].copy_from_slice(prefix);
    p[prefix.len()]=marker;
    let mut v=id;
    for at in (prefix.len()+1..prefix.len()+5).rev(){p[at]=b'0'+(v%10) as u8;v/=10;}
    p
}
fn as_path<'a>(p:&'a [u8;20])->&'a str{core::str::from_utf8(&p[..17]).unwrap_or("")}
fn id_from_name(s:&str)->Option<usize>{
    let b=s.as_bytes();if b.len()!=5||b[0]!=b'T'||!b[1..].iter().all(|x|x.is_ascii_digit()){return None;}
    let mut n=0usize;for c in &b[1..]{n=n*10+(*c-b'0') as usize;}Some(n)
}
pub fn is_trash(path:&str)->bool{path==TRASH}
pub fn trash_path()->&'static str{TRASH}
pub fn slot_from_name(name:&str)->Option<usize>{id_from_name(name)}
pub fn is_item(name:&str)->bool{id_from_name(name).is_some()}
pub fn original_name(name:&str,out:&mut [u8;PATH_LEN])->Option<usize>{
    let id=id_from_name(name)?;let key=record_path(id,b'M');let n=storage::read_file(as_path(&key),out).ok()?;
    if n==0||n>PATH_LEN {return None;}Some(n)
}
pub fn move_to_trash(src:&str)->Result<(),FsError>{
    init()?;
    if src=="/"||src==TRASH||src.starts_with("/USER/TRASH/")||src.len()>PATH_LEN{return Err(FsError::InvalidName);}
    if src.is_empty(){return Err(FsError::InvalidName);}
    for id in 0..10000{
        let item=record_path(id,b'T');let meta=record_path(id,b'M');
        let tp=as_path(&item);let mp=as_path(&meta);
        if storage::file_meta(mp).is_ok()||storage::file_meta(tp).is_ok()||storage::is_dir(tp).is_ok(){continue;}
        storage::write_file(mp,src.as_bytes())?;
        match storage::rename_path_checked(src,tp){Ok(())=>return Ok(()),Err(e)=>{let _=storage::delete_file(mp);return Err(e);}}
    }
    Err(FsError::NoSpace)
}
pub fn restore(name:&str)->Result<(),FsError>{
    let id=id_from_name(name).ok_or(FsError::InvalidName)?;let item=record_path(id,b'T');let tp=as_path(&item);
    let mut data=[0u8;PATH_LEN];let n=original_name(name,&mut data).ok_or(FsError::NotFound)?;
    let dst=core::str::from_utf8(&data[..n]).map_err(|_|FsError::InvalidName)?;
    // rename_path_checked rejects collisions and missing parent; never overwrite.
    storage::rename_path_checked(tp,dst)?;
    let meta=record_path(id,b'M');storage::delete_file(as_path(&meta))?;
    Ok(())
}
pub fn permanently_remove(name:&str)->Result<(),FsError>{
    let id=id_from_name(name).ok_or(FsError::InvalidName)?;let item=record_path(id,b'T');let tp=as_path(&item);
    match storage::is_dir(tp){Ok(true)=>storage::delete_dir_recursive(tp)?,Ok(false)=>storage::delete_file(tp)?,Err(e)=>return Err(e)}
    let meta=record_path(id,b'M');storage::delete_file(as_path(&meta))
}
pub fn empty()->Result<usize,FsError>{
    // Do not allocate 64 * 136 bytes on the kernel stack.
    let mut found=TRASH_LISTING.lock();let count=storage::list_dir(TRASH,&mut *found)?;
    let mut removed=0;
    for entry in found[..count].iter(){let n=entry.name.iter().position(|c|*c==0).unwrap_or(PATH_LEN);let name=core::str::from_utf8(&entry.name[..n]).unwrap_or("");
        if is_item(name){permanently_remove(name)?;removed+=1;}}
    Ok(removed)
}

/// Restore the most recent matching original path from the persistent trash.
pub fn restore_path(path:&str)->Result<(),FsError>{
    let mut found=TRASH_LISTING.lock();let n=storage::list_dir(TRASH,&mut *found)?;
    let mut best=None;for e in &found[..n]{let end=e.name.iter().position(|&b|b==0).unwrap_or(PATH_LEN);let name=core::str::from_utf8(&e.name[..end]).unwrap_or("");if let Some(id)=id_from_name(name){let mut b=[0;PATH_LEN];if original_name(name,&mut b).map(|n|&b[..n]==path.as_bytes()).unwrap_or(false){best=Some(best.map_or(id,|v:usize|v.max(id)));}}}
    drop(found);let id=best.ok_or(FsError::NotFound)?;let name=record_path(id,b'T');restore(core::str::from_utf8(&name[12..17]).map_err(|_|FsError::InvalidName)?)
}
