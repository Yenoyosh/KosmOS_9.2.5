//! Real PS/2 Set-1 and USB-HID keypad decoder. NumLock is shared across inputs.
//! The BIOS LED state is not queried: NumLock starts enabled and toggles on press.
use core::sync::atomic::{AtomicBool,Ordering};
use crate::input::InputEvent;
static NUM_LOCK: AtomicBool=AtomicBool::new(true);
static PS2_NUM_HELD: AtomicBool=AtomicBool::new(false);
pub fn enabled()->bool{NUM_LOCK.load(Ordering::Relaxed)}
pub fn toggle(){NUM_LOCK.fetch_xor(true,Ordering::SeqCst);}
fn number(ch:char)->InputEvent{InputEvent::Printable(ch)}
fn movement(pos:u8)->Option<InputEvent>{match pos{8=>Some(InputEvent::Up),2=>Some(InputEvent::Down),4=>Some(InputEvent::Left),6=>Some(InputEvent::Right),3=>Some(InputEvent::Backspace),_=>None}}
// Some(None) = consumed without textual event. Extended cursor keys are separate.
pub fn ps2(code:u8,extended:bool)->Option<Option<InputEvent>>{
    let down=code & 0x80==0;let key=code & 0x7f;
    if extended{
        return match key{
            0x35=>Some(if down{Some(number('/'))}else{None}),
            0x1c=>Some(if down{Some(InputEvent::Enter)}else{None}),
            _=>None,
        };
    }
    if key==0x45{
        if !down{PS2_NUM_HELD.store(false,Ordering::SeqCst);}
        else if !PS2_NUM_HELD.swap(true,Ordering::SeqCst){toggle();}
        return Some(None);
    }
    let val=match key{
        0x47=>Some((7,'7')),0x48=>Some((8,'8')),0x49=>Some((9,'9')),
        0x4b=>Some((4,'4')),0x4c=>Some((5,'5')),0x4d=>Some((6,'6')),
        0x4f=>Some((1,'1')),0x50=>Some((2,'2')),0x51=>Some((3,'3')),
        0x52=>Some((0,'0')),0x53=>Some((10,',')),_=>None};
    if let Some((pos,ch))=val{
        return Some(if !down{None}else if enabled(){Some(number(ch))}else{movement(pos)});
    }
    match key{
        0x37=>Some(if down{Some(number('*'))}else{None}),
        0x4a=>Some(if down{Some(number('-'))}else{None}),
        0x4e=>Some(if down{Some(number('+'))}else{None}),
        _=>None,
    }
}
pub fn usb(code:u8)->Option<Option<InputEvent>>{
    if code==0x53{toggle();return Some(None);}
    match code{
        0x54=>Some(Some(number('/'))),0x55=>Some(Some(number('*'))),
        0x56=>Some(Some(number('-'))),0x57=>Some(Some(number('+'))),
        0x58=>Some(Some(InputEvent::Enter)),
        0x59..=0x61=>{
            let pos=code-0x58;
            Some(if enabled(){Some(number(char::from(b'0'+pos)))}else{movement(pos)})
        },
        0x62=>Some(if enabled(){Some(number('0'))}else{None}),
        0x63=>Some(if enabled(){Some(number(','))}else{Some(InputEvent::Backspace)}),
        0x67=>Some(Some(number('='))),
        _=>None,
    }
}
