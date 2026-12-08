//! Shared legacy x86 PCI config-space access (Mechanism #1).
//! CF8/CFC form ONE global address/data transaction. Every kernel client must
//! use these wrappers; locking only the NIC module was insufficient when the
//! USB, storage, temperature and CPU drivers accessed the same ports.
//! IRQs are masked while the lock is held. Never call these helpers from a
//! context that already holds the PCI lock.
use x86_64::instructions::{interrupts, port::Port};
static PCI_LOCK: crate::sync::Locked<()> = crate::sync::Locked::new(());
const ADDRESS: u16 = 0xCF8;
const DATA: u16 = 0xCFC;

#[inline]
fn address(bus:u8, slot:u8, func:u8, offset:u8)->u32 {
    0x8000_0000 | ((bus as u32)<<16) | ((slot as u32)<<11)
        | ((func as u32)<<8) | ((offset as u32)&0xfc)
}

/// Read a naturally aligned DWORD of the first 256 bytes of PCI config space.
pub fn read_u32(bus:u8, slot:u8, func:u8, offset:u8)->u32 {
    interrupts::without_interrupts(|| {
        let _guard=PCI_LOCK.lock();
        let mut a=Port::<u32>::new(ADDRESS);
        let mut d=Port::<u32>::new(DATA);
        unsafe { a.write(address(bus,slot,func,offset)); d.read() }
    })
}

/// Full DWORD write; callers must not use this for W1C status registers.
pub fn write_u32(bus:u8, slot:u8, func:u8, offset:u8, value:u32) {
    interrupts::without_interrupts(|| {
        let _guard=PCI_LOCK.lock();
        let mut a=Port::<u32>::new(ADDRESS);
        let mut d=Port::<u32>::new(DATA);
        unsafe { a.write(address(bus,slot,func,offset)); d.write(value); }
    });
}

/// Atomic 16-bit RMW: deliberately touches only the selected halfword,
/// keeping adjacent status bits (often write-one-to-clear) unchanged.
pub fn update_u16(bus:u8, slot:u8, func:u8, offset:u8, set:u16, clear:u16) {
    interrupts::without_interrupts(|| {
        let _guard=PCI_LOCK.lock();
        let mut a=Port::<u32>::new(ADDRESS);
        let mut d=Port::<u16>::new(DATA + (offset as u16 & 2));
        unsafe {
            a.write(address(bus,slot,func,offset));
            let old=d.read();
            d.write((old & !clear) | set);
        }
    });
}

/// Write only a PCI config 16-bit control word. Unlike a read-modify-write
/// across the whole DWORD this does not accidentally acknowledge adjacent
/// write-one-to-clear status flags (notably PMCSR.PME_Status).
pub fn write_u16(bus:u8, slot:u8, func:u8, offset:u8, value:u16) {
    interrupts::without_interrupts(|| {
        let _guard=PCI_LOCK.lock();
        let mut a=Port::<u32>::new(ADDRESS);
        let mut d=Port::<u16>::new(DATA + (offset as u16 & 2));
        unsafe { a.write(address(bus,slot,func,offset)); d.write(value); }
    });
}

/// Read-only MCFG/ECAM cross-check for a PCI function. Legacy CF8 remains
/// the default: a missing/invalid MCFG or unmapped ECAM page fails closed.
/// Never fabricate an address or probe an absent host bridge.
pub fn read_mcfg_u32(bus:u8, slot:u8, func:u8, offset:u16)->Option<u32>{
    if offset>0xffc || (offset&3)!=0{return None;}
    let base=crate::acpi::mcfg_function_phys(bus,slot,func)?;
    let phys=base.checked_add(offset as u64)?;
    // Device MMIO must not be accessed from a write-back cached mapping.
    if !crate::paging::mark_mmio_uncached(base,4096) {return None;}
    let virt=crate::paging::safe_map_phys_range(phys,4)?;
    Some(unsafe{core::ptr::read_volatile(virt as *const u32)})
}
