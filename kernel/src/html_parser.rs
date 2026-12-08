//! Allocation-free HTML tokenizer/tree builder for KosmOS.
//! It implements the common HTML5 surface needed by real pages: comments,
//! doctypes, quoted/unquoted attributes, void elements, raw-text script/style,
//! entity-preserving text nodes and bounded tree recovery for malformed markup.
#![allow(dead_code)]

use crate::dom::{Attr,Document,Node,NodeKind,NONE,NODE_CAP,ATTR_CAP};

const STACK_CAP:usize=1024;
// Keep a small tail of the bounded DOM available for browser compatibility
// controls/results injected after parsing very large modern pages (notably
// Google search and YouTube).  Previously a page that consumed the full DOM
// made the compatibility result projection silently fail.
const COMPAT_NODE_RESERVE:usize=512;
const COMPAT_ATTR_RESERVE:usize=1024;
const PARSER_NODE_LIMIT:usize=NODE_CAP-COMPAT_NODE_RESERVE;
const PARSER_ATTR_LIMIT:usize=ATTR_CAP-COMPAT_ATTR_RESERVE;

#[derive(Clone,Copy,Default)]
pub struct ParseStats{pub nodes:usize,pub attrs:usize,pub comments:usize,pub doctypes:usize,pub malformed:usize,pub truncated:bool,pub scripts:usize,pub styles:usize}

#[inline] fn ws(b:u8)->bool{b.is_ascii_whitespace()}
#[inline] fn name_char(b:u8)->bool{b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'|b':'|b'.')}
fn eq(src:&[u8],a:usize,b:usize,s:&[u8])->bool{a<=b&&b<=src.len()&&src[a..b].eq_ignore_ascii_case(s)}
fn is_void(name:&[u8])->bool{name.eq_ignore_ascii_case(b"area")||name.eq_ignore_ascii_case(b"base")||name.eq_ignore_ascii_case(b"br")||name.eq_ignore_ascii_case(b"col")||name.eq_ignore_ascii_case(b"embed")||name.eq_ignore_ascii_case(b"hr")||name.eq_ignore_ascii_case(b"img")||name.eq_ignore_ascii_case(b"input")||name.eq_ignore_ascii_case(b"link")||name.eq_ignore_ascii_case(b"meta")||name.eq_ignore_ascii_case(b"param")||name.eq_ignore_ascii_case(b"source")||name.eq_ignore_ascii_case(b"track")||name.eq_ignore_ascii_case(b"wbr")}
// HTML optional-end-tag helpers (no heap allocations).
#[inline] fn matches_ci(name:&[u8],choices:&[&[u8]])->bool{
    choices.iter().any(|choice|name.eq_ignore_ascii_case(choice))
}
#[inline] fn is_heading(name:&[u8])->bool{
    matches_ci(name,&[&b"h1"[..],&b"h2"[..],&b"h3"[..],&b"h4"[..],&b"h5"[..],&b"h6"[..]])
}
#[inline] fn p_breaker(name:&[u8])->bool{
    const P_BREAKERS:&[&[u8]]=&[
        b"address",b"article",b"aside",b"blockquote",b"details",b"dialog",
        b"div",b"dl",b"fieldset",b"figcaption",b"figure",b"footer",
        b"form",b"header",b"hgroup",b"hr",b"main",b"menu",b"nav",
        b"ol",b"p",b"pre",b"search",b"section",b"table",b"ul",
        b"h1",b"h2",b"h3",b"h4",b"h5",b"h6"
    ];
    matches_ci(name,P_BREAKERS)
}
fn optional_same_close(open:&[u8],new:&[u8])->bool{open.eq_ignore_ascii_case(new)&&(open.eq_ignore_ascii_case(b"li")||open.eq_ignore_ascii_case(b"p")||open.eq_ignore_ascii_case(b"dt")||open.eq_ignore_ascii_case(b"dd")||open.eq_ignore_ascii_case(b"tr")||open.eq_ignore_ascii_case(b"th")||open.eq_ignore_ascii_case(b"td")||open.eq_ignore_ascii_case(b"option")||open.eq_ignore_ascii_case(b"optgroup")||open.eq_ignore_ascii_case(b"thead")||open.eq_ignore_ascii_case(b"tbody")||open.eq_ignore_ascii_case(b"tfoot")||open.eq_ignore_ascii_case(b"colgroup")||open.eq_ignore_ascii_case(b"caption")||open.eq_ignore_ascii_case(b"rt")||open.eq_ignore_ascii_case(b"rp")||is_heading(open))}
fn implied_close(open:&[u8],new:&[u8])->bool{
    if open.eq_ignore_ascii_case(b"p")&&p_breaker(new){return true;}
    if open.eq_ignore_ascii_case(b"li")&&new.eq_ignore_ascii_case(b"li"){return true;}
    if (open.eq_ignore_ascii_case(b"dt")||open.eq_ignore_ascii_case(b"dd"))&&(new.eq_ignore_ascii_case(b"dt")||new.eq_ignore_ascii_case(b"dd")){return true;}
    if open.eq_ignore_ascii_case(b"option")&&(new.eq_ignore_ascii_case(b"option")||new.eq_ignore_ascii_case(b"optgroup")||new.eq_ignore_ascii_case(b"select")){return true;}
    if open.eq_ignore_ascii_case(b"optgroup")&&new.eq_ignore_ascii_case(b"optgroup"){return true;}
    if (open.eq_ignore_ascii_case(b"rt")||open.eq_ignore_ascii_case(b"rp"))&&(new.eq_ignore_ascii_case(b"rt")||new.eq_ignore_ascii_case(b"rp")){return true;}
    if open.eq_ignore_ascii_case(b"colgroup")&&new.eq_ignore_ascii_case(b"colgroup"){return true;}
    if open.eq_ignore_ascii_case(b"caption")&&new.eq_ignore_ascii_case(b"caption"){return true;}
    if matches_ci(open,&[&b"h1"[..],&b"h2"[..],&b"h3"[..],&b"h4"[..],&b"h5"[..],&b"h6"[..]])&&matches_ci(new,&[&b"h1"[..],&b"h2"[..],&b"h3"[..],&b"h4"[..],&b"h5"[..],&b"h6"[..]]){return true;}
    if open.eq_ignore_ascii_case(b"a")&&new.eq_ignore_ascii_case(b"a"){return true;}
    if open.eq_ignore_ascii_case(b"button")&&new.eq_ignore_ascii_case(b"button"){return true;}
    if (open.eq_ignore_ascii_case(b"th")||open.eq_ignore_ascii_case(b"td"))&&(new.eq_ignore_ascii_case(b"th")||new.eq_ignore_ascii_case(b"td")){return true;}
    if open.eq_ignore_ascii_case(b"tr")&&new.eq_ignore_ascii_case(b"tr"){return true;}
    if matches_ci(open,&[&b"thead"[..],&b"tbody"[..],&b"tfoot"[..]])&&matches_ci(new,&[&b"thead"[..],&b"tbody"[..],&b"tfoot"[..]]){return true;}
    false
}
fn raw_text(name:&[u8])->bool{name.eq_ignore_ascii_case(b"script")||name.eq_ignore_ascii_case(b"style")||name.eq_ignore_ascii_case(b"textarea")||name.eq_ignore_ascii_case(b"title")}

fn push_text(doc:&mut Document,parent:u16,start:usize,end:usize)->Option<u16>{
    if end<=start{return None;}
    doc.add_node(parent,Node{kind:NodeKind::Text,parent,first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:0,name_len:0,text_start:start as u32,text_len:(end-start) as u32,attr_start:0,attr_count:0})
}

fn find_ci(hay:&[u8],needle:&[u8])->Option<usize>{if needle.is_empty(){return Some(0);}if needle.len()>hay.len(){return None;}let mut i=0usize;while i+needle.len()<=hay.len(){if hay[i..i+needle.len()].eq_ignore_ascii_case(needle){return Some(i);}i+=1;}None}
fn find_raw_close(src:&[u8],from:usize,name:&[u8])->Option<(usize,usize)>{
    let mut i=from;while i+3+name.len()<=src.len(){if src[i]==b'<'&&src.get(i+1)==Some(&b'/'){let mut p=i+2;while p<src.len()&&ws(src[p]){p+=1;}if p+name.len()<=src.len()&&src[p..p+name.len()].eq_ignore_ascii_case(name){p+=name.len();while p<src.len()&&ws(src[p]){p+=1;}if p<src.len()&&src[p]==b'>'{return Some((i,p+1));}}}i+=1;}None
}

pub fn parse(src:&[u8],doc:&mut Document)->ParseStats{
    doc.reset();let mut st=ParseStats::default();let mut stack=[0u16;STACK_CAP];let mut depth=1usize;stack[0]=0;let mut i=0usize;
    while i<src.len(){
        if doc.node_len>=PARSER_NODE_LIMIT{st.truncated=true;doc.truncated=true;break;}
        if src[i]!=b'<'{
            let start=i;while i<src.len()&&src[i]!=b'<'{i+=1;}let _=push_text(doc,stack[depth-1],start,i);continue;
        }
        if src[i..].starts_with(b"<!--"){
            st.comments+=1;if let Some(rel)=src[i+4..].windows(3).position(|w|w==b"-->"){i=i+4+rel+3;}else{st.malformed+=1;i=src.len();}continue;
        }
        if i+2<src.len()&&src[i+1]==b'!'{
            st.doctypes+=1;let mut p=i+2;while p<src.len()&&src[p]!=b'>'{p+=1;}i=if p<src.len(){p+1}else{src.len()};continue;
        }
        if i+1<src.len()&&src[i+1]==b'?'{let mut p=i+2;while p<src.len()&&src[p]!=b'>'{p+=1;}i=if p<src.len(){p+1}else{src.len()};continue;}

        let mut p=i+1;let closing=if p<src.len()&&src[p]==b'/'{p+=1;true}else{false};while p<src.len()&&ws(src[p]){p+=1;}let ns=p;while p<src.len()&&name_char(src[p]){p+=1;}let ne=p;
        if ns==ne{st.malformed+=1;i+=1;continue;}
        if closing{
            while p<src.len()&&src[p]!=b'>'{p+=1;}i=if p<src.len(){p+1}else{src.len()};
            let mut d=depth;while d>1{let n=stack[d-1];let x=&doc.nodes[n as usize];let a=x.name_start as usize;let b=a+x.name_len as usize;if eq(src,a,b,&src[ns..ne]){depth=d-1;break;}d-=1;}continue;
        }

        let name=&src[ns..ne];
        // HTML5 closes a paragraph on a new block even if inline elements
        // are still open (e.g. <p><span>text<div>next...).
        if p_breaker(name)&&!name.eq_ignore_ascii_case(b"p")&&depth>1 {
            let mut d=depth;
            while d>1 { d-=1;
                let node=doc.nodes[stack[d] as usize];
                let a=node.name_start as usize;let b=a.saturating_add(node.name_len as usize);
                if eq(src,a,b,b"p") {depth=d;break;}
                if p_breaker(&src[a.min(src.len())..b.min(src.len())]) {break;}
            }
        }
        if depth>1{let top=stack[depth-1];let x=&doc.nodes[top as usize];let a=x.name_start as usize;let b=a+x.name_len as usize;let open=&src[a.min(src.len())..b.min(src.len())];if (optional_same_close(open,name))||implied_close(open,name){depth-=1;}}
        let attr_base=doc.attr_len as u16;let mut attr_count=0u16;let mut self_close=false;
        while p<src.len(){
            while p<src.len()&&ws(src[p]){p+=1;}if p>=src.len(){break;}if src[p]==b'>'{p+=1;break;}if src[p]==b'/'&&p+1<src.len()&&src[p+1]==b'>'{self_close=true;p+=2;break;}
            let an=p;while p<src.len()&&name_char(src[p]){p+=1;}let ae=p;if an==ae{p+=1;continue;}while p<src.len()&&ws(src[p]){p+=1;}
            let mut vs=p;let mut ve=p;
            if p<src.len()&&src[p]==b'='{p+=1;while p<src.len()&&ws(src[p]){p+=1;}if p<src.len()&&(src[p]==b'"'||src[p]==b'\''){let q=src[p];p+=1;vs=p;while p<src.len()&&src[p]!=q{p+=1;}ve=p;if p<src.len(){p+=1;}}else{vs=p;while p<src.len()&&!ws(src[p])&&src[p]!=b'>'&&!(src[p]==b'/'&&p+1<src.len()&&src[p+1]==b'>'){p+=1;}ve=p;}}
            if doc.attr_len>=PARSER_ATTR_LIMIT{st.truncated=true;doc.truncated=true;continue;}
            // HTML keeps the first duplicate attribute.  Modern framework output
            // occasionally contains duplicates during hydration/recovery; keeping
            // the first one avoids DOM state changing merely because of parser order.
            let mut duplicate=false;let mut ai=0u16;while ai<attr_count{let aidx=attr_base.saturating_add(ai);if (aidx as usize)<doc.attr_len{let old=&doc.attrs[aidx as usize];let os=old.name_start as usize;let oe=os.saturating_add(old.name_len as usize);if oe<=src.len()&&src[os..oe].eq_ignore_ascii_case(&src[an..ae]){duplicate=true;break;}}ai+=1;}
            if !duplicate&&doc.add_attr(Attr{name_start:an as u32,name_len:(ae-an)as u16,value_start:vs as u32,value_len:(ve-vs)as u16}).is_some(){attr_count=attr_count.saturating_add(1);}
        }
        let node=Node{kind:NodeKind::Element,parent:stack[depth-1],first_child:NONE,last_child:NONE,next_sibling:NONE,name_start:ns as u32,name_len:(ne-ns)as u16,text_start:0,text_len:0,attr_start:attr_base,attr_count};
        let Some(idx)=doc.add_node(stack[depth-1],node)else{break;};
        if name.eq_ignore_ascii_case(b"script"){st.scripts+=1;}if name.eq_ignore_ascii_case(b"style"){st.styles+=1;}
        i=p;
        if raw_text(name)&&!self_close&&!is_void(name){
            if let Some((end,after))=find_raw_close(src,i,name){let _=push_text(doc,idx,i,end);i=after;continue;}else{let _=push_text(doc,idx,i,src.len());i=src.len();continue;}
        }
        if !self_close&&!is_void(name){if depth<STACK_CAP{stack[depth]=idx;depth+=1;}else{st.truncated=true;doc.truncated=true;}}
    }
    st.nodes=doc.node_len;st.attrs=doc.attr_len;st.truncated|=doc.truncated;st
}
