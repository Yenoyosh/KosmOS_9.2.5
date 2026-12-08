use x86_64::instructions::port::Port;

const TIMEOUT: usize = 900_000;

#[derive(Clone, Copy)]
pub struct MouseEvent {
    pub dx: i16,
    pub dy: i16,
    pub wheel: i8,
    pub left_button: bool,
    pub right_button: bool,
}

pub struct MouseDriver {
    packet: [u8; 4],
    index: usize,
    packet_len: usize,
}

impl MouseDriver {
    pub fn new() -> Self {
        Self {
            packet: [0; 4],
            index: 0,
            packet_len: 3,
        }
    }

    pub fn init(&mut self) -> bool {
        // Conservative real-hardware init:
        // - never disable or reprogram the keyboard port
        // - keep the controller translation bit exactly as BIOS left it
        // - enable only AUX/mouse + IRQ12 and plain 3-byte packets
        // This avoids the "keyboard writes garbage" failure from changing the
        // i8042 keyboard mode while still giving PS/2/USB-legacy mice a chance.
        self.packet_len = 3;
        self.index = 0;
        crate::usb_legacy::init_for_bios_legacy_mouse();

        flush_output();

        // Enable the AUX port. Do not send 0xAD/0xAE around the keyboard port;
        // some BIOS legacy controllers switch keyboard scancode behaviour after
        // that and the DE keyboard driver then receives nonsense bytes.
        let _ = wait_input_clear();
        write_cmd(0xA8);
        // Some USB-legacy BIOSes need the AUX-enable command repeated after PCI USB probing.
        let _ = wait_input_clear();
        write_cmd(0xA8);

        // Read controller config if available and only touch the mouse bits.
        // Preserve bit 6 (translation) and bit 4 (keyboard clock) deliberately.
        if wait_input_clear() {
            write_cmd(0x20);
            if let Some(mut config) = read_data_optional() {
                config |= 0x02;  // enable IRQ12 for mouse
                config |= 0x01;  // keep IRQ1 keyboard enabled
                config &= !0x20; // enable AUX/mouse clock
                if wait_input_clear() {
                    write_cmd(0x60);
                    write_data(config);
                }
            }
        }

        flush_output();

        // Real hardware PS/2 init. Keep keyboard translation untouched, but make
        // the mouse side less timid: many real PS/2/USB-legacy controllers stay
        // silent unless they see Disable -> Defaults -> Enable. If the first safe
        // sequence does not ACK, do one mouse-only reset and drain only AUX-marked
        // bytes before enabling again. This keeps the keyboard path isolated.
        let _ = mouse_cmd_tolerant(0xF5);           // stop reporting while configuring
        let mut defaults_ok = mouse_cmd_tolerant(0xF6); // defaults
        let _ = mouse_cmd_data_tolerant(0xE8, 2);   // resolution
        let _ = mouse_cmd_tolerant(0xE6);           // scaling 1:1
        let _ = mouse_cmd_data_tolerant(0xF3, 100); // sample rate
        let mut enabled = mouse_cmd_tolerant(0xF4); // data reporting

        if !enabled {
            let _ = mouse_cmd_tolerant(0xFF); // mouse-only reset, never controller reset
            drain_aux_only();
            let _ = mouse_cmd_tolerant(0xF5);
            defaults_ok = mouse_cmd_tolerant(0xF6) || defaults_ok;
            let _ = mouse_cmd_data_tolerant(0xF3, 100);
            enabled = mouse_cmd_tolerant(0xF4);
        }

        defaults_ok || enabled
    }

    pub fn handle_byte(&mut self, byte: u8) -> Option<MouseEvent> {
        // Always use plain 3-byte packets on real hardware. Resync aggressively:
        // byte0 must have bit3 set and overflow bits clear. This prevents one stale
        // ACK/self-test byte from permanently shifting every movement packet.
        self.packet_len = 3;
        if self.index == 0 {
            // v75 safe packet sync: first byte must have bit 3 set and must not
            // report X/Y overflow. Allowing overflow/stale ACK bytes caused the
            // QEMU cursor to run away after a few seconds.
            if (byte & 0x08) == 0 || (byte & 0xC0) != 0 {
                self.index = 0;
                return None;
            }
        }

        self.packet[self.index] = byte;
        self.index += 1;

        if self.index < 3 {
            return None;
        }
        self.index = 0;

        let b0 = self.packet[0];
        if (b0 & 0x08) == 0 || (b0 & 0xC0) != 0 {
            return None;
        }

        let dx = (self.packet[1] as i8) as i16;
        let dy = (self.packet[2] as i8) as i16;
        // Extra runaway guard: a normal PS/2 packet can encode very large
        // deltas, but in this kernel those usually mean desync/stale bytes.
        // Drop the packet instead of dragging the cursor across the screen.
        if dx < -96 || dx > 96 || dy < -96 || dy > 96 {
            return None;
        }
        let left_button = (b0 & 0x01) != 0;
        let right_button = (b0 & 0x02) != 0;

        Some(MouseEvent {
            dx,
            dy,
            wheel: 0,
            left_button,
            right_button,
        })
    }

}

fn flush_output() {
    // Boot-time cleanup before interrupts are enabled. Drain the small stale
    // i8042 output queue so old ACK/BAT bytes cannot block QEMU or PS/2 input.
    // This is only called during mouse init, not from the keyboard IRQ path.
    let mut i = 0usize;
    while i < 64 {
        let status = read_status();
        if (status & 0x01) == 0 {
            break;
        }
        let mut port: Port<u8> = Port::new(0x60);
        let _discard: u8 = unsafe { port.read() };
        i += 1;
    }
}

fn drain_aux_only() {
    // Drain mouse BAT/ID/ACK bytes without stealing queued keyboard scancodes.
    let mut i = 0usize;
    while i < 32 {
        let status = read_status();
        if (status & 0x01) == 0 { break; }
        if (status & 0x20) == 0 { break; }
        let mut port: Port<u8> = Port::new(0x60);
        let _discard: u8 = unsafe { port.read() };
        i += 1;
    }
}

fn mouse_cmd_tolerant(cmd: u8) -> bool {
    let mut attempt = 0usize;
    while attempt < 3 {
        if !wait_input_clear() {
            return false;
        }
        write_cmd(0xD4);
        write_data(cmd);
        let ack = read_data_timeout();
        if ack == 0xFA {
            return true;
        }
        // 0xFE = resend. Stale 0xAA/0x00 can appear after reset; ignore and retry.
        attempt += 1;
    }
    false
}

fn mouse_cmd_data_tolerant(cmd: u8, data: u8) -> bool {
    if !mouse_cmd_tolerant(cmd) {
        return false;
    }
    if !wait_input_clear() {
        return false;
    }
    write_cmd(0xD4);
    write_data(data);
    read_data_timeout() == 0xFA
}



fn wait_input_clear() -> bool {
    let mut i = 0usize;
    while i < TIMEOUT {
        let status = read_status();
        if (status & 0x02) == 0 {
            return true;
        }
        i += 1;
    }
    false
}

fn wait_output_full() -> bool {
    let mut i = 0usize;
    while i < TIMEOUT {
        let status = read_status();
        if (status & 0x01) != 0 {
            return true;
        }
        i += 1;
    }
    false
}

fn read_status() -> u8 {
    let mut port: Port<u8> = Port::new(0x64);
    unsafe { port.read() }
}

fn write_cmd(value: u8) {
    let mut port: Port<u8> = Port::new(0x64);
    unsafe { port.write(value) };
}

fn write_data(value: u8) {
    if !wait_input_clear() {
        return;
    }
    let mut port: Port<u8> = Port::new(0x60);
    unsafe { port.write(value) };
}

fn read_data_timeout() -> u8 {
    read_data_optional().unwrap_or(0)
}

fn read_data_optional() -> Option<u8> {
    if !wait_output_full() {
        return None;
    }
    let mut port: Port<u8> = Port::new(0x60);
    Some(unsafe { port.read() })
}

