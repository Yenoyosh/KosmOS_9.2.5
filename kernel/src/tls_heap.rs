//! Bounded kernel heap for TLS crypto and browser image buffers. Backed by BSS, not disk data.
//! The TLS path runs on the main CPU; no IRQ handler allocates.
use core::{alloc::{GlobalAlloc, Layout}, ptr::{addr_of_mut, null_mut, NonNull}};
use linked_list_allocator::Heap;
use crate::spinlock::SpinLock;
use core::sync::atomic::{AtomicUsize,Ordering};
static LIVE:AtomicUsize=AtomicUsize::new(0);
static PEAK:AtomicUsize=AtomicUsize::new(0);
pub fn usage()->(usize,usize,usize){(LIVE.load(Ordering::Relaxed),PEAK.load(Ordering::Relaxed),CAPACITY)}

const CAPACITY: usize = 48 * 1024 * 1024;
#[repr(align(4096))]
struct Arena([u8; CAPACITY]);
static mut ARENA: Arena = Arena([0; CAPACITY]);
struct State { heap: Heap, initialized: bool }
struct TlsAllocator(SpinLock<State>);

unsafe impl GlobalAlloc for TlsAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut state = self.0.lock();
        if !state.initialized {
            unsafe { state.heap.init(addr_of_mut!(ARENA.0).cast::<u8>(), CAPACITY); }
            state.initialized = true;
        }
        match state.heap.allocate_first_fit(layout){Ok(p)=>{let used=LIVE.fetch_add(layout.size(),Ordering::Relaxed)+layout.size();PEAK.fetch_max(used,Ordering::Relaxed);p.as_ptr()},Err(_)=>null_mut()}
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(p) = NonNull::new(ptr) {
            unsafe { self.0.lock().heap.deallocate(p, layout); }
            LIVE.fetch_sub(layout.size(),Ordering::Relaxed);
        }
    }
}

#[global_allocator]
static ALLOCATOR: TlsAllocator = TlsAllocator(SpinLock::new(State { heap: Heap::empty(), initialized: false }));
