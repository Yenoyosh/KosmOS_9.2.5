//! Raw TSC deltas for boot phases; not wall-clock milliseconds or BIOS time.
use core::sync::atomic::{AtomicU64,Ordering};
static START:AtomicU64=AtomicU64::new(0);
static PHASES:[AtomicU64;8]=[const{AtomicU64::new(0)};8];
pub fn begin(){START.store(unsafe{core::arch::x86_64::_rdtsc()},Ordering::Relaxed);}
pub fn mark(phase:usize){if let Some(v)=PHASES.get(phase){let start=START.load(Ordering::Relaxed);if start!=0{v.store(unsafe{core::arch::x86_64::_rdtsc()}.saturating_sub(start),Ordering::Relaxed);}}}
pub fn phases()->[u64;8]{core::array::from_fn(|i|PHASES[i].load(Ordering::Relaxed))}
