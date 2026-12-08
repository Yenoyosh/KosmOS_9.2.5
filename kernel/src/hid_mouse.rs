//! Minimal, allocation-free USB HID *mouse* report-descriptor decoder.
//!
//! This is native KosmOS code, not a Linux driver. It reads the HID REPORT
//! descriptor supplied by the device and only decodes relative X/Y fields
//! explicitly described inside a Mouse/Pointer application collection.
//! No guessing by vendor, firmware revision, first byte, or packet size.
//!
//! Supported: nested collections, global push/pop, report IDs, padding,
//! variable buttons, 8/12/16-bit signed relative motion, mouse wheel.
//! Unsupported layouts are ignored safely (not treated as pointer movement).

#![allow(dead_code)]

const MAX_REPORTS: usize = 16;
const MAX_USAGES: usize = 20;
const MAX_GLOBAL_DEPTH: usize = 6;
const MAX_REPORT_BITS: u32 = 64 * 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseSample {
    pub dx: i32,
    pub dy: i32,
    pub wheel: i32,
    pub buttons: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BitField {
    start: u16,
    width: u8,
}
impl BitField {
    const NONE: Self = Self { start: 0, width: 0 };
    fn valid(&self) -> bool { self.width > 0 }
}

#[derive(Clone, Copy, Debug)]
struct ReportLayout {
    id: u8,
    used: bool,
    input_bits: u16,
    x: BitField,
    y: BitField,
    wheel: BitField,
    left: BitField,
    right: BitField,
    middle: BitField,
}
impl ReportLayout {
    const EMPTY: Self = Self {
        id: 0, used: false, input_bits: 0,
        x: BitField::NONE, y: BitField::NONE, wheel: BitField::NONE,
        left: BitField::NONE, right: BitField::NONE, middle: BitField::NONE,
    };
    fn is_mouse(&self) -> bool { self.x.valid() && self.y.valid() }
}

#[derive(Clone, Copy, Debug)]
pub struct MouseReports {
    entries: [ReportLayout; MAX_REPORTS],
    count: u8,
    has_report_ids: bool,
}
impl MouseReports {
    pub const fn empty() -> Self {
        Self { entries: [ReportLayout::EMPTY; MAX_REPORTS], count: 0, has_report_ids: false }
    }

    fn index_for_id(&mut self, id: u8) -> Option<usize> {
        let mut i = 0usize;
        while i < self.count as usize {
            if self.entries[i].id == id { return Some(i); }
            i += 1;
        }
        if self.count as usize >= MAX_REPORTS { return None; }
        let result = self.count as usize;
        self.entries[result] = ReportLayout { id, used: true, ..ReportLayout::EMPTY };
        self.count += 1;
        Some(result)
    }

    pub fn layout_count(&self) -> usize { self.count as usize }

    pub fn x_width_for(&self, packet: &[u8]) -> Option<u8> {
        let report_id = if self.has_report_ids { *packet.first()? } else { 0 };
        self.entries[..self.count as usize].iter()
            .find(|r| r.id == report_id && r.is_mouse())
            .map(|r| r.x.width)
    }

    pub fn supported(&self) -> bool {
        self.entries[..self.count as usize].iter().any(|r| r.is_mouse() && (!self.has_report_ids || r.id != 0))
    }

    /// For `mouse diag`: first usable report ID, X width, Y width, report bytes.
    pub fn diagnostic_layout(&self) -> Option<(u8, u8, u8, usize)> {
        for r in &self.entries[..self.count as usize] {
            if r.is_mouse() { return Some((r.id, r.x.width, r.y.width, (r.input_bits as usize + 7) / 8 + if self.has_report_ids { 1 } else { 0 })); }
        }
        None
    }

    pub fn decode(&self, bytes: &[u8]) -> Option<MouseSample> {
        if bytes.is_empty() { return None; }
        let id = if self.has_report_ids { bytes[0] } else { 0 };
        let payload = if self.has_report_ids { &bytes[1..] } else { bytes };
        for r in &self.entries[..self.count as usize] {
            if r.id != id || !r.is_mouse() { continue; }
            let needed = (r.input_bits as usize + 7) / 8;
            if payload.len() != needed || needed > 64 { return None; }
            let dx = signed_field(payload, r.x)?;
            let dy = signed_field(payload, r.y)?;
            let wheel = if r.wheel.valid() { signed_field(payload, r.wheel)? } else { 0 };
            let mut buttons = 0u16;
            if r.left.valid() && unsigned_field(payload, r.left)? != 0 { buttons |= 1; }
            if r.right.valid() && unsigned_field(payload, r.right)? != 0 { buttons |= 2; }
            if r.middle.valid() && unsigned_field(payload, r.middle)? != 0 { buttons |= 4; }
            return Some(MouseSample { dx, dy, wheel, buttons });
        }
        None
    }

    pub fn parse(descriptor: &[u8]) -> Option<Self> {
        if descriptor.is_empty() { return None; }
        let mut out = Self::empty();
        let mut global = GlobalState::EMPTY;
        let mut stack = [GlobalState::EMPTY; MAX_GLOBAL_DEPTH];
        let mut stack_depth = 0usize;
        let mut local = LocalState::empty();
        let mut depth = 0u8;
        let mut mouse_application_depth = 0u8;
        let mut pos = 0usize;
        while pos < descriptor.len() {
            let prefix = descriptor[pos];
            pos += 1;
            if prefix == 0xFE {
                if pos + 2 > descriptor.len() { return None; }
                let size = descriptor[pos] as usize;
                pos += 2;
                if size > descriptor.len().saturating_sub(pos) { return None; }
                pos += size;
                continue;
            }
            let size = match prefix & 0x03 { 0 => 0, 1 => 1, 2 => 2, _ => 4 };
            if size > descriptor.len().saturating_sub(pos) { return None; }
            let mut value = 0u32;
            let mut k = 0usize;
            while k < size {
                value |= (descriptor[pos + k] as u32) << (k * 8);
                k += 1;
            }
            pos += size;
            let kind = (prefix >> 2) & 0x03;
            let tag = prefix >> 4;
            match kind {
                0x01 => match tag { // Global items
                    0x0 => global.page = value,
                    0x1 => global.logical_min = signed_item(value, size),
                    0x2 => global.logical_max = signed_item(value, size),
                    0x7 => global.report_size = value,
                    0x8 => {
                        if value == 0 || value > 255 { return None; }
                        global.report_id = value as u8;
                        out.has_report_ids = true;
                    }
                    0x9 => global.report_count = value,
                    0xA => {
                        if stack_depth >= stack.len() { return None; }
                        stack[stack_depth] = global;
                        stack_depth += 1;
                    }
                    0xB => {
                        if stack_depth == 0 { return None; }
                        stack_depth -= 1;
                        global = stack[stack_depth];
                    }
                    _ => {}
                },
                0x02 => match tag { // Local items
                    0x0 => local.push(resolve_usage(global.page, value)),
                    0x1 => local.min = Some(resolve_usage(global.page, value)),
                    0x2 => local.max = Some(resolve_usage(global.page, value)),
                    _ => {}
                },
                0x00 => match tag { // Main items
                    0xA => { // Collection
                        depth = depth.saturating_add(1);
                        let usage = local.first_usage();
                        let mouse_usage = usage == Some(0x0001_0002) || usage == Some(0x0001_0001);
                        if mouse_application_depth == 0 && value == 1 && mouse_usage {
                            mouse_application_depth = depth;
                        }
                        local.clear();
                    }
                    0xC => { // End Collection
                        if depth == 0 { return None; }
                        depth -= 1;
                        if mouse_application_depth > depth { mouse_application_depth = 0; }
                        local.clear();
                    }
                    0x8 => { // Input: add *all* bits incl. padding, for this report ID only.
                        let added = global.report_size.checked_mul(global.report_count)?;
                        if added > MAX_REPORT_BITS { return None; }
                        let idx = out.index_for_id(global.report_id)?;
                        let report = &mut out.entries[idx];
                        let begin = report.input_bits as u32;
                        let end = begin.checked_add(added)?;
                        if end > MAX_REPORT_BITS { return None; }
                        report.input_bits = end as u16;
                        let variable = (value & 0x03) == 0x02;
                        let relative = (value & 0x04) != 0;
                        if mouse_application_depth != 0 && variable && global.report_size > 0 {
                            let field_width = global.report_size as u8;
                            let max_count = global.report_count.min(64) as usize;
                            let mut i = 0usize;
                            while i < max_count {
                                if let Some(usage) = local.usage_for(i) {
                                    let start = begin + global.report_size * i as u32;
                                    if start < MAX_REPORT_BITS {
                                        let field = BitField { start: start as u16, width: field_width };
                                        match usage {
                                            0x0001_0030 if relative && (4..=16).contains(&field_width) => report.x = field,
                                            0x0001_0031 if relative && (4..=16).contains(&field_width) => report.y = field,
                                            0x0001_0038 if relative && field_width <= 16 => report.wheel = field,
                                            0x0009_0001 if field_width == 1 => report.left = field,
                                            0x0009_0002 if field_width == 1 => report.right = field,
                                            0x0009_0003 if field_width == 1 => report.middle = field,
                                            _ => {}
                                        }
                                    }
                                }
                                i += 1;
                            }
                        }
                        local.clear();
                    }
                    _ => local.clear(), // Output and Feature have independent bit cursors.
                },
                _ => {}
            }
        }
        if depth != 0 || !out.supported() { None } else { Some(out) }
    }
}

#[derive(Clone, Copy)]
struct GlobalState {
    page: u32,
    report_size: u32,
    report_count: u32,
    report_id: u8,
    logical_min: i32,
    logical_max: i32,
}
impl GlobalState {
    const EMPTY: Self = Self { page: 0, report_size: 0, report_count: 0, report_id: 0, logical_min: 0, logical_max: 0 };
}

struct LocalState {
    usages: [u32; MAX_USAGES],
    count: usize,
    min: Option<u32>,
    max: Option<u32>,
}
impl LocalState {
    const fn empty() -> Self { Self { usages: [0; MAX_USAGES], count: 0, min: None, max: None } }
    fn clear(&mut self) { self.count = 0; self.min = None; self.max = None; }
    fn push(&mut self, usage: u32) {
        if self.count < MAX_USAGES { self.usages[self.count] = usage; self.count += 1; }
    }
    fn first_usage(&self) -> Option<u32> { self.usage_for(0) }
    fn usage_for(&self, index: usize) -> Option<u32> {
        if index < self.count { return Some(self.usages[index]); }
        if let (Some(min), Some(max)) = (self.min, self.max) {
            let next = min.saturating_add(index as u32);
            if next <= max { return Some(next); }
        }
        if self.count > 0 { return Some(self.usages[self.count - 1]); }
        None
    }
}

fn resolve_usage(page: u32, value: u32) -> u32 {
    if (value >> 16) != 0 { value } else { (page << 16) | value }
}

fn signed_item(value: u32, size: usize) -> i32 {
    match size {
        1 => (value as u8 as i8) as i32,
        2 => (value as u16 as i16) as i32,
        4 => value as i32,
        _ => 0,
    }
}

fn unsigned_field(payload: &[u8], field: BitField) -> Option<u32> {
    let width = field.width as usize;
    let bit = field.start as usize;
    if width == 0 || width > 32 || bit.checked_add(width)? > payload.len() * 8 { return None; }
    let mut value = 0u32;
    let mut i = 0usize;
    while i < width {
        let src_bit = bit + i;
        if (payload[src_bit / 8] >> (src_bit % 8)) & 1 != 0 { value |= 1u32 << i; }
        i += 1;
    }
    Some(value)
}
fn signed_field(payload: &[u8], field: BitField) -> Option<i32> {
    let unsigned = unsigned_field(payload, field)?;
    let shift = 32u32.checked_sub(field.width as u32)?;
    Some(((unsigned << shift) as i32) >> shift)
}

/// Only a verified Logitech receiver uses this 13-byte fallback. The first
/// byte contains button bits; it is NOT guessed to be a report ID.
pub fn decode_lightspeed_unnumbered_13(bytes: &[u8]) -> Option<MouseSample> {
    if bytes.len() != 13 { return None; }
    Some(MouseSample {
        buttons: u16::from_le_bytes([bytes[0], bytes[1]]),
        dx: i16::from_le_bytes([bytes[2], bytes[3]]) as i32,
        dy: i16::from_le_bytes([bytes[4], bytes[5]]) as i32,
        wheel: bytes[6] as i8 as i32,
    })
}

pub fn boot_mouse_report(bytes: &[u8]) -> Option<MouseSample> {
    if bytes.len() < 3 || bytes.len() > 4 { return None; }
    Some(MouseSample {
        buttons: (bytes[0] & 0x07) as u16,
        dx: bytes[1] as i8 as i32,
        dy: bytes[2] as i8 as i32,
        wheel: if bytes.len() == 4 { bytes[3] as i8 as i32 } else { 0 },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT_DESC: &[u8] = &[
        0x05,0x01,0x09,0x02,0xA1,0x01,0x09,0x01,0xA1,0x00,
        0x05,0x09,0x19,0x01,0x29,0x03,0x15,0x00,0x25,0x01,
        0x95,0x03,0x75,0x01,0x81,0x02,0x95,0x01,0x75,0x05,0x81,0x03,
        0x05,0x01,0x09,0x30,0x09,0x31,0x15,0x81,0x25,0x7F,
        0x75,0x08,0x95,0x02,0x81,0x06,0xC0,0xC0,
    ];

    #[test]
    fn standard_boot_mouse() {
        let r = MouseReports::parse(BOOT_DESC).unwrap();
        assert_eq!(r.diagnostic_layout(), Some((0,8,8,3)));
        assert_eq!(r.decode(&[0x03,0x04,0xFD]).unwrap(), MouseSample {buttons:3,dx:4,dy:-3,wheel:0});
        assert!(r.decode(&[0x01,0x03]).is_none());
    }

    #[test]
    fn report_id_mouse_16_bit_and_wheel() {
        // Vendor feature report ID 1, mouse input on report ID 2.
        let d: &[u8] = &[
            0x06,0x00,0xFF,0x09,0x01,0xA1,0x01,0x85,0x01,0x75,0x08,0x95,0x08,0xB1,0x02,0xC0,
            0x05,0x01,0x09,0x02,0xA1,0x01,0x85,0x02,
            0x05,0x09,0x19,0x01,0x29,0x02,0x15,0x00,0x25,0x01,
            0x75,0x01,0x95,0x02,0x81,0x02,0x75,0x06,0x95,0x01,0x81,0x03,
            0x05,0x01,0x09,0x30,0x09,0x31,0x16,0x00,0x80,0x26,0xFF,0x7F,
            0x75,0x10,0x95,0x02,0x81,0x06,
            0x09,0x38,0x15,0x81,0x25,0x7F,0x75,0x08,0x95,0x01,0x81,0x06,0xC0,
        ];
        let r = MouseReports::parse(d).unwrap();
        // ID + buttons/padding + X16 + Y16 + wheel8 = seven wire bytes.
        assert_eq!(r.diagnostic_layout(), Some((2,16,16,7)));
        assert!(r.decode(&[1,0,0,0,0,0]).is_none()); // vendor ID
        assert_eq!(r.decode(&[2,3,0xFF,0x7F,0x10,0x80,0xFF]).unwrap(), MouseSample {
            buttons:3, dx:32767, dy:-32752, wheel:-1,
        });
    }

    #[test]
    fn packed_12_bit_field_offsets_and_padding() {
        let d: &[u8] = &[
            0x05,0x01,0x09,0x02,0xA1,0x01,
            0x05,0x09,0x19,0x01,0x29,0x02,0x15,0x00,0x25,0x01,
            0x75,0x01,0x95,0x02,0x81,0x02,0x75,0x06,0x95,0x01,0x81,0x03,
            0x05,0x01,0x09,0x30,0x09,0x31,0x16,0x00,0xF8,0x26,0xFF,0x07,
            0x75,0x0C,0x95,0x02,0x81,0x06,0xC0,
        ];
        let r = MouseReports::parse(d).unwrap();
        // X=1, Y=-1, combined little-endian 12-bit pair: 0xFFF001.
        assert_eq!(r.decode(&[1,0x01,0xF0,0xFF]).unwrap(), MouseSample {buttons:1,dx:1,dy:-1,wheel:0});
    }

    #[test]
    fn unnumbered_lightspeed_13_preserves_mouse_button_one() {
        let raw = [1u8, 0, 10, 0, 251, 255, 1, 0, 0, 0, 0, 0, 0];
        let event = decode_lightspeed_unnumbered_13(&raw).unwrap();
        assert_eq!(event, MouseSample { buttons: 1, dx: 10, dy: -5, wheel: 1 });
        assert!(decode_lightspeed_unnumbered_13(&raw[..6]).is_none());
    }

    #[test]
    fn rejects_wrong_report_id_and_truncated_payload() {
        let mut bad = BOOT_DESC.to_vec();
        bad.pop();
        assert!(MouseReports::parse(&bad).is_none());
        assert_eq!(boot_mouse_report(&[1,1,255]).unwrap().dy,-1);
        assert!(boot_mouse_report(&[1,1,255,0,0,0]).is_none());
    }
}
