//! Bounded DOM used by the KosmOS browser.
//! Source-backed nodes point into the current HTML body; JavaScript-created
//! nodes/text use a small synthetic byte pool. No unbounded allocation occurs.
#![allow(dead_code)]

use crate::spinlock::SpinLock;

pub const NODE_CAP: usize = 24576;
pub const ATTR_CAP: usize = 49152;
pub const NONE: u16 = u16::MAX;
const SYNTH_CAP: usize = 128 * 1024;
const SYNTH_FLAG: u32 = 0x8000_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NodeKind { Document=0, Element=1, Text=2 }

#[derive(Clone, Copy)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: u16,
    pub first_child: u16,
    pub last_child: u16,
    pub next_sibling: u16,
    pub name_start: u32,
    pub name_len: u16,
    pub text_start: u32,
    pub text_len: u32,
    pub attr_start: u16,
    pub attr_count: u16,
}
impl Node {
    pub const fn empty()->Self{Self{kind:NodeKind::Document,parent:NONE,first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:0,name_len:0,text_start:0,text_len:0,attr_start:0,attr_count:0}}
}

#[derive(Clone, Copy)]
pub struct Attr { pub name_start:u32,pub name_len:u16,pub value_start:u32,pub value_len:u16 }
impl Attr { pub const fn empty()->Self{Self{name_start:0,name_len:0,value_start:0,value_len:0}} }

pub struct Document {
    pub nodes:[Node;NODE_CAP],
    pub attrs:[Attr;ATTR_CAP],
    pub node_len:usize,
    pub attr_len:usize,
    pub truncated:bool,
    synth:[u8;SYNTH_CAP],
    synth_len:usize,
}
impl Document {
    pub const fn new()->Self{Self{nodes:[Node::empty();NODE_CAP],attrs:[Attr::empty();ATTR_CAP],node_len:1,attr_len:0,truncated:false,synth:[0;SYNTH_CAP],synth_len:0}}
    pub fn reset(&mut self){
        self.node_len=1;self.attr_len=0;self.truncated=false;self.synth_len=0;
        self.nodes[0]=Node::empty();self.nodes[0].kind=NodeKind::Document;
    }
    pub fn add_node(&mut self,parent:u16,mut node:Node)->Option<u16>{
        if self.node_len>=NODE_CAP{self.truncated=true;return None;}
        let idx=self.node_len as u16;self.node_len+=1;node.parent=parent;self.nodes[idx as usize]=node;
        if parent!=NONE && (parent as usize)<self.node_len { self.attach_tail(parent,idx); }
        Some(idx)
    }
    pub fn add_attr(&mut self,attr:Attr)->Option<u16>{if self.attr_len>=ATTR_CAP{self.truncated=true;return None;}let i=self.attr_len as u16;self.attrs[self.attr_len]=attr;self.attr_len+=1;Some(i)}
    fn store_synth(&mut self,data:&[u8])->Option<(u32,u16)>{
        let n=data.len().min(u16::MAX as usize);if self.synth_len.saturating_add(n)>SYNTH_CAP{self.truncated=true;return None;}
        let off=self.synth_len;self.synth[off..off+n].copy_from_slice(&data[..n]);self.synth_len+=n;
        Some((SYNTH_FLAG|(off as u32),n as u16))
    }
    pub fn create_element(&mut self,name:&[u8])->Option<u16>{
        if name.is_empty(){return None;}let (s,l)=self.store_synth(name)?;
        self.add_node(NONE,Node{kind:NodeKind::Element,parent:NONE,first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:s,name_len:l,text_start:0,text_len:0,attr_start:0,attr_count:0})
    }
    /// Create a synthetic DOM element with a small contiguous attribute set.
    /// Compatibility controls use this after parsing for sites whose real
    /// search box is created inside a JavaScript shadow DOM that KosmJS does
    /// not yet materialize. Attributes are stored in the same synthetic pool
    /// as JS-created DOM nodes, so normal form/navigation code can use them.
    pub fn create_element_attrs(&mut self,name:&[u8],attrs:&[(&[u8],&[u8])])->Option<u16>{
        if name.is_empty(){return None;}
        let (ns,nl)=self.store_synth(name)?;
        let attr_start=self.attr_len as u16;let mut attr_count=0u16;
        for &(an,av) in attrs{
            let (as_,al)=self.store_synth(an)?;let (vs,vl)=self.store_synth(av)?;
            self.add_attr(Attr{name_start:as_,name_len:al,value_start:vs,value_len:vl})?;
            attr_count=attr_count.saturating_add(1);
        }
        self.add_node(NONE,Node{kind:NodeKind::Element,parent:NONE,first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:ns,name_len:nl,text_start:0,text_len:0,attr_start,attr_count})
    }
    pub fn create_text(&mut self,text:&[u8])->Option<u16>{
        let (s,l)=self.store_synth(text)?;
        self.add_node(NONE,Node{kind:NodeKind::Text,parent:NONE,first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:0,name_len:0,text_start:s,text_len:l as u32,attr_start:0,attr_count:0})
    }
    fn attach_tail(&mut self,parent:u16,child:u16){
        let pi=parent as usize;let ci=child as usize;if pi>=self.node_len||ci>=self.node_len{return;}
        self.nodes[ci].parent=parent;self.nodes[ci].next_sibling=NONE;
        if self.nodes[pi].first_child==NONE{self.nodes[pi].first_child=child;self.nodes[pi].last_child=child;}
        else{let last=self.nodes[pi].last_child;if last!=NONE{self.nodes[last as usize].next_sibling=child;}self.nodes[pi].last_child=child;}
    }
    pub fn detach(&mut self,child:u16)->bool{
        let ci=child as usize;if ci==0||ci>=self.node_len{return false;}let parent=self.nodes[ci].parent;if parent==NONE{return true;}let pi=parent as usize;if pi>=self.node_len{return false;}
        let mut cur=self.nodes[pi].first_child;let mut prev=NONE;
        while cur!=NONE{if cur==child{let next=self.nodes[cur as usize].next_sibling;if prev==NONE{self.nodes[pi].first_child=next;}else{self.nodes[prev as usize].next_sibling=next;}if self.nodes[pi].last_child==child{self.nodes[pi].last_child=prev;}self.nodes[ci].parent=NONE;self.nodes[ci].next_sibling=NONE;return true;}prev=cur;cur=self.nodes[cur as usize].next_sibling;}
        false
    }
    pub fn append_child(&mut self,parent:u16,child:u16)->bool{
        if parent==NONE||child==NONE||parent==child{return false;}if parent as usize>=self.node_len||child as usize>=self.node_len{return false;}
        let mut p=parent;while p!=NONE{if p==child{return false;}p=self.nodes[p as usize].parent;}
        let _=self.detach(child);self.attach_tail(parent,child);true
    }
    pub fn prepend_child(&mut self,parent:u16,child:u16)->bool{
        if parent==NONE||child==NONE||parent==child{return false;}if parent as usize>=self.node_len||child as usize>=self.node_len{return false;}
        let mut p=parent;while p!=NONE{if p==child{return false;}p=self.nodes[p as usize].parent;}
        let _=self.detach(child);let pi=parent as usize;let ci=child as usize;let first=self.nodes[pi].first_child;
        self.nodes[ci].parent=parent;self.nodes[ci].next_sibling=first;self.nodes[pi].first_child=child;if self.nodes[pi].last_child==NONE{self.nodes[pi].last_child=child;}true
    }
    pub fn remove_child(&mut self,parent:u16,child:u16)->bool{if child as usize>=self.node_len||self.nodes[child as usize].parent!=parent{return false;}self.detach(child)}
    pub fn set_text_content(&mut self,node:u16,text:&[u8])->bool{
        if node as usize>=self.node_len{return false;}let mut c=self.nodes[node as usize].first_child;while c!=NONE{let next=self.nodes[c as usize].next_sibling;self.nodes[c as usize].parent=NONE;self.nodes[c as usize].next_sibling=NONE;c=next;}self.nodes[node as usize].first_child=NONE;self.nodes[node as usize].last_child=NONE;
        if text.is_empty(){return true;}let Some(t)=self.create_text(text)else{return false;};self.append_child(node,t)
    }
    pub fn synth_slice(&self,start:u32,len:usize)->&[u8]{
        let off=(start&!SYNTH_FLAG)as usize;let end=off.saturating_add(len).min(self.synth_len);if off>end||off>=self.synth_len{&[]}else{&self.synth[off..end]}
    }
}

static DOCUMENT:SpinLock<Document>=SpinLock::new(Document::new());
pub fn lock()->crate::spinlock::SpinLockGuard<'static,Document>{DOCUMENT.lock()}

#[inline] pub fn ascii_eq(a:&[u8],b:&[u8])->bool{a.eq_ignore_ascii_case(b)}
fn source_or_synth<'a>(d:&'a Document,start:u32,len:usize,src:&'a[u8])->&'a[u8]{
    if start&SYNTH_FLAG!=0{return d.synth_slice(start,len);}let s=start as usize;let e=s.saturating_add(len).min(src.len());if s>e||s>=src.len(){&[]}else{&src[s..e]}
}
pub fn node_name<'a>(d:&'a Document,n:u16,src:&'a[u8])->&'a[u8]{let x=&d.nodes[n as usize];source_or_synth(d,x.name_start,x.name_len as usize,src)}
pub fn text<'a>(d:&'a Document,n:u16,src:&'a[u8])->&'a[u8]{let x=&d.nodes[n as usize];source_or_synth(d,x.text_start,x.text_len as usize,src)}
/// Return a source-buffer range only for immutable HTTP-backed text nodes.
/// This lets the JS VM mutably borrow the DOM without retaining a borrow into
/// the DOM's synthetic string pool.
pub fn source_text_range(d:&Document,n:u16,src_len:usize)->Option<(usize,usize)>{let x=d.nodes.get(n as usize)?;if x.kind!=NodeKind::Text||x.text_start&SYNTH_FLAG!=0{return None;}let a=x.text_start as usize;let b=a.checked_add(x.text_len as usize)?.min(src_len);if a<=b&&a<src_len{Some((a,b))}else{None}}
pub fn attr_name<'a>(d:&'a Document,a:u16,src:&'a[u8])->&'a[u8]{let x=&d.attrs[a as usize];source_or_synth(d,x.name_start,x.name_len as usize,src)}
pub fn attr_value<'a>(d:&'a Document,a:u16,src:&'a[u8])->&'a[u8]{let x=&d.attrs[a as usize];source_or_synth(d,x.value_start,x.value_len as usize,src)}
pub fn find_attr<'a>(d:&'a Document,n:u16,name:&[u8],src:&'a[u8])->Option<&'a[u8]>{let x=&d.nodes[n as usize];let mut i=0u16;while i<x.attr_count{let ai=x.attr_start.saturating_add(i);if (ai as usize)<d.attr_len&&ascii_eq(attr_name(d,ai,src),name){return Some(attr_value(d,ai,src));}i+=1;}None}
pub fn has_class(d:&Document,n:u16,class:&[u8],src:&[u8])->bool{let Some(v)=find_attr(d,n,b"class",src)else{return false;};v.split(|b|b.is_ascii_whitespace()).any(|p|ascii_eq(p,class))}
pub fn id_eq(d:&Document,n:u16,id:&[u8],src:&[u8])->bool{find_attr(d,n,b"id",src).map(|v|ascii_eq(v,id)).unwrap_or(false)}
pub fn find_by_id(d:&Document,id:&[u8],src:&[u8])->Option<u16>{let mut i=1usize;while i<d.node_len{if d.nodes[i].kind==NodeKind::Element&&id_eq(d,i as u16,id,src){return Some(i as u16);}i+=1;}None}
pub fn find_by_tag(d:&Document,tag:&[u8],src:&[u8])->Option<u16>{let mut i=1usize;while i<d.node_len{if d.nodes[i].kind==NodeKind::Element&&node_name(d,i as u16,src).eq_ignore_ascii_case(tag){return Some(i as u16);}i+=1;}None}
pub fn query_selector(d:&Document,q:&[u8],src:&[u8])->Option<u16>{
    let q=trim(q);if q.is_empty(){return None;}
    let mut i=1usize;
    while i<d.node_len{
        if d.nodes[i].kind==NodeKind::Element&&selector_list_match(d,i as u16,q,src,0){return Some(i as u16);}
        i+=1;
    }
    None
}

pub fn query_selector_all(d:&Document,q:&[u8],src:&[u8],out:&mut[u16])->usize{
    let q=trim(q);if q.is_empty(){return 0;}
    let mut n=0usize;let mut i=1usize;
    while i<d.node_len&&n<out.len(){
        if d.nodes[i].kind==NodeKind::Element&&selector_list_match(d,i as u16,q,src,0){out[n]=i as u16;n+=1;}
        i+=1;
    }
    n
}

pub fn query_selector_descendant(d:&Document,root:u16,q:&[u8],src:&[u8])->Option<u16>{
    let q=trim(q);if q.is_empty()||root as usize>=d.node_len{return None;}
    let mut i=1usize;while i<d.node_len{
        let n=i as u16;
        if d.nodes[i].kind==NodeKind::Element&&is_descendant_of(d,n,root)&&selector_list_match(d,n,q,src,0){return Some(n);}
        i+=1;
    }None
}

pub fn query_selector_all_descendant(d:&Document,root:u16,q:&[u8],src:&[u8],out:&mut[u16])->usize{
    let q=trim(q);if q.is_empty()||root as usize>=d.node_len{return 0;}
    let mut nout=0usize;let mut i=1usize;while i<d.node_len&&nout<out.len(){
        let n=i as u16;
        if d.nodes[i].kind==NodeKind::Element&&is_descendant_of(d,n,root)&&selector_list_match(d,n,q,src,0){out[nout]=n;nout+=1;}
        i+=1;
    }nout
}

pub fn matches_selector(d:&Document,node:u16,q:&[u8],src:&[u8])->bool{
    (node as usize)<d.node_len&&d.nodes[node as usize].kind==NodeKind::Element&&selector_list_match(d,node,trim(q),src,0)
}

fn is_descendant_of(d:&Document,mut n:u16,root:u16)->bool{
    if n==root{return false;}n=d.nodes[n as usize].parent;
    while n!=NONE{if n==root{return true;}n=d.nodes[n as usize].parent;}false
}

fn selector_list_match(d:&Document,node:u16,q:&[u8],src:&[u8],depth:u8)->bool{
    if depth>8{return false;}
    let mut bracket=0u8;let mut paren=0u8;let mut quote=0u8;let mut start=0usize;let mut i=0usize;
    while i<=q.len(){
        let at_end=i==q.len();let b=if at_end{b','}else{q[i]};
        if !at_end{
            if quote!=0{if b==quote{quote=0;}else if b==b'\\'{i=i.saturating_add(1);}}
            else{match b{b'\''|b'"'=>quote=b,b'['=>bracket=bracket.saturating_add(1),b']'=>bracket=bracket.saturating_sub(1),b'('=>paren=paren.saturating_add(1),b')'=>paren=paren.saturating_sub(1),_=>{}}}
        }
        if b==b','&&quote==0&&bracket==0&&paren==0{
            let group=trim(&q[start..i]);if !group.is_empty()&&selector_chain_match(d,node,group,src,depth+1){return true;}start=i.saturating_add(1);
        }
        i+=1;
    }false
}

// Return the last top-level combinator: 1 descendant, 2 child, 3 adjacent sibling, 4 general sibling.
fn last_combinator(q:&[u8])->Option<(usize,usize,u8)>{
    let mut bracket=0u8;let mut paren=0u8;let mut quote=0u8;let mut best=None;let mut i=0usize;
    while i<q.len(){let b=q[i];
        if quote!=0{if b==quote{quote=0;}else if b==b'\\'{i=i.saturating_add(1);}i+=1;continue;}
        match b{b'\''|b'"'=>{quote=b;i+=1;continue;},b'['=>{bracket=bracket.saturating_add(1);i+=1;continue;},b']'=>{bracket=bracket.saturating_sub(1);i+=1;continue;},b'('=>{paren=paren.saturating_add(1);i+=1;continue;},b')'=>{paren=paren.saturating_sub(1);i+=1;continue;},_=>{}}
        if bracket==0&&paren==0{
            if matches!(b,b'>'|b'+'|b'~'){best=Some((i,i+1,match b{b'>'=>2,b'+'=>3,_=>4}));i+=1;continue;}
            if b.is_ascii_whitespace(){let a=i;while i<q.len()&&q[i].is_ascii_whitespace(){i+=1;}let mut l=a;while l>0&&q[l-1].is_ascii_whitespace(){l-=1;}let mut r=i;while r<q.len()&&q[r].is_ascii_whitespace(){r+=1;}let prev=if l>0{Some(q[l-1])}else{None};let next=q.get(r).copied();if !matches!(prev,Some(b'>')|Some(b'+')|Some(b'~'))&&!matches!(next,Some(b'>')|Some(b'+')|Some(b'~')){best=Some((a,i,1));}continue;}
        }
        i+=1;
    }best
}

fn selector_chain_match(d:&Document,node:u16,q:&[u8],src:&[u8],depth:u8)->bool{
    if depth>8{return false;}let q=trim(q);if q.is_empty(){return false;}
    if let Some((a,b,rel))=last_combinator(q){
        let left=trim(&q[..a]);let right=trim(&q[b..]);if left.is_empty()||right.is_empty()||!simple_match_depth(d,node,right,src,depth+1){return false;}
        let mut p=d.nodes[node as usize].parent;
        if rel==2{return p!=NONE&&selector_chain_match(d,p,left,src,depth+1);}
        if rel==3{return previous_element(d,node).map(|x|selector_chain_match(d,x,left,src,depth+1)).unwrap_or(false);}
        if rel==4{let mut s=previous_element(d,node);while let Some(x)=s{if selector_chain_match(d,x,left,src,depth+1){return true;}s=previous_element(d,x);}return false;}
        while p!=NONE{if selector_chain_match(d,p,left,src,depth+1){return true;}p=d.nodes[p as usize].parent;}return false;
    }
    simple_match_depth(d,node,q,src,depth+1)
}

fn previous_element(d:&Document,node:u16)->Option<u16>{
    let p=d.nodes[node as usize].parent;if p==NONE{return None;}let mut c=d.nodes[p as usize].first_child;let mut prev=None;
    while c!=NONE&&c!=node{if d.nodes[c as usize].kind==NodeKind::Element{prev=Some(c);}c=d.nodes[c as usize].next_sibling;}prev
}
fn next_element(d:&Document,node:u16)->Option<u16>{let mut c=d.nodes[node as usize].next_sibling;while c!=NONE{if d.nodes[c as usize].kind==NodeKind::Element{return Some(c);}c=d.nodes[c as usize].next_sibling;}None}
fn element_index(d:&Document,node:u16)->usize{let p=d.nodes[node as usize].parent;if p==NONE{return 0;}let mut c=d.nodes[p as usize].first_child;let mut idx=0usize;while c!=NONE{if d.nodes[c as usize].kind==NodeKind::Element{idx+=1;if c==node{return idx;}}c=d.nodes[c as usize].next_sibling;}0}

fn attr_selector_match(actual:&[u8],op:u8,want:&[u8])->bool{match op{
    1=>ascii_eq(actual,want),
    2=>actual.split(|b|b.is_ascii_whitespace()).any(|x|ascii_eq(x,want)),
    3=>actual.len()>=want.len()&&actual[..want.len()].eq_ignore_ascii_case(want),
    4=>actual.len()>=want.len()&&actual[actual.len()-want.len()..].eq_ignore_ascii_case(want),
    5=>want.is_empty()||actual.windows(want.len()).any(|x|x.eq_ignore_ascii_case(want)),
    6=>ascii_eq(actual,want)||(actual.len()>want.len()&&actual[..want.len()].eq_ignore_ascii_case(want)&&actual[want.len()]==b'-'),
    _=>false
}}

fn simple_match_depth(d:&Document,n:u16,q:&[u8],src:&[u8],depth:u8)->bool{
    if depth>8{return false;}let q=trim(q);if q.is_empty(){return false;}
    let mut end=q.len();for (i,&b) in q.iter().enumerate(){if matches!(b,b'#'|b'.'|b'['|b':'){end=i;break;}}
    if end>0&&!(end==1&&q[0]==b'*')&&!node_name(d,n,src).eq_ignore_ascii_case(&q[..end]){return false;}
    let mut i=end;
    while i<q.len(){match q[i]{
        b'#'=>{i+=1;let st=i;while i<q.len()&&!matches!(q[i],b'#'|b'.'|b'['|b':'){i+=1;}if st==i||!id_eq(d,n,&q[st..i],src){return false;}},
        b'.'=>{i+=1;let st=i;while i<q.len()&&!matches!(q[i],b'#'|b'.'|b'['|b':'){i+=1;}if st==i||!has_class(d,n,&q[st..i],src){return false;}},
        b'['=>{let st=i+1;let mut j=st;let mut quote=0u8;while j<q.len(){let b=q[j];if quote!=0{if b==quote{quote=0;}}else if b==b'\''||b==b'"'{quote=b;}else if b==b']'{break;}j+=1;}if j>=q.len(){return false;}let inside=trim(&q[st..j]);let mut op=0u8;let mut pos=inside.len();let mut k=0usize;while k<inside.len(){if k+1<inside.len(){op=match &inside[k..k+2]{b"~="=>2,b"^="=>3,b"$="=>4,b"*="=>5,b"|="=>6,_=>0};if op!=0{pos=k;break;}}if inside[k]==b'='{op=1;pos=k;break;}k+=1;}let key=trim(&inside[..pos]);let Some(actual)=find_attr(d,n,key,src)else{return false;};if op!=0{let step=if op==1{1}else{2};let mut want=trim(&inside[(pos+step).min(inside.len())..]);if want.len()>=2&&((want[0]==b'"'&&want[want.len()-1]==b'"')||(want[0]==b'\''&&want[want.len()-1]==b'\'')){want=&want[1..want.len()-1];}if !attr_selector_match(actual,op,want){return false;}}i=j+1;},
        b':'=>{i+=1;let st=i;while i<q.len()&&(q[i].is_ascii_alphanumeric()||q[i]==b'-'){i+=1;}if st==i{return false;}let pseudo=&q[st..i];let mut arg=&b""[..];if i<q.len()&&q[i]==b'(' {let a=i+1;let mut j=a;let mut dep=1u8;let mut quote=0u8;while j<q.len()&&dep>0{let b=q[j];if quote!=0{if b==quote{quote=0;}}else if b==b'\''||b==b'"'{quote=b;}else if b==b'(' {dep=dep.saturating_add(1);}else if b==b')'{dep=dep.saturating_sub(1);if dep==0{break;}}j+=1;}if dep!=0{return false;}arg=trim(&q[a..j]);i=j+1;}
            if pseudo.eq_ignore_ascii_case(b"root"){if d.nodes[n as usize].parent!=0{return false;}}
            else if pseudo.eq_ignore_ascii_case(b"first-child"){if previous_element(d,n).is_some(){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"last-child"){if next_element(d,n).is_some(){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"checked"){if !crate::dom_runtime::checked(n).unwrap_or(find_attr(d,n,b"checked",src).is_some()){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"disabled"){if !crate::dom_runtime::contains_override(n,b"disabled").unwrap_or(find_attr(d,n,b"disabled",src).is_some()){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"enabled"){if crate::dom_runtime::contains_override(n,b"disabled").unwrap_or(find_attr(d,n,b"disabled",src).is_some()){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"focus")||pseudo.eq_ignore_ascii_case(b"focus-visible"){if !crate::browser_forms::is_focused(n){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"link")||pseudo.eq_ignore_ascii_case(b"visited"){if !node_name(d,n,src).eq_ignore_ascii_case(b"a")||find_attr(d,n,b"href",src).is_none(){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"empty"){let mut c=d.nodes[n as usize].first_child;while c!=NONE{if d.nodes[c as usize].kind==NodeKind::Element||!text(d,c,src).iter().all(|b|b.is_ascii_whitespace()){return false;}c=d.nodes[c as usize].next_sibling;}}
            else if pseudo.eq_ignore_ascii_case(b"not"){if selector_list_match(d,n,arg,src,depth+1){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"is")||pseudo.eq_ignore_ascii_case(b"where"){if !selector_list_match(d,n,arg,src,depth+1){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"has"){if query_selector_descendant(d,n,arg,src).is_none(){return false;}}
            else if pseudo.eq_ignore_ascii_case(b"nth-child"){let idx=element_index(d,n);if idx==0{return false;}if arg.eq_ignore_ascii_case(b"odd"){if idx%2==0{return false;}}else if arg.eq_ignore_ascii_case(b"even"){if idx%2!=0{return false;}}else{let mut v=0usize;if arg.is_empty(){return false;}for &b in arg{if !b.is_ascii_digit(){return false;}v=v.saturating_mul(10).saturating_add((b-b'0')as usize);}if idx!=v{return false;}}}
            else{return false;}
        },
        _=>return false,
    }}true
}

fn trim(mut s:&[u8])->&[u8]{while !s.is_empty()&&s[0].is_ascii_whitespace(){s=&s[1..];}while !s.is_empty()&&s[s.len()-1].is_ascii_whitespace(){s=&s[..s.len()-1];}s}
