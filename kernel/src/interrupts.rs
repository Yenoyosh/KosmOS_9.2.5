use pic8259::ChainedPics;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use x86_64::registers::control::Cr2;
use x86_64::instructions::port::Port;
use x86_64::structures::idt::{
    InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode,
};

use crate::shell;
use crate::sync::Locked;

pub const PIC_1_OFFSET: u8 = 32;
pub const PIC_2_OFFSET: u8 = PIC_1_OFFSET + 8;
const PIC_1_MASK: u8 = 0b1111_1000;
const PIC_2_MASK: u8 = 0b1111_1111; // v7.80.002: keep IRQ12 masked until `mouse enable`
const SPURIOUS_MASTER_VECTOR: u8 = PIC_1_OFFSET + 7;
const SPURIOUS_SLAVE_VECTOR: u8 = PIC_2_OFFSET + 7;

pub static PICS: Locked<ChainedPics> =
    Locked::new(unsafe { ChainedPics::new(PIC_1_OFFSET, PIC_2_OFFSET) });

#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum InterruptIndex {
    Timer = PIC_1_OFFSET,
    Keyboard,
    Mouse = PIC_2_OFFSET + 4,
}

impl InterruptIndex {
    fn as_u8(self) -> u8 {
        self as u8
    }
}

static IDT: Locked<Option<InterruptDescriptorTable>> = Locked::new(None);
static KEYBOARD: Locked<Option<crate::keyboard::KeyboardDriver>> = Locked::new(None);
static MOUSE: Locked<Option<crate::mouse::MouseDriver>> = Locked::new(None);
static MOUSE_ENABLED: AtomicBool = AtomicBool::new(false);
static LEGACY_INPUT_POLLING: AtomicBool = AtomicBool::new(false);
// The PIT channel 0 is started BEFORE hardware probing (IRQs may still be
// disabled).  The recovery can now measure elapsed time, not CPU loop counts.
static PIT_PROBE_READY: AtomicBool = AtomicBool::new(false);
static PIT_PROBE_IO_LOCK: Locked<()> = Locked::new(());
const PIT_20HZ_DIVISOR: u16 = 59_659; // ~50ms period, 1_193_182 Hz

/// Arm the PIT without enabling interrupts or changing speaker channel 2.
/// The later interrupt initialization programs the same PIT rate again.
pub fn prepare_pci_probe_clock() {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let _guard=PIT_PROBE_IO_LOCK.lock();
        let mut cmd=Port::<u8>::new(0x43);
        let mut ch0=Port::<u8>::new(0x40);
        unsafe {
            cmd.write(0x36); // channel 0, mode 3, low/high divisor
            ch0.write((PIT_20HZ_DIVISOR & 0xff) as u8);
            ch0.write((PIT_20HZ_DIVISOR >> 8) as u8);
        }
        PIT_PROBE_READY.store(true, Ordering::SeqCst);
    });
}

fn pit_probe_count() -> u16 {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let _guard=PIT_PROBE_IO_LOCK.lock();
        let mut cmd=Port::<u8>::new(0x43);
        let mut ch0=Port::<u8>::new(0x40);
        unsafe {
            cmd.write(0x00); // latch channel 0 counter, do not reprogram
            let lo=ch0.read() as u16;
            let hi=ch0.read() as u16;
            lo | (hi<<8)
        }
    })
}

/// Bounded hardware-timed millisecond delay for PCIe link/reset handling.
/// Returns false if PIT stopped or is unavailable; no blind bus reset then.
/// Poll at least once per PIT period (50ms) to account for counter wrapping.
pub fn pci_probe_wait_ms(ms: u32) -> bool {
    if !PIT_PROBE_READY.load(Ordering::SeqCst) { return false; }
    let mut previous=pit_probe_count() as u32;
    let mut elapsed: u64=0;
    let goal=((ms as u64)*1_193_182+999)/1000;
    // Guard against hung emulator/chipset timer. One I/O poll per iteration.
    let mut unchanged=0u32;
    while elapsed<goal {
        let current=pit_probe_count() as u32;
        if current==previous {
            unchanged=unchanged.saturating_add(1);
            if unchanged>4_000_000 { return false; }
        } else {
            unchanged=0;
            let delta=if previous>=current { previous-current }
                      else { previous+PIT_20HZ_DIVISOR as u32-current };
            elapsed=elapsed.saturating_add(delta as u64);
            previous=current;
        }
        core::hint::spin_loop();
    }
    true
}


// The i8042 interrupt handler must never paint the GUI. Fast typists
// can otherwise lose scancodes while the ISR is blocked on framebuffer/shell
// work. IRQ1/IRQ12 and the polling fallback are serialized by interrupt masking.
// A 512-byte SPSC ring keeps make/break ordering intact across slow repaints.
const KEY_SCANCODE_CAP: usize = 512;
static KEY_SCANCODES: [AtomicU8; KEY_SCANCODE_CAP] = [const { AtomicU8::new(0) }; KEY_SCANCODE_CAP];
static KEY_SCANCODE_HEAD: AtomicUsize = AtomicUsize::new(0);
static KEY_SCANCODE_TAIL: AtomicUsize = AtomicUsize::new(0);
static KEY_SCANCODE_OVERFLOW: AtomicUsize = AtomicUsize::new(0);
// The PS/2 mouse IRQ must be equally cheap: mouse_update and shell::mouse_event
// paint or acquire GUI locks and cannot safely run while the main GUI holds them.
const MOUSE_BYTE_CAP: usize = 256;
static MOUSE_BYTES: [AtomicU8; MOUSE_BYTE_CAP] = [const { AtomicU8::new(0) }; MOUSE_BYTE_CAP];
static MOUSE_BYTE_HEAD: AtomicUsize = AtomicUsize::new(0);
static MOUSE_BYTE_TAIL: AtomicUsize = AtomicUsize::new(0);
static MOUSE_BYTE_OVERFLOW: AtomicUsize = AtomicUsize::new(0);

fn queue_mouse_byte(byte: u8) {
    if crate::usb_hid::native_mouse_ready() { return; }
    let head = MOUSE_BYTE_HEAD.load(Ordering::Relaxed);
    let tail = MOUSE_BYTE_TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= MOUSE_BYTE_CAP {
        MOUSE_BYTE_OVERFLOW.fetch_add(1, Ordering::Relaxed);
        return;
    }
    MOUSE_BYTES[head % MOUSE_BYTE_CAP].store(byte, Ordering::Relaxed);
    MOUSE_BYTE_HEAD.store(head.wrapping_add(1), Ordering::Release);
}

pub fn dispatch_queued_mouse(max_bytes: usize) {
    let mut i = 0usize;
    while i < max_bytes {
        let tail = MOUSE_BYTE_TAIL.load(Ordering::Relaxed);
        if tail == MOUSE_BYTE_HEAD.load(Ordering::Acquire) { break; }
        let b = MOUSE_BYTES[tail % MOUSE_BYTE_CAP].load(Ordering::Relaxed);
        MOUSE_BYTE_TAIL.store(tail.wrapping_add(1), Ordering::Release);
        handle_mouse_byte(b);
        i += 1;
    }
}


fn queue_keyboard_scancode(byte: u8) {
    let head = KEY_SCANCODE_HEAD.load(Ordering::Relaxed);
    let tail = KEY_SCANCODE_TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= KEY_SCANCODE_CAP {
        KEY_SCANCODE_OVERFLOW.fetch_add(1, Ordering::Relaxed);
        return;
    }
    KEY_SCANCODES[head % KEY_SCANCODE_CAP].store(byte, Ordering::Relaxed);
    KEY_SCANCODE_HEAD.store(head.wrapping_add(1), Ordering::Release);
}

pub fn keyboard_overflow_count() -> usize {
    KEY_SCANCODE_OVERFLOW.load(Ordering::Relaxed)
}

/// Called only on the main loop, outside a hardware interrupt and without
/// globally disabling interrupts around GUI rendering.
pub fn dispatch_queued_keyboard(max_events: usize) {
    let mut consumed = 0;
    while consumed < max_events {
        let tail = KEY_SCANCODE_TAIL.load(Ordering::Relaxed);
        let head = KEY_SCANCODE_HEAD.load(Ordering::Acquire);
        if tail == head { break; }
        let byte = KEY_SCANCODES[tail % KEY_SCANCODE_CAP].load(Ordering::Relaxed);
        KEY_SCANCODE_TAIL.store(tail.wrapping_add(1), Ordering::Release);
        crate::rndm::stir(byte as u64);
        let event = {
            let mut k = KEYBOARD.lock();
            if k.is_none() { *k = Some(crate::keyboard::KeyboardDriver::new()); }
            k.as_mut().and_then(|driver| driver.handle_scancode(byte))
        };
        if let Some(ev) = event {
            if matches!(ev, crate::input::InputEvent::CtrlC) { shell::signal_ctrl_c(); }
            shell::handle_event(ev);
        }
        consumed += 1;
    }
}


pub fn set_mouse_enabled(enabled: bool) {
    if enabled {
        // Native USB and i8042 are deliberately separate.  A working OHCI HID
        // mouse never touches port 0x60 and therefore cannot consume keyboard
        // scancodes or make the VM pointer run away.
        if crate::usb_hid::native_mouse_ready() {
            MOUSE_ENABLED.store(false, Ordering::Relaxed);
            update_mouse_irq_mask(false);
            crate::console::mouse_set_enabled(true);
            return;
        }

        // Native USB is unavailable (for example, a QEMU PS/2 mouse). Only then
        // opt in to the legacy i8042 path and unmask IRQ12 after successful ACKs.
        let ok = {
            let mut mouse = MOUSE.lock();
            if mouse.is_none() {
                *mouse = Some(crate::mouse::MouseDriver::new());
            }
            if let Some(driver) = mouse.as_mut() { driver.init() } else { false }
        };
        MOUSE_ENABLED.store(ok, Ordering::Relaxed);
        crate::console::mouse_set_enabled(ok);
        update_mouse_irq_mask(ok);
        if !ok {
            crate::console::write_fmt(format_args!("No native USB or valid i8042 mouse; IRQ12 remains masked.\n"));
        }
        return;
    }

    MOUSE_ENABLED.store(false, Ordering::Relaxed);
    crate::console::mouse_set_enabled(false);
    update_mouse_irq_mask(false);
}

fn update_mouse_irq_mask(enabled: bool) {
    // v7.80.002: do not let a noisy BIOS/QEMU AUX path interrupt the system while
    // the mouse is disabled. IRQ12 is unmasked only after an explicit `mouse enable`.
    unsafe {
        let mut data: Port<u8> = Port::new(0xA1);
        let mut mask = data.read();
        if enabled {
            mask &= !(1 << 4);
        } else {
            mask |= 1 << 4;
        }
        data.write(mask);
    }
}

pub fn init() {
    // Enable a software read fallback on real hardware only. This changes no
    // i8042 command byte, scan set, LEDs, keyboard clock or USB device setting.
    LEGACY_INPUT_POLLING.store(
        matches!(crate::cpuhandle::hypervisor_kind(), crate::cpuhandle::HypervisorKind::None),
        Ordering::Relaxed,
    );
    {
        let mut keyboard = KEYBOARD.lock();
        if keyboard.is_none() {
            *keyboard = Some(crate::keyboard::KeyboardDriver::new());
        }
    }
    {
        let mut mouse = MOUSE.lock();
        if mouse.is_none() {
            // v7.80.003: create the object only; do not initialize/reprogram i8042
            // during boot. Real init happens only after explicit `mouse enable`.
            let driver = crate::mouse::MouseDriver::new();
            MOUSE_ENABLED.store(false, Ordering::Relaxed);
            crate::console::mouse_set_enabled(crate::usb_hid::native_mouse_ready());
            *mouse = Some(driver);
        }
    }

    init_idt();

    unsafe {
        let mut pics = PICS.lock();
        pics.initialize();
        pics.write_masks(PIC_1_MASK, PIC_2_MASK);
    }
    // KosmOS timing APIs assume 20 IRQ0 ticks per second. On a real BIOS
    // the power-on PIT defaults to ~18.2065 Hz: without programming channel 0,
    // system timeouts and animation durations drift by nearly 10 percent.
    // Channel 2 belongs to the PC Speaker and MUST NOT be touched here.
    const PIT_DIVISOR_20HZ:u16=PIT_20HZ_DIVISOR; // 1_193_182 / 20, mode 3
    unsafe {
        let mut command=Port::<u8>::new(0x43);
        let mut channel0=Port::<u8>::new(0x40);
        command.write(0x36); // channel 0, lobyte/hibyte, square wave
        channel0.write((PIT_DIVISOR_20HZ&0xFF) as u8);
        channel0.write((PIT_DIVISOR_20HZ>>8) as u8);
    }
    update_mouse_irq_mask(MOUSE_ENABLED.load(Ordering::Relaxed));

    x86_64::instructions::interrupts::enable();
}

pub fn init_idt() {
    let mut idt_guard = IDT.lock();

    if idt_guard.is_none() {
        let mut table = InterruptDescriptorTable::new();
        table.divide_error.set_handler_fn(divide_error_handler);
        table.debug.set_handler_fn(debug_handler);
        table.non_maskable_interrupt
            .set_handler_fn(non_maskable_interrupt_handler);
        table.breakpoint.set_handler_fn(breakpoint_handler);
        table.overflow.set_handler_fn(overflow_handler);
        table
            .bound_range_exceeded
            .set_handler_fn(bound_range_exceeded_handler);
        table.invalid_opcode.set_handler_fn(invalid_opcode_handler);
        table.device_not_available
            .set_handler_fn(device_not_available_handler);
        table
            .general_protection_fault
            .set_handler_fn(general_protection_fault_handler);
        table.invalid_tss.set_handler_fn(invalid_tss_handler);
        table.segment_not_present
            .set_handler_fn(segment_not_present_handler);
        table
            .stack_segment_fault
            .set_handler_fn(stack_segment_fault_handler);
        table.page_fault.set_handler_fn(page_fault_handler);
        table.double_fault.set_handler_fn(double_fault_handler);
        table.x87_floating_point
            .set_handler_fn(x87_floating_point_handler);
        table.alignment_check
            .set_handler_fn(alignment_check_handler);
        table.machine_check.set_handler_fn(machine_check_handler);
        table.simd_floating_point
            .set_handler_fn(simd_floating_point_handler);
        table.virtualization
            .set_handler_fn(virtualization_handler);
        table.security_exception
            .set_handler_fn(security_exception_handler);
        table[InterruptIndex::Timer.as_u8()].set_handler_fn(timer_interrupt_handler);
        table[InterruptIndex::Keyboard.as_u8()].set_handler_fn(keyboard_interrupt_handler);
        table[InterruptIndex::Mouse.as_u8()].set_handler_fn(mouse_interrupt_handler);
        table[SPURIOUS_MASTER_VECTOR].set_handler_fn(spurious_master_handler);
        table[SPURIOUS_SLAVE_VECTOR].set_handler_fn(spurious_slave_handler);
        *idt_guard = Some(table);
    }

    let idt_ptr = idt_guard
        .as_ref()
        .map(|idt| idt as *const InterruptDescriptorTable)
        .expect("IDT must be initialized before loading");

    drop(idt_guard);

    unsafe {
        (*idt_ptr).load();
    }
}

extern "x86-interrupt" fn divide_error_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "DIVIDE_ERROR",
        format_args!("EXCEPTION: DIVIDE ERROR\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn debug_handler(stack_frame: InterruptStackFrame) {
    fatal_exception("DEBUG", format_args!("EXCEPTION: DEBUG\n{stack_frame:#?}\n"));
}

extern "x86-interrupt" fn non_maskable_interrupt_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "NMI",
        format_args!("EXCEPTION: NON MASKABLE INTERRUPT\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn breakpoint_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "BREAKPOINT",
        format_args!("EXCEPTION: BREAKPOINT\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn overflow_handler(stack_frame: InterruptStackFrame) {
    fatal_exception("OVERFLOW", format_args!("EXCEPTION: OVERFLOW\n{stack_frame:#?}\n"));
}

extern "x86-interrupt" fn bound_range_exceeded_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "BOUND_RANGE_EXCEEDED",
        format_args!("EXCEPTION: BOUND RANGE EXCEEDED\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn invalid_opcode_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "INVALID_OPCODE",
        format_args!("EXCEPTION: INVALID OPCODE\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn device_not_available_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "DEVICE_NOT_AVAILABLE",
        format_args!("EXCEPTION: DEVICE NOT AVAILABLE\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn general_protection_fault_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) {
    fatal_exception(
        "GENERAL_PROTECTION_FAULT",
        format_args!(
            "EXCEPTION: GENERAL PROTECTION FAULT\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn invalid_tss_handler(stack_frame: InterruptStackFrame, error_code: u64) {
    fatal_exception(
        "INVALID_TSS",
        format_args!(
            "EXCEPTION: INVALID TSS\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn segment_not_present_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) {
    fatal_exception(
        "SEGMENT_NOT_PRESENT",
        format_args!(
            "EXCEPTION: SEGMENT NOT PRESENT\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn stack_segment_fault_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) {
    fatal_exception(
        "STACK_SEGMENT_FAULT",
        format_args!(
            "EXCEPTION: STACK SEGMENT FAULT\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn page_fault_handler(
    stack_frame: InterruptStackFrame,
    error_code: PageFaultErrorCode,
) {
    fatal_exception(
        "PAGE_FAULT",
        format_args!(
            "EXCEPTION: PAGE FAULT\naddress: {:?}\nerror code: {:?}\n{stack_frame:#?}\n",
            Cr2::read(),
            error_code,
        ),
    );
}

extern "x86-interrupt" fn double_fault_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) -> ! {
    fatal_exception(
        "DOUBLE_FAULT",
        format_args!(
            "EXCEPTION: DOUBLE FAULT\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn x87_floating_point_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "X87_FLOATING_POINT",
        format_args!("EXCEPTION: X87 FLOATING POINT\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn alignment_check_handler(stack_frame: InterruptStackFrame, error_code: u64) {
    fatal_exception(
        "ALIGNMENT_CHECK",
        format_args!(
            "EXCEPTION: ALIGNMENT CHECK\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn machine_check_handler(stack_frame: InterruptStackFrame) -> ! {
    fatal_exception(
        "MACHINE_CHECK",
        format_args!("EXCEPTION: MACHINE CHECK\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn simd_floating_point_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "SIMD_FLOATING_POINT",
        format_args!("EXCEPTION: SIMD FLOATING POINT\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn virtualization_handler(stack_frame: InterruptStackFrame) {
    fatal_exception(
        "VIRTUALIZATION",
        format_args!("EXCEPTION: VIRTUALIZATION\n{stack_frame:#?}\n"),
    );
}

extern "x86-interrupt" fn security_exception_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) {
    fatal_exception(
        "SECURITY_EXCEPTION",
        format_args!(
            "EXCEPTION: SECURITY EXCEPTION\nerror code: {error_code:#x}\n{stack_frame:#?}\n"
        ),
    );
}

extern "x86-interrupt" fn timer_interrupt_handler(_stack_frame: InterruptStackFrame) {
    shell::tick();
    // v73: no timer polling of the shared i8042 data port.
    // It caused random mouse packets in VMs and could eat keyboard/setup bytes.
    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(InterruptIndex::Timer.as_u8());
    }
}

extern "x86-interrupt" fn keyboard_interrupt_handler(_stack_frame: InterruptStackFrame) {
    // Real hardware i8042 safety: IRQ1 can occasionally be raised while an AUX
    // (mouse) byte is sitting in the shared data port, especially with USB legacy
    // emulation on thin clients.  Check the status byte before reading 0x60 so a
    // mouse packet byte is never fed into the keyboard decoder as a scancode.
    let mut status_port: Port<u8> = Port::new(0x64);
    let status: u8 = unsafe { status_port.read() };
    if (status & 0x01) == 0 {
        unsafe { PICS.lock().notify_end_of_interrupt(InterruptIndex::Keyboard.as_u8()); }
        return;
    }

    let mut port = Port::new(0x60);
    let byte: u8 = unsafe { port.read() };

    if (status & 0x20) != 0 {
        queue_mouse_byte(byte);
        unsafe { PICS.lock().notify_end_of_interrupt(InterruptIndex::Keyboard.as_u8()); }
        return;
    }

    if !shell::keyboard_alive() {
        unsafe {
            PICS.lock()
                .notify_end_of_interrupt(InterruptIndex::Keyboard.as_u8());
        }
        return;
    }

    // USB legacy emulation may mirror an already-native HID event.
    if !crate::usb_hid::native_keyboard_ready() { feed_keyboard_byte_from_poll(byte); }

    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(InterruptIndex::Keyboard.as_u8());
    }
}

extern "x86-interrupt" fn mouse_interrupt_handler(_stack_frame: InterruptStackFrame) {
    // IRQ12 should be AUX data, but keep the shared port safe on quirky real
    // controllers. If the byte is actually keyboard data, route it back to the
    // keyboard decoder instead of desyncing the mouse packet stream.
    let mut status_port: Port<u8> = Port::new(0x64);
    let status: u8 = unsafe { status_port.read() };
    if (status & 0x01) != 0 {
        let mut port = Port::new(0x60);
        let byte: u8 = unsafe { port.read() };
        if (status & 0x20) != 0 {
            queue_mouse_byte(byte);
        } else if shell::keyboard_alive() && !crate::usb_hid::native_keyboard_ready() {
            feed_keyboard_byte_from_poll(byte);
        }
    }

    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(InterruptIndex::Mouse.as_u8());
    }
}



/// Delivers one already-decoded native USB HID boot-mouse report.
///
/// This bypasses the i8042 byte parser completely, keeping USB mouse traffic
/// isolated from setup/keyboard input. The OHCI driver calls this only after a
/// transfer descriptor completed successfully.
pub fn feed_native_mouse_event(dx: i16, dy: i16, wheel: i8, left: bool, right: bool) {
    if !shell::mouse_alive() { return; }
    match crate::scrndrv::on_input(){3=>return,2=>{crate::shell::screen_recovery_redraw();return;},1=>crate::shell::screen_recovery_redraw(),_=>{}}
    let entropy = ((dx as i32 as u32 as u64) << 32)
        ^ (dy as i32 as u32 as u64)
        ^ ((wheel as i16 as u16 as u64) << 16)
        ^ ((left as u64) << 1)
        ^ (right as u64);
    crate::rndm::stir(entropy);
    // Wheel input targets the window under the pointer (EDT or Shell).
    // Do not also scroll the global console history. Some HID receivers report a
    // tiny horizontal delta together with a wheel notch; suppress that delta so
    // scrolling cannot shove the pointer left/right.
    let wheel_for_console = if shell::editor_active() || shell::desktop_active() { 0 } else { wheel };
    let (pointer_dx, pointer_dy) = if wheel != 0 { (0, 0) } else { (dx, dy) };
    crate::console::mouse_update(pointer_dx, pointer_dy, wheel_for_console, left);
    shell::mouse_event(left, right, wheel);
}

pub fn feed_mouse_byte_from_poll(byte: u8) {
    queue_mouse_byte(byte);
}

pub fn feed_keyboard_byte_from_poll(byte: u8) {
    if shell::keyboard_alive() { queue_keyboard_scancode(byte); }
}

/// Bounded, read-only fallback for firmware that supplies port bytes without
/// reliable IRQ1 delivery after the early polling-only Enter test.
/// Poll and IRQ readers cannot consume the same byte: interrupts are masked for
/// the status/data pair and dispatch. AUX bytes use the existing mouse decoder.
pub fn poll_legacy_input() {
    if !LEGACY_INPUT_POLLING.load(Ordering::Relaxed) { return; }
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut status_port: Port<u8> = Port::new(0x64);
        let mut data_port: Port<u8> = Port::new(0x60);
        let mut reads = 0usize;
        while reads < 16 {
            let status = unsafe { status_port.read() };
            if (status & 0x01) == 0 { break; }
            let byte = unsafe { data_port.read() };
            if (status & 0x20) != 0 {
                queue_mouse_byte(byte);
            } else if !crate::usb_hid::native_keyboard_ready() {
                // Before native takeover this is the BIOS/i8042 keyboard path.
                // Once the OHCI keyboard endpoint is armed, do not deliver a
                // second copy of the same key from firmware legacy emulation.
                feed_keyboard_byte_from_poll(byte);
            }
            reads += 1;
        }
    });
}

fn handle_mouse_byte(byte: u8) {
    // Once OHCI owns the mouse, i8042 AUX may still surface stale BIOS USB
    // emulation bytes. Never feed these through a second, PS/2 decoder.
    if crate::usb_hid::native_mouse_ready() { return; }
    if !MOUSE_ENABLED.load(Ordering::Relaxed) || !shell::mouse_alive() { return; }
    // Release the driver lock before any compositor recovery/repaint.
    let event={
        let mut mouse=MOUSE.lock();
        if mouse.is_none(){
            let mut driver=crate::mouse::MouseDriver::new();
            let mouse_ok=driver.init();
            MOUSE_ENABLED.store(mouse_ok,Ordering::Relaxed);
            crate::console::mouse_set_enabled(mouse_ok);
            *mouse=Some(driver);
        }
        mouse.as_mut().and_then(|driver|driver.handle_byte(byte))
    };
    if let Some(event)=event{
        match crate::scrndrv::on_input(){3=>return,2=>{crate::shell::screen_recovery_redraw();return;},1=>crate::shell::screen_recovery_redraw(),_=>{}}
        let wheel=if shell::editor_active()||shell::desktop_active(){0}else{event.wheel};
        let(pointer_dx,pointer_dy)=if event.wheel!=0{(0,0)}else{(event.dx,event.dy)};
        crate::console::mouse_update(pointer_dx,pointer_dy,wheel,event.left_button);
        shell::mouse_event(event.left_button,event.right_button,event.wheel);
    }
}

extern "x86-interrupt" fn spurious_master_handler(_stack_frame: InterruptStackFrame) {
    // Ignore spurious IRQ7 on the master PIC.
}

extern "x86-interrupt" fn spurious_slave_handler(_stack_frame: InterruptStackFrame) {
    // A spurious IRQ15 still requires an EOI for the master PIC cascade line.
    unsafe {
        PICS.lock().notify_end_of_interrupt(PIC_1_OFFSET + 2);
    }
}

fn fatal_exception(reason: &str, details: core::fmt::Arguments<'_>) -> ! {
    shell::kernel_fault_bluescreen_with_details(reason, details)
}

pub fn keyboard_input_pending()->bool{KEY_SCANCODE_HEAD.load(Ordering::Acquire)!=KEY_SCANCODE_TAIL.load(Ordering::Acquire)}
