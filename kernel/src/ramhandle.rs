//! KosmOS RAM status helper.
//!
//! The bootloader memory map is the authoritative source at this stage of the
//! kernel. KosmOS has a bounded global heap allocator but no general-purpose physical frame allocator.
//! "used" here means RAM that is already reserved by the bootloader/kernel versus
//! RAM still marked usable. The API is intentionally small so a future frame
//! allocator can replace the counters without changing the Settings UI.
#![allow(dead_code)]

use bootloader_api::info::MemoryRegionKind;
use bootloader_api::BootInfo;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static INITIALIZED: AtomicBool = AtomicBool::new(false);
static TOTAL_BYTES: AtomicU64 = AtomicU64::new(0);
static USABLE_BYTES: AtomicU64 = AtomicU64::new(0);
static RESERVED_BYTES: AtomicU64 = AtomicU64::new(0);

pub fn init_from_boot_info(boot_info: &BootInfo) {
    let mut total = 0u64;
    let mut usable = 0u64;
    let mut reserved = 0u64;

    for region in boot_info.memory_regions.iter() {
        let len = region.end.saturating_sub(region.start);
        match region.kind {
            MemoryRegionKind::Usable => {
                usable = usable.saturating_add(len);
                total = total.saturating_add(len);
            }
            MemoryRegionKind::Bootloader => {
                reserved = reserved.saturating_add(len);
                total = total.saturating_add(len);
            }
            _ => {
                // BIOS/UEFI-reserved holes and MMIO are not counted as RAM that
                // KosmOS can use. This keeps PCI address space out of the total.
            }
        }
    }

    TOTAL_BYTES.store(total, Ordering::SeqCst);
    USABLE_BYTES.store(usable.min(total), Ordering::SeqCst);
    RESERVED_BYTES.store(reserved.min(total), Ordering::SeqCst);
    INITIALIZED.store(total != 0, Ordering::SeqCst);
}

pub fn initialized() -> bool {
    INITIALIZED.load(Ordering::SeqCst)
}

pub fn total_bytes() -> Option<u64> {
    if !initialized() { return None; }
    Some(TOTAL_BYTES.load(Ordering::SeqCst))
}

pub fn usable_bytes() -> Option<u64> {
    if !initialized() { return None; }
    Some(USABLE_BYTES.load(Ordering::SeqCst))
}

pub fn used_bytes() -> Option<u64> {
    if !initialized() { return None; }
    let total = TOTAL_BYTES.load(Ordering::SeqCst);
    let usable = USABLE_BYTES.load(Ordering::SeqCst).min(total);
    Some(total.saturating_sub(usable))
}

pub fn reserved_bytes() -> Option<u64> {
    if !initialized() { return None; }
    Some(RESERVED_BYTES.load(Ordering::SeqCst))
}

pub fn usage_percent() -> Option<u32> {
    let total = total_bytes()?;
    if total == 0 { return None; }
    let used = used_bytes()?;
    Some(((used.saturating_mul(100) + total / 2) / total).min(100) as u32)
}
