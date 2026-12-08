use core::sync::atomic::{AtomicU8, Ordering};

pub const SETTINGS_PATH: &str = "/SYSTEM/protecthardware.cfg";

const FLAG_CPU: u8 = 1 << 0;
const FLAG_RAM: u8 = 1 << 1;

static FLAGS: AtomicU8 = AtomicU8::new(0);

fn set_flag(flag: u8, enabled: bool) {
    if enabled {
        FLAGS.fetch_or(flag, Ordering::SeqCst);
    } else {
        FLAGS.fetch_and(!flag, Ordering::SeqCst);
    }
}

pub fn cpu_enabled() -> bool {
    FLAGS.load(Ordering::SeqCst) & FLAG_CPU != 0
}

pub fn ram_enabled() -> bool {
    FLAGS.load(Ordering::SeqCst) & FLAG_RAM != 0
}

pub fn set_cpu(enabled: bool) {
    set_flag(FLAG_CPU, enabled);
}

pub fn set_ram(enabled: bool) {
    set_flag(FLAG_RAM, enabled);
}

pub fn toggle_cpu() -> bool {
    let next = !cpu_enabled();
    set_cpu(next);
    next
}

pub fn toggle_ram() -> bool {
    let next = !ram_enabled();
    set_ram(next);
    next
}

pub fn allow_editor() -> bool {
    !ram_enabled()
}

pub fn allow_scripts() -> bool {
    !ram_enabled()
}
