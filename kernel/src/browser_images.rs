//! Browser image resource cache and presentation metadata.
//! BrowserEngine 5 understands normal, responsive and common lazy-loaded images.
#![allow(dead_code)]
use alloc::vec::Vec;
use crate::dom::{self,Document,NodeKind,NONE};
use crate::spinlock::SpinLock;

const MAX_IMAGES:usize=24;
const MAX_FETCH:usize=4*1024*1024;
const MAX_CACHE_BYTES:usize=24*1024*1024;
const SERVICE_BURST:usize=4;

struct Entry{node:u16,width:usize,height:usize,src_width:usize,src_height:usize,pixels:Vec<u8>,ok:bool}
struct QueuedImage{node:u16,src:Vec<u8>,width:usize,height:usize}
struct Cache{items:Vec<Entry>,pending:Vec<QueuedImage>,bytes:usize,loaded:usize,failed:usize}
static CACHE:SpinLock<Cache>=SpinLock::new(Cache{items:Vec::new(),pending:Vec::new(),bytes:0,loaded:0,failed:0});

pub fn reset(){let mut c=CACHE.lock();c.items.clear();c.pending.clear();c.bytes=0;c.loaded=0;c.failed=0;}
pub fn stats()->(usize,usize,usize){let c=CACHE.lock();(c.loaded,c.failed,c.bytes)}
fn parse_dim(v:Option<&[u8]>,fallback:usize)->usize{let Some(v)=v else{return fallback};let mut n=0usize;let mut any=false;for &b in v{if b.is_ascii_digit(){any=true;n=n.saturating_mul(10).saturating_add((b-b'0')as usize);}else if any{break;}}if any{n.clamp(1,1600)}else{fallback}}
fn srcset_best(v:&[u8])->&[u8]{
    // srcset is normally ordered from small to large. Prefer the largest URL
    // KosmOS can actually decode instead of the old first-entry thumbnail.
    let mut best=&v[0..0];let mut start=0usize;
    while start<v.len(){
        let end=v[start..].iter().position(|&b|b==b',').map(|x|start+x).unwrap_or(v.len());
        let mut a=start;while a<end&&v[a].is_ascii_whitespace(){a+=1;}
        let mut e=a;while e<end&&!v[e].is_ascii_whitespace(){e+=1;}
        if e>a{let u=&v[a..e];let unsupported=u.windows(5).any(|w|w.eq_ignore_ascii_case(b".webp"))||u.windows(5).any(|w|w.eq_ignore_ascii_case(b".avif"));if !unsupported{best=u;}}
        if end==v.len(){break;}start=end+1;
    }
    if best.is_empty(){let mut a=0usize;while a<v.len()&&v[a].is_ascii_whitespace(){a+=1;}let e=v[a..].iter().position(|&b|b==b','||b.is_ascii_whitespace()).map(|x|a+x).unwrap_or(v.len());&v[a..e]}else{best}
}
fn hex(b:u8)->Option<u8>{match b{b'0'..=b'9'=>Some(b-b'0'),b'a'..=b'f'=>Some(b-b'a'+10),b'A'..=b'F'=>Some(b-b'A'+10),_=>None}}
fn data_uri(uri:&[u8])->Option<(Vec<u8>,Vec<u8>)>{if !uri.starts_with(b"data:"){return None}let comma=uri.iter().position(|&b|b==b',')?;let meta=&uri[5..comma];let body=&uri[comma+1..];let base64=meta.windows(7).any(|w|w.eq_ignore_ascii_case(b";base64"));let mime=meta.split(|&b|b==b';').next().unwrap_or(b"").to_vec();if base64{Some((decode_base64(body)?,mime))}else{let mut out=Vec::new();let mut i=0;while i<body.len(){if body[i]==b'%'&&i+2<body.len(){out.push((hex(body[i+1])?<<4)|hex(body[i+2])?);i+=3}else{out.push(body[i]);i+=1}if out.len()>MAX_FETCH{return None}}Some((out,mime))}}
fn decode_base64(s:&[u8])->Option<Vec<u8>>{fn val(b:u8)->Option<u8>{match b{b'A'..=b'Z'=>Some(b-b'A'),b'a'..=b'z'=>Some(b-b'a'+26),b'0'..=b'9'=>Some(b-b'0'+52),b'+'=>Some(62),b'/'=>Some(63),_=>None}}let mut out=Vec::new();let mut acc=0u32;let mut bits=0u8;for &b in s{if b==b'='{break}if b.is_ascii_whitespace(){continue}let v=val(b)?;acc=(acc<<6)|v as u32;bits+=6;if bits>=8{bits-=8;out.push(((acc>>bits)&255)as u8);if out.len()>MAX_FETCH{return None}}}Some(out)}
fn placeholder(src:&[u8])->bool{src.is_empty()||src==b"#"||src.starts_with(b"data:image/gif")||src.windows(11).any(|w|w.eq_ignore_ascii_case(b"placeholder"))||src.windows(7).any(|w|w.eq_ignore_ascii_case(b"spacer."))}
fn picture_source<'a>(doc:&'a Document,node:u16,html:&'a[u8])->Option<&'a[u8]>{
    let parent=doc.nodes[node as usize].parent;if parent==NONE{return None;}if !dom::node_name(doc,parent,html).eq_ignore_ascii_case(b"picture"){return None;}
    let mut c=doc.nodes[parent as usize].first_child;
    while c!=NONE{let x=doc.nodes[c as usize];if x.kind==NodeKind::Element&&dom::node_name(doc,c,html).eq_ignore_ascii_case(b"source"){
        let ty=dom::find_attr(doc,c,b"type",html).unwrap_or(b"");
        if !ty.windows(4).any(|w|w.eq_ignore_ascii_case(b"webp"))&&!ty.windows(4).any(|w|w.eq_ignore_ascii_case(b"avif")){
            if let Some(v)=dom::find_attr(doc,c,b"srcset",html).or_else(||dom::find_attr(doc,c,b"data-srcset",html)){let q=srcset_best(v);if !q.is_empty(){return Some(q);}}
        }
    }c=x.next_sibling;}None
}
fn source_for<'a>(doc:&'a Document,node:u16,html:&'a[u8])->Option<&'a[u8]>{
    for key in [&b"data-src"[..],&b"data-lazy-src"[..],&b"data-original"[..],&b"data-original-src"[..]]{
        if let Some(v)=dom::find_attr(doc,node,key,html){if !placeholder(v){return Some(v);}}
    }
    if let Some(v)=dom::find_attr(doc,node,b"src",html){if !placeholder(v){return Some(v);}}
    if let Some(v)=picture_source(doc,node,html){return Some(v);}
    for key in [&b"data-srcset"[..],&b"srcset"[..]]{if let Some(v)=dom::find_attr(doc,node,key,html){let q=srcset_best(v);if !placeholder(q){return Some(q);}}}
    dom::find_attr(doc,node,b"src",html).filter(|v|!v.is_empty())
}
fn fetch(src:&[u8])->Option<(Vec<u8>,Vec<u8>)>{
    if let Some(v)=data_uri(src){return Some(v)}
    let mut url=[0u8;256];let n=crate::browser::resolve_url(src,&mut url)?;let text=core::str::from_utf8(&url[..n]).ok()?;if !text.starts_with("https://"){return None}
    let meta=crate::web_fetch::fetch(text).ok()?;if meta.status<200||meta.status>=300||meta.body_len==0||meta.body_len>MAX_FETCH||meta.truncated{return None}
    let mut body=Vec::with_capacity(meta.body_len);body.resize(meta.body_len,0);let got=crate::web_fetch::body_copy(&mut body);body.truncate(got);
    let mut ct=[0u8;96];let cn=crate::web_fetch::content_type_copy(&mut ct);Some((body,ct[..cn].to_vec()))
}
fn fail(node:u16){let mut c=CACHE.lock();c.failed+=1;c.items.push(Entry{node,width:0,height:0,src_width:0,src_height:0,pixels:Vec::new(),ok:false});}

fn youtube_thumb(html:&[u8])->Option<Vec<u8>>{
    let direct=b"https://i.ytimg.com/";
    if let Some(p)=html.windows(direct.len()).position(|w|w==direct){let mut e=p;while e<html.len()&&!matches!(html[e],b'"'|b'\''|b'\\'|b'<'|b' '){e+=1;}if e>p{return Some(html[p..e].to_vec());}}
    // ytInitialData may JSON-escape every slash. Normalize the common form.
    let escaped=b"https:\\/\\/i.ytimg.com\\/";let p=html.windows(escaped.len()).position(|w|w==escaped)?;let mut out=Vec::new();let mut i=p;
    while i<html.len()&&!matches!(html[i],b'"'|b'\''|b'<'|b' '){
        if i+1<html.len()&&html[i]==b'\\'&&html[i+1]==b'/'{out.push(b'/');i+=2;continue;}
        if i+6<=html.len()&&&html[i..i+6]==b"\\u0026"{out.push(b'&');i+=6;continue;}
        out.push(html[i]);i+=1;if out.len()>512{return None;}
    }
    if out.starts_with(b"https://i.ytimg.com/"){Some(out)}else{None}
}
fn add_decoded(node:u16,data:Vec<u8>,mime:Vec<u8>,dw_hint:usize,dh_hint:usize)->bool{
    match crate::image_decode::decode(&data,&mime){Ok(img)=>{let(mut dw,mut dh)=(if dw_hint>0{dw_hint}else{img.width},if dh_hint>0{dh_hint}else{img.height});let maxw=960usize;let maxh=720usize;if dw>maxw{dh=dh.saturating_mul(maxw)/dw.max(1);dw=maxw}if dh>maxh{dw=dw.saturating_mul(maxh)/dh.max(1);dh=maxh}let mut c=CACHE.lock();if c.bytes.saturating_add(img.pixels.len())>MAX_CACHE_BYTES{c.failed+=1;return false;}c.bytes+=img.pixels.len();c.loaded+=1;c.items.push(Entry{node,width:dw.max(1),height:dh.max(1),src_width:img.width,src_height:img.height,pixels:img.pixels,ok:true});true},Err(_)=>false}
}
pub fn prepare(doc:&Document,html:&[u8]){
    reset();
    let (cur_is_chatgpt,cur_is_yt,cur_is_google_search)={
        let mut u=[0u8;256];let n=crate::browser::current_copy(&mut u);let b=&u[..n];
        (
            b.windows(11).any(|w|w.eq_ignore_ascii_case(b"chatgpt.com")),
            b.windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com")),
            b.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."))&&b.windows(7).any(|w|w.eq_ignore_ascii_case(b"/search")),
        )
    };
    // ChatGPT is text/form centric in KosmOS, and Google's result projection is
    // intentionally text-first. Decorative images here only steal network,
    // JPEG decode and repaint time from input/search results on the FUTRO.
    if cur_is_chatgpt||cur_is_google_search{return;}

    if cur_is_yt{
        // Prefer the synthetic result thumbnails injected by BrowserEngine.
        // They are the images the user can actually act on; loading arbitrary
        // site chrome/avatars first previously filled MAX_IMAGES and caused a
        // long tail of network/decode work even after the useful page appeared.
        let mut found=0usize;
        for i in 1..doc.node_len{
            if found>=6{break;}if doc.nodes[i].kind!=NodeKind::Element||!dom::node_name(doc,i as u16,html).eq_ignore_ascii_case(b"img"){continue;}
            let node=i as u16;let parent=doc.nodes[i].parent;if parent==NONE{continue;}
            let projected=dom::find_attr(doc,parent,b"data-kosmos-video-row",html).is_some();if !projected{continue;}
            let Some(src)=source_for(doc,node,html)else{continue};let aw=parse_dim(dom::find_attr(doc,node,b"width",html),0);let ah=parse_dim(dom::find_attr(doc,node,b"height",html),0);
            CACHE.lock().pending.push(QueuedImage{node,src:src.to_vec(),width:aw,height:ah});found+=1;
        }
        if found==0{if let Some(src)=youtube_thumb(html){CACHE.lock().pending.push(QueuedImage{node:0,src,width:640,height:360});}}
        return;
    }

    let mut found=0usize;
    for i in 1..doc.node_len{
        if found>=MAX_IMAGES{break}if doc.nodes[i].kind!=NodeKind::Element||!dom::node_name(doc,i as u16,html).eq_ignore_ascii_case(b"img"){continue}
        let node=i as u16;let Some(src)=source_for(doc,node,html)else{continue};found+=1;
        // Image network + decode must not block the HTML parser or keyboard path.
        // Process only one queued image per service call after shell::poll().
        let aw=parse_dim(dom::find_attr(doc,node,b"width",html),0);let ah=parse_dim(dom::find_attr(doc,node,b"height",html),0);
        CACHE.lock().pending.push(QueuedImage{node,src:src.to_vec(),width:aw,height:ah});
    }
}
/// Decode a small burst and repaint once. The previous path repainted the complete browser
/// after every image, making a responsive cursor cost a huge amount of total
/// load time on the single-core target.
pub fn service(){
    if crate::media::loading()||crate::media::active(){return;}
    if crate::webaccess::busy(){return;}
    crate::browser::resource_fast_load(true);
    let mut changed=false;let mut work=0usize;
    while work<SERVICE_BURST{
        let queued={let mut c=CACHE.lock();if c.pending.is_empty(){break;}c.pending.remove(0)};
        let Some((data,mime))=fetch(&queued.src)else{fail(queued.node);work+=1;continue;};
        if add_decoded(queued.node,data,mime,queued.width,queued.height){changed=true;}else{fail(queued.node);}
        work+=1;
    }
    crate::browser::resource_fast_load(false);
    if !changed{return;}
    let n=crate::webaccess::body_len();
    if n>0&&n<=2*1024*1024 {let mut body=Vec::new();body.resize(n,0);if crate::webaccess::body_copy(0,&mut body)==n{let d=dom::lock();crate::browser_engine::rerender_existing(&body,&d);}}
    crate::shell::browser_content_updated();
}
pub fn info(node:u16)->Option<(usize,usize,bool)>{let c=CACHE.lock();let e=c.items.iter().find(|e|e.node==node)?;Some((e.width,e.height,e.ok))}
pub fn draw(node:u16,x:usize,y:usize,w:usize,h:usize)->bool{let c=CACHE.lock();let Some(e)=c.items.iter().find(|e|e.node==node&&e.ok)else{return false};if e.width==0||e.height==0||e.pixels.is_empty(){return false}if w==e.src_width&&h==e.src_height{crate::image_present::draw_rgba(x,y,w,h,e.src_width,e.src_height,&e.pixels);}else{crate::image_present::draw_rgba_smooth(x,y,w,h,e.src_width,e.src_height,&e.pixels);}true}
