//! Local integration test: handshake HOST PORT ROOT.der [expected-hostname].
use embedded_tls::blocking::{Aes128GcmSha256,TlsConfig,TlsConnection,TlsContext,TlsClock};
use kosmos_tls_regression::tls_verify::{self,VerifiedProvider};
use std::{io::{Read,Write},net::TcpStream,time::{Duration,SystemTime,UNIX_EPOCH}};
use rand_core::SeedableRng;
struct Clock;
impl TlsClock for Clock{fn now()->Option<u64>{Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())}}
struct Stream(TcpStream);
impl embedded_io::ErrorType for Stream{type Error=embedded_io::ErrorKind;}
impl embedded_io::Read for Stream{fn read(&mut self,b:&mut[u8])->Result<usize,Self::Error>{self.0.read(b).map_err(|_|embedded_io::ErrorKind::Other)}}
impl embedded_io::Write for Stream{
 fn write(&mut self,b:&[u8])->Result<usize,Self::Error>{self.0.write(b).map_err(|_|embedded_io::ErrorKind::Other)}
 fn flush(&mut self)->Result<(),Self::Error>{self.0.flush().map_err(|_|embedded_io::ErrorKind::Other)}
}
fn main(){
 let a:Vec<String>=std::env::args().collect();
 let root=std::fs::read(&a[3]).unwrap();
 let wrong=include_bytes!("../../../../certs/ISRG_Root_X1.der");
 // The valid anchor deliberately occupies the last position: catches the
 // release regression that skipped the ninth root.
 let roots:[&[u8];9]=[wrong,wrong,wrong,wrong,wrong,wrong,wrong,wrong,&root];
 let mut seed=[0;32];std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
 let rng=rand_chacha::ChaCha20Rng::from_seed(seed);
 let provider=VerifiedProvider::<_,Clock>::new(&roots,rng);
 let stream=TcpStream::connect(format!("{}:{}",a[1],a[2])).unwrap();
 stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
 let hostname=a.get(4).map(String::as_str).unwrap_or("kosmos.test");
 let cfg=TlsConfig::new().with_server_name(hostname);
 let mut rb=[0u8;16640];let mut wb=[0u8;4096];
 let mut tls=TlsConnection::<_,Aes128GcmSha256>::new(Stream(stream),&mut rb,&mut wb);
 if let Err(e)=tls.open(TlsContext::new(&cfg,provider)){
  let mut b=[0;160];let n=tls_verify::detail_copy(&mut b);
  eprintln!("TLS rejected: {e:?}; {}",String::from_utf8_lossy(&b[..n]));std::process::exit(1);
 }
 assert_eq!(tls_verify::selected_root(),8);
 let request=b"GET / HTTP/1.0\r\nHost: kosmos.test\r\n\r\n";
 let mut sent=0;while sent<request.len(){let n=tls.write(&request[sent..]).unwrap();assert!(n>0);sent+=n;}tls.flush().unwrap();
 let mut out=[0u8;2048];let n=tls.read(&mut out).unwrap();assert!(out[..n].starts_with(b"HTTP/1."));
 println!("Verified TLS 1.3 + CertificateVerify + HTTP: anchor 8; {n} bytes");
}
