//! Disk-backed piece table. Only edited bytes and a 16 KiB read window live in RAM.
use alloc::vec::Vec;
use core::cell::{Cell,RefCell};
use crate::{storage::{self,FsError,FileMeta,PATH_LEN},text::{self,Utf8Char}};
const PAGE:usize=16*1024;
const LIMIT:usize=storage::MAX_USER_FILE_BYTES;
const MAX_PIECES:usize=32768;
#[derive(Clone,Copy)]struct Piece{added:bool,offset:usize,len:usize}
struct Cache{base:usize,data:Vec<u8>}
#[derive(Clone,Copy)]struct Anchor{row:usize,pos:usize,col:usize}
struct Index{width:usize,anchors:Vec<Anchor>}
pub struct Document{
    original:Option<FileMeta>,path:[u8;PATH_LEN],path_len:usize,len:usize,
    pieces:Vec<Piece>,added:Vec<u8>,cache:RefCell<Cache>,index:RefCell<Index>,
    logical:RefCell<Index>,revision:Cell<u64>,
}
impl Document{
    pub const fn new()->Self{Self{original:None,path:[0;PATH_LEN],path_len:0,len:0,pieces:Vec::new(),added:Vec::new(),cache:RefCell::new(Cache{base:0,data:Vec::new()}),index:RefCell::new(Index{width:0,anchors:Vec::new()}),logical:RefCell::new(Index{width:0,anchors:Vec::new()}),revision:Cell::new(0)}}
    pub fn open(path:&str)->Result<Self,FsError>{
        let mut d=Self::new();if path.len()>PATH_LEN{return Err(FsError::InvalidName);}
        d.path[..path.len()].copy_from_slice(path.as_bytes());d.path_len=path.len();
        match storage::file_meta(path){Ok(m)=>{let n=m.len as usize;if n>LIMIT{return Err(FsError::BufferTooSmall);}d.original=Some(m);d.len=n;if n>0{d.pieces.try_reserve_exact(1).map_err(|_|FsError::NoSpace)?;d.pieces.push(Piece{added:false,offset:0,len:n});}},Err(FsError::NotFound)=>{},Err(e)=>return Err(e)}
        d.revision.set(storage::revision());Ok(d)
    }
    pub fn len(&self)->usize{self.len}
    fn original_path(&self)->&str{core::str::from_utf8(&self.path[..self.path_len]).unwrap_or("")}
    fn validate(&self)->Result<(),FsError>{
        if self.path_len==0{return Ok(());}let rev=storage::revision();if self.revision.get()==rev{return Ok(());}
        match (self.original,storage::file_meta(self.original_path())){(Some(a),Ok(b)) if a.start_sector==b.start_sector&&a.len==b.len=>{},(None,Err(FsError::NotFound))=>{},_=>return Err(FsError::Io)}
        self.revision.set(rev);Ok(())
    }
    fn read_raw(&self,offset:usize,out:&mut[u8])->Result<(),FsError>{
        if offset.checked_add(out.len()).map_or(true,|e|e>self.len){return Err(FsError::BufferTooSmall);}
        let mut pos=0;let mut written=0;
        for p in &self.pieces{let end=pos+p.len;if end>offset+written&&written<out.len(){let rel=(offset+written).saturating_sub(pos);let take=(p.len-rel).min(out.len()-written);let dst=&mut out[written..written+take];if p.added{dst.copy_from_slice(&self.added[p.offset+rel..p.offset+rel+take]);}else if storage::read_extent(self.original.ok_or(FsError::Io)?,p.offset+rel,dst)?!=take{return Err(FsError::Io);}written+=take;}pos=end;if written==out.len(){return Ok(());}}
        if written==out.len(){Ok(())}else{Err(FsError::Io)}
    }
    pub fn read(&self,offset:usize,out:&mut[u8])->Result<(),FsError>{self.validate()?;self.read_raw(offset,out)}
    pub fn byte(&self,pos:usize)->Option<u8>{
        if pos>=self.len||self.validate().is_err(){return None;}
        let mut c=self.cache.borrow_mut();let base=pos/PAGE*PAGE;
        if c.base!=base||c.data.is_empty(){let n=(self.len-base).min(PAGE);c.data.clear();c.data.try_reserve_exact(n).ok()?;c.data.resize(n,0);if self.read_raw(base,&mut c.data).is_err(){c.data.clear();return None;}c.base=base;}
        c.data.get(pos-base).copied()
    }
    pub fn decode(&self,pos:usize)->Option<Utf8Char>{let mut b=[0;4];let n=self.len.saturating_sub(pos).min(4);if n==0{return None;}for i in 0..n{b[i]=self.byte(pos+i)?;}text::decode_next(&b[..n],0)}
    pub fn prev(&self,at:usize)->usize{let mut p=at.min(self.len).saturating_sub(1);while p>0&&self.byte(p).map_or(false,|b|b&0xc0==0x80){p-=1;}p}
    pub fn next(&self,at:usize)->usize{self.decode(at).map_or(self.len,|d|at+d.byte_len)}
    fn push(v:&mut Vec<Piece>,p:Piece){if p.len==0{return;}if let Some(last)=v.last_mut(){if last.added==p.added&&last.offset+last.len==p.offset{last.len+=p.len;return;}}v.push(p);}
    pub fn replace(&mut self,a:usize,b:usize,data:&[u8])->Result<(),FsError>{
        self.validate()?;if a>b||b>self.len{return Err(FsError::InvalidName);}
        let size=self.len-(b-a)+data.len();if size>LIMIT||self.added.len()+data.len()>LIMIT||self.pieces.len()+3>MAX_PIECES{return Err(FsError::NoSpace);}
        // Fast append to the existing add buffer; ordinary typing adds no piece allocation.
        if a==self.len&&b==a&&self.pieces.last().map_or(false,|p|p.added&&p.offset+p.len==self.added.len()){
            self.added.try_reserve(data.len()).map_err(|_|FsError::NoSpace)?;self.added.extend_from_slice(data);self.pieces.last_mut().unwrap().len+=data.len();self.len=size;self.invalidate(a);return Ok(());
        }
        let mut pieces=Vec::new();pieces.try_reserve_exact(self.pieces.len()+3).map_err(|_|FsError::NoSpace)?;self.added.try_reserve(data.len()).map_err(|_|FsError::NoSpace)?;
        let insert=Piece{added:true,offset:self.added.len(),len:data.len()};let mut pos=0;let mut done=false;
        for &p in &self.pieces{let end=pos+p.len;if pos<a{let n=a.min(end)-pos;Self::push(&mut pieces,Piece{len:n,..p});}if !done&&end>=a{Self::push(&mut pieces,insert);done=true;}if end>b{let skip=b.saturating_sub(pos);Self::push(&mut pieces,Piece{offset:p.offset+skip,len:p.len-skip,..p});}pos=end;}
        if !done{Self::push(&mut pieces,insert);}self.added.extend_from_slice(data);self.pieces=pieces;self.len=size;self.invalidate(a);Ok(())
    }
    fn invalidate(&mut self,at:usize){let cache=self.cache.get_mut();if at<cache.base.saturating_add(PAGE){cache.data.clear();}for index in [self.index.get_mut(),self.logical.get_mut()]{index.anchors.retain(|a|a.pos<at);}}
    pub fn save(&mut self,path:&str)->Result<(),FsError>{
        self.validate()?;if path==self.original_path()&&self.original.is_some()&&self.added.is_empty()&&self.pieces.len()==1&&self.pieces[0].offset==0&&self.original.map_or(false,|m|m.len as usize==self.len){return Ok(());}
        storage::write_file_stream(path,self.len,|offset,out|self.read_raw(offset,out))?;
        let m=storage::file_meta(path)?;self.original=Some(m);self.path.fill(0);self.path[..path.len()].copy_from_slice(path.as_bytes());self.path_len=path.len();self.added=Vec::new();self.pieces.clear();if self.len>0{self.pieces.push(Piece{added:false,offset:0,len:self.len});}self.revision.set(storage::revision());self.cache.get_mut().data.clear();Ok(())
    }
    fn scan(&self,width:usize,target_row:Option<usize>,target_pos:Option<usize>)->Anchor{
        let width=width.max(1);let mut idx=if width==usize::MAX{self.logical.borrow_mut()}else{self.index.borrow_mut()};
        if idx.width!=width{idx.width=width;idx.anchors.clear();}
        let mut a=idx.anchors.iter().rev().copied().find(|a|target_row.map_or(true,|r|a.row<=r)&&target_pos.map_or(true,|p|a.pos<=p)).unwrap_or(Anchor{row:0,pos:0,col:0});
        loop{
            let next=self.decode(a.pos);
            if a.col>=width&&next.map_or(true,|c|c.ch!='\n'){a.row+=1;a.col=0;}
            if a.col==0&&a.row%64==0&&idx.anchors.last().map_or(true,|p|p.pos<a.pos){if idx.anchors.len()<8192&&idx.anchors.try_reserve(1).is_ok(){idx.anchors.push(a);}}
            if target_row.map_or(false,|r|a.row>=r)||target_pos.map_or(false,|p|a.pos>=p){return a;}
            let Some(ch)=next else{return a;};a.pos+=ch.byte_len;if ch.ch=='\n'{a.row+=1;a.col=0;}else{a.col+=1;}
        }
    }
    pub fn position(&self,at:usize,width:usize)->(usize,usize){let a=self.scan(width,None,Some(at.min(self.len)));(a.row,a.col)}
    pub fn row_start(&self,row:usize,width:usize)->(usize,usize){let a=self.scan(width,Some(row),None);(a.row,a.pos)}
    pub fn row_exists(&self,row:usize,width:usize)->bool{self.row_start(row,width).0==row}
    pub fn line_bounds(&self,line:usize)->Option<(usize,usize)>{let (r,start)=self.row_start(line,usize::MAX);if r!=line{return None;}let mut end=start;while end<self.len&&self.byte(end)?!=b'\n'{end+=1;}Some((start,end))}
    pub fn index_at(&self,row:usize,col:usize,width:usize)->usize{let(r,mut pos)=self.row_start(row,width);if r!=row{return self.len;}let mut c=0;while c<col&&c<width{let Some(d)=self.decode(pos)else{break;};if d.ch=='\n'{break;}pos+=d.byte_len;c+=1;}pos}
}

#[cfg(test)] mod regression {
    use super::*;
    #[test] fn append_invalidates_partial_cached_page() {
        let mut d=Document::new();
        d.replace(0,0,b"abc").unwrap();
        assert_eq!(d.byte(2),Some(b'c'));
        d.replace(3,3,b"d").unwrap();
        assert_eq!(d.byte(3),Some(b'd'));
        assert_eq!(d.position(4,usize::MAX),(0,4));
        d.replace(4,4,"ä".as_bytes()).unwrap();
        assert_eq!(d.decode(4).unwrap().ch,'ä');
        d.replace(1,2,b"XY").unwrap();
        let mut out=[0;7];d.read(0,&mut out).unwrap();
        assert_eq!(&out,"aXYcdä".as_bytes());
    }
    #[test] fn page_boundary_insert_and_delete() {
        let mut d=Document::new();
        let original=alloc::vec![b'a';PAGE];d.replace(0,0,&original).unwrap();
        assert_eq!(d.byte(PAGE-1),Some(b'a'));
        d.replace(PAGE,PAGE,b"bc").unwrap();
        assert_eq!(d.byte(PAGE),Some(b'b'));
        d.replace(PAGE-1,PAGE,b"").unwrap();
        assert_eq!(d.byte(PAGE-1),Some(b'b'));
        assert_eq!(d.byte(PAGE),Some(b'c'));
    }
}
