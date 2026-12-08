#![allow(dead_code)]

/// KosmOS 4x16 grid hash supplied for the project.
///
/// The hash is intentionally tiny (32 bit) and is used as the project's own
/// experimental hash format. Password/reset-code files store only the encoded
/// hash and never the original input text.
pub fn grid_4x16_hash(text: &str) -> u32 {
    // Unser 4x16 Gitter aufgeteilt in zwei 32-Bit Register
    // (Reihe 0/1 und Reihe 2/3).
    let mut upper_rows: u32 = 0xAA55_AA55;
    let mut lower_rows: u32 = 0x55AA_55AA;

    for &byte in text.as_bytes() {
        // Daten schlagen nur in die linke Haelfte von Reihe 0 ein.
        upper_rows ^= (u32::from(byte)) << 24;

        // 4x16 Knet-Schritt.
        for _ in 0..4 {
            upper_rows = upper_rows.rotate_left(7);
            let friction = (!upper_rows) & 0x9E37_79B9;
            lower_rows ^= friction;
            lower_rows = lower_rows.wrapping_add(0x1013_9042);
            core::mem::swap(&mut upper_rows, &mut lower_rows);
        }
    }

    upper_rows ^ lower_rows
}

pub const ENCODED_LEN: usize = 13; // "HSH1:" + 8 hex digits
const PREFIX: &[u8; 5] = b"HSH1:";
const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub fn encode(text: &str, out: &mut [u8; ENCODED_LEN]) {
    out[..5].copy_from_slice(PREFIX);
    let value = grid_4x16_hash(text);
    let mut i = 0usize;
    while i < 8 {
        let shift = (7 - i) * 4;
        out[5 + i] = HEX[((value >> shift) & 0xF) as usize];
        i += 1;
    }
}

pub fn is_encoded(bytes: &[u8]) -> bool {
    if bytes.len() != ENCODED_LEN || &bytes[..5] != PREFIX {
        return false;
    }
    let mut i = 5usize;
    while i < ENCODED_LEN {
        if !bytes[i].is_ascii_hexdigit() {
            return false;
        }
        i += 1;
    }
    true
}

fn hex_value(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as u32),
        b'a'..=b'f' => Some((b - b'a' + 10) as u32),
        b'A'..=b'F' => Some((b - b'A' + 10) as u32),
        _ => None,
    }
}

pub fn decode(bytes: &[u8]) -> Option<u32> {
    if !is_encoded(bytes) {
        return None;
    }
    let mut value = 0u32;
    let mut i = 5usize;
    while i < ENCODED_LEN {
        value = (value << 4) | hex_value(bytes[i])?;
        i += 1;
    }
    Some(value)
}

pub fn verify(text: &str, encoded: &[u8]) -> bool {
    match decode(encoded) {
        Some(expected) => grid_4x16_hash(text) == expected,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_round_trip() {
        let mut out = [0u8; ENCODED_LEN];
        encode("KosmOS-Test", &mut out);
        assert!(is_encoded(&out));
        assert!(verify("KosmOS-Test", &out));
        assert!(!verify("KosmOS-test", &out));
    }
}
