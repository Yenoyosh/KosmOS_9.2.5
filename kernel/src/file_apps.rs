//! Dedicated file selection screens for the PNG viewer and ZIP extractor.
use alloc::{format,string::{String,ToString},vec::Vec};
use crate::{fluent as f,storage as fs,sync::Locked};
use f::Rect;
const EMPTY:fs::NodeMeta=fs::NodeMeta{name:[0;fs::PATH_LEN],len:0,is_dir:false};
struct Picker{path:String,items:Vec<fs::NodeMeta>,offset:usize,message:String,viewing:bool}
impl Picker{const fn new()->Self{Self{path:String::new(),items:Vec::new(),offset:0,message:String::new(),viewing:false}}}
static PNG:Locked<Picker>=Locked::new(Picker::new());static ZIP:Locked<Picker>=Locked::new(Picker::new());
fn picker(zip:bool)->&'static Locked<Picker>{if zip{&ZIP}else{&PNG}}
fn name(m:&fs::NodeMeta)->&str{let n=m.name.iter().position(|v|*v==0).unwrap_or(m.name.len());core::str::from_utf8(&m.name[..n]).unwrap_or("")}
fn refresh(p:&mut Picker,zip:bool){let mut list=alloc::vec![EMPTY;512];match fs::list_dir(&p.path,&mut list){Ok(n)=>{list.truncate(n);list.retain(|m|m.is_dir||if zip{name(m).ends_with(".zip")||name(m).ends_with(".ZIP")}else{name(m).ends_with(".png")||name(m).ends_with(".PNG")});list.sort_unstable_by(|a,b|b.is_dir.cmp(&a.is_dir).then_with(||name(a).cmp(name(b))));p.items=list;p.offset=0;p.message=String::new();},Err(_)=>{p.items.clear();p.offset=0;p.message=String::from("Cannot read folder");}}}
pub fn reset(zip:bool){let mut p=picker(zip).lock();p.path=String::from("/");p.viewing=false;refresh(&mut p,zip);}
pub fn open_png(path:&str)->Result<(),&'static str>{crate::image_viewer::open(path)?;let mut p=PNG.lock();p.path=path.rsplit_once('/').map(|(d,_)|if d.is_empty(){"/"}else{d}).unwrap_or("/").to_string();p.viewing=true;p.message=String::from(path);Ok(())}
fn buttons(r:Rect)->[Rect;4]{let w=r.w.saturating_sub(26)/4;core::array::from_fn(|i|Rect::new(r.x+5+i*(w+5),r.y+4,w,27))}
fn visible(r:Rect)->usize{r.h.saturating_sub(103)/25}
pub fn draw(r:Rect,zip:bool){let p=picker(zip).lock();let pal=f::palette();f::fill(r,pal.surface);let b=buttons(r);for (i,label) in [if p.viewing{"Choose file"}else{"Parent"},"Refresh","Previous","Next"].iter().enumerate(){f::button(b[i],label,false);}
 f::label(Rect::new(r.x+8,r.y+35,r.w.saturating_sub(16),21),if p.viewing{&p.message}else{&p.path});
 if p.viewing&&!zip{crate::image_viewer::draw(r.x+3,r.y+58,r.w.saturating_sub(6),r.h.saturating_sub(62));return;}
 for (i,m) in p.items.iter().skip(p.offset).take(visible(r)).enumerate(){let row=Rect::new(r.x+5,r.y+60+i*25,r.w.saturating_sub(10),24);let label=if m.is_dir{format!("[DIR] {}",name(m))}else{format!("{}  ({} B)",name(m),m.len)};f::sidebar_item(row,&label,false);}
 f::muted(Rect::new(r.x+8,r.bottom().saturating_sub(24),r.w.saturating_sub(16),22),if p.message.is_empty(){if zip{"Choose a ZIP file to extract into a new folder."}else{"Choose a PNG file to view."}}else{&p.message});}
pub fn click(r:Rect,x:usize,y:usize,zip:bool){let mut p=picker(zip).lock();let b=buttons(r);if b[0].contains(x,y){if p.viewing{p.viewing=false;crate::image_viewer::close();}else{let path=p.path.rsplit_once('/').map(|(d,_)|if d.is_empty(){"/"}else{d}).unwrap_or("/").to_string();p.path=path;}refresh(&mut p,zip);return;}if p.viewing{return;}if b[1].contains(x,y){refresh(&mut p,zip);return;}let count=visible(r).max(1);if b[2].contains(x,y){p.offset=p.offset.saturating_sub(count);return;}if b[3].contains(x,y){if p.offset+count<p.items.len(){p.offset+=count;}return;}if y<r.y+60||y>=r.y+60+visible(r)*25||x<r.x||x>=r.right(){return;}let index=p.offset+(y-r.y-60)/25;let Some(m)=p.items.get(index).copied()else{return;};let path=if p.path=="/"{format!("/{}",name(&m))}else{format!("{}/{}",p.path,name(&m))};if m.is_dir{p.path=path;refresh(&mut p,zip);return;}if zip{p.message=match crate::zip_extract::extract(&path){Ok(n)=>format!("{} files extracted.",n),Err(e)=>String::from(e)};}else{match crate::image_viewer::open(&path){Ok(())=>{p.viewing=true;p.message=path;},Err(e)=>p.message=String::from(e)}}}
