//! KosmOS Browser controller - phase 0.9 (v7.80.075).
//!
//! This module owns browser navigation/session behavior. The network transport
//! and HTTP framing live in webaccess.rs. BrowserEngine 2.0 adds a bounded DOM,
//! HTML tokenizer/tree builder, Basic CSS and the KosmJS subset while keeping
//! the original RAW/SRC response available for diagnostics.
#![allow(dead_code)]

use alloc::{string::String, vec::Vec};
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,Ordering};

pub const DEFAULT_URL: &str = "about:kosmos";
pub const PARSER_TEST_URL: &str = "about:parsertest";
pub const HTTP_TEST_URL: &str = "https://example.com/";
pub const ENGINE_VERSION: &str = "6.0-parser-media-fastload";

const URL_CAP: usize = 256;
const HISTORY_CAP: usize = 12;
const MAX_REDIRECTS: u8 = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NavigationResult {
    EmptyAddress,
    InvalidAddress,
    UnsupportedScheme,
    NoNetworkHardware,
    UnsupportedNetworkHardware,
    DriverNotReady,
    LinkDown,
    PacketIoNotReady,
    FetchStarted,
    LocalPageReady,
    TlsRequired,
    StartFailed,
}

struct BrowserSession {
    history: [[u8; URL_CAP]; HISTORY_CAP],
    history_len: [usize; HISTORY_CAP],
    history_count: usize,
    history_index: usize,
    current: [u8; URL_CAP],
    current_len: usize,
    navigation_active: bool,
    document_ready: bool,
    redirects: u8,
    transient_retries: u8,
    last_http_status: u16,
    redirected_address_pending: bool,
}

impl BrowserSession {
    const fn new() -> Self {
        Self {
            history: [[0; URL_CAP]; HISTORY_CAP],
            history_len: [0; HISTORY_CAP],
            history_count: 0,
            history_index: 0,
            current: [0; URL_CAP],
            current_len: 0,
            navigation_active: false,
            document_ready: false,
            redirects: 0,
            transient_retries: 0,
            last_http_status: 0,
            redirected_address_pending: false,
        }
    }

    fn set_current(&mut self, url: &[u8]) {
        self.current.fill(0);
        let n = url.len().min(URL_CAP);
        self.current[..n].copy_from_slice(&url[..n]);
        self.current_len = n;
    }

    fn replace_current_history(&mut self, url: &[u8]) {
        if self.history_count == 0 { return; }
        let idx = self.history_index.min(self.history_count - 1);
        self.history[idx].fill(0);
        let n = url.len().min(URL_CAP);
        self.history[idx][..n].copy_from_slice(&url[..n]);
        self.history_len[idx] = n;
    }

    fn push_history(&mut self, url: &[u8]) {
        // Navigating after Back discards the old forward branch.
        if self.history_count > 0 && self.history_index + 1 < self.history_count {
            self.history_count = self.history_index + 1;
        }

        // Do not add an immediate duplicate.
        if self.history_count > 0 {
            let idx = self.history_count - 1;
            let old_len = self.history_len[idx];
            if old_len == url.len() && &self.history[idx][..old_len] == url {
                self.history_index = idx;
                return;
            }
        }

        if self.history_count < HISTORY_CAP {
            let idx = self.history_count;
            self.history[idx].fill(0);
            let n = url.len().min(URL_CAP);
            self.history[idx][..n].copy_from_slice(&url[..n]);
            self.history_len[idx] = n;
            self.history_count += 1;
            self.history_index = idx;
        } else {
            let mut i = 1usize;
            while i < HISTORY_CAP {
                self.history[i - 1] = self.history[i];
                self.history_len[i - 1] = self.history_len[i];
                i += 1;
            }
            let idx = HISTORY_CAP - 1;
            self.history[idx].fill(0);
            let n = url.len().min(URL_CAP);
            self.history[idx][..n].copy_from_slice(&url[..n]);
            self.history_len[idx] = n;
            self.history_index = idx;
        }
    }
}

static SESSION: SpinLock<BrowserSession> = SpinLock::new(BrowserSession::new());
static FAST_LOAD:AtomicBool=AtomicBool::new(false);
pub fn fast_load_active()->bool{FAST_LOAD.load(Ordering::Acquire)}
fn set_fast_load(v:bool){FAST_LOAD.store(v,Ordering::Release);}
pub fn resource_fast_load(v:bool){set_fast_load(v);}

#[derive(Clone,Copy,PartialEq,Eq)]
enum PendingNavigationKind { Get, Post, ChatgptCompat }
struct PendingNavigation {
    kind: PendingNavigationKind,
    url: String,
    body: Vec<u8>,
    content_type: String,
    record_history: bool,
    reset_redirect_count: bool,
}
static PENDING_NAV: SpinLock<Option<PendingNavigation>> = SpinLock::new(None);

fn queue_normalized(url:&[u8],kind:PendingNavigationKind,body:&[u8],content_type:&str,record_history:bool,reset_redirect_count:bool)->NavigationResult {
    let Ok(text)=core::str::from_utf8(url) else{return NavigationResult::InvalidAddress;};
    // A new user navigation supersedes any previous queued/in-flight page.
    // Abort stale DNS/TCP work before installing the new job so a closed or
    // replaced page cannot keep consuming browser time in the background.
    if PENDING_NAV.lock().is_some()||crate::webaccess::busy(){crate::webaccess::cancel();}
    if text==DEFAULT_URL||text==PARSER_TEST_URL{set_fast_load(false);return start_normalized(url,record_history,reset_redirect_count);}
    set_fast_load(true);
    if crate::media::active()||crate::media::loading(){crate::media::close();}
    {
        let mut s=SESSION.lock();s.set_current(url);
        if record_history{s.push_history(url);s.redirected_address_pending=false;}
        s.navigation_active=true;s.document_ready=false;s.last_http_status=0;
        if reset_redirect_count{s.redirects=0;s.transient_retries=0;}
    }
    *PENDING_NAV.lock()=Some(PendingNavigation{kind,url:String::from(text),body:body.to_vec(),content_type:String::from(content_type),record_history:false,reset_redirect_count:false});
    NavigationResult::FetchStarted
}

pub fn queue_navigate(input:&str)->NavigationResult {
    let mut url=[0u8;URL_CAP];let len=match normalize_url(input,&mut url){Ok(n)=>n,Err(e)=>return e};
    queue_normalized(&url[..len],PendingNavigationKind::Get,&[],"",true,true)
}
pub fn queue_post(input:&str,body:&[u8])->NavigationResult{queue_post_typed(input,body,"application/x-www-form-urlencoded")}
pub fn queue_post_typed(input:&str,body:&[u8],content_type:&str)->NavigationResult{
    let mut url=[0u8;URL_CAP];let len=match normalize_url(input,&mut url){Ok(n)=>n,Err(e)=>return e};
    queue_normalized(&url[..len],PendingNavigationKind::Post,body,content_type,true,true)
}
pub fn queue_chatgpt_compat(body:&[u8])->NavigationResult{
    queue_normalized(b"https://chatgpt.com/",PendingNavigationKind::ChatgptCompat,body,"application/x-www-form-urlencoded",true,true)
}

fn start_post_normalized(url:&[u8],body:&[u8],content_type:&str,record_history:bool,reset_redirect_count:bool)->NavigationResult{
    set_fast_load(true);
    if crate::media::active()||crate::media::loading(){crate::media::close();}
    let Ok(text)=core::str::from_utf8(url)else{return NavigationResult::InvalidAddress;};
    if !text.starts_with("https://"){set_fast_load(false);return NavigationResult::UnsupportedScheme;}
    if let Err(result)=network_gate(text){set_fast_load(false);let mut s=SESSION.lock();s.navigation_active=false;s.document_ready=false;return result;}
    let started=crate::webaccess::start_https_post(text,body,content_type);
    let mut s=SESSION.lock();s.set_current(url);if record_history{s.push_history(url);s.redirected_address_pending=false;}s.navigation_active=started;s.document_ready=false;s.last_http_status=0;if reset_redirect_count{s.redirects=0;s.transient_retries=0;}
    if started{NavigationResult::FetchStarted}else{set_fast_load(false);NavigationResult::StartFailed}
}

fn process_pending_navigation(){
    let job={PENDING_NAV.lock().take()};let Some(job)=job else{return;};
    match job.kind{
        PendingNavigationKind::Get=>{let _=start_normalized(job.url.as_bytes(),job.record_history,job.reset_redirect_count);},
        PendingNavigationKind::Post=>{let _=start_post_normalized(job.url.as_bytes(),&job.body,job.content_type.as_str(),job.record_history,job.reset_redirect_count);},
        PendingNavigationKind::ChatgptCompat=>{let _=navigate_chatgpt_compat_inner(&job.body,job.record_history);},
    }
}

fn copy_bytes(src: &[u8], out: &mut [u8]) -> usize {
    let n = src.len().min(out.len());
    out[..n].copy_from_slice(&src[..n]);
    n
}

fn normalize_url(input: &str, out: &mut [u8; URL_CAP]) -> Result<usize, NavigationResult> {
    let raw = input.trim();
    if raw.is_empty() { return Err(NavigationResult::EmptyAddress); }

    let mut tmp = [0u8; URL_CAP];
    let n = if raw == DEFAULT_URL || raw == PARSER_TEST_URL {
        tmp[..raw.len()].copy_from_slice(raw.as_bytes());raw.len()
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        if raw.len() > URL_CAP { return Err(NavigationResult::InvalidAddress); }
        tmp[..raw.len()].copy_from_slice(raw.as_bytes());
        raw.len()
    } else if raw.contains("://") {
        return Err(NavigationResult::UnsupportedScheme);
    } else {
        const PREFIX: &[u8] = b"https://";
        if PREFIX.len().saturating_add(raw.len()) > URL_CAP { return Err(NavigationResult::InvalidAddress); }
        tmp[..PREFIX.len()].copy_from_slice(PREFIX);
        tmp[PREFIX.len()..PREFIX.len() + raw.len()].copy_from_slice(raw.as_bytes());
        PREFIX.len() + raw.len()
    };

    // Drop URL fragments before transport; fragments are document-local.
    let mut final_len = n;
    let mut i = 0usize;
    while i < n {
        if tmp[i] == b'#' { final_len = i; break; }
        i += 1;
    }
    if final_len == 0 { return Err(NavigationResult::InvalidAddress); }
    out[..final_len].copy_from_slice(&tmp[..final_len]);
    Ok(final_len)
}

fn network_gate(_url: &str) -> Result<(), NavigationResult> {
    // Try a full controller/DMA recovery once when the early probe found the NIC
    // but initialization did not complete. This removes the old manual-rescan trap.
    // A full 256-bus scan is performed at boot / with `ntw rescan`.
    // Re-running it for every browser URL while the NIC is absent freezes
    // input unnecessarily and cannot make disabled PCI hardware appear.
    let mut st = crate::ntwdrv::status();
    if !st.detected { return Err(NavigationResult::NoNetworkHardware); }
    if !st.supported { return Err(NavigationResult::UnsupportedNetworkHardware); }
    if !st.dma_ready {
        let _ = crate::ntwdrv::ensure_packet_io_ready();
        st=crate::ntwdrv::status();
    }
    if !st.initialized { return Err(NavigationResult::DriverNotReady); }
    if !st.dma_ready { return Err(NavigationResult::PacketIoNotReady); }
    // Some RTL8111E revisions/firmwares report the shortcut PHY byte as DOWN
    // while RX/TX DMA is usable. Let DHCP traffic be the truth instead of
    // permanently blocking the stack on that diagnostic bit.
    Ok(())
}

fn start_normalized(url: &[u8], record_history: bool, reset_redirect_count: bool) -> NavigationResult {
    if crate::media::active()||crate::media::loading(){crate::media::close();}
    let Ok(text) = core::str::from_utf8(url) else { return NavigationResult::InvalidAddress; };
    // ChatGPT Web stays a real web navigation even when an API key exists.
    if text == DEFAULT_URL || text == PARSER_TEST_URL {
        set_fast_load(false);
        if text == PARSER_TEST_URL { crate::webaccess::show_parser_test(); } else { crate::webaccess::show_local_start(); }
        let mut s=SESSION.lock();
        s.set_current(url);
        if record_history {s.push_history(url);s.redirected_address_pending=false;}
        s.navigation_active=false;s.document_ready=true;s.last_http_status=200;
        if reset_redirect_count{s.redirects=0;s.transient_retries=0;}
        return NavigationResult::LocalPageReady;
    }
    set_fast_load(true);
    if let Err(result) = network_gate(text) {
        set_fast_load(false);
        let mut s = SESSION.lock();
        s.set_current(url);
        if record_history { s.push_history(url); }
        if record_history { s.redirected_address_pending = false; }
        s.navigation_active = false;
        s.document_ready = false;
        s.last_http_status = 0;
        if reset_redirect_count { s.redirects = 0; s.transient_retries=0; }
        return result;
    }

    let started = crate::webaccess::start(text);
    let mut s = SESSION.lock();
    s.set_current(url);
    if record_history { s.push_history(url); }
    if record_history { s.redirected_address_pending = false; }
    s.navigation_active = started;
    s.document_ready = false;
    s.last_http_status = 0;
    if reset_redirect_count { s.redirects = 0; s.transient_retries=0; }
    if started { NavigationResult::FetchStarted } else {set_fast_load(false);NavigationResult::StartFailed}
}

pub fn navigate(input: &str) -> NavigationResult {
    let mut url = [0u8; URL_CAP];
    let len = match normalize_url(input, &mut url) {
        Ok(n) => n,
        Err(e) => return e,
    };
    start_normalized(&url[..len], true, true)
}

/// Backward-compatible name used by older GUI code.
pub fn check_navigation(url: &str) -> NavigationResult { navigate(url) }

pub fn stop() {
    set_fast_load(false);
    *PENDING_NAV.lock()=None;
    crate::webaccess::cancel();
    let mut s = SESSION.lock();
    s.navigation_active = false;
    // Keep an already completed document visible; cancel() preserves received bytes.
    s.document_ready = crate::webaccess::done();
}

pub fn can_back() -> bool {
    let s = SESSION.lock();
    s.history_count > 0 && s.history_index > 0
}

pub fn can_forward() -> bool {
    let s = SESSION.lock();
    s.history_count > 0 && s.history_index + 1 < s.history_count
}

fn history_move(delta: i8, out: &mut [u8]) -> Option<usize> {
    let mut local = [0u8; URL_CAP];
    let len = {
        let mut s = SESSION.lock();
        if s.history_count == 0 { return None; }
        if delta < 0 {
            if s.history_index == 0 { return None; }
            s.history_index -= 1;
        } else {
            if s.history_index + 1 >= s.history_count { return None; }
            s.history_index += 1;
        }
        let idx = s.history_index;
        let n = s.history_len[idx];
        local[..n].copy_from_slice(&s.history[idx][..n]);
        n
    };
    let _ = start_normalized(&local[..len], false, true);
    Some(copy_bytes(&local[..len], out))
}

pub fn back(out: &mut [u8]) -> Option<usize> { history_move(-1, out) }
pub fn forward(out: &mut [u8]) -> Option<usize> { history_move(1, out) }

fn history_move_queued(delta:i8,out:&mut[u8])->Option<usize>{
    let mut local=[0u8;URL_CAP];let len={let mut s=SESSION.lock();if s.history_count==0{return None;}if delta<0{if s.history_index==0{return None;}s.history_index-=1;}else{if s.history_index+1>=s.history_count{return None;}s.history_index+=1;}let idx=s.history_index;let n=s.history_len[idx];local[..n].copy_from_slice(&s.history[idx][..n]);n};
    let _=queue_normalized(&local[..len],PendingNavigationKind::Get,&[],"",false,true);Some(copy_bytes(&local[..len],out))
}
pub fn back_queued(out:&mut[u8])->Option<usize>{history_move_queued(-1,out)}
pub fn forward_queued(out:&mut[u8])->Option<usize>{history_move_queued(1,out)}

pub fn reload(out: &mut [u8]) -> Option<usize> {
    let mut local = [0u8; URL_CAP];
    let len = {
        let s = SESSION.lock();
        if s.current_len == 0 { return None; }
        let n = s.current_len;
        local[..n].copy_from_slice(&s.current[..n]);
        n
    };
    let _ = start_normalized(&local[..len], false, true);
    Some(copy_bytes(&local[..len], out))
}

pub fn reload_queued(out:&mut[u8])->Option<usize>{
    let mut local=[0u8;URL_CAP];let len={let s=SESSION.lock();if s.current_len==0{return None;}let n=s.current_len;local[..n].copy_from_slice(&s.current[..n]);n};
    let _=queue_normalized(&local[..len],PendingNavigationKind::Get,&[],"",false,true);Some(copy_bytes(&local[..len],out))
}

pub fn home(out: &mut [u8]) -> NavigationResult {
    let result = navigate(DEFAULT_URL);
    let _ = current_copy(out);
    result
}

pub fn current_copy(out: &mut [u8]) -> usize {
    let s = SESSION.lock();
    copy_bytes(&s.current[..s.current_len], out)
}

pub fn take_redirected_address(out: &mut [u8]) -> Option<usize> {
    let mut s = SESSION.lock();
    if !s.redirected_address_pending { return None; }
    let n = copy_bytes(&s.current[..s.current_len], out);
    s.redirected_address_pending = false;
    Some(n)
}

pub fn document_ready() -> bool { SESSION.lock().document_ready }
pub fn navigation_active() -> bool { SESSION.lock().navigation_active }
pub fn last_http_status() -> u16 { SESSION.lock().last_http_status }
pub fn redirect_count() -> u8 { SESSION.lock().redirects }

fn is_redirect_status(code: u16) -> bool { matches!(code, 301 | 302 | 303 | 307 | 308) }

fn google_enablejs_fallback(current:&[u8],target:&[u8],out:&mut[u8;URL_CAP])->Option<usize>{
    let google=target.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."));
    let enablejs=target.windows(b"/httpservice/retry/enablejs".len()).any(|w|w.eq_ignore_ascii_case(b"/httpservice/retry/enablejs"));
    if !google||!enablejs{return None;}
    if current.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."))&&current.windows(7).any(|w|w.eq_ignore_ascii_case(b"/search")){
        let n=current.len().min(out.len());out[..n].copy_from_slice(&current[..n]);
        let mut p=n;for (key,val) in [(&b"udm="[..],&b"udm=14"[..]),(&b"gbv="[..],&b"gbv=1"[..])]{
            if out[..p].windows(key.len()).any(|w|w.eq_ignore_ascii_case(key)){continue;}let sep=if out[..p].contains(&b'?'){b'&'}else{b'?'};if p+1+val.len()>out.len(){break;}out[p]=sep;p+=1;out[p..p+val.len()].copy_from_slice(val);p+=val.len();
        }return Some(p);
    }
    let text=core::str::from_utf8(target).ok()?;let se=text.find("://")?+3;let rest=&text[se..];let ae=se+rest.find('/').unwrap_or(rest.len());let base=&target[..ae];if base.len()+7>out.len(){return None;}out[..base.len()].copy_from_slice(base);out[base.len()..base.len()+7].copy_from_slice(b"/?gbv=1");Some(base.len()+7)
}

fn append_url_bytes(dst: &mut [u8; URL_CAP], pos: &mut usize, bytes: &[u8]) -> bool {
    if (*pos).saturating_add(bytes.len()) > dst.len() { return false; }
    let start = *pos;
    dst[start..start + bytes.len()].copy_from_slice(bytes);
    *pos += bytes.len();
    true
}

fn resolve_redirect(current: &[u8], location: &[u8], out: &mut [u8; URL_CAP]) -> Option<usize> {
    if location.is_empty() { return None; }
    let loc = core::str::from_utf8(location).ok()?.trim();
    if loc.is_empty() { return None; }
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return normalize_url(loc, out).ok();
    }

    let cur = core::str::from_utf8(current).ok()?;
    let scheme_end = cur.find("://")? + 3;
    let rest = &cur[scheme_end..];
    let auth_end_rel = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth_end = scheme_end + auth_end_rel;

    let mut tmp = [0u8; URL_CAP];
    let mut p = 0usize;

    if loc.starts_with("//") {
        if !append_url_bytes(&mut tmp, &mut p, &current[..scheme_end-2]) || !append_url_bytes(&mut tmp, &mut p, loc.as_bytes()) { return None; }
    } else if loc.starts_with('?') || loc.starts_with('#') {
        let end=if loc.starts_with('?'){cur.find(['?', '#']).unwrap_or(cur.len())}else{cur.find('#').unwrap_or(cur.len())};
        if !append_url_bytes(&mut tmp,&mut p,&current[..end]) || !append_url_bytes(&mut tmp,&mut p,loc.as_bytes()){return None;}
    } else if loc.starts_with('/') {
        if !append_url_bytes(&mut tmp, &mut p, &current[..auth_end]) || !append_url_bytes(&mut tmp, &mut p, loc.as_bytes()) { return None; }
    } else {
        let end=cur.find(['?', '#']).unwrap_or(cur.len());let base_end=cur[..end].rfind('/').map(|v|v+1).unwrap_or(0);
        if base_end<auth_end {if !append_url_bytes(&mut tmp,&mut p,&current[..auth_end])||!append_url_bytes(&mut tmp,&mut p,b"/"){return None;}}else if !append_url_bytes(&mut tmp,&mut p,&current[..base_end]){return None;}
        if !append_url_bytes(&mut tmp, &mut p, loc.as_bytes()) { return None; }
    }
    let text = core::str::from_utf8(&tmp[..p]).ok()?;
    normalize_url(text, out).ok()
}

/// Resolve an absolute or document-relative URL against the current page.
pub fn resolve_url(reference:&[u8],out:&mut[u8;URL_CAP])->Option<usize>{
    let r=core::str::from_utf8(reference).ok()?.trim();
    if r.is_empty(){return current_nonempty(out);}
    if r.starts_with("http://")||r.starts_with("https://"){return normalize_url(r,out).ok();}
    let mut current=[0u8;URL_CAP];let n=current_copy(&mut current);if n==0{return None;}
    resolve_redirect(&current[..n],r.as_bytes(),out)
}
fn current_nonempty(out:&mut[u8;URL_CAP])->Option<usize>{let n=current_copy(out);if n>0{Some(n)}else{None}}

/// ChatGPT's logged-out mobile form is a JavaScript/DPU transport, not a
/// conventional navigational POST. Sending it as ordinary HTML produces HTTP
/// 405. Recognize it so the UI can keep the document alive instead of issuing
/// a request the server explicitly rejects.
pub fn chatgpt_dpu_action(input:&str)->bool{
    let x=input.as_bytes();
    x.starts_with(b"https://chatgpt.com/unauth-mweb/conversation")||x.starts_with(b"https://www.chatgpt.com/unauth-mweb/conversation")
}

/// POST a form through HTTPS while keeping browser history/session state coherent.
pub fn navigate_post(input:&str,body:&[u8])->NavigationResult{
    navigate_post_typed(input,body,"application/x-www-form-urlencoded")
}

/// POST with an explicit content type (used by multipart/form-data uploads).
pub fn navigate_post_typed(input:&str,body:&[u8],content_type:&str)->NavigationResult{
    let mut url=[0u8;URL_CAP];let len=match normalize_url(input,&mut url){Ok(n)=>n,Err(e)=>return e};
    start_post_normalized(&url[..len],body,content_type,true,true)
}

/// Advances browser-level state after WebAccess has progressed. HTTP response
/// framing and the bounded HTML/DOM/CSS/KosmJS document pipeline are parsed
/// automatically here. Redirects are followed with a strict bounded limit.
pub fn poll() {
    process_pending_navigation();
    let active = SESSION.lock().navigation_active;
    if !active { return; }

    if crate::webaccess::raw_ready() {
        if !crate::webaccess::parse_now() {
            let mut s = SESSION.lock();
            s.navigation_active = false;
            s.document_ready = false;
            set_fast_load(false);
            return;
        }

        let meta = crate::webaccess::meta();
        if is_redirect_status(meta.status_code) {
            let mut loc = [0u8; URL_CAP];
            let loc_len = crate::webaccess::location_copy(&mut loc);
            let (current, current_len, redirects) = {
                let s = SESSION.lock();
                let mut cur = [0u8; URL_CAP];
                let n = s.current_len;
                cur[..n].copy_from_slice(&s.current[..n]);
                (cur, n, s.redirects)
            };
            if loc_len > 0 && redirects < MAX_REDIRECTS {
                let mut target = [0u8; URL_CAP];
                if let Some(mut target_len) = resolve_redirect(&current[..current_len], &loc[..loc_len], &mut target) {
                    let mut compat=[0u8;URL_CAP];if let Some(n)=google_enablejs_fallback(&current[..current_len],&target[..target_len],&mut compat){if compat[..n]!=current[..current_len]{target[..n].copy_from_slice(&compat[..n]);target_len=n;}}
                    if target[..target_len]==current[..current_len]{let mut s=SESSION.lock();s.navigation_active=false;s.document_ready=meta.parsed;s.last_http_status=meta.status_code;set_fast_load(false);return;}
                    // Never silently downgrade an authenticated HTTPS navigation to plaintext HTTP.
                    if current[..current_len].starts_with(b"https://") && target[..target_len].starts_with(b"http://") {
                        let mut s=SESSION.lock();s.navigation_active=false;s.document_ready=false;s.last_http_status=meta.status_code;set_fast_load(false);return;
                    }
                    {
                        let mut s = SESSION.lock();
                        s.redirects = s.redirects.saturating_add(1);
                        s.set_current(&target[..target_len]);
                        s.replace_current_history(&target[..target_len]);
                        s.redirected_address_pending = true;
                        s.last_http_status = meta.status_code;
                    }
                    let result = start_normalized(&target[..target_len], false, false);
                    if result != NavigationResult::FetchStarted {
                        let mut s = SESSION.lock();
                        s.navigation_active = false;
                    }
                    return;
                }
            }
        }

        let mut s = SESSION.lock();
        s.last_http_status = meta.status_code;
        s.navigation_active = false;
        s.document_ready = meta.parsed;
        set_fast_load(false);
        return;
    }

    if !crate::webaccess::busy() {
        let state = crate::webaccess::state_code();
        // DONE or ERROR are terminal from the browser's point of view.
        if state != 0 {
            // Intermittent transport errors are especially common after a
            // redirect. One bounded retry with the same URL, no history entry.
            if !crate::webaccess::done() {
                let retry={let mut s=SESSION.lock();
                    if s.transient_retries==0&&s.current_len>0 {
                        s.transient_retries=1;
                        let mut u=[0u8;URL_CAP];let n=s.current_len;
                        u[..n].copy_from_slice(&s.current[..n]);Some((u,n))
                    }else{None}
                };
                if let Some((u,n))=retry {
                    crate::networkhandle::dns_cancel();
                    crate::networkhandle::tcp_abort();
                    if start_normalized(&u[..n],false,false)==NavigationResult::FetchStarted{return;}
                }
            }
            let mut s = SESSION.lock();
            s.navigation_active = false;
            s.document_ready = crate::webaccess::done();
            s.last_http_status = crate::webaccess::meta().status_code;
            set_fast_load(false);
        }
    }
}

pub fn navigation_message(result: NavigationResult, english: bool) -> &'static str {
    match (result, english) {
        (NavigationResult::EmptyAddress, false) => "Bitte eine Adresse eingeben.",
        (NavigationResult::EmptyAddress, true) => "Please enter an address.",
        (NavigationResult::InvalidAddress, false) => "Adresse ist zu lang oder ungueltig.",
        (NavigationResult::InvalidAddress, true) => "Address is too long or invalid.",
        (NavigationResult::UnsupportedScheme, false) => "Unterstuetzt werden http:// und https://.",
        (NavigationResult::UnsupportedScheme, true) => "Supported schemes are http:// and https://.",
        (NavigationResult::NoNetworkHardware, false) => "Kein PCI-Ethernet-Controller im Early-/Vollscan gefunden; mit ntw rescan erneut pruefen.",
        (NavigationResult::NoNetworkHardware, true) => "No PCI Ethernet controller found in early/full scan; use ntw rescan for a fresh PCI scan.",
        (NavigationResult::UnsupportedNetworkHardware, false) => "Ethernet-Controller erkannt, aber fuer Paket-I/O noch nicht unterstuetzt.",
        (NavigationResult::UnsupportedNetworkHardware, true) => "Ethernet controller detected, but packet I/O is not supported yet.",
        (NavigationResult::DriverNotReady, false) => "Ethernet erkannt; Treiberinitialisierung ist noch nicht bereit.",
        (NavigationResult::DriverNotReady, true) => "Ethernet detected; driver initialization is not ready yet.",
        (NavigationResult::LinkDown, false) => "Ethernet erkannt; Link ist DOWN.",
        (NavigationResult::LinkDown, true) => "Ethernet detected; link is DOWN.",
        (NavigationResult::PacketIoNotReady, false) => "Ethernet erkannt; RX/TX-DMA ist noch nicht bereit.",
        (NavigationResult::PacketIoNotReady, true) => "Ethernet detected; RX/TX DMA is not ready yet.",
        (NavigationResult::LocalPageReady, false) => "KosmOS-Startseite geladen (offline verfuegbar).",
        (NavigationResult::LocalPageReady, true) => "KosmOS start page loaded (works offline).",
        (NavigationResult::FetchStarted, false) => "Navigation gestartet: DNS/TCP/HTTP(S); HTTPS nutzt verifiziertes TLS 1.3.",
        (NavigationResult::FetchStarted, true) => "Navigation started: DNS/TCP/HTTP(S); HTTPS uses verified TLS 1.3.",
        (NavigationResult::TlsRequired, false) => "HTTPS-Downgrade oder TLS-Sicherheitsfehler blockiert.",
        (NavigationResult::TlsRequired, true) => "HTTPS downgrade or TLS security failure blocked.",
        (NavigationResult::StartFailed, false) => "WebAccess konnte die Anfrage nicht starten.",
        (NavigationResult::StartFailed, true) => "WebAccess could not start the request.",
    }
}

/// Submit ChatGPT's public logged-out composer through the current unauth-mweb
/// compatibility transport instead of POSTing to the obsolete HTML form URL.
fn navigate_chatgpt_compat_inner(body:&[u8],record_history:bool)->NavigationResult{
    set_fast_load(true);
    let url=b"https://chatgpt.com/";
    if let Err(result)=network_gate("https://chatgpt.com/"){set_fast_load(false);let mut s=SESSION.lock();s.navigation_active=false;s.document_ready=false;return result;}
    match crate::chatgpt_compat::submit(body){Ok(())=>{},Err(e)=>crate::chatgpt_compat::install_error(e)}
    let mut s=SESSION.lock();s.set_current(url);if record_history{s.push_history(url);s.redirected_address_pending=false;}s.navigation_active=true;s.document_ready=false;s.last_http_status=0;s.redirects=0;s.transient_retries=0;
    NavigationResult::FetchStarted
}
pub fn navigate_chatgpt_compat(body:&[u8])->NavigationResult{navigate_chatgpt_compat_inner(body,true)}
