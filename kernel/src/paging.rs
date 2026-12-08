#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use bootloader_api::BootInfo;

/// KosmOS paging v1 helper module.
///
/// This is intentionally conservative: it records the active CR3/page-table
/// state and offers checked range helpers.  It does not remap arbitrary physical
/// memory yet.  The goal is to make later ACPI/AML work go through one safe
/// place instead of raw pointer scans.
static INITIALIZED: AtomicBool = AtomicBool::new(false);
static CURRENT_CR3: AtomicU64 = AtomicU64::new(0);
static SAFE_MAPPING_READY: AtomicBool = AtomicBool::new(false);
static PHYS_OFFSET: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct MappingInfo {
    pub initialized: bool,
    pub cr3: u64,
    pub safe_mapping_ready: bool,
}

pub fn init() {
    let cr3 = read_cr3_phys();
    CURRENT_CR3.store(cr3, Ordering::SeqCst);
    SAFE_MAPPING_READY.store(false, Ordering::SeqCst);
    INITIALIZED.store(true, Ordering::SeqCst);
}

pub fn init_from_boot_info(boot_info: &BootInfo) {
    init();
    if let Some(offset) = boot_info.physical_memory_offset.into_option() {
        PHYS_OFFSET.store(offset, Ordering::SeqCst);
        SAFE_MAPPING_READY.store(true, Ordering::SeqCst);
        crate::console::write_fmt(format_args!("MMIO/physical mapping active: offset={:#x}\n", offset));
    } else {
        crate::console::write_fmt(format_args!("MMIO/physical mapping MISSING: AHCI/USB MMIO disabled.\n"));
    }
}

#[cfg(target_arch = "x86_64")]
fn read_cr3_phys() -> u64 {
    let value: u64;
    unsafe { core::arch::asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)); }
    value & 0x000f_ffff_ffff_f000
}

#[cfg(not(target_arch = "x86_64"))]
fn read_cr3_phys() -> u64 { 0 }

pub fn info() -> MappingInfo {
    MappingInfo {
        initialized: INITIALIZED.load(Ordering::SeqCst),
        cr3: CURRENT_CR3.load(Ordering::SeqCst),
        safe_mapping_ready: SAFE_MAPPING_READY.load(Ordering::SeqCst),
    }
}

pub fn is_reasonable_phys_range(phys: u64, len: usize) -> bool {
    if len == 0 { return false; }
    let end = phys.saturating_add(len as u64);
    if end <= phys { return false; }
    // Avoid null/very-low invalid reads except BIOS/ACPI scan ranges explicitly
    // handled by later mapped-table code.
    if phys < 0x400 { return false; }
    // Keep first helper conservative: < 256 TiB physical canonical range.
    end < 0x0001_0000_0000_0000
}

pub fn phys_to_virt(phys: u64) -> Option<usize> {
    let off = PHYS_OFFSET.load(Ordering::SeqCst);
    if off == 0 { return None; }
    Some(phys.saturating_add(off) as usize)
}

pub fn safe_map_phys_range(phys: u64, len: usize) -> Option<usize> {
    if !is_reasonable_phys_range(phys, len) { return None; }
    phys_to_virt(phys)
}

pub fn virt_to_phys(virt: u64) -> Option<u64> {
    let off = PHYS_OFFSET.load(Ordering::SeqCst);
    if off == 0 { return None; }
    translate_virt(virt)
}

fn read_phys_u64(phys: u64) -> Option<u64> {
    let v = phys_to_virt(phys)? as *const u64;
    Some(unsafe { core::ptr::read_volatile(v) })
}

pub fn translate_virt(virt: u64) -> Option<u64> {
    let cr3 = CURRENT_CR3.load(Ordering::SeqCst) & 0x000f_ffff_ffff_f000;
    if cr3 == 0 { return None; }
    let idx4 = ((virt >> 39) & 0x1ff) * 8;
    let idx3 = ((virt >> 30) & 0x1ff) * 8;
    let idx2 = ((virt >> 21) & 0x1ff) * 8;
    let idx1 = ((virt >> 12) & 0x1ff) * 8;
    let off4k = virt & 0xfff;
    let pml4e = read_phys_u64(cr3 + idx4)?;
    if (pml4e & 1) == 0 { return None; }
    let pdpte = read_phys_u64((pml4e & 0x000f_ffff_ffff_f000) + idx3)?;
    if (pdpte & 1) == 0 { return None; }
    if (pdpte & (1 << 7)) != 0 { return Some((pdpte & 0x000f_ffff_c000_0000) + (virt & 0x3fff_ffff)); }
    let pde = read_phys_u64((pdpte & 0x000f_ffff_ffff_f000) + idx2)?;
    if (pde & 1) == 0 { return None; }
    if (pde & (1 << 7)) != 0 { return Some((pde & 0x000f_ffff_ffe0_0000) + (virt & 0x1f_ffff)); }
    let pte = read_phys_u64((pde & 0x000f_ffff_ffff_f000) + idx1)?;
    if (pte & 1) == 0 { return None; }
    Some((pte & 0x000f_ffff_ffff_f000) + off4k)
}

pub fn status_text() -> &'static str {
    if !INITIALIZED.load(Ordering::SeqCst) {
        "paging status not initialized"
    } else if SAFE_MAPPING_READY.load(Ordering::SeqCst) {
        "custom paging helpers active"
    } else {
        "boot paging active, safe-map guarded"
    }
}

/// Marks an already-present direct-map range as uncached for PCI MMIO access.
///
/// The bootloader's physical-memory mapping makes BAR addresses reachable, but
/// ordinary write-back caching is unsafe for device registers.  This helper
/// updates the existing leaf page-table entries with PWT+PCD and invalidates the
/// corresponding virtual addresses. It never creates mappings and fails closed
/// if any page-table entry is missing.
pub fn mark_mmio_uncached(phys: u64, len: usize) -> bool {
    if !SAFE_MAPPING_READY.load(Ordering::SeqCst) || !is_reasonable_phys_range(phys, len) {
        return false;
    }
    let offset = PHYS_OFFSET.load(Ordering::SeqCst);
    if offset == 0 { return false; }
    let start = phys & !0xfffu64;
    let end = phys.saturating_add(len as u64).saturating_add(0xfff) & !0xfffu64;
    if end <= start { return false; }

    let mut page = start;
    while page < end {
        let virt = match page.checked_add(offset) { Some(v) => v, None => return false };
        if !mark_leaf_uncached(virt) { return false; }
        unsafe {
            core::arch::asm!("invlpg [{}]", in(reg) virt as usize, options(nostack, preserves_flags));
        }
        page = page.saturating_add(0x1000);
    }
    true
}

fn mark_leaf_uncached(virt: u64) -> bool {
    const PRESENT: u64 = 1;
    const HUGE: u64 = 1 << 7;
    const PWT_PCD: u64 = (1 << 3) | (1 << 4);
    const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

    let cr3 = CURRENT_CR3.load(Ordering::SeqCst) & ADDR_MASK;
    if cr3 == 0 { return false; }
    let i4 = ((virt >> 39) & 0x1ff) * 8;
    let i3 = ((virt >> 30) & 0x1ff) * 8;
    let i2 = ((virt >> 21) & 0x1ff) * 8;
    let i1 = ((virt >> 12) & 0x1ff) * 8;

    let pml4e = match phys_entry_ptr(cr3 + i4) { Some(v) => v, None => return false };
    let e4 = unsafe { core::ptr::read_volatile(pml4e) };
    if (e4 & PRESENT) == 0 { return false; }

    let pdpte = match phys_entry_ptr((e4 & ADDR_MASK) + i3) { Some(v) => v, None => return false };
    let e3 = unsafe { core::ptr::read_volatile(pdpte) };
    if (e3 & PRESENT) == 0 { return false; }
    if (e3 & HUGE) != 0 {
        unsafe { core::ptr::write_volatile(pdpte, e3 | PWT_PCD); }
        return true;
    }

    let pde = match phys_entry_ptr((e3 & ADDR_MASK) + i2) { Some(v) => v, None => return false };
    let e2 = unsafe { core::ptr::read_volatile(pde) };
    if (e2 & PRESENT) == 0 { return false; }
    if (e2 & HUGE) != 0 {
        unsafe { core::ptr::write_volatile(pde, e2 | PWT_PCD); }
        return true;
    }

    let pte = match phys_entry_ptr((e2 & ADDR_MASK) + i1) { Some(v) => v, None => return false };
    let e1 = unsafe { core::ptr::read_volatile(pte) };
    if (e1 & PRESENT) == 0 { return false; }
    unsafe { core::ptr::write_volatile(pte, e1 | PWT_PCD); }
    true
}

fn phys_entry_ptr(phys: u64) -> Option<*mut u64> {
    let virt = phys_to_virt(phys)?;
    Some(virt as *mut u64)
}
