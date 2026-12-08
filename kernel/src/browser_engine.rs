//! Browser document pipeline: HTML -> DOM -> CSS -> bounded text/layout preview
//! -> inline KosmJS. This is intentionally deterministic and allocation-free.
#![allow(dead_code)]
use crate::dom::{self,Document,NodeKind,NONE};
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,AtomicUsize,Ordering};
static COMPAT_VISUAL:AtomicBool=AtomicBool::new(false);
static COMPAT_RESULTS:AtomicUsize=AtomicUsize::new(0);
pub fn compat_result_count()->usize{COMPAT_RESULTS.load(Ordering::Relaxed)}

const RENDER_CAP:usize=128*1024;
struct Render{buf:[u8;RENDER_CAP],len:usize}
static RENDER:SpinLock<Render>=SpinLock::new(Render{buf:[0;RENDER_CAP],len:0});

// Pixel-oriented visual lines used by the desktop browser.  The old text
// preview remains available for diagnostics/RAW/SRC, while this bounded list
// proves that heading sizes and CSS colors actually reach the renderer.
const VISUAL_CAP:usize=512;
const VISUAL_TEXT_CAP:usize=256;
#[derive(Clone,Copy)]
struct VisualLine{hits:[u16;VISUAL_TEXT_CAP],buf:[u8;VISUAL_TEXT_CAP],len:u16,scale:u8,color:[u8;3],style:u8,kind:u8,node:u16,width:u16,height:u16}
impl VisualLine{const fn empty()->Self{Self{hits:[NONE;VISUAL_TEXT_CAP],buf:[0;VISUAL_TEXT_CAP],len:0,scale:1,color:[20,20,24],style:0,kind:0,node:NONE,width:0,height:0}}}
struct Visual{lines:[VisualLine;VISUAL_CAP],len:usize,truncated:bool}
static VISUAL:SpinLock<Visual>=SpinLock::new(Visual{lines:[VisualLine::empty();VISUAL_CAP],len:0,truncated:false});
#[derive(Clone,Copy,Default)]pub struct EngineStats{pub nodes:usize,pub attrs:usize,pub css_rules:usize,pub css_decls:usize,pub scripts:usize,pub js_executed:usize,pub truncated:bool}
static STATS:SpinLock<EngineStats>=SpinLock::new(EngineStats{nodes:0,attrs:0,css_rules:0,css_decls:0,scripts:0,js_executed:0,truncated:false});

fn put(o:&mut Render,b:u8){if o.len<o.buf.len(){o.buf[o.len]=b;o.len+=1;}}
fn bytes(o:&mut Render,s:&[u8]){for &b in s{put(o,b)}}
fn nl(o:&mut Render){while o.len>0&&o.buf[o.len-1]==b' '{o.len-=1;}if o.len>0&&o.buf[o.len-1]!=b'\n'{put(o,b'\n')}}
fn sp(o:&mut Render){if o.len>0&&!matches!(o.buf[o.len-1],b' '|b'\n'){put(o,b' ')}}
fn entity(src:&[u8],o:&mut Render)->Option<usize>{let(c,n)=crate::html_entities::decode(src)?;let mut b=[0;4];bytes(o,c.encode_utf8(&mut b).as_bytes());Some(n)}
fn text_render(raw:&[u8],o:&mut Render){let mut i=0;while i<raw.len(){if raw[i]==b'&'{if let Some(n)=entity(&raw[i+1..],o){i+=n+1;continue;}}if raw[i].is_ascii_whitespace(){sp(o);i+=1;}else if let Some(c)=crate::text::decode_next(raw,i){let mut b=[0u8;4];bytes(o,c.ch.encode_utf8(&mut b).as_bytes());i+=c.byte_len;}else{i+=1;}}}
fn block(name:&[u8])->bool{name.eq_ignore_ascii_case(b"html")||name.eq_ignore_ascii_case(b"body")||name.eq_ignore_ascii_case(b"div")||name.eq_ignore_ascii_case(b"p")||name.eq_ignore_ascii_case(b"section")||name.eq_ignore_ascii_case(b"article")||name.eq_ignore_ascii_case(b"header")||name.eq_ignore_ascii_case(b"footer")||name.eq_ignore_ascii_case(b"nav")||name.eq_ignore_ascii_case(b"main")||name.eq_ignore_ascii_case(b"aside")||name.eq_ignore_ascii_case(b"h1")||name.eq_ignore_ascii_case(b"h2")||name.eq_ignore_ascii_case(b"h3")||name.eq_ignore_ascii_case(b"h4")||name.eq_ignore_ascii_case(b"h5")||name.eq_ignore_ascii_case(b"h6")||name.eq_ignore_ascii_case(b"ul")||name.eq_ignore_ascii_case(b"ol")||name.eq_ignore_ascii_case(b"li")||name.eq_ignore_ascii_case(b"table")||name.eq_ignore_ascii_case(b"tr")||name.eq_ignore_ascii_case(b"form")||name.eq_ignore_ascii_case(b"pre")||name.eq_ignore_ascii_case(b"blockquote")}
fn hidden_tag(name:&[u8])->bool{name.eq_ignore_ascii_case(b"head")||name.eq_ignore_ascii_case(b"script")||name.eq_ignore_ascii_case(b"style")||name.eq_ignore_ascii_case(b"meta")||name.eq_ignore_ascii_case(b"link")||name.eq_ignore_ascii_case(b"template")||name.eq_ignore_ascii_case(b"noscript")}
fn compat_control(n:u16,d:&Document,src:&[u8])->bool{
    if !COMPAT_VISUAL.load(Ordering::Relaxed){return false;}
    let name=dom::node_name(d,n,src);
    if name.eq_ignore_ascii_case(b"input"){let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"text");return !ty.eq_ignore_ascii_case(b"hidden");}
    name.eq_ignore_ascii_case(b"textarea")||name.eq_ignore_ascii_case(b"button")||name.eq_ignore_ascii_case(b"select")
        ||dom::find_attr(d,n,b"role",src).map(|v|v.eq_ignore_ascii_case(b"textbox")||v.eq_ignore_ascii_case(b"searchbox")||v.eq_ignore_ascii_case(b"button")).unwrap_or(false)
}
fn priority_compat_control(n:u16,d:&Document,src:&[u8])->bool{
    let name=dom::node_name(d,n,src);if !(name.eq_ignore_ascii_case(b"input")||name.eq_ignore_ascii_case(b"textarea")||name.eq_ignore_ascii_case(b"button")||dom::find_attr(d,n,b"role",src).is_some()||dom::find_attr(d,n,b"contenteditable",src).is_some()){return false;}
    if compat_host()==CompatHost::Chatgpt&&name.eq_ignore_ascii_case(b"button")&&dom::find_attr(d,n,b"type",src).map(|v|v.eq_ignore_ascii_case(b"submit")).unwrap_or(true){return true;}
    if attr_contains_ci(d,n,b"class",b"prosemirror",src){return true;}
    for key in [&b"aria-label"[..],&b"title"[..],&b"data-testid"[..],&b"id"[..],&b"name"[..],&b"placeholder"[..],&b"data-placeholder"[..]]{
        if attr_contains_ci(d,n,key,b"send",src)||attr_contains_ci(d,n,key,b"search",src)||attr_contains_ci(d,n,key,b"prompt",src)||attr_contains_ci(d,n,key,b"message",src)||attr_contains_ci(d,n,key,b"chat with chatgpt",src){return true;}
    }false
}
fn element_hidden(n:u16,d:&Document,src:&[u8])->bool{
    let name=dom::node_name(d,n,src);
    // ChatGPT unauth-mweb streams declarative partial updates inside <template>
    // elements. They are inert on the normal page, but in a DPU response the
    // template content *is* the response payload our small browser must show.
    if name.eq_ignore_ascii_case(b"template")&&compat_host()==CompatHost::Chatgpt{return false;} // Never re-lock WebAccess while its parse/render lock is held.
    if hidden_tag(name){return true;}
    let force=compat_control(n,d,src)||priority_compat_control(n,d,src);
    if !force&&dom::find_attr(d,n,b"hidden",src).is_some(){return true;}
    if !force&&dom::find_attr(d,n,b"aria-hidden",src).map(|v|v.eq_ignore_ascii_case(b"true")).unwrap_or(false){return true;}
    // Priority controls (search/prompt/send) stay reachable even if site CSS
    // expects a JS framework to reveal them later. Normal hidden content is
    // still respected so compatibility mode does not dump whole hidden trees.
    !force&&!COMPAT_VISUAL.load(Ordering::Relaxed)&&(crate::css::display_none(n,d,src)||crate::css::visibility_hidden(n,d,src))
}
#[derive(Clone,Copy,PartialEq,Eq)]enum CompatHost{None,Youtube,Google,Chatgpt}
fn compat_host()->CompatHost{
    let mut u=[0u8;256];let n=crate::browser::current_copy(&mut u);let b=&u[..n];
    if b.windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com")){CompatHost::Youtube}
    else if b.windows(7).any(|w|w.eq_ignore_ascii_case(b"google.")){CompatHost::Google}
    else if b.windows(11).any(|w|w.eq_ignore_ascii_case(b"chatgpt.com")){CompatHost::Chatgpt}
    else{CompatHost::None}
}
fn force_compat_host()->bool{matches!(compat_host(),CompatHost::Youtube|CompatHost::Google|CompatHost::Chatgpt)}
fn attr_contains_ci(d:&Document,n:u16,name:&[u8],needle:&[u8],src:&[u8])->bool{
    dom::find_attr(d,n,name,src).map(|v|v.windows(needle.len()).any(|w|w.eq_ignore_ascii_case(needle))).unwrap_or(false)
}
fn looks_like_search_control(d:&Document,n:u16,src:&[u8])->bool{
    if d.nodes[n as usize].kind!=NodeKind::Element{return false;}let tag=dom::node_name(d,n,src);
    if !(tag.eq_ignore_ascii_case(b"input")||tag.eq_ignore_ascii_case(b"textarea")||tag.eq_ignore_ascii_case(b"div")){return false;}
    let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"");let role=dom::find_attr(d,n,b"role",src).unwrap_or(b"");
    ty.eq_ignore_ascii_case(b"search")||role.eq_ignore_ascii_case(b"searchbox")||attr_contains_ci(d,n,b"name",b"search",src)||attr_contains_ci(d,n,b"id",b"search",src)||attr_contains_ci(d,n,b"placeholder",b"search",src)||attr_contains_ci(d,n,b"aria-label",b"search",src)
}
fn has_usable_search_control(d:&Document,src:&[u8])->bool{
    let mut i=1usize;while i<d.node_len{let n=i as u16;if looks_like_search_control(d,n,src)&&crate::browser_forms::kind_for(dom::node_name(d,n,src),d,n,src).is_some(){return true;}i+=1;}false
}
fn inject_search_form(d:&mut Document,host:CompatHost,_src:&[u8]){
    let(action,name,placeholder)=match host{
        CompatHost::Youtube=>(&b"https://www.youtube.com/results"[..],&b"search_query"[..],&b"YouTube search"[..]),
        CompatHost::Google=>(&b"https://www.google.com/search"[..],&b"q"[..],&b"Google search"[..]),
        _=>return,
    };
    let Some(form)=d.create_element_attrs(b"form",&[(&b"action"[..],action),(&b"method"[..],&b"get"[..])])else{return;};
    let Some(input)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"search"[..]),(&b"name"[..],name),(&b"role"[..],&b"searchbox"[..]),(&b"placeholder"[..],placeholder),(&b"aria-label"[..],placeholder)])else{return;};
    let Some(button)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"submit"[..]),(&b"value"[..],&b"Search"[..]),(&b"aria-label"[..],&b"Search"[..])])else{return;};
    let _=d.append_child(form,input);
    // Ask Google for the server-rendered Web result mode. This avoids relying on
    // the JS-heavy default result shell while keeping ordinary HTTPS navigation.
    if host==CompatHost::Google{
        for (n,v) in [
            (&b"gbv"[..],&b"1"[..]),
            (&b"udm"[..],&b"14"[..]),
            (&b"num"[..],&b"20"[..]),
            (&b"filter"[..],&b"0"[..]),
            (&b"pws"[..],&b"0"[..]),
            (&b"nfpr"[..],&b"1"[..]),
            (&b"hl"[..],&b"de"[..]),
        ]{
            if let Some(h)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"hidden"[..]),(&b"name"[..],n),(&b"value"[..],v)]){let _=d.append_child(form,h);}
        }
    }else if host==CompatHost::Youtube{
        for (n,v) in [
            (&b"app"[..],&b"desktop"[..]),
            (&b"persist_app"[..],&b"1"[..]),
            (&b"hl"[..],&b"de"[..]),
            (&b"gl"[..],&b"DE"[..]),
        ]{
            if let Some(h)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"hidden"[..]),(&b"name"[..],n),(&b"value"[..],v)]){let _=d.append_child(form,h);}
        }
    }
    let _=d.append_child(form,button);let _=d.prepend_child(0,form);
}
fn compat_link_text(d:&Document,n:u16,src:&[u8],out:&mut[u8])->usize{
    let mut b=LineBuf::new();line_text_children(n,d,src,&mut b);while b.len>0&&b.buf[b.len-1]==b' '{b.len-=1;}
    if b.len==0{if let Some(label)=control_label(n,d,src){ltext(label,&mut b);}}let q=b.len.min(out.len());out[..q].copy_from_slice(&b.buf[..q]);q
}
fn projection_href_ok(host:CompatHost,href:&[u8])->bool{
    match host{
        CompatHost::Youtube=>href.starts_with(b"/watch")||href.starts_with(b"/shorts/")||href.windows(8).any(|w|w.eq_ignore_ascii_case(b"youtu.be/")),
        CompatHost::Google=>{
            if href.starts_with(b"/url?"){return true;}
            if !(href.starts_with(b"https://")||href.starts_with(b"http://")){return false;}
            !href.windows(11).any(|w|w.eq_ignore_ascii_case(b"google.com/"))&&!href.windows(14).any(|w|w.eq_ignore_ascii_case(b"googleusercontent"))
        },
        _=>false,
    }
}
fn find_bytes_from(hay:&[u8],needle:&[u8],start:usize)->Option<usize>{if needle.is_empty()||start>=hay.len(){return None;}hay[start..].windows(needle.len()).position(|w|w==needle).map(|p|p+start)}
fn json_string_copy(src:&[u8],start:usize,out:&mut[u8])->usize{
    let mut i=start;let mut p=0usize;while i<src.len()&&p<out.len(){let b=src[i];if b==b'"'{break;}if b==b'\\'&&i+1<src.len(){i+=1;let e=src[i];match e{b'"'|b'\\'|b'/'=>{out[p]=e;p+=1;},b'n'|b'r'|b't'=>{out[p]=b' ';p+=1;},_=>{}}}else if b>=0x20{out[p]=b;p+=1;}i+=1;}p
}
fn json_string_value_after(src:&[u8],key:&[u8],from:usize,out:&mut[u8])->Option<usize>{
    let mut needle=[0u8;64];if key.len()+2>needle.len(){return None;}needle[0]=b'"';needle[1..1+key.len()].copy_from_slice(key);needle[1+key.len()]=b'"';let nlen=key.len()+2;
    let k=find_bytes_from(src,&needle[..nlen],from)?;let mut p=k+nlen;while p<src.len()&&src[p].is_ascii_whitespace(){p+=1;}if p>=src.len()||src[p]!=b':'{return None;}p+=1;while p<src.len()&&src[p].is_ascii_whitespace(){p+=1;}if p>=src.len()||src[p]!=b'"'{return None;}Some(json_string_copy(src,p+1,out))
}
fn youtube_id_ok(id:&[u8])->bool{id.len()>=6&&id.len()<=15&&id.iter().all(|&b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_')}
fn youtube_seen(seen:&[[u8;16];32],lens:&[u8;32],n:usize,id:&[u8])->bool{let mut i=0;while i<n{if lens[i]as usize==id.len()&&&seen[i][..id.len()]==id{return true;}i+=1;}false}
fn add_youtube_result(d:&mut Document,box_node:u16,id:&[u8],title:&[u8],duration:&[u8])->bool{
    if !youtube_id_ok(id){return false;}let mut label=[0u8;256];let mut ln;if !title.is_empty(){let n=title.len().min(label.len());label[..n].copy_from_slice(&title[..n]);ln=n;}else{let p=b"YouTube video ";let n=p.len().min(label.len());label[..n].copy_from_slice(&p[..n]);ln=n;let q=id.len().min(label.len().saturating_sub(ln));label[ln..ln+q].copy_from_slice(&id[..q]);ln+=q;}if !duration.is_empty()&&ln+3<label.len(){label[ln..ln+3].copy_from_slice(b" | ");ln+=3;let q=duration.len().min(label.len()-ln);label[ln..ln+q].copy_from_slice(&duration[..q]);ln+=q;}
    let mut href=[0u8;40];href[..9].copy_from_slice(b"/watch?v=");let q=id.len().min(href.len()-9);href[9..9+q].copy_from_slice(&id[..q]);let hn=9+q;
    let mut thumb=[0u8;96];let prefix=b"https://i.ytimg.com/vi/";let suffix=b"/mqdefault.jpg";let mut tp=0;thumb[..prefix.len()].copy_from_slice(prefix);tp+=prefix.len();thumb[tp..tp+q].copy_from_slice(&id[..q]);tp+=q;thumb[tp..tp+suffix.len()].copy_from_slice(suffix);tp+=suffix.len();
    append_compat_result_with_thumb(d,box_node,&href[..hn],&label[..ln],b"yt-result",&thumb[..tp],if title.is_empty(){&label[..ln]}else{title})
}
fn inject_youtube_json_results(d:&mut Document,box_node:u16,src:&[u8],added:&mut usize,limit:usize){
    let key=b"\"videoId\"";let mut pos=0usize;let mut seen=[[0u8;16];32];let mut seen_len=[0u8;32];let mut seen_n=0usize;
    while *added<limit{let Some(k)=find_bytes_from(src,key,pos)else{break;};pos=k+key.len();let mut idbuf=[0u8;16];let Some(idn)=json_string_value_after(src,b"videoId",k,&mut idbuf)else{continue;};let idn=idn.min(15);let id=&idbuf[..idn];if !youtube_id_ok(id)||youtube_seen(&seen,&seen_len,seen_n,id){continue;}if seen_n<seen.len(){seen[seen_n][..idn].copy_from_slice(id);seen_len[seen_n]=idn as u8;seen_n+=1;}
        // YouTube moves title fields around between renderer variants. Search a
        // generous local object window and do not drop the result just because
        // a title shape changed.
        let window_end=src.len().min(k.saturating_add(24*1024));let local=&src[k..window_end];let mut title=[0u8;224];let mut tn=0usize;
        for pat in [&b"\"title\":{\"runs\":[{\"text\":\""[..],&b"\"title\":{\"simpleText\":\""[..],&b"\"headline\":{\"simpleText\":\""[..]]{if let Some(t)=find_bytes_from(local,pat,0){tn=json_string_copy(local,t+pat.len(),&mut title);if tn>0{break;}}}
        let mut duration=[0u8;24];let mut dn=0usize;for pat in [&b"\"lengthText\":{\"simpleText\":\""[..],&b"\"lengthText\":{\"accessibility\":{\"accessibilityData\":{\"label\":\""[..]]{if let Some(t)=find_bytes_from(local,pat,0){dn=json_string_copy(local,t+pat.len(),&mut duration);if dn>0{break;}}}
        if add_youtube_result(d,box_node,id,&title[..tn],&duration[..dn]){*added+=1;}
    }
}
fn inject_youtube_raw_results(d:&mut Document,box_node:u16,src:&[u8],added:&mut usize,limit:usize){
    let needle=b"/watch?v=";let mut pos=0usize;let mut seen=[[0u8;16];32];let mut lens=[0u8;32];let mut sn=0usize;
    while *added<limit{let Some(k)=find_bytes_from(src,needle,pos)else{break;};let st=k+needle.len();pos=st;if st>=src.len(){break;}let mut e=st;while e<src.len()&&e-st<15&&(src[e].is_ascii_alphanumeric()||src[e]==b'-'||src[e]==b'_'){e+=1;}let id=&src[st..e];if !youtube_id_ok(id)||youtube_seen(&seen,&lens,sn,id){pos=e.max(pos+1);continue;}if sn<seen.len(){seen[sn][..id.len()].copy_from_slice(id);lens[sn]=id.len()as u8;sn+=1;}if add_youtube_result(d,box_node,id,b"",b""){*added+=1;}pos=e.max(pos+1);}
}
fn rfind_bytes_before(hay:&[u8],needle:&[u8],before:usize,window:usize)->Option<usize>{
    if needle.is_empty(){return None;}let end=before.min(hay.len());let start=end.saturating_sub(window);if end.saturating_sub(start)<needle.len(){return None;}
    let mut i=end-needle.len();loop{if &hay[i..i+needle.len()]==needle{return Some(i);}if i==start{break;}i-=1;}None
}
fn html_text_copy(raw:&[u8],out:&mut[u8])->usize{
    let mut i=0usize;let mut p=0usize;let mut tag=false;
    while i<raw.len()&&p<out.len(){let b=raw[i];if b==b'<'{tag=true;i+=1;continue;}if b==b'>'{tag=false;i+=1;continue;}if tag{i+=1;continue;}
        if b==b'&'{if let Some((c,n))=crate::html_entities::decode(&raw[i+1..]){let mut enc=[0u8;4];let e=c.encode_utf8(&mut enc).as_bytes();if p+e.len()>out.len(){break;}out[p..p+e.len()].copy_from_slice(e);p+=e.len();i+=n+1;continue;}}
        if b.is_ascii_whitespace(){if p>0&&out[p-1]!=b' '{out[p]=b' ';p+=1;}}else if b>=0x20{out[p]=b;p+=1;}i+=1;
    }
    while p>0&&out[p-1]==b' '{p-=1;}p
}
fn href_hash(v:&[u8])->u64{let mut h=0xcbf29ce484222325u64;for &b in v{h^=b as u64;h=h.wrapping_mul(0x100000001b3);}h}
fn append_compat_result(d:&mut Document,box_node:u16,href:&[u8],label:&[u8],kind:&[u8])->bool{
    let Some(row)=d.create_element_attrs(b"div",&[(&b"data-kosmos-result-row"[..],&b"1"[..])])else{return false;};
    let Some(link)=d.create_element_attrs(b"a",&[(&b"href"[..],href),(&b"data-kosmos-compat"[..],kind)])else{return false;};
    let Some(t)=d.create_text(label)else{return false;};let _=d.append_child(link,t);let _=d.append_child(row,link);let _=d.append_child(box_node,row);true
}
fn append_compat_result_with_thumb(d:&mut Document,box_node:u16,href:&[u8],label:&[u8],kind:&[u8],thumb:&[u8],alt:&[u8])->bool{
    let Some(row)=d.create_element_attrs(b"div",&[(&b"data-kosmos-result-row"[..],&b"1"[..]),(&b"data-kosmos-video-row"[..],&b"1"[..])])else{return false;};
    if let Some(img)=d.create_element_attrs(b"img",&[(&b"src"[..],thumb),(&b"alt"[..],alt),(&b"loading"[..],&b"lazy"[..])]){let _=d.append_child(row,img);}
    let Some(link)=d.create_element_attrs(b"a",&[(&b"href"[..],href),(&b"data-kosmos-compat"[..],kind)])else{return false;};
    let Some(t)=d.create_text(label)else{return false;};let _=d.append_child(link,t);let _=d.append_child(row,link);let _=d.append_child(box_node,row);true
}
fn hex_nibble(b:u8)->Option<u8>{match b{b'0'..=b'9'=>Some(b-b'0'),b'a'..=b'f'=>Some(b-b'a'+10),b'A'..=b'F'=>Some(b-b'A'+10),_=>None}}
fn google_unwrap_href(href:&[u8],out:&mut[u8;512])->Option<usize>{
    let redirect=href.starts_with(b"/url?")||href.starts_with(b"https://www.google.")&&href.windows(5).any(|w|w==b"/url?")||href.starts_with(b"https://google.")&&href.windows(5).any(|w|w==b"/url?");
    if redirect{
        let q=href.iter().position(|&b|b==b'?')?;let mut p=q+1;
        while p<href.len(){let mut e=p;while e<href.len()&&href[e]!=b'&'{e+=1;}let amp_entity=e+5<=href.len() && &href[e..e+5]==b"&amp;";let field=&href[p..e];if let Some(eq)=field.iter().position(|&b|b==b'='){let key=&field[..eq];if key==b"q"||key==b"url"{let val=&field[eq+1..];let mut i=0usize;let mut n=0usize;while i<val.len()&&n<out.len(){if val[i]==b'+'{out[n]=b' ';n+=1;i+=1;}else if val[i]==b'%'&&i+2<val.len(){if let(Some(a),Some(b))=(hex_nibble(val[i+1]),hex_nibble(val[i+2])){out[n]=(a<<4)|b;n+=1;i+=3;}else{out[n]=val[i];n+=1;i+=1;}}else{out[n]=val[i];n+=1;i+=1;}}if out[..n].starts_with(b"https://")||out[..n].starts_with(b"http://"){return Some(n);}}}if e>=href.len(){break;}p=e+if amp_entity{5}else{1};}
        return None;
    }
    let mut i=0usize;let mut n=0usize;while i<href.len()&&n<out.len(){if href[i..].starts_with(b"&amp;"){out[n]=b'&';n+=1;i+=5;}else{out[n]=href[i];n+=1;i+=1;}}if n==0{None}else{Some(n)}
}
fn google_href_allowed(href:&[u8])->bool{
    if !(href.starts_with(b"https://")||href.starts_with(b"http://")){return false;}
    let rest=if href.starts_with(b"https://"){&href[8..]}else{&href[7..]};
    let end=rest.iter().position(|&b|matches!(b,b'/'|b'?'|b'#')).unwrap_or(rest.len());
    let host=&rest[..end];
    if host.is_empty()||host.contains(&b'@')||host.iter().any(|b|b.is_ascii_whitespace()){return false;}
    !(host.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."))||host.windows(17).any(|w|w.eq_ignore_ascii_case(b"googleusercontent"))||host.windows(8).any(|w|w.eq_ignore_ascii_case(b"gstatic.")))
}
fn anchor_href_before(src:&[u8],h3:usize)->Option<&[u8]>{
    let a=rfind_bytes_before(src,b"<a",h3,8192)?;let gt=find_bytes_from(src,b">",a)?;if gt>h3{return None;}let tag=&src[a..gt];
    for needle in [&b"href=\""[..],&b"href='"[..]]{if let Some(p)=find_bytes_from(tag,needle,0){let start=p+needle.len();let quote=needle[5];let n=tag[start..].iter().position(|&b|b==quote)?;return Some(&tag[start..start+n]);}}
    None
}
fn next_href(src:&[u8],from:usize)->Option<(usize,usize)>{
    let d=find_bytes_from(src,b"href=\"",from).map(|p|(p,p+6,b'\"'));
    let q=find_bytes_from(src,b"href='",from).map(|p|(p,p+6,b'\''));
    let (_,start,quote)=match(d,q){(Some(a),Some(b))=>if a.0<=b.0{a}else{b},(Some(a),None)=>a,(None,Some(b))=>b,_=>return None};
    let len=src[start..].iter().position(|&b|b==quote)?;Some((start,start+len))
}
fn inject_google_raw_results(d:&mut Document,box_node:u16,src:&[u8],added:&mut usize,limit:usize){
    let mut seen=[0u64;48];let mut seen_n=0usize;let mut pos=0usize;
    // Prefer h3 titles and the anchor that owns each heading. Unwrap Google's
    // /url?q= redirects before exposing links to the browser navigation layer.
    while *added<limit{let Some(h3)=find_bytes_from(src,b"<h3",pos)else{break;};let Some(gt)=find_bytes_from(src,b">",h3)else{break;};let Some(end)=find_bytes_from(src,b"</h3>",gt+1)else{break;};pos=end+5;
        let mut label=[0u8;256];let ln=html_text_copy(&src[gt+1..end],&mut label);if ln<2{continue;}
        let Some(raw_href)=anchor_href_before(src,h3)else{continue;};let mut resolved=[0u8;512];let Some(hn)=google_unwrap_href(raw_href,&mut resolved)else{continue;};let href=&resolved[..hn];if !google_href_allowed(href){continue;}
        let hv=href_hash(href);if seen[..seen_n].contains(&hv){continue;}if seen_n<seen.len(){seen[seen_n]=hv;seen_n+=1;}
        if append_compat_result(d,box_node,href,&label[..ln],b"google-raw-result"){*added+=1;}
    }
    // Some consent/compact layouts omit h3; surface unique external anchors as fallback.
    let mut p=0usize;while *added<limit{let Some((hs,he))=next_href(src,p)else{break;};p=he+1;let raw_href=&src[hs..he];if raw_href.is_empty()||raw_href.len()>512{continue;}let mut resolved=[0u8;512];let Some(hn)=google_unwrap_href(raw_href,&mut resolved)else{continue;};let href=&resolved[..hn];if !google_href_allowed(href){continue;}let hv=href_hash(href);if seen[..seen_n].contains(&hv){continue;}if seen_n<seen.len(){seen[seen_n]=hv;seen_n+=1;}
        let mut label=[0u8;256];let ln=href.len().min(label.len());label[..ln].copy_from_slice(&href[..ln]);if append_compat_result(d,box_node,href,&label[..ln],b"google-raw-fallback"){*added+=1;}
    }
}
fn inject_google_jsonish_results(d:&mut Document,box_node:u16,src:&[u8],added:&mut usize,limit:usize){
    // Modern Google layouts sometimes keep result URLs in JSON/script payloads
    // instead of ordinary href attributes. Surface bounded external URLs as a
    // last resort so a successful search never looks like an empty page.
    let mut seen=[0u64;48];let mut seen_n=0usize;let mut pos=0usize;
    while *added<limit&&pos<src.len(){
        let direct=find_bytes_from(src,b"https://",pos).map(|p|(p,false));
        let escaped=find_bytes_from(src,b"https:\\/\\/",pos).map(|p|(p,true));
        let (start,esc)=match(direct,escaped){(Some(a),Some(b))=>if a.0<=b.0{a}else{b},(Some(a),None)=>a,(None,Some(b))=>b,_=>break};
        let mut out=[0u8;512];let mut n=0usize;let mut i=start;
        if esc{for &b in b"https://"{out[n]=b;n+=1;}i+=10;}else{i+=8;for &b in b"https://"{out[n]=b;n+=1;}}
        while i<src.len()&&n<out.len(){
            let b=src[i];if matches!(b,b'"'|b'\''|b'<'|b'>'|b' '|b'\n'|b'\r'|b'\t'){break;}
            if b==b'\\'&&i+1<src.len()&&src[i+1]==b'/'{out[n]=b'/';n+=1;i+=2;continue;}
            if b==b'\\'&&i+5<src.len()&&src[i+1]==b'u'{let code=&src[i+2..i+6];if code.eq_ignore_ascii_case(b"0026"){out[n]=b'&';n+=1;i+=6;continue;}if code.eq_ignore_ascii_case(b"003d"){out[n]=b'=';n+=1;i+=6;continue;}}
            if b==b'&'&&src[i..].starts_with(b"&amp;"){out[n]=b'&';n+=1;i+=5;continue;}
            out[n]=b;n+=1;i+=1;
        }
        pos=i.max(start+1);if n<12{continue;}let href=&out[..n];if !google_href_allowed(href){continue;}let hv=href_hash(href);if seen[..seen_n].contains(&hv){continue;}if seen_n<seen.len(){seen[seen_n]=hv;seen_n+=1;}
        let mut label=[0u8;256];let ln=href.len().min(label.len());label[..ln].copy_from_slice(&href[..ln]);if append_compat_result(d,box_node,href,&label[..ln],b"google-json-result"){*added+=1;}
    }
}

// Only expose the video preview control on actual YouTube watch/shorts pages.
fn youtube_watch_page()->bool{
    if compat_host()!=CompatHost::Youtube{return false;}
    let mut url=[0u8;256];
    let n=crate::browser::current_copy(&mut url).min(url.len());
    let u=&url[..n];
    u.windows(b"/watch?".len()).any(|w|w.eq_ignore_ascii_case(b"/watch?"))
        ||u.windows(b"/shorts/".len()).any(|w|w.eq_ignore_ascii_case(b"/shorts/"))
        ||u.windows(b"/live/".len()).any(|w|w.eq_ignore_ascii_case(b"/live/"))
}
fn inject_youtube_player_control(d:&mut Document){
    if !youtube_watch_page(){return;}let Some(v)=d.create_element_attrs(b"video",&[(&b"controls"[..],&b"controls"[..]),(&b"data-kosmos-youtube"[..],&b"1"[..]),(&b"aria-label"[..],&b"Play YouTube video / preview"[..])])else{return;};let _=d.prepend_child(0,v);
}
fn has_chatgpt_composer(d:&Document,src:&[u8])->bool{
    let mut i=1usize;while i<d.node_len{let n=i as u16;if d.nodes[i].kind==NodeKind::Element{let tag=dom::node_name(d,n,src);if tag.eq_ignore_ascii_case(b"textarea")||tag.eq_ignore_ascii_case(b"input")||tag.eq_ignore_ascii_case(b"div"){
        if attr_contains_ci(d,n,b"name",b"prompt",src)||attr_contains_ci(d,n,b"id",b"prompt",src)||attr_contains_ci(d,n,b"data-testid",b"composer",src)||attr_contains_ci(d,n,b"class",b"prosemirror",src)||attr_contains_ci(d,n,b"aria-label",b"message",src){return true;}
    }}i+=1;}false
}
fn compatibility_notice(d:&mut Document,message:&[u8]){if let Some(n)=d.create_element_attrs(b"p",&[(&b"data-kosmos-compat"[..],&b"diagnostic"[..])]){if let Some(t)=d.create_text(message){let _=d.append_child(n,t);}let _=d.prepend_child(0,n);}}
fn challenge_page(src:&[u8])->bool{[b"cf-chl-".as_slice(),b"/cdn-cgi/challenge-platform/",b"Just a moment...",b"httpservice/retry/enablejs"].iter().any(|needle|src.windows(needle.len()).any(|w|w==*needle))}
fn inject_chatgpt_form(d:&mut Document,src:&[u8]){
    // Prefer ChatGPT's real server-delivered composer. Only add the bounded
    // fallback when the current page did not expose one to the DOM parser.
    if challenge_page(src){compatibility_notice(d,b"ChatGPT requires browser features or a security check not supported by KosmOS. No challenge bypass attempted.");return;}if has_chatgpt_composer(d,src){return;}
    let original=d.node_len;
    let Some(form)=d.create_element_attrs(b"form",&[(&b"action"[..],&b"https://chatgpt.com/unauth-mweb/conversation"[..]),(&b"method"[..],&b"post"[..]),(&b"data-kosmos-compat"[..],&b"chatgpt-composer"[..])])else{return;};
    // Keep server-provided session/conversation fields if the page exposed
    // them outside the visible composer. These are normal form state, not a
    // security-challenge bypass.
    for wanted in [&b"conversationState"[..],&b"messageMetadata"[..],&b"oai-session-id"[..],&b"imageAttachments"[..],&b"pendingImageUploads"[..]]{
        let mut i=1usize;while i<original{let n=i as u16;if d.nodes[i].kind==NodeKind::Element&&dom::node_name(d,n,src).eq_ignore_ascii_case(b"input")&&dom::find_attr(d,n,b"name",src).map(|v|v.eq_ignore_ascii_case(wanted)).unwrap_or(false){
            let mut value_buf=[0u8;32*1024];
            let value_len={
                if let Some(value)=dom::find_attr(d,n,b"value",src){
                    let len=value.len().min(value_buf.len());
                    value_buf[..len].copy_from_slice(&value[..len]);
                    Some(len)
                }else{None}
            };
            if let Some(value_len)=value_len{
                let value=&value_buf[..value_len];
                if let Some(h)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"hidden"[..]),(&b"name"[..],wanted),(&b"value"[..],value)]){let _=d.append_child(form,h);}
            }
            break;
        }i+=1;}
    }
    let Some(input)=d.create_element_attrs(b"textarea",&[(&b"name"[..],&b"prompt"[..]),(&b"role"[..],&b"textbox"[..]),(&b"placeholder"[..],&b"Message ChatGPT"[..]),(&b"aria-label"[..],&b"Message ChatGPT"[..])])else{return;};
    let Some(button)=d.create_element_attrs(b"input",&[(&b"type"[..],&b"submit"[..]),(&b"value"[..],&b"Send"[..]),(&b"aria-label"[..],&b"Send message"[..])])else{return;};
    let _=d.append_child(form,input);let _=d.append_child(form,button);let _=d.prepend_child(0,form);
}
fn inject_result_projection(d:&mut Document,host:CompatHost,src:&[u8]){
    if !matches!(host,CompatHost::Youtube|CompatHost::Google){return;}
    if host==CompatHost::Google&&challenge_page(src){COMPAT_RESULTS.store(0,Ordering::Relaxed);compatibility_notice(d,crate::shell::ui_translate("Google lieferte eine JavaScript- oder Verifizierungsseite. Dieser Ablauf wird noch nicht unterstuetzt.","Google returned a JavaScript or verification page. KosmOS cannot complete that flow yet.").as_bytes());return;}
    let original=d.node_len;
    let Some(box_node)=d.create_element_attrs(b"div",&[(&b"data-kosmos-compat"[..],&b"results"[..])])else{return;};let mut added=0usize;let limit=if host==CompatHost::Google{40}else{24};
    if host==CompatHost::Youtube{inject_youtube_json_results(d,box_node,src,&mut added,limit);if added<limit{inject_youtube_raw_results(d,box_node,src,&mut added,limit);}}
    if host==CompatHost::Google{inject_google_raw_results(d,box_node,src,&mut added,limit);if added<limit{inject_google_jsonish_results(d,box_node,src,&mut added,limit);}}
    let mut i=1usize;while i<original&&added<limit{let n=i as u16;let mut href=[0u8;512];let mut hn=0usize;let mut label=[0u8;256];let mut ln=0usize;
        if d.nodes[i].kind==NodeKind::Element&&dom::node_name(d,n,src).eq_ignore_ascii_case(b"a"){if let Some(h)=dom::find_attr(d,n,b"href",src){if host==CompatHost::Google{if let Some(nh)=google_unwrap_href(h,&mut href){if google_href_allowed(&href[..nh]){hn=nh;ln=compat_link_text(d,n,src,&mut label);}}}else if projection_href_ok(host,h){hn=h.len().min(href.len());href[..hn].copy_from_slice(&h[..hn]);ln=compat_link_text(d,n,src,&mut label);}}}
        if hn>0&&ln>1&&append_compat_result(d,box_node,&href[..hn],&label[..ln],b"result"){added+=1;}
        i+=1;
    }
    COMPAT_RESULTS.store(added,Ordering::Relaxed);
    if added>0{let _=d.prepend_child(0,box_node);}else if host==CompatHost::Google{
        if src.windows(b"consent.google".len()).any(|w|w.eq_ignore_ascii_case(b"consent.google")){compatibility_notice(d,crate::shell::ui_translate("Google lieferte eine Zustimmungsseite. Zuerst das sichtbare Formular ausfuellen.","Google returned a consent page. Complete the visible consent form first.").as_bytes());}
        else if src.windows(7).any(|w|w.eq_ignore_ascii_case(b"/search")){compatibility_notice(d,crate::shell::ui_translate("Keine externen Suchergebnisse im HTML. RAW/SRC zur Diagnose verwenden.","No external search results found in this HTML. Use RAW/SRC for diagnostics.").as_bytes());}
    }
}
fn add_media_button(d:&mut Document,video:u16,action:&[u8],label:&[u8]){
    let Some(button)=d.create_element_attrs(b"button",&[(&b"type"[..],&b"button"[..]),(&b"data-kosmos-media-action"[..],action),(&b"aria-label"[..],label)])else{return;};
    if let Some(text)=d.create_text(label){let _=d.append_child(button,text);}let _=d.append_child(video,button);
}
fn inject_video_controls(d:&mut Document,src:&[u8]){
    let original=d.node_len;let mut i=1usize;while i<original{let n=i as u16;if d.nodes[i].kind==NodeKind::Element&&dom::node_name(d,n,src).eq_ignore_ascii_case(b"video")&&dom::find_attr(d,n,b"controls",src).is_some(){
        add_media_button(d,n,b"toggle",b"PLAY / PAUSE");
        add_media_button(d,n,b"seek-back",b"-10s");
        add_media_button(d,n,b"seek-forward",b"+10s");
        add_media_button(d,n,b"fullscreen",b"FULLSCREEN");
    }i+=1;}
}
fn inject_compat_controls(d:&mut Document,src:&[u8]){let h=compat_host();if matches!(h,CompatHost::Youtube|CompatHost::Google){inject_result_projection(d,h,src);inject_search_form(d,h,src);}if h==CompatHost::Youtube{inject_youtube_player_control(d);}if h==CompatHost::Chatgpt{inject_chatgpt_form(d,src);}inject_video_controls(d,src);}
fn text_children(n:u16,d:&Document,src:&[u8],o:&mut Render){
    let mut c=d.nodes[n as usize].first_child;
    while c!=NONE{
        let x=d.nodes[c as usize];
        if x.kind==NodeKind::Text{text_render(dom::text(d,c,src),o);}else if x.kind==NodeKind::Element{text_children(c,d,src,o);}
        c=x.next_sibling;
    }
}
fn attr_present(d:&Document,n:u16,name:&[u8],src:&[u8])->bool{dom::find_attr(d,n,name,src).is_some()}
fn render_select(n:u16,d:&Document,src:&[u8],o:&mut Render){
    if crate::browser_forms::is_focused(n){bytes(o,b">>");}
    bytes(o,b"[");
    let mut chosen=NONE;let mut first=NONE;let mut runtime=[0u8;320];let runtime_len=crate::browser_forms::value_copy(d,n,src,&mut runtime);
    let mut c=d.nodes[n as usize].first_child;
    while c!=NONE{
        let x=d.nodes[c as usize];
        if x.kind==NodeKind::Element&&dom::node_name(d,c,src).eq_ignore_ascii_case(b"option"){
            if first==NONE{first=c;}
            let val=dom::find_attr(d,c,b"value",src).or_else(||{let t=d.nodes[c as usize].first_child;if t!=NONE&&d.nodes[t as usize].kind==NodeKind::Text{Some(dom::text(d,t,src))}else{None}}).unwrap_or(b"");
            if runtime_len>0&&val==&runtime[..runtime_len]{chosen=c;break;}
            if runtime_len==0&&attr_present(d,c,b"selected",src){chosen=c;break;}
        }
        c=x.next_sibling;
    }
    if chosen==NONE{chosen=first;}if chosen!=NONE{text_children(chosen,d,src,o);}else{bytes(o,b"select");}bytes(o,b" v] ");
}
fn render_input(n:u16,d:&Document,src:&[u8],o:&mut Render){
    if crate::browser_forms::is_focused(n){bytes(o,b">>");}
    let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"text");
    if ty.eq_ignore_ascii_case(b"checkbox"){
        let checked=crate::dom_runtime::checked(n).unwrap_or(attr_present(d,n,b"checked",src));bytes(o,if checked{b"[x] "}else{b"[ ] "});return;
    }
    if ty.eq_ignore_ascii_case(b"radio"){
        let checked=crate::dom_runtime::checked(n).unwrap_or(attr_present(d,n,b"checked",src));bytes(o,if checked{b"(x) "}else{b"( ) "});return;
    }
    if ty.eq_ignore_ascii_case(b"submit")||ty.eq_ignore_ascii_case(b"button")||ty.eq_ignore_ascii_case(b"reset"){
        bytes(o,b"<");if let Some(v)=dom::find_attr(d,n,b"value",src){text_render(v,o)}else{bytes(o,b"button")}bytes(o,b"> ");return;
    }
    bytes(o,b"[");let mut value=[0u8;320];let vn=crate::browser_forms::value_copy(d,n,src,&mut value);
    if ty.eq_ignore_ascii_case(b"password"){for _ in 0..vn.min(32){put(o,b'*');}}
    else if vn>0{text_render(&value[..vn],o)}else if let Some(p)=dom::find_attr(d,n,b"placeholder",src){text_render(p,o)}else{bytes(o,b"input")}
    bytes(o,b"] ");
}
fn render_node(n:u16,d:&Document,src:&[u8],o:&mut Render){
    let x=d.nodes[n as usize];
    match x.kind{
        NodeKind::Document=>{},
        NodeKind::Text=>{text_render(dom::text(d,n,src),o);return;},
        NodeKind::Element=>{
            let name=dom::node_name(d,n,src);if element_hidden(n,d,src){return;}
            if block(name){nl(o);}if name.eq_ignore_ascii_case(b"br")||name.eq_ignore_ascii_case(b"hr"){nl(o);}
            if name.eq_ignore_ascii_case(b"li"){bytes(o,b"* ");}
            if name.eq_ignore_ascii_case(b"a")&&crate::browser_forms::is_focused(n){bytes(o,b">> ");}
            if name.eq_ignore_ascii_case(b"input"){let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"text");if ty.eq_ignore_ascii_case(b"hidden"){return;}render_input(n,d,src,o);return;}
            if name.eq_ignore_ascii_case(b"textarea"){if crate::browser_forms::is_focused(n){bytes(o,b">>");}bytes(o,b"[");let mut v=[0u8;320];let vn=crate::browser_forms::value_copy(d,n,src,&mut v);if vn>0{text_render(&v[..vn],o);}else{text_children(n,d,src,o);}bytes(o,b"] ");return;}
            if name.eq_ignore_ascii_case(b"select"){render_select(n,d,src,o);return;}
            if name.eq_ignore_ascii_case(b"button"){if crate::browser_forms::is_focused(n){bytes(o,b">> ");}bytes(o,b"<");text_children(n,d,src,o);bytes(o,b">");nl(o);return;}
            if name.eq_ignore_ascii_case(b"img"){if let Some(a)=dom::find_attr(d,n,b"alt",src){bytes(o,b"[");text_render(a,o);bytes(o,b"] ");}}
        }
    }
    let mut c=x.first_child;while c!=NONE{render_node(c,d,src,o);c=d.nodes[c as usize].next_sibling;}
    if x.kind==NodeKind::Element{let name=dom::node_name(d,n,src);if name.eq_ignore_ascii_case(b"a"){if let Some(h)=dom::find_attr(d,n,b"href",src){bytes(o,b" <");text_render(h,o);bytes(o,b">");}}if block(name){nl(o);}}
}


struct LineBuf{buf:[u8;VISUAL_TEXT_CAP],len:usize,hits:[u16;VISUAL_TEXT_CAP],control:u16}
impl LineBuf{fn new()->Self{Self{buf:[0;VISUAL_TEXT_CAP],len:0,hits:[NONE;VISUAL_TEXT_CAP],control:NONE}}}
fn lput(o:&mut LineBuf,b:u8){if o.len<o.buf.len(){o.buf[o.len]=b;o.hits[o.len]=o.control;o.len+=1;}}
fn lbytes(o:&mut LineBuf,s:&[u8]){for &b in s{lput(o,b)}}
fn lsp(o:&mut LineBuf){if o.len>0&&o.buf[o.len-1]!=b' '{lput(o,b' ')}}
fn ltext(raw:&[u8],o:&mut LineBuf){let mut i=0;while i<raw.len(){if raw[i]==b'&'{if let Some((c,n))=crate::html_entities::decode(&raw[i+1..]){let mut b=[0;4];lbytes(o,c.encode_utf8(&mut b).as_bytes());i+=n+1;continue;}}if raw[i].is_ascii_whitespace(){lsp(o);i+=1;}else if let Some(c)=crate::text::decode_next(raw,i){let mut b=[0;4];lbytes(o,c.ch.encode_utf8(&mut b).as_bytes());i+=c.byte_len;}else{i+=1;}}}
fn default_color()->[u8;3]{if crate::fluent::DARK.load(Ordering::Relaxed){[235,238,244]}else{[24,28,34]}}
fn hex(b:u8)->Option<u8>{match b{b'0'..=b'9'=>Some(b-b'0'),b'a'..=b'f'=>Some(b-b'a'+10),b'A'..=b'F'=>Some(b-b'A'+10),_=>None}}
fn css_color(v:&[u8],fallback:[u8;3])->[u8;3]{
    let mut a=0usize;let mut e=v.len();while a<e&&v[a].is_ascii_whitespace(){a+=1;}while e>a&&v[e-1].is_ascii_whitespace(){e-=1;}let x=&v[a..e];
    if x.len()==4&&x[0]==b'#'{if let(Some(r),Some(g),Some(b))=(hex(x[1]),hex(x[2]),hex(x[3])){return[r*17,g*17,b*17];}}
    if x.len()==7&&x[0]==b'#'{if let(Some(r1),Some(r2),Some(g1),Some(g2),Some(b1),Some(b2))=(hex(x[1]),hex(x[2]),hex(x[3]),hex(x[4]),hex(x[5]),hex(x[6])){return[(r1<<4)|r2,(g1<<4)|g2,(b1<<4)|b2];}}
    if x.len()>5&&(x[..4].eq_ignore_ascii_case(b"rgb(")||x[..5].eq_ignore_ascii_case(b"rgba(")){let mut n=[0u8;3];let mut i=if x[3]==b'(' {4} else {5};let mut part=0usize;while i<x.len()&&part<3{while i<x.len()&&(x[i].is_ascii_whitespace()||x[i]==b','){i+=1;}let mut q=0u16;let mut any=false;while i<x.len()&&x[i].is_ascii_digit(){q=q.saturating_mul(10).saturating_add((x[i]-b'0')as u16);i+=1;any=true;}if !any{break;}n[part]=q.min(255)as u8;part+=1;while i<x.len()&&x[i]!=b','{i+=1;}}if part==3{return n;}}
    if x.eq_ignore_ascii_case(b"red"){[198,40,40]}else if x.eq_ignore_ascii_case(b"green"){[33,135,57]}else if x.eq_ignore_ascii_case(b"blue"){[23,105,170]}else if x.eq_ignore_ascii_case(b"purple"){[123,63,178]}else if x.eq_ignore_ascii_case(b"orange"){[224,126,32]}else if x.eq_ignore_ascii_case(b"yellow"){[210,170,22]}else if x.eq_ignore_ascii_case(b"cyan"){[27,165,181]}else if x.eq_ignore_ascii_case(b"black"){[0,0,0]}else if x.eq_ignore_ascii_case(b"white"){[255,255,255]}else if x.eq_ignore_ascii_case(b"gray")||x.eq_ignore_ascii_case(b"grey"){[110,116,124]}else{fallback}
}
fn node_color(n:u16,d:&Document,src:&[u8])->[u8;3]{let base=default_color();let mut b=[0u8;64];let q=crate::css::property_copy(n,d,src,crate::css::Prop::Color,&mut b);if q>0{css_color(&b[..q],base)}else if dom::node_name(d,n,src).eq_ignore_ascii_case(b"a"){[23,105,170]}else{base}}
fn parse_px(v:&[u8])->usize{let mut n=0usize;let mut any=false;for &b in v{if b.is_ascii_digit(){any=true;n=n.saturating_mul(10).saturating_add((b-b'0')as usize);}else if any{break;}}n}
fn node_scale(n:u16,d:&Document,src:&[u8])->u8{
    let name=dom::node_name(d,n,src);let mut scale=if name.eq_ignore_ascii_case(b"h1"){2}else if name.eq_ignore_ascii_case(b"h2"){2}else{1};
    let mut b=[0u8;32];let q=crate::css::property_copy(n,d,src,crate::css::Prop::FontSize,&mut b);if q>0{let px=parse_px(&b[..q]);scale=if px>=44{3}else if px>=24{2}else{1};}scale
}
fn node_style(n:u16,d:&Document,src:&[u8])->u8{
    let mut style=0u8;let name=dom::node_name(d,n,src);if name.eq_ignore_ascii_case(b"i")||name.eq_ignore_ascii_case(b"em"){style|=1;}if name.eq_ignore_ascii_case(b"u"){style|=2;}if name.eq_ignore_ascii_case(b"s")||name.eq_ignore_ascii_case(b"del"){style|=4;}if name.eq_ignore_ascii_case(b"b")||name.eq_ignore_ascii_case(b"strong"){style|=8;}let mut b=[0u8;96];let q=crate::css::property_copy(n,d,src,crate::css::Prop::FontStyle,&mut b);if q>0&&b[..q].trim_ascii().eq_ignore_ascii_case(b"italic"){style|=1;}
    let q=crate::css::property_copy(n,d,src,crate::css::Prop::TextDecoration,&mut b);if q>0{let v=b[..q].trim_ascii();if v.windows(9).any(|x|x.eq_ignore_ascii_case(b"underline")){style|=2;}if v.windows(11).any(|x|x.eq_ignore_ascii_case(b"line-through")){style|=4;}}
    let q=crate::css::property_copy(n,d,src,crate::css::Prop::FontWeight,&mut b);if q>0&&(b[..q].eq_ignore_ascii_case(b"bold")||parse_px(&b[..q])>=600){style|=8;}style
}
fn control_label<'a>(n:u16,d:&'a Document,src:&'a[u8])->Option<&'a[u8]>{
    for key in [&b"aria-label"[..],&b"title"[..],&b"value"[..],&b"data-placeholder"[..],&b"placeholder"[..],&b"data-testid"[..]]{
        if let Some(v)=dom::find_attr(d,n,key,src){if !v.is_empty(){return Some(v);}}
    }None
}
fn line_control(n:u16,d:&Document,src:&[u8],o:&mut LineBuf)->bool{
    let name=dom::node_name(d,n,src);let Some(kind)=crate::browser_forms::kind_for(name,d,n,src)else{return false;};
    if crate::browser_forms::is_focused(n) && !matches!(kind,crate::browser_forms::ControlKind::Button|crate::browser_forms::ControlKind::Video){lbytes(o,b">> ");}
    match kind{
        crate::browser_forms::ControlKind::Checkbox=>{let c=crate::dom_runtime::checked(n).unwrap_or(dom::find_attr(d,n,b"checked",src).is_some());lbytes(o,if c{b"[x]"}else{b"[ ]"});true},
        crate::browser_forms::ControlKind::Radio=>{let c=crate::dom_runtime::checked(n).unwrap_or(dom::find_attr(d,n,b"checked",src).is_some());lbytes(o,if c{b"(x)"}else{b"( )"});true},
        crate::browser_forms::ControlKind::Input|crate::browser_forms::ControlKind::TextArea|crate::browser_forms::ControlKind::Editable=>{
            let main=dom::find_attr(d,n,b"aria-label",src).map(|v|v.windows(7).any(|w|w.eq_ignore_ascii_case(b"message"))||v.windows(6).any(|w|w.eq_ignore_ascii_case(b"prompt"))).unwrap_or(false)
                ||dom::find_attr(d,n,b"id",src).map(|v|v.windows(6).any(|w|w.eq_ignore_ascii_case(b"prompt"))||v.windows(7).any(|w|w.eq_ignore_ascii_case(b"message"))).unwrap_or(false)
                ||dom::find_attr(d,n,b"data-testid",src).map(|v|v.windows(6).any(|w|w.eq_ignore_ascii_case(b"prompt"))||v.windows(8).any(|w|w.eq_ignore_ascii_case(b"composer"))).unwrap_or(false)
                ||dom::find_attr(d,n,b"class",src).map(|v|v.windows(10).any(|w|w.eq_ignore_ascii_case(b"prosemirror"))).unwrap_or(false)
                ||dom::find_attr(d,n,b"data-placeholder",src).map(|v|v.windows(7).any(|w|w.eq_ignore_ascii_case(b"chatgpt"))||v.windows(7).any(|w|w.eq_ignore_ascii_case(b"message"))).unwrap_or(false);
            if main{lbytes(o,b"[MAIN INPUT: ");}else{lbytes(o,b"[");}
            let mut v=[0u8;512];let vn=crate::browser_forms::value_copy(d,n,src,&mut v);
            let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"text");
            if ty.eq_ignore_ascii_case(b"password"){for _ in 0..vn.min(48){lput(o,b'*');}}
            else if vn>0{ltext(&v[..vn],o);}else if let Some(ph)=control_label(n,d,src){ltext(ph,o);}else{lbytes(o,b"text input");}
            lbytes(o,b"]");true
        },
        crate::browser_forms::ControlKind::File=>{lbytes(o,b"[FILE: ");let mut v=[0u8;256];let n=crate::browser_forms::value_copy(d,n,src,&mut v);if n>0{ltext(&v[..n],o);}else{lbytes(o,b"choose file");}lbytes(o,b"]");true},
        crate::browser_forms::ControlKind::Video=>{lbytes(o,b"[VIDEO]");true},
        crate::browser_forms::ControlKind::Select=>{lbytes(o,b"[");let mut v=[0u8;512];let vn=crate::browser_forms::value_copy(d,n,src,&mut v);if vn>0{ltext(&v[..vn],o);}else{lbytes(o,b"select");}lbytes(o,b" v]");true},
        crate::browser_forms::ControlKind::Button=>{
            lbytes(o,b"<");let before=o.len;line_text_children(n,d,src,o);if o.len==before{if let Some(label)=control_label(n,d,src){ltext(label,o);}else if compat_host()==CompatHost::Chatgpt&&dom::find_attr(d,n,b"type",src).map(|v|v.eq_ignore_ascii_case(b"submit")).unwrap_or(true){lbytes(o,b"Send message");}else{lbytes(o,b"button");}}lbytes(o,b">");true
        },
        crate::browser_forms::ControlKind::Link=>{line_text_children(n,d,src,o);if o.len==0{if let Some(label)=control_label(n,d,src){ltext(label,o);}}true}
    }
}
fn line_text_children(n:u16,d:&Document,src:&[u8],o:&mut LineBuf){
    let mut c=d.nodes[n as usize].first_child;
    while c!=NONE{
        let x=d.nodes[c as usize];
        if x.kind==NodeKind::Text{ltext(dom::text(d,c,src),o);}else if x.kind==NodeKind::Element{line_text_children(c,d,src,o);}
        c=x.next_sibling;
    }
}
fn collect_text(n:u16,d:&Document,src:&[u8],o:&mut LineBuf){let x=d.nodes[n as usize];match x.kind{NodeKind::Text=>ltext(dom::text(d,n,src),o),NodeKind::Element=>{if element_hidden(n,d,src){return;}o.control=n;if line_control(n,d,src,o){o.control=NONE;return;}o.control=NONE;let mut c=x.first_child;while c!=NONE{collect_text(c,d,src,o);c=d.nodes[c as usize].next_sibling;}},NodeKind::Document=>{let mut c=x.first_child;while c!=NONE{collect_text(c,d,src,o);c=d.nodes[c as usize].next_sibling;}}}}
fn line_element(name:&[u8])->bool{name.eq_ignore_ascii_case(b"h1")||name.eq_ignore_ascii_case(b"h2")||name.eq_ignore_ascii_case(b"h3")||name.eq_ignore_ascii_case(b"h4")||name.eq_ignore_ascii_case(b"h5")||name.eq_ignore_ascii_case(b"h6")||name.eq_ignore_ascii_case(b"p")||name.eq_ignore_ascii_case(b"li")||name.eq_ignore_ascii_case(b"label")||name.eq_ignore_ascii_case(b"button")||name.eq_ignore_ascii_case(b"input")||name.eq_ignore_ascii_case(b"textarea")||name.eq_ignore_ascii_case(b"select")||name.eq_ignore_ascii_case(b"a")||name.eq_ignore_ascii_case(b"video")}
fn emit_visual(n:u16,d:&Document,src:&[u8]){let mut b=LineBuf::new();collect_text(n,d,src,&mut b);while b.len>0&&b.buf[b.len-1]==b' '{b.len-=1;}if b.len==0{return;}let mut v=VISUAL.lock();if v.len>=VISUAL_CAP{v.truncated=true;return;}let i=v.len;v.lines[i]=VisualLine::empty();let q=b.len.min(VISUAL_TEXT_CAP);v.lines[i].buf[..q].copy_from_slice(&b.buf[..q]);v.lines[i].hits[..q].copy_from_slice(&b.hits[..q]);v.lines[i].len=q as u16;v.lines[i].scale=node_scale(n,d,src);v.lines[i].color=node_color(n,d,src);v.lines[i].style=node_style(n,d,src);if crate::browser_forms::kind_for(dom::node_name(d,n,src),d,n,src).is_some(){v.lines[i].node=n;}v.len+=1;}
fn emit_image_visual(n:u16,d:&Document,src:&[u8])->bool{if let Some((w,h,true))=crate::browser_images::info(n){let mut v=VISUAL.lock();if v.len>=VISUAL_CAP{v.truncated=true;return true;}let i=v.len;v.lines[i]=VisualLine::empty();v.lines[i].kind=1;v.lines[i].node=n;v.lines[i].width=w.min(u16::MAX as usize)as u16;v.lines[i].height=h.min(u16::MAX as usize)as u16;v.len+=1;return true;}if let Some(alt)=dom::find_attr(d,n,b"alt",src){let mut b=LineBuf::new();b.control=n;lbytes(&mut b,b"[image: ");ltext(alt,&mut b);lbytes(&mut b,b"]");b.control=NONE;if b.len>0{let mut v=VISUAL.lock();if v.len<VISUAL_CAP{let i=v.len;v.lines[i]=VisualLine::empty();let q=b.len.min(VISUAL_TEXT_CAP);v.lines[i].buf[..q].copy_from_slice(&b.buf[..q]);v.lines[i].hits[..q].copy_from_slice(&b.hits[..q]);v.lines[i].len=q as u16;v.lines[i].color=default_color();v.len+=1;}else{v.truncated=true;}}return true;}false}
fn build_visual_node(n:u16,d:&Document,src:&[u8]){let x=d.nodes[n as usize];match x.kind{NodeKind::Document=>{let mut c=x.first_child;while c!=NONE{build_visual_node(c,d,src);c=d.nodes[c as usize].next_sibling;}},NodeKind::Text=>{let mut b=LineBuf::new();ltext(dom::text(d,n,src),&mut b);while b.len>0&&b.buf[b.len-1]==b' '{b.len-=1;}if b.len>0{let mut v=VISUAL.lock();if v.len<VISUAL_CAP{let i=v.len;v.lines[i]=VisualLine::empty();let q=b.len.min(VISUAL_TEXT_CAP);v.lines[i].buf[..q].copy_from_slice(&b.buf[..q]);v.lines[i].len=q as u16;v.lines[i].scale=1;v.lines[i].color=default_color();v.len+=1;}else{v.truncated=true;}}},NodeKind::Element=>{let name=dom::node_name(d,n,src);if element_hidden(n,d,src){return;}if name.eq_ignore_ascii_case(b"img")&&emit_image_visual(n,d,src){return;}if name.eq_ignore_ascii_case(b"video"){
            emit_visual(n,d,src);let mut c=x.first_child;while c!=NONE{if d.nodes[c as usize].kind==NodeKind::Element&&dom::find_attr(d,c,b"data-kosmos-media-action",src).is_some(){build_visual_node(c,d,src);}c=d.nodes[c as usize].next_sibling;}return;
        }if crate::browser_forms::kind_for(name,d,n,src).is_some()||line_element(name){emit_visual(n,d,src);return;}let mut c=x.first_child;while c!=NONE{build_visual_node(c,d,src);c=d.nodes[c as usize].next_sibling;}}}}
fn compat_href_interesting(host:CompatHost,href:&[u8])->bool{
    match host{
        CompatHost::Youtube=>href.starts_with(b"/watch")||href.starts_with(b"/shorts/")||href.windows(8).any(|w|w.eq_ignore_ascii_case(b"youtu.be/")),
        CompatHost::Google=>href.starts_with(b"/url?")||href.starts_with(b"https://")||href.starts_with(b"http://"),
        _=>false,
    }
}
fn emit_compat_link(n:u16,d:&Document,src:&[u8])->bool{
    let mut b=LineBuf::new();b.control=n;line_text_children(n,d,src,&mut b);
    if b.len==0{if let Some(label)=control_label(n,d,src){ltext(label,&mut b);}}
    while b.len>0&&b.buf[b.len-1]==b' '{b.len-=1;}if b.len<2{return false;}
    let mut v=VISUAL.lock();if v.len>=VISUAL_CAP{v.truncated=true;return false;}let i=v.len;v.lines[i]=VisualLine::empty();
    let q=b.len.min(VISUAL_TEXT_CAP);v.lines[i].buf[..q].copy_from_slice(&b.buf[..q]);v.lines[i].hits[..q].copy_from_slice(&b.hits[..q]);v.lines[i].len=q as u16;v.lines[i].node=n;v.lines[i].color=[23,105,170];v.len+=1;true
}
fn append_host_projection(d:&Document,src:&[u8]){
    let host=compat_host();if !matches!(host,CompatHost::Youtube|CompatHost::Google){return;}
    let before=VISUAL.lock().len;if before>=48{return;}let mut added=0usize;let max_add=if host==CompatHost::Google{32}else{24};
    let mut i=1usize;while i<d.node_len&&added<max_add{let n=i as u16;if d.nodes[i].kind==NodeKind::Element&&dom::node_name(d,n,src).eq_ignore_ascii_case(b"a"){
        if let Some(href)=dom::find_attr(d,n,b"href",src){if compat_href_interesting(host,href){
            if host!=CompatHost::Google||!(href.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."))&& !href.starts_with(b"/url?")){if emit_compat_link(n,d,src){added+=1;}}
        }}
    }i+=1;}
}
fn rebuild_visual(d:&Document,src:&[u8]){
    // Google/YouTube already use a server-side compatibility projection. Do
    // not first traverse/render the whole modern page and then traverse it a
    // second time with CSS visibility bypassed: that doubled work and caused
    // noticeable UI/input suppression on the single-core FUTRO.
    if force_compat_host(){
        COMPAT_VISUAL.store(true,Ordering::Relaxed);{let mut v=VISUAL.lock();v.len=0;v.truncated=false;}
        if crate::browser_images::info(0).map(|x|x.2).unwrap_or(false){let _=emit_image_visual(0,d,src);}
        build_visual_node(0,d,src);COMPAT_VISUAL.store(false,Ordering::Relaxed);return;
    }
    COMPAT_VISUAL.store(false,Ordering::Relaxed);{let mut v=VISUAL.lock();v.len=0;v.truncated=false;}
    if crate::browser_images::info(0).map(|x|x.2).unwrap_or(false){let _=emit_image_visual(0,d,src);}
    build_visual_node(0,d,src);
    let sparse={VISUAL.lock().len<2};
    if sparse&&crate::browser_forms::count()>0{
        COMPAT_VISUAL.store(true,Ordering::Relaxed);{let mut v=VISUAL.lock();v.len=0;v.truncated=false;}
        if crate::browser_images::info(0).map(|x|x.2).unwrap_or(false){let _=emit_image_visual(0,d,src);}
        build_visual_node(0,d,src);COMPAT_VISUAL.store(false,Ordering::Relaxed);
    }
}

pub fn visual_len()->usize{VISUAL.lock().len}
pub fn visual_copy(index:usize,out:&mut[u8])->Option<(usize,u8,[u8;3],u8)>{let v=VISUAL.lock();if index>=v.len{return None;}let l=v.lines[index];let n=(l.len as usize).min(out.len());out[..n].copy_from_slice(&l.buf[..n]);Some((n,l.scale,l.color,l.style))}
pub fn visual_image(index:usize)->Option<(u16,usize,usize)>{let v=VISUAL.lock();if index>=v.len{return None;}let l=v.lines[index];if l.kind==1&&l.node!=NONE{Some((l.node,l.width as usize,l.height as usize))}else{None}}

fn render_existing_inner(src:&[u8],d:&Document){
    crate::browser_forms::build(d,src);
    rebuild_visual(d,src);
    let mut r=RENDER.lock();r.len=0;render_node(0,d,src,&mut r);while r.len>0&&matches!(r.buf[r.len-1],b' '|b'\n'){r.len-=1;}
    let mut prompt=[0u8;256];let pn=crate::kosmjs::pending_prompt_copy(&mut prompt);
    if pn>0{nl(&mut r);bytes(&mut r,b"[input] ");text_render(&prompt[..pn],&mut r);nl(&mut r);}
}

pub fn parse_and_render(src:&[u8])->EngineStats{
    COMPAT_RESULTS.store(0,Ordering::Relaxed);
    crate::dom_runtime::reset();crate::browser_forms::reset();crate::kosmjs::clear_dialogs();
    let mut d=dom::lock();let ps=crate::html_parser::parse(src,&mut d);let host=compat_host();
    // Google and YouTube are rendered through KosmOS' compact compatibility
    // projection. Parsing thousands of modern site CSS declarations only to
    // bypass them in that projection wasted a large amount of single-core CPU.
    if matches!(host,CompatHost::Google|CompatHost::Youtube){crate::css::reset();}else{crate::css::parse_from_dom(src,&d);}
    let js=if matches!(host,CompatHost::Google|CompatHost::Youtube){0}else{crate::kosmjs::execute_inline_scripts(src,&mut d)};inject_compat_controls(&mut d,src);crate::browser_images::prepare(&d,src);render_existing_inner(src,&d);
    let(cs,cd,ct)=crate::css::stats();let s=EngineStats{nodes:ps.nodes,attrs:ps.attrs,css_rules:cs,css_decls:cd,scripts:ps.scripts,js_executed:js,truncated:ps.truncated||ct};*STATS.lock()=s;s
}
/// Re-render the already parsed/mutated DOM after input or an event handler.
/// The immutable HTTP body remains the source for source-backed nodes.
pub fn rerender_existing(src:&[u8],d:&Document){render_existing_inner(src,d);}
pub fn rendered_len()->usize{RENDER.lock().len}
pub fn rendered_copy(offset:usize,out:&mut[u8])->usize{let r=RENDER.lock();if offset>=r.len{return 0;}let n=(r.len-offset).min(out.len());out[..n].copy_from_slice(&r.buf[offset..offset+n]);n}
pub fn stats()->EngineStats{*STATS.lock()}

pub fn visual_hit(line:usize,column:usize)->Option<u16>{let v=VISUAL.lock();if line>=v.len{return None;}let l=v.lines[line];if column<l.len as usize{let n=l.hits[column];if n!=NONE{return Some(n);}}if l.node!=NONE{Some(l.node)}else{None}}
pub fn visual_control(line:usize)->Option<u16>{let v=VISUAL.lock();if line>=v.len{return None;}let n=v.lines[line].node;if n==NONE{None}else{Some(n)}}

#[cfg(test)] mod interaction_tests {
 use super::*;
 #[test] fn visual_controls_keep_exact_dom_targets_and_execute_js(){
  let src=br#"<p>label <input id="name" value="KosmOS"><button onclick="alert('clicked')">Run</button></p>"#;
  parse_and_render(src);
  let v=VISUAL.lock();let line=v.lines[0];drop(v);
  let mut targets=std::vec::Vec::new();for col in 0..line.len as usize{if let Some(n)=visual_hit(0,col){if !targets.contains(&n){targets.push(n);}}}
  assert_eq!(targets.len(),2);assert_eq!(visual_hit(0,0),None);
  assert!(matches!(crate::browser_forms::focus_node(targets[0]),Some(crate::browser_forms::ControlKind::Input)));
  {let d=dom::lock();assert!(crate::browser_forms::type_char(&d,src,'!'));let mut v=[0;32];let n=crate::browser_forms::value_copy(&d,targets[0],src,&mut v);assert_eq!(&v[..n],b"KosmOS!");}
  crate::browser_forms::focus_node(targets[1]);let mut d=dom::lock();let a=crate::browser_forms::activate(&d,src);
  assert!(a.kind==crate::browser_forms::ActionKind::Handler);let _=crate::kosmjs::execute_event_handler(src,&mut d,&a.data[..a.len]);let mut alert=[0;64];let n=crate::kosmjs::last_alert_copy(&mut alert);assert_eq!(&alert[..n],b"clicked");
 }
 #[test] fn links_are_visual_controls_and_navigate(){
  let src=br#"<p>Open <a href="https://example.com/next"><b>next page</b></a></p>"#;
  parse_and_render(src);
  let mut link=None;for col in 0..32{if let Some(n)=visual_hit(0,col){link=Some(n);break;}}
  let node=link.expect("anchor should have a clickable visual hit");
  assert_eq!(crate::browser_forms::focus_node(node),Some(crate::browser_forms::ControlKind::Link));
  let d=dom::lock();let action=crate::browser_forms::activate(&d,src);assert_eq!(action.kind,crate::browser_forms::ActionKind::Navigate);assert_eq!(&action.data[..action.len],b"https://example.com/next");
 }
}

pub fn wrapped_end(buf:&[u8],start:usize,columns:usize)->usize{let mut end=start;let mut count=0;let mut space=None;while end<buf.len()&&count<columns.max(1){let Some(c)=crate::text::decode_next(buf,end)else{break;};if c.ch==' '{space=Some(end+c.byte_len);}end+=c.byte_len;count+=1;}if end<buf.len(){if let Some(p)=space{if p>start{return p;}}}end.max((start+1).min(buf.len()))}

#[cfg(test)]mod parsing_tests{use super::*;#[test]fn visual_entities_unicode_and_inherited_css(){let src="<style>div {color:#123456;font-size:24px}</style><div><p>Grüße &#039; &amp; &#xE4;</p></div>".as_bytes();parse_and_render(src);let mut b=[0;160];let(n,scale,color,_)=visual_copy(0,&mut b).unwrap();assert_eq!(core::str::from_utf8(&b[..n]).unwrap(),"Grüße ' & ä");assert_eq!(color,[0x12,0x34,0x56]);assert_eq!(scale,2);}
#[test]fn word_wrap_preserves_unicode_and_link_targets(){let src="<p><a href='/next'>Grüße aus KosmOS unterwegs</a></p>".as_bytes();parse_and_render(src);let mut b=[0;160];let(n,_,_,_)=visual_copy(0,&mut b).unwrap();let mut start=0;let mut rows=0;while start<n{let end=wrapped_end(&b[..n],start,9);assert!(core::str::from_utf8(&b[start..end]).unwrap().chars().count()<=9);assert!(visual_hit(0,start).is_some());start=end;rows+=1;}assert!(rows>=3);}}
