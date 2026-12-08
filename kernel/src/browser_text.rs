//! Bounded, allocation-free HTML -> readable text preview.
//! Deliberately NOT a full browser layout/CSS/JavaScript implementation.
//! WebAccess retains the original HTTP body separately (SRC/RAW).
#![allow(dead_code)]

#[inline]
fn same_ascii(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}
fn put(out: &mut [u8], len: &mut usize, b: u8) {
    if *len < out.len() { out[*len] = b; *len += 1; }
}
fn newline(out: &mut [u8], len: &mut usize) {
    while *len > 0 && out[*len-1] == b' ' { *len -= 1; }
    if *len > 0 && out[*len-1] != b'\n' { put(out,len,b'\n'); }
}
fn space(out: &mut [u8], len: &mut usize) {
    if *len > 0 && out[*len-1] != b' ' && out[*len-1] != b'\n' { put(out,len,b' '); }
}
fn word(out:&mut[u8],len:&mut usize,v:&[u8]) {
    for &b in v { put(out,len,b); }
}
fn entity(input: &[u8], out:&mut[u8], len:&mut usize) -> Option<usize> {
    let end=input.iter().take(12).position(|&c| c==b';')?;
    let code=&input[..end];
    let replacement: &[u8]=if same_ascii(code,b"amp"){b"&"}
    else if same_ascii(code,b"lt"){b"<"}
    else if same_ascii(code,b"gt"){b">"}
    else if same_ascii(code,b"quot"){b"\""}
    else if same_ascii(code,b"apos")||same_ascii(code,b"#39"){b"'"}
    else if same_ascii(code,b"nbsp"){b" "}
    else if same_ascii(code,b"mdash")||same_ascii(code,b"ndash"){b"-"}
    else if same_ascii(code,b"bull"){b"*"}
    else if same_ascii(code,b"auml"){b"ae"}
    else if same_ascii(code,b"ouml"){b"oe"}
    else if same_ascii(code,b"uuml"){b"ue"}
    else if same_ascii(code,b"szlig"){b"ss"}
    else if code.first()==Some(&b'#') {
        let hex=code.get(1)==Some(&b'x')||code.get(1)==Some(&b'X');
        let digits=if hex{&code[2..]}else{&code[1..]};
        let radix=if hex{16}else{10};
        let mut number=0u32;
        if digits.is_empty(){return None;}
        for &d in digits {
            let v=match d {b'0'..=b'9'=>(d-b'0')as u32,b'a'..=b'f' if hex=>(d-b'a'+10)as u32,b'A'..=b'F' if hex=>(d-b'A'+10)as u32,_=>return None};
            number=number.checked_mul(radix)?.checked_add(v)?;
        }
        if number==160 {b" "} else if (32..=126).contains(&number) {
            put(out,len,number as u8); return Some(end+1);
        }else{b"?"}
    }else{return None};
    word(out,len,replacement);
    Some(end+1)
}

pub fn readable_text(input:&[u8], is_html:bool, out:&mut[u8]) -> usize {
    let mut n=0usize;
    let mut i=0usize;
    // `hidden` is a tag name; ignore JS and CSS, including their inner text.
    let mut hidden: Option<&[u8]>=None;
    while i<input.len() && n<out.len() {
        let b=input[i];
        if is_html && b==b'<' {
            if input[i..].starts_with(b"<!--") {
                let mut p=i+4;
                while p+2<input.len() && &input[p..p+3]!=b"-->" { p+=1; }
                i=if p+2<input.len(){p+3}else{input.len()}; continue;
            }
            let mut close=i+1;
            let mut quoted=0u8;
            while close<input.len() {
                let c=input[close];
                if quoted!=0 {if c==quoted{quoted=0;}}
                else if c==b'\''||c==b'"' {quoted=c;}
                else if c==b'>' {break;}
                close+=1;
            }
            if close==input.len() {break;}
            let mut p=i+1;
            let is_end=if input.get(p)==Some(&b'/'){p+=1;true}else{false};
            while p<close && input[p].is_ascii_whitespace(){p+=1;}
            let start=p;
            while p<close && (input[p].is_ascii_alphanumeric()||input[p]==b'-'){p+=1;}
            let tag=&input[start..p];
            if let Some(skip)=hidden {
                if is_end && same_ascii(tag,skip) {hidden=None;newline(out,&mut n);}
            } else if !is_end && (same_ascii(tag,b"script")||same_ascii(tag,b"style")||same_ascii(tag,b"svg")) {
                hidden=Some(tag);
            } else if same_ascii(tag,b"br")||same_ascii(tag,b"p")||same_ascii(tag,b"div")||same_ascii(tag,b"li")
                ||same_ascii(tag,b"section")||same_ascii(tag,b"article")||same_ascii(tag,b"h1")
                ||same_ascii(tag,b"h2")||same_ascii(tag,b"h3")||same_ascii(tag,b"h4")
                ||same_ascii(tag,b"tr")||same_ascii(tag,b"title") {
                newline(out,&mut n);
                if !is_end && same_ascii(tag,b"li") {word(out,&mut n,b"* ");}
            } else if !is_end && same_ascii(tag,b"td") { space(out,&mut n); }
            i=close+1;
            continue;
        }
        if hidden.is_some() {i+=1;continue;}
        if is_html && b==b'&' {
            if let Some(consumed)=entity(&input[i+1..],out,&mut n) {i+=consumed+1;continue;}
        }
        if b==b'\n'||b==b'\r'||b==b'\t'||b==b' ' {space(out,&mut n);}
        else if (0x20..=0x7e).contains(&b) {put(out,&mut n,b);}
        else if b>=0x80 { // ASCII-only console preview; raw UTF-8 stays in SRC.
            if b&0xc0!=0x80 {put(out,&mut n,b'?');}
        }
        i+=1;
    }
    while n>0 && (out[n-1]==b' '||out[n-1]==b'\n') {n-=1;}
    n
}

#[cfg(test)]
mod tests {
    use super::readable_text;
    fn check(input:&[u8], html:bool, expected:&str) {
        let mut b=[0u8;512];let n=readable_text(input,html,&mut b);
        assert_eq!(core::str::from_utf8(&b[..n]),Ok(expected));
    }
    #[test] fn headings_entities_scripts(){
        check(b"<h1>Hello &amp; world</h1><script>alert(1)</script><p>Here&nbsp;we go</p>",true,"Hello & world\nHere we go");
    }
    #[test] fn plain_text_safe(){check(b"hi\nthere\r\n!",false,"hi there !");}
    #[test] fn comments_styles_and_list(){check(b"<!-- ignore --><style>body{a:b}</style><ul><li>One</li><li>Two</li></ul>",true,"* One\n* Two");}
    #[test] fn truncated_output(){let mut b=[0u8;5];assert_eq!(readable_text(b"123456789",false,&mut b),5);assert_eq!(&b,b"12345");}
}
