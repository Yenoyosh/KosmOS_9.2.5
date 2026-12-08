//! KosmOS Media v1: AVI/MJPEG video + PCM audio player for local files and
//! simple HTTPS resources. HTML <video> can launch this player.
#![allow(dead_code)]
use alloc::{vec,vec::Vec,string::String};
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicBool,AtomicI64,AtomicU64,Ordering};
#[derive(Clone,Copy)]struct Frame{off:usize,len:usize}
struct Player{active:bool,playing:bool,fullscreen:bool,data:Vec<u8>,frames:Vec<Frame>,pcm:Vec<u8>,frame_us:u32,duration_ms:u64,base_ms:u64,start_tick:u64,start_tsc:u64,start_mhz:u64,current:usize,blend_step:u8,last_anim_slot:u64,pixels:Vec<u8>,w:usize,h:usize,title:String,audio_ok:bool,storyboard:bool,sb_cols:usize,sb_rows:usize,sb_count:usize,sb_sheet_w:usize,sb_sheet_h:usize}
static P:SpinLock<Player>=SpinLock::new(Player{active:false,playing:false,fullscreen:false,data:Vec::new(),frames:Vec::new(),pcm:Vec::new(),frame_us:50_000,duration_ms:0,base_ms:0,start_tick:0,start_tsc:0,start_mhz:0,current:usize::MAX,blend_step:255,last_anim_slot:u64::MAX,pixels:Vec::new(),w:0,h:0,title:String::new(),audio_ok:false,storyboard:false,sb_cols:0,sb_rows:0,sb_count:0,sb_sheet_w:0,sb_sheet_h:0});
struct PendingOpen{generation:u64,youtube:bool,direct:String,spec:Vec<u8>,duration_ms:u64}
static PENDING:SpinLock<Option<PendingOpen>>=SpinLock::new(None);
static LOAD_GENERATION:AtomicU64=AtomicU64::new(1);
static LOADING:AtomicBool=AtomicBool::new(false);
static LAST_LOAD_ERROR:SpinLock<&'static str>=SpinLock::new("");
static OPEN_FULLSCREEN:AtomicBool=AtomicBool::new(false);
static OPEN_SEEK_MS:AtomicI64=AtomicI64::new(-1);
pub fn request_fullscreen_after_open(){OPEN_FULLSCREEN.store(true,Ordering::Release);}
pub fn request_seek_after_open(ms:i64){OPEN_SEEK_MS.store(ms.max(0),Ordering::Release);}
fn apply_open_requests(p:&mut Player){
    if OPEN_FULLSCREEN.swap(false,Ordering::AcqRel){p.fullscreen=true;}
    let q=OPEN_SEEK_MS.swap(-1,Ordering::AcqRel);if q>=0{p.base_ms=(q as u64).min(p.duration_ms);}
}
pub fn loading()->bool{LOADING.load(Ordering::Acquire)}
pub fn last_load_error()->&'static str{*LAST_LOAD_ERROR.lock()}
fn current_generation()->u64{LOAD_GENERATION.load(Ordering::Acquire)}
fn cancelled(g:u64)->bool{current_generation()!=g}
static PRESENT_GEN:AtomicU64=AtomicU64::new(1);
const VIDEO_PRESENT_MS:u64=16; // hard cap ~=62.5 Hz; time-based frame skipping keeps playback current
fn hires_tsc()->u64{unsafe{core::arch::x86_64::_rdtsc()}}
fn reset_play_clock(p:&mut Player){p.start_tick=crate::networkhandle::clock_ticks();p.start_tsc=hires_tsc();p.start_mhz=crate::cpuhandle::current_clock_mhz().unwrap_or(0)as u64;p.last_anim_slot=u64::MAX;}
fn elapsed_play_ms(p:&Player)->u64{if p.start_tsc!=0&&p.start_mhz>0{hires_tsc().saturating_sub(p.start_tsc)/(p.start_mhz.saturating_mul(1000).max(1))}else{crate::networkhandle::clock_ticks().saturating_sub(p.start_tick).saturating_mul(50)}}
fn mark_present(){PRESENT_GEN.fetch_add(1,Ordering::Relaxed);}
pub fn presentation_generation()->u64{PRESENT_GEN.load(Ordering::Relaxed)}
fn find_bytes(h:&[u8],n:&[u8])->Option<usize>{if n.is_empty(){return Some(0);}if n.len()>h.len(){return None;}let mut i=0usize;while i+n.len()<=h.len(){if &h[i..i+n.len()]==n{return Some(i);}i+=1;}None}
fn u16le(b:&[u8],o:usize)->Option<u16>{Some(u16::from_le_bytes([*b.get(o)?,*b.get(o+1)?]))}fn u32le(b:&[u8],o:usize)->Option<u32>{Some(u32::from_le_bytes([*b.get(o)?,*b.get(o+1)?,*b.get(o+2)?,*b.get(o+3)?]))}
fn stream_no(id:&[u8])->Option<usize>{if id.len()<2||!id[0].is_ascii_digit()||!id[1].is_ascii_digit(){None}else{Some(((id[0]-b'0')as usize)*10+(id[1]-b'0')as usize)}}
fn find_chunk(data:&[u8],tag:&[u8;4])->Option<(usize,usize)>{let mut p=12usize;while p+8<=data.len(){let sz=u32le(data,p+4)? as usize;let ds=p+8;if &data[p..p+4]==tag{return Some((ds,sz.min(data.len().saturating_sub(ds))))}p=ds.saturating_add(sz).saturating_add(sz&1);}None}
struct Head{frame_us:u32,str_index:usize,vi:usize,ai:usize,last:[u8;4],rate:u32,channels:u16,bits:u16,movi:Option<(usize,usize)>}
fn scan_headers(data:&[u8],start:usize,end:usize,depth:u8,h:&mut Head){if depth>8{return;}let mut p=start;while p+8<=end&&p+8<=data.len(){let sz=u32le(data,p+4).unwrap_or(0)as usize;let ds=p+8;let de=ds.saturating_add(sz).min(end).min(data.len());let id=&data[p..p+4];if id==b"LIST"&&ds+4<=de{if &data[ds..ds+4]==b"movi"{h.movi=Some((ds+4,de));}else{scan_headers(data,ds+4,de,depth+1,h);}}else if id==b"avih"&&de>=ds+4{h.frame_us=u32le(data,ds).unwrap_or(h.frame_us).clamp(10_000,1_000_000);}else if id==b"strh"&&de>=ds+8{h.last.copy_from_slice(&data[ds..ds+4]);if &h.last==b"vids"&&(&data[ds+4..ds+8]==b"MJPG"||&data[ds+4..ds+8]==b"mjpg"){h.vi=h.str_index;}if &h.last==b"auds"{h.ai=h.str_index;}h.str_index+=1;}else if id==b"strf"&&&h.last==b"auds"&&de>=ds+16{if u16le(data,ds).unwrap_or(0)==1{h.channels=u16le(data,ds+2).unwrap_or(0);h.rate=u32le(data,ds+4).unwrap_or(0);h.bits=u16le(data,ds+14).unwrap_or(0);}}p=de.saturating_add(sz&1);}}
fn scan_movi(data:&[u8],start:usize,end:usize,vi:usize,ai:usize,frames:&mut Vec<Frame>,audio:&mut Vec<u8>){let mut p=start;while p+8<=end&&p+8<=data.len(){let id=&data[p..p+4];let sz=u32le(data,p+4).unwrap_or(0)as usize;let ds=p+8;let de=ds.saturating_add(sz).min(end).min(data.len());if id==b"LIST"&&ds+4<=de{scan_movi(data,ds+4,de,vi,ai,frames,audio);}else if let Some(s)=stream_no(id){if s==vi&&(id[2..4].eq_ignore_ascii_case(b"dc")||id[2..4].eq_ignore_ascii_case(b"db")){if de>ds{frames.push(Frame{off:ds,len:de-ds});}}else if s==ai&&id[2..4].eq_ignore_ascii_case(b"wb"){audio.extend_from_slice(&data[ds..de]);}}p=de.saturating_add(sz&1);}}
fn resample_pcm(raw:&[u8],rate:u32,channels:u16,bits:u16)->Vec<u8>{if rate==0||channels==0||!(bits==8||bits==16){return Vec::new();}let bps=(bits/8)as usize;let frame=channels as usize*bps;if frame==0{return Vec::new();}let samples=raw.len()/frame;let out_samples=(samples as u64*48_000/rate as u64)as usize;let mut out=Vec::with_capacity(out_samples.saturating_mul(4));for i in 0..out_samples{let si=(i as u64*rate as u64/48_000)as usize;if si>=samples{break;}let sample=|ch:usize|->i16{let ch=ch.min(channels.saturating_sub(1)as usize);let o=si*frame+ch*bps;if bits==16{i16::from_le_bytes([raw[o],raw[o+1]])}else{((raw[o]as i16)-128)<<8}};let l=sample(0);let r=if channels>1{sample(1)}else{l};out.extend_from_slice(&l.to_le_bytes());out.extend_from_slice(&r.to_le_bytes());}out}
fn parse_avi(data:Vec<u8>,title:String)->Result<Player,&'static str>{
 if data.len()<16||&data[..4]!=b"RIFF"||&data[8..12]!=b"AVI "{return Err("Only RIFF AVI is supported");}
 let mut h=Head{frame_us:50_000,str_index:0,vi:usize::MAX,ai:usize::MAX,last:[0;4],rate:0,channels:0,bits:0,movi:None};scan_headers(&data,12,data.len(),0,&mut h);
 if h.vi==usize::MAX{return Err("AVI video codec must be MJPEG");}let Some((ms,me))=h.movi else{return Err("AVI movi list missing");};let mut frames=Vec::new();let mut raw_audio=Vec::new();scan_movi(&data,ms,me,h.vi,h.ai,&mut frames,&mut raw_audio);if frames.is_empty(){return Err("AVI has no MJPEG frames");}
 let pcm=if h.ai!=usize::MAX{resample_pcm(&raw_audio,h.rate,h.channels,h.bits)}else{Vec::new()};let duration_ms=(frames.len()as u64*h.frame_us as u64/1000).max(1);Ok(Player{active:true,playing:false,fullscreen:false,data,frames,pcm,frame_us:h.frame_us,duration_ms,base_ms:0,start_tick:crate::networkhandle::clock_ticks(),start_tsc:0,start_mhz:0,current:usize::MAX,blend_step:255,last_anim_slot:u64::MAX,pixels:Vec::new(),w:0,h:0,title,audio_ok:false,storyboard:false,sb_cols:0,sb_rows:0,sb_count:0,sb_sheet_w:0,sb_sheet_h:0})}

fn https_parts(url:&str)->Result<(&str,&str),&'static str>{let s=url.strip_prefix("https://").ok_or("HTTPS required")?;let slash=s.find('/').unwrap_or(s.len());let host=&s[..slash];let path=if slash<s.len(){&s[slash..]}else{"/"};if host.is_empty(){return Err("video URL invalid");}Ok((host,path))}
fn probe_https(url:&str)->Result<Vec<u8>,&'static str>{let(host,path)=https_parts(url)?;let mut out=vec![0u8;64*1024];let info=crate::https::fetch_get(host,path,443,&mut out).map_err(|_|"video HTTPS probe failed")?;out.truncate(info.len.min(out.len()));Ok(out)}
fn load_https(url:&str)->Result<Vec<u8>,&'static str>{let(host,path)=https_parts(url)?;let probe=probe_https(url)?;
    // Do not download a whole YouTube/MP4/WebM object only to discover that the
    // codec is unsupported. A 64 KiB probe is enough for container detection.
    if probe.len()>=12&&&probe[4..8]==b"ftyp"{return Err("MP4 stream detected without full download: H.264/AAC decoder not available yet");}
    if probe.len()>=4&&probe[..4]==[0x1a,0x45,0xdf,0xa3]{return Err("WebM stream detected without full download: VP9/AV1/Opus decoder not available yet");}
    let mut out=Vec::new();crate::https::download_get(host,path,24*1024*1024,|b|{if out.len()+b.len()>24*1024*1024{return false;}out.extend_from_slice(b);true}).map_err(|_|"video HTTPS download failed")?;Ok(out)}
fn load_source(src:&str)->Result<(Vec<u8>,String),&'static str>{if src.starts_with("/USER/")||src.starts_with("/SYSTEM/")||src.starts_with("/games/"){let m=crate::storage::file_meta(src).map_err(|_|"video file not found")?;if m.len as usize>24*1024*1024{return Err("video exceeds 24 MiB media limit");}let mut v=Vec::new();v.resize(m.len as usize,0);let n=crate::storage::read_file(src,&mut v).map_err(|_|"video read failed")?;v.truncate(n);return Ok((v,String::from(src)));}let v=load_https(src)?;Ok((v,String::from(src)))}
fn decode_at(p:&mut Player,idx:usize)->bool{if idx>=p.frames.len(){return false;}if idx==p.current&&!p.pixels.is_empty(){return true;}if p.storyboard{
    // Hardened YouTube path stores every decoded storyboard tile as a flat RGBA
    // frame.  Older builds kept only sheet M0, which hard-limited playback to
    // cols*rows (often exactly 16 frames).
    if p.sb_sheet_w==0{let f=p.frames[idx];let Some(bytes)=p.data.get(f.off..f.off+f.len)else{return false;};p.pixels.clear();p.pixels.extend_from_slice(bytes);p.current=idx;p.blend_step=255;mark_present();return true;}
    if p.sb_cols==0||p.sb_rows==0||idx>=p.sb_count||p.w==0||p.h==0{return false;}let col=idx%p.sb_cols;let row=idx/p.sb_cols;if row>=p.sb_rows{return false;}let sx=col.saturating_mul(p.w);let sy=row.saturating_mul(p.h);if sx+p.w>p.sb_sheet_w||sy+p.h>p.sb_sheet_h{return false;}let need=p.w.saturating_mul(p.h).saturating_mul(4);p.pixels.resize(need,0);for y in 0..p.h{let so=((sy+y)*p.sb_sheet_w+sx)*4;let doff=y*p.w*4;if so+p.w*4>p.data.len(){return false;}p.pixels[doff..doff+p.w*4].copy_from_slice(&p.data[so..so+p.w*4]);}p.current=idx;p.blend_step=255;mark_present();return true;}let f=p.frames[idx];let Some(bytes)=p.data.get(f.off..f.off+f.len)else{return false;};match crate::image_decode::decode_jpeg(bytes){Ok(img)=>{p.pixels=img.pixels;p.w=img.width;p.h=img.height;p.current=idx;p.blend_step=255;mark_present();true},Err(_)=>false}}
fn restart_audio(p:&mut Player){crate::hda_audio::stop();p.audio_ok=false;if p.pcm.is_empty()||!p.playing{return;}crate::hda_audio::set_volume(crate::snddrv::volume());let sample=((p.base_ms as u128*48_000/1000)as usize).saturating_mul(4).min(p.pcm.len());let mut tail=Vec::new();tail.extend_from_slice(&p.pcm[sample..]);p.audio_ok=crate::hda_audio::play_pcm_48k_stereo(tail);}
fn json_string_decode(src:&[u8],start:usize)->Option<Vec<u8>>{let mut out=Vec::new();let mut i=start;while i<src.len(){let b=src[i];if b==b'"'{return Some(out);}if b!=b'\\'{out.push(b);i+=1;continue;}i+=1;if i>=src.len(){return None;}match src[i]{b'"'|b'\\'|b'/'=>out.push(src[i]),b'n'|b'r'|b't'=>out.push(b' '),b'u'=>{if i+4>=src.len(){return None;}let hv=|x:u8|->Option<u8>{match x{b'0'..=b'9'=>Some(x-b'0'),b'a'..=b'f'=>Some(x-b'a'+10),b'A'..=b'F'=>Some(x-b'A'+10),_=>None}};let mut v=0u32;for j in 1..=4{v=(v<<4)|hv(src[i+j])? as u32;}if let Some(c)=char::from_u32(v){let mut e=[0u8;4];out.extend_from_slice(c.encode_utf8(&mut e).as_bytes());}i+=4;},_=>return None}i+=1;}None}
fn parse_usize(s:&str)->Option<usize>{let mut v=0usize;let mut any=false;for b in s.trim().as_bytes(){if !b.is_ascii_digit(){return None;}v=v.checked_mul(10)?.checked_add((b-b'0')as usize)?;any=true;}if any{Some(v)}else{None}}
fn youtube_length_ms(src:&[u8])->Option<u64>{for key in [b"\"lengthSeconds\":\"".as_slice(),b"\"lengthSeconds\":".as_slice()]{if let Some(k)=find_bytes(src,key){let mut i=k+key.len();let mut v=0u64;let mut any=false;while i<src.len()&&src[i].is_ascii_digit(){v=v.checked_mul(10)?.checked_add((src[i]-b'0')as u64)?;i+=1;any=true;}if any{return Some(v.saturating_mul(1000));}}}None}
fn youtube_storyboard_spec(src:&[u8])->Option<Vec<u8>>{
    let root=find_bytes(src,b"\"playerStoryboardSpecRenderer\"")?;
    let tail=&src[root..src.len().min(root+32*1024)];
    let mut i=find_bytes(tail,b"\"spec\"")?+root+6;
    while src.get(i).is_some_and(|b|b.is_ascii_whitespace()){i+=1;}
    if src.get(i)!=Some(&b':'){return None;}i+=1;
    while src.get(i).is_some_and(|b|b.is_ascii_whitespace()){i+=1;}
    if src.get(i)!=Some(&b'"'){return None;}json_string_decode(src,i+1)
}
fn youtube_thumbnail_url(current:&[u8])->Option<String>{
    let url=core::str::from_utf8(current).ok()?;let u=url.strip_prefix("https://")?;
    let (host,path)=u.split_once('/')?;if !matches!(host,"www.youtube.com"|"youtube.com"|"m.youtube.com"|"youtu.be"){return None;}
    let id=if host=="youtu.be"{path.split(['?','#','/']).next()?}else if let Some((_,q))=path.split_once('?'){q.split(['&','#']).find_map(|v|v.strip_prefix("v="))?}else{path.strip_prefix("shorts/").or_else(||path.strip_prefix("live/")).or_else(||path.strip_prefix("embed/"))?.split(['?','#','/']).next()?};
    if id.len()!=11||!id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){return None;}Some(alloc::format!("https://i.ytimg.com/vi/{}/hqdefault.jpg",id))
}
fn replace_all(s:String,needle:&str,repl:&str)->String{s.replace(needle,repl)}
const YT_STORYBOARD_CACHE_MAX:usize=8*1024*1024;
const YT_STORYBOARD_SHEET_MAX:usize=2*1024*1024;
const YT_SHEET_PIXELS_MAX:usize=4*1024*1024;
const YT_SHEET_DIM_MAX:usize=4096;
fn load_storyboard_jpeg(url:&str,generation:u64)->Result<Vec<u8>,&'static str>{let(host,path)=https_parts(url)?;let mut out=Vec::new();crate::https::download_image_get(host,path,YT_STORYBOARD_SHEET_MAX,|b|{if cancelled(generation)||out.len().saturating_add(b.len())>YT_STORYBOARD_SHEET_MAX||out.try_reserve(b.len()).is_err(){return false;}out.extend_from_slice(b);true}).map_err(|_|if cancelled(generation){"video load cancelled"}else{match crate::https::last_download_http(){403=>"YouTube storyboard HTTP 403",404=>"YouTube storyboard HTTP 404",429=>"YouTube storyboard HTTP 429",_=>"YouTube storyboard download failed"}})?;if out.is_empty(){return Err("YouTube storyboard download empty");}if !out.starts_with(&[0xff,0xd8])&&!out.starts_with(b"\x89PNG\r\n\x1a\n"){return Err("YouTube storyboard response is not JPEG/PNG");}Ok(out)}
fn storyboard_url(base:&str,level:usize,name:&str,sheet:usize,sigh:&str)->String{let li=alloc::format!("{}",level);let si=alloc::format!("{}",sheet);let mut url=replace_all(String::from(base),"$L",&li);let sheet_name=replace_all(String::from(name),"$M",&si);url=replace_all(url,"$N",&sheet_name);url=replace_all(url,"$M",&si);if url.contains("$S"){url=url.replace("$S",sigh);}else if !sigh.is_empty()&&!url.contains("sigh="){if url.contains('?'){url.push('&')}else{url.push('?')}url.push_str("sigh=");url.push_str(sigh);}url}
fn youtube_storyboard_player_from_spec(spec:&[u8],duration_hint:u64,generation:u64)->Result<Player,&'static str>{
    let mut excluded=0u64;let mut last="YouTube storyboard unavailable";
    for _ in 0..8{if cancelled(generation){return Err("video load cancelled");}let mut chosen=None;
        match youtube_storyboard_try(spec,duration_hint,generation,excluded,&mut chosen){Ok(p)=>return Ok(p),Err(e)=>{if let Some(i)=chosen{last=e;if i>=64{break;}excluded|=1u64<<i;}else{if excluded==0{last=e;}break;}}}
    }Err(last)
}
#[derive(Clone,Copy)]
struct StoryLevel<'a>{tw:usize,th:usize,count:usize,cols:usize,rows:usize,interval:usize,name:&'a str,sigh:&'a str}
fn parse_story_level(q:&str)->Option<StoryLevel<'_>>{
    let mut f=q.trim().split('#');
    let tw=parse_usize(f.next()?)?;let th=parse_usize(f.next()?)?;let count=parse_usize(f.next()?)?;
    let cols=parse_usize(f.next()?)?;let rows=parse_usize(f.next()?)?;
    let interval=parse_usize(f.next().unwrap_or("0")).unwrap_or(0);
    let name=f.next().unwrap_or("M$M");let sigh=f.next().unwrap_or("");
    if !(1..=4096).contains(&tw)||!(1..=4096).contains(&th)||!(1..=100_000).contains(&count)||!(1..=1024).contains(&cols)||!(1..=1024).contains(&rows){return None;}
    if tw.checked_mul(th)?>YT_SHEET_PIXELS_MAX||name.len()>128||sigh.len()>1024{return None;}
    Some(StoryLevel{tw,th,count,cols,rows,interval,name,sigh})
}
fn preview_geometry(tw:usize,th:usize)->(usize,usize){
    if tw<=192&&th<=108{return (tw,th);}
    let w=tw.min(192).min((tw*108/th).max(1));let h=(th*w/tw).max(1).min(108);(w,h)
}
fn youtube_storyboard_try(spec:&[u8],duration_hint:u64,generation:u64,excluded:u64,chosen:&mut Option<usize>)->Result<Player,&'static str>{
    if spec.is_empty(){return Err("YouTube page did not expose a storyboard spec");}
    let text=core::str::from_utf8(spec).map_err(|_|"YouTube storyboard invalid UTF-8")?;
    let mut parts=text.trim().split('|');let base=parts.next().ok_or("YouTube storyboard base missing")?;
    if !base.starts_with("https://")||base.len()>2048{return Err("Invalid YouTube storyboard base");}
    let mut best:Option<(usize,StoryLevel<'_>,usize,usize)>=None;
    // Prefer a small real sheet and a useful preview resolution. Estimate only
    // for ranking: the JPEG SOF/PNG IHDR is authoritative, not the padded grid.
    for (i,q) in parts.take(64).enumerate(){
        if excluded&(1u64<<i)!=0{continue;}
        let Some(l)=parse_story_level(q)else{continue;};
        let (w,h)=preview_geometry(l.tw,l.th);
        let sheet=l.tw.saturating_mul(l.cols).saturating_mul(l.th).saturating_mul(l.rows.min(l.count.div_ceil(l.cols)));
        let quality=w*h;
        let fits=sheet<=YT_SHEET_PIXELS_MAX&&l.tw.saturating_mul(l.cols)<=YT_SHEET_DIM_MAX&&l.th.saturating_mul(l.rows.min(l.count.div_ceil(l.cols)))<=YT_SHEET_DIM_MAX;
        // Rank bounded estimates first, then quality; retry other levels on failure.
        let rank=quality+if fits{YT_SHEET_PIXELS_MAX}else{0};
        if best.as_ref().map_or(true,|(_,_,r,a)|rank>*r||rank==*r&&sheet<*a){best=Some((i,l,rank,sheet));}
    }
    let Some((level,l,_,_))=best else{return Err("YouTube storyboard level metadata missing or invalid");};
    *chosen=Some(level);
    let StoryLevel{tw,th,count,cols,rows,interval,name,sigh}=l;
    let (w,h)=preview_geometry(tw,th);
    let per_sheet=cols.checked_mul(rows).ok_or("YouTube storyboard grid overflow")?;
    let sheets=count.div_ceil(per_sheet);let frame_bytes=w*h*4;
    let max_frames=(YT_STORYBOARD_CACHE_MAX/frame_bytes).min(if sheets>32{32}else{192}).max(1);
    let step=count.div_ceil(max_frames).max(1);let wanted=count.div_ceil(step);
    let mut data=Vec::new();data.try_reserve_exact(wanted*frame_bytes).map_err(|_|"YouTube storyboard heap budget exhausted")?;
    let mut frames=Vec::new();frames.try_reserve_exact(wanted).map_err(|_|"YouTube storyboard heap budget exhausted")?;
    for sheet in 0..sheets{
        let start=sheet*per_sheet;let end=(start+per_sheet).min(count);let first=start.div_ceil(step)*step;
        if first>=end{continue;}if cancelled(generation){return Err("video load cancelled");}
        let url=storyboard_url(base,level,name,sheet,sigh);
        let jpg=load_storyboard_jpeg(&url,generation)?;
        if cancelled(generation){return Err("video load cancelled");}
        let (sw,sh)=crate::image_decode::raster_dimensions(&jpg).ok_or("YouTube storyboard image header invalid")?;
        #[cfg(target_os="none")]
        let pixel_budget={let (used,_,capacity)=crate::tls_heap::usage();capacity.saturating_sub(used).saturating_sub(2*1024*1024)/12};
        #[cfg(not(target_os="none"))]
        let pixel_budget=YT_SHEET_PIXELS_MAX;
        if sw>YT_SHEET_DIM_MAX||sh>YT_SHEET_DIM_MAX||sw.checked_mul(sh).map_or(true,|n|n>YT_SHEET_PIXELS_MAX.min(pixel_budget)){return Err("YouTube decoded sheet exceeds safe heap budget");}
        let img=crate::image_decode::decode(&jpg,b"").map_err(|e|match e{crate::image_decode::DecodeError::Truncated=>"YouTube storyboard image truncated",crate::image_decode::DecodeError::TooLarge=>"YouTube storyboard image too large",crate::image_decode::DecodeError::Unsupported=>"YouTube storyboard image unsupported",_=>"YouTube storyboard JPEG decode failed"})?;
        for global in (first..end).step_by(step){
            let local=global-start;let sx=(local%cols)*tw;let sy=(local/cols)*th;
            if sx+tw>img.width||sy+th>img.height{return Err("YouTube storyboard tile outside decoded sheet");}
            let off=data.len();data.resize(off+frame_bytes,0);
            for y in 0..h{
                let sy=sy+y*th/h;
                if w==tw&&h==th{let so=(sy*img.width+sx)*4;let dst=off+y*w*4;data[dst..dst+w*4].copy_from_slice(&img.pixels[so..so+w*4]);}
                else{for x in 0..w{let so=(sy*img.width+sx+x*tw/w)*4;let dst=off+(y*w+x)*4;data[dst..dst+4].copy_from_slice(&img.pixels[so..so+4]);}}
            }
            frames.push(Frame{off,len:frame_bytes});
        }
        drop(img);drop(jpg);crate::shell::network_ui_yield();
    }
    if frames.len()!=wanted||frames.is_empty(){return Err("YouTube storyboard incomplete");}
    let duration=if duration_hint>0{duration_hint}else{(count as u64).saturating_mul(interval.max(1000)as u64)};
    let frame_ms=(if interval>0{interval as u64}else{(duration/count.max(1)as u64).max(250)}).saturating_mul(step as u64);
    Ok(Player{active:true,playing:false,fullscreen:false,data,frames,pcm:Vec::new(),frame_us:(frame_ms.saturating_mul(1000)).min(u32::MAX as u64)as u32,duration_ms:(frame_ms.saturating_mul(wanted as u64)).min(duration.max(frame_ms)).max(1),base_ms:0,start_tick:crate::networkhandle::clock_ticks(),start_tsc:0,start_mhz:0,current:usize::MAX,blend_step:255,last_anim_slot:u64::MAX,pixels:Vec::new(),w,h,title:String::from("YouTube storyboard preview"),audio_ok:false,storyboard:true,sb_cols:0,sb_rows:0,sb_count:wanted,sb_sheet_w:0,sb_sheet_h:0})
}
fn youtube_thumbnail_player(url:&str,generation:u64)->Result<Player,&'static str>{
    if url.is_empty(){return Err("No valid YouTube video ID");}let jpg=load_storyboard_jpeg(url,generation)?;let img=crate::image_decode::decode(&jpg,b"").map_err(|_|"YouTube thumbnail decode failed")?;let len=img.pixels.len();
    Ok(Player{active:true,playing:false,fullscreen:false,data:img.pixels,frames:vec![Frame{off:0,len}],pcm:Vec::new(),frame_us:1000000,duration_ms:1000,base_ms:0,start_tick:crate::networkhandle::clock_ticks(),start_tsc:0,start_mhz:0,current:usize::MAX,blend_step:255,last_anim_slot:u64::MAX,pixels:Vec::new(),w:img.width,h:img.height,title:String::from("YouTube thumbnail only"),audio_ok:false,storyboard:true,sb_cols:0,sb_rows:0,sb_count:1,sb_sheet_w:0,sb_sheet_h:0})
}
pub fn open(src:&str)->Result<(),&'static str>{let(data,title)=load_source(src)?;
    if data.len()>=12&&&data[4..8]==b"ftyp"{return Err("MP4 detected: container recognized; H.264/AAC decoding is not available yet");}
    if data.len()>=4&&data[..4]==[0x1a,0x45,0xdf,0xa3]{return Err("WebM detected: VP9/AV1/Opus decoding is not available yet");}
    let mut next=parse_avi(data,title)?;apply_open_requests(&mut next);let idx=((next.base_ms*1000)/(next.frame_us as u64)).min(next.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut next,idx);next.playing=true;reset_play_clock(&mut next);restart_audio(&mut next);*P.lock()=next;mark_present();Ok(())}
pub fn open_local(path:&str)->Result<(),&'static str>{open(path)}
pub fn active()->bool{P.lock().active}pub fn fullscreen()->bool{let p=P.lock();p.active&&p.fullscreen}pub fn set_fullscreen(v:bool){let mut p=P.lock();if p.active&&p.fullscreen!=v{p.fullscreen=v;mark_present();}}
pub fn toggle_fullscreen(){let mut p=P.lock();if p.active{p.fullscreen=!p.fullscreen;mark_present();}}
pub fn playing()->bool{P.lock().playing}
pub fn play(){if !active(){return;}if !playing(){toggle();}}
pub fn pause(){if active()&&playing(){toggle();}}
pub fn seek_to(ms:u64){let mut p=P.lock();if !p.active{return;}let q=ms.min(p.duration_ms);p.base_ms=q;reset_play_clock(&mut p);let idx=((q*1000)/(p.frame_us as u64)).min(p.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut p,idx);restart_audio(&mut p);}pub fn audio_backend()->&'static str{if crate::hda_audio::ready(){"HDA PCM"}else{"no HDA output"}}
pub fn toggle(){let mut p=P.lock();if !p.active||(p.storyboard&&p.frames.len()==1){return;}if p.playing{let elapsed=elapsed_play_ms(&p);p.base_ms=p.base_ms.saturating_add(elapsed).min(p.duration_ms);p.playing=false;crate::hda_audio::stop();}else{if p.base_ms>=p.duration_ms{p.base_ms=0;p.current=usize::MAX;}p.playing=true;reset_play_clock(&mut p);restart_audio(&mut p);}mark_present();}
pub fn seek_delta(ms:i64){let mut p=P.lock();if !p.active{return;}let now=position_locked(&p)as i64;let q=(now+ms).clamp(0,p.duration_ms as i64)as u64;p.base_ms=q;reset_play_clock(&mut p);let idx=((q*1000)/(p.frame_us as u64)).min(p.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut p,idx);restart_audio(&mut p);}
pub fn seek_fraction(x:usize,w:usize){if w==0{return;}let duration=P.lock().duration_ms;let target=(duration as u128*x.min(w)as u128/w as u128)as u64;let mut p=P.lock();p.base_ms=target;reset_play_clock(&mut p);let idx=((target*1000)/(p.frame_us as u64)).min(p.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut p,idx);restart_audio(&mut p);}
fn position_locked(p:&Player)->u64{if !p.playing{p.base_ms}else{p.base_ms.saturating_add(elapsed_play_ms(p)).min(p.duration_ms)}}pub fn position_ms()->u64{position_locked(&P.lock())}pub fn duration_ms()->u64{P.lock().duration_ms}
fn blend_storyboard_at(p:&mut Player,pos:u64)->bool{
    if !p.storyboard||p.sb_sheet_w!=0||p.frames.is_empty()||p.w==0||p.h==0{return false;}
    let anim_slot=pos/VIDEO_PRESENT_MS;if p.last_anim_slot==anim_slot&&!p.pixels.is_empty(){return true;}p.last_anim_slot=anim_slot;
    let frame_ms=(p.frame_us as u64/1000).max(1);let idx=(pos/frame_ms).min(p.frames.len().saturating_sub(1)as u64)as usize;let next=(idx+1).min(p.frames.len()-1);
    // Interpolate only once per 33-ms presentation slot.  Earlier builds could
    // blend on every main-loop pass and then bilinear-scale the whole video,
    // starving input/desktop updates on the single-core FUTRO.
    let phase=if next==idx{255}else{(((pos%frame_ms)*255)/frame_ms)as u8};let step=phase;
    if p.current==idx&&p.blend_step==step&&!p.pixels.is_empty(){return true;}
    let a=p.frames[idx];let b=p.frames[next];if a.len!=b.len{return decode_at(p,idx);}let Some(pa)=p.data.get(a.off..a.off+a.len)else{return false;};let Some(pb)=p.data.get(b.off..b.off+b.len)else{return false;};p.pixels.resize(a.len,0);let alpha=step as u16;let inv=255u16.saturating_sub(alpha);let mut i=0usize;while i+3<a.len{p.pixels[i]=((pa[i]as u16*inv+pb[i]as u16*alpha+127)/255)as u8;p.pixels[i+1]=((pa[i+1]as u16*inv+pb[i+1]as u16*alpha+127)/255)as u8;p.pixels[i+2]=((pa[i+2]as u16*inv+pb[i+2]as u16*alpha+127)/255)as u8;p.pixels[i+3]=255;i+=4;}p.current=idx;p.blend_step=step;mark_present();true
}

pub fn poll(){process_pending();let mut p=P.lock();if !p.active||!p.playing{return;}let pos=position_locked(&p);if pos>=p.duration_ms{p.base_ms=p.duration_ms;p.playing=false;crate::hda_audio::stop();mark_present();return;}if p.storyboard&&p.sb_sheet_w==0{let _=blend_storyboard_at(&mut p,pos);}else{let idx=((pos*1000)/(p.frame_us as u64)).min(p.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut p,idx);}}

pub fn open_dom(node:u16,d:&crate::dom::Document,src:&[u8])->Result<(),&'static str>{
    let mut cur=[0u8;256];let cn=crate::browser::current_copy(&mut cur);let is_youtube=cur[..cn].windows(11).any(|w|w.eq_ignore_ascii_case(b"youtube.com"));
    if loading(){return Ok(());}
    if (node as usize)>=d.node_len{return Err("video node invalid");}
    let generation=LOAD_GENERATION.fetch_add(1,Ordering::AcqRel).saturating_add(1);
    let request=if is_youtube{
        let spec=youtube_storyboard_spec(src).unwrap_or_default();let direct=youtube_thumbnail_url(&cur[..cn]).unwrap_or_default();if spec.is_empty()&&direct.is_empty(){return Err("YouTube preview unavailable: no storyboard or video ID");}
        PendingOpen{generation,youtube:true,direct,spec,duration_ms:youtube_length_ms(src).unwrap_or(0)}
    }else{
        let mut raw=None;for k in [&b"src"[..],&b"data-src"[..],&b"data-video-src"[..],&b"data-url"[..]]{if let Some(v)=crate::dom::find_attr(d,node,k,src){if !v.is_empty(){raw=Some(v);break;}}}
        if raw.is_none(){let mut c=d.nodes[node as usize].first_child;while c!=crate::dom::NONE{let x=d.nodes[c as usize];if x.kind==crate::dom::NodeKind::Element&&crate::dom::node_name(d,c,src).eq_ignore_ascii_case(b"source"){for k in [&b"src"[..],&b"data-src"[..]]{if let Some(v)=crate::dom::find_attr(d,c,k,src){if !v.is_empty(){raw=Some(v);break;}}}if raw.is_some(){break;}}c=x.next_sibling;}}
        let raw=raw.ok_or("video source missing")?;let mut u=[0u8;256];let n=crate::browser::resolve_url(raw,&mut u).ok_or("video URL invalid")?;let text=core::str::from_utf8(&u[..n]).map_err(|_|"video URL invalid")?;
        PendingOpen{generation,youtube:false,direct:String::from(text),spec:Vec::new(),duration_ms:0}
    };
    // No network or JPEG decode happens while the browser click owns SHELL/DOM.
    // The normal main loop consumes this job on the next media::poll().
    *LAST_LOAD_ERROR.lock()="";*PENDING.lock()=Some(request);LOADING.store(true,Ordering::Release);mark_present();Ok(())
}

fn process_pending(){
    let request={PENDING.lock().take()};let Some(req)=request else{return;};
    if cancelled(req.generation){LOADING.store(false,Ordering::Release);return;}
    if req.youtube{
        let mut diagnostic="";let result=youtube_storyboard_player_from_spec(&req.spec,req.duration_ms,req.generation).or_else(|e|{diagnostic=e;if cancelled(req.generation){return Err(e);}youtube_thumbnail_player(&req.direct,req.generation).map_err(|_|e)});match result{
            Ok(mut next)=>{if cancelled(req.generation){LOADING.store(false,Ordering::Release);return;}apply_open_requests(&mut next);let idx=((next.base_ms*1000)/(next.frame_us as u64)).min(next.frames.len().saturating_sub(1)as u64)as usize;let _=decode_at(&mut next,idx);next.playing=next.frames.len()>1;reset_play_clock(&mut next);*P.lock()=next;*LAST_LOAD_ERROR.lock()=diagnostic;mark_present();}
            Err(e)=>{if !cancelled(req.generation){*LAST_LOAD_ERROR.lock()=e;}}
        }
    }else if !cancelled(req.generation){match open(&req.direct){Ok(())=>*LAST_LOAD_ERROR.lock()="",Err(e)=>*LAST_LOAD_ERROR.lock()=e,}}
    LOADING.store(false,Ordering::Release);
}

pub fn set_volume(v:u8){crate::hda_audio::set_volume(v);crate::snddrv::set_volume(v);}pub fn volume()->u8{crate::snddrv::volume()}
pub fn close(){OPEN_FULLSCREEN.store(false,Ordering::Release);OPEN_SEEK_MS.store(-1,Ordering::Release);
    LOAD_GENERATION.fetch_add(1,Ordering::AcqRel);*PENDING.lock()=None;LOADING.store(false,Ordering::Release);*LAST_LOAD_ERROR.lock()="";
    crate::hda_audio::stop();
    // Dropping the owned vectors actually releases heap capacity; Vec::clear()
    // only resets lengths and retained a full decoded storyboard in memory.
    let mut p=P.lock();
    p.active=false;p.playing=false;p.fullscreen=false;
    p.data=Vec::new();p.frames=Vec::new();p.pcm=Vec::new();p.pixels=Vec::new();
    p.current=usize::MAX;p.blend_step=255;p.last_anim_slot=u64::MAX;p.duration_ms=0;p.base_ms=0;p.start_tsc=0;p.start_mhz=0;p.title=String::new();
    p.sb_count=0;p.sb_cols=0;p.sb_rows=0;p.sb_sheet_w=0;p.sb_sheet_h=0;mark_present();
}
fn draw_core(x:usize,y:usize,w:usize,h:usize){let p=P.lock();if !p.active||w<100||h<90{return;}crate::console::gfx_fill_rect_rgb(x,y,w,h,15,15,18);let controls=38usize;let vh=h.saturating_sub(controls);if p.w>0&&p.h>0&&!p.pixels.is_empty(){let mut dw=w;let mut dh=p.h.saturating_mul(dw)/p.w.max(1);if dh>vh{dh=vh;dw=p.w.saturating_mul(dh)/p.h.max(1);}let dx=x+(w-dw)/2;let dy=y+(vh-dh)/2;if p.playing{crate::image_present::draw_rgba(dx,dy,dw.max(1),dh.max(1),p.w,p.h,&p.pixels);}else{crate::image_present::draw_rgba_smooth(dx,dy,dw.max(1),dh.max(1),p.w,p.h,&p.pixels);}}if p.storyboard{crate::console::gfx_draw_proportional_text_rgb(x+8,y+8,if p.frames.len()==1{"YouTube thumbnail only - video codec unavailable"}else{"YouTube storyboard preview - no H.264/VP9 video or audio"},235,235,240);}crate::console::gfx_fill_rect_rgb(x,y+vh,w,controls,28,28,32);let play=if p.playing{"||"}else{"▶"};crate::console::gfx_draw_proportional_text_rgb(x+12,y+vh+10,play,240,240,245);let sx=x+52;let sw=w.saturating_sub(160).max(20);crate::console::gfx_fill_rect_rgb(sx,y+vh+17,sw,4,90,90,100);let pos=position_locked(&p);let fill=(sw as u128*pos as u128/p.duration_ms.max(1)as u128)as usize;crate::console::gfx_fill_rect_rgb(sx,y+vh+15,fill,8,80,155,255);crate::console::gfx_draw_proportional_text_rgb(x+w.saturating_sub(92),y+vh+10,if p.fullscreen{"Window"}else{"Fullscreen"},235,235,240);}
pub fn draw_embedded(x:usize,y:usize,w:usize,h:usize){let show={let p=P.lock();p.active&&!p.fullscreen};if show{draw_core(x,y,w,h)}}pub fn draw_fullscreen(){if !fullscreen(){return;}if let Some((w,h))=crate::console::pixel_dimensions(){draw_core(0,0,w,h);}}
pub fn pointer(x:usize,y:usize,rx:usize,ry:usize,rw:usize,rh:usize)->bool{if !active()||fullscreen(){return false;}if x<rx||x>=rx+rw||y<ry||y>=ry+rh{return false;}let controls=38usize;if y<ry+rh.saturating_sub(controls){return true;}let rel=x-rx;if rel<48{toggle();return true;}if rel>rw.saturating_sub(105){toggle_fullscreen();return true;}let sx=52;let sw=rw.saturating_sub(160).max(20);if rel>=sx&&rel<sx+sw{seek_fraction(rel-sx,sw);return true;}true}
pub fn fullscreen_pointer(x:usize,y:usize)->bool{if !fullscreen(){return false;}let Some((w,h))=crate::console::pixel_dimensions()else{return false;};let controls=38usize;if y<h.saturating_sub(controls){return true;}if x<48{toggle();}else if x>w.saturating_sub(105){toggle_fullscreen();}else{let sx=52;let sw=w.saturating_sub(160).max(20);if x>=sx&&x<sx+sw{seek_fraction(x-sx,sw);}}true}

#[cfg(test)] mod preview_regression {
    use super::*;
    #[test] fn geometry_and_server_levels(){
        let l=parse_story_level("160#90#175#5#5#1000#M$M#sig").unwrap();
        assert_eq!((l.tw,l.th,l.count,l.cols,l.rows),(160,90,175,5,5));
        assert_eq!(preview_geometry(640,360),(192,108));
        assert_eq!(preview_geometry(48,27),(48,27));
        assert!(parse_story_level("0#90#10#5#5").is_none());
        assert!(parse_story_level("48#27#100#0#10").is_none());
        assert_eq!(storyboard_url("https://i.ytimg.com/sb/L$L/$N.jpg?x=y",2,"M$M",3,"sig"),"https://i.ytimg.com/sb/L2/M3.jpg?x=y&sigh=sig");
    }
}
