#![allow(dead_code)]
#![allow(static_mut_refs)]

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// KosmOS custom GDT v1.
///
/// This module owns the kernel-side GDT/TSS state instead of leaving the layout
/// implicit in the boot path.  In this v1 build the table is prepared and the
/// status is exposed to `cores`/Info.  The final `lgdt`/segment reload path is
/// deliberately guarded because a wrong GDT reload immediately triple-faults on
/// some UEFI/QEMU setups.
///
/// Layout used by KosmOS:
///   0 = null
///   1 = kernel code
///   2 = kernel data
///   3/4 = 64-bit TSS descriptor slot
///   5 = future user code
///   6 = future user data
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GdtEntry {
    limit_low: u16,
    base_low: u16,
    base_mid: u8,
    access: u8,
    granularity: u8,
    base_high: u8,
}

impl GdtEntry {
    pub const fn empty() -> Self {
        Self { limit_low: 0, base_low: 0, base_mid: 0, access: 0, granularity: 0, base_high: 0 }
    }

    pub const fn new(base: u32, limit: u32, access: u8, flags: u8) -> Self {
        Self {
            limit_low: (limit & 0xffff) as u16,
            base_low: (base & 0xffff) as u16,
            base_mid: ((base >> 16) & 0xff) as u8,
            access,
            granularity: (((limit >> 16) & 0x0f) as u8) | (flags & 0xf0),
            base_high: ((base >> 24) & 0xff) as u8,
        }
    }
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct TssDescriptorHigh {
    base_upper: u32,
    reserved: u32,
}

#[repr(C, packed)]
pub struct GdtPointer {
    limit: u16,
    base: u64,
}

pub const KERNEL_CODE_SELECTOR: u16 = 0x08;
pub const KERNEL_DATA_SELECTOR: u16 = 0x10;
pub const TSS_SELECTOR: u16 = 0x18;
pub const USER_CODE_SELECTOR: u16 = 0x28;
pub const USER_DATA_SELECTOR: u16 = 0x30;

static PREPARED: AtomicBool = AtomicBool::new(false);
static LOAD_GUARDED: AtomicBool = AtomicBool::new(true);
static IST_COUNT: AtomicUsize = AtomicUsize::new(0);

static mut GDT: [GdtEntry; 7] = [
    GdtEntry::empty(),
    // access 0x9A = present, ring0, executable, readable code
    // flags  0xA0 = 64-bit code segment, 4K granularity
    GdtEntry::new(0, 0, 0x9A, 0xA0),
    // access 0x92 = present, ring0, writable data
    GdtEntry::new(0, 0, 0x92, 0xC0),
    // TSS descriptor low half is filled by prepare_custom_gdt()
    GdtEntry::empty(),
    // TSS descriptor high half placeholder
    GdtEntry::empty(),
    // future user code/data descriptors (prepared, not used yet)
    GdtEntry::new(0, 0, 0xFA, 0xA0),
    GdtEntry::new(0, 0, 0xF2, 0xC0),
];

#[repr(C, align(16))]
pub struct KosmTss {
    _reserved0: u32,
    pub rsp: [u64; 3],
    _reserved1: u64,
    pub ist: [u64; 7],
    _reserved2: u64,
    _reserved3: u16,
    pub iomap_base: u16,
}

static mut TSS: KosmTss = KosmTss {
    _reserved0: 0,
    rsp: [0; 3],
    _reserved1: 0,
    ist: [0; 7],
    _reserved2: 0,
    _reserved3: 0,
    iomap_base: core::mem::size_of::<KosmTss>() as u16,
};

const DOUBLE_FAULT_STACK_SIZE: usize = 4096 * 5;
const PAGE_FAULT_STACK_SIZE: usize = 4096 * 5;
static mut DOUBLE_FAULT_STACK: [u8; DOUBLE_FAULT_STACK_SIZE] = [0; DOUBLE_FAULT_STACK_SIZE];
static mut PAGE_FAULT_STACK: [u8; PAGE_FAULT_STACK_SIZE] = [0; PAGE_FAULT_STACK_SIZE];

fn fill_tss_descriptor(base: u64, limit: u32) {
    unsafe {
        GDT[3] = GdtEntry {
            limit_low: (limit & 0xffff) as u16,
            base_low: (base & 0xffff) as u16,
            base_mid: ((base >> 16) & 0xff) as u8,
            access: 0x89, // present, ring0, available 64-bit TSS
            granularity: ((limit >> 16) & 0x0f) as u8,
            base_high: ((base >> 24) & 0xff) as u8,
        };
        let high = TssDescriptorHigh { base_upper: ((base >> 32) & 0xffff_ffff) as u32, reserved: 0 };
        core::ptr::write((&mut GDT[4]) as *mut GdtEntry as *mut TssDescriptorHigh, high);
    }
}

pub fn prepare_custom_gdt() {
    unsafe {
        let df_top = DOUBLE_FAULT_STACK.as_ptr() as u64 + DOUBLE_FAULT_STACK_SIZE as u64;
        let pf_top = PAGE_FAULT_STACK.as_ptr() as u64 + PAGE_FAULT_STACK_SIZE as u64;
        TSS.ist[0] = df_top;
        TSS.ist[1] = pf_top;
        fill_tss_descriptor((&TSS as *const KosmTss) as u64, (core::mem::size_of::<KosmTss>() - 1) as u32);
    }
    IST_COUNT.store(2, Ordering::SeqCst);
    PREPARED.store(true, Ordering::SeqCst);
}

/// Guarded init entrypoint.  It prepares the custom GDT/TSS state now.  The
/// dangerous reload step is intentionally not executed unless a later build
/// flips the guard after testing on QEMU/VirtualBox/real hardware.
pub fn init() {
    prepare_custom_gdt();
    LOAD_GUARDED.store(true, Ordering::SeqCst);
}

pub fn prepared() -> bool { PREPARED.load(Ordering::SeqCst) }
pub fn load_guarded() -> bool { LOAD_GUARDED.load(Ordering::SeqCst) }
pub fn ist_count() -> usize { IST_COUNT.load(Ordering::SeqCst) }

pub fn status_text() -> &'static str {
    if prepared() && load_guarded() {
        "custom GDT/TSS prepared, reload guarded"
    } else if prepared() {
        "custom GDT/TSS prepared"
    } else {
        "bootloader/default GDT"
    }
}
