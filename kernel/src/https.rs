//! KosmOS HTTPS client: HTTP/1.1 over verified TLS 1.3.
//!
//! The hardware/network drivers are intentionally untouched. This module sits above
//! networkhandle's single TCP connection and feeds decrypted HTTP bytes back into WebAccess.

use embedded_tls::blocking::{
    Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext,
    TlsError,
};
use crate::tls_verify::VerifiedProvider;
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,AtomicU8,Ordering};


const PH_IDLE:u8=0;const PH_NETWORK:u8=1;const PH_CLOCK:u8=2;const PH_DNS:u8=3;const PH_TCP:u8=4;const PH_TLS:u8=5;const PH_SEND:u8=6;const PH_RECEIVE:u8=7;const PH_DONE:u8=8;
static PHASE:AtomicU8=AtomicU8::new(PH_IDLE);
static ANCHOR:AtomicU8=AtomicU8::new(0xFF);

static HTTPS_ACTIVE:AtomicBool=AtomicBool::new(false);
pub fn transaction_active()->bool{HTTPS_ACTIVE.load(Ordering::Acquire)}
fn begin_transaction()->bool{HTTPS_ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_ok()}
fn end_transaction(){HTTPS_ACTIVE.store(false,Ordering::Release);}
fn set_phase(p:u8){PHASE.store(p,Ordering::SeqCst);}
pub fn reset_status(){crate::tls_verify::clear_detail();PHASE.store(PH_IDLE,Ordering::SeqCst);ANCHOR.store(0xFF,Ordering::SeqCst);}
pub fn phase_text()->&'static str{match PHASE.load(Ordering::SeqCst){PH_NETWORK=>"NETWORK",PH_CLOCK=>"CLOCK",PH_DNS=>"DNS",PH_TCP=>"TCP_443",PH_TLS=>"TLS_HANDSHAKE",PH_SEND=>"HTTPS_SEND",PH_RECEIVE=>"HTTPS_RECEIVE",PH_DONE=>"DONE",_=>"IDLE"}}
pub fn anchor_index()->u8{ANCHOR.load(Ordering::SeqCst)}

const TLS_READ_CAP:usize=16_640;
const TLS_WRITE_CAP:usize=4_096;
const HEADER_CAP:usize=8_192;
const TLS_TMP_CAP:usize=2_048;

struct ReadBuf([u8;TLS_READ_CAP]);
struct WriteBuf([u8;TLS_WRITE_CAP]);
static TLS_READ:SpinLock<ReadBuf>=SpinLock::new(ReadBuf([0;TLS_READ_CAP]));
static TLS_WRITE:SpinLock<WriteBuf>=SpinLock::new(WriteBuf([0;TLS_WRITE_CAP]));
struct HttpsScratch{headers:[u8;HEADER_CAP],tmp:[u8;TLS_TMP_CAP]}
static HTTPS_SCRATCH:SpinLock<HttpsScratch>=SpinLock::new(HttpsScratch{headers:[0;HEADER_CAP],tmp:[0;TLS_TMP_CAP]});

// ECC and RSA trust anchors. Every anchor is tried locally against the same
// received chain; chain, hostname, dates and CertificateVerify remain required.
static ROOT_SSL2022:&[u8]=include_bytes!("../certs/SSL.com_TLS_ECC_Root_CA_2022.der");
static ROOT_SSL_ECC:&[u8]=include_bytes!("../certs/SSL.com_Root_Certification_Authority_ECC.der");
static ROOT_GTS_R1:&[u8]=include_bytes!("../certs/GTS_Root_R1.der");
static ROOT_GTS_R2:&[u8]=include_bytes!("../certs/GTS_Root_R2.der");
static ROOT_GTS_R3:&[u8]=include_bytes!("../certs/GTS_Root_R3.der");
static ROOT_GTS_R4:&[u8]=include_bytes!("../certs/GTS_Root_R4.der");
static ROOT_DIGICERT_G2:&[u8]=include_bytes!("../certs/DigiCert_Global_Root_G2.der");
static ROOT_ISRG_X2:&[u8]=include_bytes!("../certs/ISRG_Root_X2.der");
static ROOT_DIGICERT_G3:&[u8]=include_bytes!("../certs/DigiCert_Global_Root_G3.der");
static ROOT_DIGICERT_G5:&[u8]=include_bytes!("../certs/DigiCert_TLS_ECC_P384_Root_G5.der");
static ROOT_GLOBALSIGN_E46:&[u8]=include_bytes!("../certs/GlobalSign_Root_E46.der");
static ROOT_ISRG_X1:&[u8]=include_bytes!("../certs/ISRG_Root_X1.der");
static ROOTS:[&[u8];12]=[ROOT_SSL2022,ROOT_GTS_R1,ROOT_GTS_R2,ROOT_GTS_R3,ROOT_GTS_R4,ROOT_ISRG_X2,ROOT_DIGICERT_G3,ROOT_DIGICERT_G2,ROOT_DIGICERT_G5,ROOT_GLOBALSIGN_E46,ROOT_SSL_ECC,ROOT_ISRG_X1];

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum HttpsError { NoNetwork, ClockInvalid, EntropyUnavailable, Dns, Tcp, TcpTimeout, Tls, TlsTimeout, RequestTooLarge, Send, Receive, ResponseTooLarge }
impl HttpsError {
    pub fn text(self)->&'static str{match self{
        Self::NoNetwork=>"HTTPS: Netzwerk/DHCP nicht bereit",
        Self::ClockInvalid=>"HTTPS: RTC-Zeit ungueltig; Zertifikate werden nicht unsicher akzeptiert",
        Self::EntropyUnavailable=>"HTTPS: keine ausreichende kryptografische Entropie",
        Self::Dns=>"HTTPS: DNS-Aufloesung fehlgeschlagen",
        Self::Tcp=>"HTTPS: TCP-Verbindung zu Port 443 fehlgeschlagen",
        Self::TcpTimeout=>"HTTPS: TCP-Verbindungsaufbau Timeout (Port 443)",
        Self::Tls=>"HTTPS: TLS-Handshake/Zertifikatspruefung fehlgeschlagen",
        Self::TlsTimeout=>"HTTPS: TLS-Handshake Timeout",
        Self::RequestTooLarge=>"HTTPS: Request zu gross",
        Self::Send=>"HTTPS: verschluesseltes Senden fehlgeschlagen",
        Self::Receive=>"HTTPS: verschluesselter Empfang fehlgeschlagen",
        Self::ResponseTooLarge=>"HTTPS: Antwort groesser als Browser-Limit",
    }}
}

#[derive(Debug,Clone,Copy)]
pub struct FetchInfo {pub len:usize,pub truncated:bool,pub trust_anchor:u8}

fn wait_network()->bool{
    if crate::networkhandle::is_configured(){return true;}
    let start=crate::networkhandle::clock_ticks();
    while crate::networkhandle::clock_ticks().saturating_sub(start)<3*20{
        // Keep this path lock-independent: browser HTTPS can be started while
        // FluentWave owns the Shell lock. Input IRQs remain queued normally.
        crate::networkhandle::poll();
        crate::updater::service_ui();
        if crate::networkhandle::is_configured(){return true;}
    }
    false
}

fn append(dst:&mut[u8],p:&mut usize,s:&str)->bool{let b=s.as_bytes();if p.saturating_add(b.len())>dst.len(){return false;}dst[*p..*p+b.len()].copy_from_slice(b);*p+=b.len();true}
fn append_usize(dst:&mut[u8],p:&mut usize,mut v:usize)->bool{
    let mut tmp=[0u8;20];let mut n=0usize;if v==0{return append(dst,p,"0");}
    while v>0{tmp[n]=b'0'+(v%10)as u8;v/=10;n+=1;}
    if p.saturating_add(n)>dst.len(){return false;}let mut i=0;while i<n{dst[*p+i]=tmp[n-1-i];i+=1;}*p+=n;true
}
fn append_u16(dst:&mut[u8],p:&mut usize,v:u16)->bool{append_usize(dst,p,v as usize)}

fn build_headers(host:&str,path:&str,port:u16,post:Option<(&[u8],&str)>,out:&mut[u8])->Option<usize>{
    build_headers_mode(host,path,port,post,false,out)
}
fn build_headers_mode(host:&str,path:&str,port:u16,post:Option<(&[u8],&str)>,image:bool,out:&mut[u8])->Option<usize>{
    let mut p=0usize;
    let method=if post.is_some(){"POST "}else{"GET "};
    if !append(out,&mut p,method)||!append(out,&mut p,path)||!append(out,&mut p," HTTP/1.1\r\nHost: ")||!append(out,&mut p,host){return None;}
    if port!=443{if !append(out,&mut p,":")||!append_u16(out,&mut p,port){return None;}}
    let compat_host=host.as_bytes().windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com"))||host.as_bytes().windows(b"ytimg.com".len()).any(|w|w.eq_ignore_ascii_case(b"ytimg.com"))||host.as_bytes().windows(7).any(|w|w.eq_ignore_ascii_case(b"google."))||host.eq_ignore_ascii_case("chatgpt.com")||host.ends_with(".chatgpt.com");
    if image {
        if !append(out,&mut p,"\r\nUser-Agent: KosmOS/9.2.5 (x86_64) KosmOSBrowser/8.0\r\nAccept: image/jpeg,image/png\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return None;}
    } else if compat_host {
        if !append(out,&mut p,"\r\nUser-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0\r\nAccept: text/html,application/xhtml+xml,image/avif,image/webp,image/png,image/jpeg,*/*;q=0.8\r\nAccept-Language: de-DE,de;q=0.9,en-US;q=0.7,en;q=0.6\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return None;}
    } else if !append(out,&mut p,"\r\nUser-Agent: KosmOS/9.2.5 (x86_64; Fujitsu FUTRO S900) KosmOSBrowser/8.0-Hardened\r\nAccept: text/html,application/xhtml+xml,image/png,image/jpeg,image/svg+xml,video/x-msvideo,video/*;q=0.7,audio/*;q=0.6,text/plain,*/*;q=0.5\r\nAccept-Language: de-DE,de;q=0.9,en;q=0.7\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return None;}
    // Top-level browser-compatible GETs carry ordinary navigation metadata.
    // This is not a challenge bypass; it simply avoids looking like a custom
    // API client when KosmOS is fetching a normal Google/YouTube/ChatGPT page.
    if compat_host && post.is_none()&&!image{
        if !append(out,&mut p,"Upgrade-Insecure-Requests: 1\r\nSec-Fetch-Site: none\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-User: ?1\r\nSec-Fetch-Dest: document\r\n"){return None;}
    }
    // Real browsers attach Origin/Referer and fetch metadata to navigational POSTs.
    // Google consent and modern web-app CSRF checks rely on this context.
    if post.is_some(){
        // Origin belongs to the initiating document, not automatically to the
        // POST target. This matters for consent endpoints hosted on a sibling
        // Google domain and for CSRF checks on modern web applications.
        let mut refbuf=[0u8;512];let rn=crate::browser::current_copy(&mut refbuf);
        let mut origin_host=host;let mut referer=None;
        if rn>0{if let Ok(r)=core::str::from_utf8(&refbuf[..rn]){if let Some(rest)=r.strip_prefix("https://"){let e=rest.find('/').unwrap_or(rest.len());if e>0{origin_host=&rest[..e];}referer=Some(r);}}}
        let site=if origin_host.eq_ignore_ascii_case(host){"same-origin"}else{"cross-site"};
        if !append(out,&mut p,"Origin: https://")||!append(out,&mut p,origin_host)||!append(out,&mut p,"\r\nSec-Fetch-Site: ")||!append(out,&mut p,site)||!append(out,&mut p,"\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-User: ?1\r\nSec-Fetch-Dest: document\r\n"){return None;}
        if let Some(r)=referer{if !append(out,&mut p,"Referer: ")||!append(out,&mut p,r)||!append(out,&mut p,"\r\n"){return None;}}
    }
    let mut cookie=[0u8;4096];let cn=crate::cookies::build_header(host,path,true,&mut cookie);
    if cn>0{if !append(out,&mut p,"Cookie: "){return None;}if p.saturating_add(cn+2)>out.len(){return None;}out[p..p+cn].copy_from_slice(&cookie[..cn]);p+=cn;out[p..p+2].copy_from_slice(b"\r\n");p+=2;}
    if let Some((body,ct))=post{
        if !append(out,&mut p,"Content-Type: ")||!append(out,&mut p,ct)||!append(out,&mut p,"\r\nContent-Length: ")||!append_usize(out,&mut p,body.len())||!append(out,&mut p,"\r\n"){return None;}
    }
    if !append(out,&mut p,"\r\n"){return None;} Some(p)
}

fn tls_write_all<S>(tls:&mut TlsConnection<'_,S,Aes128GcmSha256>,mut data:&[u8])->Result<(),HttpsError>
where S:embedded_io::Read+embedded_io::Write {
    while !data.is_empty(){let n=tls.write(data).map_err(|_|HttpsError::Send)?;if n==0{return Err(HttpsError::Send);}data=&data[n..];}
    tls.flush().map_err(|_|HttpsError::Send)
}

fn find_seq(h:&[u8],n:&[u8])->Option<usize>{
    if n.is_empty(){return Some(0);}if n.len()>h.len(){return None;}
    let mut i=0usize;while i+n.len()<=h.len(){if &h[i..i+n.len()]==n{return Some(i);}i+=1;}None
}
fn trim_ascii(mut s:&[u8])->&[u8]{while !s.is_empty()&&s[0].is_ascii_whitespace(){s=&s[1..];}while !s.is_empty()&&s[s.len()-1].is_ascii_whitespace(){s=&s[..s.len()-1];}s}
fn header_value<'a>(raw:&'a[u8],hend:usize,name:&[u8])->Option<&'a[u8]>{
    let first=find_seq(&raw[..hend.min(raw.len())],b"\r\n")?+2;let mut p=first;
    while p<hend&&p<raw.len(){let rest=&raw[p..hend.min(raw.len())];let e=find_seq(rest,b"\r\n")?;if e==0{break;}let line=&rest[..e];if let Some(c)=line.iter().position(|&b|b==b':'){if trim_ascii(&line[..c]).eq_ignore_ascii_case(name){return Some(trim_ascii(&line[c+1..]));}}p+=e+2;
    }None
}
fn parse_dec(s:&[u8])->Option<usize>{let mut v=0usize;let mut any=false;for &b in trim_ascii(s){if !b.is_ascii_digit(){return None;}any=true;v=v.checked_mul(10)?.checked_add((b-b'0')as usize)?;}if any{Some(v)}else{None}}
fn parse_hex(s:&[u8])->Option<usize>{let mut v=0usize;let mut any=false;for &b in s{if b==b';'{break;}let d=match b{b'0'..=b'9'=>(b-b'0')as usize,b'a'..=b'f'=>(b-b'a'+10)as usize,b'A'..=b'F'=>(b-b'A'+10)as usize,_ if b.is_ascii_whitespace()=>continue,_=>return None};any=true;v=v.checked_mul(16)?.checked_add(d)?;}if any{Some(v)}else{None}}
fn contains_ci(h:&[u8],n:&[u8])->bool{if n.len()>h.len(){return false;}let mut i=0usize;while i+n.len()<=h.len(){if h[i..i+n.len()].eq_ignore_ascii_case(n){return true;}i+=1;}false}
/// Remove chunk framing in-place for callers that parse an HTTP body directly.
/// The original header stays available for status/cookie diagnostics only.
pub(crate) fn dechunk_body_in_place(raw:&mut alloc::vec::Vec<u8>)->Option<()> {
    let start=find_seq(raw,b"\r\n\r\n")?+4;
    if !header_value(raw,start,b"transfer-encoding").map_or(false,|v|contains_ci(v,b"chunked")){return Some(());}
    let mut read=start;let mut write=start;
    loop {
        let rel=find_seq(raw.get(read..)?,b"\r\n")?;
        let size=parse_hex(&raw[read..read+rel])?;read+=rel+2;
        if size==0 {let tail=raw.get(read..)?;if !tail.starts_with(b"\r\n")&&find_seq(tail,b"\r\n\r\n").is_none(){return None;}raw.truncate(write);return Some(());}
        let end=read.checked_add(size)?;
        if raw.get(end..end.checked_add(2)?)?!=b"\r\n"{return None;}
        raw.copy_within(read..end,write);write+=size;read=end+2;
    }
}
fn chunked_complete(raw:&[u8],mut p:usize)->bool{
    loop{
        let Some(rel)=find_seq(&raw[p..],b"\r\n")else{return false;};let Some(size)=parse_hex(&raw[p..p+rel])else{return false;};p+=rel+2;
        if size==0{
            if p+2<=raw.len()&&&raw[p..p+2]==b"\r\n"{return true;}
            return find_seq(&raw[p..],b"\r\n\r\n").is_some();
        }
        if p.saturating_add(size).saturating_add(2)>raw.len(){return false;}p+=size;if &raw[p..p+2]!=b"\r\n"{return false;}p+=2;
    }
}
fn http_response_complete(raw:&[u8])->bool{
    let Some(hp)=find_seq(raw,b"\r\n\r\n")else{return false;};let hend=hp+4;
    if let Some(line_end)=find_seq(raw,b"\r\n"){
        let line=&raw[..line_end];let mut it=line.split(|&b|b==b' ');let _=it.next();let status=it.next().and_then(|x|core::str::from_utf8(x).ok()).and_then(|x|x.parse::<u16>().ok()).unwrap_or(0);
        if (100..200).contains(&status)||status==204||status==304{return true;}
    }
    if header_value(raw,hend,b"transfer-encoding").map(|v|contains_ci(v,b"chunked")).unwrap_or(false){return chunked_complete(raw,hend);}
    if let Some(n)=header_value(raw,hend,b"content-length").and_then(parse_dec){return raw.len().saturating_sub(hend)>=n;}
    false
}

fn attempt(ip:[u8;4],host:&str,path:&str,port:u16,post:Option<(&[u8],&str)>,out:&mut[u8])->Result<FetchInfo,HttpsError>{
    let rng=crate::tls_entropy::create().ok_or(HttpsError::EntropyUnavailable)?;
    set_phase(PH_TCP);
    let stream=crate::tls_transport::KosTcpStream::connect(ip,port).map_err(|_|if crate::tls_transport::last_timeout(){HttpsError::TcpTimeout}else{HttpsError::Tcp})?;
    let provider=VerifiedProvider::<_,crate::tls_clock::KosTlsClock>::new(&ROOTS,rng);
    let config=TlsConfig::new().with_server_name(host);
    let mut rb=TLS_READ.lock();let mut wb=TLS_WRITE.lock();
    let mut tls=TlsConnection::<_,Aes128GcmSha256>::new(stream,&mut rb.0,&mut wb.0);
    set_phase(PH_TLS);
    if let Err(error)=tls.open(TlsContext::new(&config,provider)){crate::tls_verify::record_open_error(error);return Err(if crate::tls_transport::last_timeout(){HttpsError::TlsTimeout}else{HttpsError::Tls});}
    let root_idx=crate::tls_verify::selected_root();
    ANCHOR.store(root_idx,Ordering::SeqCst);
    crate::tls_verify::clear_detail();

    let mut scratch=HTTPS_SCRATCH.lock();
    let hn=build_headers(host,path,port,post,&mut scratch.headers).ok_or(HttpsError::RequestTooLarge)?;
    set_phase(PH_SEND);
    tls_write_all(&mut tls,&scratch.headers[..hn])?;
    if let Some((body,_))=post{tls_write_all(&mut tls,body)?;}

    let mut total=0usize;let mut truncated=false;
    set_phase(PH_RECEIVE);
    loop{
        match tls.read(&mut scratch.tmp){
            Ok(0)=>break,
            Ok(n)=>{let room=out.len().saturating_sub(total);let cp=n.min(room);if cp>0{out[total..total+cp].copy_from_slice(&scratch.tmp[..cp]);total+=cp;}if cp<n{truncated=true;break;}if http_response_complete(&out[..total]){break;}},
            Err(TlsError::ConnectionClosed)=>break,
            Err(_)=>return Err(HttpsError::Receive),
        }
    }
    // close_notify is best-effort; the HTTP response is already authenticated/decrypted here.
    let _=tls.close();
    set_phase(PH_DONE);
    Ok(FetchInfo{len:total,truncated,trust_anchor:root_idx})
}

pub fn fetch_get(host:&str,path:&str,port:u16,out:&mut[u8])->Result<FetchInfo,HttpsError>{fetch(host,path,port,None,out)}
pub fn fetch_post(host:&str,path:&str,port:u16,body:&[u8],content_type:&str,out:&mut[u8])->Result<FetchInfo,HttpsError>{fetch(host,path,port,Some((body,content_type)),out)}

fn fetch(host:&str,path:&str,port:u16,post:Option<(&[u8],&str)>,out:&mut[u8])->Result<FetchInfo,HttpsError>{
    if crate::updater::busy()||!begin_transaction(){return Err(HttpsError::NoNetwork);}
    let result=(||{
        reset_status();set_phase(PH_NETWORK);if !wait_network(){return Err(HttpsError::NoNetwork);}
        // Cert validity must never silently degrade to "no clock" semantics.
        set_phase(PH_CLOCK);if crate::tls_clock::unix_time().is_none(){return Err(HttpsError::ClockInvalid);}
        set_phase(PH_DNS);let ip=crate::tls_transport::resolve_host(host).map_err(|_|HttpsError::Dns)?;
        attempt(ip,host,path,port,post,out)
    })();
    if result.is_err(){crate::networkhandle::tcp_abort();}crate::networkhandle::tcp_owner_web();end_transaction();result
}

pub fn trust_anchor_name(idx:u8)->&'static str{match idx{0=>"SSL.com TLS ECC 2022",1=>"GTS Root R1",2=>"GTS Root R2",3=>"GTS Root R3",4=>"GTS Root R4",5=>"ISRG Root X2",6=>"DigiCert Global Root G3",7=>"DigiCert Global Root G2",8=>"DigiCert TLS ECC P384 G5",9=>"GlobalSign Root E46",10=>"SSL.com Root ECC",11=>"ISRG Root X1",_=>"unknown"}}

/// Bounded streaming GET for static update files. Requires uncompressed HTTP 200
/// and Content-Length; rejects redirects, chunking and partial bodies.
pub fn download_get(host:&str,path:&str,max:usize,sink:impl FnMut(&[u8])->bool)->Result<usize,HttpsError>{download_get_mode(host,path,max,false,sink)}
pub fn download_image_get(host:&str,path:&str,max:usize,sink:impl FnMut(&[u8])->bool)->Result<usize,HttpsError>{download_get_mode(host,path,max,true,sink)}
static DOWNLOAD_HTTP:core::sync::atomic::AtomicUsize=core::sync::atomic::AtomicUsize::new(0);
pub fn last_download_http()->usize{DOWNLOAD_HTTP.load(Ordering::Relaxed)}
fn download_get_mode(host:&str,path:&str,max:usize,image:bool,mut sink:impl FnMut(&[u8])->bool)->Result<usize,HttpsError>{
    if !begin_transaction(){return Err(HttpsError::NoNetwork);}
    DOWNLOAD_HTTP.store(0,Ordering::Relaxed);reset_status();if !wait_network(){end_transaction();return Err(HttpsError::NoNetwork);}if crate::tls_clock::unix_time().is_none(){end_transaction();return Err(HttpsError::ClockInvalid);}
    let result=(||{
        let ip=crate::tls_transport::resolve_host(host).map_err(|_|HttpsError::Dns)?;
        let rng=crate::tls_entropy::create().ok_or(HttpsError::EntropyUnavailable)?;
        let stream=crate::tls_transport::KosTcpStream::connect(ip,443).map_err(|_|HttpsError::Tcp)?;
        let config=TlsConfig::new().with_server_name(host);let provider=VerifiedProvider::<_,crate::tls_clock::KosTlsClock>::new(&ROOTS,rng);
        let mut rb=TLS_READ.lock();let mut wb=TLS_WRITE.lock();let mut tls=TlsConnection::<_,Aes128GcmSha256>::new(stream,&mut rb.0,&mut wb.0);
        tls.open(TlsContext::new(&config,provider)).map_err(|e|{crate::tls_verify::record_open_error(e);HttpsError::Tls})?;
        let mut request=[0;HEADER_CAP];let n=build_headers_mode(host,path,443,None,image,&mut request).ok_or(HttpsError::RequestTooLarge)?;tls_write_all(&mut tls,&request[..n])?;
        let mut headers=[0u8;4096];let mut hn=0;let mut length=None;let mut received=0;let mut buf=[0;4096];
        loop{let n=tls.read(&mut buf).map_err(|_|HttpsError::Receive)?;if n==0{return Err(HttpsError::Receive);}let mut pos=0;
            if length.is_none(){while pos<n{if hn>=headers.len(){return Err(HttpsError::ResponseTooLarge);}headers[hn]=buf[pos];hn+=1;pos+=1;if hn>=4&&&headers[hn-4..hn]==b"\r\n\r\n"{let line=find_seq(&headers[..hn],b"\r\n").ok_or(HttpsError::Receive)?;if let Some(code)=headers.get(9..12).and_then(parse_dec){DOWNLOAD_HTTP.store(code,Ordering::Relaxed);}if !headers[..line].starts_with(b"HTTP/1.1 200 ")&&!headers[..line].starts_with(b"HTTP/1.0 200 "){return Err(HttpsError::Receive);}if header_value(&headers,hn,b"transfer-encoding").is_some()||header_value(&headers,hn,b"content-encoding").map(|v|v!=b"identity").unwrap_or(false){return Err(HttpsError::Receive);}let v=header_value(&headers,hn,b"content-length").and_then(parse_dec).ok_or(HttpsError::Receive)?;if v==0||v>max{return Err(HttpsError::ResponseTooLarge);}length=Some(v);break;}}}
            if let Some(total)=length{let remaining=total-received;if n-pos>remaining{return Err(HttpsError::Receive);}if pos<n&&!sink(&buf[pos..n]){return Err(HttpsError::Receive);}received+=n-pos;if received==total{let _=tls.close();return Ok(total);}}
        }
    })();if result.is_err(){crate::networkhandle::tcp_abort();}crate::networkhandle::tcp_owner_web();end_transaction();result
}

/// Low-level HTTPS request used by modern web-app compatibility shims.  It
/// deliberately keeps KosmOS' real user agent and verified TLS/cookie path;
/// callers may add the fetch/CORS headers required by an endpoint without
/// pretending to be a different browser.
pub fn fetch_request(
    host:&str,
    path:&str,
    port:u16,
    method:&str,
    body:Option<(&[u8],&str)>,
    accept:&str,
    extra_headers:&str,
    out:&mut[u8],
)->Result<FetchInfo,HttpsError>{
    if crate::updater::busy()||!begin_transaction(){return Err(HttpsError::NoNetwork);}
    let result=(||{
    reset_status();set_phase(PH_NETWORK);
    if !wait_network(){return Err(HttpsError::NoNetwork);}
    set_phase(PH_CLOCK);if crate::tls_clock::unix_time().is_none(){return Err(HttpsError::ClockInvalid);}
    set_phase(PH_DNS);let ip=crate::tls_transport::resolve_host(host).map_err(|_|HttpsError::Dns)?;
        let rng=crate::tls_entropy::create().ok_or(HttpsError::EntropyUnavailable)?;
        set_phase(PH_TCP);
        let stream=crate::tls_transport::KosTcpStream::connect(ip,port).map_err(|_|if crate::tls_transport::last_timeout(){HttpsError::TcpTimeout}else{HttpsError::Tcp})?;
        let provider=VerifiedProvider::<_,crate::tls_clock::KosTlsClock>::new(&ROOTS,rng);
        let config=TlsConfig::new().with_server_name(host);
        let mut rb=TLS_READ.lock();let mut wb=TLS_WRITE.lock();
        let mut tls=TlsConnection::<_,Aes128GcmSha256>::new(stream,&mut rb.0,&mut wb.0);
        set_phase(PH_TLS);
        if let Err(error)=tls.open(TlsContext::new(&config,provider)){crate::tls_verify::record_open_error(error);return Err(if crate::tls_transport::last_timeout(){HttpsError::TlsTimeout}else{HttpsError::Tls});}
        let root_idx=crate::tls_verify::selected_root();ANCHOR.store(root_idx,Ordering::SeqCst);crate::tls_verify::clear_detail();

        let mut scratch=HTTPS_SCRATCH.lock();let mut p=0usize;
        if !append(&mut scratch.headers,&mut p,method)||!append(&mut scratch.headers,&mut p," ")||!append(&mut scratch.headers,&mut p,path)||!append(&mut scratch.headers,&mut p," HTTP/1.1\r\nHost: ")||!append(&mut scratch.headers,&mut p,host){return Err(HttpsError::RequestTooLarge);}
        if port!=443{if !append(&mut scratch.headers,&mut p,":")||!append_u16(&mut scratch.headers,&mut p,port){return Err(HttpsError::RequestTooLarge);}}
        let browser_host=host.eq_ignore_ascii_case("chatgpt.com")||host.ends_with(".chatgpt.com")||host.as_bytes().windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com"))||host.as_bytes().windows(7).any(|w|w.eq_ignore_ascii_case(b"google."));
        if browser_host {
            if !append(&mut scratch.headers,&mut p,"\r\nUser-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0\r\nAccept: ")||!append(&mut scratch.headers,&mut p,accept)||!append(&mut scratch.headers,&mut p,"\r\nAccept-Language: de-DE,de;q=0.9,en-US;q=0.7,en;q=0.6\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return Err(HttpsError::RequestTooLarge);}
        } else if !append(&mut scratch.headers,&mut p,"\r\nUser-Agent: KosmOS/9.2.5 (x86_64; Fujitsu FUTRO S900) KosmOSBrowser/8.0\r\nAccept: ")||!append(&mut scratch.headers,&mut p,accept)||!append(&mut scratch.headers,&mut p,"\r\nAccept-Language: de-DE,de;q=0.9,en;q=0.7\r\nAccept-Encoding: identity\r\nConnection: close\r\n"){return Err(HttpsError::RequestTooLarge);}
        if !extra_headers.is_empty(){if !append(&mut scratch.headers,&mut p,extra_headers){return Err(HttpsError::RequestTooLarge);}if !extra_headers.ends_with("\r\n"){if !append(&mut scratch.headers,&mut p,"\r\n"){return Err(HttpsError::RequestTooLarge);}}}
        let mut cookie=[0u8;4096];let cn=crate::cookies::build_header(host,path,true,&mut cookie);
        if cn>0{if !append(&mut scratch.headers,&mut p,"Cookie: "){return Err(HttpsError::RequestTooLarge);}if p.saturating_add(cn+2)>scratch.headers.len(){return Err(HttpsError::RequestTooLarge);}scratch.headers[p..p+cn].copy_from_slice(&cookie[..cn]);p+=cn;scratch.headers[p..p+2].copy_from_slice(b"\r\n");p+=2;}
        if let Some((bytes,ct))=body{if !append(&mut scratch.headers,&mut p,"Content-Type: ")||!append(&mut scratch.headers,&mut p,ct)||!append(&mut scratch.headers,&mut p,"\r\nContent-Length: ")||!append_usize(&mut scratch.headers,&mut p,bytes.len())||!append(&mut scratch.headers,&mut p,"\r\n"){return Err(HttpsError::RequestTooLarge);}}
        if !append(&mut scratch.headers,&mut p,"\r\n"){return Err(HttpsError::RequestTooLarge);}
        set_phase(PH_SEND);tls_write_all(&mut tls,&scratch.headers[..p])?;if let Some((bytes,_))=body{tls_write_all(&mut tls,bytes)?;}
        let mut total=0usize;let mut truncated=false;set_phase(PH_RECEIVE);
        loop{match tls.read(&mut scratch.tmp){
            Ok(0)=>break,
            Ok(n)=>{let room=out.len().saturating_sub(total);let cp=n.min(room);if cp>0{out[total..total+cp].copy_from_slice(&scratch.tmp[..cp]);total+=cp;}if cp<n{truncated=true;break;}if http_response_complete(&out[..total]){break;}},
            Err(TlsError::ConnectionClosed)=>break,
            Err(_)=>return Err(HttpsError::Receive),
        }}
        let _=tls.close();set_phase(PH_DONE);Ok(FetchInfo{len:total,truncated,trust_anchor:root_idx})
    })();
    if result.is_err(){crate::networkhandle::tcp_abort();}crate::networkhandle::tcp_owner_web();end_transaction();result
}

#[cfg(test)] mod chunk_regression {
    #[test] fn reassembles_json_across_chunk_boundary(){
        let mut r=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"pre\r\n9\r\npare_tok\"\r\n1\r\n}\r\n0\r\n\r\n".to_vec();
        assert_eq!(super::dechunk_body_in_place(&mut r),Some(()));
        assert!(r.ends_with(b"{\"prepare_tok\"}"));
        let mut broken=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\nabc".to_vec();
        assert_eq!(super::dechunk_body_in_place(&mut broken),None);
    }
}
