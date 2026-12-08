#![allow(dead_code)]

use core::sync::atomic::{AtomicU64, Ordering};

// Small no_std PRNG state. This is intended for games/XC/general OS randomness,
// not for cryptographic keys or security tokens.
static STATE: AtomicU64 = AtomicU64::new(0x4B4F_534D_524E_444Du64); // "KOSMRNDM"

#[inline]
fn rdtsc() -> u64 {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let lo: u32;
        let hi: u32;
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack));
        ((hi as u64) << 32) | lo as u64
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        0
    }
}

#[inline]
fn mix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Adds timing/device entropy to the state without requiring a heap or OS RNG.
pub fn stir(extra: u64) {
    let timing = rdtsc();
    let ticks = crate::networkhandle::clock_ticks();
    let old = STATE.load(Ordering::Relaxed);
    STATE.store(mix64(old ^ timing.rotate_left(17) ^ ticks.rotate_left(31) ^ extra), Ordering::Relaxed);
}

/// Returns the next pseudo-random u32.
pub fn random_u32() -> u32 {
    let timing = rdtsc();
    let ticks = crate::networkhandle::clock_ticks();
    let mut cur = STATE.load(Ordering::Relaxed) ^ timing ^ ticks.rotate_left(23);
    loop {
        // xorshift64*; zero is avoided by the fixed odd fallback.
        if cur == 0 { cur = 0x9E37_79B9_7F4A_7C15; }
        let mut next = cur;
        next ^= next >> 12;
        next ^= next << 25;
        next ^= next >> 27;
        next = next.wrapping_mul(0x2545_F491_4F6C_DD1D);
        match STATE.compare_exchange_weak(cur, next, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => return (mix64(next ^ timing) >> 32) as u32,
            Err(actual) => cur = actual ^ timing.rotate_left(9),
        }
    }
}

/// Inclusive random range. `range_u32(5, 10)` returns 5..=10.
pub fn range_u32(a: u32, b: u32) -> u32 {
    let (min, max) = if a <= b { (a, b) } else { (b, a) };
    let span = (max as u64).wrapping_sub(min as u64).wrapping_add(1);
    if span == 0 || span > u32::MAX as u64 {
        return random_u32();
    }
    // Rejection sampling avoids modulo bias for ordinary ranges.
    let limit = (u32::MAX as u64 + 1) - ((u32::MAX as u64 + 1) % span);
    loop {
        let r = random_u32() as u64;
        if r < limit {
            return min.wrapping_add((r % span) as u32);
        }
    }
}

pub fn range_i64(a: i64, b: i64) -> i64 {
    let (min, max) = if a <= b { (a, b) } else { (b, a) };
    let span = (max as i128) - (min as i128) + 1;
    if span <= 0 || span > (u32::MAX as i128 + 1) {
        return min;
    }
    min + (range_u32(0, (span - 1) as u32) as i64)
}
