//! Minimal native AHCI sector driver for real SATA-only thin clients.
//!
//! This is intentionally small: one HBA, one implemented SATA port, one 512-byte
//! sector per command. It is enough for KosmFS setup/runtime writes on machines
//! where the internal SSD is AHCI-only and no legacy IDE port exists.
#![allow(unsafe_op_in_unsafe_fn, non_upper_case_globals, dead_code)]


use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

const SECTOR_SIZE: usize = 512;
const AHCI_TIMEOUT: usize = 80_000_000;

const HBA_PxCMD_ST: u32 = 1 << 0;
const HBA_PxCMD_FRE: u32 = 1 << 4;
const HBA_PxCMD_FR: u32 = 1 << 14;
const HBA_PxCMD_CR: u32 = 1 << 15;
const HBA_PxIS_TFES: u32 = 1 << 30;
const HBA_GHC_AE: u32 = 1 << 31;
const HBA_GHC_IE: u32 = 1 << 1;
const HBA_GHC_HR: u32 = 1 << 0;
const HBA_BOHC_BOS: u32 = 1 << 0;
const HBA_BOHC_OOS: u32 = 1 << 1;
const HBA_BOHC_BB: u32 = 1 << 4;
const ATA_CMD_READ_DMA_EXT: u8 = 0x25;
const ATA_CMD_WRITE_DMA_EXT: u8 = 0x35;
const ATA_CMD_READ_DMA: u8 = 0xC8;
const ATA_CMD_WRITE_DMA: u8 = 0xCA;
const ATA_CMD_READ_SECTORS: u8 = 0x20;
const ATA_CMD_WRITE_SECTORS: u8 = 0x30;
const ATA_CMD_FLUSH_CACHE: u8 = 0xE7;
const ATA_CMD_FLUSH_CACHE_EXT: u8 = 0xEA;

const ADDRESS_MODE_UNKNOWN: u32 = 0;
const ADDRESS_MODE_LBA48: u32 = 1;
const ADDRESS_MODE_LBA28: u32 = 2;
const ADDRESS_MODE_LBA28_PIO: u32 = 3;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HBA_VIRT: AtomicU64 = AtomicU64::new(0);
static PORT_INDEX: AtomicU32 = AtomicU32::new(0);
static ADDRESS_MODE: AtomicU32 = AtomicU32::new(ADDRESS_MODE_UNKNOWN);

#[repr(C, align(1024))]
struct CmdList([u8; 1024]);
#[repr(C, align(256))]
struct FisArea([u8; 256]);
#[repr(C, align(128))]
struct CmdTable([u8; 256]);
#[repr(C, align(512))]
struct SectorBuf([u8; 512]);

static mut CMD_LIST: CmdList = CmdList([0; 1024]);
static mut FIS_AREA: FisArea = FisArea([0; 256]);
static mut CMD_TABLE: CmdTable = CmdTable([0; 256]);
static mut DMA_BUF: SectorBuf = SectorBuf([0; 512]);

#[repr(C)]
struct HbaPort {
    clb: u32, clbu: u32, fb: u32, fbu: u32, is: u32, ie: u32, cmd: u32,
    rsv0: u32, tfd: u32, sig: u32, ssts: u32, sctl: u32, serr: u32, sact: u32,
    ci: u32, sntf: u32, fbs: u32, devslp: u32, rsv1: [u32; 10], vendor: [u32; 4],
}

#[repr(C)]
struct HbaMem {
    cap: u32, ghc: u32, is: u32, pi: u32, vs: u32, ccc_ctl: u32, ccc_pts: u32,
    em_loc: u32, em_ctl: u32, cap2: u32, bohc: u32, rsv: [u8; 0xA0 - 0x2C],
    vendor: [u8; 0x100 - 0xA0], ports: [HbaPort; 32],
}

fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}
fn pci_write_u32(bus:u8,slot:u8,func:u8,offset:u8,value:u32){crate::pci::write_u32(bus,slot,func,offset,value);}

pub fn debug_scan_pci_storage() {
    crate::console::write_fmt(format_args!("PCI storage scan:\n"));
    let mut found = false;
    let mut bus = 0u16;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let class_reg = pci_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((class_reg >> 24) & 0xFF) as u8;
                    let subclass = ((class_reg >> 16) & 0xFF) as u8;
                    let prog_if = ((class_reg >> 8) & 0xFF) as u8;
                    if class == 0x01 || (class == 0x0C && subclass == 0x03) {
                        found = true;
                        let bar5 = pci_read_u32(bus as u8, slot, func, 0x24);
                        crate::console::write_fmt(format_args!(
                            "  {}:{}.{} id={:#x} class={:#x}/{:#x}/{:#x} BAR5={:#x}\n",
                            bus, slot, func, id, class, subclass, prog_if, bar5
                        ));
                    }
                }
                if func == 0 {
                    let header = ((pci_read_u32(bus as u8, slot, func, 0x0C) >> 16) & 0xFF) as u8;
                    if (header & 0x80) == 0 { break; }
                }
                func += 1;
            }
            slot += 1;
        }
        bus += 1;
    }
    if !found { crate::console::write_fmt(format_args!("  no storage/USB PCI devices visible via CF8/CFC\n")); }
}

pub fn status_report() {
    if ACTIVE.load(Ordering::SeqCst) {
        let mode = match ADDRESS_MODE.load(Ordering::SeqCst) {
            ADDRESS_MODE_LBA28 => "28-bit DMA",
            ADDRESS_MODE_LBA28_PIO => "28-bit READ/WRITE SECTORS",
            ADDRESS_MODE_LBA48 => "48-bit DMA EXT",
            _ => "unselected",
        };
        crate::console::write_fmt(format_args!("AHCI status: active, port {}, mode {}\n", PORT_INDEX.load(Ordering::SeqCst), mode));
    } else {
        crate::console::write_fmt(format_args!("AHCI status: inactive; running guarded init probe...\n"));
        let ok = init();
        crate::console::write_fmt(format_args!("AHCI guarded init result: {}\n", if ok { "OK" } else { "FAILED" }));
    }
}

fn find_ahci() -> Option<(u8,u8,u8,u64)> {
    let mut bus = 0u16;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let class_reg = pci_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((class_reg >> 24) & 0xFF) as u8;
                    let subclass = ((class_reg >> 16) & 0xFF) as u8;
                    if class == 0x01 && subclass == 0x06 {
                        let raw_bar = pci_read_u32(bus as u8, slot, func, 0x24);
                        if (raw_bar & 1) != 0 {
                            // AHCI ABAR must be MMIO. Do not `continue` here: that
                            // would rescan the same PCI function forever.
                        } else {
                        let bar = (raw_bar & 0xFFFF_FFF0) as u64;
                        // SAFE REAL-HW RULE: AHCI ABAR is BAR5. On many BIOS-era chipsets
                        // BAR5 is a 32-bit MMIO BAR even if bit patterns look odd. Do not
                        // read offset 0x28 as a high BAR here: BAR5 has no paired BAR after it,
                        // and v70 could build a bogus 64-bit address, causing AHCI detection
                        // and disk IO to disappear.
                        if bar != 0 { return Some((bus as u8, slot, func, bar)); }
                        }
                    }
                }
                if func == 0 {
                    let header = ((pci_read_u32(bus as u8, slot, func, 0x0C) >> 16) & 0xFF) as u8;
                    if (header & 0x80) == 0 { break; }
                }
                func += 1;
            }
            slot += 1;
        }
        bus += 1;
    }
    None
}

pub fn init() -> bool {
    if ACTIVE.load(Ordering::SeqCst) { return true; }
    let (bus, slot, func, bar_phys) = match find_ahci() {
        Some(v) => v,
        None => return false,
    };
    crate::console::write_fmt(format_args!("AHCI init: controller at {}:{}.{}, BAR5={:#x}\n", bus, slot, func, bar_phys));
    // BAR MMIO must not use ordinary write-back caching. The bootloader direct
    // map makes the range reachable; explicitly mark the HBA pages uncached
    // before the first register read/write.
    if !crate::paging::mark_mmio_uncached(bar_phys, 0x2000) {
        crate::console::write_fmt(format_args!("AHCI init failed: could not mark BAR5 {:#x} uncached.\n", bar_phys));
        return false;
    }
    let bar_virt = match crate::paging::phys_to_virt(bar_phys) {
        Some(v) => v,
        None => {
            crate::console::write_fmt(format_args!("AHCI init failed: MMIO BAR5 {:#x} is not mapped. Rebuild with physical_memory mapping.\n", bar_phys));
            return false;
        }
    };
    // PCI Command is 16-bit: a DWORD RMW would acknowledge W1C status.
    crate::pci::update_u16(bus, slot, func, 0x04, 0x0006, 0);
    let hba = bar_virt as *mut HbaMem;
    unsafe {
        if !bios_handoff(hba) {
            crate::console::write_fmt(format_args!("AHCI init failed: BIOS/OS ownership handoff timed out.\n"));
            return false;
        }
        let mut ghc = read_volatile(&(*hba).ghc);
        // v72: enable AHCI mode but keep controller interrupts OFF.
        // The kernel does not route PCI/MSI AHCI IRQs yet; letting the HBA
        // interrupt after the first write can look like a BSOD/triple fault on
        // real hardware. Poll command completion through PxCI instead.
        write_volatile(&mut (*hba).ghc, (ghc | HBA_GHC_AE) & !HBA_GHC_IE);
        ghc = read_volatile(&(*hba).ghc);
        if (ghc & HBA_GHC_AE) == 0 {
            crate::console::write_fmt(format_args!("AHCI init failed: AE bit did not stick.\n"));
            return false;
        }
        write_volatile(&mut (*hba).is, 0xFFFF_FFFF);

        let pi = read_volatile(&(*hba).pi);
        crate::console::write_fmt(format_args!("AHCI implemented ports mask: {:#x}\n", pi));
        let mut best_port: Option<u32> = None;
        let mut p = 0u32;
        while p < 32 {
            if (pi & (1u32 << p)) != 0 {
                let port = &mut (*hba).ports[p as usize] as *mut HbaPort;
                let ssts = read_volatile(&(*port).ssts);
                let sig = read_volatile(&(*port).sig);
                crate::console::write_fmt(format_args!("AHCI port {}: ssts={:#x} sig={:#x} tfd={:#x}\n", p, ssts, sig, read_volatile(&(*port).tfd)));
                let sata_sig_ok = sig == 0 || sig == 0x0000_0101;
                if port_sata_ready(port) && sata_sig_ok {
                    best_port = Some(p);
                    break;
                }
            }
            p += 1;
        }
        if best_port.is_none() {
            // v78 safety: do not COMRESET the SATA link during setup. On the
            // FUTRO this can make detection appear/disappear and is riskier than
            // simply refusing AHCI writes until the port is already ready.
            crate::console::write_fmt(format_args!("AHCI safe mode: no ready SATA port without COMRESET; writes stay locked.\n"));
        }
        if let Some(use_p) = best_port {
            let port = &mut (*hba).ports[use_p as usize] as *mut HbaPort;

            // The FUTRO's small SATA flash can arrive with ERR/ABRT latched in
            // PxTFD (observed as 0x451). Clear that stale task-file state with a
            // targeted COMRESET before replacing the firmware command buffers.
            // This is done only for an already-detected SATA device.
            let initial_tfd = read_volatile(&(*port).tfd);
            if (initial_tfd & 0xA9) != 0 {
                crate::console::write_fmt(format_args!(
                    "AHCI port {} has stale TFD={:#x}; performing one controlled COMRESET.\n",
                    use_p, initial_tfd
                ));
                if !gentle_comreset(port) {
                    if (read_volatile(&(*port).ssts) & 0x0F) != 3 {
                        crate::console::write_fmt(format_args!("AHCI init failed: port {} COMRESET lost the SATA link.\n", use_p));
                        return false;
                    }
                    crate::console::write_fmt(format_args!(
                        "AHCI warning: port {} kept DET=3 after COMRESET timeout; continuing with a read-only command probe.\n",
                        use_p
                    ));
                    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
                    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
                }
            }

            if setup_port(port) {
                HBA_VIRT.store(bar_virt as u64, Ordering::SeqCst);
                PORT_INDEX.store(use_p, Ordering::SeqCst);
                ADDRESS_MODE.store(ADDRESS_MODE_UNKNOWN, Ordering::SeqCst);
                ACTIVE.store(true, Ordering::SeqCst);
                let mut probe = [0u8; SECTOR_SIZE];
                if !issue(false, 0, &mut probe) {
                    ACTIVE.store(false, Ordering::SeqCst);
                    HBA_VIRT.store(0, Ordering::SeqCst);
                    ADDRESS_MODE.store(ADDRESS_MODE_UNKNOWN, Ordering::SeqCst);
                    crate::console::write_fmt(format_args!("AHCI init failed: port {} could not complete LBA0 with DMA EXT, 28-bit DMA, or READ/WRITE SECTORS.\n", use_p));
                    return false;
                }
                let mode = match ADDRESS_MODE.load(Ordering::SeqCst) {
                    ADDRESS_MODE_LBA28 => "28-bit DMA",
                    ADDRESS_MODE_LBA28_PIO => "28-bit READ/WRITE SECTORS",
                    _ => "48-bit DMA EXT",
                };
                crate::console::write_fmt(format_args!("AHCI init OK: using port {} with {}; read-only LBA0 passed.\n", use_p, mode));
                return true;
            }
        }
    }
    crate::console::write_fmt(format_args!("AHCI init failed: no usable SATA port.\n"));
    false
}

pub fn is_active() -> bool { ACTIVE.load(Ordering::SeqCst) || init() }

unsafe fn bios_handoff(hba: *mut HbaMem) -> bool {
    // BOHC exists only when CAP2.BOH is set. Writing a reserved BOHC register on
    // older HBAs is undefined, so do not touch it otherwise.
    let cap2 = read_volatile(&(*hba).cap2);
    if (cap2 & 1) == 0 { return true; }

    let mut bohc = read_volatile(&(*hba).bohc);
    if (bohc & HBA_BOHC_BOS) == 0 { return true; }
    bohc |= HBA_BOHC_OOS;
    write_volatile(&mut (*hba).bohc, bohc);
    core::sync::atomic::fence(Ordering::SeqCst);

    let mut i = 0usize;
    while i < 5_000_000 {
        let now = read_volatile(&(*hba).bohc);
        if (now & (HBA_BOHC_BOS | HBA_BOHC_BB)) == 0 { return true; }
        core::hint::spin_loop();
        i += 1;
    }
    false
}

unsafe fn gentle_comreset(port: *mut HbaPort) -> bool {
    if !stop_port(port) { return false; }
    write_volatile(&mut (*port).ie, 0);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);

    // DET=1 requests COMRESET. Hold it long enough for slow embedded SATA
    // flash, then release with DET=0 and wait for device detection + active IPM.
    write_volatile(&mut (*port).sctl, 1);
    let mut i = 0usize;
    while i < 2_000_000 { core::hint::spin_loop(); i += 1; }
    write_volatile(&mut (*port).sctl, 0);
    core::sync::atomic::fence(Ordering::SeqCst);

    i = 0;
    while i < AHCI_TIMEOUT {
        let ssts = read_volatile(&(*port).ssts);
        if (ssts & 0x0F) == 3 && ((ssts >> 8) & 0x0F) != 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    if (read_volatile(&(*port).ssts) & 0x0F) != 3 { return false; }

    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    i = 0;
    while i < AHCI_TIMEOUT {
        if (read_volatile(&(*port).tfd) & 0x88) == 0 { return true; }
        core::hint::spin_loop();
        i += 1;
    }
    false
}

unsafe fn port_sata_ready(port: *mut HbaPort) -> bool {
    let ssts = read_volatile(&(*port).ssts);
    let det = ssts & 0x0F;
    let ipm = (ssts >> 8) & 0x0F;
    // AMD Hudson can initially report partial/slumber. DET=3 proves that a
    // device is physically present; request_active_ipm() wakes it before I/O.
    det == 3 && ipm != 0x0F
}

unsafe fn request_active_ipm(port: *mut HbaPort) -> bool {
    if (read_volatile(&(*port).ssts) & 0x0F) != 3 { return false; }
    let mut cmd = read_volatile(&(*port).cmd);
    cmd |= (1 << 1) | (1 << 2); // SUD + POD
    cmd = (cmd & !(0x0F << 28)) | (1 << 28); // ICC=Active
    write_volatile(&mut (*port).cmd, cmd);
    core::sync::atomic::fence(Ordering::SeqCst);
    let mut i = 0usize;
    while i < AHCI_TIMEOUT {
        let ssts = read_volatile(&(*port).ssts);
        if (ssts & 0x0F) != 3 { return false; }
        if ((ssts >> 8) & 0x0F) == 1 { return true; }
        core::hint::spin_loop();
        i += 1;
    }
    // Some Hudson revisions ignore ICC but still execute commands from a
    // detected link. Fail only when the device disappeared.
    (read_volatile(&(*port).ssts) & 0x0F) == 3
}

unsafe fn setup_port(port: *mut HbaPort) -> bool {
    if !stop_port(port) { return false; }
    if !request_active_ipm(port) { return false; }
    let cl_phys = match crate::paging::virt_to_phys(core::ptr::addr_of!(CMD_LIST) as u64) { Some(v) => v, None => return false };
    let fb_phys = match crate::paging::virt_to_phys(core::ptr::addr_of!(FIS_AREA) as u64) { Some(v) => v, None => return false };
    // Safety: this tiny driver programs 32-bit CLB/FB registers. The FUTRO has
    // low RAM, but if a future boot maps these buffers above 4 GiB, do not
    // truncate addresses and DMA into random memory.
    if cl_phys > 0xFFFF_FFFF || fb_phys > 0xFFFF_FFFF { return false; }
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_LIST) as *mut u8, 0, 1024);
    core::ptr::write_bytes(core::ptr::addr_of_mut!(FIS_AREA) as *mut u8, 0, 256);
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_TABLE) as *mut u8, 0, 256);
    write_volatile(&mut (*port).clb, cl_phys as u32);
    write_volatile(&mut (*port).clbu, (cl_phys >> 32) as u32);
    write_volatile(&mut (*port).fb, fb_phys as u32);
    write_volatile(&mut (*port).fbu, (fb_phys >> 32) as u32);
    // v72: no AHCI IRQs until a real PCI/APIC interrupt handler exists.
    write_volatile(&mut (*port).ie, 0);
    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    start_port(port)
}

unsafe fn stop_port(port: *mut HbaPort) -> bool {
    let mut cmd = read_volatile(&(*port).cmd);
    cmd &= !HBA_PxCMD_ST;
    write_volatile(&mut (*port).cmd, cmd);
    let mut i = 0usize;
    while i < AHCI_TIMEOUT {
        if (read_volatile(&(*port).cmd) & HBA_PxCMD_CR) == 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    if (read_volatile(&(*port).cmd) & HBA_PxCMD_CR) != 0 { return false; }

    cmd = read_volatile(&(*port).cmd) & !HBA_PxCMD_FRE;
    write_volatile(&mut (*port).cmd, cmd);
    i = 0;
    while i < AHCI_TIMEOUT {
        if (read_volatile(&(*port).cmd) & HBA_PxCMD_FR) == 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    (read_volatile(&(*port).cmd) & HBA_PxCMD_FR) == 0
}

unsafe fn start_port(port: *mut HbaPort) -> bool {
    let mut i = 0usize;
    while i < AHCI_TIMEOUT {
        let cmd = read_volatile(&(*port).cmd);
        if (cmd & (HBA_PxCMD_CR | HBA_PxCMD_FR)) == 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    if (read_volatile(&(*port).cmd) & (HBA_PxCMD_CR | HBA_PxCMD_FR)) != 0 { return false; }
    let mut cmd = read_volatile(&(*port).cmd) | HBA_PxCMD_FRE;
    write_volatile(&mut (*port).cmd, cmd);
    cmd |= HBA_PxCMD_ST;
    write_volatile(&mut (*port).cmd, cmd);
    core::sync::atomic::fence(Ordering::SeqCst);
    true
}

pub fn read_sector(lba: u64, out: &mut [u8; SECTOR_SIZE]) -> bool {
    if !is_active() { return false; }
    unsafe { issue(false, lba, out) }
}
pub fn write_sector(lba: u64, data: &[u8; SECTOR_SIZE]) -> bool {
    if !is_active() { return false; }
    let mut tmp = *data;
    unsafe { issue(true, lba, &mut tmp) }
}

/// Bulk-copy write path: issue one sector write and require two identical
/// read-backs, but leave cache flushing to the caller's bounded batch. This
/// keeps the 64 MiB installer copy practical while still detecting transfer or
/// DMA corruption immediately. The installer flushes every 128 sectors and at
/// the end of the image.
pub fn write_sector_readback(lba: u64, data: &[u8; SECTOR_SIZE]) -> bool {
    let mut attempt = 0usize;
    while attempt < 3 {
        if write_sector(lba, data) {
            let mut check1 = [0u8; SECTOR_SIZE];
            let mut check2 = [0u8; SECTOR_SIZE];
            if read_sector(lba, &mut check1)
                && read_sector(lba, &mut check2)
                && &check1 == data
                && check1 == check2
            {
                return true;
            }
        }
        attempt += 1;
    }
    false
}

pub fn write_sector_verified(lba: u64, data: &[u8; SECTOR_SIZE]) -> bool {
    // Safer real-HW path: retry a small number of times and require a stable
    // read-back after the cache flush. Never report success based on command
    // completion alone.
    let mut attempt = 0usize;
    while attempt < 3 {
        if write_sector(lba, data) {
            let _ = flush_cache();
            let mut check1 = [0u8; SECTOR_SIZE];
            let mut check2 = [0u8; SECTOR_SIZE];
            if read_sector(lba, &mut check1) && read_sector(lba, &mut check2) && &check1 == data && check1 == check2 {
                return true;
            }
        }
        attempt += 1;
    }
    false
}

pub fn read_sector_stable(lba: u64, out: &mut [u8; SECTOR_SIZE]) -> bool {
    let mut a = [0u8; SECTOR_SIZE];
    let mut b = [0u8; SECTOR_SIZE];
    if !read_sector(lba, &mut a) { return false; }
    if !read_sector(lba, &mut b) { return false; }
    if a != b { return false; }
    *out = a;
    true
}

/// Non-destructive write gate used by setup before formatting the SSD. It
/// reads a reserved sector twice, writes the exact same bytes, flushes, and
/// requires two identical read-backs. No filesystem metadata is changed.
pub fn verify_write_path(lba: u64) -> bool {
    let mut before = [0u8; SECTOR_SIZE];
    if !read_sector_stable(lba, &mut before) { return false; }
    if !write_sector(lba, &before) { return false; }
    if !flush_cache() { return false; }
    let mut a = [0u8; SECTOR_SIZE];
    let mut b = [0u8; SECTOR_SIZE];
    read_sector(lba, &mut a) && read_sector(lba, &mut b) && a == before && b == before
}

pub fn flush_cache() -> bool {
    if !is_active() { return false; }
    unsafe {
        if matches!(ADDRESS_MODE.load(Ordering::SeqCst), ADDRESS_MODE_LBA28 | ADDRESS_MODE_LBA28_PIO) {
            issue_command_only(ATA_CMD_FLUSH_CACHE)
        } else if issue_command_only(ATA_CMD_FLUSH_CACHE_EXT) {
            true
        } else {
            // Some older embedded SATA modules accept DMA EXT but only the
            // original FLUSH CACHE command. A failed EXT flush is harmless;
            // clear its error state and retry the legacy flush before refusing
            // a verified installer write.
            let hba = HBA_VIRT.load(Ordering::SeqCst) as *mut HbaMem;
            if !hba.is_null() {
                let port = &mut (*hba).ports[PORT_INDEX.load(Ordering::SeqCst) as usize] as *mut HbaPort;
                clear_command_error(port);
            }
            issue_command_only(ATA_CMD_FLUSH_CACHE)
        }
    }
}

unsafe fn issue_command_only(command: u8) -> bool {
    let hba = HBA_VIRT.load(Ordering::SeqCst) as *mut HbaMem;
    if hba.is_null() { return false; }
    let port = &mut (*hba).ports[PORT_INDEX.load(Ordering::SeqCst) as usize] as *mut HbaPort;
    if !port_sata_ready(port) || !request_active_ipm(port) { return false; }
    let mut spin = 0usize;
    while (read_volatile(&(*port).tfd) & 0x88) != 0 {
        spin += 1;
        if spin > AHCI_TIMEOUT { return false; }
    }
    if (read_volatile(&(*port).ci) & 1) != 0 { return false; }
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_TABLE) as *mut u8, 0, 256);
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_LIST) as *mut u8, 0, 32);
    let table_phys = match crate::paging::virt_to_phys(core::ptr::addr_of!(CMD_TABLE) as u64) { Some(v) => v, None => return false };
    if table_phys > 0xFFFF_FFFF { return false; }
    let cl = core::ptr::addr_of_mut!(CMD_LIST) as *mut u8;
    write_volatile(cl.add(0) as *mut u16, 5);
    write_volatile(cl.add(2) as *mut u16, 0);
    write_volatile(cl.add(4) as *mut u32, 0);
    write_volatile(cl.add(8) as *mut u32, table_phys as u32);
    write_volatile(cl.add(12) as *mut u32, (table_phys >> 32) as u32);
    let ct = core::ptr::addr_of_mut!(CMD_TABLE) as *mut u8;
    *ct.add(0) = 0x27;
    *ct.add(1) = 1 << 7;
    *ct.add(2) = command;
    write_volatile(&mut (*port).ie, 0);
    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    write_volatile(&mut (*port).sact, 0);
    core::sync::atomic::fence(Ordering::SeqCst);
    write_volatile(&mut (*port).ci, 1);
    let mut i = 0usize;
    let mut task_file_error = false;
    while i < AHCI_TIMEOUT {
        if (read_volatile(&(*port).is) & HBA_PxIS_TFES) != 0 { task_file_error = true; }
        if (read_volatile(&(*port).ci) & 1) == 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    if (read_volatile(&(*port).ci) & 1) != 0 { clear_command_error(port); return false; }
    if task_file_error || (read_volatile(&(*port).is) & HBA_PxIS_TFES) != 0 { clear_command_error(port); return false; }
    if (read_volatile(&(*port).tfd) & 0x21) != 0 { clear_command_error(port); return false; }
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    true
}

unsafe fn clear_command_error(port: *mut HbaPort) {
    write_volatile(&mut (*port).ie, 0);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
    write_volatile(&mut (*port).sact, 0);
    core::sync::atomic::fence(Ordering::SeqCst);
}

unsafe fn issue(write: bool, lba: u64, buf: &mut [u8; SECTOR_SIZE]) -> bool {
    match ADDRESS_MODE.load(Ordering::SeqCst) {
        ADDRESS_MODE_LBA48 => issue_data(write, lba, buf, ADDRESS_MODE_LBA48),
        ADDRESS_MODE_LBA28 => issue_data(write, lba, buf, ADDRESS_MODE_LBA28),
        ADDRESS_MODE_LBA28_PIO => issue_data(write, lba, buf, ADDRESS_MODE_LBA28_PIO),
        _ => {
            // The FUTRO's internal module is only 2 GB, and every installer/FS
            // LBA is well inside the 28-bit range. Start with the least demanding
            // command set so the first probe does not deliberately trigger ABRT
            // on older embedded SATA flash. Fall back to PIO-protocol sectors,
            // then finally DMA EXT for controllers/devices that require it.
            if issue_data(write, lba, buf, ADDRESS_MODE_LBA28) {
                ADDRESS_MODE.store(ADDRESS_MODE_LBA28, Ordering::SeqCst);
                return true;
            }
            let hba = HBA_VIRT.load(Ordering::SeqCst) as *mut HbaMem;
            if !hba.is_null() {
                let port = &mut (*hba).ports[PORT_INDEX.load(Ordering::SeqCst) as usize] as *mut HbaPort;
                clear_command_error(port);
            }
            if issue_data(write, lba, buf, ADDRESS_MODE_LBA28_PIO) {
                ADDRESS_MODE.store(ADDRESS_MODE_LBA28_PIO, Ordering::SeqCst);
                return true;
            }
            if !hba.is_null() {
                let port = &mut (*hba).ports[PORT_INDEX.load(Ordering::SeqCst) as usize] as *mut HbaPort;
                clear_command_error(port);
            }
            if issue_data(write, lba, buf, ADDRESS_MODE_LBA48) {
                ADDRESS_MODE.store(ADDRESS_MODE_LBA48, Ordering::SeqCst);
                return true;
            }
            false
        }
    }
}

unsafe fn issue_data(write: bool, lba: u64, buf: &mut [u8; SECTOR_SIZE], mode: u32) -> bool {
    let lba48 = mode == ADDRESS_MODE_LBA48;
    let pio28 = mode == ADDRESS_MODE_LBA28_PIO;
    let hba = HBA_VIRT.load(Ordering::SeqCst) as *mut HbaMem;
    if hba.is_null() { return false; }
    let port = &mut (*hba).ports[PORT_INDEX.load(Ordering::SeqCst) as usize] as *mut HbaPort;
    if !port_sata_ready(port) || !request_active_ipm(port) { return false; }
    let mut spin = 0usize;
    while (read_volatile(&(*port).tfd) & 0x88) != 0 {
        spin += 1;
        if spin > AHCI_TIMEOUT { return false; }
    }
    if (read_volatile(&(*port).ci) & 1) != 0 { return false; }
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_TABLE) as *mut u8, 0, 256);
    core::ptr::write_bytes(core::ptr::addr_of_mut!(CMD_LIST) as *mut u8, 0, 32);
    if write { core::ptr::copy_nonoverlapping(buf.as_ptr(), core::ptr::addr_of_mut!(DMA_BUF) as *mut u8, SECTOR_SIZE); }

    let table_phys = match crate::paging::virt_to_phys(core::ptr::addr_of!(CMD_TABLE) as u64) { Some(v) => v, None => return false };
    let data_phys = match crate::paging::virt_to_phys(core::ptr::addr_of!(DMA_BUF) as u64) { Some(v) => v, None => return false };
    if table_phys > 0xFFFF_FFFF || data_phys > 0xFFFF_FFFF { return false; }
    let cl = core::ptr::addr_of_mut!(CMD_LIST) as *mut u8;
    // Command header 0
    write_volatile(cl.add(0) as *mut u16, 5 | if write { 1 << 6 } else { 0 });
    write_volatile(cl.add(2) as *mut u16, 1);
    write_volatile(cl.add(4) as *mut u32, 0);
    write_volatile(cl.add(8) as *mut u32, table_phys as u32);
    write_volatile(cl.add(12) as *mut u32, (table_phys >> 32) as u32);

    let ct = core::ptr::addr_of_mut!(CMD_TABLE) as *mut u8;
    // CFIS Register Host-to-Device. Prefer 48-bit DMA, but support old small
    // SATA flash modules through 28-bit DMA or READ/WRITE SECTORS with an LBA28 task file.
    if !lba48 && lba > 0x0FFF_FFFF { return false; }
    *ct.add(0) = 0x27;
    *ct.add(1) = 1 << 7;
    *ct.add(2) = if lba48 {
        if write { ATA_CMD_WRITE_DMA_EXT } else { ATA_CMD_READ_DMA_EXT }
    } else if pio28 {
        if write { ATA_CMD_WRITE_SECTORS } else { ATA_CMD_READ_SECTORS }
    } else if write {
        ATA_CMD_WRITE_DMA
    } else {
        ATA_CMD_READ_DMA
    };
    *ct.add(4) = (lba & 0xFF) as u8;
    *ct.add(5) = ((lba >> 8) & 0xFF) as u8;
    *ct.add(6) = ((lba >> 16) & 0xFF) as u8;
    // For 48-bit commands the device register only carries the LBA bit (0x40).
    // For 28-bit commands ATA requires the legacy fixed bits too: 0xE0 plus
    // the top four LBA bits. The former 0x40-only value made the FUTRO module
    // reject READ DMA/READ SECTORS with ABRT (the observed PxTFD 0x451).
    *ct.add(7) = if lba48 { 0x40 } else { 0xE0 | (((lba >> 24) & 0x0F) as u8) };
    if lba48 {
        *ct.add(8) = ((lba >> 24) & 0xFF) as u8;
        *ct.add(9) = ((lba >> 32) & 0xFF) as u8;
        *ct.add(10) = ((lba >> 40) & 0xFF) as u8;
    }
    *ct.add(12) = 1;
    *ct.add(13) = 0;
    // PRDT entry starts at command table + 0x80
    let prdt = ct.add(0x80);
    write_volatile(prdt.add(0) as *mut u32, data_phys as u32);
    write_volatile(prdt.add(4) as *mut u32, (data_phys >> 32) as u32);
    write_volatile(prdt.add(8) as *mut u32, 0);
    // Do not set IOC (bit31). We poll PxCI, and unsolicited AHCI IRQs can
    // crash the current kernel because PCI IRQ routing is not installed yet.
    write_volatile(prdt.add(12) as *mut u32, SECTOR_SIZE as u32 - 1);

    write_volatile(&mut (*port).ie, 0);
    write_volatile(&mut (*port).serr, 0xFFFF_FFFF);
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    write_volatile(&mut (*port).sact, 0);
    core::sync::atomic::fence(Ordering::SeqCst);
    write_volatile(&mut (*port).ci, 1);
    let mut i = 0usize;
    let mut task_file_error = false;
    while i < AHCI_TIMEOUT {
        if (read_volatile(&(*port).is) & HBA_PxIS_TFES) != 0 { task_file_error = true; }
        if (read_volatile(&(*port).ci) & 1) == 0 { break; }
        core::hint::spin_loop();
        i += 1;
    }
    if (read_volatile(&(*port).ci) & 1) != 0 { clear_command_error(port); return false; }
    if task_file_error || (read_volatile(&(*port).is) & HBA_PxIS_TFES) != 0 { clear_command_error(port); return false; }
    if (read_volatile(&(*port).tfd) & 0x21) != 0 { clear_command_error(port); return false; }
    core::sync::atomic::fence(Ordering::SeqCst);
    if !write { core::ptr::copy_nonoverlapping(core::ptr::addr_of!(DMA_BUF) as *const u8, buf.as_mut_ptr(), SECTOR_SIZE); }
    write_volatile(&mut (*port).is, 0xFFFF_FFFF);
    true
}
