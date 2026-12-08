//! KosmJS: bounded JavaScript subset for KosmOS pages.
//! Supports variables, functions/parameters/return, if/else, for/while/do-while,
//! break/continue, arithmetic/comparisons, alert(), input(), document lookup and
//! simple DOM value/text access. Execution is step- and depth-bounded so page JS
//! cannot monopolize the kernel.
#![allow(dead_code)]

use alloc::{boxed::Box,vec};
use crate::dom::{self, Document, NodeKind, NONE};
use crate::spinlock::SpinLock;

const VAR_CAP: usize = 512;
const FUNC_CAP: usize = 128;
const PARAM_CAP: usize = 8;
const NAME_CAP: usize = 32;
const STR_CAP: usize = 128;
const STR_LEN: usize = 512;
const ARRAY_CAP: usize = 64;
const ARRAY_LEN: usize = 32;
const OBJECT_CAP: usize = 64;
const PROP_CAP: usize = 20;
const STEP_BUDGET: usize = 500_000;
const LOOP_BUDGET: usize = 32_768;
const CALL_DEPTH_MAX: u8 = 20;
// Modern web apps ship multi-megabyte inline bootstrap bundles that are far
// beyond KosmJS' deliberately small compatibility subset.  A per-VM step
// budget alone is insufficient when a page contains dozens of such scripts,
// so also bound total inline work per navigation.  The original response stays
// available through RAW/SRC even when a script is skipped.
const INLINE_SCRIPT_MAX_BYTES: usize = 128 * 1024;
const INLINE_PAGE_MAX_BYTES: usize = 384 * 1024;
const INLINE_PAGE_MAX_SCRIPTS: usize = 20;
const DIALOG_CAP: usize = 256;

#[derive(Clone, Copy)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(i64),
    /// Raw string token in the currently executing script, without quotes.
    Str(u32, u16),
    /// Decoded/runtime string stored in Vm::strings.
    Owned(u8),
    Node(u16),
    Array(u8),
    Object(u8),
    Function(u8),
    Response,
    Storage(u8), // 0=localStorage, 1=sessionStorage
}

#[derive(Clone, Copy)]
struct Var { name:[u8;NAME_CAP], len:u8, val:Value, scope:u8 }
impl Var { const fn empty()->Self { Self{name:[0;NAME_CAP],len:0,val:Value::Undefined,scope:0} } }

#[derive(Clone, Copy)]
struct Param { name:[u8;NAME_CAP], len:u8 }
impl Param { const fn empty()->Self { Self{name:[0;NAME_CAP],len:0} } }

#[derive(Clone, Copy)]
struct Func {
    name:[u8;NAME_CAP], len:u8,
    params:[Param;PARAM_CAP], param_len:u8,
    body_start:u32, body_end:u32,
}
impl Func { const fn empty()->Self { Self{name:[0;NAME_CAP],len:0,params:[Param::empty();PARAM_CAP],param_len:0,body_start:0,body_end:0} } }


#[derive(Clone, Copy)]
struct JsArray { items:[Value;ARRAY_LEN], len:u8 }
impl JsArray { const fn empty()->Self{Self{items:[Value::Undefined;ARRAY_LEN],len:0}} }
#[derive(Clone, Copy)]
struct ObjProp { key:[u8;NAME_CAP], len:u8, val:Value }
impl ObjProp { const fn empty()->Self{Self{key:[0;NAME_CAP],len:0,val:Value::Undefined}} }
#[derive(Clone, Copy)]
struct JsObject { props:[ObjProp;PROP_CAP], len:u8 }
impl JsObject { const fn empty()->Self{Self{props:[ObjProp::empty();PROP_CAP],len:0}} }

#[derive(Clone, Copy)]
struct JsString { buf:[u8;STR_LEN], len:u16 }
impl JsString { const fn empty()->Self { Self{buf:[0;STR_LEN],len:0} } }

struct Dialog { alert_pending:bool, alert:[u8;DIALOG_CAP], alert_len:usize, prompt:[u8;DIALOG_CAP], prompt_len:usize, response:[u8;DIALOG_CAP], response_len:usize, response_ready:bool }
impl Dialog { const fn new()->Self { Self{alert_pending:false,alert:[0;DIALOG_CAP],alert_len:0,prompt:[0;DIALOG_CAP],prompt_len:0,response:[0;DIALOG_CAP],response_len:0,response_ready:false} } }
static DIALOG: SpinLock<Dialog> = SpinLock::new(Dialog::new());

pub fn last_alert_copy(out:&mut[u8])->usize { let d=DIALOG.lock();let n=d.alert_len.min(out.len());out[..n].copy_from_slice(&d.alert[..n]);n }
pub fn pending_prompt_copy(out:&mut[u8])->usize { let d=DIALOG.lock();let n=d.prompt_len.min(out.len());out[..n].copy_from_slice(&d.prompt[..n]);n }
pub fn provide_input(text:&[u8]) { let mut d=DIALOG.lock();let n=text.len().min(DIALOG_CAP);d.response[..n].copy_from_slice(&text[..n]);d.response_len=n;d.response_ready=true; }
pub fn alert_pending()->bool{DIALOG.lock().alert_pending}
pub fn dismiss_alert(){let mut d=DIALOG.lock();d.alert_pending=false;d.alert_len=0;}
pub fn clear_dialogs(){let mut d=DIALOG.lock();d.alert_pending=false;d.alert_len=0;d.prompt_len=0;d.response_len=0;d.response_ready=false;}

#[derive(Clone, Copy, PartialEq, Eq)]
enum K {
    Eof, Ident, Num, Str,
    Let, Const, Var, If, Else, True, False, Null,
    Function, Return, While, Do, For, Break, Continue,
    Typeof, New, This, Try, Catch, Throw, Switch, Case, Default, Async, Await,
    LParen,RParen,LBrace,RBrace,LBracket,RBracket,Dot,Comma,Semi,Colon,Question,
    Assign,Plus,Minus,Star,Slash,Percent,Bang,
    Eq,Ne,Lt,Gt,Le,Ge,And,Or,PlusPlus,MinusMinus,PlusAssign,MinusAssign,Arrow,
}
#[derive(Clone, Copy)] struct Tok { k:K,s:usize,e:usize }

#[derive(Clone, Copy)]
struct Lex<'a>{s:&'a[u8],p:usize,end:usize}
impl<'a> Lex<'a>{
    fn new(s:&'a[u8])->Self{Self{s,p:0,end:s.len()}}
    fn range(s:&'a[u8],p:usize,end:usize)->Self{Self{s,p:p.min(s.len()),end:end.min(s.len())}}
    fn skip(&mut self){loop{
        while self.p<self.end&&self.s[self.p].is_ascii_whitespace(){self.p+=1;}
        if self.p+1<self.end&&self.s[self.p]==b'/'&&self.s[self.p+1]==b'/'{self.p+=2;while self.p<self.end&&self.s[self.p]!=b'\n'{self.p+=1;}continue;}
        if self.p+1<self.end&&self.s[self.p]==b'/'&&self.s[self.p+1]==b'*'{self.p+=2;while self.p+1<self.end&&!(self.s[self.p]==b'*'&&self.s[self.p+1]==b'/'){self.p+=1;}self.p=(self.p+2).min(self.end);continue;}
        break;
    }}
    fn next(&mut self)->Tok{
        self.skip();let s=self.p;if s>=self.end{return Tok{k:K::Eof,s,e:s};}
        let b=self.s[self.p];self.p+=1;
        let one=|k|Tok{k,s,e:s+1};
        match b{
            b'('=>one(K::LParen),b')'=>one(K::RParen),b'{'=>one(K::LBrace),b'}'=>one(K::RBrace),b'['=>one(K::LBracket),b']'=>one(K::RBracket),b'.'=>one(K::Dot),b','=>one(K::Comma),b';'=>one(K::Semi),b':'=>one(K::Colon),b'?'=>one(K::Question),
            b'+'=>{if self.p<self.end&&self.s[self.p]==b'+'{self.p+=1;Tok{k:K::PlusPlus,s,e:self.p}}else if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;Tok{k:K::PlusAssign,s,e:self.p}}else{one(K::Plus)}},
            b'-'=>{if self.p<self.end&&self.s[self.p]==b'-'{self.p+=1;Tok{k:K::MinusMinus,s,e:self.p}}else if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;Tok{k:K::MinusAssign,s,e:self.p}}else{one(K::Minus)}},
            b'*'=>one(K::Star),b'/'=>one(K::Slash),b'%'=>one(K::Percent),
            b'!'=>{if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;}Tok{k:K::Ne,s,e:self.p}}else{one(K::Bang)}},
            b'='=>{if self.p<self.end&&self.s[self.p]==b'>'{self.p+=1;Tok{k:K::Arrow,s,e:self.p}}else if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;}Tok{k:K::Eq,s,e:self.p}}else{one(K::Assign)}},
            b'<'=>{if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;Tok{k:K::Le,s,e:self.p}}else{one(K::Lt)}},
            b'>'=>{if self.p<self.end&&self.s[self.p]==b'='{self.p+=1;Tok{k:K::Ge,s,e:self.p}}else{one(K::Gt)}},
            b'&' if self.p<self.end&&self.s[self.p]==b'&'=>{self.p+=1;Tok{k:K::And,s,e:self.p}},
            b'|' if self.p<self.end&&self.s[self.p]==b'|'=>{self.p+=1;Tok{k:K::Or,s,e:self.p}},
            b'\''|b'"'|b'`'=>{let q=b;let st=self.p;while self.p<self.end{if self.s[self.p]==b'\\'{self.p=(self.p+2).min(self.end);continue;}if self.s[self.p]==q{let e=self.p;self.p+=1;return Tok{k:K::Str,s:st,e};}self.p+=1;}Tok{k:K::Str,s:st,e:self.end}},
            b'0'..=b'9'=>{while self.p<self.end&&self.s[self.p].is_ascii_digit(){self.p+=1;}Tok{k:K::Num,s,e:self.p}},
            _ if b.is_ascii_alphabetic()||b==b'_'||b==b'$'=>{
                while self.p<self.end&&(self.s[self.p].is_ascii_alphanumeric()||matches!(self.s[self.p],b'_'|b'$')){self.p+=1;}
                let e=self.p;let w=&self.s[s..e];let k=
                    if w==b"let"{K::Let}else if w==b"const"{K::Const}else if w==b"var"{K::Var}else if w==b"if"{K::If}else if w==b"else"{K::Else}
                    else if w==b"true"{K::True}else if w==b"false"{K::False}else if w==b"null"{K::Null}else if w==b"function"{K::Function}else if w==b"return"{K::Return}
                    else if w==b"while"{K::While}else if w==b"do"{K::Do}else if w==b"for"{K::For}else if w==b"break"{K::Break}else if w==b"continue"{K::Continue}
                    else if w==b"typeof"{K::Typeof}else if w==b"new"{K::New}else if w==b"this"{K::This}else if w==b"try"{K::Try}else if w==b"catch"{K::Catch}else if w==b"throw"{K::Throw}else if w==b"switch"{K::Switch}else if w==b"case"{K::Case}else if w==b"default"{K::Default}else if w==b"async"{K::Async}else if w==b"await"{K::Await}else{K::Ident};Tok{k,s,e}
            },
            _=>one(K::Eof)
        }
    }
}

#[derive(Clone, Copy)] enum Flow { Normal, Return(Value), Break, Continue }

struct Vm<'a>{
    src:&'a[u8],domsrc:&'a[u8],doc:&'a mut Document,lex:Lex<'a>,cur:Tok,
    // These tables used to live inline in Vm and could consume a very large
    // fraction of the 512 KiB kernel stack during browser event handlers.
    // Heap-backed slices keep alert()/onclick and nested page JS stack-safe.
    vars:Box<[Var]>,var_len:usize,scope:u8,
    funcs:Box<[Func]>,func_len:usize,
    strings:Box<[JsString]>,str_next:u8,
    arrays:Box<[JsArray]>,array_next:u8,objects:Box<[JsObject]>,object_next:u8,this_value:Value,
    steps:usize,call_depth:u8,unsupported:bool,
}
impl<'a> Vm<'a>{
    fn new(js:&'a[u8],domsrc:&'a[u8],doc:&'a mut Document)->Self{let mut l=Lex::new(js);let c=l.next();Self{src:js,domsrc,doc,lex:l,cur:c,vars:vec![Var::empty();VAR_CAP].into_boxed_slice(),var_len:0,scope:0,funcs:vec![Func::empty();FUNC_CAP].into_boxed_slice(),func_len:0,strings:vec![JsString::empty();STR_CAP].into_boxed_slice(),str_next:0,arrays:vec![JsArray::empty();ARRAY_CAP].into_boxed_slice(),array_next:0,objects:vec![JsObject::empty();OBJECT_CAP].into_boxed_slice(),object_next:0,this_value:Value::Undefined,steps:0,call_depth:0,unsupported:false}}
    fn bump(&mut self){self.steps=self.steps.saturating_add(1);if self.steps>STEP_BUDGET{self.unsupported=true;self.cur.k=K::Eof;}else{self.cur=self.lex.next();}}
    fn set_pos(&mut self,p:usize,end:usize){self.lex=Lex::range(self.src,p,end);self.cur=self.lex.next();}
    fn text(&self,t:Tok)->&[u8]{&self.src[t.s.min(self.src.len())..t.e.min(self.src.len())]}
    fn truth(v:Value)->bool{match v{Value::Undefined|Value::Null=>false,Value::Bool(v)=>v,Value::Number(v)=>v!=0,Value::Str(_,n)=>n!=0,Value::Owned(_)=>true,Value::Node(_)|Value::Array(_)|Value::Object(_)|Value::Function(_)|Value::Response|Value::Storage(_)=>true}}
    fn num(v:Value)->i64{match v{Value::Number(n)=>n,Value::Bool(b)=>if b{1}else{0},Value::Null=>0,_=>0}}
    fn var_get(&self,n:&[u8])->Value{for i in (0..self.var_len).rev(){let v=&self.vars[i];if v.len as usize==n.len()&&&v.name[..v.len as usize]==n{return v.val;}}Value::Undefined}
    fn declare(&mut self,n:&[u8],val:Value){if self.var_len>=VAR_CAP{return;}let i=self.var_len;let l=n.len().min(NAME_CAP);self.vars[i].name[..l].copy_from_slice(&n[..l]);self.vars[i].len=l as u8;self.vars[i].val=val;self.vars[i].scope=self.scope;self.var_len+=1;}
    fn assign(&mut self,n:&[u8],val:Value){for i in (0..self.var_len).rev(){if self.vars[i].len as usize==n.len()&&&self.vars[i].name[..n.len()]==n{self.vars[i].val=val;return;}}self.declare(n,val);}
    fn pop_scope(&mut self,scope:u8){while self.var_len>0&&self.vars[self.var_len-1].scope>=scope{self.var_len-=1;}}
    fn alloc_string(&mut self,data:&[u8])->Value{let idx=(self.str_next as usize)%STR_CAP;self.str_next=self.str_next.wrapping_add(1);let n=data.len().min(STR_LEN);self.strings[idx].buf[..n].copy_from_slice(&data[..n]);self.strings[idx].len=n as u16;Value::Owned(idx as u8)}
    fn alloc_array(&mut self)->Option<u8>{if self.array_next as usize>=ARRAY_CAP{return None;}let i=self.array_next;self.array_next=self.array_next.saturating_add(1);self.arrays[i as usize]=JsArray::empty();Some(i)}
    fn alloc_object(&mut self)->Option<u8>{if self.object_next as usize>=OBJECT_CAP{return None;}let i=self.object_next;self.object_next=self.object_next.saturating_add(1);self.objects[i as usize]=JsObject::empty();Some(i)}
    fn object_get(&self,idx:u8,key:&[u8])->Value{let o=&self.objects[(idx as usize)%OBJECT_CAP];let mut i=0usize;while i<o.len as usize{let p=&o.props[i];if p.len as usize==key.len()&&&p.key[..p.len as usize]==key{return p.val;}i+=1;}Value::Undefined}
    fn object_set(&mut self,idx:u8,key:&[u8],val:Value)->bool{let o=&mut self.objects[(idx as usize)%OBJECT_CAP];let mut i=0usize;while i<o.len as usize{let p=&mut o.props[i];if p.len as usize==key.len()&&&p.key[..p.len as usize]==key{p.val=val;return true;}i+=1;}if o.len as usize>=PROP_CAP{return false;}let pi=o.len as usize;let p=&mut o.props[pi];let n=key.len().min(NAME_CAP);p.key[..n].copy_from_slice(&key[..n]);p.len=n as u8;p.val=val;o.len+=1;true}
    fn array_get(&self,idx:u8,n:usize)->Value{let a=&self.arrays[(idx as usize)%ARRAY_CAP];if n<a.len as usize{a.items[n]}else{Value::Undefined}}
    fn array_set(&mut self,idx:u8,n:usize,val:Value)->bool{if n>=ARRAY_LEN{return false;}let a=&mut self.arrays[(idx as usize)%ARRAY_CAP];a.items[n]=val;if n>=a.len as usize{a.len=(n+1) as u8;}true}
    fn value_to_key(&self,v:Value,out:&mut[u8])->usize{self.value_bytes(v,out)}
    fn node_text_copy(&self,node:u16,out:&mut[u8])->usize{fn rec(d:&Document,src:&[u8],n:u16,out:&mut[u8],p:&mut usize){if *p>=out.len(){return;}let x=d.nodes[n as usize];if x.kind==NodeKind::Text{let t=dom::text(d,n,src);let q=t.len().min(out.len()-*p);out[*p..*p+q].copy_from_slice(&t[..q]);*p+=q;return;}let mut c=x.first_child;while c!=NONE{rec(d,src,c,out,p);c=d.nodes[c as usize].next_sibling;}}let mut p=0usize;if (node as usize)<self.doc.node_len{rec(self.doc,self.domsrc,node,out,&mut p);}p}
    fn property_get(&mut self,v:Value,prop:&[u8])->Value{match v{
        Value::Node(n)=>{let is_video=dom::node_name(self.doc,n,self.domsrc).eq_ignore_ascii_case(b"video");if is_video&&prop==b"currentTime"{return Value::Number((crate::media::position_ms()/1000)as i64);}if is_video&&prop==b"duration"{return Value::Number((crate::media::duration_ms()/1000)as i64);}if is_video&&prop==b"paused"{return Value::Bool(!crate::media::playing());}if is_video&&prop==b"volume"{return Value::Number(crate::media::volume()as i64);}if prop==b"value"{let mut tmp=[0u8;STR_LEN];if let Some(q)=crate::dom_runtime::value_copy(n,&mut tmp){return self.alloc_string(&tmp[..q]);}if let Some(x)=dom::find_attr(self.doc,n,b"value",self.domsrc){let q=x.len().min(tmp.len());tmp[..q].copy_from_slice(&x[..q]);return self.alloc_string(&tmp[..q]);}return self.alloc_string(b"");}if prop==b"textContent"||prop==b"innerText"{let mut tmp=[0u8;STR_LEN];let q=self.node_text_copy(n,&mut tmp);return self.alloc_string(&tmp[..q]);}if prop==b"checked"{return Value::Bool(crate::dom_runtime::checked(n).unwrap_or(dom::find_attr(self.doc,n,b"checked",self.domsrc).is_some()));}if prop==b"id"||prop==b"className"{let name:&[u8]=if prop==b"id"{&b"id"[..]}else{&b"class"[..]};let mut tmp=[0u8;STR_LEN];if let Some(q)=crate::dom_runtime::get_copy(n,name,&mut tmp){return self.alloc_string(&tmp[..q]);}if let Some(x)=dom::find_attr(self.doc,n,name,self.domsrc){let q=x.len().min(tmp.len());tmp[..q].copy_from_slice(&x[..q]);return self.alloc_string(&tmp[..q]);}return self.alloc_string(b"");}if prop==b"innerHTML"{let mut tmp=[0u8;STR_LEN];let q=self.node_text_copy(n,&mut tmp);return self.alloc_string(&tmp[..q]);}if prop==b"tagName"||prop==b"nodeName"{let x=dom::node_name(self.doc,n,self.domsrc);let mut t=[0u8;64];let q=x.len().min(t.len());for i in 0..q{t[i]=x[i].to_ascii_uppercase();}return self.alloc_string(&t[..q]);}if prop==b"parentNode"{let p=self.doc.nodes[n as usize].parent;return if p==NONE{Value::Null}else{Value::Node(p)};}if prop==b"href"||prop==b"src"||prop==b"name"||prop==b"type"||prop==b"placeholder"||prop==b"title"||prop==b"role"||prop==b"aria-label"{let mut tmp=[0u8;STR_LEN];if let Some(q)=crate::dom_runtime::get_copy(n,prop,&mut tmp){return self.alloc_string(&tmp[..q]);}if let Some(x)=dom::find_attr(self.doc,n,prop,self.domsrc){let q=x.len().min(tmp.len());tmp[..q].copy_from_slice(&x[..q]);return self.alloc_string(&tmp[..q]);}return self.alloc_string(b"");}if prop==b"disabled"{return Value::Bool(crate::dom_runtime::contains_override(n,b"disabled").unwrap_or(dom::find_attr(self.doc,n,b"disabled",self.domsrc).is_some()));}Value::Undefined},
        Value::Array(i)=>{if prop==b"length"{Value::Number(self.arrays[(i as usize)%ARRAY_CAP].len as i64)}else{Value::Undefined}},
        Value::Object(i)=>self.object_get(i,prop),
        Value::Owned(i)=>{if prop==b"length"{Value::Number(self.strings[(i as usize)%STR_CAP].len as i64)}else{Value::Undefined}},
        Value::Str(_,n)=>{if prop==b"length"{Value::Number(n as i64)}else{Value::Undefined}},
        Value::Response=>{if prop==b"status"{Value::Number(crate::web_fetch::status() as i64)}else if prop==b"ok"{let s=crate::web_fetch::status();Value::Bool((200..300).contains(&s))}else{Value::Undefined}},
        _=>Value::Undefined}}
    fn property_set(&mut self,v:Value,prop:&[u8],val:Value)->bool{match v{
        Value::Node(n)=>{let is_video=dom::node_name(self.doc,n,self.domsrc).eq_ignore_ascii_case(b"video");if is_video&&prop==b"currentTime"{crate::media::seek_to(Self::num(val).max(0)as u64*1000);return true;}if is_video&&prop==b"volume"{crate::media::set_volume(Self::num(val).clamp(0,100)as u8);return true;}let mut tmp=[0u8;STR_LEN];let q=self.value_bytes(val,&mut tmp);if prop==b"value"{crate::dom_runtime::set_value(n,&tmp[..q])}else if prop==b"textContent"||prop==b"innerText"||prop==b"innerHTML"{self.doc.set_text_content(n,&tmp[..q])}else if prop==b"checked"{crate::dom_runtime::set_checked(n,Self::truth(val));true}else if prop==b"id"{crate::dom_runtime::set(n,b"id",&tmp[..q])}else if prop==b"className"{crate::dom_runtime::set(n,b"class",&tmp[..q])}else{crate::dom_runtime::set(n,prop,&tmp[..q])}},
        Value::Object(i)=>self.object_set(i,prop,val),
        _=>false}}
    fn decode_raw(&self,raw:&[u8],out:&mut[u8])->usize{let mut i=0usize;let mut p=0usize;while i<raw.len()&&p<out.len(){if raw[i]==b'\\'&&i+1<raw.len(){i+=1;let c=match raw[i]{b'n'=>b'\n',b'r'=>b'\r',b't'=>b'\t',b'b'=>8,b'f'=>12,b'0'=>0,b'\\'=>b'\\',b'\''=>b'\'',b'"'=>b'"',x=>x};out[p]=c;p+=1;i+=1;}else{out[p]=raw[i];p+=1;i+=1;}}p}
    fn value_bytes(&self,v:Value,out:&mut[u8])->usize{match v{
        Value::Str(s,n)=>{let a=s as usize;let b=a.saturating_add(n as usize).min(self.src.len());self.decode_raw(&self.src[a.min(b)..b],out)},
        Value::Owned(i)=>{let s=&self.strings[(i as usize)%STR_CAP];let n=(s.len as usize).min(out.len());out[..n].copy_from_slice(&s.buf[..n]);n},
        Value::Number(n)=>{let mut tmp=[0u8;32];let neg=n<0;let mut u=if neg{n.saturating_neg() as u64}else{n as u64};let mut q=0usize;if u==0{tmp[q]=b'0';q+=1;}while u>0&&q<tmp.len(){tmp[q]=b'0'+(u%10)as u8;q+=1;u/=10;}let mut p=0usize;if neg&&p<out.len(){out[p]=b'-';p+=1;}while q>0&&p<out.len(){q-=1;out[p]=tmp[q];p+=1;}p},
        Value::Bool(b)=>{let s: &[u8]=if b{b"true"}else{b"false"};let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Null=>{let s=b"null";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Undefined=>{let s=b"undefined";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Node(_)=>{let s=b"[object Node]";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Array(_)=>{let s=b"[object Array]";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Object(_)=>{let s=b"[object Object]";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Function(_)=>{let s=b"function";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Response=>{let s=b"[object Response]";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
        Value::Storage(_)=>{let s=b"[object Storage]";let n=s.len().min(out.len());out[..n].copy_from_slice(&s[..n]);n},
    }}
    fn equal(&self,a:Value,b:Value)->bool{match(a,b){(Value::Null,Value::Null)|(Value::Undefined,Value::Undefined)=>true,(Value::Bool(x),Value::Bool(y))=>x==y,(Value::Number(x),Value::Number(y))=>x==y,(Value::Node(x),Value::Node(y))=>x==y,_=>{let mut x=[0u8;STR_LEN];let mut y=[0u8;STR_LEN];let xn=self.value_bytes(a,&mut x);let yn=self.value_bytes(b,&mut y);xn==yn&&x[..xn]==y[..yn]}}}

    fn primary(&mut self)->Value{
        let t=self.cur;match t.k{
            K::Num=>{let mut n=0i64;for &b in self.text(t){n=n.saturating_mul(10).saturating_add((b-b'0')as i64);}self.bump();Value::Number(n)},
            K::Str=>{self.bump();Value::Str(t.s as u32,(t.e-t.s).min(u16::MAX as usize)as u16)},
            K::True=>{self.bump();Value::Bool(true)},K::False=>{self.bump();Value::Bool(false)},K::Null=>{self.bump();Value::Null},
            K::This=>{self.bump();let v=self.this_value;self.postfix(v)},
            K::Typeof=>{self.bump();let v=self.expr(7);let ty:&[u8]=match v{Value::Undefined=>b"undefined",Value::Bool(_)=>b"boolean",Value::Number(_)=>b"number",Value::Str(..)|Value::Owned(_)=>b"string",Value::Function(_)=>b"function",_=>b"object"};self.alloc_string(ty)},
            K::Await=>{self.bump();self.expr(7)},
            K::New=>{self.bump();self.primary()},
            K::LParen=>{self.bump();let v=self.expr(0);if self.cur.k==K::RParen{self.bump();}self.postfix(v)},
            K::LBracket=>{self.bump();let Some(i)=self.alloc_array()else{self.unsupported=true;return Value::Undefined;};while self.cur.k!=K::RBracket&&self.cur.k!=K::Eof{let v=self.expr(0);let n=self.arrays[i as usize].len as usize;if n<ARRAY_LEN{self.arrays[i as usize].items[n]=v;self.arrays[i as usize].len+=1;}if self.cur.k==K::Comma{self.bump();}else{break;}}if self.cur.k==K::RBracket{self.bump();}self.postfix(Value::Array(i))},
            K::LBrace=>{self.bump();let Some(i)=self.alloc_object()else{self.unsupported=true;return Value::Undefined;};while self.cur.k!=K::RBrace&&self.cur.k!=K::Eof{let kt=self.cur;if !matches!(kt.k,K::Ident|K::Str){self.unsupported=true;break;}let mut key=[0u8;NAME_CAP];let raw=self.text(kt);let kn=if kt.k==K::Str{self.decode_raw(raw,&mut key)}else{let n=raw.len().min(NAME_CAP);key[..n].copy_from_slice(&raw[..n]);n};self.bump();if self.cur.k!=K::Colon{self.unsupported=true;break;}self.bump();let v=self.expr(0);let _=self.object_set(i,&key[..kn.min(NAME_CAP)],v);if self.cur.k==K::Comma{self.bump();}else{break;}}if self.cur.k==K::RBrace{self.bump();}self.postfix(Value::Object(i))},
            K::Ident=>{
                let mut name=[0u8;NAME_CAP];let raw=self.text(t);let l=raw.len().min(NAME_CAP);name[..l].copy_from_slice(&raw[..l]);self.bump();
                if &name[..l]==b"document"{return self.document_expr();}
                if &name[..l]==b"console"{return self.console_expr();}
                if &name[..l]==b"localStorage"{return self.postfix(Value::Storage(0));}
                if &name[..l]==b"sessionStorage"{return self.postfix(Value::Storage(1));}
                if &name[..l]==b"window"||&name[..l]==b"self"||&name[..l]==b"globalThis"{let Some(i)=self.alloc_object()else{return Value::Undefined;};let _=self.object_set(i,b"innerWidth",Value::Number(1280));let _=self.object_set(i,b"innerHeight",Value::Number(720));let _=self.object_set(i,b"scrollX",Value::Number(0));let _=self.object_set(i,b"scrollY",Value::Number(0));let _=self.object_set(i,b"devicePixelRatio",Value::Number(1));let _=self.object_set(i,b"isSecureContext",Value::Bool(true));return self.postfix(Value::Object(i));}
                if &name[..l]==b"navigator"{let Some(i)=self.alloc_object()else{return Value::Undefined;};let ua=self.alloc_string(b"Mozilla/5.0 (X11; KosmOS 9.2.5; x86_64) KosmOSBrowser/8.0");let _=self.object_set(i,b"userAgent",ua);let lang=self.alloc_string(b"de-DE");let _=self.object_set(i,b"language",lang);let platform=self.alloc_string(b"x86_64");let _=self.object_set(i,b"platform",platform);let vendor=self.alloc_string(b"KosmOS");let _=self.object_set(i,b"vendor",vendor);let _=self.object_set(i,b"onLine",Value::Bool(true));let _=self.object_set(i,b"cookieEnabled",Value::Bool(true));let _=self.object_set(i,b"hardwareConcurrency",Value::Number(1));let _=self.object_set(i,b"maxTouchPoints",Value::Number(0));let _=self.object_set(i,b"webdriver",Value::Bool(false));return self.postfix(Value::Object(i));}
                if &name[..l]==b"location"{let Some(i)=self.alloc_object()else{return Value::Undefined;};let mut u=[0u8;256];let n=crate::browser::current_copy(&mut u);let href=self.alloc_string(&u[..n]);let _=self.object_set(i,b"href",href);return self.postfix(Value::Object(i));}
                if self.cur.k==K::LParen{let v=self.call_named(&name[..l]);return self.postfix(v);}
                let v=self.var_get(&name[..l]);self.postfix(v)
            },
            _=>{self.bump();Value::Undefined}
        }
    }
    fn parse_call_args(&mut self,args:&mut[Value;PARAM_CAP])->usize{
        if self.cur.k!=K::LParen{return 0;}self.bump();let mut argc=0usize;while self.cur.k!=K::RParen&&self.cur.k!=K::Eof{let v=self.expr(0);if argc<PARAM_CAP{args[argc]=v;argc+=1;}if self.cur.k==K::Comma{self.bump();}else{break;}}if self.cur.k==K::RParen{self.bump();}argc
    }
    fn method_call(&mut self,v:Value,prop:&[u8])->Value{
        let mut args=[Value::Undefined;PARAM_CAP];let argc=self.parse_call_args(&mut args);
        match v{
            Value::Node(n)=>{
                if prop==b"getAttribute"{if argc==0{return Value::Null;}let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);let mut tmp=[0u8;STR_LEN];if let Some(q)=crate::dom_runtime::get_copy(n,&key[..kn.min(NAME_CAP)],&mut tmp){return self.alloc_string(&tmp[..q]);}if let Some(x)=dom::find_attr(self.doc,n,&key[..kn.min(NAME_CAP)],self.domsrc){let q=x.len().min(tmp.len());tmp[..q].copy_from_slice(&x[..q]);return self.alloc_string(&tmp[..q]);}return Value::Null;}
                if prop==b"setAttribute"{if argc>=2{let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);let mut val=[0u8;STR_LEN];let vn=self.value_bytes(args[1],&mut val);let _=crate::dom_runtime::set(n,&key[..kn.min(NAME_CAP)],&val[..vn]);}return Value::Undefined;}
                if prop==b"removeAttribute"{if argc>=1{let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);let _=crate::dom_runtime::remove(n,&key[..kn.min(NAME_CAP)]);}return Value::Undefined;}
                if prop==b"matches"{if argc==0{return Value::Bool(false);}let mut q=[0u8;192];let qn=self.value_bytes(args[0],&mut q);return Value::Bool(dom::matches_selector(self.doc,n,&q[..qn],self.domsrc));}
                if prop==b"closest"{if argc==0{return Value::Null;}let mut q=[0u8;192];let qn=self.value_bytes(args[0],&mut q);let mut cur=n;loop{if dom::matches_selector(self.doc,cur,&q[..qn],self.domsrc){return Value::Node(cur);}let p=self.doc.nodes[cur as usize].parent;if p==NONE{break;}cur=p;}return Value::Null;}
                if prop==b"querySelector"{if argc==0{return Value::Null;}let mut q=[0u8;192];let qn=self.value_bytes(args[0],&mut q);return dom::query_selector_descendant(self.doc,n,&q[..qn],self.domsrc).map(Value::Node).unwrap_or(Value::Null);}
                if prop==b"querySelectorAll"{if argc==0{return Value::Null;}let mut q=[0u8;192];let qn=self.value_bytes(args[0],&mut q);let Some(ai)=self.alloc_array()else{return Value::Undefined;};let mut nodes=[NONE;ARRAY_LEN];let count=dom::query_selector_all_descendant(self.doc,n,&q[..qn],self.domsrc,&mut nodes);for k in 0..count{let _=self.array_set(ai,k,Value::Node(nodes[k]));}return Value::Array(ai);}
                if prop==b"appendChild"{if argc>=1{if let Value::Node(c)=args[0]{let _=self.doc.append_child(n,c);return Value::Node(c);}}return Value::Null;}
                if prop==b"removeChild"{if argc>=1{if let Value::Node(c)=args[0]{let _=self.doc.remove_child(n,c);return Value::Node(c);}}return Value::Null;}
                if dom::node_name(self.doc,n,self.domsrc).eq_ignore_ascii_case(b"video"){
                    if prop==b"play"{if !crate::media::active(){let _=crate::media::open_dom(n,self.doc,self.domsrc);}crate::media::play();return Value::Undefined;}
                    if prop==b"pause"{crate::media::pause();return Value::Undefined;}
                    if prop==b"requestFullscreen"||prop==b"webkitRequestFullscreen"{if !crate::media::active(){let _=crate::media::open_dom(n,self.doc,self.domsrc);}crate::media::set_fullscreen(true);return Value::Undefined;}
                }
                if prop==b"addEventListener"||prop==b"removeEventListener"||prop==b"focus"||prop==b"blur"||prop==b"click"||prop==b"scrollIntoView"||prop==b"remove"{return Value::Undefined;}
                Value::Undefined
            },
            Value::Array(i)=>{if prop==b"push"{let mut a=self.arrays[i as usize];for k in 0..argc{if (a.len as usize)<ARRAY_LEN{a.items[a.len as usize]=args[k];a.len+=1;}}self.arrays[i as usize]=a;return Value::Number(a.len as i64);}Value::Undefined},
            Value::Object(i)=>{if prop==b"hasOwnProperty"&&argc>0{let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);return Value::Bool(!matches!(self.object_get(i,&key[..kn.min(NAME_CAP)]),Value::Undefined));}if prop==b"addEventListener"||prop==b"removeEventListener"||prop==b"dispatchEvent"||prop==b"setTimeout"||prop==b"clearTimeout"||prop==b"requestAnimationFrame"||prop==b"cancelAnimationFrame"||prop==b"requestIdleCallback"||prop==b"cancelIdleCallback"{return Value::Number(0);}Value::Undefined},
            Value::Response=>{if prop==b"text"||prop==b"json"{let mut tmp=[0u8;STR_LEN];let n=crate::web_fetch::body_copy(&mut tmp);return self.alloc_string(&tmp[..n]);}Value::Undefined},
            Value::Storage(which)=>{if prop==b"getItem"{if argc==0{return Value::Null;}let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);let mut val=[0u8;STR_LEN];let got=if which==0{crate::web_storage::local_get(&key[..kn.min(NAME_CAP)],&mut val)}else{crate::web_storage::session_get(&key[..kn.min(NAME_CAP)],&mut val)};return got.map(|n|self.alloc_string(&val[..n])).unwrap_or(Value::Null);}if prop==b"setItem"{if argc>=2{let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);let mut val=[0u8;STR_LEN];let vn=self.value_bytes(args[1],&mut val);if which==0{let _=crate::web_storage::local_set(&key[..kn.min(NAME_CAP)],&val[..vn]);}else{let _=crate::web_storage::session_set(&key[..kn.min(NAME_CAP)],&val[..vn]);}}return Value::Undefined;}if prop==b"removeItem"{if argc>=1{let mut key=[0u8;NAME_CAP];let kn=self.value_to_key(args[0],&mut key);if which==0{crate::web_storage::local_remove(&key[..kn.min(NAME_CAP)]);}else{crate::web_storage::session_remove(&key[..kn.min(NAME_CAP)]);}}return Value::Undefined;}if prop==b"clear"{if which==0{crate::web_storage::local_clear();}else{crate::web_storage::session_clear();}return Value::Undefined;}Value::Undefined},
            _=>Value::Undefined
        }
    }
    fn postfix(&mut self,mut v:Value)->Value{
        loop{
            if self.cur.k==K::Dot{
                self.bump();let p=self.cur;if p.k!=K::Ident{break;}let mut prop=[0u8;NAME_CAP];let raw=self.text(p);let l=raw.len().min(NAME_CAP);prop[..l].copy_from_slice(&raw[..l]);self.bump();
                v=if self.cur.k==K::LParen{self.method_call(v,&prop[..l])}else{self.property_get(v,&prop[..l])};continue;
            }
            if self.cur.k==K::LBracket{
                self.bump();let key=self.expr(0);if self.cur.k==K::RBracket{self.bump();}v=match v{Value::Array(i)=>self.array_get(i,Self::num(key).max(0)as usize),Value::Object(i)=>{let mut k=[0u8;NAME_CAP];let n=self.value_to_key(key,&mut k);self.object_get(i,&k[..n.min(NAME_CAP)])},_=>Value::Undefined};continue;
            }
            break;
        }v
    }
    fn document_expr(&mut self)->Value{
        if self.cur.k!=K::Dot{return Value::Undefined;}self.bump();let m=self.cur;if m.k!=K::Ident{return Value::Undefined;}let mut method=[0u8;NAME_CAP];let raw=self.text(m);let ml=raw.len().min(NAME_CAP);method[..ml].copy_from_slice(&raw[..ml]);self.bump();
        if self.cur.k!=K::LParen{
            if &method[..ml]==b"body"{let v=dom::find_by_tag(self.doc,b"body",self.domsrc).map(Value::Node).unwrap_or(Value::Null);return self.postfix(v);}
            if &method[..ml]==b"documentElement"{let v=dom::find_by_tag(self.doc,b"html",self.domsrc).map(Value::Node).unwrap_or(Value::Null);return self.postfix(v);}
            if &method[..ml]==b"readyState"{return self.alloc_string(b"complete");}
            if &method[..ml]==b"visibilityState"{return self.alloc_string(b"visible");}
            if &method[..ml]==b"hidden"{return Value::Bool(false);}
            return Value::Undefined;
        }
        let mut args=[Value::Undefined;PARAM_CAP];let argc=self.parse_call_args(&mut args);let name=&method[..ml];
        if name==b"exitFullscreen"||name==b"webkitExitFullscreen"{crate::media::set_fullscreen(false);return Value::Undefined;}
        let result=if name==b"getElementById"||name==b"querySelector"||name==b"getElementsByTagName"||name==b"querySelectorAll"{
            if argc==0{Value::Null}else{let mut q=[0u8;192];let qn=self.value_bytes(args[0],&mut q);if name==b"getElementById"{dom::find_by_id(self.doc,&q[..qn],self.domsrc).map(Value::Node).unwrap_or(Value::Null)}else if name==b"querySelector"{dom::query_selector(self.doc,&q[..qn],self.domsrc).map(Value::Node).unwrap_or(Value::Null)}else{let Some(ai)=self.alloc_array()else{return Value::Undefined;};let mut nodes=[NONE;ARRAY_LEN];let n=if name==b"getElementsByTagName"{let mut c=0usize;let mut i=1usize;while i<self.doc.node_len&&c<nodes.len(){if self.doc.nodes[i].kind==NodeKind::Element&&dom::node_name(self.doc,i as u16,self.domsrc).eq_ignore_ascii_case(&q[..qn]){nodes[c]=i as u16;c+=1;}i+=1;}c}else{dom::query_selector_all(self.doc,&q[..qn],self.domsrc,&mut nodes)};for k in 0..n{let _=self.array_set(ai,k,Value::Node(nodes[k]));}Value::Array(ai)}}
        }else if name==b"createElement"{if argc==0{Value::Null}else{let mut q=[0u8;64];let qn=self.value_bytes(args[0],&mut q);self.doc.create_element(&q[..qn]).map(Value::Node).unwrap_or(Value::Null)}}
        else if name==b"createTextNode"{if argc==0{Value::Null}else{let mut q=[0u8;STR_LEN];let qn=self.value_bytes(args[0],&mut q);self.doc.create_text(&q[..qn]).map(Value::Node).unwrap_or(Value::Null)}}
        else if name==b"addEventListener"{Value::Undefined}else{Value::Undefined};self.postfix(result)
    }
    fn console_expr(&mut self)->Value{if self.cur.k==K::Dot{self.bump();if self.cur.k==K::Ident{self.bump();if self.cur.k==K::LParen{self.bump();let _=self.expr(0);while self.cur.k==K::Comma{self.bump();let _=self.expr(0);}if self.cur.k==K::RParen{self.bump();}}}}Value::Undefined}
    fn call_named(&mut self,name:&[u8])->Value{
        if self.cur.k!=K::LParen{return Value::Undefined;}self.bump();let mut args=[Value::Undefined;PARAM_CAP];let mut argc=0usize;while self.cur.k!=K::RParen&&self.cur.k!=K::Eof{let v=self.expr(0);if argc<PARAM_CAP{args[argc]=v;argc+=1;}if self.cur.k==K::Comma{self.bump();}else{break;}}if self.cur.k==K::RParen{self.bump();}
        if name==b"alert"{let v=if argc>0{args[0]}else{Value::Undefined};let mut tmp=[0u8;DIALOG_CAP];let n=self.value_bytes(v,&mut tmp);let mut d=DIALOG.lock();d.alert[..n].copy_from_slice(&tmp[..n]);d.alert_len=n;d.alert_pending=true;return Value::Undefined;}
        if name==b"input"||name==b"prompt"{let mut tmp=[0u8;DIALOG_CAP];let n=if argc>0{self.value_bytes(args[0],&mut tmp)}else{0};let (resp,rn,ready)={let mut d=DIALOG.lock();d.prompt[..n].copy_from_slice(&tmp[..n]);d.prompt_len=n;let rn=d.response_len;let mut r=[0u8;DIALOG_CAP];if rn>0{r[..rn].copy_from_slice(&d.response[..rn]);}let ready=d.response_ready;d.response_ready=false;d.response_len=0;(r,rn,ready)};return if ready{self.alloc_string(&resp[..rn])}else{self.alloc_string(b"")};}
        if name==b"parseInt"{if argc==0{return Value::Number(0);}let mut tmp=[0u8;64];let n=self.value_bytes(args[0],&mut tmp);let mut i=0usize;while i<n&&tmp[i].is_ascii_whitespace(){i+=1;}let neg=i<n&&tmp[i]==b'-';if neg{i+=1;}let mut v=0i64;while i<n&&tmp[i].is_ascii_digit(){v=v.saturating_mul(10).saturating_add((tmp[i]-b'0')as i64);i+=1;}return Value::Number(if neg{-v}else{v});}
        if name==b"fetch"{
            if argc==0{return Value::Undefined;}
            let mut raw=[0u8;512];let rn=self.value_bytes(args[0],&mut raw);
            let mut abs=[0u8;256];let an=if raw[..rn].starts_with(b"https://"){let q=rn.min(abs.len());abs[..q].copy_from_slice(&raw[..q]);q}else{crate::browser::resolve_url(&raw[..rn],&mut abs).unwrap_or(0)};
            if an==0{return Value::Undefined;}let Ok(u)=core::str::from_utf8(&abs[..an])else{return Value::Undefined;};
            let mut post=false;let mut body=[0u8;8192];let mut bn=0usize;let mut ct=[0u8;128];let mut ctn=0usize;
            if argc>1{if let Value::Object(o)=args[1]{
                let mv=self.object_get(o,b"method");let mut mb=[0u8;16];let mn=self.value_bytes(mv,&mut mb);post=mb[..mn].eq_ignore_ascii_case(b"POST");
                let bv=self.object_get(o,b"body");if !matches!(bv,Value::Undefined|Value::Null){let cap=body.len();bn=self.value_bytes(bv,&mut body).min(cap);}
                if let Value::Object(h)=self.object_get(o,b"headers"){let mut v=self.object_get(h,b"Content-Type");if matches!(v,Value::Undefined){v=self.object_get(h,b"content-type");}let cap=ct.len();ctn=self.value_bytes(v,&mut ct).min(cap);}
            }}
            if post{let cts=if ctn==0{"application/json"}else{core::str::from_utf8(&ct[..ctn]).unwrap_or("application/octet-stream")};return if crate::web_fetch::fetch_post(u,&body[..bn],cts).is_ok(){Value::Response}else{Value::Undefined};}
            return if crate::web_fetch::fetch(u).is_ok(){Value::Response}else{Value::Undefined};
        }
        if name==b"setTimeout"||name==b"clearTimeout"||name==b"setInterval"||name==b"clearInterval"||name==b"requestAnimationFrame"||name==b"cancelAnimationFrame"||name==b"requestIdleCallback"||name==b"cancelIdleCallback"||name==b"queueMicrotask"{return Value::Number(0);}
        if name==b"matchMedia"{let Some(i)=self.alloc_object()else{return Value::Undefined;};let _=self.object_set(i,b"matches",Value::Bool(false));let media=if argc>0{let mut q=[0u8;STR_LEN];let n=self.value_bytes(args[0],&mut q);self.alloc_string(&q[..n])}else{self.alloc_string(b"")};let _=self.object_set(i,b"media",media);return Value::Object(i);}
        if name==b"getComputedStyle"{let Some(i)=self.alloc_object()else{return Value::Undefined;};let disp=self.alloc_string(b"block");let _=self.object_set(i,b"display",disp);let vis=self.alloc_string(b"visible");let _=self.object_set(i,b"visibility",vis);return Value::Object(i);}
        if name==b"String"{let mut b=[0u8;STR_LEN];let n=if argc>0{self.value_bytes(args[0],&mut b)}else{0};return self.alloc_string(&b[..n]);}
        if name==b"Number"{return Value::Number(if argc>0{Self::num(args[0])}else{0});}
        if name==b"Boolean"{return Value::Bool(argc>0&&Self::truth(args[0]));}
        let mut fi=None;for i in 0..self.func_len{let f=&self.funcs[i];if f.len as usize==name.len()&&&f.name[..f.len as usize]==name{fi=Some(i);break;}}let Some(i)=fi else{return Value::Undefined;};if self.call_depth>=CALL_DEPTH_MAX{return Value::Undefined;}let f=self.funcs[i];self.call_depth+=1;self.scope=self.scope.saturating_add(1);let local_scope=self.scope;for p in 0..f.param_len as usize{let prm=&f.params[p];self.declare(&prm.name[..prm.len as usize],if p<argc{args[p]}else{Value::Undefined});}let flow=self.exec_range(f.body_start as usize,f.body_end as usize);self.pop_scope(local_scope);self.scope=self.scope.saturating_sub(1);self.call_depth=self.call_depth.saturating_sub(1);match flow{Flow::Return(v)=>v,_=>Value::Undefined}
    }
    fn prec(k:K)->u8{match k{K::Or=>1,K::And=>2,K::Eq|K::Ne=>3,K::Lt|K::Gt|K::Le|K::Ge=>4,K::Plus|K::Minus=>5,K::Star|K::Slash|K::Percent=>6,_=>0}}
    fn expr(&mut self,min:u8)->Value{
        let mut left=if self.cur.k==K::Bang{self.bump();Value::Bool(!Self::truth(self.expr(7)))}else if self.cur.k==K::Minus{self.bump();Value::Number(-Self::num(self.expr(7)))}else{self.primary()};
        loop{let p=Self::prec(self.cur.k);if p<min||p==0{break;}let op=self.cur.k;self.bump();let right=self.expr(p+1);left=match op{
            K::Plus=>{if matches!(left,Value::Str(..)|Value::Owned(_))||matches!(right,Value::Str(..)|Value::Owned(_)){let mut a=[0u8;STR_LEN];let mut b=[0u8;STR_LEN];let an=self.value_bytes(left,&mut a);let bn=self.value_bytes(right,&mut b);let mut c=[0u8;STR_LEN];let mut n=an.min(STR_LEN);c[..n].copy_from_slice(&a[..n]);let add=bn.min(STR_LEN-n);c[n..n+add].copy_from_slice(&b[..add]);n+=add;self.alloc_string(&c[..n])}else{Value::Number(Self::num(left).saturating_add(Self::num(right)))}}
            K::Minus=>Value::Number(Self::num(left).saturating_sub(Self::num(right))),K::Star=>Value::Number(Self::num(left).saturating_mul(Self::num(right))),K::Slash=>{let r=Self::num(right);Value::Number(if r==0{0}else{Self::num(left)/r})},K::Percent=>{let r=Self::num(right);Value::Number(if r==0{0}else{Self::num(left)%r})},
            K::Eq=>Value::Bool(self.equal(left,right)),K::Ne=>Value::Bool(!self.equal(left,right)),K::Lt=>Value::Bool(Self::num(left)<Self::num(right)),K::Gt=>Value::Bool(Self::num(left)>Self::num(right)),K::Le=>Value::Bool(Self::num(left)<=Self::num(right)),K::Ge=>Value::Bool(Self::num(left)>=Self::num(right)),K::And=>Value::Bool(Self::truth(left)&&Self::truth(right)),K::Or=>Value::Bool(Self::truth(left)||Self::truth(right)),_=>left};
        }left
    }
    fn find_matching(&self,open:usize,oc:u8,cc:u8)->Option<usize>{let mut d=0usize;let mut i=open;let mut quote=0u8;while i<self.src.len(){let c=self.src[i];if quote!=0{if c==b'\\'{i=i.saturating_add(2);continue;}if c==quote{quote=0;}i+=1;continue;}if c==b'\''||c==b'"'||c==b'`'{quote=c;i+=1;continue;}if c==oc{d+=1;}else if c==cc{d=d.saturating_sub(1);if d==0{return Some(i);}}i+=1;}None}
    fn stmt_span(&self,start:usize)->(usize,usize,usize){if start>=self.src.len(){return(start,start,start);}if self.src[start]==b'{'{if let Some(c)=self.find_matching(start,b'{',b'}'){return(start+1,c,c+1);}}let mut i=start;let mut p=0usize;let mut b=0usize;let mut quote=0u8;while i<self.src.len(){let c=self.src[i];if quote!=0{if c==b'\\'{i=i.saturating_add(2);continue;}if c==quote{quote=0;}i+=1;continue;}if c==b'\''||c==b'"'{quote=c;}else if c==b'('{p+=1}else if c==b')'{p=p.saturating_sub(1)}else if c==b'{'{b+=1}else if c==b'}'{if b==0{return(start,i,i)}b-=1}else if c==b';'&&p==0&&b==0{return(start,i+1,i+1);}i+=1;}(start,i,i)}
    fn eval_range(&mut self,a:usize,b:usize)->Value{let save_lex=self.lex;let save_cur=self.cur;self.set_pos(a,b);let v=self.expr(0);self.lex=save_lex;self.cur=save_cur;v}
    fn exec_range(&mut self,a:usize,b:usize)->Flow{let save_lex=self.lex;let save_cur=self.cur;self.set_pos(a,b);let mut f=Flow::Normal;while self.cur.k!=K::Eof&&!self.unsupported{f=self.statement();if !matches!(f,Flow::Normal){break;}}self.lex=save_lex;self.cur=save_cur;f}
    fn skip_stmt(&mut self){let start=self.cur.s;let(_,_,after)=self.stmt_span(start);self.set_pos(after,self.lex.end);}
    fn trim_range(&self,mut a:usize,mut b:usize)->(usize,usize){while a<b&&self.src[a].is_ascii_whitespace(){a+=1;}while b>a&&self.src[b-1].is_ascii_whitespace(){b-=1;}(a,b)}
    fn assignment_pos(&self,a:usize,b:usize)->Option<usize>{
        let mut i=a;let mut par=0usize;let mut br=0usize;let mut brace=0usize;let mut q=0u8;
        while i<b{let c=self.src[i];if q!=0{if c==b'\\'{i=i.saturating_add(2);continue;}if c==q{q=0;}i+=1;continue;}if c==b'\''||c==b'"'{q=c;i+=1;continue;}match c{b'('=>par+=1,b')'=>par=par.saturating_sub(1),b'['=>br+=1,b']'=>br=br.saturating_sub(1),b'{'=>brace+=1,b'}'=>brace=brace.saturating_sub(1),b'=' if par==0&&br==0&&brace==0=>{let prev=if i>a{self.src[i-1]}else{0};let next=if i+1<b{self.src[i+1]}else{0};if prev!=b'='&&prev!=b'!'&&prev!=b'<'&&prev!=b'>'&&prev!=b'+'&&prev!=b'-'&&next!=b'='&&next!=b'>'{return Some(i);}},_=>{}}i+=1;}None
    }
    fn last_top_dot(&self,a:usize,b:usize)->Option<usize>{let mut i=a;let mut par=0usize;let mut br=0usize;let mut q=0u8;let mut last=None;while i<b{let c=self.src[i];if q!=0{if c==b'\\'{i=i.saturating_add(2);continue;}if c==q{q=0;}i+=1;continue;}if c==b'\''||c==b'"'{q=c;}else if c==b'('{par+=1;}else if c==b')'{par=par.saturating_sub(1);}else if c==b'['{br+=1;}else if c==b']'{br=br.saturating_sub(1);}else if c==b'.'&&par==0&&br==0{last=Some(i);}i+=1;}last}
    fn last_index(&self,a:usize,b:usize)->Option<(usize,usize)>{if b<=a||self.src[b-1]!=b']'{return None;}let mut i=a;let mut par=0usize;let mut q=0u8;let mut open=None;while i<b{let c=self.src[i];if q!=0{if c==b'\\'{i=i.saturating_add(2);continue;}if c==q{q=0;}i+=1;continue;}if c==b'\''||c==b'"'{q=c;}else if c==b'('{par+=1;}else if c==b')'{par=par.saturating_sub(1);}else if c==b'['&&par==0{open=Some(i);}i+=1;}open.map(|x|(x,b-1))}
    fn try_assignment_stmt(&mut self,start:usize,end:usize)->bool{
        let(mut a,mut b)=self.trim_range(start,end);if b>a&&self.src[b-1]==b';'{b-=1;let t=self.trim_range(a,b);a=t.0;b=t.1;}let Some(eq)=self.assignment_pos(a,b)else{return false;};let(la,lb)=self.trim_range(a,eq);let(ra,rb)=self.trim_range(eq+1,b);if la>=lb{return false;}let val=self.eval_range(ra,rb);
        if self.src[la].is_ascii_alphabetic()||matches!(self.src[la],b'_'|b'$'){
            if self.src[la..lb].iter().all(|c|c.is_ascii_alphanumeric()||matches!(*c,b'_'|b'$')){let mut name=[0u8;NAME_CAP];let n=(lb-la).min(NAME_CAP);name[..n].copy_from_slice(&self.src[la..la+n]);self.assign(&name[..n],val);return true;}
        }
        if let Some(dot)=self.last_top_dot(la,lb){let(pa,pb)=self.trim_range(dot+1,lb);if pa<pb&&self.src[pa..pb].iter().all(|c|c.is_ascii_alphanumeric()||matches!(*c,b'_'|b'$')){let mut prop=[0u8;NAME_CAP];let n=(pb-pa).min(NAME_CAP);prop[..n].copy_from_slice(&self.src[pa..pa+n]);let base=self.eval_range(la,dot);return self.property_set(base,&prop[..n],val);}}
        if let Some((open,close))=self.last_index(la,lb){let base=self.eval_range(la,open);let key=self.eval_range(open+1,close);return match base{Value::Array(i)=>self.array_set(i,Self::num(key).max(0)as usize,val),Value::Object(i)=>{let mut k=[0u8;NAME_CAP];let n=self.value_to_key(key,&mut k);self.object_set(i,&k[..n.min(NAME_CAP)],val)},_=>false};}
        false
    }
    fn parse_function(&mut self)->Flow{
        self.bump();if self.cur.k!=K::Ident{self.skip_stmt();return Flow::Normal;}let nm=self.cur;let mut f=Func::empty();let raw=self.text(nm);let nl=raw.len().min(NAME_CAP);f.name[..nl].copy_from_slice(&raw[..nl]);f.len=nl as u8;self.bump();if self.cur.k!=K::LParen{self.skip_stmt();return Flow::Normal;}self.bump();while self.cur.k!=K::RParen&&self.cur.k!=K::Eof{if self.cur.k==K::Ident&&(f.param_len as usize)<PARAM_CAP{let raw=self.text(self.cur);let i=f.param_len as usize;let l=raw.len().min(NAME_CAP);f.params[i].name[..l].copy_from_slice(&raw[..l]);f.params[i].len=l as u8;f.param_len+=1;self.bump();}else{self.bump();}if self.cur.k==K::Comma{self.bump();}}if self.cur.k==K::RParen{self.bump();}if self.cur.k!=K::LBrace{self.skip_stmt();return Flow::Normal;}let open=self.cur.s;let Some(close)=self.find_matching(open,b'{',b'}')else{self.unsupported=true;return Flow::Normal;};f.body_start=(open+1)as u32;f.body_end=close as u32;if self.func_len<FUNC_CAP{self.funcs[self.func_len]=f;self.func_len+=1;}self.set_pos(close+1,self.lex.end);Flow::Normal
    }
    fn statement(&mut self)->Flow{
        if self.unsupported{return Flow::Normal;}match self.cur.k{
            K::Let|K::Const|K::Var=>{self.bump();if self.cur.k!=K::Ident{self.skip_stmt();return Flow::Normal;}let t=self.cur;let mut name=[0u8;NAME_CAP];let l=(t.e-t.s).min(NAME_CAP);name[..l].copy_from_slice(&self.src[t.s..t.s+l]);self.bump();let v=if self.cur.k==K::Assign{self.bump();self.expr(0)}else{Value::Undefined};self.declare(&name[..l],v);if self.cur.k==K::Semi{self.bump();}Flow::Normal},
            K::Function=>self.parse_function(),
            K::Async=>{self.bump();if self.cur.k==K::Function{self.parse_function()}else{Flow::Normal}},
            K::Try=>{self.bump();let(a,b,after)=self.stmt_span(self.cur.s);let f=self.exec_range(a,b);self.set_pos(after,self.lex.end);if self.cur.k==K::Catch{self.bump();if self.cur.k==K::LParen{let open=self.cur.s;if let Some(close)=self.find_matching(open,b'(',b')'){self.set_pos(close+1,self.lex.end);}}let(_,_,end)=self.stmt_span(self.cur.s);self.set_pos(end,self.lex.end);}f},
            K::Throw=>{self.skip_stmt();Flow::Normal},
            K::Switch=>{self.skip_stmt();Flow::Normal},
            K::Case|K::Default|K::Catch=>{self.skip_stmt();Flow::Normal},
            K::Return=>{self.bump();let v=if matches!(self.cur.k,K::Semi|K::RBrace|K::Eof){Value::Undefined}else{self.expr(0)};if self.cur.k==K::Semi{self.bump();}Flow::Return(v)},
            K::Break=>{self.bump();if self.cur.k==K::Semi{self.bump();}Flow::Break},K::Continue=>{self.bump();if self.cur.k==K::Semi{self.bump();}Flow::Continue},
            K::If=>{self.bump();if self.cur.k!=K::LParen{self.unsupported=true;return Flow::Normal;}let open=self.cur.s;let Some(close)=self.find_matching(open,b'(',b')')else{self.unsupported=true;return Flow::Normal;};let cond=Self::truth(self.eval_range(open+1,close));self.set_pos(close+1,self.lex.end);let start=self.cur.s;let(a,b,after)=self.stmt_span(start);self.set_pos(after,self.lex.end);let mut flow=if cond{self.exec_range(a,b)}else{Flow::Normal};if self.cur.k==K::Else{self.bump();let s=self.cur.s;let(ea,eb,eafter)=self.stmt_span(s);self.set_pos(eafter,self.lex.end);if !cond{flow=self.exec_range(ea,eb);}}flow},
            K::While=>{self.bump();if self.cur.k!=K::LParen{self.unsupported=true;return Flow::Normal;}let open=self.cur.s;let Some(close)=self.find_matching(open,b'(',b')')else{self.unsupported=true;return Flow::Normal;};self.set_pos(close+1,self.lex.end);let(a,b,after)=self.stmt_span(self.cur.s);self.set_pos(after,self.lex.end);let mut loops=0usize;while Self::truth(self.eval_range(open+1,close))&&!self.unsupported&&loops<LOOP_BUDGET{loops+=1;match self.exec_range(a,b){Flow::Return(v)=>return Flow::Return(v),Flow::Break=>break,Flow::Continue|Flow::Normal=>{}}}Flow::Normal},
            K::Do=>{self.bump();let(a,b,after)=self.stmt_span(self.cur.s);self.set_pos(after,self.lex.end);if self.cur.k!=K::While{return Flow::Normal;}self.bump();if self.cur.k!=K::LParen{return Flow::Normal;}let open=self.cur.s;let Some(close)=self.find_matching(open,b'(',b')')else{return Flow::Normal;};let end=(close+1).min(self.src.len());self.set_pos(end,self.lex.end);if self.cur.k==K::Semi{self.bump();}let mut loops=0usize;loop{loops+=1;match self.exec_range(a,b){Flow::Return(v)=>return Flow::Return(v),Flow::Break=>break,Flow::Continue|Flow::Normal=>{}}if loops>=LOOP_BUDGET||!Self::truth(self.eval_range(open+1,close))||self.unsupported{break;}}Flow::Normal},
            K::For=>{self.bump();if self.cur.k!=K::LParen{return Flow::Normal;}let open=self.cur.s;let Some(close)=self.find_matching(open,b'(',b')')else{return Flow::Normal;};let inside=&self.src[open+1..close];let mut semi=[usize::MAX;2];let mut sc=0usize;let mut d=0usize;let mut q=0u8;let mut i=0usize;while i<inside.len()&&sc<2{let c=inside[i];if q!=0{if c==b'\\'{i+=2;continue;}if c==q{q=0;}}else if c==b'\''||c==b'"'{q=c;}else if c==b'('||c==b'['||c==b'{'{d+=1;}else if c==b')'||c==b']'||c==b'}'{d=d.saturating_sub(1);}else if c==b';'&&d==0{semi[sc]=open+1+i;sc+=1;}i+=1;}if sc<2{self.unsupported=true;return Flow::Normal;}let init_a=open+1;let init_b=semi[0];let cond_a=semi[0]+1;let cond_b=semi[1];let step_a=semi[1]+1;let step_b=close;let _=self.exec_range(init_a,init_b);self.set_pos(close+1,self.lex.end);let(a,b,after)=self.stmt_span(self.cur.s);self.set_pos(after,self.lex.end);let mut loops=0usize;while (cond_a>=cond_b||Self::truth(self.eval_range(cond_a,cond_b)))&&!self.unsupported&&loops<LOOP_BUDGET{loops+=1;match self.exec_range(a,b){Flow::Return(v)=>return Flow::Return(v),Flow::Break=>break,Flow::Continue|Flow::Normal=>{}}let _=self.exec_range(step_a,step_b);}Flow::Normal},
            K::LBrace=>{let open=self.cur.s;let Some(close)=self.find_matching(open,b'{',b'}')else{self.unsupported=true;return Flow::Normal;};self.set_pos(close+1,self.lex.end);self.exec_range(open+1,close)},
            K::Ident=>{let stmt_start=self.cur.s;let(_,_,stmt_after)=self.stmt_span(stmt_start);if self.try_assignment_stmt(stmt_start,stmt_after){self.set_pos(stmt_after,self.lex.end);return Flow::Normal;}let t=self.cur;let mut name=[0u8;NAME_CAP];let raw=self.text(t);let l=raw.len().min(NAME_CAP);name[..l].copy_from_slice(&raw[..l]);let save=self.lex;self.bump();match self.cur.k{
                K::PlusAssign=>{self.bump();let v=Self::num(self.var_get(&name[..l])).saturating_add(Self::num(self.expr(0)));self.assign(&name[..l],Value::Number(v));},
                K::MinusAssign=>{self.bump();let v=Self::num(self.var_get(&name[..l])).saturating_sub(Self::num(self.expr(0)));self.assign(&name[..l],Value::Number(v));},
                K::PlusPlus=>{self.bump();let v=Self::num(self.var_get(&name[..l])).saturating_add(1);self.assign(&name[..l],Value::Number(v));},
                K::MinusMinus=>{self.bump();let v=Self::num(self.var_get(&name[..l])).saturating_sub(1);self.assign(&name[..l],Value::Number(v));},
                _=>{self.lex=save;self.cur=t;let _=self.expr(0);}
            }if self.cur.k==K::Semi{self.bump();}Flow::Normal},
            K::Semi=>{self.bump();Flow::Normal},K::Eof=>Flow::Normal,
            _=>{let _=self.expr(0);if self.cur.k==K::Semi{self.bump();}Flow::Normal}
        }
    }
    fn run(&mut self)->bool{while self.cur.k!=K::Eof&&!self.unsupported{let f=self.statement();if matches!(f,Flow::Return(_)|Flow::Break|Flow::Continue){break;}}!self.unsupported}
}

pub fn execute_inline_scripts(src:&[u8],doc:&mut Document)->usize{
    let mut done=0usize;let mut attempted=0usize;let mut page_bytes=0usize;let initial_len=doc.node_len;let mut n=1usize;
    while n<initial_len{
        let is_script=doc.nodes[n].kind==NodeKind::Element&&dom::node_name(doc,n as u16,src).eq_ignore_ascii_case(b"script")&&dom::find_attr(doc,n as u16,b"src",src).is_none();
        if is_script{let c=doc.nodes[n].first_child;if c!=NONE{if let Some((a,b))=dom::source_text_range(doc,c,src.len()){let js=&src[a..b];
            if !js.is_empty()&&js.len()<=INLINE_SCRIPT_MAX_BYTES&&attempted<INLINE_PAGE_MAX_SCRIPTS&&page_bytes.saturating_add(js.len())<=INLINE_PAGE_MAX_BYTES{
                attempted+=1;page_bytes=page_bytes.saturating_add(js.len());let mut vm=Vm::new(js,src,doc);if vm.run(){done+=1;}
            }
        }}}
        n+=1;
    }done
}

/// Execute a bounded inline event handler. Page-local function declarations are
/// loaded first, then the named no-argument function is invoked. Direct
/// alert()/input()/prompt() handlers are interpreted directly.
pub fn execute_event_handler(src:&[u8],doc:&mut Document,handler:&[u8])->bool{
    let mut a=0usize;while a<handler.len()&&handler[a].is_ascii_whitespace(){a+=1;}let mut e=a;while e<handler.len()&&(handler[e].is_ascii_alphanumeric()||matches!(handler[e],b'_'|b'$')){e+=1;}if e==a{return false;}let name=&handler[a..e];
    if name==b"alert"||name==b"input"||name==b"prompt"{let mut vm=Vm::new(handler,src,doc);return vm.run();}
    let initial_len=doc.node_len;let mut n=1usize;let mut attempted=0usize;let mut page_bytes=0usize;
    while n<initial_len{
        let is_script=doc.nodes[n].kind==NodeKind::Element&&dom::node_name(doc,n as u16,src).eq_ignore_ascii_case(b"script")&&dom::find_attr(doc,n as u16,b"src",src).is_none();
        if is_script{let c=doc.nodes[n].first_child;if c!=NONE{if let Some((sa,sb))=dom::source_text_range(doc,c,src.len()){let js=&src[sa..sb];
            if !js.is_empty()&&js.len()<=INLINE_SCRIPT_MAX_BYTES&&attempted<INLINE_PAGE_MAX_SCRIPTS&&page_bytes.saturating_add(js.len())<=INLINE_PAGE_MAX_BYTES{
                attempted+=1;page_bytes=page_bytes.saturating_add(js.len());let mut vm=Vm::new(js,src,doc);let _=vm.run();let mut found=false;for i in 0..vm.func_len{let f=&vm.funcs[i];if f.len as usize==name.len()&&&f.name[..f.len as usize]==name{found=true;break;}}if found{let _=vm.call_named_direct(name);return !vm.unsupported;}
            }
        }}}
        n+=1;
    }false
}

impl<'a> Vm<'a>{
    fn call_named_direct(&mut self,name:&[u8])->Value{
        let mut fi=None;for i in 0..self.func_len{let f=&self.funcs[i];if f.len as usize==name.len()&&&f.name[..f.len as usize]==name{fi=Some(i);break;}}let Some(i)=fi else{return Value::Undefined;};let f=self.funcs[i];if self.call_depth>=CALL_DEPTH_MAX{return Value::Undefined;}self.call_depth+=1;self.scope=self.scope.saturating_add(1);let local=self.scope;let flow=self.exec_range(f.body_start as usize,f.body_end as usize);self.pop_scope(local);self.scope=self.scope.saturating_sub(1);self.call_depth=self.call_depth.saturating_sub(1);match flow{Flow::Return(v)=>v,_=>Value::Undefined}
    }
}
