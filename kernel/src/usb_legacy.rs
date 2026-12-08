//! Best-effort USB legacy helper for real PCs without a native USB-HID stack yet.
//!
//! On many BIOS boots, USB keyboards/mice are translated by firmware into the
//! i8042 PS/2 controller until the OS takes USB ownership. KosmOS does not take
//! ownership here; it only detects USB controllers and deliberately leaves BIOS
//! legacy emulation alone so HP/USB-A mice have the best chance to appear as AUX
//! mouse bytes on port 0x60/IRQ12.

use core::sync::atomic::{AtomicBool, Ordering};

static USB_CONTROLLER_SEEN: AtomicBool = AtomicBool::new(false);
static USB_LEGACY_PROBED: AtomicBool = AtomicBool::new(false);

fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}


/// Probe USB controllers and avoid accidentally disabling BIOS legacy mouse
/// emulation. This is intentionally safe: no BAR MMIO access, no controller reset.
pub fn init_for_bios_legacy_mouse() {
    if USB_LEGACY_PROBED.swap(true, Ordering::SeqCst) { return; }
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
                    if class == 0x0C && subclass == 0x03 {
                        USB_CONTROLLER_SEEN.store(true, Ordering::SeqCst);
                        // EHCI has a legacy support extended capability pointer
                        // in the MMIO capability area, but touching MMIO without
                        // a mapper caused faults on this project before. Do not
                        // claim OS ownership here; keep firmware translation alive.
                        // The PCI Status word contains W1C flags; change only
                        // the 16-bit Command word, never the complete DWORD.
                        // Do not enable bus mastering or reset the controller.
                        crate::pci::update_u16(bus as u8, slot, func, 0x04, 0x0003, 0);
                        let _ = prog_if;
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
}

pub fn usb_controller_seen() -> bool { USB_CONTROLLER_SEEN.load(Ordering::SeqCst) }
