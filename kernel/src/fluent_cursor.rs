//! Cursor sprites only: no USB/HID parsing or mouse acceleration changes.
#![allow(dead_code)]
#[repr(u8)]
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum CursorKind { Arrow=0, Text=1, Hand=2, ResizeH=3, ResizeV=4, ResizeNWSE=5, ResizeNESW=6, Move=7, Busy=8 }
pub const SIZE: usize=28;
const STRIDE: usize=SIZE*SIZE*4;
static PIXELS: &[u8;STRIDE*9]=include_bytes!("../assets/fluent_cursors_28.rgba");
pub fn sprite(kind: CursorKind) -> &'static [u8] { let start=kind as usize*STRIDE; &PIXELS[start..start+STRIDE] }
pub fn hotspot(kind: CursorKind) -> (usize,usize) {
    match kind { CursorKind::Arrow|CursorKind::Busy=>(2,1),CursorKind::Hand=>(9,3),_=>(14,14) }
}
