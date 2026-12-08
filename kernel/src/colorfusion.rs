//! ColorFusion: exact run-length compression of equal adjacent framebuffer pixels.
//! Each row is independently addressable; incompressible rows remain raw.
use alloc::vec::Vec;
#[derive(Clone,Copy)]struct Row{start:usize,len:usize,rle:bool}
pub struct Image{data:Vec<u8>,rows:Vec<Row>,width:usize,bpp:usize,scratch:Vec<u8>}
impl Image{
 pub fn new(width:usize,bpp:usize,height:usize)->Option<Self>{if width==0||!(3..=4).contains(&bpp)||width.checked_mul(bpp)?.checked_mul(height)?>8*1024*1024{return None;}let mut rows=Vec::new();rows.try_reserve_exact(height).ok()?;Some(Self{data:Vec::new(),rows,width,bpp,scratch:Vec::new()})}
 pub fn push(&mut self,row:&[u8])->Option<()> {let bytes=self.width*self.bpp;if row.len()!=bytes{return None;}let packed=&mut self.scratch;packed.clear();packed.try_reserve_exact(bytes).ok()?;let mut i=0;while i<self.width{let mut n=1usize;while i+n<self.width&&n<65535&&row[i*self.bpp..(i+1)*self.bpp]==row[(i+n)*self.bpp..(i+n+1)*self.bpp]{n+=1;}if packed.len()+2+self.bpp>=bytes{packed.clear();break;}packed.extend_from_slice(&(n as u16).to_le_bytes());packed.extend_from_slice(&row[i*self.bpp..(i+1)*self.bpp]);i+=n;}
 let rle=i==self.width&&!packed.is_empty();let source=if rle{packed.as_slice()}else{row};self.data.try_reserve(source.len()).ok()?;self.rows.push(Row{start:self.data.len(),len:source.len(),rle});self.data.extend_from_slice(source);Some(())}
 pub fn finish(&mut self){self.data.shrink_to_fit();self.rows.shrink_to_fit();self.scratch=Vec::new();}
 pub fn bytes(&self)->usize{self.data.capacity()+self.rows.capacity()*core::mem::size_of::<Row>()}
 pub fn copy(&self,y:usize,x:usize,dst:&mut[u8])->bool{let Some(r)=self.rows.get(y)else{return false;};if dst.len()%self.bpp!=0||x>self.width||dst.len()/self.bpp>self.width-x{return false;}let data=&self.data[r.start..r.start+r.len];if !r.rle{dst.copy_from_slice(&data[x*self.bpp..x*self.bpp+dst.len()]);return true;}let end=x+dst.len()/self.bpp;let mut pos=0;for run in data.chunks_exact(2+self.bpp){let count=u16::from_le_bytes([run[0],run[1]])as usize;let stop=pos+count;let a=pos.max(x);let b=stop.min(end);if a<b{for k in a..b{let p=(k-x)*self.bpp;dst[p..p+self.bpp].copy_from_slice(&run[2..]);}}pos=stop;if pos>=end{return true;}}false}
 pub fn rgb(&self,y:usize,x:usize,bgr:bool)->[u8;3]{let mut buf=[0;4];let _=self.copy(y,x,&mut buf[..self.bpp]);if bgr{[buf[2],buf[1],buf[0]]}else{[buf[0],buf[1],buf[2]]}}
}
#[cfg(test)]mod tests{use super::*;#[test]fn exact(){let mut a=Image::new(100,4,2).unwrap();let r=[7u8;400];a.push(&r).unwrap();let mut b=[0;400];assert!(a.copy(0,0,&mut b));assert_eq!(b,r);assert!(a.bytes()<400);}}
