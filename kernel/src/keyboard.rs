use pc_keyboard::{DecodedKey, HandleControl, KeyCode, KeyState, Keyboard, ScancodeSet1, layouts};

use crate::input::InputEvent;

pub struct KeyboardDriver {
    inner: Keyboard<layouts::De105Key, ScancodeSet1>,
    shift_bits:u8,
    ctrl_down: bool,
    alt_down: bool,
    altgr_down: bool,
    extended_prefix: bool,
}

impl KeyboardDriver {
    pub fn new() -> Self {
        Self {
            inner: Keyboard::new(ScancodeSet1::new(), layouts::De105Key, HandleControl::Ignore),
            shift_bits:0,
            ctrl_down: false,
            alt_down: false,
            altgr_down: false,
            extended_prefix: false,
        }
    }

    pub fn handle_scancode(&mut self, scancode: u8) -> Option<InputEvent> {
        match scancode {0x2a=>self.shift_bits|=1,0x36=>self.shift_bits|=2,0xaa=>self.shift_bits&=!1,0xb6=>self.shift_bits&=!2,_=>{}}
        if scancode==0x0f&&!self.alt_down{return Some(InputEvent::Printable(if self.shift_bits!=0{'\u{19}'}else{'\t'}));}
        if scancode == 0xE0 {
            self.extended_prefix = true;
            return None;
        }

        if self.extended_prefix {
            self.extended_prefix = false;
            if let Some(out)=crate::keyboard_numpad::ps2(scancode,true){return out;}
            match scancode {
                // Real E0 cursor keys. Handle them before pc-keyboard sees the byte,
                // otherwise some machines report keypad digits like 2/4/6/8.
                0x48 => return Some(InputEvent::Up),
                0x50 => return Some(InputEvent::Down),
                0x4B => return Some(InputEvent::Left),
                0x4D => return Some(InputEvent::Right),
                0xC8 | 0xD0 | 0xCB | 0xCD => return None,
                // Right Alt (AltGr) press/release
                0x38 => {
                    self.altgr_down = true;
                    return None;
                }
                0xB8 => {
                    self.altgr_down = false;
                    return None;
                }
                _ => {}
            }
        }

        if let Some(out)=crate::keyboard_numpad::ps2(scancode,false){return out;}

        use crate::input::{request_shortcut, UiShortcut};
        if scancode==0x38 {self.alt_down=true;}
        if scancode==0xB8 {self.alt_down=false;}
        if self.alt_down && scancode==0x0F {request_shortcut(UiShortcut::NextWindow);return None;}
        if self.alt_down && scancode==0x3E {request_shortcut(UiShortcut::CloseWindow);return None;}
        if scancode==0x3C {request_shortcut(if self.shift_bits!=0{UiShortcut::Rename}else{UiShortcut::Screenshot});return None;}
        if scancode==0x01 {request_shortcut(if self.ctrl_down{UiShortcut::StartMenu}else{UiShortcut::Escape});return None;}
        if self.ctrl_down && scancode==0x2D {request_shortcut(UiShortcut::Cut);return None;}
        if self.ctrl_down && scancode==0x1E {request_shortcut(UiShortcut::SelectAll);return None;}
        // PS/2 top-row zero, handled before printable decoding.
        if self.ctrl_down && !self.altgr_down && scancode==0x0B {request_shortcut(UiShortcut::Yoshu);return None;}

        // AltGr fallback for DE keyboard for chars that pc-keyboard may not emit
        // consistently in QEMU/VirtualBox.
        if self.altgr_down {
            match scancode {
                0x03 => return Some(InputEvent::Printable('²')), // AltGr + 2
                0x04 => return Some(InputEvent::Printable('³')), // AltGr + 3
                0x08 => return Some(InputEvent::Printable('{')), // AltGr + 7
                0x09 => return Some(InputEvent::Printable('[')), // AltGr + 8
                0x0A => return Some(InputEvent::Printable(']')), // AltGr + 9
                0x0B => return Some(InputEvent::Printable('}')), // AltGr + 0
                0x0C => return Some(InputEvent::Printable('\\')), // AltGr + ß
                0x0D | 0x1B => return Some(InputEvent::Printable('~')), // AltGr + accent or plus
                _ => {}
            }
        }

        // Some QEMU/VirtualBox paths deliver cursor keys without the E0 prefix
        // (often after mouse focus changes in the desktop shell). Treat those
        // scancodes as arrows here so they do not appear as stray characters.
        match scancode {
            0x48 => return Some(InputEvent::Up),
            0x50 => return Some(InputEvent::Down),
            0x4B => return Some(InputEvent::Left),
            0x4D => return Some(InputEvent::Right),
            0xC8 | 0xD0 | 0xCB | 0xCD => return None,
            _ => {}
        }

        if scancode == 0x0E {
            return Some(InputEvent::Backspace);
        }

        let key_event = self.inner.add_byte(scancode).ok()??;
        if matches!(key_event.code, KeyCode::LControl | KeyCode::RControl) {
            self.ctrl_down = key_event.state == KeyState::Down;
            return None;
        }
        let decoded = self.inner.process_keyevent(key_event)?;

        if self.ctrl_down {
            match decoded {
                DecodedKey::Unicode('s') | DecodedKey::Unicode('S') => return Some(InputEvent::CtrlS),
                DecodedKey::Unicode('h') | DecodedKey::Unicode('H') => return Some(InputEvent::CtrlH),
                DecodedKey::Unicode('c') | DecodedKey::Unicode('C') => return Some(InputEvent::CtrlC),
                DecodedKey::Unicode('v') | DecodedKey::Unicode('V') => return Some(InputEvent::CtrlV),
                DecodedKey::Unicode('k') | DecodedKey::Unicode('K') => return Some(InputEvent::CtrlK),
                DecodedKey::Unicode('e') | DecodedKey::Unicode('E') => return Some(InputEvent::CtrlE),
                _ => {}
            }
        }

        match decoded {
            DecodedKey::Unicode('\n') | DecodedKey::Unicode('\r') => Some(InputEvent::Enter),
            DecodedKey::Unicode('\u{8}') | DecodedKey::Unicode('\u{7f}') => {
                Some(InputEvent::Backspace)
            }
            DecodedKey::RawKey(KeyCode::ArrowLeft) => Some(InputEvent::Left),
            DecodedKey::RawKey(KeyCode::ArrowRight) => Some(InputEvent::Right),
            DecodedKey::RawKey(KeyCode::ArrowUp) => Some(InputEvent::Up),
            DecodedKey::RawKey(KeyCode::ArrowDown) => Some(InputEvent::Down),
            DecodedKey::RawKey(KeyCode::Delete) => Some(InputEvent::Backspace),
            DecodedKey::Unicode(ch) if is_printable(ch) => Some(InputEvent::Printable(ch)),
            DecodedKey::RawKey(_) => None,
            _ => None,
        }
    }
}

fn is_printable(ch: char) -> bool {
    // Keep section sign blocked for now, but allow editor/shell symbols such as
    // [, ], `, ´, ~, ² and ³.
    if ch == '\u{a7}' {
        return false;
    }

    ch == ' ' || !ch.is_ascii_control()
}
