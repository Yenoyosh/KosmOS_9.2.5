//! Browser file picker + bounded multipart/form-data builder.
#![allow(dead_code)]
use alloc::{string::String,vec::Vec};
use crate::{dom::{self,Document,NodeKind},spinlock::SpinLock};

const MAX_UPLOAD:usize=1024*1024;
const BOUNDARY:&str="----KosmOS8_8_0Boundary7MA4YWxk";
#[derive(Clone)]struct Pick{node:u16,path:String}
static PICKS:SpinLock<Vec<Pick>>=SpinLock::new(Vec::new());
static PICKING:SpinLock<Option<u16>>=SpinLock::new(None);
pub struct PostData{pub body:Vec<u8>,pub content_type:String}
static POST:SpinLock<Option<PostData>>=SpinLock::new(None);

pub fn begin(node:u16){*PICKING.lock()=Some(node);}
pub fn picking()->bool{PICKING.lock().is_some()}
pub fn cancel(){*PICKING.lock()=None;}
pub fn choose(path:&str)->bool{
 let Some(node)=PICKING.lock().take() else{return false;};
 if crate::storage::file_meta(path).is_err(){return false;}
 let mut p=PICKS.lock();if let Some(x)=p.iter_mut().find(|x|x.node==node){x.path.clear();x.path.push_str(path);}else{p.push(Pick{node,path:String::from(path)});}true
}
pub fn path_for(node:u16)->Option<String>{PICKS.lock().iter().find(|x|x.node==node).map(|x|x.path.clone())}
pub fn take_post()->Option<PostData>{POST.lock().take()}
fn append_header(out:&mut Vec<u8>,name:&[u8]){out.extend_from_slice(b"--");out.extend_from_slice(BOUNDARY.as_bytes());out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");out.extend_from_slice(name);out.extend_from_slice(b"\"");}
fn safe_leaf(path:&str)->&str{path.rsplit('/').next().filter(|x|!x.is_empty()).unwrap_or("upload.bin")}
fn mime(path:&str)->&'static str{let p=path.as_bytes();if p.ends_with(b".png"){"image/png"}else if p.ends_with(b".jpg")||p.ends_with(b".jpeg")||p.ends_with(b".JPG")||p.ends_with(b".JPEG"){"image/jpeg"}else if p.ends_with(b".svg"){"image/svg+xml"}else if p.ends_with(b".txt"){"text/plain"}else if p.ends_with(b".json"){"application/json"}else if p.ends_with(b".zip"){"application/zip"}else if p.ends_with(b".avi"){"video/x-msvideo"}else if p.ends_with(b".wav"){"audio/wav"}else{"application/octet-stream"}}
pub fn prepare(d:&Document,form:u16,submit:u16,src:&[u8])->bool{
 let mut out=Vec::new();
 for i in 0..d.node_len{
  let node=i as u16;if !crate::browser_forms::associated_with_form(d,node,form,src)||d.nodes[i].kind!=NodeKind::Element||dom::find_attr(d,node,b"disabled",src).is_some(){continue;}
  let tag=dom::node_name(d,node,src);let ty=dom::find_attr(d,node,b"type",src).unwrap_or(b"");let kind=crate::browser_forms::kind_for(tag,d,node,src);
  if matches!(kind,Some(crate::browser_forms::ControlKind::Button))&&node!=submit{continue;}
  let Some(name)=dom::find_attr(d,node,b"name",src) else{continue;};if name.is_empty(){continue;}
  if tag.eq_ignore_ascii_case(b"input")&&ty.eq_ignore_ascii_case(b"file"){
   let Some(path)=path_for(node) else{continue;};let Ok(meta)=crate::storage::file_meta(&path) else{continue;};let len=meta.len as usize;if len>MAX_UPLOAD{return false;}
   let mut bytes=Vec::new();bytes.resize(len,0);let Ok(got)=crate::storage::read_file(&path,&mut bytes) else{return false;};bytes.truncate(got);
   append_header(&mut out,name);out.extend_from_slice(b"; filename=\"");out.extend_from_slice(safe_leaf(&path).as_bytes());out.extend_from_slice(b"\"\r\nContent-Type: ");out.extend_from_slice(mime(&path).as_bytes());out.extend_from_slice(b"\r\n\r\n");out.extend_from_slice(&bytes);out.extend_from_slice(b"\r\n");continue;
  }
  let hidden=tag.eq_ignore_ascii_case(b"input")&&ty.eq_ignore_ascii_case(b"hidden");if kind.is_none()&&!hidden{continue;}
  let mut val=[0u8;4096];let n=crate::browser_forms::value_copy(d,node,src,&mut val);
  append_header(&mut out,name);out.extend_from_slice(b"\r\n\r\n");out.extend_from_slice(&val[..n]);out.extend_from_slice(b"\r\n");
 }
 out.extend_from_slice(b"--");out.extend_from_slice(BOUNDARY.as_bytes());out.extend_from_slice(b"--\r\n");
 let mut ct=String::from("multipart/form-data; boundary=");ct.push_str(BOUNDARY);*POST.lock()=Some(PostData{body:out,content_type:ct});true
}
