//! Bounded HTML form/control state and activation layer.
//! Controls are indexed from the parsed DOM; editable values live in dom_runtime.
//! BrowserEngine 5 adds ARIA/contenteditable controls used by modern web apps.
#![allow(dead_code)]

use crate::dom::{self,Document,NodeKind,NONE};
use crate::spinlock::SpinLock;

const CONTROL_CAP:usize=800;
const DATA_CAP:usize=1024;
const BODY_CAP:usize=32768;
const VALUE_CAP:usize=4096;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
#[repr(u8)]
pub enum ControlKind{Link=1,Input=2,Checkbox=3,Radio=4,Select=5,Button=6,TextArea=7,Editable=8,File=9,Video=10}
#[derive(Clone,Copy)]struct Control{node:u16,kind:ControlKind}
impl Control{const fn empty()->Self{Self{node:NONE,kind:ControlKind::Input}}}
struct Controls{items:[Control;CONTROL_CAP],len:usize,focus:usize}
impl Controls{const fn new()->Self{Self{items:[Control::empty();CONTROL_CAP],len:0,focus:0}}}
static CONTROLS:SpinLock<Controls>=SpinLock::new(Controls::new());

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
#[repr(u8)]
pub enum ActionKind{None=0,Handler=1,Navigate=2,Download=3,SubmitGet=4,SubmitPost=5,ChooseFile=6,SubmitMultipart=7,Video=8,MediaToggle=9,MediaFullscreen=10,MediaSeekBack=11,MediaSeekForward=12}
#[derive(Clone,Copy)]pub struct ControlAction{pub kind:ActionKind,pub data:[u8;DATA_CAP],pub len:usize,pub body:[u8;BODY_CAP],pub body_len:usize}
impl ControlAction{pub const fn none()->Self{Self{kind:ActionKind::None,data:[0;DATA_CAP],len:0,body:[0;BODY_CAP],body_len:0}}}

fn attr_eq(d:&Document,n:u16,name:&[u8],want:&[u8],src:&[u8])->bool{
    dom::find_attr(d,n,name,src).map(|v|v.eq_ignore_ascii_case(want)).unwrap_or(false)
}
fn aria_hidden(d:&Document,n:u16,src:&[u8])->bool{attr_eq(d,n,b"aria-hidden",b"true",src)}
fn attr_contains_ci(d:&Document,n:u16,name:&[u8],needle:&[u8],src:&[u8])->bool{
    dom::find_attr(d,n,name,src).map(|v|v.windows(needle.len()).any(|w|w.eq_ignore_ascii_case(needle))).unwrap_or(false)
}
fn current_chatgpt()->bool{let mut u=[0u8;256];let n=crate::browser::current_copy(&mut u);u[..n].windows(11).any(|w|w.eq_ignore_ascii_case(b"chatgpt.com"))}
fn priority_compat_control(d:&Document,n:u16,src:&[u8])->bool{
    let tag=dom::node_name(d,n,src);if current_chatgpt()&&tag.eq_ignore_ascii_case(b"button")&&dom::find_attr(d,n,b"type",src).map(|v|v.eq_ignore_ascii_case(b"submit")).unwrap_or(true){return true;}
    if attr_contains_ci(d,n,b"class",b"prosemirror",src){return true;}
    for key in [&b"aria-label"[..],&b"title"[..],&b"data-testid"[..],&b"id"[..],&b"name"[..],&b"placeholder"[..],&b"data-placeholder"[..]]{
        if attr_contains_ci(d,n,key,b"send",src)||attr_contains_ci(d,n,key,b"search",src)||attr_contains_ci(d,n,key,b"prompt",src)||attr_contains_ci(d,n,key,b"message",src)||attr_contains_ci(d,n,key,b"chat with chatgpt",src){return true;}
    }false
}
fn contenteditable(d:&Document,n:u16,src:&[u8])->bool{
    let Some(v)=dom::find_attr(d,n,b"contenteditable",src)else{return false;};
    v.is_empty()||v.eq_ignore_ascii_case(b"true")||v.eq_ignore_ascii_case(b"plaintext-only")
}
pub fn kind_for(tag:&[u8],d:&Document,n:u16,src:&[u8])->Option<ControlKind>{
    if (dom::find_attr(d,n,b"hidden",src).is_some()||aria_hidden(d,n,src))&&!priority_compat_control(d,n,src){return None;}
    if tag.eq_ignore_ascii_case(b"a")&&dom::find_attr(d,n,b"href",src).is_some(){return Some(ControlKind::Link);}
    if tag.eq_ignore_ascii_case(b"video"){return Some(ControlKind::Video);}
    if tag.eq_ignore_ascii_case(b"textarea"){return Some(ControlKind::TextArea);}
    if tag.eq_ignore_ascii_case(b"select"){return Some(ControlKind::Select);}
    if tag.eq_ignore_ascii_case(b"button"){return Some(ControlKind::Button);}
    if tag.eq_ignore_ascii_case(b"input"){
        let ty=dom::find_attr(d,n,b"type",src).unwrap_or(b"text");
        if ty.eq_ignore_ascii_case(b"hidden"){return None;}
        if ty.eq_ignore_ascii_case(b"file"){return Some(ControlKind::File);}
        if ty.eq_ignore_ascii_case(b"checkbox"){return Some(ControlKind::Checkbox);}
        if ty.eq_ignore_ascii_case(b"radio"){return Some(ControlKind::Radio);}
        if ty.eq_ignore_ascii_case(b"button")||ty.eq_ignore_ascii_case(b"submit")||ty.eq_ignore_ascii_case(b"reset")||ty.eq_ignore_ascii_case(b"image"){return Some(ControlKind::Button);}
        return Some(ControlKind::Input);
    }
    if attr_eq(d,n,b"role",b"button",src){return Some(ControlKind::Button);}
    if attr_eq(d,n,b"role",b"textbox",src)||attr_eq(d,n,b"role",b"searchbox",src)||contenteditable(d,n,src){return Some(ControlKind::Editable);}
    None
}
fn copy_text_rec(d:&Document,n:u16,src:&[u8],out:&mut[u8],p:&mut usize){
    if *p>=out.len(){return;}
    let x=d.nodes[n as usize];
    if x.kind==NodeKind::Text{let v=dom::text(d,n,src);let q=v.len().min(out.len()-*p);out[*p..*p+q].copy_from_slice(&v[..q]);*p+=q;return;}
    let mut c=x.first_child;while c!=NONE{copy_text_rec(d,c,src,out,p);c=d.nodes[c as usize].next_sibling;}
}
fn copy_runtime_default(d:&Document,n:u16,kind:ControlKind,src:&[u8]){
    let mut tmp=[0u8;VALUE_CAP];let mut len=0usize;
    match kind{
        ControlKind::Input|ControlKind::Checkbox|ControlKind::Radio|ControlKind::Button|ControlKind::File=>{if let Some(v)=dom::find_attr(d,n,b"value",src){len=v.len().min(tmp.len());tmp[..len].copy_from_slice(&v[..len]);}},
        ControlKind::TextArea|ControlKind::Editable=>{copy_text_rec(d,n,src,&mut tmp,&mut len);},
        ControlKind::Select=>{if let Some((_,v))=selected_option(d,n,src){len=v.len().min(tmp.len());tmp[..len].copy_from_slice(&v[..len]);}},
        ControlKind::Link|ControlKind::Video=>{}
    }
    if matches!(kind,ControlKind::Input|ControlKind::TextArea|ControlKind::Editable|ControlKind::Select|ControlKind::Checkbox|ControlKind::Radio|ControlKind::File)
        &&crate::dom_runtime::contains_override(n,b"value").is_none(){let _=crate::dom_runtime::set_value(n,&tmp[..len]);}
    if matches!(kind,ControlKind::Checkbox|ControlKind::Radio)
        &&crate::dom_runtime::checked(n).is_none()
        &&dom::find_attr(d,n,b"checked",src).is_some(){crate::dom_runtime::set_checked(n,true);}
}
fn priority_control(d:&Document,n:u16,src:&[u8])->bool{
    dom::find_attr(d,n,b"data-kosmos-media-action",src).is_some()
        ||dom::find_attr(d,n,b"data-kosmos-youtube",src).is_some()
        ||priority_compat_control(d,n,src)
}
fn control_present(c:&Controls,node:u16)->bool{let mut i=0usize;while i<c.len{if c.items[i].node==node{return true;}i+=1;}false}
pub fn build(d:&Document,src:&[u8]){
    let mut c=CONTROLS.lock();
    let old_node=if c.len>0{Some(c.items[c.focus.min(c.len-1)].node)}else{None};
    c.len=0;c.focus=0;let mut restored=None;
    // Pass 1: synthetic media/compat controls are appended late to the DOM on
    // YouTube/ChatGPT. Reserve them before the ordinary 768-control budget.
    for priority in [true,false]{let mut i=1usize;while i<d.node_len&&c.len<CONTROL_CAP{
        if d.nodes[i].kind==NodeKind::Element{let node=i as u16;if priority_control(d,node,src)==priority&&!control_present(&c,node){
            if let Some(kind)=kind_for(dom::node_name(d,node,src),d,node,src){let idx=c.len;c.items[idx]=Control{node,kind};if old_node==Some(node){restored=Some(idx);}c.len+=1;copy_runtime_default(d,node,kind,src);}
        }}i+=1;}}
    if let Some(idx)=restored{c.focus=idx;}
}
pub fn reset(){let mut c=CONTROLS.lock();c.len=0;c.focus=0;}
pub fn count()->usize{CONTROLS.lock().len}
pub fn focused()->Option<(u16,ControlKind)>{let c=CONTROLS.lock();if c.len==0{return None;}let i=c.focus.min(c.len-1);Some((c.items[i].node,c.items[i].kind))}
pub fn focus_next()->Option<u16>{let mut c=CONTROLS.lock();if c.len==0{return None;}c.focus=(c.focus+1)%c.len;Some(c.items[c.focus].node)}
pub fn focus_prev()->Option<u16>{let mut c=CONTROLS.lock();if c.len==0{return None;}c.focus=if c.focus==0{c.len-1}else{c.focus-1};Some(c.items[c.focus].node)}
pub fn focus_index()->usize{let c=CONTROLS.lock();if c.len==0{0}else{c.focus.min(c.len-1)}}
pub fn is_focused(node:u16)->bool{focused().map(|x|x.0==node).unwrap_or(false)}

pub fn value_copy(d:&Document,node:u16,src:&[u8],out:&mut[u8])->usize{
    if let Some(path)=crate::browser_upload::path_for(node){let b=path.as_bytes();let n=b.len().min(out.len());out[..n].copy_from_slice(&b[..n]);return n;}
    if let Some(n)=crate::dom_runtime::value_copy(node,out){return n;}
    if let Some(v)=dom::find_attr(d,node,b"value",src){let n=v.len().min(out.len());out[..n].copy_from_slice(&v[..n]);return n;}
    if contenteditable(d,node,src)||attr_eq(d,node,b"role",b"textbox",src){let mut p=0;copy_text_rec(d,node,src,out,&mut p);return p;}
    0
}
pub fn type_char(d:&Document,src:&[u8],ch:char)->bool{
    let Some((node,kind))=focused()else{return false;};if !matches!(kind,ControlKind::Input|ControlKind::TextArea|ControlKind::Editable){return false;}if ch.is_control(){return false;}
    let mut buf=[0u8;VALUE_CAP];let mut n=value_copy(d,node,src,&mut buf);let mut enc=[0u8;4];let s=ch.encode_utf8(&mut enc).as_bytes();if n+s.len()>buf.len(){return false;}buf[n..n+s.len()].copy_from_slice(s);n+=s.len();crate::dom_runtime::set_value(node,&buf[..n])
}
pub fn backspace(d:&Document,src:&[u8])->bool{
    let Some((node,kind))=focused()else{return false;};if !matches!(kind,ControlKind::Input|ControlKind::TextArea|ControlKind::Editable){return false;}let mut buf=[0u8;VALUE_CAP];let n=value_copy(d,node,src,&mut buf);if n==0{return true;}let mut cut=n-1;while cut>0&&(buf[cut]&0xc0)==0x80{cut-=1;}crate::dom_runtime::set_value(node,&buf[..cut])
}
fn selected_option<'a>(d:&'a Document,select:u16,src:&'a[u8])->Option<(u16,&'a[u8])>{
    let mut first=None;let mut c=d.nodes[select as usize].first_child;while c!=NONE{let x=d.nodes[c as usize];if x.kind==NodeKind::Element&&dom::node_name(d,c,src).eq_ignore_ascii_case(b"option"){let val=dom::find_attr(d,c,b"value",src).or_else(||{let t=d.nodes[c as usize].first_child;if t!=NONE&&d.nodes[t as usize].kind==NodeKind::Text{Some(dom::text(d,t,src))}else{Some(&b""[..])}}).unwrap_or(b"");if first.is_none(){first=Some((c,val));}if dom::find_attr(d,c,b"selected",src).is_some(){return Some((c,val));}}c=x.next_sibling;}first
}
fn cycle_select(d:&Document,node:u16,src:&[u8]){
    let mut opts=[NONE;64];let mut len=0usize;let mut c=d.nodes[node as usize].first_child;while c!=NONE&&len<opts.len(){let x=d.nodes[c as usize];if x.kind==NodeKind::Element&&dom::node_name(d,c,src).eq_ignore_ascii_case(b"option"){opts[len]=c;len+=1;}c=x.next_sibling;}if len==0{return;}
    let mut current=[0u8;VALUE_CAP];let cn=value_copy(d,node,src,&mut current);let mut pick=0usize;let mut i=0usize;while i<len{let o=opts[i];let val=dom::find_attr(d,o,b"value",src).or_else(||{let t=d.nodes[o as usize].first_child;if t!=NONE&&d.nodes[t as usize].kind==NodeKind::Text{Some(dom::text(d,t,src))}else{None}}).unwrap_or(b"");if val==&current[..cn]{pick=(i+1)%len;break;}i+=1;}let o=opts[pick];let val=dom::find_attr(d,o,b"value",src).or_else(||{let t=d.nodes[o as usize].first_child;if t!=NONE&&d.nodes[t as usize].kind==NodeKind::Text{Some(dom::text(d,t,src))}else{None}}).unwrap_or(b"");let _=crate::dom_runtime::set_value(node,val);
}
pub(crate) fn nearest_form(d:&Document,node:u16,src:&[u8])->Option<u16>{
    // HTML allows controls outside the form tree via form="id". Modern sites
    // use this frequently, so resolve that association before walking parents.
    if let Some(id)=dom::find_attr(d,node,b"form",src){
        if !id.is_empty(){for i in 1..d.node_len{let n=i as u16;if d.nodes[i].kind==NodeKind::Element&&dom::node_name(d,n,src).eq_ignore_ascii_case(b"form")&&dom::find_attr(d,n,b"id",src).map(|v|v==id).unwrap_or(false){return Some(n);}}}
    }
    let mut p=d.nodes[node as usize].parent;while p!=NONE{if d.nodes[p as usize].kind==NodeKind::Element&&dom::node_name(d,p,src).eq_ignore_ascii_case(b"form"){return Some(p);}p=d.nodes[p as usize].parent;}None
}
fn descendant_of(d:&Document,node:u16,parent:u16)->bool{let mut p=node;while p!=NONE{if p==parent{return true;}p=d.nodes[p as usize].parent;}false}
pub(crate) fn associated_with_form(d:&Document,node:u16,form:u16,src:&[u8])->bool{
    if descendant_of(d,node,form){return true;}
    let Some(fid)=dom::find_attr(d,form,b"id",src)else{return false;};if fid.is_empty(){return false;}
    dom::find_attr(d,node,b"form",src).map(|v|v==fid).unwrap_or(false)
}
fn urlenc_byte(out:&mut[u8],p:&mut usize,b:u8)->bool{if b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b'.'|b'~'){if *p>=out.len(){return false;}out[*p]=b;*p+=1;true}else if b==b' '{if *p>=out.len(){return false;}out[*p]=b'+';*p+=1;true}else{if (*p).saturating_add(3)>out.len(){return false;}const HEX:&[u8;16]=b"0123456789ABCDEF";out[*p]=b'%';out[*p+1]=HEX[(b>>4)as usize];out[*p+2]=HEX[(b&15)as usize];*p+=3;true}}
fn form_body(d:&Document,form:u16,submit:u16,src:&[u8],out:&mut[u8])->Option<usize>{
    let mut p=0usize;
    for i in 0..d.node_len{
        let node=i as u16;
        if !associated_with_form(d,node,form,src)||d.nodes[i].kind!=NodeKind::Element||dom::find_attr(d,node,b"disabled",src).is_some(){continue;}
        let tag=dom::node_name(d,node,src);let kind=kind_for(tag,d,node,src);
        let ty=dom::find_attr(d,node,b"type",src).unwrap_or(b"");
        let hidden=tag.eq_ignore_ascii_case(b"input")&&ty.eq_ignore_ascii_case(b"hidden");
        if kind.is_none()&&!hidden{continue;}
        if matches!(kind,Some(ControlKind::Button))&&node!=submit{continue;}
        if (ty.eq_ignore_ascii_case(b"checkbox")||ty.eq_ignore_ascii_case(b"radio"))&&!crate::dom_runtime::checked(node).unwrap_or(dom::find_attr(d,node,b"checked",src).is_some()){continue;}
        let Some(name)=dom::find_attr(d,node,b"name",src)else{continue;};if name.is_empty(){continue;}
        let mut val=[0u8;VALUE_CAP];let mut vn=value_copy(d,node,src,&mut val);
        if tag.eq_ignore_ascii_case(b"select")&&vn==0{if let Some((_,v))=selected_option(d,node,src){vn=v.len().min(val.len());val[..vn].copy_from_slice(&v[..vn]);}}
        if (ty.eq_ignore_ascii_case(b"checkbox")||ty.eq_ignore_ascii_case(b"radio"))&&vn==0&&dom::find_attr(d,node,b"value",src).is_none(){val[..2].copy_from_slice(b"on");vn=2;}
        if p>0{if p>=out.len(){return None;}out[p]=b'&';p+=1;}
        for &b in name{if !urlenc_byte(out,&mut p,b){return None;}}
        if p>=out.len(){return None;}out[p]=b'=';p+=1;
        let value=if hidden{dom::find_attr(d,node,b"value",src).unwrap_or(b"")}else{&val[..vn]};
        for &b in value{if !urlenc_byte(out,&mut p,b){return None;}}
    }Some(p)
}
fn set_data(a:&mut ControlAction,kind:ActionKind,data:&[u8]){a.kind=kind;a.len=data.len().min(a.data.len());a.data[..a.len].copy_from_slice(&data[..a.len]);}
fn handler_action(d:&Document,node:u16,src:&[u8],name:&[u8])->Option<ControlAction>{let h=dom::find_attr(d,node,name,src)?;let mut a=ControlAction::none();set_data(&mut a,ActionKind::Handler,h);Some(a)}
pub fn activate(d:&Document,src:&[u8])->ControlAction{
    let Some((node,kind))=focused()else{return ControlAction::none();};
    match kind{
        ControlKind::Link=>{let Some(href)=dom::find_attr(d,node,b"href",src)else{return ControlAction::none();};let mut a=ControlAction::none();set_data(&mut a,if dom::find_attr(d,node,b"download",src).is_some(){ActionKind::Download}else{ActionKind::Navigate},href);a},
        ControlKind::Checkbox=>{let now=crate::dom_runtime::checked(node).unwrap_or(dom::find_attr(d,node,b"checked",src).is_some());crate::dom_runtime::set_checked(node,!now);handler_action(d,node,src,b"onchange").unwrap_or_else(ControlAction::none)},
        ControlKind::Radio=>{crate::dom_runtime::set_checked(node,true);handler_action(d,node,src,b"onchange").unwrap_or_else(ControlAction::none)},
        ControlKind::Select=>{cycle_select(d,node,src);handler_action(d,node,src,b"onchange").unwrap_or_else(ControlAction::none)},
        ControlKind::Input|ControlKind::TextArea|ControlKind::Editable=>{
            // Enter on a search box submits its form rather than merely firing onchange.
            let search=attr_eq(d,node,b"type",b"search",src)||attr_eq(d,node,b"role",b"searchbox",src)||attr_eq(d,node,b"name",b"q",src)||attr_eq(d,node,b"name",b"search_query",src);
            if search{if let Some(form)=nearest_form(d,node,src){
                let action=dom::find_attr(d,form,b"action",src).unwrap_or(b"");
                let method=dom::find_attr(d,form,b"method",src).unwrap_or(b"get");
                let mut a=ControlAction::none();set_data(&mut a,if method.eq_ignore_ascii_case(b"post"){ActionKind::SubmitPost}else{ActionKind::SubmitGet},action);
                let Some(len)=form_body(d,form,NONE,src,&mut a.body)else{return ControlAction::none();};a.body_len=len;return a;
            }}
            handler_action(d,node,src,b"onchange").or_else(||handler_action(d,node,src,b"oninput")).unwrap_or_else(ControlAction::none)
        },
        ControlKind::File=>{let mut a=ControlAction::none();a.kind=ActionKind::ChooseFile;a.body_len=node as usize;a},
        ControlKind::Video=>{let mut a=ControlAction::none();a.kind=ActionKind::Video;a.body_len=node as usize;a},
        ControlKind::Button=>{
            // Synthetic HTML5 media controls are real independent buttons, not
            // one unreliable <VIDEO: ...> pseudo-control. Route them to the
            // owning video node before normal form-submit handling.
            if let Some(cmd)=dom::find_attr(d,node,b"data-kosmos-media-action",src){
                let mut p=d.nodes[node as usize].parent;let mut video=NONE;
                while p!=NONE{if d.nodes[p as usize].kind==NodeKind::Element&&dom::node_name(d,p,src).eq_ignore_ascii_case(b"video"){video=p;break;}p=d.nodes[p as usize].parent;}
                if video!=NONE{let mut a=ControlAction::none();a.body_len=video as usize;a.kind=
                    if cmd.eq_ignore_ascii_case(b"toggle"){ActionKind::MediaToggle}
                    else if cmd.eq_ignore_ascii_case(b"fullscreen"){ActionKind::MediaFullscreen}
                    else if cmd.eq_ignore_ascii_case(b"seek-back"){ActionKind::MediaSeekBack}
                    else if cmd.eq_ignore_ascii_case(b"seek-forward"){ActionKind::MediaSeekForward}
                    else{ActionKind::None};return a;}
            }
            let tag=dom::node_name(d,node,src);let ty=match dom::find_attr(d,node,b"type",src){Some(v)=>v,None=>if tag.eq_ignore_ascii_case(b"button"){&b"submit"[..]}else{&b"button"[..]}};
            let default_submit=tag.eq_ignore_ascii_case(b"button")&&!ty.eq_ignore_ascii_case(b"button")&&!ty.eq_ignore_ascii_case(b"reset")
                ||tag.eq_ignore_ascii_case(b"input")&&(ty.eq_ignore_ascii_case(b"submit")||ty.eq_ignore_ascii_case(b"image"));
            if !default_submit{
                if let Some(a)=handler_action(d,node,src,b"onclick"){return a;}
                if let Some(href)=dom::find_attr(d,node,b"data-href",src).or_else(||dom::find_attr(d,node,b"href",src)){let mut a=ControlAction::none();set_data(&mut a,ActionKind::Navigate,href);return a;}
                return ControlAction::none();
            }
            let Some(form)=nearest_form(d,node,src)else{
                if let Some(a)=handler_action(d,node,src,b"onclick"){return a;}return ControlAction::none();
            };
            let action=dom::find_attr(d,node,b"formaction",src).or_else(||dom::find_attr(d,form,b"action",src)).unwrap_or(b"");
            let method=dom::find_attr(d,node,b"formmethod",src).or_else(||dom::find_attr(d,form,b"method",src)).unwrap_or(b"get");
            let enctype=dom::find_attr(d,node,b"formenctype",src).or_else(||dom::find_attr(d,form,b"enctype",src)).unwrap_or(b"application/x-www-form-urlencoded");
            let multipart=method.eq_ignore_ascii_case(b"post")&&enctype.windows(19).any(|x|x.eq_ignore_ascii_case(b"multipart/form-data"));
            let mut a=ControlAction::none();set_data(&mut a,if multipart{ActionKind::SubmitMultipart}else if method.eq_ignore_ascii_case(b"post"){ActionKind::SubmitPost}else{ActionKind::SubmitGet},action);
            if multipart{let _=crate::browser_upload::prepare(d,form,node,src);}else{let Some(len)=form_body(d,form,node,src,&mut a.body)else{return ControlAction::none();};a.body_len=len;}a
        }
    }
}
pub fn focus_node(node:u16)->Option<ControlKind>{let mut c=CONTROLS.lock();for i in 0..c.len{if c.items[i].node==node{c.focus=i;return Some(c.items[i].kind);}}None}
