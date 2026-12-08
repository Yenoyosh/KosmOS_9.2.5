#![allow(dead_code)]

// Mini-AML v1 fuer KosmOS v7.55.1.
// Ziel: crash-sicher Batterie-Hinweise finden und sehr einfache konstante
// Werte erkennen. Das ist noch kein vollstaendiger AML-Interpreter, aber der
// Code ist bewusst getrennt, damit batteryhandle.rs spaeter echte _BST/_BIX
// Auswertung bekommen kann.

#[derive(Clone, Copy)]
pub struct AmlBatteryResult {
    pub battery_device: bool,
    pub bst_method: bool,
    pub bif_method: bool,
    pub bix_method: bool,
    pub percent: Option<u8>,
    pub charging: Option<bool>,
}

impl AmlBatteryResult {
    pub const fn none() -> Self {
        Self { battery_device: false, bst_method: false, bif_method: false, bix_method: false, percent: None, charging: None }
    }
}

fn scan(mem: &[u8], pat: &[u8]) -> bool {
    if pat.is_empty() || mem.len() < pat.len() { return false; }
    let mut i = 0usize;
    while i + pat.len() <= mem.len() {
        let mut ok = true;
        let mut j = 0usize;
        while j < pat.len() {
            if mem[i + j] != pat[j] { ok = false; break; }
            j += 1;
        }
        if ok { return true; }
        i += 1;
    }
    false
}

// Versucht einfache Zahlen aus einem Text-/Debug-Provider herauszulesen.
// Das hilft fuer VM-/Providerpfade und ist safe, weil nur ein Slice gelesen wird.
pub fn parse_percent_provider(mem: &[u8]) -> Option<(u8, bool)> {
    let mut percent: u32 = 0;
    let mut seen = false;
    let mut i = 0usize;
    while i < mem.len() {
        let b = mem[i];
        if b >= b'0' && b <= b'9' {
            seen = true;
            percent = percent.saturating_mul(10).saturating_add((b - b'0') as u32);
        } else if seen {
            break;
        }
        i += 1;
    }
    if !seen { return None; }
    let text = core::str::from_utf8(mem).unwrap_or("");
    let charging = text.contains("charging") || text.contains("laedt") || text.contains("lädt") || text.contains("AC") || text.contains("+");
    Some((percent.min(100) as u8, charging))
}

// Analysiert bereits sicher bereitgestellte AML-Bytes. Diese Funktion mappt
// nichts selbst und kann deshalb keinen PAGE_FAULT durch fremde Tabellen ausloesen.
pub fn analyze_aml_bytes(bytes: &[u8]) -> AmlBatteryResult {
    let mut r = AmlBatteryResult::none();
    r.battery_device = scan(bytes, b"PNP0C0A") || scan(bytes, b"BAT0") || scan(bytes, b"BAT1");
    r.bst_method = scan(bytes, b"_BST");
    r.bif_method = scan(bytes, b"_BIF");
    r.bix_method = scan(bytes, b"_BIX");
    r
}
