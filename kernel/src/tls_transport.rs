//! Blocking embedded-io adapter around KosmOS' single native TCP connection.
//! Used only while an HTTPS transaction owns the TCP connection.

use embedded_io::{Error, ErrorKind, ErrorType, Read, Write};
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,AtomicU64,AtomicUsize,Ordering};

const RX_CAP:usize=64*1024; // exceeds our 32 KiB advertised TCP window
const IO_TIMEOUT_TICKS:u64=8*20; // each blocked TLS I/O step is bounded.
const CONNECT_TIMEOUT_TICKS:u64=8*20;
const TRANSACTION_TIMEOUT_TICKS:u64=40*20; // no HTTPS operation may make the OS appear hung indefinitely.

#[derive(Debug,Clone,Copy)]
pub enum TcpIoError { TimedOut, Reset, Closed, Overflow, NotConnected, SendFailed }
impl core::fmt::Display for TcpIoError {
    fn fmt(&self,f:&mut core::fmt::Formatter<'_>)->core::fmt::Result{write!(f,"{:?}",self)}
}
impl core::error::Error for TcpIoError {}
impl Error for TcpIoError {
    fn kind(&self)->ErrorKind { match self {
        Self::TimedOut=>ErrorKind::TimedOut,
        Self::Reset=>ErrorKind::ConnectionReset,
        Self::Closed=>ErrorKind::BrokenPipe,
        Self::Overflow=>ErrorKind::OutOfMemory,
        Self::NotConnected=>ErrorKind::NotConnected,
        Self::SendFailed=>ErrorKind::Other,
    }}
}

struct State {connected:bool,closed:bool,error:bool,overflow:bool,rx:[u8;RX_CAP],len:usize,head:usize}
impl State {const fn new()->Self{Self{connected:false,closed:false,error:false,overflow:false,rx:[0;RX_CAP],len:0,head:0}}}
static STATE:SpinLock<State>=SpinLock::new(State::new());
static LAST_ERROR:SpinLock<&'static str>=SpinLock::new("");
pub fn last_error()->&'static str{*LAST_ERROR.lock()}
static LAST_TIMEOUT:AtomicBool=AtomicBool::new(false);
static TRANSACTION_START:AtomicU64=AtomicU64::new(0);

static RX_BYTES:AtomicUsize=AtomicUsize::new(0);
static TX_BYTES:AtomicUsize=AtomicUsize::new(0);
pub fn byte_counts()->(usize,usize){(RX_BYTES.load(Ordering::Relaxed),TX_BYTES.load(Ordering::Relaxed))}
pub fn last_timeout()->bool{LAST_TIMEOUT.load(Ordering::SeqCst)}
fn reset_state(){*LAST_ERROR.lock()="";RX_BYTES.store(0,Ordering::Relaxed);TX_BYTES.store(0,Ordering::Relaxed);LAST_TIMEOUT.store(false,Ordering::SeqCst);TRANSACTION_START.store(crate::networkhandle::clock_ticks(),Ordering::Relaxed);let mut s=STATE.lock();s.connected=false;s.closed=false;s.error=false;s.overflow=false;s.len=0;s.head=0;}

pub fn on_tcp_connected(){STATE.lock().connected=true;}
pub fn on_tcp_closed(){STATE.lock().closed=true;}
pub fn on_tcp_error(msg:&'static str){*LAST_ERROR.lock()=msg;STATE.lock().error=true;}
pub fn on_tcp_data(data:&[u8]){
    RX_BYTES.fetch_add(data.len(),Ordering::Relaxed);
    let mut s=STATE.lock();
    let room=RX_CAP.saturating_sub(s.len); let n=room.min(data.len());
    if n>0 {let start=(s.head+s.len)%RX_CAP;let first=n.min(RX_CAP-start);s.rx[start..start+first].copy_from_slice(&data[..first]);s.rx[..n-first].copy_from_slice(&data[first..n]);s.len+=n;}
    if n<data.len(){s.overflow=true;s.error=true;}
}

fn pump(){
    // Do not call shell/USB dispatch here: HTTPS can be entered while the GUI
    // owns the Shell lock. Re-entering shell input from this synchronous path
    // would deadlock the whole desktop. Network polling is lock-independent;
    // updater UI servicing is active only when updater::poll owns the request.
    crate::networkhandle::poll();
    crate::updater::service_ui();
    // Media/image HTTPS jobs run from the main loop rather than a desktop
    // click handler. If SHELL is free, service queued input while TLS waits.
    // https::transaction_active() prevents a click from nesting a second TLS
    // transaction into this one; Close/Stop can still abort the connection.
    if !crate::updater::busy(){crate::shell::network_ui_yield();}
    // HTTPS/TCP waits are genuine idle waits. Sleep until the next interrupt
    // when interrupts are enabled instead of burning a core in a busy loop.
    // This does not touch the normal FluentWave frame loop.
    if x86_64::instructions::interrupts::are_enabled(){x86_64::instructions::hlt();}
    else{for _ in 0..64{core::hint::spin_loop();}}
}
fn expired(start:u64,limit:u64)->bool {crate::networkhandle::clock_ticks().saturating_sub(start)>=limit}
fn transaction_expired()->bool{if crate::updater::busy(){return false;}let start=TRANSACTION_START.load(Ordering::Relaxed);start!=0&&expired(start,TRANSACTION_TIMEOUT_TICKS)}
fn timeout_error(msg:&'static str)->TcpIoError{*LAST_ERROR.lock()=msg;LAST_TIMEOUT.store(true,Ordering::SeqCst);TcpIoError::TimedOut}

pub struct KosTcpStream { active:bool }
impl KosTcpStream {
    pub fn connect(ip:[u8;4],port:u16)->Result<Self,TcpIoError>{
        crate::networkhandle::tcp_abort();
        crate::networkhandle::tcp_owner_tls();
        reset_state();
        if !crate::networkhandle::tcp_connect(ip,port){*LAST_ERROR.lock()="TCP start failed: IPv4 configuration / destination";crate::networkhandle::tcp_owner_web();return Err(TcpIoError::NotConnected);}
        let start=crate::networkhandle::clock_ticks();
        loop {
            let (connected,error)={let s=STATE.lock();(s.connected,s.error)};
            if connected{return Ok(Self{active:true});}
            if error{crate::networkhandle::tcp_abort();crate::networkhandle::tcp_owner_web();return Err(TcpIoError::Reset);}
            if expired(start,CONNECT_TIMEOUT_TICKS)||transaction_expired(){let e=timeout_error("TCP/HTTPS transaction timeout");crate::networkhandle::tcp_abort();crate::networkhandle::tcp_owner_web();return Err(e);}
            pump();
        }
    }
    pub fn finish(mut self){if self.active{crate::networkhandle::tcp_close();for _ in 0..8{pump();}crate::networkhandle::tcp_abort();crate::networkhandle::tcp_owner_web();self.active=false;}}
}
impl Drop for KosTcpStream {fn drop(&mut self){if self.active{crate::networkhandle::tcp_abort();crate::networkhandle::tcp_owner_web();self.active=false;}}}
impl ErrorType for KosTcpStream {type Error=TcpIoError;}
impl Read for KosTcpStream {
    fn read(&mut self,out:&mut[u8])->Result<usize,Self::Error>{
        if out.is_empty(){return Ok(0);} let start=crate::networkhandle::clock_ticks();
        loop {
            {
                let mut s=STATE.lock();
                if s.overflow{return Err(TcpIoError::Overflow);}
                if s.error{return Err(TcpIoError::Reset);}
                if s.len>0 {
                    let n=out.len().min(s.len);let first=n.min(RX_CAP-s.head);out[..first].copy_from_slice(&s.rx[s.head..s.head+first]);out[first..n].copy_from_slice(&s.rx[..n-first]);
                    s.head=(s.head+n)%RX_CAP;s.len-=n;return Ok(n);
                }
                if s.closed{return Ok(0);}
            }
            if expired(start,IO_TIMEOUT_TICKS)||transaction_expired(){return Err(timeout_error("TLS read/transaction timeout"));}
            pump();
        }
    }
}
impl Write for KosTcpStream {
    fn write(&mut self,data:&[u8])->Result<usize,Self::Error>{
        if !STATE.lock().connected{return Err(TcpIoError::NotConnected);}
        let mut off=0usize;
        while off<data.len(){
            let n=(data.len()-off).min(1360);
            if !crate::networkhandle::tcp_tls_send(&data[off..off+n]){return Err(TcpIoError::SendFailed);}
            TX_BYTES.fetch_add(n,Ordering::Relaxed);
            let start=crate::networkhandle::clock_ticks();
            while !crate::networkhandle::tcp_tls_acked() {
                {let s=STATE.lock();if s.error{return Err(TcpIoError::Reset);}if s.closed{return Err(TcpIoError::Closed);}}
                if expired(start,IO_TIMEOUT_TICKS)||transaction_expired(){return Err(timeout_error("TLS write/transaction timeout"));}
                pump();
            }
            off+=n;
            // Give RX/ACK processing a chance between full-sized records.
            pump();
        }
        Ok(off)
    }
    fn flush(&mut self)->Result<(),Self::Error>{pump();Ok(())}
}

pub fn resolve_host(host:&str)->Result<[u8;4],TcpIoError>{
    if let Some(ip)=crate::networkhandle::parse_ipv4_text(host){return Ok(ip);}
    // The network layer retries DNS every 2 s. 8.9.0 timed HTTPS out after
    // only 3 s, so one dropped UDP reply could fail before fallback attempts.
    let queue_start=crate::networkhandle::clock_ticks();
    while !crate::networkhandle::dns_begin(host){
        if expired(queue_start,2*20)||transaction_expired(){return Err(TcpIoError::NotConnected);}
        pump();
    }
    let start=crate::networkhandle::clock_ticks();
    loop {
        if let Some(ip)=crate::networkhandle::dns_result(){return Ok(ip);}
        if crate::networkhandle::dns_failed(){return Err(TcpIoError::Reset);}
        if expired(start,14*20)||transaction_expired(){return Err(timeout_error("DNS/HTTPS transaction timeout"));}
        pump();
    }
}
