//! KosmOS thermal monitor v1.
//!
//! The first real-hardware backend targets the AMD Family 14h CPU used by the
//! Fujitsu FUTRO S900 (G-T44R / G-T56N class hardware).  Those processors expose
//! the k10temp-compatible Tctl value through the northbridge PCI function 3
//! reported-temperature register (offset 0xA4).
//!
//! This module is deliberately read-only.  It never writes thermal/EC registers.
//! If the expected sensor is not found, temperature is reported as unavailable
//! instead of inventing a value.
#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};

const AMD_VENDOR_ID: u16 = 0x1022;
const AMD_F14H_NB_F3_DEVICE: u16 = 0x1703;
const REPORTED_TEMP_REG: u8 = 0xA4;

// shell::tick is driven at roughly 20 Hz on the current timer path.  One
// temperature sample per second is enough for a settings display and prevents
// needless PCI configuration traffic.
const SAMPLE_EVERY_TICKS: usize = 20;

pub const WARNING_MILLIC: i32 = 90_000;
pub const CRITICAL_MILLIC: i32 = 95_000;
pub const EMERGENCY_MILLIC: i32 = 100_000;
const EMERGENCY_CONFIRM_SAMPLES: u32 = 3;

const INVALID_BDF: u32 = u32::MAX;
const INVALID_TEMP: i32 = i32::MIN;

static INITIALIZED: AtomicBool = AtomicBool::new(false);
static SENSOR_PRESENT: AtomicBool = AtomicBool::new(false);
static SENSOR_BDF: AtomicU32 = AtomicU32::new(INVALID_BDF);
static LAST_MILLIC: AtomicI32 = AtomicI32::new(INVALID_TEMP);
static SAMPLE_TICKS: AtomicUsize = AtomicUsize::new(0);
static EMERGENCY_STREAK: AtomicU32 = AtomicU32::new(0);
static EMERGENCY_PENDING: AtomicBool = AtomicBool::new(false);
static CPU_FAMILY: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalLevel {
    Unavailable,
    Normal,
    Warning,
    Critical,
    Emergency,
}

#[derive(Clone, Copy, Debug)]
pub struct ThermalStatus {
    pub initialized: bool,
    pub sensor_present: bool,
    pub temperature_millic: Option<i32>,
    pub level: ThermalLevel,
    pub cpu_family: u32,
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub emergency_shutdown_pending: bool,
}

fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}

#[cfg(target_arch = "x86_64")]
fn cpu_family() -> u32 {
    let r = core::arch::x86_64::__cpuid(1);
    let base = (r.eax >> 8) & 0x0f;
    let ext = (r.eax >> 20) & 0xff;
    if base == 0x0f { base + ext } else { base }
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_family() -> u32 { 0 }

fn encode_bdf(bus: u8, slot: u8, func: u8) -> u32 {
    ((bus as u32) << 16) | ((slot as u32) << 8) | func as u32
}

fn decode_bdf(v: u32) -> (u8, u8, u8) {
    (((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
}

fn is_expected_sensor(bus: u8, slot: u8, func: u8) -> bool {
    let id = pci_read_u32(bus, slot, func, 0x00);
    if id == 0xffff_ffff { return false; }
    let vendor = (id & 0xffff) as u16;
    let device = ((id >> 16) & 0xffff) as u16;
    vendor == AMD_VENDOR_ID && device == AMD_F14H_NB_F3_DEVICE && func == 3
}

fn find_family14_sensor() -> Option<(u8, u8, u8)> {
    // AMD Family 14h normally exposes k10temp at 00:18.3. Try this exact
    // hardware path first, then fall back to a conservative PCI scan.
    if is_expected_sensor(0, 0x18, 3) {
        return Some((0, 0x18, 3));
    }

    let mut bus = 0u16;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            if is_expected_sensor(bus as u8, slot, 3) {
                return Some((bus as u8, slot, 3));
            }
            slot += 1;
        }
        bus += 1;
    }
    None
}

fn read_sensor_millic() -> Option<i32> {
    let bdf = SENSOR_BDF.load(Ordering::SeqCst);
    if bdf == INVALID_BDF { return None; }
    let (bus, slot, func) = decode_bdf(bdf);
    let reg = pci_read_u32(bus, slot, func, REPORTED_TEMP_REG);
    if reg == 0xffff_ffff { return None; }

    // k10temp-compatible Tctl conversion: CurTmp lives in bits 31:21 and is
    // reported in 0.125 C increments on this pre-Zen family.
    let raw = (reg >> 21) & 0x7ff;
    if raw == 0 { return None; }
    let millic = (raw as i32).saturating_mul(125);

    // Fail closed on obviously bogus reads. The FUTRO sensor should remain well
    // inside this envelope in normal operation.
    if !(1_000..=125_000).contains(&millic) { return None; }
    Some(millic)
}

fn update_emergency_state(temp: Option<i32>) {
    if let Some(millic) = temp {
        if millic >= EMERGENCY_MILLIC {
            let n = EMERGENCY_STREAK.fetch_add(1, Ordering::SeqCst).saturating_add(1);
            if n >= EMERGENCY_CONFIRM_SAMPLES {
                EMERGENCY_PENDING.store(true, Ordering::SeqCst);
            }
        } else {
            EMERGENCY_STREAK.store(0, Ordering::SeqCst);
            EMERGENCY_PENDING.store(false, Ordering::SeqCst);
        }
    } else {
        EMERGENCY_STREAK.store(0, Ordering::SeqCst);
        EMERGENCY_PENDING.store(false, Ordering::SeqCst);
    }
}

fn sample_now() -> bool {
    if !SENSOR_PRESENT.load(Ordering::SeqCst) { return false; }
    let temp = read_sensor_millic();
    LAST_MILLIC.store(temp.unwrap_or(INVALID_TEMP), Ordering::SeqCst);
    update_emergency_state(temp);
    true
}

pub fn init() {
    INITIALIZED.store(true, Ordering::SeqCst);
    let family = cpu_family();
    CPU_FAMILY.store(family, Ordering::SeqCst);

    // v1 intentionally supports only the FUTRO S900 AMD Family 14h backend.
    // Later thermal backends can be added without changing Settings/UI code.
    if crate::cpuhandle::vendor() != crate::cpuhandle::CpuVendor::Amd || family != 0x14 {
        SENSOR_PRESENT.store(false, Ordering::SeqCst);
        SENSOR_BDF.store(INVALID_BDF, Ordering::SeqCst);
        LAST_MILLIC.store(INVALID_TEMP, Ordering::SeqCst);
        return;
    }

    if let Some((bus, slot, func)) = find_family14_sensor() {
        SENSOR_BDF.store(encode_bdf(bus, slot, func), Ordering::SeqCst);
        SENSOR_PRESENT.store(true, Ordering::SeqCst);
        let _ = sample_now();
    } else {
        SENSOR_PRESENT.store(false, Ordering::SeqCst);
        SENSOR_BDF.store(INVALID_BDF, Ordering::SeqCst);
        LAST_MILLIC.store(INVALID_TEMP, Ordering::SeqCst);
    }
}

/// Called from shell::tick. Returns true whenever a fresh sample was attempted,
/// so the Settings window can redraw just its single temperature row.
pub fn tick() -> bool {
    if !INITIALIZED.load(Ordering::SeqCst) { return false; }
    let n = SAMPLE_TICKS.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    if n < SAMPLE_EVERY_TICKS { return false; }
    SAMPLE_TICKS.store(0, Ordering::Relaxed);
    sample_now()
}

pub fn temperature_millic() -> Option<i32> {
    let v = LAST_MILLIC.load(Ordering::SeqCst);
    if v == INVALID_TEMP { None } else { Some(v) }
}

pub fn level() -> ThermalLevel {
    match temperature_millic() {
        None => ThermalLevel::Unavailable,
        Some(v) if v >= EMERGENCY_MILLIC => ThermalLevel::Emergency,
        Some(v) if v >= CRITICAL_MILLIC => ThermalLevel::Critical,
        Some(v) if v >= WARNING_MILLIC => ThermalLevel::Warning,
        Some(_) => ThermalLevel::Normal,
    }
}

pub fn level_text() -> &'static str {
    match level() {
        ThermalLevel::Unavailable => "N/A",
        ThermalLevel::Normal => "OK",
        ThermalLevel::Warning => "WARN",
        ThermalLevel::Critical => "KRITISCH",
        ThermalLevel::Emergency => "NOT-AUS",
    }
}

pub fn sensor_name() -> &'static str {
    if SENSOR_PRESENT.load(Ordering::SeqCst) {
        "AMD Family 14h Tctl"
    } else {
        "kein unterstützter Sensor"
    }
}

pub fn emergency_shutdown_pending() -> bool {
    EMERGENCY_PENDING.load(Ordering::SeqCst)
}

pub fn status() -> ThermalStatus {
    let bdf = SENSOR_BDF.load(Ordering::SeqCst);
    let (bus, slot, func) = if bdf == INVALID_BDF { (0, 0, 0) } else { decode_bdf(bdf) };
    ThermalStatus {
        initialized: INITIALIZED.load(Ordering::SeqCst),
        sensor_present: SENSOR_PRESENT.load(Ordering::SeqCst),
        temperature_millic: temperature_millic(),
        level: level(),
        cpu_family: CPU_FAMILY.load(Ordering::SeqCst),
        bus,
        slot,
        func,
        emergency_shutdown_pending: emergency_shutdown_pending(),
    }
}
