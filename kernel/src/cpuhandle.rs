#![allow(dead_code)]

use crate::{console, smp};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuVendor {
    Intel,
    Amd,
    Other,
}

impl CpuVendor {
    pub fn friendly_name(self) -> &'static str {
        match self {
            CpuVendor::Intel => "Intel",
            CpuVendor::Amd => "AMD",
            CpuVendor::Other => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmpStartupState {
    DisabledSingleCore,
    RequestedButUnsupported,
    Enabled,
}

impl SmpStartupState {
    pub fn is_enabled(self) -> bool { matches!(self, SmpStartupState::Enabled) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HypervisorKind {
    None,
    Qemu,
    Kvm,
    VirtualBox,
    MicrosoftHv,
    Other,
}

impl HypervisorKind {
    pub fn friendly_name(self) -> &'static str {
        match self {
            HypervisorKind::None => "Hardware",
            HypervisorKind::Qemu => "QEMU",
            HypervisorKind::Kvm => "KVM/QEMU",
            HypervisorKind::VirtualBox => "VirtualBox",
            HypervisorKind::MicrosoftHv => "Microsoft Hyper-V",
            HypervisorKind::Other => "Unknown hypervisor",
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub fn hypervisor_vendor_bytes() -> ([u8; 12], usize) {
    let r1 = cpuid(1);
    if (r1.ecx & (1 << 31)) == 0 {
        return ([0u8; 12], 0);
    }
    let r = cpuid(0x4000_0000);
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&r.ebx.to_le_bytes());
    out[4..8].copy_from_slice(&r.ecx.to_le_bytes());
    out[8..12].copy_from_slice(&r.edx.to_le_bytes());
    let mut len = 12usize;
    while len > 0 && (out[len - 1] == 0 || out[len - 1] == b' ') { len -= 1; }
    (out, len)
}

#[cfg(not(target_arch = "x86_64"))]
pub fn hypervisor_vendor_bytes() -> ([u8; 12], usize) { ([0u8; 12], 0) }

pub fn hypervisor_kind() -> HypervisorKind {
    let (hv, len) = hypervisor_vendor_bytes();
    if len == 0 {
        return HypervisorKind::None;
    }
    if &hv == b"KVMKVMKVM\0\0\0" || hv.starts_with(b"KVMKVMKVM") {
        HypervisorKind::Kvm
    } else if hv.starts_with(b"TCGTCGTCG") || hv.starts_with(b"QEMU") {
        HypervisorKind::Qemu
    } else if hv.starts_with(b"VBoxVBoxVBox") {
        HypervisorKind::VirtualBox
    } else if hv.starts_with(b"Microsoft Hv") {
        HypervisorKind::MicrosoftHv
    } else {
        HypervisorKind::Other
    }
}

pub fn hypervisor_name() -> &'static str {
    hypervisor_kind().friendly_name()
}


static SMP_BOOT_REQUESTED: AtomicBool = AtomicBool::new(false);
static SMP_BOOT_ATTEMPTED: AtomicBool = AtomicBool::new(false);
static SMP_BOOT_ENABLED: AtomicBool = AtomicBool::new(false);
static SMP_ACTIVE_CORES: AtomicU32 = AtomicU32::new(1);
static SMP_LAST_ERROR: AtomicU32 = AtomicU32::new(0);

pub const SMP_ERR_NONE: u32 = 0;
pub const SMP_ERR_NO_EXTRA_CORES: u32 = 1;
pub const SMP_ERR_AP_START_NOT_IMPLEMENTED: u32 = 2;
pub const SMP_ERR_AP_TRAMPOLINE_MISSING: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub struct CpuInfo {
    pub vendor: CpuVendor,
    pub vendor_id: [u8; 12],
    pub brand: [u8; 48],
    pub brand_len: usize,
    pub bsp_apic_id: u32,
    pub logical_cores: u32,
    pub active_cores: u32,
    pub smp_enabled: bool,
    pub smp_requested: bool,
    pub smp_attempted: bool,
    pub fallback_single_core: bool,
    pub smp_state: SmpStartupState,
    pub hypervisor: HypervisorKind,
    pub hypervisor_vendor: [u8; 12],
    pub hypervisor_vendor_len: usize,
}

#[cfg(target_arch = "x86_64")]
fn cpuid(leaf: u32) -> core::arch::x86_64::CpuidResult {
    // __cpuid is safe on x86_64 in this Rust toolchain.
    core::arch::x86_64::__cpuid(leaf)
}

#[cfg(target_arch = "x86_64")]
fn cpuid_count(leaf: u32, subleaf: u32) -> core::arch::x86_64::CpuidResult {
    core::arch::x86_64::__cpuid_count(leaf, subleaf)
}

#[cfg(target_arch = "x86_64")]
pub fn vendor_id_bytes() -> [u8; 12] {
    let r = cpuid(0);
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&r.ebx.to_le_bytes());
    out[4..8].copy_from_slice(&r.edx.to_le_bytes());
    out[8..12].copy_from_slice(&r.ecx.to_le_bytes());
    out
}

#[cfg(not(target_arch = "x86_64"))]
pub fn vendor_id_bytes() -> [u8; 12] { *b"unknowncpu??" }

pub fn vendor() -> CpuVendor {
    let v = vendor_id_bytes();
    if &v == b"GenuineIntel" {
        CpuVendor::Intel
    } else if &v == b"AuthenticAMD" {
        CpuVendor::Amd
    } else {
        CpuVendor::Other
    }
}

pub fn vendor_id_str() -> &'static str {
    match vendor() {
        CpuVendor::Intel => "GenuineIntel",
        CpuVendor::Amd => "AuthenticAMD",
        CpuVendor::Other => "UnknownVendor",
    }
}

#[cfg(target_arch = "x86_64")]
pub fn cpu_brand_bytes() -> ([u8; 48], usize) {
    let max_ext = cpuid(0x8000_0000).eax;
    let mut out = [0u8; 48];
    if max_ext >= 0x8000_0004 {
        let leaves = [0x8000_0002, 0x8000_0003, 0x8000_0004];
        let mut off = 0usize;
        for leaf in leaves {
            let r = cpuid(leaf);
            for value in [r.eax, r.ebx, r.ecx, r.edx] {
                let bytes = value.to_le_bytes();
                out[off..off + 4].copy_from_slice(&bytes);
                off += 4;
            }
        }
    }
    let mut len = 48usize;
    while len > 0 && (out[len - 1] == 0 || out[len - 1] == b' ') { len -= 1; }
    (out, len)
}

#[cfg(not(target_arch = "x86_64"))]
pub fn cpu_brand_bytes() -> ([u8; 48], usize) { ([0u8; 48], 0) }

#[cfg(target_arch = "x86_64")]
pub fn logical_core_count() -> u32 {
    let r = cpuid(1);
    let count = (r.ebx >> 16) & 0xff;
    if count == 0 { 1 } else { count }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn logical_core_count() -> u32 { 1 }

#[cfg(target_arch = "x86_64")]
pub fn bsp_apic_id() -> u32 {
    let r = cpuid(1);
    (r.ebx >> 24) & 0xff
}

#[cfg(not(target_arch = "x86_64"))]
pub fn bsp_apic_id() -> u32 { 0 }

pub fn init_smp_boot() {
    let total = logical_core_count().max(1);
    if total <= 1 {
        SMP_BOOT_REQUESTED.store(false, Ordering::Relaxed);
        SMP_BOOT_ATTEMPTED.store(false, Ordering::Relaxed);
        SMP_BOOT_ENABLED.store(false, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1, Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_NO_EXTRA_CORES, Ordering::Relaxed);
        return;
    }

    SMP_BOOT_REQUESTED.store(true, Ordering::Relaxed);
    SMP_BOOT_ATTEMPTED.store(true, Ordering::Relaxed);

    // v7.49: AP startup is delegated to smp.rs so the AP-idle path can
    // be developed without touching UI/storage code. The safe build still
    // falls back if the real trampoline is missing.
    let ap_start_ok = smp::try_start_idle_aps(total);

    if ap_start_ok {
        SMP_BOOT_ENABLED.store(true, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1 + smp::ap_started_count(), Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_NONE, Ordering::Relaxed);
    } else {
        SMP_BOOT_ENABLED.store(false, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1, Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_AP_TRAMPOLINE_MISSING, Ordering::Relaxed);
    }
}


pub fn start_multicore_now() -> bool {
    let total = logical_core_count().max(1);
    SMP_BOOT_REQUESTED.store(total > 1, Ordering::Relaxed);
    SMP_BOOT_ATTEMPTED.store(true, Ordering::Relaxed);

    if total <= 1 {
        SMP_BOOT_ENABLED.store(false, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1, Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_NO_EXTRA_CORES, Ordering::Relaxed);
        return false;
    }

    if smp::try_start_idle_aps(total) {
        SMP_BOOT_ENABLED.store(true, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1 + smp::ap_started_count(), Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_NONE, Ordering::Relaxed);
        true
    } else {
        SMP_BOOT_ENABLED.store(false, Ordering::Relaxed);
        SMP_ACTIVE_CORES.store(1, Ordering::Relaxed);
        SMP_LAST_ERROR.store(SMP_ERR_AP_TRAMPOLINE_MISSING, Ordering::Relaxed);
        false
    }
}


pub fn shutdown_multicore_now() -> bool {
    let was_enabled = SMP_BOOT_ENABLED.load(Ordering::Relaxed) || smp::ap_started_count() > 0 || smp::ap_idle_ready();
    SMP_BOOT_REQUESTED.store(false, Ordering::Relaxed);
    SMP_BOOT_ENABLED.store(false, Ordering::Relaxed);
    SMP_ACTIVE_CORES.store(1, Ordering::Relaxed);
    SMP_LAST_ERROR.store(SMP_ERR_NONE, Ordering::Relaxed);
    smp::shutdown_idle_aps();
    was_enabled
}

pub fn smp_requested() -> bool {
    SMP_BOOT_REQUESTED.load(Ordering::Relaxed) || logical_core_count() > 1
}

pub fn smp_state() -> SmpStartupState {
    if SMP_BOOT_ENABLED.load(Ordering::Relaxed) {
        SmpStartupState::Enabled
    } else if smp_requested() {
        SmpStartupState::RequestedButUnsupported
    } else {
        SmpStartupState::DisabledSingleCore
    }
}

pub fn smp_enabled() -> bool { SMP_BOOT_ENABLED.load(Ordering::Relaxed) }
pub fn smp_attempted() -> bool { SMP_BOOT_ATTEMPTED.load(Ordering::Relaxed) }

pub fn active_core_count() -> u32 {
    SMP_ACTIVE_CORES.load(Ordering::Relaxed).max(1)
}

pub fn fallback_single_core() -> bool {
    smp_requested() && !smp_enabled()
}

pub fn smp_last_error() -> u32 { SMP_LAST_ERROR.load(Ordering::Relaxed) }

pub fn smp_last_error_text() -> &'static str {
    match smp_last_error() {
        SMP_ERR_NONE => "none",
        SMP_ERR_NO_EXTRA_CORES => "no extra cores detected",
        SMP_ERR_AP_START_NOT_IMPLEMENTED => "AP startup trampoline not installed",
        SMP_ERR_AP_TRAMPOLINE_MISSING => smp::status_text(),
        _ => "unknown SMP error",
    }
}


#[cfg(target_arch = "x86_64")]
fn family_id() -> u32 {
    let r = cpuid(1);
    let base = (r.eax >> 8) & 0x0f;
    let ext = (r.eax >> 20) & 0xff;
    if base == 0x0f { base + ext } else { base }
}

#[cfg(target_arch = "x86_64")]
fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}

#[cfg(target_arch = "x86_64")]
fn rdmsr(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") msr,
            out("eax") low,
            out("edx") high,
            options(nomem, nostack, preserves_flags)
        );
    }
    ((high as u64) << 32) | low as u64
}

/// Returns the current/core clock in MHz when KosmOS has a safe read-only
/// backend for the running CPU.
///
/// The FUTRO S900's AMD Family 14h/Bobcat path reads the live COFVID divisor
/// and main PLL ID. Other x86_64 CPUs fall back to CPUID leaf 0x16 when it is
/// available; that fallback is a reported base frequency rather than a live
/// P-state measurement.
#[cfg(target_arch = "x86_64")]
pub fn clock_sample() -> Option<(u32,bool)> {
    if vendor() == CpuVendor::Amd && family_id() == 0x14 {
        // Verify the expected AMD northbridge function before touching the
        // Family-14h-specific COFVID MSR. All accesses are read-only.
        let id = pci_read_u32(0, 0x18, 3, 0x00);
        if (id & 0xffff) as u16 == 0x1022 {
            // D18F3xD4[5:0] = MainPllOpFreqId.
            let pll_reg = pci_read_u32(0, 0x18, 3, 0xd4);
            let pll_id = pll_reg & 0x3f;
            let pll_mhz = 100u32.saturating_mul(pll_id.saturating_add(0x10));

            // MSRC001_0071: CurCpuDidLSD[3:0], CurCpuDidMSD[8:4].
            let cofvid = rdmsr(0xc001_0071);
            let did_lsd = (cofvid & 0x0f) as u32;
            let did_msd = ((cofvid >> 4) & 0x1f) as u32;

            // For the normal Family-14h divisor range, divisor is
            // MSD + 1 + LSD*0.25. Use quarter units to stay integer-only.
            if did_msd <= 14 && did_lsd <= 3 {
                let divisor_quarters = (did_msd + 1).saturating_mul(4).saturating_add(did_lsd);
                if divisor_quarters != 0 {
                    let mhz = pll_mhz.saturating_mul(4) / divisor_quarters;
                    if (100..=5000).contains(&mhz) {
                        return Some((mhz,true));
                    }
                }
            }
        }
    }

    // Generic read-only fallback. Leaf 0x16 EAX is base MHz when supported.
    if cpuid(0).eax >= 0x16 {
        let mhz = cpuid(0x16).eax;
        if (100..=10_000).contains(&mhz) {
            return Some((mhz,false));
        }
    }
    None
}

#[cfg(not(target_arch = "x86_64"))]
pub fn clock_sample() -> Option<(u32,bool)> { None }

pub fn current_clock_mhz() -> Option<u32> { clock_sample().map(|(mhz,_)|mhz) }

pub fn info() -> CpuInfo {
    let (brand, brand_len) = cpu_brand_bytes();
    let (hypervisor_vendor, hypervisor_vendor_len) = hypervisor_vendor_bytes();
    CpuInfo {
        vendor: vendor(),
        vendor_id: vendor_id_bytes(),
        brand,
        brand_len,
        bsp_apic_id: bsp_apic_id(),
        logical_cores: logical_core_count(),
        active_cores: active_core_count(),
        smp_enabled: smp_enabled(),
        smp_requested: smp_requested(),
        smp_attempted: smp_attempted(),
        fallback_single_core: fallback_single_core(),
        smp_state: smp_state(),
        hypervisor: hypervisor_kind(),
        hypervisor_vendor,
        hypervisor_vendor_len,
    }
}

fn print_ascii_bytes(bytes: &[u8]) {
    for &b in bytes {
        if b == 0 { break; }
        console::write_fmt(format_args!("{}", (if b.is_ascii_graphic() || b == b' ' { b } else { b'?' }) as char));
    }
}

pub fn print_core_info() {
    let info = info();
    console::write_fmt(format_args!("CPU architecture: x86_64\n"));
    console::write_fmt(format_args!("CPU vendor: {} ({})\n", info.vendor.friendly_name(), vendor_id_str()));
    if info.brand_len > 0 {
        console::write_fmt(format_args!("CPU brand: "));
        print_ascii_bytes(&info.brand[..info.brand_len]);
        console::write_fmt(format_args!("\n"));
    }
    match info.hypervisor {
        HypervisorKind::Qemu | HypervisorKind::Kvm => console::write_fmt(format_args!("QEMU CPU erkannt (:\n")),
        HypervisorKind::VirtualBox => console::write_fmt(format_args!("VirtualBox CPU erkannt (:\n")),
        HypervisorKind::None => console::write_fmt(format_args!("Wow, du testest das Betriebssystem auf echter Hardware?!\n")),
        _ => console::write_fmt(format_args!("Hypervisor: {}\n", info.hypervisor.friendly_name())),
    }
    if info.hypervisor_vendor_len > 0 {
        console::write_fmt(format_args!("Hypervisor vendor: "));
        print_ascii_bytes(&info.hypervisor_vendor[..info.hypervisor_vendor_len]);
        console::write_fmt(format_args!("\n"));
    }
    console::write_fmt(format_args!("BSP APIC ID: {}\n", info.bsp_apic_id));
    console::write_fmt(format_args!("Available logical cores: {}\n", info.logical_cores));
    console::write_fmt(format_args!("Multi-core requested: {}\n", if info.smp_requested { "yes" } else { "no" }));
    console::write_fmt(format_args!("SMP startup attempted: {}\n", if info.smp_attempted { "yes" } else { "no" }));
    console::write_fmt(format_args!("SMP phase 2 module: {}\n", if smp::phase2_available() { "loaded" } else { "missing" }));
    console::write_fmt(format_args!("AP idle cores started: {}\n", smp::ap_started_count()));
    console::write_fmt(format_args!("SMP idle-ready: {}\n", if smp::ap_idle_ready() { "yes" } else { "no" }));
    console::write_fmt(format_args!("SMP enabled: {}\n", if info.smp_enabled { "yes" } else { "no" }));
    console::write_fmt(format_args!("Active cores: {}\n", info.active_cores));
    if info.smp_enabled || smp::ap_idle_ready() {
        console::write_fmt(format_args!("Core tasks:\n"));
        smp::print_core_task_map(info.logical_cores);
    }
    if info.fallback_single_core {
        console::write_fmt(format_args!("Warning: SMP failed/fell back to stable single-core mode: {}.\n", smp_last_error_text()));
    }
}
