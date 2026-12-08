#![allow(dead_code)]

pub const REPLACEMENT: char = '?';

#[derive(Clone, Copy)]
pub struct Utf8Char {
    pub ch: char,
    pub byte_len: usize,
}

pub fn decode_next(bytes: &[u8], pos: usize) -> Option<Utf8Char> {
    if pos >= bytes.len() {
        return None;
    }

    let b0 = bytes[pos];

    if b0 < 0x80 {
        return Some(Utf8Char { ch: b0 as char, byte_len: 1 });
    }

    if (b0 & 0b1110_0000) == 0b1100_0000 {
        if pos + 1 >= bytes.len() {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let b1 = bytes[pos + 1];
        if (b1 & 0b1100_0000) != 0b1000_0000 {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let code = (((b0 & 0b0001_1111) as u32) << 6) | ((b1 & 0b0011_1111) as u32);
        return Some(Utf8Char { ch: core::char::from_u32(code).unwrap_or(REPLACEMENT), byte_len: 2 });
    }

    if (b0 & 0b1111_0000) == 0b1110_0000 {
        if pos + 2 >= bytes.len() {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let b1 = bytes[pos + 1];
        let b2 = bytes[pos + 2];
        if (b1 & 0b1100_0000) != 0b1000_0000 || (b2 & 0b1100_0000) != 0b1000_0000 {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let code = (((b0 & 0b0000_1111) as u32) << 12)
            | (((b1 & 0b0011_1111) as u32) << 6)
            | ((b2 & 0b0011_1111) as u32);
        return Some(Utf8Char { ch: core::char::from_u32(code).unwrap_or(REPLACEMENT), byte_len: 3 });
    }

    if (b0 & 0b1111_1000) == 0b1111_0000 {
        if pos + 3 >= bytes.len() {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let b1 = bytes[pos + 1];
        let b2 = bytes[pos + 2];
        let b3 = bytes[pos + 3];
        if (b1 & 0b1100_0000) != 0b1000_0000
            || (b2 & 0b1100_0000) != 0b1000_0000
            || (b3 & 0b1100_0000) != 0b1000_0000
        {
            return Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 });
        }
        let code = (((b0 & 0b0000_0111) as u32) << 18)
            | (((b1 & 0b0011_1111) as u32) << 12)
            | (((b2 & 0b0011_1111) as u32) << 6)
            | ((b3 & 0b0011_1111) as u32);
        return Some(Utf8Char { ch: core::char::from_u32(code).unwrap_or(REPLACEMENT), byte_len: 4 });
    }

    Some(Utf8Char { ch: REPLACEMENT, byte_len: 1 })
}

pub fn prev_char_boundary(bytes: &[u8], mut pos: usize) -> usize {
    if pos == 0 { return 0; }
    if pos > bytes.len() { pos = bytes.len(); }
    pos -= 1;
    while pos > 0 && (bytes[pos] & 0b1100_0000) == 0b1000_0000 {
        pos -= 1;
    }
    pos
}

pub fn next_char_boundary(bytes: &[u8], pos: usize) -> usize {
    if let Some(decoded) = decode_next(bytes, pos) {
        pos.saturating_add(decoded.byte_len).min(bytes.len())
    } else {
        bytes.len()
    }
}

pub fn byte_index_from_visible_pos(bytes: &[u8], target: usize) -> usize {
    let mut pos = 0;
    let mut visible = 0;
    while pos < bytes.len() && visible < target {
        if let Some(decoded) = decode_next(bytes, pos) {
            pos += decoded.byte_len;
            visible += 1;
        } else {
            break;
        }
    }
    pos
}

