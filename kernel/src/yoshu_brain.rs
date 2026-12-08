//! Frozen *trained* Windows Yoshu Naive Bayes model. Inference only; no_std,
//! no heap, no allocator, no libm, no FPU requirement. Training and export are
//! reproducible via tools/yoshu_model_export.py and hand-labelled TSV.
//! Scores are 1/512 log-space approximations, not calibrated probabilities.
const BLOB: &[u8] = include_bytes!("yoshu_model.bin");
const NUM_CLASSES: usize = 23;
const HEADER_SIZE: usize = 16 + NUM_CLASSES * 4;
const ROW_SIZE: usize = 8 + NUM_CLASSES * 2;
const MAX_FEATURES: usize = 256;
const LABELS: [&str; NUM_CLASSES] = [
    "OPEN_APP", "CLOSE_APP", "CREATE_FILE", "MOVE_FILE", "COPY_FILE",
    "DELETE_FILE", "LIST_FILES", "READ_FILE", "WRITE_FILE", "RENAME_FILE",
    "CREATE_DIR", "RESTART_SYSTEM", "SHUTDOWN_SYSTEM", "SYS_INFO",
    "HELP", "CANCEL", "UNKNOWN", "CHANGE_SETTINGS", "SMALL_TALK",
    "DELETE_DIR", "RENAME_DIR", "COPY_DIR", "MOVE_DIR",
];

#[derive(Clone, Copy, Debug)]
pub(super) struct Prediction {
    pub intent: &'static str,
    pub margin: i32,
    pub recognized: usize,
    pub features: usize,
}
impl Prediction {
    // The model suggests intents; it is NOT an authorization or safety proof.
    pub(super) fn strong_hint(self) -> bool {
        self.intent != "UNKNOWN" && self.margin >= 4 * 512 &&
        self.recognized >= 4 && self.recognized * 10 >= self.features * 3
    }
}
fn number32(off: usize) -> i32 {
    i32::from_le_bytes([BLOB[off], BLOB[off+1], BLOB[off+2], BLOB[off+3]])
}
fn num_features() -> usize {
    u32::from_le_bytes([BLOB[8],BLOB[9],BLOB[10],BLOB[11]]) as usize
}
fn hstep(hash: u64, byte: u8) -> u64 {
    (hash ^ byte as u64).wrapping_mul(0x100000001b3)
}
fn hash_bytes(mut hash:u64, data:&[u8]) -> u64 {
    for &byte in data {hash = hstep(hash,byte);} hash
}
fn hash_word(prefix:&[u8], word:&str) -> u64 {
    hash_bytes(hash_bytes(0xcbf29ce484222325,prefix),word.as_bytes())
}
fn hash_gram(chars:&[char], n:usize) -> u64 {
    let mut h=hash_bytes(0xcbf29ce484222325,if n==3 {b"c3:"}else{b"c4:"});
    for &c in chars {
        let mut tmp=[0u8;4]; h=hash_bytes(h,c.encode_utf8(&mut tmp).as_bytes());
    }
    h
}
fn add_unique(features:&mut [u64;MAX_FEATURES], used:&mut usize, hash:u64) {
    if features[..*used].contains(&hash)||*used>=features.len() {return;}
    features[*used]=hash;*used+=1;
}
fn append(dst:&mut [u8;512],len:&mut usize,s:&str){
    if *len+s.len()>dst.len(){return;}
    dst[*len..*len+s.len()].copy_from_slice(s.as_bytes());*len+=s.len();
}
fn normalize<'a>(input:&str,buf:&'a mut [u8;512])->&'a str {
    let mut len=0; let mut space=false;
    for ch in input.chars(){
        if !ch.is_alphanumeric() {
            if len>0 {space=true;}
            continue;
        }
        if space {append(buf,&mut len," ");space=false;}
        match ch {
            'ä'|'Ä'=>append(buf,&mut len,"ae"),
            'ö'|'Ö'=>append(buf,&mut len,"oe"),
            'ü'|'Ü'=>append(buf,&mut len,"ue"),
            'ß' =>append(buf,&mut len,"ss"),
            _ => for lower in ch.to_lowercase(){
                let mut tmp=[0u8;4];append(buf,&mut len,lower.encode_utf8(&mut tmp));
            },
        }
    }
    // Only complete UTF-8 chars are appended; trailing spaces are ignored.
    core::str::from_utf8(&buf[..len]).unwrap_or("")
}
fn feature_hashes(input:&str) -> ([u64;MAX_FEATURES], usize) {
    let mut norm=[0u8;512]; let clean=normalize(input,&mut norm);
    let mut results=[0u64;MAX_FEATURES];let mut count=0;
    for word in clean.split_ascii_whitespace() {
        if word.len()>40 {continue;}
        if word.len()>=2 {add_unique(&mut results,&mut count,hash_word(b"w:",word));}
        let mut chars=['\0';42];let mut n=1;chars[0]='^';
        for ch in word.chars(){if n>=41{break;}chars[n]=ch;n+=1;}
        chars[n]='$';n+=1;
        for size in [3,4] {
            if n>=size {for start in 0..=(n-size) {
                add_unique(&mut results,&mut count,hash_gram(&chars[start..start+size],size));
            }}
        }
    }
    (results,count)
}
fn search_feature(hash:u64)->Option<usize>{
    let (mut lo,mut hi)=(0,num_features());
    while lo<hi {
        let mid=lo+(hi-lo)/2;
        let off=HEADER_SIZE+mid*ROW_SIZE;
        let found=u64::from_le_bytes([
            BLOB[off],BLOB[off+1],BLOB[off+2],BLOB[off+3],
            BLOB[off+4],BLOB[off+5],BLOB[off+6],BLOB[off+7],
        ]);
        if found==hash{return Some(off+8);}
        if found<hash{lo=mid+1;}else{hi=mid;}
    }
    None
}
pub(super) fn predict(input:&str)->Prediction {
    // Binary model was validated during export and is compiled into the kernel.
    let mut scores=[0i32;NUM_CLASSES];
    for (c,score) in scores.iter_mut().enumerate(){*score=number32(16+c*4);}
    let (features,used)=feature_hashes(input);
    let mut recognized=0;
    for feature in features[..used].iter(){
        if let Some(pos)=search_feature(*feature){
            recognized+=1;
            for (c,score) in scores.iter_mut().enumerate(){
                let at=pos+c*2;
                *score+=i16::from_le_bytes([BLOB[at],BLOB[at+1]]) as i32;
            }
        }
    }
    let mut best=0usize;let mut second=1usize;
    if scores[second]>scores[best]{core::mem::swap(&mut best,&mut second);}
    for i in 2..NUM_CLASSES{
        if scores[i]>scores[best]{second=best;best=i;}
        else if scores[i]>scores[second]{second=i;}
    }
    Prediction{intent:LABELS[best],margin:scores[best]-scores[second],recognized,features:used}
}
