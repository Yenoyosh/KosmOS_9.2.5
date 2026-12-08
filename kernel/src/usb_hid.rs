//! Native USB 1.1 host support for the FUTRO S900.
//!
//! The AMD Hudson FCH exposes EHCI controllers plus OHCI companion controllers.
//! KosmOS must take native ownership to keep the USB mouse and installer stick
//! available. On the real FUTRO that ownership hand-off ends the BIOS USB->i8042
//! keyboard translation, so the boot keyboard is continued natively afterwards.
//! Keyboard initialization is intentionally minimal: SET_CONFIGURATION plus one
//! best-effort SET_PROTOCOL(BOOT); no SET_IDLE, LED, reset, or vendor requests.

#![allow(dead_code, unsafe_op_in_unsafe_fn)]

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, Ordering};

use crate::sync::Locked;

const MAX_OHCI: usize = 8;
const MAX_CONTROL_DATA: usize = 2048;
const USB_TIMEOUT: usize = 30_000_000;

const HC_CONTROL: usize = 0x04;
const HC_COMMAND_STATUS: usize = 0x08;
const HC_INTERRUPT_STATUS: usize = 0x0C;
const HC_INTERRUPT_ENABLE: usize = 0x10;
const HC_INTERRUPT_DISABLE: usize = 0x14;
const HC_HCCA: usize = 0x18;
const HC_CONTROL_HEAD_ED: usize = 0x20;
const HC_BULK_HEAD_ED: usize = 0x28;
const HC_FM_INTERVAL: usize = 0x34;
const HC_PERIODIC_START: usize = 0x40;
const HC_LS_THRESHOLD: usize = 0x44;
const HC_RH_DESCRIPTOR_A: usize = 0x48;
const HC_RH_STATUS: usize = 0x50;
const HC_RH_PORT_STATUS: usize = 0x54;

const OHCI_CTRL_PLE: u32 = 1 << 2;
const OHCI_CTRL_CLE: u32 = 1 << 4;
const OHCI_CTRL_BLE: u32 = 1 << 5;
const OHCI_CTRL_HCFS_MASK: u32 = 3 << 6;
const OHCI_CTRL_OPERATIONAL: u32 = 2 << 6;
const OHCI_CTRL_IR: u32 = 1 << 8;
const OHCI_CMD_HCR: u32 = 1 << 0;
const OHCI_CMD_CLF: u32 = 1 << 1;
const OHCI_CMD_BLF: u32 = 1 << 2;
const OHCI_CMD_OCR: u32 = 1 << 3;

const RH_PS_CCS: u32 = 1 << 0;
const RH_PS_PES: u32 = 1 << 1;
const RH_PS_PRS: u32 = 1 << 4;
const RH_PS_PPS: u32 = 1 << 8;
const RH_PS_LSDA: u32 = 1 << 9;
const RH_PS_CHANGE_MASK: u32 = 0x001f_0000;
const RH_PS_PRSC: u32 = 1 << 20;

const ED_DIR_FROM_TD: u32 = 0 << 11;
const ED_DIR_OUT: u32 = 1 << 11;
const ED_DIR_IN: u32 = 2 << 11;
const ED_LOW_SPEED: u32 = 1 << 13;
const ED_SKIP: u32 = 1 << 14;

const TD_CC_NOT_ACCESSED: u32 = 0xF << 28;
const TD_ERROR_COUNT_3: u32 = 3 << 26;
const TD_TOGGLE_DATA0: u32 = 2 << 24;
const TD_TOGGLE_DATA1: u32 = 3 << 24;
const TD_DELAY_NO_INTERRUPT: u32 = 7 << 21;
const TD_DP_SETUP: u32 = 0 << 19;
const TD_DP_OUT: u32 = 1 << 19;
const TD_DP_IN: u32 = 2 << 19;
const TD_BUFFER_ROUNDING: u32 = 1 << 18;

#[repr(C, align(256))]
struct Hcca {
    interrupt_table: [u32; 32],
    frame_number: u16,
    pad1: u16,
    done_head: u32,
    reserved: [u8; 120],
}
impl Hcca { const fn new() -> Self { Self { interrupt_table: [0; 32], frame_number: 0, pad1: 0, done_head: 0, reserved: [0; 120] } } }

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Ed { flags: u32, tail_p: u32, head_p: u32, next_ed: u32 }
impl Ed { const fn new() -> Self { Self { flags: 0, tail_p: 0, head_p: 0, next_ed: 0 } } }

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Td { flags: u32, cbp: u32, next_td: u32, be: u32 }
impl Td { const fn new() -> Self { Self { flags: 0, cbp: 0, next_td: 0, be: 0 } } }

#[repr(C, align(16))]
struct TransferArea {
    control_ed: Ed,
    control_tds: [Td; 4],
    bulk_ed: Ed,
    bulk_tds: [Td; 2],
    mouse_ed: Ed,
    mouse_tds: [Td; 2],
    keyboard_ed: Ed,
    keyboard_tds: [Td; 2],
    setup: [u8; 8],
    data: [u8; MAX_CONTROL_DATA],
    mouse_data: [u8; 64],
    keyboard_data: [u8; 64],
}
impl TransferArea {
    const fn new() -> Self {
        Self {
            control_ed: Ed::new(), control_tds: [Td::new(); 4],
            bulk_ed: Ed::new(), bulk_tds: [Td::new(); 2],
            mouse_ed: Ed::new(), mouse_tds: [Td::new(); 2],
            keyboard_ed: Ed::new(), keyboard_tds: [Td::new(); 2],
            setup: [0; 8], data: [0; MAX_CONTROL_DATA], mouse_data: [0; 64], keyboard_data: [0; 64],
        }
    }
}

#[derive(Clone, Copy)]
struct OhciController {
    active: bool,
    mmio: usize,
    bus: u8,
    slot: u8,
    func: u8,
    ports: u8,
}
impl OhciController { const fn empty() -> Self { Self { active: false, mmio: 0, bus: 0, slot: 0, func: 0, ports: 0 } } }

#[derive(Clone, Copy)]
struct MouseDevice {
    present: bool,
    controller: u8,
    address: u8,
    low_speed: bool,
    control_mps: u16,
    interface: u8,
    endpoint: u8,
    max_packet: u16,
    interval: u8,
    toggle: bool,
    boot_protocol: bool,
    logitech_receiver: bool,
    layouts: crate::hid_mouse::MouseReports,
    last_buttons: u16,
    last_wheel_raw: i8,
    last_report_len: u8,
    last_raw: [u8; 16],
    accepted: u32,
    rejected: u32,
}
impl MouseDevice { const fn empty() -> Self { Self { present: false, controller: 0, address: 0, low_speed: false, control_mps: 8, interface: 0, endpoint: 0, max_packet: 8, interval: 10, toggle: false, boot_protocol: false, logitech_receiver: false, layouts: crate::hid_mouse::MouseReports::empty(), last_buttons: 0, last_wheel_raw: 0, last_report_len: 0, last_raw: [0; 16], accepted: 0, rejected: 0 } } }

#[derive(Clone, Copy)]
struct KeyboardDevice {
    present: bool,
    controller: u8,
    address: u8,
    low_speed: bool,
    control_mps: u16,
    interface: u8,
    endpoint: u8,
    max_packet: u16,
    interval: u8,
    toggle: bool,
    boot_protocol: bool,
    report_offset: u8,
    last_keys: [u8; 6],
    last_modifiers: u8,
    caps_lock: bool,
    repeat_code: u8,
    repeat_modifiers: u8,
    repeat_start_tick: u64,
    repeat_last_tick: u64,
}
impl KeyboardDevice {
    const fn empty() -> Self {
        Self {
            present: false, controller: 0, address: 0, low_speed: false, control_mps: 8, interface: 0, endpoint: 0,
            max_packet: 8, interval: 10, toggle: false, boot_protocol: false, report_offset: 0xFF,
            last_keys: [0; 6], last_modifiers: 0, caps_lock: false,
            repeat_code: 0, repeat_modifiers: 0, repeat_start_tick: 0, repeat_last_tick: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct StorageDevice {
    present: bool,
    controller: u8,
    address: u8,
    low_speed: bool,
    control_mps: u16,
    interface: u8,
    ep_in: u8,
    ep_out: u8,
    mps_in: u16,
    mps_out: u16,
    toggle_in: bool,
    toggle_out: bool,
    block_count: u32,
    block_size: u32,
    tag: u32,
}
impl StorageDevice { const fn empty() -> Self { Self { present: false, controller: 0, address: 0, low_speed: false, control_mps: 8, interface: 0, ep_in: 0, ep_out: 0, mps_in: 64, mps_out: 64, toggle_in: false, toggle_out: false, block_count: 0, block_size: 0, tag: 1 } } }

struct UsbState {
    initialized: bool,
    controllers: [OhciController; MAX_OHCI],
    hcca: [Hcca; MAX_OHCI],
    controller_count: usize,
    next_address: u8,
    enumerated_ports: [u32; MAX_OHCI],
    mouse: MouseDevice,
    keyboard: KeyboardDevice,
    storage: StorageDevice,
    transfer: TransferArea,
}
impl UsbState {
    const fn new() -> Self {
        Self {
            initialized: false,
            controllers: [OhciController::empty(); MAX_OHCI],
            hcca: [
                Hcca::new(), Hcca::new(), Hcca::new(), Hcca::new(),
                Hcca::new(), Hcca::new(), Hcca::new(), Hcca::new(),
            ],
            controller_count: 0,
            next_address: 1,
            enumerated_ports: [0; MAX_OHCI],
            mouse: MouseDevice::empty(),
            keyboard: KeyboardDevice::empty(),
            storage: StorageDevice::empty(),
            transfer: TransferArea::new(),
        }
    }
}

static USB: Locked<UsbState> = Locked::new(UsbState::new());
static INIT_DONE: AtomicBool = AtomicBool::new(false);
static NATIVE_MOUSE_READY: AtomicBool = AtomicBool::new(false);
static NATIVE_KEYBOARD_READY: AtomicBool = AtomicBool::new(false);
static NATIVE_STORAGE_READY: AtomicBool = AtomicBool::new(false);

fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}
fn pci_write_u32(bus:u8,slot:u8,func:u8,offset:u8,value:u32){crate::pci::write_u32(bus,slot,func,offset,value);}

fn pci_mmio_bar(bus: u8, slot: u8, func: u8, offset: u8) -> Option<u64> {
    let low = pci_read_u32(bus, slot, func, offset);
    if low == 0 || low == 0xFFFF_FFFF || (low & 1) != 0 { return None; }
    let kind = (low >> 1) & 0x3;
    let mut value = (low & 0xFFFF_FFF0) as u64;
    if kind == 0x2 {
        let high = pci_read_u32(bus, slot, func, offset.wrapping_add(4));
        value |= (high as u64) << 32;
    }
    if value == 0 { None } else { Some(value) }
}


unsafe fn mmio_read32(base: usize, off: usize) -> u32 { read_volatile((base + off) as *const u32) }
unsafe fn mmio_write32(base: usize, off: usize, value: u32) { write_volatile((base + off) as *mut u32, value); }
unsafe fn mmio_read8(base: usize, off: usize) -> u8 { read_volatile((base + off) as *const u8) }

fn phys32<T>(ptr: *const T) -> Option<u32> {
    let phys = crate::paging::virt_to_phys(ptr as u64)?;
    if phys > u32::MAX as u64 { None } else { Some(phys as u32) }
}

fn td_ok(td: &Td) -> bool { ((unsafe { read_volatile(&td.flags) } >> 28) & 0xF) == 0 }
fn ed_done(ed: &Ed) -> bool { (unsafe { read_volatile(&ed.head_p) } & !0xF) == (unsafe { read_volatile(&ed.tail_p) } & !0xF) }

fn wait_spin(count: usize) {
    let mut i=0usize;
    while i<count {
        crate::bootscreen::heartbeat_from_usb_wait(i);
        core::hint::spin_loop();
        i+=1;
    }
}

fn wait_frames(state: &UsbState, ci: usize, frames: u16) -> bool {
    if ci >= state.controller_count { return false; }
    let start = unsafe { read_volatile(&state.hcca[ci].frame_number) };
    let mut timeout = 0usize;
    loop {
        let now = unsafe { read_volatile(&state.hcca[ci].frame_number) };
        if now.wrapping_sub(start) >= frames { return true; }
        timeout += 1;
        if timeout >= USB_TIMEOUT { return false; }
        crate::bootscreen::heartbeat_from_usb_wait(timeout);
        core::hint::spin_loop();
    }
}

// OHCI updates a TD's CBP to the next unread byte on a short IN packet.
// A completed full-buffer transfer has CBP=0. Do not assume wMaxPacketSize
// equals a HID report length: 64-byte endpoints often send 13-byte reports.
fn actual_interrupt_report_len(td: &Td, data: &[u8], requested: usize) -> Option<usize> {
    if requested == 0 || requested > data.len() { return None; }
    let start = phys32(data.as_ptr())?;
    let cbp = unsafe { read_volatile(&td.cbp) };
    if cbp == 0 { return Some(requested); }
    let end = start.checked_add(requested as u32)?;
    if cbp < start || cbp > end { return None; }
    let transferred = (cbp - start) as usize;
    if transferred == 0 { return None; }
    Some(transferred)
}

fn decode_native_mouse(m: MouseDevice, packet: &[u8]) -> Option<(crate::hid_mouse::MouseSample, u8)> {
    if m.logitech_receiver {
        // Choose exactly one report ID/layout based on the HID descriptor.
        if let Some(sample) = m.layouts.decode(packet) {
            let width = m.layouts.x_width_for(packet).unwrap_or(16);
            return Some((sample, width));
        }
        // Logitech's 13-byte high-resolution mouse-only packet is unnumbered:
        // byte 0 is buttons, not a report ID. Never auto-detect shifted offsets.
        if let Some(sample) = crate::hid_mouse::decode_lightspeed_unnumbered_13(packet) {
            return Some((sample, 16));
        }
        if m.boot_protocol {
            return crate::hid_mouse::boot_mouse_report(packet).map(|r| (r, 8));
        }
        None
    } else if m.boot_protocol {
        crate::hid_mouse::boot_mouse_report(packet).map(|r| (r, 8))
    } else { None }
}


fn scale_native_mouse_axis(value: i32, bits: u8, y_axis: bool) -> i16 {
    if value == 0 { return 0; }
    // Preserve the historical fine Y adjustment on 12-bit receivers.
    // 16-bit LIGHTSPEED high-resolution movement is halved to avoid jumps.
    let (num, den) = if bits == 12 {
        if y_axis { (1i32, 4i32) } else { (2i32, 3i32) }
    } else if bits == 16 { (1, 2) } else {
        if y_axis { (1, 4) } else { (2, 3) }
    };
    let scaled = value * num / den;
    let scaled = if scaled == 0 { if value > 0 { 1 } else { -1 } } else { scaled };
    scaled.clamp(-220, 220) as i16
}

// Report layouts vary by firmware; reject absurd raw motion instead of
// turning one bad packet into a hard snap to an edge.
fn safe_native_mouse_event(report: crate::hid_mouse::MouseSample, x_bits: u8) -> Option<(i16, i16, i8, u16)> {
    if report.dx < -440 || report.dx > 440 || report.dy < -440 || report.dy > 440
        || report.wheel < -8 || report.wheel > 8 {
        return None;
    }
    let mut dx = scale_native_mouse_axis(report.dx, x_bits, false);
    let mut dy = scale_native_mouse_axis(report.dy, x_bits, true);
    let wheel = report.wheel as i8;
    if wheel != 0 { dx = 0; dy = 0; }
    Some((dx, dy, wheel, report.buttons))
}

fn get_hid_mouse_layouts(state: &mut UsbState, ci: usize, address: u8, low: bool,
                         mps: u16, interface: u8, report_length: usize) -> crate::hid_mouse::MouseReports {
    if report_length == 0 || report_length > MAX_CONTROL_DATA {
        return crate::hid_mouse::MouseReports::empty();
    }
    let mut report = [0u8; MAX_CONTROL_DATA];
    // GET_DESCRIPTOR(REPORT 0x22), standard interface request. bRequest=6.
    let setup = [0x81, 0x06, 0, 0x22, interface, 0,
                 report_length as u8, (report_length >> 8) as u8];
    if !control_transfer(state, ci, address, low, mps, setup,
                         &mut report[..report_length], true) {
        return crate::hid_mouse::MouseReports::empty();
    }
    crate::hid_mouse::MouseReports::parse(&report[..report_length]).unwrap_or_else(crate::hid_mouse::MouseReports::empty)
}

fn route_ehci_to_companions(bus: u8, slot: u8, func: u8, bar_phys: u64) {
    if bar_phys == 0 || !crate::paging::mark_mmio_uncached(bar_phys, 0x1000) { return; }
    let Some(base) = crate::paging::phys_to_virt(bar_phys) else { return; };
    // PCI Command occupies the low 16 bits; the upper half is W1C Status.
    // Never echo PCI Status back as a 32-bit write during USB takeover.
    crate::pci::update_u16(bus, slot, func, 0x04, 0x0006, 0);
    unsafe {
        let cap_len = mmio_read8(base, 0) as usize;
        if cap_len < 0x10 || cap_len > 0x80 { return; }
        let hcc_params = mmio_read32(base, 0x08);
        let eecp = ((hcc_params >> 8) & 0xFF) as u8;
        if eecp >= 0x40 {
            let mut legsup = pci_read_u32(bus, slot, func, eecp);
            if (legsup & (1 << 16)) != 0 {
                legsup |= 1 << 24;
                pci_write_u32(bus, slot, func, eecp, legsup);
                let mut n = 0usize;
                while n < 2_000_000 {
                    if (pci_read_u32(bus, slot, func, eecp) & (1 << 16)) == 0 { break; }
                    core::hint::spin_loop(); n += 1;
                }
            }
            if eecp <= 0xF8 { pci_write_u32(bus, slot, func, eecp.wrapping_add(4), 0); }
        }
        let op = base + cap_len;
        let mut usbcmd = read_volatile(op as *const u32);
        usbcmd &= !((1 << 0) | (1 << 4) | (1 << 5));
        write_volatile(op as *mut u32, usbcmd);
        let mut n = 0usize;
        while n < 2_000_000 {
            if (read_volatile((op + 4) as *const u32) & (1 << 12)) != 0 { break; }
            core::hint::spin_loop(); n += 1;
        }
        // CONFIGFLAG=0 hands all root ports back to the OHCI companions.
        // Do not echo PORTSC values back: several PORTSC bits are write-one-to-
        // clear, and replaying a snapshot can clear connection-change state or
        // disturb an attached receiver before OHCI gets a chance to reset it.
        write_volatile((op + 0x40) as *mut u32, 0);
        core::sync::atomic::fence(Ordering::SeqCst);
    }
}

fn init_ohci(state: &mut UsbState, bus: u8, slot: u8, func: u8, bar_phys: u64) -> bool {
    if state.controller_count >= MAX_OHCI || bar_phys == 0 { return false; }
    if !crate::paging::mark_mmio_uncached(bar_phys, 0x1000) { return false; }
    let Some(base) = crate::paging::phys_to_virt(bar_phys) else { return false; };
    let ci = state.controller_count;
    let hcca_phys = match phys32(&state.hcca[ci] as *const Hcca) { Some(v) => v, None => return false };
    unsafe {
        let revision = mmio_read32(base, 0x00) & 0xFF;
        if revision == 0 || revision == 0xFF { return false; }
        // Keep PCI Status (W1C) untouched when enabling OHCI MMIO + DMA.
        crate::pci::update_u16(bus, slot, func, 0x04, 0x0006, 0);

        let mut control = mmio_read32(base, HC_CONTROL);
        if (control & OHCI_CTRL_IR) != 0 {
            mmio_write32(base, HC_COMMAND_STATUS, OHCI_CMD_OCR);
            let mut n = 0usize;
            while n < 3_000_000 {
                control = mmio_read32(base, HC_CONTROL);
                if (control & OHCI_CTRL_IR) == 0 { break; }
                core::hint::spin_loop(); n += 1;
            }
            if (control & OHCI_CTRL_IR) != 0 { return false; }
        }

        let mut fm = mmio_read32(base, HC_FM_INTERVAL);
        mmio_write32(base, HC_COMMAND_STATUS, OHCI_CMD_HCR);
        let mut n = 0usize;
        while n < 3_000_000 {
            if (mmio_read32(base, HC_COMMAND_STATUS) & OHCI_CMD_HCR) == 0 { break; }
            core::hint::spin_loop(); n += 1;
        }
        if (mmio_read32(base, HC_COMMAND_STATUS) & OHCI_CMD_HCR) != 0 { return false; }
        if (fm & 0x3FFF) == 0 {
            let fi = 11_999u32;
            let fsmps = ((fi - 210) * 6) / 7;
            fm = fi | (fsmps << 16);
        }

        core::ptr::write_bytes(&mut state.hcca[ci] as *mut Hcca as *mut u8, 0, core::mem::size_of::<Hcca>());
        mmio_write32(base, HC_INTERRUPT_DISABLE, 0xFFFF_FFFF);
        mmio_write32(base, HC_INTERRUPT_STATUS, 0xFFFF_FFFF);
        mmio_write32(base, HC_HCCA, hcca_phys);
        // OHCI requires the FIT bit to change when software writes a new frame
        // interval value; otherwise some controllers ignore the write.
        fm ^= 1 << 31;
        mmio_write32(base, HC_FM_INTERVAL, fm);
        mmio_write32(base, HC_PERIODIC_START, ((fm & 0x3FFF) * 9) / 10);
        mmio_write32(base, HC_LS_THRESHOLD, 0x628);
        control = (mmio_read32(base, HC_CONTROL) & !(OHCI_CTRL_HCFS_MASK | OHCI_CTRL_CLE | OHCI_CTRL_BLE | OHCI_CTRL_PLE)) | OHCI_CTRL_OPERATIONAL | 3;
        mmio_write32(base, HC_CONTROL, control);

        state.controllers[ci] = OhciController { active: true, mmio: base, bus, slot, func, ports: (mmio_read32(base, HC_RH_DESCRIPTOR_A) & 0xFF) as u8 };
        state.controller_count += 1;

        let rhda = mmio_read32(base, HC_RH_DESCRIPTOR_A);
        if (rhda & (1 << 9)) == 0 { mmio_write32(base, HC_RH_STATUS, 1 << 16); }
        let mut p = 0usize;
        while p < state.controllers[ci].ports as usize {
            mmio_write32(base, HC_RH_PORT_STATUS + p * 4, RH_PS_PPS);
            p += 1;
        }
    }
    // POTPGT is in 2 ms units. Add margin for older southbridges and never
    // enumerate before root-hub power is stable.
    let rhda = unsafe { mmio_read32(base, HC_RH_DESCRIPTOR_A) };
    let potpgt_frames = (((rhda >> 24) & 0xFF) as u16).saturating_mul(2);
    let settle = core::cmp::max(potpgt_frames.saturating_add(40), 120);
    wait_frames(state, ci, settle)
}

fn reset_root_port(state: &UsbState, ci: usize, port: usize) -> Option<bool> {
    let c = state.controllers.get(ci)?;
    if !c.active || port >= c.ports as usize { return None; }
    let off = HC_RH_PORT_STATUS + port * 4;

    let mut attempt = 0u8;
    while attempt < 3 {
        let ps = unsafe { mmio_read32(c.mmio, off) };
        if (ps & RH_PS_CCS) == 0 { return None; }
        unsafe {
            if (ps & RH_PS_CHANGE_MASK) != 0 { mmio_write32(c.mmio, off, ps & RH_PS_CHANGE_MASK); }
            mmio_write32(c.mmio, off, RH_PS_PPS);
        }
        if !wait_frames(state, ci, 20) { return None; }
        unsafe { mmio_write32(c.mmio, off, RH_PS_PRS); }
        if !wait_frames(state, ci, 50) { return None; }

        let mut n = 0usize;
        while n < USB_TIMEOUT {
            let now = unsafe { mmio_read32(c.mmio, off) };
            if (now & RH_PS_CCS) == 0 { return None; }
            if (now & RH_PS_PRSC) != 0 {
                unsafe { mmio_write32(c.mmio, off, RH_PS_PRSC); }
                break;
            }
            core::hint::spin_loop();
            n += 1;
        }
        if n < USB_TIMEOUT {
            let _ = wait_frames(state, ci, 20);
            let ready = unsafe { mmio_read32(c.mmio, off) };
            if (ready & (RH_PS_CCS | RH_PS_PES)) == (RH_PS_CCS | RH_PS_PES) {
                return Some((ready & RH_PS_LSDA) != 0);
            }
        }
        attempt += 1;
    }
    None
}

fn control_transfer(state: &mut UsbState, ci: usize, address: u8, low_speed: bool, mps: u16, setup: [u8; 8], data: &mut [u8], data_in: bool) -> bool {
    if ci >= state.controller_count || data.len() > MAX_CONTROL_DATA { return false; }
    let c = state.controllers[ci];
    if !c.active { return false; }

    state.transfer.setup = setup;
    state.transfer.data.fill(0);
    if !data_in && !data.is_empty() { state.transfer.data[..data.len()].copy_from_slice(data); }
    state.transfer.control_ed = Ed::new();
    state.transfer.control_tds = [Td::new(); 4];

    let ed_phys = match phys32(&state.transfer.control_ed as *const Ed) { Some(v) => v, None => return false };
    let td0 = match phys32(&state.transfer.control_tds[0] as *const Td) { Some(v) => v, None => return false };
    let td1 = match phys32(&state.transfer.control_tds[1] as *const Td) { Some(v) => v, None => return false };
    let td2 = match phys32(&state.transfer.control_tds[2] as *const Td) { Some(v) => v, None => return false };
    let dummy = match phys32(&state.transfer.control_tds[3] as *const Td) { Some(v) => v, None => return false };
    let setup_phys = match phys32(state.transfer.setup.as_ptr()) { Some(v) => v, None => return false };
    let data_phys = if data.is_empty() { 0 } else { match phys32(state.transfer.data.as_ptr()) { Some(v) => v, None => return false } };

    let common = TD_CC_NOT_ACCESSED | TD_ERROR_COUNT_3 | TD_DELAY_NO_INTERRUPT;
    state.transfer.control_tds[0] = Td { flags: common | TD_DP_SETUP | TD_TOGGLE_DATA0, cbp: setup_phys, next_td: if data.is_empty() { td2 } else { td1 }, be: setup_phys + 7 };
    if !data.is_empty() {
        state.transfer.control_tds[1] = Td { flags: common | (if data_in { TD_DP_IN | TD_BUFFER_ROUNDING } else { TD_DP_OUT }) | TD_TOGGLE_DATA1, cbp: data_phys, next_td: td2, be: data_phys + data.len() as u32 - 1 };
    }
    state.transfer.control_tds[2] = Td { flags: common | (if data_in { TD_DP_OUT } else { TD_DP_IN }) | TD_TOGGLE_DATA1, cbp: 0, next_td: dummy, be: 0 };
    state.transfer.control_tds[3] = Td::new();
    state.transfer.control_ed = Ed {
        flags: (address as u32) | ED_DIR_FROM_TD | (if low_speed { ED_LOW_SPEED } else { 0 }) | ((mps as u32) << 16),
        tail_p: dummy,
        head_p: td0,
        next_ed: 0,
    };

    unsafe {
        let ctl = mmio_read32(c.mmio, HC_CONTROL) & !OHCI_CTRL_CLE;
        mmio_write32(c.mmio, HC_CONTROL, ctl);
        mmio_write32(c.mmio, HC_CONTROL_HEAD_ED, ed_phys);
        write_volatile(&mut state.hcca[ci].done_head, 0);
        core::sync::atomic::fence(Ordering::SeqCst);
        mmio_write32(c.mmio, HC_CONTROL, ctl | OHCI_CTRL_CLE);
        mmio_write32(c.mmio, HC_COMMAND_STATUS, OHCI_CMD_CLF);
    }

    let mut n = 0usize;
    while !ed_done(&state.transfer.control_ed) {
        if (unsafe { read_volatile(&state.transfer.control_ed.head_p) } & 1) != 0 { break; }
        n += 1;
        if n >= USB_TIMEOUT { break; }
        crate::bootscreen::heartbeat_from_usb_wait(n);
        core::hint::spin_loop();
    }
    unsafe {
        let ctl = mmio_read32(c.mmio, HC_CONTROL) & !OHCI_CTRL_CLE;
        mmio_write32(c.mmio, HC_CONTROL, ctl);
        mmio_write32(c.mmio, HC_CONTROL_HEAD_ED, 0);
    }
    let ok = ed_done(&state.transfer.control_ed)
        && td_ok(&state.transfer.control_tds[0])
        && (data.is_empty() || td_ok(&state.transfer.control_tds[1]))
        && td_ok(&state.transfer.control_tds[2]);
    if ok && data_in && !data.is_empty() { data.copy_from_slice(&state.transfer.data[..data.len()]); }
    ok
}

fn get_descriptor(state: &mut UsbState, ci: usize, address: u8, low: bool, mps: u16, dtype: u8, index: u8, out: &mut [u8]) -> bool {
    let setup = [0x80, 0x06, index, dtype, 0, 0, (out.len() & 0xFF) as u8, (out.len() >> 8) as u8];
    control_transfer(state, ci, address, low, mps, setup, out, true)
}
fn set_address(state: &mut UsbState, ci: usize, low: bool, address: u8) -> bool {
    control_transfer(state, ci, 0, low, 8, [0x00, 0x05, address, 0, 0, 0, 0, 0], &mut [], false)
}
fn set_configuration(state: &mut UsbState, ci: usize, address: u8, low: bool, mps: u16, config: u8) -> bool {
    control_transfer(state, ci, address, low, mps, [0x00, 0x09, config, 0, 0, 0, 0, 0], &mut [], false)
}
fn class_request_no_data(state: &mut UsbState, ci: usize, address: u8, low: bool, mps: u16, request_type: u8, request: u8, value: u16, index: u16) -> bool {
    control_transfer(state, ci, address, low, mps, [request_type, request, value as u8, (value >> 8) as u8, index as u8, (index >> 8) as u8, 0, 0], &mut [], false)
}

fn set_hid_boot_protocol(state: &mut UsbState, ci: usize, address: u8, low: bool, mps: u16, interface: u8) -> bool {
    let mut attempt = 0u8;
    while attempt < 3 {
        if class_request_no_data(state, ci, address, low, mps, 0x21, 0x0B, 0, interface as u16) {
            return true;
        }
        let _ = wait_frames(state, ci, 10);
        attempt += 1;
    }
    false
}

// Keyboard-specific variant: the controller hand-off, not this HID request, was
// the operation that killed BIOS legacy input in the hardware trace. Still keep
// keyboard class traffic minimal: one BOOT request and a report-mode fallback.
fn set_keyboard_boot_protocol_gently(state: &mut UsbState, ci: usize, address: u8, low: bool, mps: u16, interface: u8) -> bool {
    class_request_no_data(state, ci, address, low, mps, 0x21, 0x0B, 0, interface as u16)
}

fn plausible_keycode(code: u8) -> bool {
    code == 0 || (0x04..=0x73).contains(&code)
}

fn detect_keyboard_report_offset(report: &[u8; 64], len: usize) -> u8 {
    // Boot report: modifier,reserved,key1..key6. Some report-protocol keyboards
    // prefix the same payload with a report ID. Prefer a standard boot report
    // when both interpretations are possible.
    if len >= 8 && report[1] == 0 && report[2..8].iter().all(|&b| plausible_keycode(b)) {
        return 0;
    }
    if len >= 9 && report[2] == 0 && report[3..9].iter().all(|&b| plausible_keycode(b)) {
        return 1;
    }
    0
}

fn enumerate_port(state: &mut UsbState, ci: usize, _port: usize, low: bool) -> bool {
    if state.next_address >= 120 { return false; }
    let mut first = [0u8; 8];
    if !get_descriptor(state, ci, 0, low, 8, 1, 0, &mut first) { return false; }
    let mps0 = match first[7] { 8 | 16 | 32 | 64 => first[7] as u16, _ => 8 };
    let address = state.next_address;
    if !set_address(state, ci, low, address) { return false; }
    state.next_address = state.next_address.saturating_add(1);
    let _ = wait_frames(state, ci, 8);

    let mut dev = [0u8; 18];
    if !get_descriptor(state, ci, address, low, mps0, 1, 0, &mut dev) { return false; }
    let vendor = u16::from_le_bytes([dev[8], dev[9]]);
    let product = u16::from_le_bytes([dev[10], dev[11]]);
    let mut cfg_head = [0u8; 9];
    if !get_descriptor(state, ci, address, low, mps0, 2, 0, &mut cfg_head) { return false; }
    let total = u16::from_le_bytes([cfg_head[2], cfg_head[3]]) as usize;
    if total < 9 || total > MAX_CONTROL_DATA { return false; }
    let mut cfg = [0u8; MAX_CONTROL_DATA];
    if !get_descriptor(state, ci, address, low, mps0, 2, 0, &mut cfg[..total]) { return false; }
    let config_value = cfg[5];

    let mut mouse_if: Option<u8> = None;
    let mut mouse_hid_report_len: usize = 0;
    let mut mouse_ep: Option<(u8, u16, u8)> = None;
    let mut keyboard_if: Option<u8> = None;
    let mut keyboard_ep: Option<(u8, u16, u8)> = None;
    let mut storage_if: Option<u8> = None;
    let mut storage_in: Option<(u8, u16)> = None;
    let mut storage_out: Option<(u8, u16)> = None;
    let mut has_keyboard_interface = false;
    let mut current_kind = 0u8;
    let mut pos = 0usize;
    while pos + 2 <= total {
        let len = cfg[pos] as usize;
        let typ = cfg[pos + 1];
        if len < 2 || pos + len > total { break; }
        if typ == 4 && len >= 9 {
            let ifnum = cfg[pos + 2];
            let class = cfg[pos + 5];
            let subclass = cfg[pos + 6];
            let protocol = cfg[pos + 7];
            current_kind = 0;
            if class == 3 && subclass == 1 && protocol == 1 { has_keyboard_interface = true; }
            if class == 3 && subclass == 1 && protocol == 2 && !state.mouse.present {
                mouse_if = Some(ifnum); mouse_hid_report_len = 0; current_kind = 1;
            } else if class == 3 && subclass == 1 && protocol == 1 && !state.keyboard.present && keyboard_if.is_none() {
                keyboard_if = Some(ifnum); current_kind = 3;
            } else if class == 8 && subclass == 6 && protocol == 0x50 && !state.storage.present {
                storage_if = Some(ifnum); current_kind = 2;
            }
        } else if typ == 0x21 && current_kind == 1 && len >= 9 {
            // HID class descriptor: discover the report descriptor length for
            // this mouse interface. Some composite devices expose more than one.
            let descriptors = cfg[pos + 5] as usize;
            for i in 0..descriptors.min((len - 6) / 3) {
                let off = pos + 6 + i * 3;
                if cfg[off] == 0x22 {
                    mouse_hid_report_len = u16::from_le_bytes([cfg[off + 1], cfg[off + 2]]) as usize;
                    break;
                }
            }
        } else if typ == 5 && len >= 7 {
            let ep = cfg[pos + 2];
            let attr = cfg[pos + 3] & 3;
            let mps = u16::from_le_bytes([cfg[pos + 4], cfg[pos + 5]]) & 0x07ff;
            let interval = cfg[pos + 6];
            if current_kind == 1 && attr == 3 && (ep & 0x80) != 0 && mps > 0 && mps <= 64 {
                mouse_ep = Some((ep & 0x0F, mps, interval));
            }
            if current_kind == 3 && attr == 3 && (ep & 0x80) != 0 && mps >= 8 && mps <= 64 && keyboard_ep.is_none() {
                keyboard_ep = Some((ep & 0x0F, mps, interval));
            }
            if current_kind == 2 && attr == 2 && mps > 0 && mps <= 64 {
                if (ep & 0x80) != 0 { storage_in = Some((ep & 0x0F, mps)); }
                else { storage_out = Some((ep & 0x0F, mps)); }
            }
        }
        pos += len;
    }

    // CU0025 / known PRO X SUPERLIGHT receiver IDs. Do not claim a Bolt
    // receiver (e.g. 046d:c548) merely because its vendor is Logitech.
    let logitech_superlight_receiver = vendor == 0x046d && matches!(product, 0xc54d | 0xc547);
    // Do not mistake a keyboard's macro/pointer interface for the real mouse.
    // Conversely, the known Logitech receiver has a keyboard-shaped auxiliary
    // interface that must not become the system keyboard.
    if has_keyboard_interface && !logitech_superlight_receiver {
        mouse_if = None;
        mouse_ep = None;
    }
    if logitech_superlight_receiver {
        keyboard_if = None;
        keyboard_ep = None;
    }

    if mouse_if.is_none() && keyboard_if.is_none() && storage_if.is_none() { return true; }
    if !set_configuration(state, ci, address, low, mps0, config_value) { return false; }
    let _ = wait_frames(state, ci, 60);
    let mut claimed = false;

    if let (Some(interface), Some((ep, mps, interval))) = (mouse_if, mouse_ep) {
        let layouts = if logitech_superlight_receiver {
            get_hid_mouse_layouts(state, ci, address, low, mps0, interface, mouse_hid_report_len)
        } else { crate::hid_mouse::MouseReports::empty() };
        // The descriptor describes the REPORT protocol, not BOOT. The old
        // implementation unconditionally requested BOOT and then decoded the
        // data as packed 12-bit, which can corrupt both axes and the wheel.
        let report_protocol_ok = logitech_superlight_receiver && class_request_no_data(
            state, ci, address, low, mps0, 0x21, 0x0B, 1, interface as u16);
        let boot_ok = if !logitech_superlight_receiver || (!report_protocol_ok && !layouts.supported()) {
            set_hid_boot_protocol(state, ci, address, low, mps0, interface)
        } else { false };
        let usable = logitech_superlight_receiver || boot_ok;
        if usable {
            state.mouse = MouseDevice {
                present: true, controller: ci as u8, address, low_speed: low, control_mps: mps0, interface, endpoint: ep,
                max_packet: mps, interval: core::cmp::max(interval, 1), toggle: false,
                boot_protocol: boot_ok, logitech_receiver: logitech_superlight_receiver,
                layouts, last_buttons: 0, last_wheel_raw: 0,
                last_report_len: 0, last_raw: [0; 16], accepted: 0, rejected: 0,
            };
            claimed = true;
        }
    }

    if let (Some(interface), Some((ep, mps, interval))) = (keyboard_if, keyboard_ep) {
        // The ownership hand-off necessarily ends BIOS/i8042 translation on this
        // hardware. Continue the same physical keyboard natively, but keep its
        // class initialization deliberately tiny. SET_PROTOCOL(BOOT) is tried
        // once; a stalled request is non-fatal and falls back to report-mode
        // endpoint parsing. SET_IDLE/LED/vendor requests are never sent.
        let boot_ok = set_keyboard_boot_protocol_gently(state, ci, address, low, mps0, interface);
        let _ = wait_frames(state, ci, 30);
        state.keyboard = KeyboardDevice {
            present: true, controller: ci as u8, address, low_speed: low, control_mps: mps0, interface, endpoint: ep,
            max_packet: mps, interval: core::cmp::max(interval, 1), toggle: false,
            boot_protocol: boot_ok, report_offset: if boot_ok { 0 } else { 0xFF },
            last_keys: [0; 6], last_modifiers: 0, caps_lock: false,
            repeat_code: 0, repeat_modifiers: 0, repeat_start_tick: 0, repeat_last_tick: 0,
        };
        claimed = true;
    }

    if let (Some(interface), Some((ep_in, mps_in)), Some((ep_out, mps_out))) = (storage_if, storage_in, storage_out) {
        let _ = class_request_no_data(state, ci, address, low, mps0, 0x21, 0xFF, 0, interface as u16);
        let _ = class_request_no_data(state, ci, address, low, mps0, 0x02, 0x01, 0, (0x80 | ep_in) as u16);
        let _ = class_request_no_data(state, ci, address, low, mps0, 0x02, 0x01, 0, ep_out as u16);
        state.storage = StorageDevice {
            present: true, controller: ci as u8, address, low_speed: low, control_mps: mps0,
            interface, ep_in, ep_out, mps_in, mps_out, toggle_in: false, toggle_out: false,
            block_count: 0, block_size: 0, tag: 1,
        };
        storage_prepare_locked(state);
        if storage_read_capacity_locked(state) {
            claimed = true;
        } else {
            state.storage.present = false;
        }
    }
    // Never reset/re-address a composite receiver after one interface was
    // successfully claimed. Doing so invalidates the already-installed endpoint
    // address and was able to make a working keyboard kill the mouse (or vice
    // versa). Failed optional interfaces remain logged but the device stays put.
    claimed
}

fn bulk_transfer(state: &mut UsbState, ci: usize, address: u8, low: bool, endpoint: u8, mps: u16, input: bool, toggle: &mut bool, data: &mut [u8]) -> bool {
    if ci >= state.controller_count || data.len() > MAX_CONTROL_DATA { return false; }
    let c = state.controllers[ci];
    if !c.active { return false; }
    state.transfer.data.fill(0);
    if !input && !data.is_empty() { state.transfer.data[..data.len()].copy_from_slice(data); }
    state.transfer.bulk_ed = Ed::new();
    state.transfer.bulk_tds = [Td::new(); 2];
    let ed_phys = match phys32(&state.transfer.bulk_ed as *const Ed) { Some(v) => v, None => return false };
    let active_phys = match phys32(&state.transfer.bulk_tds[0] as *const Td) { Some(v) => v, None => return false };
    let dummy_phys = match phys32(&state.transfer.bulk_tds[1] as *const Td) { Some(v) => v, None => return false };
    let data_phys = if data.is_empty() { 0 } else { match phys32(state.transfer.data.as_ptr()) { Some(v) => v, None => return false } };
    let flags = TD_CC_NOT_ACCESSED | TD_ERROR_COUNT_3 | TD_DELAY_NO_INTERRUPT | (if input { TD_DP_IN | TD_BUFFER_ROUNDING } else { TD_DP_OUT });
    state.transfer.bulk_tds[0] = Td { flags, cbp: data_phys, next_td: dummy_phys, be: if data.is_empty() { 0 } else { data_phys + data.len() as u32 - 1 } };
    state.transfer.bulk_ed = Ed {
        flags: address as u32 | ((endpoint as u32) << 7) | (if input { ED_DIR_IN } else { ED_DIR_OUT }) | (if low { ED_LOW_SPEED } else { 0 }) | ((mps as u32) << 16),
        tail_p: dummy_phys,
        head_p: active_phys | if *toggle { 2 } else { 0 },
        next_ed: 0,
    };
    unsafe {
        let ctl = mmio_read32(c.mmio, HC_CONTROL) & !OHCI_CTRL_BLE;
        mmio_write32(c.mmio, HC_CONTROL, ctl);
        mmio_write32(c.mmio, HC_BULK_HEAD_ED, ed_phys);
        write_volatile(&mut state.hcca[ci].done_head, 0);
        core::sync::atomic::fence(Ordering::SeqCst);
        mmio_write32(c.mmio, HC_CONTROL, ctl | OHCI_CTRL_BLE);
        mmio_write32(c.mmio, HC_COMMAND_STATUS, OHCI_CMD_BLF);
    }
    let mut n = 0usize;
    while !ed_done(&state.transfer.bulk_ed) {
        if (unsafe { read_volatile(&state.transfer.bulk_ed.head_p) } & 1) != 0 { break; }
        n += 1;
        if n >= USB_TIMEOUT { break; }
        crate::bootscreen::heartbeat_from_usb_wait(n);
        core::hint::spin_loop();
    }
    unsafe {
        let ctl = mmio_read32(c.mmio, HC_CONTROL) & !OHCI_CTRL_BLE;
        mmio_write32(c.mmio, HC_CONTROL, ctl);
        mmio_write32(c.mmio, HC_BULK_HEAD_ED, 0);
    }
    let ok = ed_done(&state.transfer.bulk_ed) && td_ok(&state.transfer.bulk_tds[0]);
    if ok {
        *toggle = (unsafe { read_volatile(&state.transfer.bulk_ed.head_p) } & 2) != 0;
        if input && !data.is_empty() { data.copy_from_slice(&state.transfer.data[..data.len()]); }
    }
    ok
}

fn bot_command_locked(state: &mut UsbState, cdb: &[u8], data: &mut [u8], input: bool) -> bool {
    if !state.storage.present || cdb.is_empty() || cdb.len() > 16 { return false; }
    let mut dev = state.storage;
    dev.tag = dev.tag.wrapping_add(1).max(1);
    let tag = dev.tag;
    let mut cbw = [0u8; 31];
    cbw[0..4].copy_from_slice(&0x4342_5355u32.to_le_bytes());
    cbw[4..8].copy_from_slice(&tag.to_le_bytes());
    cbw[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    cbw[12] = if input { 0x80 } else { 0 };
    cbw[13] = 0;
    cbw[14] = cdb.len() as u8;
    cbw[15..15 + cdb.len()].copy_from_slice(cdb);

    let mut toggle_out = dev.toggle_out;
    if !bulk_transfer(state, dev.controller as usize, dev.address, dev.low_speed, dev.ep_out, dev.mps_out, false, &mut toggle_out, &mut cbw) {
        return false;
    }
    // The CBW was accepted, so preserve the endpoint's new data toggle even if
    // a later data/CSW phase fails. Losing this state made every following BOT
    // command fail until a physical reconnect on some USB sticks.
    state.storage.toggle_out = toggle_out;
    state.storage.tag = tag;

    let mut toggle_in = dev.toggle_in;
    if !data.is_empty() {
        let ok = if input {
            bulk_transfer(state, dev.controller as usize, dev.address, dev.low_speed, dev.ep_in, dev.mps_in, true, &mut toggle_in, data)
        } else {
            bulk_transfer(state, dev.controller as usize, dev.address, dev.low_speed, dev.ep_out, dev.mps_out, false, &mut toggle_out, data)
        };
        state.storage.toggle_in = toggle_in;
        state.storage.toggle_out = toggle_out;
        if !ok { return false; }
    }

    let mut csw = [0u8; 13];
    if !bulk_transfer(state, dev.controller as usize, dev.address, dev.low_speed, dev.ep_in, dev.mps_in, true, &mut toggle_in, &mut csw) {
        state.storage.toggle_in = toggle_in;
        state.storage.toggle_out = toggle_out;
        return false;
    }
    state.storage.toggle_in = toggle_in;
    state.storage.toggle_out = toggle_out;
    state.storage.tag = tag;
    let residue = u32::from_le_bytes([csw[8], csw[9], csw[10], csw[11]]);
    u32::from_le_bytes([csw[0], csw[1], csw[2], csw[3]]) == 0x5342_5355
        && u32::from_le_bytes([csw[4], csw[5], csw[6], csw[7]]) == tag
        && residue == 0
        && csw[12] == 0
}

fn bot_reset_recovery_locked(state: &mut UsbState) {
    if !state.storage.present { return; }
    let dev = state.storage;
    let _ = class_request_no_data(
        state, dev.controller as usize, dev.address, dev.low_speed, dev.control_mps,
        0x21, 0xFF, 0, dev.interface as u16,
    );
    let _ = class_request_no_data(
        state, dev.controller as usize, dev.address, dev.low_speed, dev.control_mps,
        0x02, 0x01, 0, (0x80 | dev.ep_in) as u16,
    );
    let _ = class_request_no_data(
        state, dev.controller as usize, dev.address, dev.low_speed, dev.control_mps,
        0x02, 0x01, 0, dev.ep_out as u16,
    );
    state.storage.toggle_in = false;
    state.storage.toggle_out = false;
    let _ = wait_frames(state, dev.controller as usize, 20);
}

fn storage_prepare_locked(state: &mut UsbState) {
    // Many USB sticks need one readiness cycle after SET_CONFIGURATION. Keep the
    // transport alive, request sense on CHECK CONDITION, and explicitly start
    // removable media before READ CAPACITY.
    let mut inquiry = [0u8; 36];
    if !bot_command_locked(state, &[0x12, 0, 0, 0, 36, 0], &mut inquiry, true) {
        bot_reset_recovery_locked(state);
    }
    let mut attempt = 0usize;
    while attempt < 10 {
        let mut empty = [0u8; 0];
        if bot_command_locked(state, &[0x00, 0, 0, 0, 0, 0], &mut empty, false) { break; }
        let mut sense = [0u8; 18];
        let _ = bot_command_locked(state, &[0x03, 0, 0, 0, 18, 0], &mut sense, true);
        let _ = wait_frames(state, state.storage.controller as usize, 25);
        attempt += 1;
    }
    let mut empty = [0u8; 0];
    let _ = bot_command_locked(state, &[0x1B, 0, 0, 0, 1, 0], &mut empty, false);
    let _ = wait_frames(state, state.storage.controller as usize, 25);
}

fn storage_read_capacity_locked(state: &mut UsbState) -> bool {
    let mut attempt = 0usize;
    while attempt < 5 {
        let mut data = [0u8; 8];
        if bot_command_locked(state, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut data, true) {
            let last = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            let size = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            if size == 512 && last != u32::MAX {
                state.storage.block_count = last.saturating_add(1);
                state.storage.block_size = size;
                return true;
            }
        }
        bot_reset_recovery_locked(state);
        attempt += 1;
    }
    false
}

// Separate 2-KiB SCSI READ(10) operation for UEFI installer only.
// Existing 512-byte USB HID and installer/BIOS APIs remain unchanged.
fn storage_read_blocks_locked(state: &mut UsbState, lba: u32, blocks: u16, out: &mut [u8]) -> bool {
    if blocks==0 || blocks>4 || out.len()!=blocks as usize*512
        || !state.storage.present || state.storage.block_size!=512
        || lba.checked_add(blocks as u32).map(|end|end>state.storage.block_count).unwrap_or(true)
    { return false; }
    let cdb=[0x28,0,(lba>>24)as u8,(lba>>16)as u8,(lba>>8)as u8,lba as u8,
             0,(blocks>>8)as u8,blocks as u8,0];
    for _ in 0..3 {
        if bot_command_locked(state,&cdb,out,true) {return true;}
        bot_reset_recovery_locked(state);
    }
    false
}

fn storage_read_sector_locked(state: &mut UsbState, lba: u32, out: &mut [u8; 512]) -> bool {
    if !state.storage.present || state.storage.block_size != 512 || lba >= state.storage.block_count { return false; }
    let cdb = [0x28, 0, (lba >> 24) as u8, (lba >> 16) as u8, (lba >> 8) as u8, lba as u8, 0, 0, 1, 0];
    let mut attempt = 0usize;
    while attempt < 3 {
        if bot_command_locked(state, &cdb, out, true) { return true; }
        bot_reset_recovery_locked(state);
        attempt += 1;
    }
    false
}

fn hid_keyboard_event(code: u8, modifiers: u8, caps_lock: bool) -> Option<crate::input::InputEvent> {
    use crate::input::InputEvent;
    let ctrl = (modifiers & 0x11) != 0;
    let shift = (modifiers & 0x22) != 0;
    let altgr = (modifiers & 0x40) != 0;


    // FluentWave keyboard-only shortcuts. No changes to USB enumeration,
    // mouse descriptors, report decoding, polling, or HID axis handling.
    use crate::input::{request_shortcut, UiShortcut};
    let alt=(modifiers & 0x04)!=0;
    if alt && code==0x2b {request_shortcut(UiShortcut::NextWindow);return None;}
    if alt && code==0x3d {request_shortcut(UiShortcut::CloseWindow);return None;}
    if code==0x3b {request_shortcut(if shift{UiShortcut::Rename}else{UiShortcut::Screenshot});return None;}
    if code==0x29 {request_shortcut(if ctrl{UiShortcut::StartMenu}else{UiShortcut::Escape});return None;}
    if ctrl && code==0x1b {request_shortcut(UiShortcut::Cut);return None;}
    if ctrl && code==0x04 {request_shortcut(UiShortcut::SelectAll);return None;}
    // USB HID top-row zero; do not capture AltGr+0.
    if ctrl && !altgr && code==0x27 {request_shortcut(UiShortcut::Yoshu);return None;}

    if code==0x2b{return Some(InputEvent::Printable(if shift{'\u{19}'}else{'\t'}));}
    if ctrl {
        return match code {
            0x16 => Some(InputEvent::CtrlS),
            0x0b => Some(InputEvent::CtrlH),
            0x06 => Some(InputEvent::CtrlC),
            0x19 => Some(InputEvent::CtrlV),
            0x0e => Some(InputEvent::CtrlK),
            0x08 => Some(InputEvent::CtrlE),
            _ => None,
        };
    }
    if let Some(event)=crate::keyboard_numpad::usb(code){return event;}
    match code {
        0x28 => Some(InputEvent::Enter),
        0x2a | 0x4c => Some(InputEvent::Backspace),
        0x4f => Some(InputEvent::Right),
        0x50 => Some(InputEvent::Left),
        0x51 => Some(InputEvent::Down),
        0x52 => Some(InputEvent::Up),
        0x2c => Some(InputEvent::Printable(' ')),
        0x04..=0x1d => {
            let mut ch = match code {
                0x04 => 'a', 0x05 => 'b', 0x06 => 'c', 0x07 => 'd', 0x08 => 'e', 0x09 => 'f',
                0x0a => 'g', 0x0b => 'h', 0x0c => 'i', 0x0d => 'j', 0x0e => 'k', 0x0f => 'l',
                0x10 => 'm', 0x11 => 'n', 0x12 => 'o', 0x13 => 'p', 0x14 => 'q', 0x15 => 'r',
                0x16 => 's', 0x17 => 't', 0x18 => 'u', 0x19 => 'v', 0x1a => 'w', 0x1b => 'x',
                0x1c => 'z', 0x1d => 'y', _ => return None,
            };
            if shift ^ caps_lock { ch = ch.to_ascii_uppercase(); }
            Some(InputEvent::Printable(ch))
        }
        0x1e => Some(InputEvent::Printable(if shift { '!' } else { '1' })),
        0x1f => Some(InputEvent::Printable(if altgr { '²' } else if shift { '"' } else { '2' })),
        0x20 => Some(InputEvent::Printable(if altgr { '³' } else if shift { '§' } else { '3' })),
        0x21 => Some(InputEvent::Printable(if shift { '$' } else { '4' })),
        0x22 => Some(InputEvent::Printable(if shift { '%' } else { '5' })),
        0x23 => Some(InputEvent::Printable(if shift { '&' } else { '6' })),
        0x24 => Some(InputEvent::Printable(if altgr { '{' } else if shift { '/' } else { '7' })),
        0x25 => Some(InputEvent::Printable(if altgr { '[' } else if shift { '(' } else { '8' })),
        0x26 => Some(InputEvent::Printable(if altgr { ']' } else if shift { ')' } else { '9' })),
        0x27 => Some(InputEvent::Printable(if altgr { '}' } else if shift { '=' } else { '0' })),
        0x2d => Some(InputEvent::Printable(if altgr { '\\' } else if shift { '?' } else { 'ß' })),
        0x2e => Some(InputEvent::Printable(if shift { '`' } else { '´' })),
        0x2f => Some(InputEvent::Printable(if shift { 'Ü' } else { 'ü' })),
        0x30 => Some(InputEvent::Printable(if altgr { '~' } else if shift { '*' } else { '+' })),
        0x31 | 0x32 => Some(InputEvent::Printable(if shift { '\'' } else { '#' })),
        0x33 => Some(InputEvent::Printable(if shift { 'Ö' } else { 'ö' })),
        0x34 => Some(InputEvent::Printable(if shift { 'Ä' } else { 'ä' })),
        0x35 => Some(InputEvent::Printable(if shift { '°' } else { '^' })),
        0x36 => Some(InputEvent::Printable(if shift { ';' } else { ',' })),
        0x37 => Some(InputEvent::Printable(if shift { ':' } else { '.' })),
        0x38 => Some(InputEvent::Printable(if shift { '_' } else { '-' })),
        0x64 => Some(InputEvent::Printable(if altgr { '|' } else if shift { '>' } else { '<' })),
        _ => None,
    }
}

fn rebuild_periodic_locked(state: &mut UsbState, rearm_mouse: bool, rearm_keyboard: bool) -> (bool, bool) {
    // Stop periodic traversal before changing ED links or rearming a completed
    // TD. An endpoint that is still pending is left intact, so frequent mouse
    // reports no longer discard an in-flight keyboard report.
    let mut ci = 0usize;
    while ci < state.controller_count {
        let c = state.controllers[ci];
        unsafe {
            let ctl = mmio_read32(c.mmio, HC_CONTROL) & !OHCI_CTRL_PLE;
            mmio_write32(c.mmio, HC_CONTROL, ctl);
            let mut i = 0usize;
            while i < 32 {
                write_volatile(&mut state.hcca[ci].interrupt_table[i], 0);
                i += 1;
            }
            write_volatile(&mut state.hcca[ci].done_head, 0);
        }
        ci += 1;
    }
    core::sync::atomic::fence(Ordering::SeqCst);
    ci = 0;
    while ci < state.controller_count {
        if !wait_frames(state, ci, 2) { return (false, false); }
        ci += 1;
    }

    let mut heads = [0u32; MAX_OHCI];
    let mut mouse_ed_phys = 0u32;
    let mut mouse_armed = false;
    let mut keyboard_armed = false;

    if state.mouse.present {
        let m = state.mouse;
        let mci = m.controller as usize;
        if mci < state.controller_count && m.max_packet > 0 && m.max_packet <= 64 {
            mouse_ed_phys = match phys32(&state.transfer.mouse_ed as *const Ed) { Some(v) => v, None => return (false, false) };
            if rearm_mouse {
                let active = match phys32(&state.transfer.mouse_tds[0] as *const Td) { Some(v) => v, None => return (false, false) };
                let dummy = match phys32(&state.transfer.mouse_tds[1] as *const Td) { Some(v) => v, None => return (false, false) };
                let data = match phys32(state.transfer.mouse_data.as_ptr()) { Some(v) => v, None => return (false, false) };
                state.transfer.mouse_data = [0; 64];
                state.transfer.mouse_tds = [Td::new(); 2];
                state.transfer.mouse_tds[0] = Td {
                    flags: TD_CC_NOT_ACCESSED | TD_ERROR_COUNT_3 | TD_DELAY_NO_INTERRUPT | TD_DP_IN | TD_BUFFER_ROUNDING,
                    cbp: data, next_td: dummy, be: data + m.max_packet as u32 - 1,
                };
                state.transfer.mouse_ed = Ed {
                    flags: m.address as u32 | ((m.endpoint as u32) << 7) | ED_DIR_IN
                        | (if m.low_speed { ED_LOW_SPEED } else { 0 }) | ((m.max_packet as u32) << 16),
                    tail_p: dummy, head_p: active | if m.toggle { 2 } else { 0 }, next_ed: 0,
                };
            } else {
                state.transfer.mouse_ed.next_ed = 0;
            }
            heads[mci] = mouse_ed_phys;
            mouse_armed = true;
        }
    }

    if state.keyboard.present {
        let k = state.keyboard;
        let kci = k.controller as usize;
        if kci < state.controller_count && k.max_packet >= 8 {
            let keyboard_ed_phys = match phys32(&state.transfer.keyboard_ed as *const Ed) { Some(v) => v, None => return (false, false) };
            if rearm_keyboard {
                let active = match phys32(&state.transfer.keyboard_tds[0] as *const Td) { Some(v) => v, None => return (false, false) };
                let dummy = match phys32(&state.transfer.keyboard_tds[1] as *const Td) { Some(v) => v, None => return (false, false) };
                let data = match phys32(state.transfer.keyboard_data.as_ptr()) { Some(v) => v, None => return (false, false) };
                state.transfer.keyboard_data = [0; 64];
                state.transfer.keyboard_tds = [Td::new(); 2];
                let read_len = core::cmp::min(k.max_packet as u32, 64);
                state.transfer.keyboard_tds[0] = Td {
                    flags: TD_CC_NOT_ACCESSED | TD_ERROR_COUNT_3 | TD_DELAY_NO_INTERRUPT | TD_DP_IN | TD_BUFFER_ROUNDING,
                    cbp: data, next_td: dummy, be: data + read_len - 1,
                };
                state.transfer.keyboard_ed = Ed {
                    flags: k.address as u32 | ((k.endpoint as u32) << 7) | ED_DIR_IN
                        | (if k.low_speed { ED_LOW_SPEED } else { 0 }) | ((k.max_packet as u32) << 16),
                    tail_p: dummy, head_p: active | if k.toggle { 2 } else { 0 }, next_ed: 0,
                };
            } else {
                state.transfer.keyboard_ed.next_ed = 0;
            }
            if heads[kci] == 0 {
                heads[kci] = keyboard_ed_phys;
            } else if state.mouse.present && state.mouse.controller as usize == kci && mouse_ed_phys != 0 {
                state.transfer.mouse_ed.next_ed = keyboard_ed_phys;
            }
            keyboard_armed = true;
        }
    }

    ci = 0;
    while ci < state.controller_count {
        let head = heads[ci];
        if head != 0 {
            let mut i = 0usize;
            while i < 32 {
                unsafe { write_volatile(&mut state.hcca[ci].interrupt_table[i], head); }
                i += 1;
            }
            core::sync::atomic::fence(Ordering::SeqCst);
            let c = state.controllers[ci];
            unsafe {
                let ctl = mmio_read32(c.mmio, HC_CONTROL) | OHCI_CTRL_PLE;
                mmio_write32(c.mmio, HC_CONTROL, ctl);
            }
        }
        ci += 1;
    }
    (mouse_armed, keyboard_armed)
}

// Keyboards may NAK their interrupt endpoint while a key stays down.
// Repeating only when an OHCI TD completes made holding a key unreliable.
// The last received report is the source of truth; a new release report stops
// repetition immediately, and this path emits at most one event per PIT tick.
fn held_keyboard_repeat(k: &mut KeyboardDevice) -> Option<crate::input::InputEvent> {
    if !k.present || k.repeat_code == 0 || !k.last_keys.contains(&k.repeat_code) { return None; }
    let now = crate::networkhandle::clock_ticks();
    if now.saturating_sub(k.repeat_start_tick) < 7
        || now.saturating_sub(k.repeat_last_tick) < 2 { return None; }
    let event = hid_keyboard_event(k.repeat_code, k.repeat_modifiers, k.caps_lock)?;
    if !crate::input::repeatable(event) { return None; }
    k.repeat_last_tick = now;
    Some(event)
}

fn collect_periodic_locked(state: &mut UsbState) -> (Option<(i16, i16, i8, bool, bool)>, [Option<crate::input::InputEvent>; 6], Option<crate::input::InputEvent>) {
    let mut mouse_event = None;
    let mut key_events = [None; 6];
    let mut repeat_event = None;
    let mouse_head = unsafe { read_volatile(&state.transfer.mouse_ed.head_p) };
    let keyboard_head = unsafe { read_volatile(&state.transfer.keyboard_ed.head_p) };
    let mouse_halted = state.mouse.present && (mouse_head & 1) != 0;
    let keyboard_halted = state.keyboard.present && (keyboard_head & 1) != 0;
    let mouse_done = state.mouse.present && (ed_done(&state.transfer.mouse_ed) || mouse_halted);
    let keyboard_done = state.keyboard.present && (ed_done(&state.transfer.keyboard_ed) || keyboard_halted);
    if !mouse_done && !keyboard_done {
        repeat_event = held_keyboard_repeat(&mut state.keyboard);
        return (mouse_event, key_events, repeat_event);
    }

    if mouse_done {
        let ok = !mouse_halted && td_ok(&state.transfer.mouse_tds[0]);
        state.mouse.toggle = (mouse_head & 2) != 0;
        if mouse_halted {
            let m = state.mouse;
            let _ = class_request_no_data(
                state, m.controller as usize, m.address, m.low_speed, m.control_mps,
                0x02, 0x01, 0, (0x80 | m.endpoint) as u16,
            );
            state.mouse.toggle = false;
        } else if ok {
            let tail = actual_interrupt_report_len(
                &state.transfer.mouse_tds[0], &state.transfer.mouse_data,
                state.mouse.max_packet as usize,
            );
            let parsed = tail.and_then(|actual| {
                decode_native_mouse(state.mouse, &state.transfer.mouse_data[..actual])
                    .and_then(|(sample, bits)| safe_native_mouse_event(sample, bits))
            });
            state.mouse.last_report_len = tail.unwrap_or(0) as u8;
            // Keep a bounded snapshot for `futrodiag`: if the firmware truly
            // changed the report layout we can identify it without guessing.
            let mut snapshot = [0u8; 16];
            let copy_len = tail.unwrap_or(0).min(snapshot.len());
            snapshot[..copy_len].copy_from_slice(&state.transfer.mouse_data[..copy_len]);
            state.mouse.last_raw = snapshot;
            if let Some((dx, dy, wheel_raw, buttons)) = parsed {
                state.mouse.accepted = state.mouse.accepted.saturating_add(1);
                // USB already emits one wheel delta per completed report. The
                // first motion packet and buttons must not be treated as an ID.
                let wheel = if wheel_raw != 0 && state.mouse.last_wheel_raw == 0 {
                    wheel_raw
                } else { 0 };
                state.mouse.last_wheel_raw = wheel_raw;
                if dx != 0 || dy != 0 || wheel != 0 || buttons != state.mouse.last_buttons {
                    state.mouse.last_buttons = buttons;
                    mouse_event = Some((dx, dy, wheel, (buttons & 1) != 0, (buttons & 2) != 0));
                }
            } else {
                state.mouse.rejected = state.mouse.rejected.saturating_add(1);
            }
        }
    }

    if keyboard_done {
        let ok = !keyboard_halted && td_ok(&state.transfer.keyboard_tds[0]);
        state.keyboard.toggle = (keyboard_head & 2) != 0;
        if keyboard_halted {
            let k = state.keyboard;
            let _ = class_request_no_data(
                state, k.controller as usize, k.address, k.low_speed, k.control_mps,
                0x02, 0x01, 0, (0x80 | k.endpoint) as u16,
            );
            state.keyboard.toggle = false;
        } else if ok {
            let report = state.transfer.keyboard_data;
            let report_len = core::cmp::min(state.keyboard.max_packet as usize, report.len());
            if state.keyboard.report_offset == 0xFF {
                state.keyboard.report_offset = detect_keyboard_report_offset(&report, report_len);
            }
            let off = state.keyboard.report_offset as usize;
            if report_len >= off + 8 {
                let modifiers = report[off];
                let current_keys = &report[off + 2..off + 8];
                let now = crate::networkhandle::clock_ticks();
                let mut out = 0usize;
                let mut i = 0usize;
                while i < current_keys.len() && out < key_events.len() {
                    let code = current_keys[i];
                    if code != 0 && !state.keyboard.last_keys.contains(&code) {
                        crate::rndm::stir(((code as u64) << 8) | modifiers as u64);
                        if code == 0x39 {
                            state.keyboard.caps_lock = !state.keyboard.caps_lock;
                        } else if let Some(event) = hid_keyboard_event(code, modifiers, state.keyboard.caps_lock) {
                            key_events[out] = Some(event);
                            out += 1;
                            if state.keyboard.repeat_code == 0 && crate::input::repeatable(event) {
                                state.keyboard.repeat_code = code;
                                state.keyboard.repeat_modifiers = modifiers;
                                state.keyboard.repeat_start_tick = now;
                                state.keyboard.repeat_last_tick = now;
                            }
                        }
                    }
                    i += 1;
                }

                if state.keyboard.repeat_code != 0 {
                    if !current_keys.contains(&state.keyboard.repeat_code) {
                        state.keyboard.repeat_code = 0;
                    } else {
                        state.keyboard.repeat_modifiers = modifiers;
                    }
                }

                state.keyboard.last_keys.copy_from_slice(current_keys);
                state.keyboard.last_modifiers = modifiers;
            }
        }
    }

    let (mouse_armed, keyboard_armed) = rebuild_periodic_locked(state, mouse_done, keyboard_done);
    if !mouse_armed { NATIVE_MOUSE_READY.store(false, Ordering::SeqCst); }
    if !keyboard_armed { NATIVE_KEYBOARD_READY.store(false, Ordering::SeqCst); }
    if keyboard_armed { repeat_event = held_keyboard_repeat(&mut state.keyboard); }
    (mouse_event, key_events, repeat_event)
}

pub fn init() {
    if INIT_DONE.swap(true, Ordering::SeqCst) { return; }
    let mut state = USB.lock();
    if state.initialized { return; }
    crate::console::write_fmt(format_args!("USB native init...\n"));

    // Confirm that companion controllers exist before changing EHCI ownership.
    let mut have_ohci = false;
    let mut bus = 0u16;
    while bus < 256 && !have_ohci {
        let mut slot = 0u8;
        while slot < 32 && !have_ohci {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let cr = pci_read_u32(bus as u8, slot, func, 0x08);
                    if ((cr >> 24) & 0xFF) == 0x0C && ((cr >> 16) & 0xFF) == 0x03 && ((cr >> 8) & 0xFF) == 0x10 {
                        have_ohci = pci_mmio_bar(bus as u8, slot, func, 0x10).is_some();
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
    if !have_ohci {
        state.initialized = true;
        return;
    }

    // Hand ports to companions before resetting OHCI. Resetting OHCI first and
    // transferring ownership afterwards loses the connection-change event on the
    // Hudson FCH and was the reason the Logitech receiver never appeared.
    bus = 0;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let cr = pci_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((cr >> 24) & 0xFF) as u8;
                    let subclass = ((cr >> 16) & 0xFF) as u8;
                    let prog_if = ((cr >> 8) & 0xFF) as u8;
                    if class == 0x0C && subclass == 0x03 && prog_if == 0x20 {
                        if let Some(bar) = pci_mmio_bar(bus as u8, slot, func, 0x10) {
                            route_ehci_to_companions(bus as u8, slot, func, bar);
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
    wait_spin(3_000_000);

    // Now reset and initialize each OHCI companion from a known state.
    bus = 0;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let cr = pci_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((cr >> 24) & 0xFF) as u8;
                    let subclass = ((cr >> 16) & 0xFF) as u8;
                    let prog_if = ((cr >> 8) & 0xFF) as u8;
                    if class == 0x0C && subclass == 0x03 && prog_if == 0x10 {
                        if let Some(bar) = pci_mmio_bar(bus as u8, slot, func, 0x10) {
                            if init_ohci(&mut state, bus as u8, slot, func, bar & !0xFFF) {
                            }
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

    if state.controller_count == 0 {
        state.initialized = true;
        return;
    }

    let count = state.controller_count;
    let mut ci = 0usize;
    while ci < count {
        let _ = wait_frames(&state, ci, 180);
        ci += 1;
    }

    // Multiple passes catch receivers/sticks whose connect state becomes visible
    // only after EHCI ownership and root-hub power have both settled.
    let mut pass = 0u8;
    while pass < 4 {
        ci = 0;
        while ci < count {
            let ports = state.controllers[ci].ports as usize;
            let mut p = 0usize;
            while p < ports {
                let bit = 1u32 << p;
                if (state.enumerated_ports[ci] & bit) == 0 {
                    if let Some(low) = reset_root_port(&state, ci, p) {
                        if enumerate_port(&mut state, ci, p, low) {
                            state.enumerated_ports[ci] |= bit;
                        }
                    }
                }
                p += 1;
            }
            ci += 1;
        }
        if state.mouse.present && state.keyboard.present && state.storage.present { break; }
        ci = 0;
        while ci < count { let _ = wait_frames(&state, ci, 120); ci += 1; }
        pass += 1;
    }

    let (mouse_ready, keyboard_ready) = rebuild_periodic_locked(&mut state, true, true);
    NATIVE_MOUSE_READY.store(mouse_ready, Ordering::SeqCst);
    NATIVE_KEYBOARD_READY.store(keyboard_ready, Ordering::SeqCst);
    if mouse_ready { crate::console::mouse_set_enabled(true); }
    NATIVE_STORAGE_READY.store(state.storage.present, Ordering::SeqCst);
    state.initialized = true;
}

pub fn poll() {
    if !NATIVE_MOUSE_READY.load(Ordering::Relaxed) && !NATIVE_KEYBOARD_READY.load(Ordering::Relaxed) { return; }
    let (mouse, keys, repeat_key) = {
        let mut state = USB.lock();
        collect_periodic_locked(&mut state)
    };
    // IRQ1 only enqueues scancodes. No expensive shell/GUI work
    // needs to run with all hardware interrupts disabled any longer.
    // Keep USB lock released during event delivery, as before.
    if let Some((dx, dy, wheel, left, right)) = mouse {
        // USB positive Y is downward; the console expects the opposite sign.
        crate::interrupts::feed_native_mouse_event(dx, -dy, wheel, left, right);
    }
    for event in keys.into_iter().flatten() {
        crate::input::set_repeat_dispatch(false);
        if matches!(event, crate::input::InputEvent::CtrlC) { crate::shell::signal_ctrl_c(); }
        crate::shell::handle_event(event);
    }
    if let Some(event) = repeat_key {
        crate::input::set_repeat_dispatch(true);
        crate::shell::handle_event(event);
        crate::input::set_repeat_dispatch(false);
    }
}

pub fn native_mouse_ready() -> bool { NATIVE_MOUSE_READY.load(Ordering::SeqCst) }
pub fn native_keyboard_ready() -> bool { NATIVE_KEYBOARD_READY.load(Ordering::SeqCst) }
pub fn mass_storage_ready() -> bool { NATIVE_STORAGE_READY.load(Ordering::SeqCst) }
pub fn mass_storage_block_count() -> u32 {
    if !mass_storage_ready() { return 0; }
    USB.lock().storage.block_count
}

pub fn mass_storage_read_sector(lba: u32, out: &mut [u8; 512]) -> bool {
    if !mass_storage_ready() { return false; }
    let mut state = USB.lock();
    storage_read_sector_locked(&mut state, lba, out)
}

/// Reads a USB sector twice and accepts it only when both BOT/SCSI transfers
/// return identical data. Installer code uses this to avoid writing a transient
/// or partially transferred source sector to the internal SSD.
/// For the UEFI installer: read up to four consecutive logical blocks in
/// one BOT command, twice, comparing all bytes before returning success.
pub fn mass_storage_read_blocks_stable(lba:u32,blocks:u16,out:&mut [u8])->bool {
    if blocks==0 || blocks>4 || out.len()!=blocks as usize*512
        || !mass_storage_ready() {return false;}
    let mut a=[0u8;2048];
    let mut b=[0u8;2048];
    let n=blocks as usize*512;
    let mut state=USB.lock();
    if !storage_read_blocks_locked(&mut state,lba,blocks,&mut a[..n])
       || !storage_read_blocks_locked(&mut state,lba,blocks,&mut b[..n])
       || a[..n]!=b[..n] {return false;}
    out.copy_from_slice(&a[..n]);
    true
}

pub fn mass_storage_read_sector_stable(lba: u32, out: &mut [u8; 512]) -> bool {
    let mut a = [0u8; 512];
    let mut b = [0u8; 512];
    if !mass_storage_read_sector(lba, &mut a) || !mass_storage_read_sector(lba, &mut b) || a != b {
        return false;
    }
    *out = a;
    true
}

pub fn installer_source_marker_present() -> bool {
    let mut sector = [0u8; 512];
    if !mass_storage_read_sector_stable(0, &mut sector) { return false; }
    sector[510] == 0x55 && sector[511] == 0xAA && (&sector[432..440] == b"KOSUSB72" || &sector[432..440] == b"KOSUSB82")
}

pub fn diagnostic_report() {
    let state = USB.lock();
    crate::console::write_fmt(format_args!(
        "USB native status: initialized={} OHCI={} keyboard-native={} mouse={} storage={}.\n",
        state.initialized, state.controller_count, NATIVE_KEYBOARD_READY.load(Ordering::Relaxed), NATIVE_MOUSE_READY.load(Ordering::Relaxed), state.storage.present
    ));
    crate::console::write_fmt(format_args!(
        "  Legacy keyboard FIFO overflow={} (512 bytes), Fluent input overflow={} (384 events)\n",
        crate::interrupts::keyboard_overflow_count(),
        crate::shell::desktop_key_overflow_count()
    ));
    let mut i = 0usize;
    while i < state.controller_count {
        let c = state.controllers[i];
        let mut connected = 0u32;
        let mut enabled = 0u32;
        let mut low_speed = 0u32;
        let mut changed = 0u32;
        let mut p = 0usize;
        while p < c.ports as usize {
            let ps = unsafe { mmio_read32(c.mmio, HC_RH_PORT_STATUS + p * 4) };
            let bit = 1u32 << p;
            if (ps & RH_PS_CCS) != 0 { connected |= bit; }
            if (ps & RH_PS_PES) != 0 { enabled |= bit; }
            if (ps & RH_PS_LSDA) != 0 { low_speed |= bit; }
            if (ps & RH_PS_CHANGE_MASK) != 0 { changed |= bit; }
            p += 1;
        }
        crate::console::write_fmt(format_args!(
            "  OHCI {} at {}:{}.{} ports={} mmio={:#x} connected={:#x} enabled={:#x} low={:#x} change={:#x} claimed={:#x}\n",
            i, c.bus, c.slot, c.func, c.ports, c.mmio, connected, enabled, low_speed, changed, state.enumerated_ports[i]
        ));
        i += 1;
    }
    if state.mouse.present {
        crate::console::write_fmt(format_args!(
            "  USB mouse: logitech={} boot={} layouts={} last_packet={} ok={} discarded={}\n",
            state.mouse.logitech_receiver, state.mouse.boot_protocol, state.mouse.layouts.layout_count(),
            state.mouse.last_report_len, state.mouse.accepted, state.mouse.rejected,
        ));
        crate::console::write_fmt(format_args!("    raw HID bytes: {:02X?}\n", state.mouse.last_raw));
        if let Some((id, xbits, ybits, bytes)) = state.mouse.layouts.diagnostic_layout() {
            crate::console::write_fmt(format_args!(
                "    HID mouse report id={} length={} bytes X={}bit Y={}bit\n",
                id, bytes, xbits, ybits,
            ));
        }
    }
    if state.storage.present { crate::console::write_fmt(format_args!("  USB disk: blocks={} block_size={}\n", state.storage.block_count, state.storage.block_size)); }
}
