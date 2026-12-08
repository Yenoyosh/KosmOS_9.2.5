//! Fixed-capacity mouse queue. Motion is coalesced; button edges and wheel events
//! stay ordered. The interrupt path performs no disk I/O or GUI rendering.
#![allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerEvent { pub x:usize,pub y:usize,pub left:bool,pub right:bool,pub wheel:i8 }
impl PointerEvent {pub const EMPTY:Self=Self{x:0,y:0,left:false,right:false,wheel:0};}
pub struct PointerQueue { pub events:[PointerEvent;64],pub len:usize }
impl PointerQueue {
    pub const fn new()->Self{Self{events:[PointerEvent::EMPTY;64],len:0}}
    pub fn push(&mut self,e:PointerEvent){
        if self.len>0 {
            let last=&mut self.events[self.len-1];
            if last.left==e.left&&last.right==e.right&&last.wheel==0&&e.wheel==0 {*last=e;return;}
        }
        if self.len==self.events.len(){
            // Preserve the newest release/press rather than ever leaving a
            // stuck button. Overflow is bounded and counted by the desktop.
            self.events.copy_within(1..self.len,0);self.len-=1;
        }
        self.events[self.len]=e;self.len+=1;
    }
    pub fn drain(&mut self)->([PointerEvent;64],usize){let n=self.len;self.len=0;(self.events,n)}
}
#[cfg(test)] mod tests {
    use super::*;
    #[test]fn motion_coalesces_but_edges_do_not(){let mut q=PointerQueue::new();for x in 0..200{q.push(PointerEvent{x,..PointerEvent::EMPTY});}assert_eq!(q.len,1);q.push(PointerEvent{x:200,left:true,..PointerEvent::EMPTY});q.push(PointerEvent{x:250,left:true,..PointerEvent::EMPTY});q.push(PointerEvent{x:250,..PointerEvent::EMPTY});assert_eq!(q.len,3);let(e,n)=q.drain();assert_eq!(n,3);assert!(!e[0].left&&e[1].left&&!e[2].left);assert_eq!(q.len,0);}
    #[test]fn wheel_repeats_are_not_lost(){let mut q=PointerQueue::new();for _ in 0..20{q.push(PointerEvent{wheel:1,..PointerEvent::EMPTY});}assert_eq!(q.len,20);}
    #[test]fn overflow_keeps_release(){let mut q=PointerQueue::new();for x in 0..1000{q.push(PointerEvent{x,left:x%2==0,..PointerEvent::EMPTY});}assert_eq!(q.len,64);assert!(!q.events[63].left);}
}
