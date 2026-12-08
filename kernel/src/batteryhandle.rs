#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use x86_64::instructions::port::Port;

pub const BATTERY_STATUS_PATH: &str = "/SYSTEM/userinfo/battery.txt";
pub const LOW_BATTERY_THRESHOLD: u8 = 25;
pub const CRITICAL_BATTERY_THRESHOLD: u8 = 3;
pub const POWERSAVE_RELEASE_THRESHOLD: u8 = 26;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BatterySource {
    None,
    SafeProvider,
    AcpiAmlSearch,
    AcpiPresentNoPercent,
    VmSearch,
}

impl BatterySource {
    pub fn name(self) -> &'static str {
        match self {
            BatterySource::None => "suche Provider/VM/ACPI",
            BatterySource::SafeProvider => "sicherer Provider",
            BatterySource::AcpiAmlSearch => "ACPI/AML-Suche aktiv",
            BatterySource::AcpiPresentNoPercent => "ACPI erkannt, Prozent noch nicht auslesbar",
            BatterySource::VmSearch => "VM erkannt, Akkuwert-Suche aktiv",
        }
    }
}

#[derive(Clone, Copy)]
pub struct BatteryState {
    pub present: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub low: bool,
    pub power_save: bool,
    pub source: BatterySource,
}

impl BatteryState {
    pub const fn none() -> Self {
        Self { present: false, percent: None, charging: false, low: false, power_save: false, source: BatterySource::None }
    }
}

static LAST_PERCENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static POWER_SAVE: AtomicBool = AtomicBool::new(false);
static LOW_WARNED: AtomicBool = AtomicBool::new(false);
static CACHE_VALID: AtomicBool = AtomicBool::new(false);
static CACHE_PRESENT: AtomicBool = AtomicBool::new(false);
static CACHE_PERCENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static CACHE_CHARGING: AtomicBool = AtomicBool::new(false);
static CACHE_SOURCE: AtomicUsize = AtomicUsize::new(0);
static CACHE_TICK: AtomicUsize = AtomicUsize::new(0);
static OVERRIDE_PERCENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static OVERRIDE_REMAINING: AtomicUsize = AtomicUsize::new(0);
static CRITICAL_SHUTDOWN_ENABLED: AtomicBool = AtomicBool::new(true);
static POWER_SAVE_THRESHOLD_ENABLED: AtomicBool = AtomicBool::new(true);
static CRITICAL_SHUTDOWN_WARNED: AtomicBool = AtomicBool::new(false);
static CRITICAL_SHUTDOWN_PENDING: AtomicBool = AtomicBool::new(false);

fn parse_percent_from_bytes(buf: &[u8]) -> Option<(u8, bool)> {
    let mut percent: u32 = 0;
    let mut seen = false;
    let mut i = 0usize;
    while i < buf.len() {
        let b = buf[i];
        if b >= b'0' && b <= b'9' {
            seen = true;
            percent = percent.saturating_mul(10).saturating_add((b - b'0') as u32);
        } else if seen {
            break;
        }
        i += 1;
    }
    if !seen { return None; }
    let text = core::str::from_utf8(buf).unwrap_or("");
    let charging = text.contains("charging") || text.contains("laedt") || text.contains("lädt") || text.contains("+") || text.contains("AC");
    Some((percent.min(100) as u8, charging))
}

fn read_safe_provider() -> Option<(u8, bool)> {
    let mut buf = [0u8; 64];
    if let Ok(len) = crate::storage::read_file(BATTERY_STATUS_PATH, &mut buf) {
        return parse_percent_from_bytes(&buf[..len]);
    }
    None
}


fn qemu_fwcfg_select(selector: u16) {
    unsafe {
        let mut sel: Port<u16> = Port::new(0x510);
        sel.write(selector);
    }
}

fn qemu_fwcfg_read_u8() -> u8 {
    unsafe {
        let mut data: Port<u8> = Port::new(0x511);
        data.read()
    }
}

fn qemu_fwcfg_read_be_u16() -> u16 {
    let a = qemu_fwcfg_read_u8() as u16;
    let b = qemu_fwcfg_read_u8() as u16;
    (a << 8) | b
}

fn qemu_fwcfg_read_be_u32() -> u32 {
    let a = qemu_fwcfg_read_u8() as u32;
    let b = qemu_fwcfg_read_u8() as u32;
    let c = qemu_fwcfg_read_u8() as u32;
    let d = qemu_fwcfg_read_u8() as u32;
    (a << 24) | (b << 16) | (c << 8) | d
}

fn qemu_fwcfg_signature_ok() -> bool {
    qemu_fwcfg_select(0x0000);
    let mut sig = [0u8; 4];
    let mut i = 0usize;
    while i < 4 { sig[i] = qemu_fwcfg_read_u8(); i += 1; }
    &sig == b"QEMU"
}

fn read_qemu_fwcfg_battery() -> Option<(u8, bool)> {
    // QEMU kann Host-/Script-Werte crash-sicher ueber fw_cfg liefern:
    // -fw_cfg name=opt/org.kosmos/battery,string=74
    if !qemu_fwcfg_signature_ok() { return None; }
    qemu_fwcfg_select(0x0019); // FW_CFG_FILE_DIR
    let count = qemu_fwcfg_read_be_u32().min(64);
    let mut n = 0u32;
    while n < count {
        let size = qemu_fwcfg_read_be_u32();
        let selector = qemu_fwcfg_read_be_u16();
        let _reserved = qemu_fwcfg_read_be_u16();
        let mut name = [0u8; 56];
        let mut i = 0usize;
        while i < 56 { name[i] = qemu_fwcfg_read_u8(); i += 1; }
        let wanted = b"opt/org.kosmos/battery";
        let mut same = true;
        let mut j = 0usize;
        while j < wanted.len() {
            if name[j] != wanted[j] { same = false; break; }
            j += 1;
        }
        if same && (wanted.len() == name.len() || name[wanted.len()] == 0) {
            qemu_fwcfg_select(selector);
            let mut buf = [0u8; 64];
            let limit = (size as usize).min(buf.len());
            let mut k = 0usize;
            while k < limit { buf[k] = qemu_fwcfg_read_u8(); k += 1; }
            return parse_percent_from_bytes(&buf[..limit]);
        }
        n += 1;
    }
    None
}


fn source_to_usize(source: BatterySource) -> usize {
    match source {
        BatterySource::None => 0,
        BatterySource::SafeProvider => 1,
        BatterySource::AcpiAmlSearch => 2,
        BatterySource::AcpiPresentNoPercent => 3,
        BatterySource::VmSearch => 4,
    }
}

fn usize_to_source(v: usize) -> BatterySource {
    match v {
        1 => BatterySource::SafeProvider,
        2 => BatterySource::AcpiAmlSearch,
        3 => BatterySource::AcpiPresentNoPercent,
        4 => BatterySource::VmSearch,
        _ => BatterySource::None,
    }
}

fn store_cache(state: BatteryState) -> BatteryState {
    CACHE_PRESENT.store(state.present, Ordering::SeqCst);
    CACHE_CHARGING.store(state.charging, Ordering::SeqCst);
    CACHE_SOURCE.store(source_to_usize(state.source), Ordering::SeqCst);
    if let Some(p) = state.percent { CACHE_PERCENT.store(p as usize, Ordering::SeqCst); }
    else { CACHE_PERCENT.store(usize::MAX, Ordering::SeqCst); }
    CACHE_VALID.store(true, Ordering::SeqCst);
    state
}

fn load_cache() -> BatteryState {
    let raw = CACHE_PERCENT.load(Ordering::SeqCst);
    let percent = if raw <= 100 { Some(raw as u8) } else { None };
    let charging = CACHE_CHARGING.load(Ordering::SeqCst);
    let low = percent.map(|p| !charging && p < LOW_BATTERY_THRESHOLD).unwrap_or(false);
    BatteryState {
        present: CACHE_PRESENT.load(Ordering::SeqCst),
        percent,
        charging,
        low,
        power_save: power_save_active(),
        source: usize_to_source(CACHE_SOURCE.load(Ordering::SeqCst)),
    }
}


pub fn invalidate_cache() {
    CACHE_VALID.store(false, Ordering::SeqCst);
    CACHE_TICK.store(0, Ordering::SeqCst);
}

fn read_manual_override() -> Option<(u8, bool)> {
    let raw = OVERRIDE_PERCENT.load(Ordering::SeqCst);
    if raw > 100 { return None; }
    let remaining = OVERRIDE_REMAINING.load(Ordering::SeqCst);
    if remaining == 0 {
        OVERRIDE_PERCENT.store(usize::MAX, Ordering::SeqCst);
        invalidate_cache();
        return None;
    }
    OVERRIDE_REMAINING.fetch_sub(1, Ordering::SeqCst);
    Some((raw as u8, false))
}

pub fn set_manual_percent(percent: u8, duration_refreshes: usize) {
    OVERRIDE_PERCENT.store(percent.min(100) as usize, Ordering::SeqCst);
    OVERRIDE_REMAINING.store(duration_refreshes.max(1), Ordering::SeqCst);
    apply_power_rules(percent.min(100), false);
    invalidate_cache();
}

pub fn set_recognize_mode() {
    OVERRIDE_PERCENT.store(usize::MAX, Ordering::SeqCst);
    OVERRIDE_REMAINING.store(0, Ordering::SeqCst);
    invalidate_cache();
}

pub fn manual_override_active() -> bool {
    OVERRIDE_PERCENT.load(Ordering::SeqCst) <= 100 && OVERRIDE_REMAINING.load(Ordering::SeqCst) > 0
}

pub fn set_critical_shutdown_enabled(enabled: bool) {
    CRITICAL_SHUTDOWN_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        CRITICAL_SHUTDOWN_PENDING.store(false, Ordering::SeqCst);
        CRITICAL_SHUTDOWN_WARNED.store(false, Ordering::SeqCst);
    }
}

pub fn critical_shutdown_enabled() -> bool { CRITICAL_SHUTDOWN_ENABLED.load(Ordering::SeqCst) }
pub fn critical_shutdown_pending() -> bool { CRITICAL_SHUTDOWN_PENDING.load(Ordering::SeqCst) }

pub fn set_power_save_threshold_enabled(enabled: bool) {
    POWER_SAVE_THRESHOLD_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        POWER_SAVE.store(false, Ordering::SeqCst);
        LOW_WARNED.store(false, Ordering::SeqCst);
    }
}

pub fn power_save_threshold_enabled() -> bool { POWER_SAVE_THRESHOLD_ENABLED.load(Ordering::SeqCst) }

pub fn refresh_cached() -> BatteryState {
    let t = CACHE_TICK.fetch_add(1, Ordering::SeqCst);
    // GUI/taskbar path: reuse cache briefly so ACPI/VM probing cannot slow
    // mouse, keyboard or desktop drawing, but refresh often enough for the
    // taskbar percentage to visibly update. Explicit `battery` and `cores` call refresh().
    if CACHE_VALID.load(Ordering::SeqCst) && (t % 2) != 0 {
        return load_cache();
    }
    refresh()
}

pub fn refresh() -> BatteryState {
    if let Some((percent, charging)) = read_manual_override() {
        apply_power_rules(percent, charging);
        return store_cache(BatteryState {
            present: true,
            percent: Some(percent),
            charging,
            low: !charging && percent <= LOW_BATTERY_THRESHOLD,
            power_save: power_save_active(),
            source: BatterySource::SafeProvider,
        });
    }

    // Real/host battery values delivered by the VM launcher have priority over
    // the old battery.txt fallback so stale files cannot hide the current value.
    if let Some((percent, charging)) = read_qemu_fwcfg_battery() {
        apply_power_rules(percent, charging);
        return store_cache(BatteryState {
            present: true,
            percent: Some(percent),
            charging,
            low: !charging && percent <= LOW_BATTERY_THRESHOLD,
            power_save: power_save_active(),
            source: BatterySource::SafeProvider,
        });
    }

    if let Some((percent, charging)) = read_safe_provider() {
        apply_power_rules(percent, charging);
        return store_cache(BatteryState {
            present: true,
            percent: Some(percent),
            charging,
            low: !charging && percent <= LOW_BATTERY_THRESHOLD,
            power_save: power_save_active(),
            source: BatterySource::SafeProvider,
        });
    }

    // Echter ACPI-Batteriepfad wird hier zentral gekapselt.
    // In diesem sicheren Build wird nur eine ACPI-Präsenzmeldung übernommen.
    // Prozentwerte aus _BST/_BIF brauchen später AML/EC-Auswertung und dürfen
    // nicht durch rohes DSDT/FADT-Speicherlesen PAGE_FAULTs auslösen.
    let acpi = crate::acpi::battery_info();
    if acpi.battery_device_present {
        if let Some(percent) = acpi.percent {
            let charging = acpi.charging.unwrap_or(false);
            apply_power_rules(percent, charging);
            return store_cache(BatteryState { present: true, percent: Some(percent), charging, low: !charging && percent <= LOW_BATTERY_THRESHOLD, power_save: power_save_active(), source: BatterySource::AcpiAmlSearch });
        }
        // Batterie wurde gefunden, aber echter Prozentwert braucht noch _BST/_BIX/EC.
        // Wichtig: Erkennung bleibt aktiv, aber ohne Fake-Wert.
        return store_cache(BatteryState { present: true, percent: None, charging: false, low: false, power_save: power_save_active(), source: BatterySource::AcpiAmlSearch });
    }

    // In QEMU/VirtualBox/KVM wird die Suche sichtbar gehalten: dort gibt es
    // oft keinen echten emulierten Akku, aber KosmOS soll trotzdem anzeigen,
    // dass die Akku-Erkennung aktiv ist und weiter nach einem echten Wert sucht.
    match crate::cpuhandle::hypervisor_kind() {
        crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm | crate::cpuhandle::HypervisorKind::VirtualBox => {
            return store_cache(BatteryState { present: true, percent: None, charging: false, low: false, power_save: power_save_active(), source: BatterySource::VmSearch });
        }
        _ => {}
    }

    // Kein Prozentwert gefunden: Erkennung bleibt aktiv, aber ohne riskante Rohzugriffe.
    store_cache(BatteryState { power_save: power_save_active(), ..BatteryState::none() })
}

pub fn apply_power_rules(percent: u8, charging: bool) {
    LAST_PERCENT.store(percent as usize, Ordering::SeqCst);
    if POWER_SAVE_THRESHOLD_ENABLED.load(Ordering::SeqCst) && !charging && percent <= LOW_BATTERY_THRESHOLD {
        POWER_SAVE.store(true, Ordering::SeqCst);
        if !LOW_WARNED.swap(true, Ordering::SeqCst) {
            let _ = crate::cpuhandle::shutdown_multicore_now();
        }
    } else if !POWER_SAVE_THRESHOLD_ENABLED.load(Ordering::SeqCst) || charging || percent >= POWERSAVE_RELEASE_THRESHOLD {
        POWER_SAVE.store(false, Ordering::SeqCst);
        LOW_WARNED.store(false, Ordering::SeqCst);
    }

    if !charging && percent <= CRITICAL_BATTERY_THRESHOLD && CRITICAL_SHUTDOWN_ENABLED.load(Ordering::SeqCst) {
        CRITICAL_SHUTDOWN_PENDING.store(true, Ordering::SeqCst);
        CRITICAL_SHUTDOWN_WARNED.store(true, Ordering::SeqCst);
        // v7.55.3 safety behavior: warn loudly and prepare the one-minute
        // shutdown path. The actual delayed shutdown is guarded by the desktop
        // warning flow so this cannot raw-crash during battery probing.
    } else if charging || percent > CRITICAL_BATTERY_THRESHOLD {
        CRITICAL_SHUTDOWN_PENDING.store(false, Ordering::SeqCst);
        CRITICAL_SHUTDOWN_WARNED.store(false, Ordering::SeqCst);
    }
}

pub fn power_save_active() -> bool { POWER_SAVE.load(Ordering::SeqCst) }
pub fn low_warning_seen() -> bool { LOW_WARNED.load(Ordering::SeqCst) }

pub fn set_test_percent(percent: u8) -> Result<(), crate::storage::FsError> {
    let mut buf = [0u8; 8];
    let mut n = 0usize;
    let mut x = percent as u32;
    let mut tmp = [0u8; 3];
    let mut t = 0usize;
    if x == 0 { tmp[0] = b'0'; t = 1; }
    while x > 0 && t < tmp.len() { tmp[t] = b'0' + (x % 10) as u8; t += 1; x /= 10; }
    while t > 0 { t -= 1; buf[n] = tmp[t]; n += 1; }
    crate::storage::write_file(BATTERY_STATUS_PATH, &buf[..n])?;
    apply_power_rules(percent, false);
    Ok(())
}

pub fn should_skip_disk_image_install_question() -> bool {
    // QEMU/KVM uses the fast test path. VirtualBox and real
    // disks still use the real install image-copy + reboot path.
    matches!(crate::cpuhandle::hypervisor_kind(), crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm)
}

pub fn installer_status_line() -> &'static str {
    match crate::cpuhandle::hypervisor_kind() {
        crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm => "Setup: QEMU/Test mode detected. No image reboot; KosmFS is prepared directly for the test environment.",
        crate::cpuhandle::HypervisorKind::VirtualBox => "Setup: VirtualBox simulates a real disk. WARNING: the target disk will be erased, the image will be copied, then KosmOS will reboot.",
        _ => "Setup: real disk detected. WARNING: the selected disk will be erased, the image will be copied, then KosmOS will reboot.",
    }
}

pub fn installer_remove_usb_prompt() -> &'static str {
    "Please remove the installation USB drive and press Enter to continue setup."
}

pub fn installer_post_reboot_fs_line(install_usb_present: bool) -> &'static str {
    if install_usb_present { installer_remove_usb_prompt() }
    else { "Setup: creating the file system next to the copied image." }
}
