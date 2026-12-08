//! Compatibility transport for ChatGPT's logged-out mobile-web form.
//!
//! The HTML form action `/unauth-mweb/conversation` is not the generation
//! endpoint.  Current ChatGPT uses a prepare/Sentinel/update sequence and DPU
//! HTML partials.  This module follows that sequence when the server does not
//! request an interactive security challenge.  It never bypasses Turnstile or
//! other server-side anti-abuse requirements; those are reported explicitly.

use alloc::{format, string::String, vec, vec::Vec};
use rand_core::RngCore;
use core::sync::atomic::{AtomicU8,Ordering};
static WEB_STAGE:AtomicU8=AtomicU8::new(0);

const HOST:&str="chatgpt.com";
const MAX_STEP:usize=2*1024*1024;
const API_HOST:&str="api.openai.com";
const API_PATH:&str="/v1/responses";
const API_MODEL:&str="gpt-6-luna";

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Error { Network, Http(u16), Protocol, SecurityChallenge, TooLarge }
impl Error { pub fn text(self)->&'static str { match self {
    Self::Network=>"ChatGPT: HTTPS/TLS request failed",
    Self::Http(_)=>"ChatGPT: server rejected compatibility request",
    Self::Protocol=>"ChatGPT: current web protocol could not be parsed",
    Self::SecurityChallenge=>"ChatGPT requires an interactive Sentinel/Turnstile browser challenge",
    Self::TooLarge=>"ChatGPT response exceeded the browser buffer",
}}}

fn find(h:&[u8],n:&[u8])->Option<usize>{if n.is_empty(){return Some(0);}if n.len()>h.len(){return None;}let mut i=0;while i+n.len()<=h.len(){if &h[i..i+n.len()]==n{return Some(i);}i+=1;}None}
fn body(raw:&[u8])->Option<&[u8]>{let p=find(raw,b"\r\n\r\n")?;Some(&raw[p+4..])}
fn status(raw:&[u8])->u16{
    let e=find(raw,b"\r\n").unwrap_or(raw.len());let line=&raw[..e.min(raw.len())];
    let mut it=line.split(|&b|b==b' ');let _=it.next();it.next().and_then(|x|core::str::from_utf8(x).ok()).and_then(|s|s.parse().ok()).unwrap_or(0)
}
fn contains_ci(h:&[u8],n:&[u8])->bool{if n.len()>h.len(){return false;}let mut i=0;while i+n.len()<=h.len(){if h[i..i+n.len()].eq_ignore_ascii_case(n){return true;}i+=1;}false}
fn store_cookies(path:&str,raw:&[u8]){
    let Some(h)=find(raw,b"\r\n\r\n")else{return;};let mut p=find(&raw[..h],b"\r\n").map(|v|v+2).unwrap_or(h);
    while p<h{let e=find(&raw[p..h],b"\r\n").unwrap_or(h-p);if e==0{break;}let line=&raw[p..p+e];if let Some(c)=line.iter().position(|&b|b==b':'){if line[..c].eq_ignore_ascii_case(b"set-cookie"){let mut v=&line[c+1..];while v.first().map(|b|b.is_ascii_whitespace()).unwrap_or(false){v=&v[1..];}crate::cookies::store_set_cookie(HOST,path,true,v);}}p+=e+2;}
}
fn json_string<'a>(raw:&'a[u8],key:&[u8])->Option<&'a[u8]>{
    let b=body(raw)?;let mut needle=Vec::with_capacity(key.len()+3);needle.push(b'"');needle.extend_from_slice(key);needle.extend_from_slice(b"\"");let pos=find(b,&needle)?+needle.len();let mut p=pos;while p<b.len()&&matches!(b[p],b' '|b'\t'|b'\r'|b'\n'){p+=1;}if p>=b.len()||b[p]!=b':'{return None;}p+=1;while p<b.len()&&b[p].is_ascii_whitespace(){p+=1;}if p>=b.len()||b[p]!=b'"'{return None;}p+=1;let start=p;let mut esc=false;while p<b.len(){let c=b[p];if !esc&&c==b'"'{return Some(&b[start..p]);}if !esc&&c==b'\\'{esc=true;}else{esc=false;}p+=1;}None
}
fn challenge_required(raw:&[u8])->bool{
    let Some(b)=body(raw)else{return false;};
    // Deliberately broad: if a current Sentinel response says any browser
    // challenge is required, do not try to fake or bypass it.
    (contains_ci(b,b"turnstile")||contains_ci(b,b"proofofwork")||contains_ci(b,b"\"so\""))&&b.windows(b"\"required\"".len()).enumerate().any(|(i,w)|{if !w.eq_ignore_ascii_case(b"\"required\""){return false;}let mut p=i+w.len();while b.get(p).is_some_and(|x|x.is_ascii_whitespace()){p+=1;}if b.get(p)!=Some(&b':'){return false;}p+=1;while b.get(p).is_some_and(|x|x.is_ascii_whitespace()){p+=1;}b.get(p..).is_some_and(|v|v.starts_with(b"true"))})
}
fn location_header(raw:&[u8])->Option<&[u8]>{
    let h=find(raw,b"\r\n\r\n")?;let first=find(&raw[..h],b"\r\n").map(|x|x+2).unwrap_or(h);let mut p=first;
    while p<h{let e=find(&raw[p..h],b"\r\n").map(|x|p+x).unwrap_or(h);let line=&raw[p..e];if let Some(c)=line.iter().position(|&b|b==b':'){if line[..c].eq_ignore_ascii_case(b"location"){let mut v=&line[c+1..];while v.first().map(|b|b.is_ascii_whitespace()).unwrap_or(false){v=&v[1..];}while v.last().map(|b|b.is_ascii_whitespace()).unwrap_or(false){v=&v[..v.len()-1];}return Some(v);}}p=e.saturating_add(2);}
    None
}
fn same_host_redirect_path(raw:&[u8])->Option<String>{
    let loc=location_header(raw)?;
    if loc.starts_with(b"/")&&!loc.starts_with(b"//"){return String::from_utf8(loc.to_vec()).ok();}
    let prefix=b"https://chatgpt.com";
    if loc.starts_with(prefix){let tail=&loc[prefix.len()..];if tail.is_empty(){return Some(String::from("/"));}if tail.starts_with(b"/")||tail.starts_with(b"?"){let mut out=String::new();if tail.starts_with(b"?"){out.push('/');}out.push_str(core::str::from_utf8(tail).ok()?);return Some(out);}}
    None
}
fn retryable_status(sc:u16)->bool{matches!(sc,408|425|500|502|503|504)}
fn req(path:&str,method:&str,request_body:Option<(&[u8],&str)>,accept:&str,extra:&str,cap:usize)->Result<Vec<u8>,Error>{
    let mut current_path=String::from(path);let mut current_method=String::from(method);let mut current_body=request_body;
    let mut retries=0usize;let mut redirects=0usize;let mut attempts=0usize;
    loop{
        if attempts>=8{return Err(Error::Network);}attempts+=1;
        crate::shell::network_ui_yield();
        let mut out=vec![0u8;cap];
        match crate::https::fetch_request(HOST,current_path.as_str(),443,current_method.as_str(),current_body,accept,extra,&mut out){
            Ok(info)=>{
                if info.truncated{return Err(Error::TooLarge);}out.truncate(info.len);store_cookies(current_path.as_str(),&out);
                let sc=status(&out);
                if !accept.starts_with("text/vnd.openai") && (200..300).contains(&sc) { crate::https::dechunk_body_in_place(&mut out).ok_or(Error::Protocol)?; }
                if challenge_required(&out){return Err(Error::SecurityChallenge);}
                if matches!(sc,301|302|303|307|308){
                    if redirects>=3{return Err(Error::Http(sc));}
                    let Some(next)=same_host_redirect_path(&out)else{return Err(Error::Http(sc));};
                    if sc==303||((sc==301||sc==302)&&current_method!="GET"){current_method=String::from("GET");current_body=None;}
                    current_path=next;redirects+=1;continue;
                }
                if current_method=="GET"&&retryable_status(sc)&&retries<2{retries+=1;crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();continue;}
                if sc<200||sc>=300{return Err(Error::Http(sc));}
                return Ok(out);
            }
            Err(_)=>{if current_method=="GET"&&retries<2{retries+=1;crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();continue;}return Err(Error::Network);}
        }
    }
}
fn urlenc_push(out:&mut Vec<u8>,bytes:&[u8]){const HEX:&[u8;16]=b"0123456789ABCDEF";for &b in bytes{if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'~'){out.push(b);}else if b==b' '{out.push(b'+');}else{out.push(b'%');out.push(HEX[(b>>4)as usize]);out.push(HEX[(b&15)as usize]);}}}
fn append_field(out:&mut Vec<u8>,name:&[u8],value:&[u8]){if !out.is_empty(){out.push(b'&');}urlenc_push(out,name);out.push(b'=');urlenc_push(out,value);}
fn uuid()->Result<String,Error>{let mut rng=crate::tls_entropy::create().ok_or(Error::Network)?;let mut b=[0u8;16];rng.fill_bytes(&mut b);b[6]=(b[6]&0x0f)|0x40;b[8]=(b[8]&0x3f)|0x80;Ok(format!("{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",b[0],b[1],b[2],b[3],b[4],b[5],b[6],b[7],b[8],b[9],b[10],b[11],b[12],b[13],b[14],b[15]))}

fn hexval(b:u8)->Option<u8>{match b{b'0'..=b'9'=>Some(b-b'0'),b'a'..=b'f'=>Some(b-b'a'+10),b'A'..=b'F'=>Some(b-b'A'+10),_=>None}}
fn json_escape(raw:&[u8],out:&mut Vec<u8>){const HEX:&[u8;16]=b"0123456789abcdef";for &b in raw{match b{b'"'=>out.extend_from_slice(b"\\\""),b'\\'=>out.extend_from_slice(b"\\\\"),b'\n'=>out.extend_from_slice(b"\\n"),b'\r'=>out.extend_from_slice(b"\\r"),b'\t'=>out.extend_from_slice(b"\\t"),0..=0x1f=>{out.extend_from_slice(b"\\u00");out.push(HEX[(b>>4)as usize]);out.push(HEX[(b&15)as usize]);},_=>out.push(b)}}}
fn json_unescape(raw:&[u8],start:usize,out:&mut Vec<u8>)->bool{let mut i=start;while i<raw.len(){let b=raw[i];if b==b'"'{return true;}if b!=b'\\'{out.push(b);i+=1;continue;}i+=1;if i>=raw.len(){return false;}match raw[i]{b'"'|b'\\'|b'/'=>out.push(raw[i]),b'n'=>out.push(b'\n'),b'r'=>out.push(b'\r'),b't'=>out.push(b'\t'),b'b'=>out.push(8),b'f'=>out.push(12),b'u'=>{if i+4>=raw.len(){return false;}let mut v=0u32;for j in 1..=4{let Some(x)=hexval(raw[i+j])else{return false;};v=(v<<4)|x as u32;}if let Some(c)=char::from_u32(v){let mut enc=[0u8;4];out.extend_from_slice(c.encode_utf8(&mut enc).as_bytes());}i+=4;},_=>return false}i+=1;}false}
fn read_api_key()->Option<Vec<u8>>{for path in ["/USER/OPENAI_API_KEY.TXT","/USER/openai_api_key.txt"]{let Ok(m)=crate::storage::file_meta(path)else{continue;};if m.len==0||m.len>512{continue;}let mut v=vec![0u8;m.len as usize];let Ok(n)=crate::storage::read_file(path,&mut v)else{continue;};v.truncate(n);while v.first().map(|b|b.is_ascii_whitespace()).unwrap_or(false){v.remove(0);}while v.last().map(|b|b.is_ascii_whitespace()).unwrap_or(false){v.pop();}if v.starts_with(b"sk-")&&v.len()>20{return Some(v);}}None}
pub fn api_key_present()->bool{read_api_key().is_some()}

fn json_value_from(raw:&[u8],key:&[u8],start:usize)->Option<Vec<u8>>{
    if start>=raw.len(){return None;}let mut needle=Vec::with_capacity(key.len()+2);needle.push(b'\"');needle.extend_from_slice(key);needle.push(b'\"');let at=find(&raw[start..],&needle)?+start+needle.len();let mut p=at;while p<raw.len()&&raw[p].is_ascii_whitespace(){p+=1;}if p>=raw.len()||raw[p]!=b':'{return None;}p+=1;while p<raw.len()&&raw[p].is_ascii_whitespace(){p+=1;}if p>=raw.len()||raw[p]!=b'\"'{return None;}p+=1;let mut out=Vec::new();if json_unescape(raw,p,&mut out){Some(out)}else{None}
}
fn response_text(raw:&[u8])->Option<Vec<u8>>{let b=body(raw)?;let m=find(b,b"output_text").or_else(||find(b,b"\"output\"" )).unwrap_or(0);let out=json_value_from(b,b"text",m).or_else(||json_value_from(b,b"text",0))?;if out.is_empty(){None}else{Some(out)}}
/// Yoshu GPT mode: an explicit, bounded, official API request.
/// Does not touch the browser DOM and never passes model text to a shell.
pub fn yoshu_answer(prompt:&str)->Result<String,Error>{
    if prompt.len()>1024{return Err(Error::TooLarge);}let key=read_api_key().ok_or(Error::Protocol)?;let keystr=core::str::from_utf8(&key).map_err(|_|Error::Protocol)?;
    let mut payload=Vec::new();payload.extend_from_slice(b"{\"model\":\"");payload.extend_from_slice(API_MODEL.as_bytes());payload.extend_from_slice(b"\",\"instructions\":\"You are Yoshu, a brief helpful assistant for KosmOS. Never claim to execute any command. Answer in the user's language.\",\"input\":\"");json_escape(prompt.as_bytes(),&mut payload);payload.extend_from_slice(b"\"}");
    let extra=format!("Authorization: Bearer {}\r\n",keystr);let mut raw=vec![0u8;128*1024];let mut attempt=0usize;
    loop{raw.resize(128*1024,0);match crate::https::fetch_request(API_HOST,API_PATH,443,"POST",Some((&payload,"application/json")),"application/json",&extra,&mut raw){
        Ok(info)=>{if info.truncated{return Err(Error::TooLarge);}raw.truncate(info.len);let sc=status(&raw);if retryable_status(sc)&&attempt<2{attempt+=1;crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();continue;}if sc<200||sc>=300{return Err(Error::Http(sc));}break;},
        Err(_)=>{if attempt<2{attempt+=1;crate::networkhandle::dns_cancel();crate::networkhandle::tcp_abort();continue;}return Err(Error::Network);}
    }}
    crate::https::dechunk_body_in_place(&mut raw).ok_or(Error::Protocol)?;
    let result=response_text(&raw).ok_or(Error::Protocol)?;String::from_utf8(result).map_err(|_|Error::Protocol)
}

/// Submit the already URL-encoded ChatGPT HTML form and install the returned
/// DPU document as the browser's next raw response.
fn submit_web(form_body:&[u8])->Result<(),Error>{
    let cors="Origin: https://chatgpt.com\r\nReferer: https://chatgpt.com/\r\nSec-Fetch-Site: same-origin\r\nSec-Fetch-Mode: cors\r\nSec-Fetch-Dest: empty\r\nX-Requested-With: KosmOSBrowser\r\n";

    // The composer page was already loaded through WebAccess, so its normal
    // Set-Cookie state is reused here instead of opening a second page request.

    // The unauth-mweb deployment has used both GET and POST for the prepare
    // route. Try GET first, then POST only for a method-level rejection.
    WEB_STAGE.store(1,Ordering::Relaxed);
    let sentinel_path="/unauth-mweb/sentinel/chat-requirements/prepare";
    let sentinel=match req(sentinel_path,"GET",None,"application/json,text/plain,*/*",cors,MAX_STEP){
        Ok(v)=>v,
        Err(Error::Http(404)) | Err(Error::Http(405))=>req(sentinel_path,"POST",Some((b"{}", "application/json")),"application/json,text/plain,*/*",cors,MAX_STEP)?,
        Err(e)=>return Err(e),
    };
    let prepare_token=json_string(&sentinel,b"prepare_token").ok_or(Error::Protocol)?.to_vec();
    if challenge_required(&sentinel){return Err(Error::SecurityChallenge);}
    drop(sentinel);

    WEB_STAGE.store(2,Ordering::Relaxed);
    let prep_path="/unauth-mweb/conversation/prepare?lightweight_authenticated=0";
    let prepared=req(prep_path,"POST",Some((form_body,"application/x-www-form-urlencoded")),"application/json,text/plain,*/*",cors,MAX_STEP)?;
    let conduit=json_string(&prepared,b"conduit_token").ok_or(Error::Protocol)?.to_vec();drop(prepared);

    WEB_STAGE.store(3,Ordering::Relaxed);
    let mut finalize=Vec::with_capacity(prepare_token.len()+96);finalize.extend_from_slice(b"{\"prepare_token\":\"");finalize.extend_from_slice(&prepare_token);finalize.extend_from_slice(b"\",\"turnstile\":null,\"proofofwork\":null,\"so\":null}");
    let finalized=req("/unauth-mweb/sentinel/chat-requirements/finalize","POST",Some((&finalize,"application/json")),"application/json,text/plain,*/*",cors,MAX_STEP)?;
    if challenge_required(&finalized){return Err(Error::SecurityChallenge);}
    let chat_token=json_string(&finalized,b"token").ok_or(Error::Protocol)?.to_vec();drop(finalized);

    WEB_STAGE.store(4,Ordering::Relaxed);
    let op=uuid()?;let path=format!("/unauth-mweb/conversation/updates?lightweight_authenticated=0&operationId={}",op);
    let mut submit_body=Vec::with_capacity(form_body.len()+chat_token.len()+96);submit_body.extend_from_slice(form_body);append_field(&mut submit_body,b"chatRequirementsToken",&chat_token);
    // Empty proof/turnstile fields are explicit when Sentinel said they were not required.
    append_field(&mut submit_body,b"proofToken",b"");append_field(&mut submit_body,b"turnstileToken",b"");
    let extra=format!("{}X-Conduit-Token: {}\r\nX-OAI-Turn-Trace-Id: {}\r\nX-OpenAI-Target-Path: /backend-api/f/conversation\r\nX-OpenAI-Target-Route: /backend-api/f/conversation\r\n",cors,core::str::from_utf8(&conduit).map_err(|_|Error::Protocol)?,op);
    let final_raw=req(&path,"POST",Some((&submit_body,"application/x-www-form-urlencoded")),"text/vnd.openai.web-mobile-partial+html,text/html;q=0.9,*/*;q=0.5",&extra,crate::webaccess::RAW_CAP)?;
    crate::webaccess::adopt_https_raw("https://chatgpt.com/",&final_raw,false).then_some(()).ok_or(Error::Protocol)
}

pub fn submit(form_body:&[u8])->Result<(),Error>{
    // Browser submissions stay on ChatGPT Web. API mode remains available to
    // explicit API/Yoshu callers, but never silently replaces chatgpt.com.
    WEB_STAGE.store(0,Ordering::Relaxed);
    submit_web(form_body)
}

/// Turn a compatibility error into a browser-visible page so a failed web
/// protocol never looks like a dead button or an unexplained HTTP 405.
pub fn install_error(err:Error){
    let detail=match err{Error::Http(c)=>format!("HTTP {}",c),_=>String::from(err.text())};
    let stage=match WEB_STAGE.load(Ordering::Relaxed){1=>"requirements",2=>"conversation prepare",3=>"requirements finalize",4=>"conversation response",_=>"initial request"};
    let html=format!("<!doctype html><html><head><title>ChatGPT compatibility</title></head><body><h1>ChatGPT request not completed</h1><p>Stage: {} - {}</p><p>The current ChatGPT web app can require JavaScript, login and an interactive Sentinel/Turnstile challenge. KosmOS does not bypass those checks.</p><p>API keys do not replace ChatGPT Web in the browser. Yoshu can still use the official OpenAI API separately.</p><form action=\"https://chatgpt.com/unauth-mweb/conversation\" method=\"post\"><textarea name=\"prompt\" placeholder=\"Message ChatGPT\"></textarea><input type=\"submit\" value=\"Send\"></form><p>Use RAW/SRC for diagnostics.</p></body></html>",stage,detail);
    let raw=format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",html.as_bytes().len(),html);
    let _=crate::webaccess::adopt_https_raw("https://chatgpt.com/",raw.as_bytes(),false);
}
