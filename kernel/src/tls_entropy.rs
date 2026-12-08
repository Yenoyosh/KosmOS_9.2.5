//! TLS entropy for bare metal x86_64.
//!
//! Prefer CPU RDRAND when advertised.  On older FUTRO hardware, collect timing jitter from
//! RDTSC around PIT/CMOS I/O and condition it with SHA-256 before seeding ChaCha20Rng.
//! The TLS layer refuses to start if the jitter source does not show enough variation.

use core::arch::asm;
use rand_chacha::ChaCha20Rng;
use rand_core::{CryptoRng, RngCore, SeedableRng};
use sha2::{Digest, Sha256};
use x86_64::instructions::port::Port;

pub struct TlsRng { inner: ChaCha20Rng }
impl RngCore for TlsRng {
    fn next_u32(&mut self)->u32{self.inner.next_u32()}
    fn next_u64(&mut self)->u64{self.inner.next_u64()}
    fn fill_bytes(&mut self,dest:&mut[u8]){self.inner.fill_bytes(dest)}
    fn try_fill_bytes(&mut self,dest:&mut[u8])->Result<(),rand_core::Error>{self.inner.try_fill_bytes(dest)}
}
impl CryptoRng for TlsRng {}

#[inline]
fn rdtsc()->u64 { unsafe { core::arch::x86_64::_rdtsc() } }

fn rdrand_supported()->bool {
    let r=core::arch::x86_64::__cpuid(1);
    (r.ecx & (1<<30)) != 0
}

fn rdrand64()->Option<u64> {
    if !rdrand_supported(){return None;}
    let mut v:u64=0; let mut ok:u8;
    unsafe { asm!("rdrand {v}", "setc {ok}", v=out(reg)v, ok=out(reg_byte)ok, options(nomem,nostack)); }
    if ok!=0 {Some(v)} else {None}
}

fn pit_sample()->u8 {
    unsafe {
        let mut p:Port<u8>=Port::new(0x40);
        p.read()
    }
}

fn cmos_sample()->u8 {
    unsafe {
        let mut i:Port<u8>=Port::new(0x70); let mut d:Port<u8>=Port::new(0x71);
        i.write(0x00); d.read()
    }
}

pub fn create()->Option<TlsRng> {
    let mut h=Sha256::new();
    let mut hw_words=0usize;
    for _ in 0..8 {
        if let Some(v)=rdrand64(){h.update(v.to_le_bytes());hw_words+=1;}
    }

    // Collect many deltas, not absolute TSC values.  I/O completion and interrupt timing provide
    // the variability; SHA-256 conditions the pool before it is used as a DRBG seed.
    let mut last=rdtsc();
    let mut prev_delta=0u64;
    let mut changes=0usize;
    let mut low_seen=[false;256];
    for i in 0..768usize {
        let pit=pit_sample();
        core::hint::spin_loop();
        let rtc=if (i & 31)==0 {cmos_sample()} else {0};
        let now=rdtsc();
        let delta=now.wrapping_sub(last); last=now;
        if delta!=prev_delta {changes+=1;} prev_delta=delta;
        low_seen[(delta as u8) as usize]=true;
        h.update(delta.to_le_bytes());
        h.update([pit,rtc,(i as u8)]);
        // Mix in independent kernel/network timing state but never use the old non-crypto PRNG.
        h.update(crate::networkhandle::clock_ticks().to_le_bytes());
    }
    let distinct=low_seen.iter().filter(|&&v|v).count();
    // Fail closed on old CPUs unless timing actually varied. RDRAND, when available, relaxes the
    // jitter threshold because it is already the primary hardware entropy source.
    if hw_words==0 && (changes<64 || distinct<12) { return None; }
    h.update(rdtsc().to_le_bytes());
    let digest=h.finalize();
    let mut seed=[0u8;32]; seed.copy_from_slice(&digest[..]);
    Some(TlsRng{inner:ChaCha20Rng::from_seed(seed)})
}
