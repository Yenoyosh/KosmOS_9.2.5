//! Non-blocking system sound engine for x86 PC-speaker (PIT channel 2).
//! There is NO universal PCM/HDA output here: audio is audible only when a
//! motherboard PC-speaker/buzzer is physically present and connected.
//! Volume 0 mutes. The PC speaker has binary amplitude, so intermediate volume
//! levels are stored UI preferences rather than true analogue gain.
use core::sync::atomic::{AtomicU8,AtomicBool,Ordering};
use x86_64::instructions::port::Port;
use crate::sync::Locked;
const PIT_HZ:u32=1_193_182;
const PREF_PATH:&str="/SYSTEM/userinfo/sound.cfg";
#[derive(Clone,Copy,Debug)]
pub enum Sound{Click,Dialog,LoginOk,LoginBad,Desktop,Notify}
#[derive(Clone,Copy)]
struct Note { hz:u16, ticks:u8 }
const REST:Note=Note{hz:0,ticks:1};
const fn n(hz:u16,ticks:u8)->Note{Note{hz,ticks}}
const CLICK:&[Note]=&[n(920,1),REST];
const DIALOG:&[Note]=&[n(660,1),n(880,1),n(1175,2),REST];
const LOGIN_OK:&[Note]=&[n(784,2),n(988,2),n(1318,3),REST];
const LOGIN_BAD:&[Note]=&[n(392,3),n(294,4),REST];
const DESKTOP:&[Note]=&[n(392,2),REST,n(587,2),n(784,2),n(988,3),REST];
const NOTIFY:&[Note]=&[n(784,1),n(1175,3),REST];
fn pattern(s:Sound)->&'static[Note]{match s{Sound::Click=>CLICK,Sound::Dialog=>DIALOG,Sound::LoginOk=>LOGIN_OK,Sound::LoginBad=>LOGIN_BAD,Sound::Desktop=>DESKTOP,Sound::Notify=>NOTIFY}}
struct Engine{notes:&'static[Note],position:usize,end_tick:u64,manual:Note,using_manual:bool,active:bool,frequency:u16}
static SOUND_ENGINE:Locked<Engine>=Locked::new(Engine{notes:&[],position:0,end_tick:0,manual:REST,using_manual:false,active:false,frequency:0});
static VOLUME:AtomicU8=AtomicU8::new(65);
static PREF_LOADED:AtomicBool=AtomicBool::new(false);
// Atomic fast path: avoid locking the sound engine while no note is pending.
static ENGINE_ACTIVE:AtomicBool=AtomicBool::new(false);
pub fn volume()->u8{VOLUME.load(Ordering::Relaxed)}
fn speaker_off(){unsafe{let mut p=Port::<u8>::new(0x61);let val=p.read();p.write(val&!0x03);}}
fn speaker_on(hz:u16){
    let divisor=(PIT_HZ/(hz.max(60).min(5000) as u32)).clamp(1,65535) as u16;
    unsafe{
        let mut mode=Port::<u8>::new(0x43);let mut data=Port::<u8>::new(0x42);let mut gate=Port::<u8>::new(0x61);
        mode.write(0xB6);data.write(divisor as u8);data.write((divisor>>8)as u8);
        let v=gate.read();gate.write(v|0x03);
    }
}
fn set_frequency(e:&mut Engine,hz:u16){
    if hz==e.frequency{return;}
    if hz==0{speaker_off();}else{speaker_on(hz);}
    e.frequency=hz;
}
pub fn play(s:Sound){let mut e=SOUND_ENGINE.lock();e.notes=pattern(s);e.position=0;e.using_manual=false;e.active=true;e.end_tick=0;ENGINE_ACTIVE.store(true,Ordering::Release);}
pub fn tone(hz:u16,milliseconds:u16){
    if hz<60||hz>5000||milliseconds==0{return;}
    let mut e=SOUND_ENGINE.lock();e.manual=n(hz,((milliseconds as u32+49)/50).clamp(1,60)as u8);
    e.notes=&[];e.position=0;e.using_manual=true;e.active=true;e.end_tick=0;ENGINE_ACTIVE.store(true,Ordering::Release);
}
pub fn set_volume(v:u8){VOLUME.store(v.min(100),Ordering::SeqCst);if v==0{let mut e=SOUND_ENGINE.lock();set_frequency(&mut e,0);}}
pub fn persist_volume(){let text=[b'0'+volume()/100,b'0'+(volume()/10)%10,b'0'+volume()%10];let _=crate::storage::write_file(PREF_PATH,&text);}
pub fn load_volume(){
    if PREF_LOADED.swap(true,Ordering::SeqCst){return;}
    let mut buf=[0u8;8];if let Ok(n)=crate::storage::read_file(PREF_PATH,&mut buf){
        if let Ok(s)=core::str::from_utf8(&buf[..n]){if let Ok(value)=s.trim().parse::<u8>(){set_volume(value);}}
    }
}
pub fn poll(){
    if !ENGINE_ACTIVE.load(Ordering::Acquire){return;}
    let now=crate::networkhandle::clock_ticks();let mut e=SOUND_ENGINE.lock();
    if volume()==0 {set_frequency(&mut e,0);return;}
    if !e.active{ENGINE_ACTIVE.store(false,Ordering::Release);return;}
    if e.end_tick!=0&&now<e.end_tick{return;}
    if e.using_manual{
        if e.end_tick!=0 {e.active=false;set_frequency(&mut e,0);ENGINE_ACTIVE.store(false,Ordering::Release);return;}
        let note=e.manual;set_frequency(&mut e,note.hz);e.end_tick=now+note.ticks as u64;return;
    }
    if e.position>=e.notes.len(){e.active=false;set_frequency(&mut e,0);ENGINE_ACTIVE.store(false,Ordering::Release);return;}
    let note=e.notes[e.position];e.position+=1;
    set_frequency(&mut e,note.hz);e.end_tick=now+note.ticks as u64;
}
pub fn named(s:&str)->bool{
    let s=s.trim();
    let t=if s.eq_ignore_ascii_case("click"){Sound::Click}
      else if s.eq_ignore_ascii_case("dialog")||s.eq_ignore_ascii_case("warning"){Sound::Dialog}
      else if s.eq_ignore_ascii_case("ok")||s.eq_ignore_ascii_case("success"){Sound::LoginOk}
      else if s.eq_ignore_ascii_case("error")||s.eq_ignore_ascii_case("bad"){Sound::LoginBad}
      else if s.eq_ignore_ascii_case("startup")||s.eq_ignore_ascii_case("desktop"){Sound::Desktop}
      else if s.eq_ignore_ascii_case("notify")||s.eq_ignore_ascii_case("notification"){Sound::Notify}
      else{return false};
    play(t);true
}

/// Media PCM path. System sounds above remain on the PC-speaker engine; decoded
/// continuous audio uses HDA when available.
pub fn media_stream_begin()->bool{crate::hda_audio::stream_begin_48k_stereo()}
pub fn media_stream_push(pcm_48k_s16_stereo:&[u8])->usize{crate::hda_audio::stream_push_48k_stereo(pcm_48k_s16_stereo)}
pub fn media_stream_buffered()->usize{crate::hda_audio::stream_buffered_bytes()}
pub fn media_stream_stop(){crate::hda_audio::stop()}
