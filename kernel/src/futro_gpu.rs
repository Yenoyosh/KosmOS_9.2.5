//! Read-only discovery of the integrated Radeon HD 6250 in the G-T44R FUTRO S900.
//! Deliberately does not change display registers or PCI command bits: the
//! boot framebuffer remains owned by the existing display driver.
use core::sync::atomic::{AtomicU8, Ordering};
use x86_64::instructions::port::Port;

// 0 = not probed, 1 = absent, 2 = target discovered/driver probe initialized,
// 3 = another display controller. Hardware acceleration is not initialized.
static STATE: AtomicU8 = AtomicU8::new(0);

pub fn init() {
    let mut other = false;
    for bus in 0..=255u16 {
        for slot in 0..32u8 {
            let id = crate::pci::read_u32(bus as u8, slot, 0, 0);
            if id == u32::MAX || id & 0xffff == 0xffff { continue; }
            let header = crate::pci::read_u32(bus as u8, slot, 0, 0x0c);
            let functions = if header & 0x0080_0000 != 0 { 8 } else { 1 };
            for function in 0..functions {
                let id = if function == 0 { id } else { crate::pci::read_u32(bus as u8, slot, function, 0) };
                if id == u32::MAX || id & 0xffff == 0xffff { continue; }
                let class = crate::pci::read_u32(bus as u8, slot, function, 0x08);
                if (class >> 24) != 0x03 { continue; }
                if id & 0xffff == 0x1002 && matches!(id >> 16, 0x9804 | 0x9805) {
                    STATE.store(2, Ordering::Release);
                    return;
                }
                other = true;
            }
        }
    }
    STATE.store(if other { 3 } else { 1 }, Ordering::Release);
}



/// Best-effort display recovery for the FUTRO's VGA-compatible Radeon path.
/// This deliberately does NOT change clocks, timings, EDID data or AMD MMIO.
/// It only clears the standard VGA "screen off" bit and re-enables the VGA
/// attribute-controller video output latch. On non-target GPUs it does nothing.
pub fn compat_display_unblank() -> bool {
    if STATE.load(Ordering::Acquire) != 2 { return false; }
    unsafe {
        // Sequencer index 1, bit 5 = Screen Off. Preserve every other bit.
        let mut seq_index = Port::<u8>::new(0x3C4);
        let mut seq_data = Port::<u8>::new(0x3C5);
        seq_index.write(0x01);
        let clocking = seq_data.read();
        if clocking & 0x20 != 0 { seq_data.write(clocking & !0x20); }

        // Reading Input Status #1 resets the attribute-controller flip-flop;
        // writing 0x20 then selects palette access from video memory (display on).
        let mut status = Port::<u8>::new(0x3DA);
        let _ = status.read();
        let mut attr = Port::<u8>::new(0x3C0);
        attr.write(0x20);
    }
    true
}

pub fn target_hd6250_ready() -> bool { STATE.load(Ordering::Acquire) == 2 }

pub fn status() -> &'static str {
    match STATE.load(Ordering::Acquire) {
        2 => "HD 6250: PCI bereit", // Display engine and acceleration remain uninitialized.
        3 => "Andere GPU erkannt",
        1 => "Keine GPU erkannt",
        _ => "Noch nicht geprüft",
    }
}

/// Browser image blit entry point. The HD 6250 is detected, but KosmOS does
/// not yet take ownership of its command processor/MMIO rings. Returning false
/// is intentional: image_present will use the safe composited CPU framebuffer
/// fallback until a verified accelerated backend is initialized.
pub fn blit_rgba_scaled(_x:usize,_y:usize,_w:usize,_h:usize,_sw:usize,_sh:usize,_data:&[u8])->bool {
    false
}
pub fn image_acceleration_ready()->bool { false }
