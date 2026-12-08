//! Verified TLS provider shared by the kernel and host handshake regression tests.
use embedded_tls::blocking::{Aes128GcmSha256, Certificate, CertificateRef,
    CertificateVerifyRef, CryptoProvider, TlsClock, TlsError, TlsVerifier};
use embedded_tls::{CryptoRngCore, pki::CertVerifier};
use crate::spinlock::SpinLock;
use core::fmt::Write;
use core::sync::atomic::{AtomicU8,Ordering};
static SELECTED_ROOT:AtomicU8=AtomicU8::new(255);
pub fn selected_root()->u8{SELECTED_ROOT.load(Ordering::Relaxed)}

// Modern public chains can contain several intermediates and extensions. Keep
// the bounded verifier allocation large enough for those chains while still
// remaining deterministic on the FUTRO.
const CHAIN_CAP: usize = 32_768;
struct Detail { bytes: [u8;160], len: usize }
static DETAIL: SpinLock<Detail> = SpinLock::new(Detail { bytes:[0;160], len:0 });
impl core::fmt::Write for Detail {
    fn write_str(&mut self, value: &str) -> core::fmt::Result {
        let n=value.len().min(self.bytes.len().saturating_sub(self.len));
        self.bytes[self.len..self.len+n].copy_from_slice(&value.as_bytes()[..n]);
        self.len+=n; Ok(())
    }
}
pub fn clear_detail(){DETAIL.lock().len=0;}
pub fn detail_copy(out:&mut[u8])->usize{let d=DETAIL.lock();let n=d.len.min(out.len());out[..n].copy_from_slice(&d.bytes[..n]);n}
fn record(stage:&str,error:TlsError){let mut d=DETAIL.lock();d.len=0;let _=write!(d,"{}: {:?}",stage,error);}
pub fn record_open_error(error:TlsError){if DETAIL.lock().len==0{record("Handshake",error);}}

pub struct ReportingVerifier<'a,C:TlsClock>{ inner:CertVerifier<'a,Aes128GcmSha256,C,CHAIN_CAP>,roots:Option<&'a[&'a[u8]]> }
impl<C:TlsClock> TlsVerifier<Aes128GcmSha256> for ReportingVerifier<'_,C> {
    fn set_hostname_verification(&mut self,hostname:&str)->Result<(),TlsError>{
        self.inner.set_hostname_verification(hostname)
    }
    fn verify_certificate(&mut self,transcript:&sha2::Sha256,cert:CertificateRef<'_>)->Result<(),TlsError>{
        // An unreadable RTC must never silently disable the validity check.
        if C::now().is_none(){record("Certificate clock",TlsError::InvalidCertificate);return Err(TlsError::InvalidCertificate);}
        SELECTED_ROOT.store(255,Ordering::Relaxed);
        if let Some(roots)=self.roots{
            let mut failure=TlsError::UnknownIssuer;
            for (index,root) in roots.iter().enumerate(){
                self.inner.set_ca(Certificate::X509(root));
                // Preserve wire entries for the subsequent CertificateVerify.
                // Cloning this view copies references, not certificate DER.
                match self.inner.verify_certificate(transcript,cert.clone()){
                    Ok(())=>{SELECTED_ROOT.store(index as u8,Ordering::Relaxed);return Ok(());},
                    Err(e)=>if !matches!(e,TlsError::UnknownIssuer){failure=e;}
                }
            }
            record("Certificate",failure);return Err(failure);
        }
        let result=self.inner.verify_certificate(transcript,cert);
        if let Err(e)=result{record("Certificate",e);} result
    }
    fn verify_signature(&mut self,signature:CertificateVerifyRef<'_>)->Result<(),TlsError>{
        let result=self.inner.verify_signature(signature);
        if let Err(e)=result{record("CertificateVerify signature",e);} result
    }
}
pub struct VerifiedProvider<'a,R:CryptoRngCore,C:TlsClock>{rng:R,verifier:ReportingVerifier<'a,C>}
impl<'a,R:CryptoRngCore,C:TlsClock> VerifiedProvider<'a,R,C>{
    pub fn new(roots:&'a[&'a[u8]],rng:R)->Self{
        Self{rng,verifier:ReportingVerifier{inner:CertVerifier::new(Certificate::X509(roots.first().copied().unwrap_or(&[]))),roots:Some(roots)}}
    }
}
impl<R:CryptoRngCore,C:TlsClock> CryptoProvider for VerifiedProvider<'_,R,C>{
    type CipherSuite=Aes128GcmSha256;
    type Signature=p256::ecdsa::DerSignature;
    fn rng(&mut self)->impl CryptoRngCore{&mut self.rng}
    fn verifier(&mut self)->Result<&mut impl TlsVerifier<Self::CipherSuite>,TlsError>{Ok(&mut self.verifier)}
}

#[cfg(test)] mod tests {
    use super::*;
    use embedded_tls::blocking::CertificateEntryRef;
    use sha2::Digest;
    const ROOT:&[u8]=include_bytes!("../tests/tls-fixtures/rsa-root.der");
    const INTERMEDIATE:&[u8]=include_bytes!("../tests/tls-fixtures/ecc-intermediate.der");
    const LEAF:&[u8]=include_bytes!("../tests/tls-fixtures/ecc-leaf.der");
    struct ValidClock;
    impl TlsClock for ValidClock{fn now()->Option<u64>{Some(1_793_884_800)}} // 2026-11-05, inside fixture validity
    struct ExpiredClock;
    impl TlsClock for ExpiredClock{fn now()->Option<u64>{Some(4_000_000_000)}}
    struct MissingClock;
    impl TlsClock for MissingClock{fn now()->Option<u64>{None}}
    struct EarlyClock;
    impl TlsClock for EarlyClock{fn now()->Option<u64>{Some(1)}}
    fn verify<C:TlsClock>(root:&[u8],hostname:&str,leaf:&[u8])->Result<(),TlsError>{
        let mut verifier=ReportingVerifier::<C>{inner:CertVerifier::new(Certificate::X509(root)),roots:None};
        verifier.set_hostname_verification(hostname)?;
        let mut chain=CertificateRef::with_context(&[]);
        chain.add(CertificateEntryRef::X509(leaf))?;
        chain.add(CertificateEntryRef::X509(INTERMEDIATE))?;
        verifier.verify_certificate(&sha2::Sha256::new(),chain)
    }
    #[test] fn ecc_leaf_with_rsa_signed_intermediate_is_verified(){
        assert!(verify::<ValidClock>(ROOT,"kosmos.test",LEAF).is_ok());
    }
    #[test] fn wrong_hostname_and_untrusted_root_are_rejected(){
        assert!(verify::<ValidClock>(ROOT,"wrong.test",LEAF).is_err());
        assert!(verify::<ValidClock>(include_bytes!("../certs/ISRG_Root_X1.der"),"kosmos.test",LEAF).is_err());
    }
    #[test] fn invalid_clock_and_expired_certificate_are_rejected(){
        assert!(verify::<MissingClock>(ROOT,"kosmos.test",LEAF).is_err());
        assert!(verify::<ExpiredClock>(ROOT,"kosmos.test",LEAF).is_err());
    }
    #[test] fn modified_signature_is_rejected(){
        let mut tampered=LEAF.to_vec();let last=tampered.len()-1;tampered[last]^=1;
        assert!(verify::<ValidClock>(ROOT,"kosmos.test",&tampered).is_err());
    }
    #[test] fn all_local_anchors_are_checked_without_reconnecting(){
        let wrong=include_bytes!("../certs/ISRG_Root_X1.der").as_slice();
        let roots:[&[u8];9]=[wrong,wrong,wrong,wrong,wrong,wrong,wrong,wrong,ROOT];
        let mut verifier=ReportingVerifier::<ValidClock>{inner:CertVerifier::new(Certificate::X509(wrong)),roots:Some(&roots)};
        verifier.set_hostname_verification("kosmos.test").unwrap();
        let mut chain=CertificateRef::with_context(&[]);
        chain.add(CertificateEntryRef::X509(LEAF)).unwrap();
        chain.add(CertificateEntryRef::X509(INTERMEDIATE)).unwrap();
        assert!(verifier.verify_certificate(&sha2::Sha256::new(),chain).is_ok());
    }
    #[test] fn certificate_failures_are_distinct(){
        assert!(matches!(verify::<EarlyClock>(ROOT,"kosmos.test",LEAF),Err(TlsError::CertificateNotYetValid)));
        assert!(matches!(verify::<ExpiredClock>(ROOT,"kosmos.test",LEAF),Err(TlsError::CertificateExpired)));
        assert!(matches!(verify::<ValidClock>(ROOT,"wrong.test",LEAF),Err(TlsError::HostnameMismatch)));
        assert!(matches!(verify::<ValidClock>(ROOT,"kosmos.test",&[0x30,0]),Err(TlsError::CertificateDecode(2))));
    }
}
