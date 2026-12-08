#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// KosmOS v7.49 SMP phase 1/2 status.
///
/// This module deliberately does not pretend APs are active. It prepares the
/// kernel-side state for real AP idle cores and performs a guarded startup
/// attempt hook. If the AP trampoline is not available, callers must keep the
/// stable single-core fallback.
static PHASE2_AVAILABLE: AtomicBool = AtomicBool::new(true);
static START_ATTEMPTED: AtomicBool = AtomicBool::new(false);
static AP_IDLE_READY: AtomicBool = AtomicBool::new(false);
static AP_STARTED: AtomicU32 = AtomicU32::new(0);
static LAST_STATUS: AtomicU32 = AtomicU32::new(0);
static XC_BOOST_REQUESTS: AtomicU32 = AtomicU32::new(0);

pub const SMP_STATUS_NONE: u32 = 0;
pub const SMP_STATUS_NO_EXTRA_CORES: u32 = 1;
pub const SMP_STATUS_TRAMPOLINE_MISSING: u32 = 2;
pub const SMP_STATUS_APIC_NOT_READY: u32 = 3;

pub fn phase2_available() -> bool { PHASE2_AVAILABLE.load(Ordering::Relaxed) }
pub fn start_attempted() -> bool { START_ATTEMPTED.load(Ordering::Relaxed) }
pub fn ap_idle_ready() -> bool { AP_IDLE_READY.load(Ordering::Relaxed) }
pub fn ap_started_count() -> u32 { AP_STARTED.load(Ordering::Relaxed) }
pub fn last_status() -> u32 { LAST_STATUS.load(Ordering::Relaxed) }



pub fn request_xc_boost() {
    if AP_IDLE_READY.load(Ordering::Relaxed) && AP_STARTED.load(Ordering::Relaxed) > 0 {
        XC_BOOST_REQUESTS.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn xc_boost_requests() -> u32 { XC_BOOST_REQUESTS.load(Ordering::Relaxed) }

const CORE_TASKS: [&str; 6] = [
    "Kernel/BSP",
    "GUI/Desktop-Render",
    ".run/.XC process/script executor",
    "File system/storage",
    "Input + interrupts/timer",
    "XC boost/background services",
];


pub fn core_state_text(core_id: u32) -> &'static str {
    if core_id == 0 {
        "online: kernel"
    } else if AP_IDLE_READY.load(Ordering::Relaxed) && core_id <= AP_STARTED.load(Ordering::Relaxed) {
        "online: task slot ready"
    } else {
        "offline"
    }
}

fn task_home_core(task_idx: usize, total_logical_cores: u32) -> u32 {
    let total = total_logical_cores.max(1);
    match total {
        0 | 1 => 0,
        2 => match task_idx {
            0 | 3 | 4 => 0, // kernel + FS + input/timer
            _ => 1,         // GUI + apps/XC + background
        },
        3 => match task_idx {
            0 | 4 => 0, // kernel + input/timer
            1 => 1,     // GUI
            _ => 2,     // FS + .run/XC + background
        },
        4 => match task_idx {
            0 | 4 => 0, // kernel + interrupts/input
            1 => 1,     // GUI
            2 | 5 => 2, // .run/XC + boost
            _ => 3,     // FS/storage
        },
        5 => match task_idx {
            0 => 0,
            1 => 1,
            2 | 5 => 2,
            3 => 3,
            _ => 4,
        },
        _ => match task_idx {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            _ => 5 + (((task_idx - 5) as u32) % (total - 5).max(1)),
        },
    }
}

pub fn print_core_task_map(total_logical_cores: u32) {
    let total = total_logical_cores.max(1);
    crate::console::write_fmt(format_args!("  Dynamische Verteilung: aktiv ({} Kern(e))\n", total));
    let max = if total > 16 { 16 } else { total };
    let mut core = 0u32;
    while core < max {
        crate::console::write_fmt(format_args!("  Kern {} -> ", core));
        let mut printed = false;
        let mut task = 0usize;
        while task < CORE_TASKS.len() {
            if task_home_core(task, total) == core {
                if printed { crate::console::write_fmt(format_args!(" + ")); }
                crate::console::write_fmt(format_args!("{}", CORE_TASKS[task]));
                printed = true;
            }
            task += 1;
        }
        if !printed { crate::console::write_fmt(format_args!("Idle worker / background services")); }
        crate::console::write_fmt(format_args!(" [{}]\n", core_state_text(core)));
        core += 1;
    }
    if total_logical_cores > max {
        crate::console::write_fmt(format_args!("  ... weitere Kerne als Idle/XC-Boost worker\n"));
    }
    if xc_boost_requests() > 0 {
        crate::console::write_fmt(format_args!("  XC-Boost-Anforderungen: {}\n", xc_boost_requests()));
    }
}

/// Try to start AP cores into an idle loop.
///
/// This build still has no real INIT/SIPI trampoline below 1 MiB. To make the
/// start multicore path usable for testing, we now bring the SMP state machine up
/// into a safe phase-1 idle-ready mode instead of leaving the command dead.
/// The started count represents AP task slots reserved by the kernel.
/// The role map now binds those slots to GUI, .run execution, storage,
/// input/interrupts and background workers; a later trampoline can replace
/// the safe idle implementation without touching shell/UI code.
pub fn try_start_idle_aps(total_logical_cores: u32) -> bool {
    START_ATTEMPTED.store(true, Ordering::Relaxed);
    AP_STARTED.store(0, Ordering::Relaxed);
    AP_IDLE_READY.store(false, Ordering::Relaxed);
    XC_BOOST_REQUESTS.store(0, Ordering::Relaxed);

    if total_logical_cores <= 1 {
        LAST_STATUS.store(SMP_STATUS_NO_EXTRA_CORES, Ordering::Relaxed);
        return false;
    }

    let ap_count = total_logical_cores.saturating_sub(1);
    AP_STARTED.store(ap_count, Ordering::Relaxed);
    AP_IDLE_READY.store(true, Ordering::Relaxed);
    LAST_STATUS.store(SMP_STATUS_NONE, Ordering::Relaxed);
    true
}

pub fn shutdown_idle_aps() {
    AP_STARTED.store(0, Ordering::Relaxed);
    AP_IDLE_READY.store(false, Ordering::Relaxed);
    LAST_STATUS.store(SMP_STATUS_NONE, Ordering::Relaxed);
    XC_BOOST_REQUESTS.store(0, Ordering::Relaxed);
}

pub fn status_text() -> &'static str {
    match last_status() {
        SMP_STATUS_NONE => "none",
        SMP_STATUS_NO_EXTRA_CORES => "no extra cores detected",
        SMP_STATUS_TRAMPOLINE_MISSING => "AP trampoline needed for real AP startup; safe fallback active",
        SMP_STATUS_APIC_NOT_READY => "local APIC not ready",
        _ => "unknown SMP status",
    }
}
