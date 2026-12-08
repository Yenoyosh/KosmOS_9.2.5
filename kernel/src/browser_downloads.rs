//! Browser downloads for KosmOS.
//! Saves bounded response bodies into /USER/DESKTOP/Downloads using KosmFS.
#![allow(dead_code)]

use crate::spinlock::SpinLock;
use crate::storage::{self,FsError};

const DIR:&str="/USER/DESKTOP/Downloads";
const DATA_CAP:usize=64*1024;
const NAME_CAP:usize=96;
struct Scratch{buf:[u8;DATA_CAP]}
static SCRATCH:SpinLock<Scratch>=SpinLock::new(Scratch{buf:[0;DATA_CAP]});

#[derive(Clone,Copy)]pub struct DownloadInfo{pub name:[u8;NAME_CAP],pub name_len:usize,pub bytes:usize,pub truncated:bool}
impl DownloadInfo{const fn empty()->Self{Self{name:[0;NAME_CAP],name_len:0,bytes:0,truncated:false}}}
#[derive(Clone,Copy,Debug)]pub enum DownloadError{NoDocument,FetchFailed,TooLarge,InvalidName,Fs(FsError)}

fn ensure_dir()->Result<(),DownloadError>{for p in ["/USER","/USER/DESKTOP",DIR]{match storage::mkdir(p){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(DownloadError::Fs(e)),}}Ok(())}
fn sanitize_name(raw:&[u8],out:&mut[u8;NAME_CAP])->usize{let mut n=0usize;for &b in raw{if n>=out.len(){break;}let c=if b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_'|b'(' | b')'){b}else if b==b' ' {b'_'}else{continue};out[n]=c;n+=1;}while n>0&&out[n-1]==b'.'{n-=1;}if n==0{let d=b"download.bin";out[..d.len()].copy_from_slice(d);return d.len();}n}
fn filename_from_url(url:&[u8],out:&mut[u8;NAME_CAP])->usize{let no_query=url.split(|&b|b==b'?' ).next().unwrap_or(url);let part=no_query.rsplit(|&b|b==b'/').next().unwrap_or(b"");if part.is_empty(){sanitize_name(b"download.bin",out)}else{sanitize_name(part,out)}}
fn filename_from_disposition(cd:&[u8],out:&mut[u8;NAME_CAP])->Option<usize>{let mut i=0usize;while i+9<=cd.len(){if cd[i..i+9].eq_ignore_ascii_case(b"filename="){let mut s=i+9;while s<cd.len()&&cd[s].is_ascii_whitespace(){s+=1;}let (a,b)=if s<cd.len()&&(cd[s]==b'\''||cd[s]==b'"'){let q=cd[s];s+=1;let a=s;while s<cd.len()&&cd[s]!=q{s+=1;}(a,s)}else{let a=s;while s<cd.len()&&cd[s]!=b';'{s+=1;}(a,s)};return Some(sanitize_name(&cd[a..b],out));}i+=1;}None}
fn unique_path(name:&[u8],out:&mut[u8;192])->Option<usize>{let prefix=b"/USER/DESKTOP/Downloads/";if prefix.len()+name.len()>out.len(){return None;}out[..prefix.len()].copy_from_slice(prefix);out[prefix.len()..prefix.len()+name.len()].copy_from_slice(name);let base=prefix.len()+name.len();let path=core::str::from_utf8(&out[..base]).ok()?;if storage::file_meta(path).is_err(){return Some(base);}let mut attempt=1u32;while attempt<100{let mut p=prefix.len();let stem_end=name.iter().rposition(|&b|b==b'.').unwrap_or(name.len());let ext=&name[stem_end..];if p+stem_end+8+ext.len()>out.len(){return None;}out[p..p+stem_end].copy_from_slice(&name[..stem_end]);p+=stem_end;out[p]=b'_';p+=1;let mut digits=[0u8;10];let mut x=attempt;let mut dn=0usize;while x>0{digits[dn]=b'0'+(x%10)as u8;dn+=1;x/=10;}while dn>0{dn-=1;out[p]=digits[dn];p+=1;}out[p..p+ext.len()].copy_from_slice(ext);p+=ext.len();let s=core::str::from_utf8(&out[..p]).ok()?;if storage::file_meta(s).is_err(){return Some(p);}attempt+=1;}None}
fn save_bytes(name:&[u8],data:&[u8],truncated:bool)->Result<DownloadInfo,DownloadError>{ensure_dir()?;if data.len()>DATA_CAP{return Err(DownloadError::TooLarge);}let mut clean=[0u8;NAME_CAP];let nl=sanitize_name(name,&mut clean);let mut path=[0u8;192];let pl=unique_path(&clean[..nl],&mut path).ok_or(DownloadError::InvalidName)?;let p=core::str::from_utf8(&path[..pl]).map_err(|_|DownloadError::InvalidName)?;storage::write_file(p,data).map_err(DownloadError::Fs)?;let mut info=DownloadInfo::empty();info.name[..nl].copy_from_slice(&clean[..nl]);info.name_len=nl;info.bytes=data.len();info.truncated=truncated;Ok(info)}

pub fn save_current()->Result<DownloadInfo,DownloadError>{let meta=crate::webaccess::meta();if !meta.parsed||meta.body_len==0{return Err(DownloadError::NoDocument);}let mut scratch=SCRATCH.lock();let n=crate::webaccess::body_copy(0,&mut scratch.buf);let mut cd=[0u8;192];let cdn=crate::webaccess::content_disposition_copy(&mut cd);let mut current=[0u8;256];let cn=crate::browser::current_copy(&mut current);let mut name=[0u8;NAME_CAP];let nl=filename_from_disposition(&cd[..cdn],&mut name).unwrap_or_else(||filename_from_url(&current[..cn],&mut name));save_bytes(&name[..nl],&scratch.buf[..n],meta.truncated)}
pub fn download_https(url:&str,suggested:Option<&[u8]>)->Result<DownloadInfo,DownloadError>{let meta=crate::web_fetch::fetch(url).map_err(|_|DownloadError::FetchFailed)?;let mut scratch=SCRATCH.lock();let n=crate::web_fetch::body_copy(&mut scratch.buf);let mut cd=[0u8;192];let cdn=crate::web_fetch::content_disposition_copy(&mut cd);let mut name=[0u8;NAME_CAP];let nl=if let Some(s)=suggested{sanitize_name(s,&mut name)}else{filename_from_disposition(&cd[..cdn],&mut name).unwrap_or_else(||filename_from_url(url.as_bytes(),&mut name))};save_bytes(&name[..nl],&scratch.buf[..n],meta.truncated)}
