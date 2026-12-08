#![allow(dead_code)]

//! Minimal, read-only ACPI table parser plus a guarded ACPI S5 power-off path.
//!
//! All ACPI addresses are physical addresses.  Earlier KosmOS builds directly
//! dereferenced values such as 0x40e and therefore page-faulted on real hardware.
//! This version resolves every physical access through the bootloader-provided
//! physical-memory mapping and validates signatures, lengths, and checksums
//! before following a table pointer.

use x86_64::instructions::port::Port;

#[derive(Clone, Copy)]
pub struct BatteryInfo {
    pub acpi_present: bool,
    pub battery_device_present: bool,
    pub percent: Option<u8>,
    pub charging: Option<bool>,
}

impl BatteryInfo {
    pub const fn none() -> Self {
        Self { acpi_present: false, battery_device_present: false, percent: None, charging: None }
    }
}

#[derive(Clone, Copy)]
pub struct PoweroffInfo {
    pub pm1a_cnt: u16,
    pub pm1b_cnt: u16,
    pub slp_typ_a: u16,
    pub slp_typ_b: u16,
    pub smi_cmd: u32,
    pub acpi_enable: u8,
}

fn phys_ptr(phys: u64, len: usize) -> Option<usize> {
    crate::paging::safe_map_phys_range(phys, len)
}

fn read_phys_u8(phys: u64) -> Option<u8> {
    let p = phys_ptr(phys, 1)? as *const u8;
    Some(unsafe { core::ptr::read_volatile(p) })
}

fn read_phys_u16(phys: u64) -> Option<u16> {
    Some(u16::from_le_bytes([read_phys_u8(phys)?, read_phys_u8(phys + 1)?]))
}

fn read_phys_u32(phys: u64) -> Option<u32> {
    Some(u32::from_le_bytes([
        read_phys_u8(phys)?, read_phys_u8(phys + 1)?,
        read_phys_u8(phys + 2)?, read_phys_u8(phys + 3)?,
    ]))
}

fn read_phys_u64(phys: u64) -> Option<u64> {
    Some(u64::from_le_bytes([
        read_phys_u8(phys)?, read_phys_u8(phys + 1)?,
        read_phys_u8(phys + 2)?, read_phys_u8(phys + 3)?,
        read_phys_u8(phys + 4)?, read_phys_u8(phys + 5)?,
        read_phys_u8(phys + 6)?, read_phys_u8(phys + 7)?,
    ]))
}

fn phys_mem_eq(phys: u64, sig: &[u8]) -> bool {
    let mut i = 0usize;
    while i < sig.len() {
        if read_phys_u8(phys + i as u64) != Some(sig[i]) { return false; }
        i += 1;
    }
    true
}

fn checksum_ok(phys: u64, len: usize) -> bool {
    if phys_ptr(phys, len).is_none() { return false; }
    let mut sum = 0u8;
    let mut i = 0usize;
    while i < len {
        let Some(v) = read_phys_u8(phys + i as u64) else { return false; };
        sum = sum.wrapping_add(v);
        i += 1;
    }
    sum == 0
}

fn rsdp_valid(phys: u64) -> bool {
    if !phys_mem_eq(phys, b"RSD PTR ") || !checksum_ok(phys, 20) { return false; }
    let revision = read_phys_u8(phys + 15).unwrap_or(0);
    if revision < 2 { return true; }
    let len = read_phys_u32(phys + 20).unwrap_or(0) as usize;
    len >= 36 && len <= 4096 && checksum_ok(phys, len)
}

fn scan_rsdp(start: u64, end: u64) -> Option<u64> {
    let mut p = start & !0x0f;
    while p.saturating_add(20) <= end {
        if rsdp_valid(p) { return Some(p); }
        p = p.saturating_add(16);
    }
    None
}

pub fn find_rsdp() -> Option<usize> {
    // EBDA pointer lives at physical 0x40e. Never dereference it as a virtual
    // address; doing that caused the old shutdown PAGE_FAULT at address 0x40e.
    if let Some(seg) = read_phys_u16(0x40e) {
        let ebda = (seg as u64) << 4;
        if (0x80000..0xA0000).contains(&ebda) {
            let end = core::cmp::min(ebda.saturating_add(1024), 0xA0000);
            if let Some(p) = scan_rsdp(ebda, end) { return Some(p as usize); }
        }
    }
    // ACPI requires the legacy BIOS search area to be checked as fallback.
    scan_rsdp(0xE0000, 0x100000).map(|v| v as usize)
}

fn table_length(table: u64) -> usize {
    read_phys_u32(table + 4).unwrap_or(0) as usize
}

fn table_valid(table: u64, sig: &[u8; 4]) -> bool {
    if table < 0x400 || !phys_mem_eq(table, sig) { return false; }
    let len = table_length(table);
    len >= 36 && len <= 1024 * 1024 && phys_ptr(table, len).is_some() && checksum_ok(table, len)
}

fn find_table(sig: &[u8; 4]) -> Option<u64> {
    let rsdp = find_rsdp()? as u64;
    let revision = read_phys_u8(rsdp + 15).unwrap_or(0);

    if revision >= 2 {
        let xsdt = read_phys_u64(rsdp + 24).unwrap_or(0);
        if table_valid(xsdt, b"XSDT") {
            let len = table_length(xsdt);
            let mut off = 36usize;
            while off + 8 <= len {
                let table = read_phys_u64(xsdt + off as u64).unwrap_or(0);
                if table_valid(table, sig) { return Some(table); }
                off += 8;
            }
        }
    }

    let rsdt = read_phys_u32(rsdp + 16).unwrap_or(0) as u64;
    if table_valid(rsdt, b"RSDT") {
        let len = table_length(rsdt);
        let mut off = 36usize;
        while off + 4 <= len {
            let table = read_phys_u32(rsdt + off as u64).unwrap_or(0) as u64;
            if table_valid(table, sig) { return Some(table); }
            off += 4;
        }
    }
    None
}

/// Return a firmware-validated ECAM physical address for a PCI function.
/// Only segment 0 is supported by KosmOS; the MCFG table's own bus offset
/// must be applied relative to the record's start bus.
pub fn mcfg_function_phys(bus:u8, slot:u8, function:u8) -> Option<u64> {
    if slot>=32 || function>=8 { return None; }
    let table=find_table(b"MCFG")?;
    let length=table_length(table);
    if length<60 || (length-44)%16!=0 { return None; }
    let mut offset=44usize; // ACPI header(36) + MCFG reserved(8)
    while offset+16<=length {
        let entry=table+offset as u64;
        let base=read_phys_u64(entry)?;
        let seg=read_phys_u16(entry+8)?;
        let first=read_phys_u8(entry+10)?;
        let last=read_phys_u8(entry+11)?;
        if seg==0 && first<=bus && bus<=last && first<=last
            && base>=0x10_0000 && base&0xfffff==0 {
            let addr=base.checked_add(((bus-first) as u64)<<20)?
                .checked_add((slot as u64)<<15)?
                .checked_add((function as u64)<<12)?;
            if crate::paging::is_reasonable_phys_range(addr,4096) {return Some(addr);}
        }
        offset+=16;
    }
    None
}

fn read_fadt_dsdt(fadt: u64) -> u64 {
    let len = table_length(fadt);
    if len >= 148 {
        let x = read_phys_u64(fadt + 140).unwrap_or(0);
        if x != 0 { return x; }
    }
    if len > 44 { read_phys_u32(fadt + 40).unwrap_or(0) as u64 } else { 0 }
}

fn aml_pkg_length(mut p: u64, end: u64) -> Option<(usize, u64)> {
    if p >= end { return None; }
    let lead = read_phys_u8(p)?;
    p += 1;
    let follow = (lead >> 6) as usize;
    let mut len = if follow == 0 { (lead & 0x3f) as usize } else { (lead & 0x0f) as usize };
    let mut shift = 4usize;
    let mut n = 0usize;
    while n < follow {
        if p >= end { return None; }
        len |= (read_phys_u8(p)? as usize) << shift;
        p += 1;
        shift += 8;
        n += 1;
    }
    Some((len, p))
}

fn aml_integer(mut p: u64, end: u64) -> Option<(u64, u64)> {
    if p >= end { return None; }
    let op = read_phys_u8(p)?;
    p += 1;
    match op {
        0x00 => Some((0, p)),
        0x01 => Some((1, p)),
        0x0A if p < end => Some((read_phys_u8(p)? as u64, p + 1)),
        0x0B if p + 2 <= end => Some((read_phys_u16(p)? as u64, p + 2)),
        0x0C if p + 4 <= end => Some((read_phys_u32(p)? as u64, p + 4)),
        _ => Some((op as u64, p)),
    }
}

fn find_s5_types(dsdt: u64) -> Option<(u16, u16)> {
    if !table_valid(dsdt, b"DSDT") { return None; }
    let len = core::cmp::min(table_length(dsdt), 512 * 1024);
    let start = dsdt + 36;
    let end = dsdt + len as u64;
    let mut p = start;
    while p + 8 < end {
        if phys_mem_eq(p, b"_S5_") {
            // Accept only an AML NameOp target (_S5 or \_S5), not a random
            // byte sequence inside another object/string.
            let named = (p > start && read_phys_u8(p - 1) == Some(0x08))
                || (p > start + 1 && read_phys_u8(p - 2) == Some(0x08) && read_phys_u8(p - 1) == Some(0x5c));
            if !named { p += 1; continue; }
            let mut q = p + 4;
            let search_end = core::cmp::min(q + 24, end);
            while q < search_end {
                if read_phys_u8(q) == Some(0x12) { // PackageOp
                    let (_, mut body) = aml_pkg_length(q + 1, end)?;
                    if body >= end { break; }
                    body += 1; // NumElements
                    let (a, next) = aml_integer(body, end)?;
                    let (b, _) = aml_integer(next, end)?;
                    return Some((a as u16, b as u16));
                }
                q += 1;
            }
        }
        p += 1;
    }
    None
}

fn gas_io_address(fadt: u64, offset: u64, len: usize) -> Option<u16> {
    if offset.saturating_add(12) > len as u64 { return None; }
    let space = read_phys_u8(fadt + offset)?;
    let width = read_phys_u8(fadt + offset + 1)?;
    let addr = read_phys_u64(fadt + offset + 4)?;
    if space == 1 && width >= 16 && addr != 0 && addr <= u16::MAX as u64 { Some(addr as u16) } else { None }
}

pub fn poweroff_info() -> Option<PoweroffInfo> {
    let fadt = find_table(b"FACP")?;
    let len = table_length(fadt);
    if len < 116 { return None; }

    // Prefer ACPI 2.0 Generic Address Structures when they describe System I/O;
    // otherwise use the legacy 32-bit PM1 control block fields.
    let mut pm1a = if len >= 184 { gas_io_address(fadt, 172, len).unwrap_or(0) } else { 0 };
    let mut pm1b = if len >= 196 { gas_io_address(fadt, 184, len).unwrap_or(0) } else { 0 };
    if pm1a == 0 {
        let legacy = read_phys_u32(fadt + 64).unwrap_or(0);
        if legacy != 0 && legacy <= u16::MAX as u32 { pm1a = legacy as u16; }
    }
    if pm1b == 0 {
        let legacy = read_phys_u32(fadt + 68).unwrap_or(0);
        if legacy != 0 && legacy <= u16::MAX as u32 { pm1b = legacy as u16; }
    }
    if pm1a == 0 { return None; }

    let dsdt = read_fadt_dsdt(fadt);
    let (slp_a, slp_b) = find_s5_types(dsdt)?;
    let smi_cmd = read_phys_u32(fadt + 48).unwrap_or(0);
    let acpi_enable = read_phys_u8(fadt + 52).unwrap_or(0);
    Some(PoweroffInfo {
        pm1a_cnt: pm1a,
        pm1b_cnt: pm1b,
        slp_typ_a: slp_a,
        slp_typ_b: slp_b,
        smi_cmd,
        acpi_enable,
    })
}

/// Attempts ACPI S5. If it returns, power-off was not accepted and the caller
/// should enter a safe halt loop. All table accesses are validated/mapped first.
pub fn try_poweroff() {
    let Some(info) = poweroff_info() else { return; };
    unsafe {
        let mut pm1a = Port::<u16>::new(info.pm1a_cnt);
        let mut current_a = pm1a.read();

        if (current_a & 1) == 0 && info.smi_cmd != 0 && info.acpi_enable != 0 && info.smi_cmd <= u16::MAX as u32 {
            let mut smi = Port::<u8>::new(info.smi_cmd as u16);
            smi.write(info.acpi_enable);
            let mut wait = 0usize;
            while wait < 2_000_000 {
                current_a = pm1a.read();
                if (current_a & 1) != 0 { break; }
                core::hint::spin_loop();
                wait += 1;
            }
        }

        const SLP_TYP_MASK: u16 = 0b111 << 10;
        const SLP_EN: u16 = 1 << 13;
        // On dual PM1 systems write PM1b first and PM1a last. PM1a may power
        // the machine off immediately, so writing it first could prevent PM1b
        // from receiving its matching S5 value.
        if info.pm1b_cnt != 0 {
            let mut pm1b = Port::<u16>::new(info.pm1b_cnt);
            let current_b = pm1b.read();
            let value_b = (current_b & !(SLP_TYP_MASK | SLP_EN)) | ((info.slp_typ_b & 7) << 10) | SLP_EN;
            pm1b.write(value_b);
        }

        current_a = pm1a.read();
        let value_a = (current_a & !(SLP_TYP_MASK | SLP_EN)) | ((info.slp_typ_a & 7) << 10) | SLP_EN;
        pm1a.write(value_a);
    }
}

pub fn battery_info() -> BatteryInfo {
    BatteryInfo::none()
}
