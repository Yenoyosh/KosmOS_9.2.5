//! UTC RTC clock used for TLS certificate validity checks.
//!
//! TLS fails closed if a coherent and plausible RTC timestamp cannot be read.

use x86_64::instructions::port::Port;
use embedded_tls::blocking::TlsClock;

pub struct KosTlsClock;

impl TlsClock for KosTlsClock {
    fn now() -> Option<u64> { unix_time() }
}

fn cmos_read(reg: u8) -> u8 {
    unsafe {
        let mut idx: Port<u8> = Port::new(0x70);
        let mut data: Port<u8> = Port::new(0x71);
        // Keep NMI enabled; only the low 7 bits select the CMOS register.
        idx.write(reg & 0x7f);
        data.read()
    }
}

#[inline]
fn bcd(v: u8) -> u8 { (v & 0x0f) + ((v >> 4) * 10) }

#[derive(Clone, Copy, PartialEq, Eq)]
struct Rtc { sec:u8, min:u8, hour:u8, day:u8, month:u8, year:u16 }

fn snapshot() -> Option<Rtc> {
    let mut guard=0usize;
    while (cmos_read(0x0a) & 0x80) != 0 {
        guard += 1;
        if guard > 100_000 { return None; }
        core::hint::spin_loop();
    }
    let sec0=cmos_read(0x00);
    let min0=cmos_read(0x02);
    let hour0=cmos_read(0x04);
    let day0=cmos_read(0x07);
    let month0=cmos_read(0x08);
    let year0=cmos_read(0x09);
    let status_b=cmos_read(0x0b);
    let sec1=cmos_read(0x00);
    if sec0 != sec1 { return None; }

    let binary=(status_b & 0x04)!=0;
    let mode24=(status_b & 0x02)!=0;
    let cv=|v:u8| if binary {v} else {bcd(v)};
    let mut hour=if binary {hour0 & 0x7f} else {bcd(hour0 & 0x7f)};
    if !mode24 {
        let pm=(hour0 & 0x80)!=0;
        hour %= 12;
        if pm { hour=hour.saturating_add(12); }
    }
    let sec=cv(sec0); let min=cv(min0); let day=cv(day0); let month=cv(month0); let yy=cv(year0) as u16;
    // KosmOS-supported machines use the PC RTC year byte. Interpret 00..69 as 2000..2069,
    // 70..99 as 1970..1999, matching common firmware practice.
    let year=if yy < 70 {2000+yy} else {1900+yy};
    if sec>59 || min>59 || hour>23 || day==0 || day>31 || month==0 || month>12 { return None; }
    Some(Rtc{sec,min,hour,day,month,year})
}

fn leap(y:u16)->bool { (y%4==0 && y%100!=0) || y%400==0 }
fn dim(y:u16,m:u8)->u8 { match m {1|3|5|7|8|10|12=>31,4|6|9|11=>30,2=>if leap(y){29}else{28},_=>0} }

pub fn raw_unix_time() -> Option<u64> {
    // Require two identical coherent snapshots so an RTC tick cannot create a mixed date/time.
    let mut a=snapshot()?;
    let mut tries=0;
    loop {
        let b=snapshot()?;
        if a==b { break; }
        a=b; tries+=1; if tries>8{return None;}
    }
    if a.year < 2024 || a.year > 2099 || a.day > dim(a.year,a.month) { return None; }
    let mut days=0u64;
    let mut y=1970u16;
    while y<a.year { days += if leap(y){366}else{365}; y+=1; }
    let mut m=1u8;
    while m<a.month { days += dim(a.year,m) as u64; m+=1; }
    days += (a.day-1) as u64;
    let raw=days*86_400 + a.hour as u64*3_600 + a.min as u64*60 + a.sec as u64;
    let correction=0i64;
    let adjusted=(raw as i64).saturating_add(correction);
    if adjusted<0{return None;}
    Some(adjusted as u64)
}

static CORRECTION: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
pub fn unix_time()->Option<u64>{
    #[cfg(not(test))]
    let raw=x86_64::instructions::interrupts::without_interrupts(raw_unix_time)?;
    #[cfg(test)]
    let raw=1794050400u64;
    raw.checked_add_signed(CORRECTION.load(core::sync::atomic::Ordering::Relaxed))
}
pub fn load_adjustment(){
    const NEW:&str="/SYSTEM/userinfo/changedby.time"; const OLD:&str="/SYSTEM/userinfo/clock-seconds.cfg";
    let mut b=[0;32];
    let mut loaded=None;
    if let Ok(n)=crate::storage::read_file(NEW,&mut b){loaded=core::str::from_utf8(&b[..n]).ok().and_then(|s|s.trim().parse::<i64>().ok());}
    if loaded.is_none(){if let Ok(n)=crate::storage::read_file(OLD,&mut b){loaded=core::str::from_utf8(&b[..n]).ok().and_then(|s|s.trim().parse::<i64>().ok());if loaded.is_some(){let _=crate::storage::write_file(NEW,&b[..n]);}}}
    CORRECTION.store(loaded.filter(|x|x.unsigned_abs()<86400).unwrap_or(0),core::sync::atomic::Ordering::Relaxed);
}
pub fn time()->Option<(u8,u8,u8)>{let t=unix_time()?%86400;Some(((t/3600)as u8,((t/60)%60)as u8,(t%60)as u8))}
pub fn set_time(h:u8,m:u8,s:u8)->Result<(),crate::storage::FsError>{
    if h>23||m>59||s>59{return Err(crate::storage::FsError::InvalidName);}
    let raw=x86_64::instructions::interrupts::without_interrupts(raw_unix_time).ok_or(crate::storage::FsError::Io)?;
    let delta=absolute_adjustment(raw,h,m,s);
    CORRECTION.store(delta,core::sync::atomic::Ordering::Relaxed);
    let mut b=[0u8;24];let mut i=24;let mut v=delta.unsigned_abs();loop{i-=1;b[i]=b'0'+(v%10)as u8;v/=10;if v==0{break;}}if delta<0{i-=1;b[i]=b'-';}crate::storage::write_file("/SYSTEM/userinfo/changedby.time",&b[i..])
}
pub fn date()->Option<(u8,u8,u16)>{let mut days=unix_time()?/86400;let mut year=1970;loop{let n=if leap(year){366}else{365};if days<n{break;}days-=n;year+=1;}let mut month=1;while days>=dim(year,month)as u64{days-=dim(year,month)as u64;month+=1;}Some((days as u8+1,month,year))}

fn absolute_adjustment(raw:u64,h:u8,m:u8,s:u8)->i64{h as i64*3600+m as i64*60+s as i64-(raw%86400)as i64}
#[cfg(test)]mod tests{use super::*;#[test]fn manual_time_no_wrap_or_accumulation(){let raw=1794000000/86400*86400+3*3600+27*60;let delta=absolute_adjustment(raw,20,21,37);assert_eq!((raw as i64+delta)%86400,20*3600+21*60+37);assert_eq!((raw as i64+1+delta)%86400,20*3600+21*60+38);assert_eq!(absolute_adjustment(raw,1,2,3),1*3600+2*60+3-(3*3600+27*60));}}
