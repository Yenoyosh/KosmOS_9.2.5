//! KosmOS WebAccess 1.1 - HTTP/1.1 over the native KosmOS TCP stack.
//!
//! v7.80.075 keeps RAW bytes intact while the browser may parse HTTP framing automatically:
//!   1. TCP bytes are kept byte-for-byte in RAW_RESPONSE.
//!   2. Only afterwards does the HTTP parser inspect status/headers/body.
//! The raw response is never replaced by the parsed representation.
//!
//! HTTPS uses the separate verified TLS 1.3 layer. HTTP and HTTPS both feed the
//! same byte-for-byte RAW response store so the existing parser/browser remains unchanged.
#![allow(dead_code)]

use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,AtomicU64,Ordering};

// Browser text editing must never rebuild the complete DOM/CSS visual for each
// key. Edits mark the visual dirty and are coalesced after a short idle gap.
static FORM_REFLOW_DIRTY:AtomicBool=AtomicBool::new(false);
static FORM_LAST_EDIT_TICK:AtomicU64=AtomicU64::new(0);
// Plain HTTP uses an asynchronous state machine. Bound the whole request just
// like HTTPS so a dead DHCP/DNS/TCP peer cannot leave the browser busy forever.
const HTTP_REQUEST_TIMEOUT_TICKS:u64=40*20;
static HTTP_REQUEST_START:AtomicU64=AtomicU64::new(0);

// Large JS-heavy pages (YouTube/Google) routinely exceed 1 MiB. These are
// static response stores, not kernel-stack temporaries, so raising the cap does
// not reintroduce the v8.7.0 stack overflow regression.
pub const RAW_CAP: usize = 6 * 1024 * 1024;
pub const BODY_CAP: usize = 6 * 1024 * 1024;
const URL_CAP: usize = 256;
const HOST_CAP: usize = 96;
const PATH_CAP: usize = 192;
const HEADER_VALUE_CAP: usize = 192;

// CompactCore 9.2.5: keep the two very large HTTP byte stores outside the
// non-zero-initialized WebState. The storage is all-zero and therefore lands
// in .bss; WebState keeps the same field syntax through these zero-sized views.
// Access remains serialized by the existing WEB lock.
static mut WEB_RAW_STORAGE: [u8; RAW_CAP] = [0; RAW_CAP];
static mut WEB_BODY_STORAGE: [u8; BODY_CAP] = [0; BODY_CAP];

struct WebRaw;
impl core::ops::Deref for WebRaw {
    type Target = [u8; RAW_CAP];
    fn deref(&self) -> &Self::Target {
        unsafe { &*core::ptr::addr_of!(WEB_RAW_STORAGE) }
    }
}
impl core::ops::DerefMut for WebRaw {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { &mut *core::ptr::addr_of_mut!(WEB_RAW_STORAGE) }
    }
}

struct WebBody;
impl core::ops::Deref for WebBody {
    type Target = [u8; BODY_CAP];
    fn deref(&self) -> &Self::Target {
        unsafe { &*core::ptr::addr_of!(WEB_BODY_STORAGE) }
    }
}
impl core::ops::DerefMut for WebBody {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { &mut *core::ptr::addr_of_mut!(WEB_BODY_STORAGE) }
    }
}

const ST_IDLE: u8 = 0;
const ST_WAIT_CONFIG: u8 = 1;
const ST_WAIT_DNS: u8 = 2;
const ST_WAIT_TCP: u8 = 3;
const ST_RECEIVING: u8 = 4;
const ST_RAW_READY: u8 = 5;
const ST_DONE: u8 = 6;
const ST_ERROR: u8 = 7;
const ST_TLS_REQUIRED: u8 = 8; // transient synchronous TLS handshake

#[derive(Clone, Copy, Debug)]
pub struct HttpMeta {
    pub parsed: bool,
    pub status_code: u16,
    pub header_end: usize,
    pub content_length: Option<usize>,
    pub chunked: bool,
    pub body_len: usize,
    pub truncated: bool,
}

impl HttpMeta {
    const fn empty() -> Self {
        Self { parsed: false, status_code: 0, header_end: 0, content_length: None, chunked: false, body_len: 0, truncated: false }
    }
}

struct WebState {
    state: u8,
    url: [u8; URL_CAP],
    url_len: usize,
    host: [u8; HOST_CAP],
    host_len: usize,
    path: [u8; PATH_CAP],
    path_len: usize,
    port: u16,
    https: bool,
    remote_ip: [u8; 4],
    request_sent: bool,

    raw: WebRaw,
    raw_len: usize,
    raw_truncated: bool,
    body: WebBody,
    body_len: usize,
    body_truncated: bool,
    meta: HttpMeta,

    content_type: [u8; HEADER_VALUE_CAP],
    content_type_len: usize,
    location: [u8; HEADER_VALUE_CAP],
    location_len: usize,
    content_disposition: [u8; HEADER_VALUE_CAP],
    content_disposition_len: usize,
    error: [u8; 96],
    error_len: usize,
}

impl WebState {
    const fn new() -> Self {
        Self {
            state: ST_IDLE,
            url: [0; URL_CAP], url_len: 0,
            host: [0; HOST_CAP], host_len: 0,
            path: [0; PATH_CAP], path_len: 0,
            port: 80, https: false, remote_ip: [0; 4], request_sent: false,
            raw: WebRaw, raw_len: 0, raw_truncated: false,
            body: WebBody, body_len: 0, body_truncated: false,
            meta: HttpMeta::empty(),
            content_type: [0; HEADER_VALUE_CAP], content_type_len: 0,
            location: [0; HEADER_VALUE_CAP], location_len: 0,
            content_disposition: [0; HEADER_VALUE_CAP], content_disposition_len: 0,
            error: [0; 96], error_len: 0,
        }
    }

    fn clear_response(&mut self) {
        self.raw_len = 0; self.raw_truncated = false;
        self.body_len = 0; self.body_truncated = false;
        self.meta = HttpMeta::empty();
        self.content_type_len = 0; self.location_len = 0; self.content_disposition_len = 0; self.error_len = 0;
    }
}

static WEB: SpinLock<WebState> = SpinLock::new(WebState::new());
// HTTPS must not hold the WebState lock for the whole blocking handshake.
// Keeping the temporary raw response separate lets diagnostics/UI read state
// (and avoids a long critical section) while TLS owns the network connection.
struct TlsRawScratch{buf:[u8;RAW_CAP]}
static TLS_RAW:SpinLock<TlsRawScratch>=SpinLock::new(TlsRawScratch{buf:[0;RAW_CAP]});
// Readable preview is separate from the untouched HTTP body and RAW response.
// Keeping the buffer static avoids a 24 KiB kernel-stack temporary.
const PREVIEW_CAP: usize = 24 * 1024;
struct Preview { text:[u8;PREVIEW_CAP],len:usize }
static PREVIEW: SpinLock<Preview> = SpinLock::new(Preview {text:[0;PREVIEW_CAP],len:0});
fn update_preview_locked(w:&WebState) {
    let content=&w.content_type[..w.content_type_len];
    let html=content.windows(9).any(|p|p.eq_ignore_ascii_case(b"text/html"))
        || (w.content_type_len==0 && w.body[..w.body_len].iter().take(80).any(|&b|b==b'<'));
    let mut preview=PREVIEW.lock();
    if html {
        let _=crate::browser_engine::parse_and_render(&w.body[..w.body_len]);
        preview.len=crate::browser_engine::rendered_copy(0,&mut preview.text);
    } else {
        preview.len=crate::browser_text::readable_text(&w.body[..w.body_len],false,&mut preview.text);
    }
}
pub fn preview_len()->usize {PREVIEW.lock().len}
pub fn preview_copy(offset:usize,out:&mut[u8])->usize {
    let p=PREVIEW.lock();if offset>=p.len{return 0;}
    let n=(p.len-offset).min(out.len());out[..n].copy_from_slice(&p.text[offset..offset+n]);n
}
// A genuinely usable offline start page. This is not a claim of Internet access.
fn show_local_html(page:&[u8]) {
    crate::networkhandle::tcp_abort();
    crate::https::reset_status();
    let mut w=WEB.lock();
    w.clear_response();w.request_sent=false;w.remote_ip=[0;4];
    let n=page.len().min(BODY_CAP);w.body[..n].copy_from_slice(&page[..n]);w.body_len=n;
    w.content_type[..9].copy_from_slice(b"text/html");w.content_type_len=9;
    w.meta=HttpMeta{parsed:true,status_code:200,header_end:0,content_length:Some(n),chunked:false,body_len:n,truncated:page.len()>n};
    w.state=ST_DONE;
    update_preview_locked(&w);
}

pub fn show_local_start() {
    const PAGE:&[u8]=br#"<!doctype html><title>KosmOS Browser</title>
    <style>h1{color:#1769aa;font-size:32px} h2{color:#425466;font-size:22px}</style>
    <h1>KosmOS Browser 4.3</h1>
    <p>Willkommen! HTML/DOM/CSS/KosmJS werden jetzt auch visuell getestet.</p>
    <h2>Parser-Selbsttest</h2>
    <p>Tippe about:parsertest ein oder druecke PTEST.</p>
    <h2>Online</h2>
    <p>HTTP: http://example.com/ oder einen erreichbaren HTTP-Server im LAN eingeben.</p>
    <p>HTTPS/TLS 1.3, Cookies, Formulare und Downloads sind verfuegbar.</p>
    <h2>Bedienung</h2>
    <p>FORM aktiviert Eingaben. NEXT waehlt ein Feld. ACT aktiviert Dropdown, Checkbox oder Button.</p>"#;
    show_local_html(PAGE);
}

/// Offline end-to-end browser self-test. This deliberately exercises the same
/// HTML -> DOM -> CSS -> form state -> KosmJS -> DOM mutation pipeline as a
/// downloaded page, without requiring Ethernet/DNS/TLS.
pub fn show_parser_test() {
    const PAGE:&[u8]=br#"<!doctype html>
<html><head><title>KosmOS Parser Test</title>
<style>
  h1 { color:#1769aa; font-size:32px; }
  h2 { color:#7b3fb2; font-size:24px; }
  .red { color:#c62828; }
  .green { color:#218739; }
</style></head><body>
<h1 id="title">KosmOS HTML/CSS Parser Test</h1>
<h2>Visual rendering</h2>
<p class="red">Dieser Text muss ROT erscheinen.</p>
<p class="green">Dieser Text muss GRUEN erscheinen.</p>
<h2>Image pipeline</h2>
<img width="160" height="80" alt="SVG decoder test" src="data:image/svg+xml,%3Csvg%20width='160'%20height='80'%3E%3Crect%20x='2'%20y='2'%20width='156'%20height='76'%20fill='%231769aa'/%3E%3Ccircle%20cx='40'%20cy='40'%20r='24'%20fill='%23ffffff'/%3E%3C/svg%3E">
<h2>Form + DOM + KosmJS</h2>
<p>Name:</p><input id="name" value="KosmOS" placeholder="Name">
<p>Modus:</p><select id="mode"><option value="alpha">Alpha</option><option value="beta" selected>Beta</option><option value="gamma">Gamma</option></select>
<p>Check:</p><input type="checkbox" id="check" checked>
<button onclick="showValues()">Werte auslesen</button>
<button onclick="alertTest()">Alert-Test</button>
<p id="out">Noch nicht ausgelesen.</p>
<script>
function showValues() {
  let name = document.getElementById("name").value;
  let mode = document.getElementById("mode").value;
  let check = document.getElementById("check").checked;
  document.getElementById("out").textContent = "Eingabe: " + name + " | Auswahl: " + mode + " | Check: " + check;
}
function alertTest() { alert("KosmJS: e \" funktioniert!"); }
</script>
</body></html>"#;
    show_local_html(PAGE);
}


fn set_error_locked(w: &mut WebState, text: &str) {
    w.error.fill(0); let b=text.as_bytes(); let n=b.len().min(w.error.len()); w.error[..n].copy_from_slice(&b[..n]); w.error_len=n; w.state=ST_ERROR;
}

fn set_tls_error_locked(w:&mut WebState,e:crate::https::HttpsError){
    if e!=crate::https::HttpsError::Tls{set_error_locked(w,e.text());return;}
    let mut detail=[0u8;160];let dn=crate::tls_verify::detail_copy(&mut detail);
    if dn==0{set_error_locked(w,e.text());return;}
    w.error.fill(0);let prefix=b"HTTPS TLS: ";let pn=prefix.len().min(w.error.len());
    w.error[..pn].copy_from_slice(&prefix[..pn]);let room=w.error.len().saturating_sub(pn);let cp=dn.min(room);
    if cp>0{w.error[pn..pn+cp].copy_from_slice(&detail[..cp]);}w.error_len=pn+cp;w.state=ST_ERROR;
}

fn parse_url_into(w: &mut WebState, url: &str) -> bool {
    let input=url.trim();
    let (https, rest, default_port)=if let Some(v)=input.strip_prefix("http://") {(false,v,80u16)}
        else if let Some(v)=input.strip_prefix("https://") {(true,v,443u16)} else { return false; };
    let slash=rest.find('/').unwrap_or(rest.len());
    let authority=&rest[..slash];
    let raw_path=if slash<rest.len(){&rest[slash..]}else{"/"};
    let path=match raw_path.find('#'){Some(i)=>&raw_path[..i],None=>raw_path};
    let path=if path.is_empty(){"/"}else{path};
    if authority.is_empty() || authority.len()>HOST_CAP+6 || path.len()>PATH_CAP { return false; }
    let mut host=authority; let mut port=default_port;
    if let Some(colon)=authority.rfind(':') {
        let after=&authority[colon+1..];
        if !after.is_empty() && after.as_bytes().iter().all(|b| b.is_ascii_digit()) {
            if let Ok(p)=after.parse::<u16>() { if p==0{return false;} port=p; host=&authority[..colon]; }
        }
    }
    if host.is_empty() || host.len()>HOST_CAP { return false; }
    w.host.fill(0); w.host[..host.len()].copy_from_slice(host.as_bytes()); w.host_len=host.len();
    w.path.fill(0); w.path[..path.len()].copy_from_slice(path.as_bytes()); w.path_len=path.len();
    w.url.fill(0); let ub=input.as_bytes(); let un=ub.len().min(URL_CAP); w.url[..un].copy_from_slice(&ub[..un]); w.url_len=un;
    w.port=port; w.https=https;
    true
}

pub fn start(url: &str) -> bool {
    if crate::updater::busy()||crate::https::transaction_active(){return false;}
    crate::https::reset_status();
    crate::networkhandle::tcp_owner_web();
    crate::networkhandle::dns_cancel();
    crate::networkhandle::tcp_abort();
    let configured = crate::networkhandle::is_configured();
    let https = {
        let mut w=WEB.lock();
        w.clear_response(); PREVIEW.lock().len=0; w.request_sent=false; w.remote_ip=[0;4];
        if !parse_url_into(&mut w,url) { set_error_locked(&mut w,"Ungueltige URL: http:// oder https:// erwartet"); return false; }
        w.https
    };
    if https { return run_https(None); }
    HTTP_REQUEST_START.store(crate::networkhandle::clock_ticks(),Ordering::Relaxed);
    {
        let mut w=WEB.lock();
        w.state=if configured{ST_WAIT_DNS}else{ST_WAIT_CONFIG};
    }
    if configured { begin_dns_from_state(); }
    true
}

/// HTTPS POST API for later HTML form support. It is deliberately bounded and
/// uses the same verified TLS path as browser GET requests.
/// Host-only HTTPS diagnostic entry point used by `https test <host>`.
pub fn start_https_host(host:&str)->bool{
    if crate::updater::busy()||crate::https::transaction_active(){return false;}
    let host=host.trim();
    if host.is_empty() || host.len()>HOST_CAP || host.as_bytes().iter().any(|b| !matches!(*b,b'a'..=b'z'|b'A'..=b'Z'|b'0'..=b'9'|b'.'|b'-')) {
        let mut w=WEB.lock();set_error_locked(&mut w,"HTTPS-Test: ungueltiger Hostname");return false;
    }
    crate::networkhandle::tcp_owner_web();crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();
    {
        let mut w=WEB.lock();w.clear_response();PREVIEW.lock().len=0;w.request_sent=false;w.remote_ip=[0;4];
        w.host.fill(0);w.host[..host.len()].copy_from_slice(host.as_bytes());w.host_len=host.len();
        w.path.fill(0);w.path[0]=b'/';w.path_len=1;w.port=443;w.https=true;
        w.url.fill(0);let prefix=b"https://";let mut p=0usize;
        w.url[..prefix.len()].copy_from_slice(prefix);p+=prefix.len();
        w.url[p..p+host.len()].copy_from_slice(host.as_bytes());p+=host.len();
        if p<w.url.len(){w.url[p]=b'/';p+=1;}w.url_len=p;
    }
    run_https(None)
}

pub fn start_https_post(url:&str,body:&[u8],content_type:&str)->bool{
    if crate::updater::busy()||crate::https::transaction_active(){return false;}
    crate::networkhandle::tcp_owner_web();crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();
    {
        let mut w=WEB.lock();w.clear_response();PREVIEW.lock().len=0;w.request_sent=false;w.remote_ip=[0;4];
        if !parse_url_into(&mut w,url) || !w.https {set_error_locked(&mut w,"HTTPS POST erwartet https:// URL");return false;}
    }
    run_https(Some((body,content_type)))
}

fn run_https(post:Option<(&[u8],&str)>)->bool{
    let mut hb=[0u8;HOST_CAP];let mut pb=[0u8;PATH_CAP];
    let (hn,pn,port)={let mut w=WEB.lock();let hn=w.host_len;let pn=w.path_len;hb[..hn].copy_from_slice(&w.host[..hn]);pb[..pn].copy_from_slice(&w.path[..pn]);w.state=ST_TLS_REQUIRED;(hn,pn,w.port)};
    let host=match core::str::from_utf8(&hb[..hn]){Ok(v)=>v,Err(_)=>return false};
    let path=match core::str::from_utf8(&pb[..pn]){Ok(v)=>v,Err(_)=>return false};
    let mut scratch=TLS_RAW.lock();
    let mut result=match post {
        Some((body,ct))=>crate::https::fetch_post(host,path,port,body,ct,&mut scratch.buf),
        None=>crate::https::fetch_get(host,path,port,&mut scratch.buf),
    };
    if result.is_err(){
        // One clean retry catches a lost first DNS/TCP packet without hiding a
        // persistent certificate/protocol error behind an endless loop.
        crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();
        result=match post {
            Some((body,ct))=>crate::https::fetch_post(host,path,port,body,ct,&mut scratch.buf),
            None=>crate::https::fetch_get(host,path,port,&mut scratch.buf),
        };
    }
    crate::networkhandle::tcp_owner_web();
    let mut w=WEB.lock();
    match result {
        Ok(info)=>{let n=info.len.min(w.raw.len());if n>0{w.raw[..n].copy_from_slice(&scratch.buf[..n]);}w.raw_len=n;w.raw_truncated=info.truncated||info.len>n;w.state=ST_RAW_READY;w.request_sent=true;w.error_len=0;true}
        Err(e)=>{set_tls_error_locked(&mut w,e);false}
    }
}

pub fn reset() { HTTP_REQUEST_START.store(0,Ordering::Relaxed); crate::networkhandle::tcp_owner_web(); crate::networkhandle::dns_cancel(); crate::networkhandle::tcp_abort(); let mut w=WEB.lock(); w.clear_response(); PREVIEW.lock().len=0; w.state=ST_IDLE; }

/// Stop an in-flight request without erasing bytes already received.  This is
/// used by the Browser Stop button so diagnostics/source remain inspectable.
pub fn cancel() {
    HTTP_REQUEST_START.store(0,Ordering::Relaxed);
    crate::networkhandle::tcp_owner_web();
    crate::networkhandle::dns_cancel();
    crate::networkhandle::tcp_abort();
    let mut w = WEB.lock();
    if matches!(w.state, ST_WAIT_CONFIG | ST_WAIT_DNS | ST_WAIT_TCP | ST_RECEIVING) {
        if w.raw_len > 0 {
            w.state = ST_RAW_READY;
        } else {
            w.state = ST_IDLE;
        }
    }
}

fn build_request(w:&WebState,out:&mut [u8])->Option<usize>{
    let host=core::str::from_utf8(&w.host[..w.host_len]).ok()?; let path=core::str::from_utf8(&w.path[..w.path_len]).ok()?;
    let mut p=0usize;
    fn push(out:&mut[u8],p:&mut usize,s:&str)->bool{let b=s.as_bytes();if p.saturating_add(b.len())>out.len(){return false;}out[*p..*p+b.len()].copy_from_slice(b);*p+=b.len();true}
    if !push(out,&mut p,"GET ")||!push(out,&mut p,path)||!push(out,&mut p," HTTP/1.1\r\nHost: ")||!push(out,&mut p,host){return None;}
    if w.port!=80 { if !push(out,&mut p,":"){return None;} let mut digits=[0u8;5]; let text=u16_to_ascii(w.port,&mut digits); if !push(out,&mut p,text){return None;} }
    let compat_host=host.as_bytes().windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com"))||host.as_bytes().windows(7).any(|w|w.eq_ignore_ascii_case(b"google."));
    if compat_host {
        // Google/YouTube return substantially more useful server-rendered HTML
        // to a normal desktop UA.  KosmOS still advertises identity encoding so
        // its small HTTP stack never has to implement gzip/brotli here.
        if !push(out,&mut p,"\r\nUser-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0\r\nAccept: text/html,application/xhtml+xml,image/avif,image/webp,image/png,image/jpeg,*/*;q=0.8\r\nAccept-Language: de-DE,de;q=0.9,en-US;q=0.7,en;q=0.6\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return None;}
    } else if !push(out,&mut p,"\r\nUser-Agent: KosmOS/9.2.5 (x86_64; Fujitsu FUTRO S900) KosmOSBrowser/8.0-Hardened\r\nAccept: text/html,application/xhtml+xml,image/png,image/jpeg,image/svg+xml,video/x-msvideo,video/*;q=0.7,audio/*;q=0.6,text/plain,*/*;q=0.5\r\nAccept-Language: de-DE,de;q=0.9,en;q=0.7\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return None;}
    let mut cookie=[0u8;4096];let cn=crate::cookies::build_header(host,path,w.https,&mut cookie);
    if cn>0{if !push(out,&mut p,"Cookie: "){return None;}if p.saturating_add(cn+2)>out.len(){return None;}out[p..p+cn].copy_from_slice(&cookie[..cn]);p+=cn;out[p..p+2].copy_from_slice(b"\r\n");p+=2;}
    if !push(out,&mut p,"\r\n"){return None;}
    Some(p)
}

fn u16_to_ascii(mut v:u16,out:&mut[u8;5])->&str{let mut tmp=[0u8;5];let mut n=0usize;if v==0{out[0]=b'0';return "0";}while v>0&&n<5{tmp[n]=b'0'+(v%10)as u8;v/=10;n+=1;}let mut i=0usize;while i<n{out[i]=tmp[n-1-i];i+=1;}core::str::from_utf8(&out[..n]).unwrap_or("0")}

pub fn poll(){
    let state={WEB.lock().state};
    if matches!(state,ST_WAIT_CONFIG|ST_WAIT_DNS|ST_WAIT_TCP|ST_RECEIVING){
        let start=HTTP_REQUEST_START.load(Ordering::Relaxed);
        if start!=0&&crate::networkhandle::clock_ticks().saturating_sub(start)>=HTTP_REQUEST_TIMEOUT_TICKS{
            crate::networkhandle::tcp_abort();
            let mut w=WEB.lock();
            if matches!(w.state,ST_WAIT_CONFIG|ST_WAIT_DNS|ST_WAIT_TCP|ST_RECEIVING){set_error_locked(&mut w,"HTTP timeout: DHCP/DNS/TCP/response");}
            HTTP_REQUEST_START.store(0,Ordering::Relaxed);
            return;
        }
    }
    match state {
        ST_WAIT_CONFIG=>{if crate::networkhandle::is_configured(){begin_dns_from_state();}},
        ST_WAIT_DNS=>{
            if let Some(ip)=crate::networkhandle::dns_result(){
                let port={let mut w=WEB.lock();w.remote_ip=ip;w.port};
                if crate::networkhandle::tcp_connect(ip,port){
                    let mut w=WEB.lock();
                    if w.state==ST_WAIT_DNS { w.state=ST_WAIT_TCP; }
                }else{
                    let mut w=WEB.lock();
                    set_error_locked(&mut w,"TCP connect konnte nicht gestartet werden");
                }
            } else if crate::networkhandle::dns_failed(){
                let mut w=WEB.lock();
                set_error_locked(&mut w,"DNS-Aufloesung fehlgeschlagen");
            }
        }
        ST_WAIT_TCP=>{},
        ST_RECEIVING=>{maybe_finish_from_length();},
        _=>{}
    }
}

// Helper avoids returning a borrowed host while dropping WEB lock.
fn begin_dns_from_state(){
    let mut host=[0u8;HOST_CAP];
    let (len,port)={let w=WEB.lock();let n=w.host_len;host[..n].copy_from_slice(&w.host[..n]);(n,w.port)};
    let txt=core::str::from_utf8(&host[..len]).unwrap_or("");
    if let Some(ip)=crate::networkhandle::parse_ipv4_text(txt){
        if crate::networkhandle::tcp_connect(ip,port){
            let mut w=WEB.lock();w.remote_ip=ip;w.state=ST_WAIT_TCP;
        }else{
            let mut w=WEB.lock();set_error_locked(&mut w,"TCP connect fuer direkte IPv4 konnte nicht gestartet werden");
        }
    }else if crate::networkhandle::dns_begin(txt){
        let mut w=WEB.lock();w.state=ST_WAIT_DNS;
    }else{
        let mut w=WEB.lock();set_error_locked(&mut w,"DNS-Anfrage konnte nicht gestartet werden");
    }
}

/// Called by networkhandle after the TCP three-way handshake.
pub fn on_tcp_connected(){
    let mut req=[0u8;8192];
    let len={let w=WEB.lock();if w.state!=ST_WAIT_TCP{return;}match build_request(&w,&mut req){Some(n)=>n,None=>{drop(w);let mut w2=WEB.lock();set_error_locked(&mut w2,"HTTP-Request zu gross");return;}}};
    if crate::networkhandle::tcp_send(&req[..len]){let mut w=WEB.lock();w.request_sent=true;w.state=ST_RECEIVING;}else{let mut w=WEB.lock();set_error_locked(&mut w,"HTTP-Request konnte nicht gesendet werden");}
}

/// Raw TCP payload is preserved exactly; no header/body parsing occurs here.
pub fn on_tcp_data(data:&[u8]){
    let mut w=WEB.lock();if w.state!=ST_RECEIVING{return;}
    let room=RAW_CAP.saturating_sub(w.raw_len);let n=data.len().min(room);if n>0{let start=w.raw_len;w.raw[start..start+n].copy_from_slice(&data[..n]);w.raw_len+=n;}if n<data.len(){w.raw_truncated=true;}
}

pub fn on_tcp_closed(){
    // Receiving is complete. Keep the byte-for-byte response untouched and
    // expose it as RAW_READY. Parsing is a deliberately separate second step
    // (shell command `parse` / Browser Parse button).
    let mut w=WEB.lock();
    if w.state==ST_RECEIVING { w.state=ST_RAW_READY; }
}

pub fn on_tcp_error(msg:&str){let mut w=WEB.lock();set_error_locked(&mut w,msg);}

fn maybe_finish_from_length(){
    let done={let w=WEB.lock();response_complete(&w.raw[..w.raw_len])};
    if done {
        // Content-Length/chunked framing proves the response is complete.
        // Close TCP, then stop at RAW_READY; do NOT parse implicitly.
        crate::networkhandle::tcp_close();
        let mut w=WEB.lock();
        if w.state==ST_RECEIVING { w.state=ST_RAW_READY; }
    }
}

fn find_bytes(hay:&[u8],needle:&[u8])->Option<usize>{if needle.is_empty(){return Some(0);}if needle.len()>hay.len(){return None;}let mut i=0usize;while i+needle.len()<=hay.len(){if &hay[i..i+needle.len()]==needle{return Some(i);}i+=1;}None}
fn ascii_eq_ignore(a:&[u8],b:&[u8])->bool{if a.len()!=b.len(){return false;}let mut i=0;while i<a.len(){if a[i].to_ascii_lowercase()!=b[i].to_ascii_lowercase(){return false;}i+=1;}true}
fn ascii_contains_ignore(hay:&[u8],needle:&[u8])->bool{if needle.len()>hay.len(){return false;}let mut i=0;while i+needle.len()<=hay.len(){if ascii_eq_ignore(&hay[i..i+needle.len()],needle){return true;}i+=1;}false}
fn trim_ascii(mut s:&[u8])->&[u8]{while !s.is_empty()&&s[0].is_ascii_whitespace(){s=&s[1..];}while !s.is_empty()&&s[s.len()-1].is_ascii_whitespace(){s=&s[..s.len()-1];}s}

fn parse_usize_ascii(s:&[u8])->Option<usize>{let mut v=0usize;let mut any=false;for &b in trim_ascii(s){if !b.is_ascii_digit(){return None;}any=true;v=v.checked_mul(10)?.checked_add((b-b'0')as usize)?;}if any{Some(v)}else{None}}
fn parse_hex_usize(s:&[u8])->Option<usize>{let mut v=0usize;let mut any=false;for &b in s{if b==b';'{break;}let d=match b{b'0'..=b'9'=>(b-b'0')as usize,b'a'..=b'f'=>(b-b'a'+10)as usize,b'A'..=b'F'=>(b-b'A'+10)as usize,_ if b.is_ascii_whitespace()=>continue,_=>return None};any=true;v=v.checked_mul(16)?.checked_add(d)?;}if any{Some(v)}else{None}}

fn scan_header<'a>(raw:&'a [u8],name:&[u8])->Option<&'a [u8]>{
    let hend=find_bytes(raw,b"\r\n\r\n")?+4;
    // skip status line
    let first=find_bytes(&raw[..hend],b"\r\n")?;let mut p=first+2;
    while p+2<=hend{let rest=&raw[p..hend];let Some(e)=find_bytes(rest,b"\r\n")else{break;};if e==0{break;}let line=&rest[..e];if let Some(c)=line.iter().position(|&b|b==b':'){if ascii_eq_ignore(trim_ascii(&line[..c]),name){return Some(trim_ascii(&line[c+1..]));}}p+=e+2;}
    None
}

fn response_complete(raw:&[u8])->bool{
    let Some(h)=find_bytes(raw,b"\r\n\r\n")else{return false;};let body_start=h+4;
    if let Some(v)=scan_header(raw,b"content-length").and_then(parse_usize_ascii){return raw.len()>=body_start.saturating_add(v);}
    if let Some(te)=scan_header(raw,b"transfer-encoding"){
        if ascii_contains_ignore(te,b"chunked"){
            if raw.len()<body_start+5{return false;}
            let body=&raw[body_start..];
            return find_bytes(body,b"\r\n0\r\n\r\n").is_some() || body.starts_with(b"0\r\n\r\n");
        }
    }
    false
}

fn copy_header_value(dst:&mut[u8;HEADER_VALUE_CAP],dst_len:&mut usize,value:Option<&[u8]>){*dst_len=0;if let Some(v)=value{let n=v.len().min(dst.len());dst[..n].copy_from_slice(&v[..n]);*dst_len=n;}}

fn decode_chunked(raw:&[u8],body_start:usize,out:&mut[u8])->Option<(usize,bool)>{
    let mut p=body_start;let mut o=0usize;let mut trunc=false;
    loop{if p>=raw.len(){return None;}let rel=find_bytes(&raw[p..],b"\r\n")?;let size=parse_hex_usize(&raw[p..p+rel])?;p+=rel+2;if size==0{return Some((o,trunc));}if p.saturating_add(size)>raw.len(){return None;}let room=out.len().saturating_sub(o);let n=size.min(room);if n>0{out[o..o+n].copy_from_slice(&raw[p..p+n]);o+=n;}if n<size{trunc=true;}p+=size;if p+2>raw.len()||&raw[p..p+2]!=b"\r\n"{return None;}p+=2;}
}

fn store_response_cookies(w:&WebState,raw:&[u8],header_end:usize){
    let host=core::str::from_utf8(&w.host[..w.host_len]).unwrap_or("");
    let path=core::str::from_utf8(&w.path[..w.path_len]).unwrap_or("/");
    if host.is_empty(){return;}
    let first=match find_bytes(&raw[..header_end.min(raw.len())],b"\r\n"){Some(v)=>v+2,None=>return};
    let mut p=first;
    while p+2<=header_end&&p<raw.len(){
        let rest=&raw[p..header_end.min(raw.len())];let Some(e)=find_bytes(rest,b"\r\n")else{break;};if e==0{break;}let line=&rest[..e];
        if let Some(c)=line.iter().position(|&b|b==b':'){if ascii_eq_ignore(trim_ascii(&line[..c]),b"set-cookie"){crate::cookies::store_set_cookie(host,path,w.https,trim_ascii(&line[c+1..]));}}
        p+=e+2;
    }
}

fn parse_response_locked(w:&mut WebState){
    w.body_len=0;w.body_truncated=false;w.meta=HttpMeta::empty();
    let raw_len=w.raw_len;let raw=&w.raw[..raw_len];
    let Some(hpos)=find_bytes(raw,b"\r\n\r\n")else{set_error_locked(w,"HTTP-Header unvollstaendig");return;};let header_end=hpos+4;
    let Some(line_end)=find_bytes(raw,b"\r\n")else{set_error_locked(w,"HTTP-Statuszeile fehlt");return;};let status=&raw[..line_end];
    if !status.starts_with(b"HTTP/"){set_error_locked(w,"Keine HTTP-Antwort");return;}
    let mut parts=status.split(|&b|b==b' ');let _ver=parts.next();let code=parts.next().and_then(|v|core::str::from_utf8(v).ok()).and_then(|s|s.parse::<u16>().ok()).unwrap_or(0);
    let content_len=scan_header(raw,b"content-length").and_then(parse_usize_ascii);let chunked=scan_header(raw,b"transfer-encoding").map(|v|ascii_contains_ignore(v,b"chunked")).unwrap_or(false);
    let ct=scan_header(raw,b"content-type");let loc=scan_header(raw,b"location");let cd=scan_header(raw,b"content-disposition");
    store_response_cookies(w,raw,header_end);
    // Copy header values before mutating body storage.
    copy_header_value(&mut w.content_type,&mut w.content_type_len,ct);copy_header_value(&mut w.location,&mut w.location_len,loc);copy_header_value(&mut w.content_disposition,&mut w.content_disposition_len,cd);
    if chunked {
        match decode_chunked(raw,header_end,&mut w.body[..]){Some((n,tr))=>{w.body_len=n;w.body_truncated=tr;},None=>{set_error_locked(w,"Chunked HTTP body unvollstaendig/ungueltig");return;}}
    } else {
        let available=raw_len.saturating_sub(header_end);let wanted=content_len.unwrap_or(available).min(available);let n=wanted.min(BODY_CAP);if n>0{w.body[..n].copy_from_slice(&raw[header_end..header_end+n]);}w.body_len=n;w.body_truncated=wanted>n||w.raw_truncated;
    }
    w.meta=HttpMeta{parsed:true,status_code:code,header_end,content_length:content_len,chunked,body_len:w.body_len,truncated:w.body_truncated||w.raw_truncated};
}

pub fn parse_now()->bool{
    let mut w=WEB.lock();
    if w.raw_len==0{return false;}
    // Parsing is intentionally phase two. Never parse a partial download.
    // RAW_READY is reached either through Content-Length/chunked framing or
    // when the peer closes a Connection: close response.
    if w.state==ST_RECEIVING { return false; }
    parse_response_locked(&mut w);
    if w.meta.parsed { update_preview_locked(&w); w.state=ST_DONE; true } else { false }
}
pub fn meta()->HttpMeta{WEB.lock().meta}
pub fn raw_len()->usize{WEB.lock().raw_len}
pub fn body_len()->usize{WEB.lock().body_len}
pub fn state_code()->u8{WEB.lock().state}
pub fn done()->bool{WEB.lock().state==ST_DONE}
pub fn busy()->bool{matches!(WEB.lock().state,ST_WAIT_CONFIG|ST_WAIT_DNS|ST_WAIT_TCP|ST_RECEIVING|ST_TLS_REQUIRED)}

pub fn raw_ready()->bool{WEB.lock().state==ST_RAW_READY}

pub fn state_text()->&'static str{match state_code(){ST_IDLE=>"IDLE",ST_WAIT_CONFIG=>"WAIT_DHCP",ST_WAIT_DNS=>"DNS",ST_WAIT_TCP=>"TCP_CONNECT",ST_RECEIVING=>"RECEIVING_RAW",ST_RAW_READY=>"RAW_READY",ST_DONE=>"DONE_PARSED",ST_TLS_REQUIRED=>"TLS_HANDSHAKE",_=>"ERROR"}}

pub fn tls_phase_text()->&'static str{crate::https::phase_text()}
pub fn tls_anchor_index()->u8{crate::https::anchor_index()}

pub fn error_copy(out:&mut[u8])->usize{let w=WEB.lock();let n=w.error_len.min(out.len());out[..n].copy_from_slice(&w.error[..n]);n}
pub fn location_copy(out:&mut[u8])->usize{let w=WEB.lock();let n=w.location_len.min(out.len());out[..n].copy_from_slice(&w.location[..n]);n}
pub fn content_type_copy(out:&mut[u8])->usize{let w=WEB.lock();let n=w.content_type_len.min(out.len());out[..n].copy_from_slice(&w.content_type[..n]);n}
pub fn content_disposition_copy(out:&mut[u8])->usize{let w=WEB.lock();let n=w.content_disposition_len.min(out.len());out[..n].copy_from_slice(&w.content_disposition[..n]);n}
pub fn raw_copy(offset:usize,out:&mut[u8])->usize{let w=WEB.lock();if offset>=w.raw_len{return 0;}let n=(w.raw_len-offset).min(out.len());out[..n].copy_from_slice(&w.raw[offset..offset+n]);n}
pub fn body_copy(offset:usize,out:&mut[u8])->usize{let w=WEB.lock();if offset>=w.body_len{return 0;}let n=(w.body_len-offset).min(out.len());out[..n].copy_from_slice(&w.body[offset..offset+n]);n}

fn print_sanitized(mut offset:usize,total:usize,raw:bool,limit:usize){let end=total.min(limit);let mut src=[0u8;128];let mut clean=[0u8;128];while offset<end{let want=(end-offset).min(src.len());let got=if raw{raw_copy(offset,&mut src[..want])}else{body_copy(offset,&mut src[..want])};if got==0{break;}let mut i=0usize;while i<got{let b=src[i];clean[i]=if b==b'\n'||b==b'\r'||b==b'\t'||(0x20..=0x7e).contains(&b){b}else{b'.'};i+=1;}let txt=core::str::from_utf8(&clean[..got]).unwrap_or("");crate::console::write_fmt(format_args!("{}",txt));offset+=got;}if total>limit{crate::console::write_fmt(format_args!("\n...[Ausgabe gekuerzt: {} Bytes gesamt]\n",total));}else{crate::console::write_fmt(format_args!("\n"));}}

pub fn print_raw(){let n=raw_len();crate::console::write_fmt(format_args!("HTTP RAW RESPONSE - {} Bytes (unparsed)\n----------------------------------------\n",n));print_sanitized(0,n,true,12000);}

pub fn print_parsed(){
    let m=meta();crate::console::write_fmt(format_args!("HTTP PARSER\n-----------\n"));
    if !m.parsed{crate::console::write_fmt(format_args!("Noch keine gueltig geparste Antwort. Status={} raw={} Bytes\n",state_text(),raw_len()));return;}
    crate::console::write_fmt(format_args!("Status: {}\nHeader-Ende: Byte {}\nBody: {} Bytes{}\nChunked: {}\n",m.status_code,m.header_end,m.body_len,if m.truncated{" (TRUNCATED)"}else{""},m.chunked));
    let mut v=[0u8;HEADER_VALUE_CAP];let n=content_type_copy(&mut v);if n>0{crate::console::write_fmt(format_args!("Content-Type: {}\n",core::str::from_utf8(&v[..n]).unwrap_or("?")));}
    let n=location_copy(&mut v);if n>0{crate::console::write_fmt(format_args!("Location: {}\n",core::str::from_utf8(&v[..n]).unwrap_or("?")));}
    crate::console::write_fmt(format_args!("\nPARSED BODY PREVIEW\n-------------------\n"));print_sanitized(0,m.body_len,false,6000);
}

// ---- Browser form/input bridge -------------------------------------------------
// These helpers operate on the already parsed DOM. They never rewrite RAW/BODY,
// and therefore preserve the exact HTTP response for diagnostics/source view.
fn refresh_preview_from_dom_locked(w:&WebState,d:&crate::dom::Document){
    crate::browser_engine::rerender_existing(&w.body[..w.body_len],d);
    let mut p=PREVIEW.lock();p.len=crate::browser_engine::rendered_copy(0,&mut p.text);
}
pub fn form_count()->usize{crate::browser_forms::count()}
pub fn form_focus_next()->bool{
    if crate::browser_forms::focus_next().is_none(){return false;}
    let w=WEB.lock();if w.body_len==0{return false;}let d=crate::dom::lock();refresh_preview_from_dom_locked(&w,&d);true
}
pub fn form_focus_prev()->bool{
    if crate::browser_forms::focus_prev().is_none(){return false;}
    let w=WEB.lock();if w.body_len==0{return false;}let d=crate::dom::lock();refresh_preview_from_dom_locked(&w,&d);true
}
pub fn form_type_char(ch:char)->bool{
    let w=WEB.lock();if w.body_len==0{return false;}let d=crate::dom::lock();let ok=crate::browser_forms::type_char(&d,&w.body[..w.body_len],ch);if ok{FORM_LAST_EDIT_TICK.store(crate::networkhandle::clock_ticks(),Ordering::Relaxed);FORM_REFLOW_DIRTY.store(true,Ordering::Release);}ok
}
pub fn form_backspace()->bool{
    let w=WEB.lock();if w.body_len==0{return false;}let d=crate::dom::lock();let ok=crate::browser_forms::backspace(&d,&w.body[..w.body_len]);if ok{FORM_LAST_EDIT_TICK.store(crate::networkhandle::clock_ticks(),Ordering::Relaxed);FORM_REFLOW_DIRTY.store(true,Ordering::Release);}ok
}
/// Rebuild the visual once after a burst of input. At the 20 Hz PIT rate two
/// ticks are roughly 100 ms, so normal typing feels immediate while expensive
/// CSS/DOM work is reduced by an order of magnitude.
pub fn form_flush_reflow(force:bool)->bool{
    if !FORM_REFLOW_DIRTY.load(Ordering::Acquire){return false;}
    let now=crate::networkhandle::clock_ticks();let last=FORM_LAST_EDIT_TICK.load(Ordering::Relaxed);
    if !force&&now.saturating_sub(last)<2{return false;}
    let w=WEB.lock();if w.body_len==0{FORM_REFLOW_DIRTY.store(false,Ordering::Release);return false;}let d=crate::dom::lock();refresh_preview_from_dom_locked(&w,&d);FORM_REFLOW_DIRTY.store(false,Ordering::Release);true
}
pub fn form_activate()->crate::browser_forms::ControlAction{
    let w=WEB.lock();if w.body_len==0{return crate::browser_forms::ControlAction::none();}
    let mut d=crate::dom::lock();let mut a=crate::browser_forms::activate(&d,&w.body[..w.body_len]);
    if a.kind==crate::browser_forms::ActionKind::Handler{
        let _=crate::kosmjs::execute_event_handler(&w.body[..w.body_len],&mut d,&a.data[..a.len]);
        a=crate::browser_forms::ControlAction::none();
    }
    refresh_preview_from_dom_locked(&w,&d);a
}

pub fn form_focus_node(node:u16)->Option<crate::browser_forms::ControlKind>{
    // Mouse activation must not rebuild the visual DOM between hit-testing and
    // dispatch. 9.0.2 could visibly add the >> focus marker yet lose the
    // synthetic media button action before it reached the dispatcher.
    crate::browser_forms::focus_node(node)
}
pub fn form_refresh(){FORM_REFLOW_DIRTY.store(false,Ordering::Release);let w=WEB.lock();if w.body_len==0{return;}let d=crate::dom::lock();refresh_preview_from_dom_locked(&w,&d);}

/// Resolve a visual media target directly in the current DOM, even if it
/// could not be registered in the bounded keyboard-focus table.
pub fn media_click_action(node:u16)->Option<crate::browser_forms::ControlAction>{
    use crate::browser_forms::{ActionKind,ControlAction};
    let w=WEB.lock();let d=crate::dom::lock();let src=&w.body[..w.body_len];
    if (node as usize)>=d.node_len{return None;}
    let mut a=ControlAction::none();
    if crate::dom::node_name(&d,node,src).eq_ignore_ascii_case(b"video"){a.kind=ActionKind::MediaToggle;a.body_len=node as usize;return Some(a);}
    let cmd=crate::dom::find_attr(&d,node,b"data-kosmos-media-action",src)?;
    let mut parent=d.nodes[node as usize].parent;
    while parent!=crate::dom::NONE&&(parent as usize)<d.node_len{
        if crate::dom::node_name(&d,parent,src).eq_ignore_ascii_case(b"video"){
            a.body_len=parent as usize;
            a.kind=if cmd.eq_ignore_ascii_case(b"toggle"){ActionKind::MediaToggle}else if cmd.eq_ignore_ascii_case(b"fullscreen"){ActionKind::MediaFullscreen}else if cmd.eq_ignore_ascii_case(b"seek-back"){ActionKind::MediaSeekBack}else if cmd.eq_ignore_ascii_case(b"seek-forward"){ActionKind::MediaSeekForward}else{return None;};
            return Some(a);
        }
        parent=d.nodes[parent as usize].parent;
    }
    None
}

pub fn open_page_video()->Result<(),&'static str>{
    let w=WEB.lock();if w.body_len==0{return Err("no document");}
    let d=crate::dom::lock();let src=&w.body[..w.body_len];
    // Prefer the injected YouTube control, otherwise the first actual video node.
    let mut first=None;
    for i in 1..d.node_len{let node=i as u16;
        if d.nodes[i].kind==crate::dom::NodeKind::Element&&crate::dom::node_name(&d,node,src).eq_ignore_ascii_case(b"video"){
            if crate::dom::find_attr(&d,node,b"data-kosmos-youtube",src).is_some(){return crate::media::open_dom(node,&d,src);}
            if first.is_none(){first=Some(node);}
        }
    }
    crate::media::open_dom(first.ok_or("no video on this page")?,&d,src)
}

pub fn video_open_node(node:u16)->Result<(),&'static str>{
 let w=WEB.lock();if w.body_len==0{return Err("no document");}let d=crate::dom::lock();crate::media::open_dom(node,&d,&w.body[..w.body_len])
}

/// Install a complete HTTPS response produced by a browser compatibility transport into the normal WebAccess parse/render pipeline.

pub fn adopt_https_raw(url:&str,raw:&[u8],truncated:bool)->bool{

    if raw.is_empty(){return false;}

    crate::networkhandle::tcp_owner_web();crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();

    let mut w=WEB.lock();w.clear_response();PREVIEW.lock().len=0;w.request_sent=true;w.remote_ip=[0;4];

    if !parse_url_into(&mut w,url)||!w.https{set_error_locked(&mut w,"Compat response: invalid HTTPS URL");return false;}

    let n=raw.len().min(w.raw.len());w.raw[..n].copy_from_slice(&raw[..n]);w.raw_len=n;w.raw_truncated=truncated||n<raw.len();w.state=ST_RAW_READY;w.error_len=0;true

}
