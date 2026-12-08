use alloc::vec::Vec;
use core::cmp::min;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use x86_64::instructions::port::Port;
use crate::sync::{Locked, LockedGuard};
use sha2::{Digest,Sha256};

const SECTOR_SIZE: usize = 512;
pub const CONFIGURED_STORAGE_BYTES: u64 = 800 * 1024 * 1024;
const HEADER_SECTORS: u32 = 172; // 16 + 640 * 137 bytes, rounded to sectors
const V8_HEADER_SECTORS: u32 = 40;
const V8_MAX_ENTRIES: usize = 128;
const BOOT_RESERVED_ENTRIES: usize = 16;
pub const MAX_USER_FILE_BYTES: usize = 5 * 1024 * 1024;
const LEGACY_HEADER_SECTORS: u32 = 8;
const LEGACY_PATH_LEN: usize = 48;
const LEGACY_MAX_ENTRIES: usize = 64;
pub const MAX_ENTRIES: usize = 640;
pub const PATH_LEN: usize = 128;
const MAGIC: &[u8; 8] = b"KOSMFSV7";
const MAGIC_V8: &[u8; 8] = b"KOSMFSV8";
const MAGIC_V9: &[u8; 8] = b"KOSMFSV9";
// Keep the installed KosmFS base fixed. No full-image web staging.
const BIOS_STICK_COPY_SECTORS: u32 = 128 * 1024;
pub const BOOT_PAYLOAD_MAX_SECTORS: u32 = 130_999;
const STORAGE_LBA_BASE: u32 = 550_912;
const ATA_TIMEOUT: usize = 1_200_000;
const RAM_FALLBACK_SECTORS: usize = 4096; // 2 MiB volatile fallback FS when no IDE/AHCI disk is visible.

const ENTRY_KIND_DIR: u8 = 1;
const ENTRY_KIND_FILE: u8 = 2;

const ATA_PRIMARY_IO_BASE: u16 = 0x1F0;
const ATA_PRIMARY_ALT_STATUS: u16 = 0x3F6;
const ATA_SECONDARY_IO_BASE: u16 = 0x170;
const ATA_SECONDARY_ALT_STATUS: u16 = 0x376;
const ATA_DRIVE_MASTER: u8 = 0xE0;
const ATA_DRIVE_SLAVE: u8 = 0xF0;
static ACTIVE_ATA_DRIVE: AtomicU8 = AtomicU8::new(0);
static RAM_FALLBACK_ACTIVE: AtomicBool = AtomicBool::new(false);
// v76: AHCI is used only after a real same-sector write+read verification on
// STORAGE_LBA_BASE. This is the non-fake path for FUTRO-style AHCI-only SSDs:
// no RAM-FS success is reported as install success, but verified AHCI writes are
// allowed once the controller proves it can round-trip one sector safely.
static AHCI_FS_WRITE_UNLOCKED: AtomicBool = AtomicBool::new(false);
static mut RAM_FALLBACK_DISK: [[u8; SECTOR_SIZE]; RAM_FALLBACK_SECTORS] = [[0; SECTOR_SIZE]; RAM_FALLBACK_SECTORS];
const ATA_CMD_READ: u8 = 0x20;
const ATA_CMD_WRITE: u8 = 0x30;
const ATA_CMD_IDENTIFY: u8 = 0xEC;
const ATA_CMD_FLUSH: u8 = 0xE7;

const BIOS_MARKER_OFFSET: usize = 432;
const BIOS_MARKER_LEN: usize = 8;
const BIOS_USB_MARKER: &[u8; BIOS_MARKER_LEN] = b"KOSUSB72";
const BIOS_MAIN_MARKER: &[u8; BIOS_MARKER_LEN] = b"KOSMD82\0";
const UEFI_USB_MARKER: &[u8; BIOS_MARKER_LEN] = b"KOSUSB82";
const UEFI_MAIN_MARKER: &[u8; BIOS_MARKER_LEN] = b"KOSHD82!";
// Six bytes immediately before the MBR partition table are reserved for an
// image-version tag. Layout: u32 LE version code + ASCII "K7" (legacy) / "K8" (v8) magic.
// Version code packs major/minor/patch as 8/8/16 bits, so numeric comparison
// safely distinguishes newer installer images without touching KosmFS.
// The installer records the actual boot payload length in the MBR.
// Strictly reject images without this marker, rather than silently copying 64 MiB.
const BIOS_BOOT_LENGTH_MAGIC_OFFSET: usize = 416;
const BIOS_BOOT_LENGTH_OFFSET: usize = 420;
const BIOS_BOOT_LENGTH_MAGIC: &[u8; 4] = b"K64B";
const BIOS_VERSION_OFFSET: usize = 440;
const BIOS_VERSION_MAGIC_OFFSET: usize = 444;
const BIOS_VERSION_MAGIC: &[u8; 2] = b"K7";
const UEFI_VERSION_MAGIC: &[u8; 2] = b"K8";
fn is_installer_usb_marker(marker: &[u8]) -> bool {
    marker == BIOS_USB_MARKER || marker == UEFI_USB_MARKER
}
fn is_installed_main_marker(marker: &[u8]) -> bool {
    marker == BIOS_MAIN_MARKER || marker == b"KOSHD72!" || marker == UEFI_MAIN_MARKER
}
const BIOS_CURRENT_VERSION_CODE: u32 = crate::version::IMAGE_TAG;
const MAX_FS_SECTORS: u32 = (CONFIGURED_STORAGE_BYTES / SECTOR_SIZE as u64) as u32;
const AHCI_WRITE_PROBE_LBA: u32 = STORAGE_LBA_BASE + HEADER_SECTORS + 64;
const ATA_WRITE_PROBE_LBA: u32 = STORAGE_LBA_BASE + HEADER_SECTORS + 128;

const ATA_STATUS_ERR: u8 = 0x01;
const ATA_STATUS_DRQ: u8 = 0x08;
const ATA_STATUS_DF: u8 = 0x20;
const ATA_STATUS_RDY: u8 = 0x40;
const ATA_STATUS_BSY: u8 = 0x80;


#[derive(Clone, Copy)]
struct PciMassStorageInfo {
    found_ide: bool,
    found_ahci: bool,
    ahci_bus: u8,
    ahci_slot: u8,
    ahci_func: u8,
    ahci_bar5: u32,
}

fn pci_config_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}

fn pci_mass_storage_info() -> PciMassStorageInfo {
    let mut info = PciMassStorageInfo { found_ide: false, found_ahci: false, ahci_bus: 0, ahci_slot: 0, ahci_func: 0, ahci_bar5: 0 };
    let mut bus = 0u16;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_config_read_u32(bus as u8, slot, func, 0x00);
                if id != 0xFFFF_FFFF {
                    let class_reg = pci_config_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((class_reg >> 24) & 0xFF) as u8;
                    let subclass = ((class_reg >> 16) & 0xFF) as u8;
                    let prog_if = ((class_reg >> 8) & 0xFF) as u8;
                    if class == 0x01 && subclass == 0x01 { info.found_ide = true; }
                    if class == 0x01 && subclass == 0x06 && prog_if == 0x01 && !info.found_ahci {
                        info.found_ahci = true;
                        info.ahci_bus = bus as u8;
                        info.ahci_slot = slot;
                        info.ahci_func = func;
                        info.ahci_bar5 = pci_config_read_u32(bus as u8, slot, func, 0x24) & 0xFFFF_FFF0;
                    }
                }
                // If this is not a multi-function device, skip func 1..7.
                if func == 0 {
                    let header = ((pci_config_read_u32(bus as u8, slot, func, 0x0C) >> 16) & 0xFF) as u8;
                    if (header & 0x80) == 0 { break; }
                }
                func += 1;
            }
            slot += 1;
        }
        bus += 1;
    }
    info
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    NoDisk,
    Io,
    InvalidName,
    NotFound,
    NoSpace,
    BufferTooSmall,
    AlreadyExists,
    NotDirectory,
    IsDirectory,
}

fn ensure_storage_alive() {
    if !crate::shell::storage_alive() {
        crate::shell::kernel_fault_bluescreen("STORAGE_DRIVER_DEAD");
    }
}

#[derive(Clone, Copy)]
pub struct NodeMeta {
    pub name: [u8; PATH_LEN],
    pub len: u32,
    pub is_dir: bool,
}

#[derive(Clone, Copy)]
pub struct FileMeta {
    pub start_sector: u32,
    pub len: u32,
}

#[derive(Clone, Copy)]
struct Entry {
    path: [u8; PATH_LEN],
    kind: u8,
    start_sector: u32,
    len: u32,
}

impl Entry {
    const EMPTY: Self = Self {
        path: [0; PATH_LEN],
        kind: 0,
        start_sector: 0,
        len: 0,
    };

    fn is_empty(&self) -> bool {
        self.path[0] == 0 || self.kind == 0
    }

    fn is_dir(&self) -> bool {
        self.kind == ENTRY_KIND_DIR
    }

    fn is_file(&self) -> bool {
        self.kind == ENTRY_KIND_FILE
    }
}

struct Header {
    entry_count: u16,
    entries: [Entry; MAX_ENTRIES],
    legacy: bool,
    v8: bool,
}

impl Header {
    const EMPTY: Self = Self {
        entry_count: 0,
        entries: [Entry::EMPTY; MAX_ENTRIES],
        legacy: false,
        v8: false,
    };
}

// v7.80.095: Header is 17,552 bytes (128 * 137 + alignment).
// Keep BOTH read and copy-on-write headers in static storage, not on the small
// BIOS/UEFI kernel stack. Holding a guard makes the borrow and serialisation
// explicit. Callers must drop the guard before calling read_header() again.
static FS_HEADER: Locked<Header> = Locked::new(Header::EMPTY);
static FS_WORK_HEADER: Locked<Header> = Locked::new(Header::EMPTY);
// A separate immutable committed snapshot avoids repeated SSD directory reads.
// A failed metadata write invalidates it; the work header never aliases it.
static FS_CACHE: Locked<Header> = Locked::new(Header::EMPTY);
static FS_REVISION:core::sync::atomic::AtomicU64=core::sync::atomic::AtomicU64::new(1);
pub fn revision()->u64{FS_REVISION.load(Ordering::Acquire)}
static FS_CACHE_VALID: AtomicBool = AtomicBool::new(false);
static FS_CACHE_KEY: AtomicU8 = AtomicU8::new(0);
static EMPTY_HEADER: Header = Header::EMPTY;
fn fs_cache_key()->u8 { ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) | ((RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) as u8)<<4) | ((crate::ahci::is_active() as u8)<<5) }
fn capacity(h:&Header)->usize { if h.legacy { LEGACY_MAX_ENTRIES } else if h.v8 { V8_MAX_ENTRIES } else { MAX_ENTRIES } }
fn header_sectors(h:&Header)->u32 { if h.legacy { LEGACY_HEADER_SECTORS } else if h.v8 { V8_HEADER_SECTORS } else { HEADER_SECTORS } }
fn boot_path(p:&str)->bool { matches!(p,"/SYSTEM/64/yo.shi"|"/SYSTEM/64/ich.bin"|"/SYSTEM/64/hoch.elf"|"/SYSTEM/64/ich.bin.header"|"/SYSTEM/64/hoch.elf.header") }
fn fs_limit()->u32 { if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) {RAM_FALLBACK_SECTORS as u32} else {MAX_FS_SECTORS} }
fn file_limit(path:&str)->usize { if path=="/SYSTEM/64/hoch.elf" || path=="/SYSTEM/64/hoch.elf.new" { 64*1024*1024 } else { MAX_USER_FILE_BYTES } }


fn working_header(source: &Header) -> LockedGuard<'static, Header> {
    let mut target = FS_WORK_HEADER.lock();
    target.entry_count = source.entry_count;
    target.legacy = source.legacy;
    target.v8 = source.v8;
    target.entries.copy_from_slice(&source.entries);
    target
}
struct MetaReader { buf:[u8;SECTOR_SIZE], sector:u32, offset:usize }
impl MetaReader {
    fn new()->Result<Self,FsError>{let mut v=Self{buf:[0;SECTOR_SIZE],sector:0,offset:0};read_sector(0,&mut v.buf)?;Ok(v)}
    fn take(&mut self,out:&mut [u8])->Result<(),FsError>{
        let mut done=0usize;
        while done<out.len(){
            if self.offset==SECTOR_SIZE{self.sector+=1;read_sector(self.sector,&mut self.buf)?;self.offset=0;}
            let n=core::cmp::min(out.len()-done,SECTOR_SIZE-self.offset);
            out[done..done+n].copy_from_slice(&self.buf[self.offset..self.offset+n]);
            self.offset+=n;done+=n;
        }
        Ok(())
    }
}
struct MetaWriter {buf:[u8;SECTOR_SIZE],sector:u32,offset:usize}
impl MetaWriter {
    fn new()->Self{Self{buf:[0;SECTOR_SIZE],sector:0,offset:0}}
    fn push(&mut self,input:&[u8])->Result<(),FsError>{
        let mut done=0usize;
        while done<input.len(){
            if self.offset==SECTOR_SIZE{self.flush_sector()?;self.sector+=1;self.buf.fill(0);self.offset=0;}
            let n=core::cmp::min(input.len()-done,SECTOR_SIZE-self.offset);
            self.buf[self.offset..self.offset+n].copy_from_slice(&input[done..done+n]);
            self.offset+=n;done+=n;
        }
        Ok(())
    }
    fn flush_sector(&self)->Result<(),FsError>{let mut old=[0u8;SECTOR_SIZE];if read_sector(self.sector,&mut old).is_ok()&&old==self.buf{return Ok(());}write_sector(self.sector,&self.buf)}
    fn finish(mut self,limit:u32)->Result<(),FsError>{
        // write the partially filled last sector and the padding sectors
        while self.sector<limit {
            self.flush_sector()?;
            self.sector+=1;self.buf.fill(0);
        }
        Ok(())
    }
}




pub fn active_drive_index() -> usize {
    ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) as usize
}

pub fn drive_letter(index: usize) -> &'static str {
    match index {
        0 => "C:",
        1 => "D:",
        2 => "E:",
        3 => "F:",
        _ => "?:",
    }
}

pub fn drive_name(index: usize) -> &'static str {
    match crate::cpuhandle::hypervisor_kind() {
        crate::cpuhandle::HypervisorKind::Qemu | crate::cpuhandle::HypervisorKind::Kvm => match index {
            0 => "C: QEMU primary master",
            1 => "D: QEMU primary slave",
            2 => "E: QEMU secondary master",
            3 => "F: QEMU secondary slave",
            _ => "?: Unbekanntes Laufwerk",
        },
        crate::cpuhandle::HypervisorKind::VirtualBox => match index {
            0 => "C: VirtualBox primary master",
            1 => "D: VirtualBox primary slave",
            2 => "E: VirtualBox secondary master",
            3 => "F: VirtualBox secondary slave",
            _ => "?: Unbekanntes Laufwerk",
        },
        _ => match index {
            0 => "C: primary master",
            1 => "D: primary slave",
            2 => "E: secondary master",
            3 => "F: secondary slave",
            _ => "?: Unbekanntes Laufwerk",
        },
    }
}

pub fn drive_index_from_token(token: &str) -> Option<usize> {
    let mut t = token.trim();
    if t.ends_with(':') {
        t = &t[..t.len().saturating_sub(1)];
    }
    if t.eq_ignore_ascii_case("C") { return Some(0); }
    if t.eq_ignore_ascii_case("D") { return Some(1); }
    if t.eq_ignore_ascii_case("E") { return Some(2); }
    if t.eq_ignore_ascii_case("F") { return Some(3); }
    t.parse::<usize>().ok()
}

pub fn active_drive_name() -> &'static str {
    drive_name(active_drive_index())
}

pub fn drive_present(index: usize) -> bool {
    if index > 3 { return false; }
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) {
        return index == 0;
    }
    if ata_drive_present_raw(index) { return true; }
    index == 0 && crate::ahci::is_active()
}

fn ata_drive_present_raw(index: usize) -> bool {
    if index > 3 { return false; }

    // Real hardware rule: do not require a KosmFS/FAT/MBR marker for presence.
    // A disk is present when the IDE channel/device decodes commands. Some thin
    // clients and SATA legacy BIOSes fail IDENTIFY but still allow sector I/O;
    // others report ERR/DF after IDENTIFY while still proving that a device exists.
    if ata_identify_drive_raw(index as u8) {
        return true;
    }

    if ata_device_decodes_raw(index as u8) {
        return true;
    }

    let old = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(index as u8, Ordering::SeqCst);
    let mut buf = [0u8; SECTOR_SIZE];
    let ok = read_sector_ata(0, &mut buf).is_ok();
    ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
    ok
}

fn ata_device_decodes_raw(index: u8) -> bool {
    if index > 3 { return false; }
    let old = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(index, Ordering::SeqCst);

    let select = if (index & 1) == 0 { ATA_DRIVE_MASTER } else { ATA_DRIVE_SLAVE };
    outb(ata_io_base() + 6, select);
    ata_400ns_delay();

    // Read status a few times after select. 0xFF is a floating bus, 0x00 is no
    // selected device on many controllers. Any stable non-floating status means
    // the port/device exists even when IDENTIFY is rejected.
    let mut seen = false;
    let mut i = 0usize;
    while i < 64 {
        let st = inb(ata_io_base() + 7);
        if st != 0xFF && st != 0x00 {
            seen = true;
            break;
        }
        ata_400ns_delay();
        i += 1;
    }

    ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
    seen
}

fn ata_identify_drive_raw(index: u8) -> bool {
    if index > 3 { return false; }
    let old = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(index, Ordering::SeqCst);

    // Real hardware fix: after switching master/slave, give the bus enough
    // settling time and inspect the signature registers. Some SATA legacy BIOSes
    // return transient 0/0xFF or leave an ATAPI signature during the first polls.
    let select = if (index & 1) == 0 { ATA_DRIVE_MASTER } else { ATA_DRIVE_SLAVE };
    outb(ata_io_base() + 6, select);
    ata_400ns_delay();
    let _ = poll_not_busy();

    outb(ata_io_base() + 2, 0);
    outb(ata_io_base() + 3, 0);
    outb(ata_io_base() + 4, 0);
    outb(ata_io_base() + 5, 0);
    outb(ata_io_base() + 7, ATA_CMD_IDENTIFY);
    ata_400ns_delay();

    let mut status = inb(ata_io_base() + 7);
    if status == 0 || status == 0xFF {
        ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
        return false;
    }

    let mut i = 0usize;
    while i < ATA_TIMEOUT {
        status = inb(ata_io_base() + 7);
        if status == 0xFF || status == 0 {
            ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
            return false;
        }
        if (status & ATA_STATUS_BSY) == 0 {
            if (status & ATA_STATUS_DRQ) != 0 {
                let mut nonzero = false;
                let mut j = 0usize;
                while j < 256 {
                    let word = inw(ata_io_base());
                    if word != 0 && word != 0xFFFF { nonzero = true; }
                    j += 1;
                }
                ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
                return nonzero;
            }
            if (status & (ATA_STATUS_ERR | ATA_STATUS_DF)) != 0 {
                // ATAPI/SATA packet devices set signature bytes after IDENTIFY.
                // They are real devices, but not usable by this PIO disk path.
                ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
                return false;
            }
        }
        i += 1;
    }

    ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
    false
}

pub fn using_ram_fallback() -> bool {
    RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst)
}

/// Force a volatile RAM filesystem for hardware fallback. Used when the real
/// installer copy cannot run because BIOS/IDE disks are not visible yet.
pub fn force_ram_fallback_empty() -> Result<(), FsError> {
    RAM_FALLBACK_ACTIVE.store(true, Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(0, Ordering::SeqCst);
    write_header(&EMPTY_HEADER)
}

pub fn select_install_drive(index: usize) -> Result<(), FsError> {
    if index > 3 { return Err(FsError::NotFound); }
    if !drive_present(index) { return Err(FsError::NoDisk); }
    ACTIVE_ATA_DRIVE.store(index as u8, Ordering::SeqCst);
    Ok(())
}


/// Copy raw sectors from the installer/source drive to the selected target drive.
/// This is intentionally destructive for the target and is used only by setup.rs
/// after the user picked a real disk/VirtualBox disk.
pub fn installer_source_drive_present() -> bool {
    find_bios_installer_source_drive().is_some() || crate::usb_hid::installer_source_marker_present()
}

fn ahci_marker_is(expected: &[u8; BIOS_MARKER_LEN]) -> bool {
    if !crate::ahci::is_active() { return false; }
    let mut sector = [0u8; SECTOR_SIZE];
    crate::ahci::read_sector_stable(0, &mut sector)
        && sector[510] == 0x55
        && sector[511] == 0xAA
        && &sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN] == expected
}

pub(crate) fn uefi_main_marker_on_ahci() -> bool { ahci_marker_is(UEFI_MAIN_MARKER) }

pub fn bios_main_disk_image_ready() -> bool {
    // FUTRO first: avoid spending the first installer step on legacy IDE probes
    // when the internal SSD is known to be AHCI-only. The legacy scan remains a
    // fallback for VirtualBox and older PCs.
    ahci_marker_is(BIOS_MAIN_MARKER) || ahci_marker_is(b"KOSHD72!") || ahci_marker_is(UEFI_MAIN_MARKER)
        || find_bios_installed_drive().is_some()
}

pub fn current_image_version_code() -> u32 { BIOS_CURRENT_VERSION_CODE }

fn image_version_code_from_sector(sector: &[u8; SECTOR_SIZE]) -> Option<u32> {
    if &sector[428..432]==b"FBP1" {return None;}
    if sector[510] != 0x55 || sector[511] != 0xAA { return None; }
    if &sector[BIOS_VERSION_MAGIC_OFFSET..BIOS_VERSION_MAGIC_OFFSET + 2] != BIOS_VERSION_MAGIC
        && &sector[BIOS_VERSION_MAGIC_OFFSET..BIOS_VERSION_MAGIC_OFFSET + 2] != UEFI_VERSION_MAGIC { return None; }
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&sector[BIOS_VERSION_OFFSET..BIOS_VERSION_OFFSET + 4]);
    Some(u32::from_le_bytes(bytes))
}

pub fn main_disk_image_version_code() -> Option<u32> {
    // Prefer the FUTRO AHCI SSD; fall back to an installed BIOS/ATA disk.
    if crate::ahci::is_active() {
        let mut sector = [0u8; SECTOR_SIZE];
        if crate::ahci::read_sector_stable(0, &mut sector)
            && is_installed_main_marker(&sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN])
        {
            return image_version_code_from_sector(&sector);
        }
    }
    if let Some(index) = find_bios_installed_drive() {
        let mut sector = [0u8; SECTOR_SIZE];
        if raw_read_sector_stable_from_drive(index, 0, &mut sector).is_ok() {
            return image_version_code_from_sector(&sector);
        }
    }
    None
}
pub fn bios_install_drive_report() {
    crate::console::write_fmt(format_args!("BIOS/ATA disk probe:
"));
    let mut i = 0u8;
    while i < 4 {
        let present = ata_drive_present_raw(i as usize);
        let marker = bios_marker_on_drive(i);
        let marker_text = match marker {
            Some(m) if is_installer_usb_marker(&m) => "KOSUSB/stick",
            Some(m) if is_installed_main_marker(&m) => "KOSHD/main",
            Some(_) => "other MBR",
            None => "no marker",
        };
        crate::console::write_fmt(format_args!("  {} {} present={} marker={}
", drive_letter(i as usize), drive_name(i as usize), present, marker_text));
        i += 1;
    }
    let pci = pci_mass_storage_info();
    if pci.found_ahci {
        crate::console::write_fmt(format_args!("PCI SATA/AHCI detected: bus {} slot {} func {} BAR5={:#x}\n", pci.ahci_bus, pci.ahci_slot, pci.ahci_func, pci.ahci_bar5));
    } else {
        crate::console::write_fmt(format_args!("PCI SATA/AHCI NOT detected by storage scan.\n"));
    }
    crate::ahci::debug_scan_pci_storage();
    crate::ahci::status_report();
    crate::usb_hid::diagnostic_report();
    crate::console::write_fmt(format_args!("Native USB installer marker: {}\n", crate::usb_hid::installer_source_marker_present()));
}
pub fn futro_safe_diagnostic_report() {
    crate::console::write_fmt(format_args!("\n=== FUTRO S900 SAFE HARDWARE DIAG ===\n"));
    let map = crate::paging::info();
    crate::console::write_fmt(format_args!(
        "paging: initialized={} phys_offset_map={} cr3={:#x}\n",
        map.initialized, map.safe_mapping_ready, map.cr3
    ));
    let pci = pci_mass_storage_info();
    crate::console::write_fmt(format_args!(
        "pci storage summary: IDE={} AHCI={} AHCI={}:{}.{} BAR5={:#x}\n",
        pci.found_ide, pci.found_ahci, pci.ahci_bus, pci.ahci_slot, pci.ahci_func, pci.ahci_bar5
    ));
    bios_install_drive_report();
    crate::usb_hid::diagnostic_report();
    crate::console::write_fmt(format_args!("shutdown mode: mapped and validated ACPI S5, safe halt fallback.\n"));
    crate::console::write_fmt(format_args!("install mode: native OHCI or BIOS-visible USB source + verified AHCI target, ATA fallback.\n"));
    crate::console::write_fmt(format_args!("=== END FUTRO DIAG ===\n"));
}





/// UEFI file installer uses AHCI explicitly. Never fall back to an ATA disk
/// chosen for the legacy BIOS path, and do not mark installed until both the
/// boot payload AND the filesystem have passed verification.
pub(crate) fn uefi_file_installer_prepare_kosmfs(preserve: bool) -> Result<(), FsError> {
    ensure_storage_alive();
    if !crate::ahci::is_active() || !unlock_ahci_after_verified_same_sector_probe() {
        return Err(FsError::NoDisk);
    }
    RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
    if preserve {
        // A damaged filesystem must not be silently reset on an upgrade.
        read_header()?;
        verify_header_roundtrip()?;
        Ok(())
    } else {
        erase_old_filesystem_and_write_empty(true)?;
        verify_header_roundtrip()?;
        Ok(())
    }
}

pub(crate) fn uefi_file_installer_unlock_ahci() -> bool {
    unlock_ahci_after_verified_same_sector_probe()
}

fn unlock_ahci_after_verified_same_sector_probe() -> bool {
    if AHCI_FS_WRITE_UNLOCKED.load(Ordering::SeqCst) { return true; }
    if !crate::ahci::is_active() { return false; }

    let capacity_probe = STORAGE_LBA_BASE.saturating_add(MAX_FS_SECTORS).saturating_sub(1);
    let mut capacity_sector = [0u8; SECTOR_SIZE];
    if !crate::ahci::read_sector_stable(u64::from(capacity_probe), &mut capacity_sector) {
        crate::console::write_fmt(format_args!(
            "AHCI safety gate failed: target is smaller than the configured image + KosmFS area (probe LBA {}).\n",
            capacity_probe
        ));
        return false;
    }
    crate::console::write_fmt(format_args!("AHCI safety gate: capacity OK; same-sector write + flush + double verify at LBA {}...\n", AHCI_WRITE_PROBE_LBA));
    if crate::ahci::verify_write_path(u64::from(AHCI_WRITE_PROBE_LBA)) {
        AHCI_FS_WRITE_UNLOCKED.store(true, Ordering::SeqCst);
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        crate::console::write_fmt(format_args!("AHCI safety gate passed; verified SSD writes enabled.\n"));
        true
    } else {
        AHCI_FS_WRITE_UNLOCKED.store(false, Ordering::SeqCst);
        crate::console::write_fmt(format_args!("AHCI safety gate failed; SSD writes remain blocked.\n"));
        false
    }
}


/// Destructively remove the previous KosmFS metadata and all file sectors that
/// are still referenced by its old header, then create a verified empty KosmFS.
/// The raw 64 MiB boot image is outside this offset filesystem and is untouched
/// by this function; image replacement is performed by the installer copy first.
fn erase_old_filesystem_and_write_empty(show_progress: bool) -> Result<(), FsError> {
    // Clean format drops directory references. Do not wipe every former data
    // sector (SSD wear and unnecessary boot delay); this is NOT secure erase.
    FS_CACHE_VALID.store(false,Ordering::Release);
    write_header(&EMPTY_HEADER)?;
    verify_header_roundtrip()?;
    if show_progress {
        crate::console::write_fmt(format_args!("Previous KosmFS directory reset; fresh V9 KosmFS verified.\n"));
    }
    Ok(())
}

/// Explicit destructive action, called only after typing the full confirmation
/// in the shell. No auto-erase during UEFI handoff or when disk identity is unknown.
pub fn erase_installed_kosmfs_confirmed() -> Result<(), FsError> {
    ensure_storage_alive();
    if !bios_main_disk_image_ready() { return Err(FsError::NoDisk); }
    if crate::ahci::is_active() {
        if !unlock_ahci_after_verified_same_sector_probe() { return Err(FsError::NoDisk); }
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
    } else {
        let target = find_bios_installed_drive().ok_or(FsError::NoDisk)?;
        ACTIVE_ATA_DRIVE.store(target, Ordering::SeqCst);
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
    }
    erase_old_filesystem_and_write_empty(true)
}

/// Fresh-install variant: never preserves an old KosmFS. It is used only after
/// a verified installer image copy from a KOSUSB source.
pub fn prepare_main_disk_filesystem_fresh_with_progress() -> Result<(), FsError> {
    ensure_storage_alive();
    crate::console::write_fmt(format_args!("Preparing a completely fresh KosmFS on the main disk...\n"));

    if crate::ahci::is_active() {
        if !unlock_ahci_after_verified_same_sector_probe() {
            return Err(FsError::NoDisk);
        }
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        erase_old_filesystem_and_write_empty(true)?;
        mark_ahci_main_disk()?;
        return Ok(());
    }

    let mut target = find_bios_installed_drive();
    if target.is_none() {
        let mut i = 0u8;
        while i < 4 {
            if ata_drive_present_raw(i as usize)
                && !matches!(bios_marker_on_drive(i), Some(m) if is_installer_usb_marker(&m))
                && ata_drive_writable_probe(i)
            {
                target = Some(i);
                break;
            }
            i += 1;
        }
    }
    let target = target.ok_or(FsError::NoDisk)?;
    RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(target, Ordering::SeqCst);
    erase_old_filesystem_and_write_empty(true)?;
    mark_bios_main_disk(target)?;
    Ok(())
}

/// Try to put a fresh KosmFS control area on the best visible main disk.
///
/// This follows the installer rule used on real hardware: scan C:, D:, E:, F:,
/// skip a detected KOSUSB installer stick, prefer an already-marked KOSHD main
/// disk, otherwise use the first non-USB ATA disk. The filesystem header lives
/// at STORAGE_LBA_BASE, so this does not overwrite the boot sector/MBR marker.
pub fn prepare_main_disk_filesystem_with_progress() -> Result<(), FsError> {
    ensure_storage_alive();
    crate::console::write_fmt(format_args!("Preparing KosmFS on main disk...\n"));
    bios_install_drive_report();

    let mut target: Option<u8> = find_bios_installed_drive();
    if target.is_none() {
        let mut i = 0u8;
        while i < 4 {
            if ata_drive_present_raw(i as usize) {
                let marker = bios_marker_on_drive(i);
                if marker.map(|m| !is_installer_usb_marker(&m)).unwrap_or(true) {
                    if ata_drive_writable_probe(i) {
                        target = Some(i);
                        break;
                    } else {
                        crate::console::write_fmt(format_args!("Skipping {} for KosmFS: present but write probe failed.\n", drive_letter(i as usize)));
                    }
                }
            }
            i += 1;
        }
    }

    let target = match target {
        Some(v) => v,
        None => {
            if crate::ahci::is_active() {
                if unlock_ahci_after_verified_same_sector_probe() {
                    RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
                    if read_header().is_ok() {
                        crate::console::write_fmt(format_args!("Existing KosmFS on AHCI main SSD is valid; preserving files.\n"));
                        return Ok(());
                    }

                    write_header(&EMPTY_HEADER)?;
                    verify_header_roundtrip()?;
                    crate::console::write_fmt(format_args!("KosmFS initialized and verified on AHCI main SSD.\n"));
                    return Ok(());
                }
                crate::console::write_fmt(format_args!("AHCI main SSD detected, but verified write gate failed. No fake RAM-FS install.\n"));
                return Err(FsError::NoDisk);
            }
            crate::console::write_fmt(format_args!("No C:/D:/E:/F: main disk is writable for KosmFS yet.\n"));
            return Err(FsError::NoDisk);
        }
    };

    RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(target, Ordering::SeqCst);
    let _ = mark_bios_main_disk(target);
    if read_header().is_ok() {
        crate::console::write_fmt(format_args!("Existing KosmFS on {} is valid; preserving files.\n", drive_letter(target as usize)));
        return Ok(());
    }

    write_header(&EMPTY_HEADER)?;
    verify_header_roundtrip()?;
    crate::console::write_fmt(format_args!("KosmFS initialized and verified on {}.\n", drive_letter(target as usize)));
    Ok(())
}

pub fn copy_installer_image_to_active_drive() -> Result<(), FsError> {
    copy_installer_image_to_active_drive_inner(false).map(|_| ())
}

pub fn copy_installer_image_to_active_drive_with_progress() -> Result<(), FsError> {
    copy_installer_image_to_active_drive_inner(true).map(|_| ())
}

pub fn copy_installer_stick_to_main_disk_first_with_progress() -> Result<bool, FsError> {
    copy_installer_image_to_active_drive_inner(true)
}

fn parse_installer_boot_sectors(mbr: &[u8; SECTOR_SIZE]) -> Result<u32, FsError> {
    if &mbr[510..512] != &[0x55, 0xAA]
        || !is_installer_usb_marker(&mbr[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN])
        || &mbr[BIOS_BOOT_LENGTH_MAGIC_OFFSET..BIOS_BOOT_LENGTH_MAGIC_OFFSET + 4] != BIOS_BOOT_LENGTH_MAGIC
        || !matches!(
            (&mbr[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN],
             &mbr[BIOS_VERSION_MAGIC_OFFSET..BIOS_VERSION_MAGIC_OFFSET + 2]),
            (a,b) if (a == BIOS_USB_MARKER && b == BIOS_VERSION_MAGIC)
                  || (a == UEFI_USB_MARKER && b == UEFI_VERSION_MAGIC)
        )
    { return Err(FsError::Io); }
    let sectors = u32::from_le_bytes([
        mbr[BIOS_BOOT_LENGTH_OFFSET], mbr[BIOS_BOOT_LENGTH_OFFSET + 1],
        mbr[BIOS_BOOT_LENGTH_OFFSET + 2], mbr[BIOS_BOOT_LENGTH_OFFSET + 3],
    ]);
    // At least a small real boot image, always inside the fixed 64 MiB installer image.
    if sectors < 16 || sectors >= BIOS_STICK_COPY_SECTORS { return Err(FsError::Io); }
    if &mbr[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN] == UEFI_USB_MARKER {
        let p = 446usize;
        let start = u32::from_le_bytes([mbr[p+8],mbr[p+9],mbr[p+10],mbr[p+11]]);
        let count = u32::from_le_bytes([mbr[p+12],mbr[p+13],mbr[p+14],mbr[p+15]]);
        if start == 2048 {
            // UEFI FAT32: clone all allocated partition sectors, NEVER truncate.
            if mbr[p+4] != 0x0C || count < 65536
                || start.checked_add(count) != Some(sectors) { return Err(FsError::Io); }
        } else if start != 1 {
            // Legacy BIOS raw image: KOSUSB72/K7, stage1 at LBA 0,
            // with bootloader payload shorter than its 64 MiB padding.
            return Err(FsError::Io);
        }
    }
    Ok(sectors)
}

fn native_usb_installer_boot_sectors() -> Result<u32, FsError> {
    let mut mbr = [0u8; SECTOR_SIZE];
    if !crate::usb_hid::mass_storage_read_sector_stable(0, &mut mbr) { return Err(FsError::Io); }
    parse_installer_boot_sectors(&mbr)
}

fn ata_installer_boot_sectors(source_drive: u8) -> Result<u32, FsError> {
    let mut mbr = [0u8; SECTOR_SIZE];
    raw_read_sector_stable_from_drive(source_drive, 0, &mut mbr)?;
    parse_installer_boot_sectors(&mbr)
}

fn install_progress(show_progress: bool, percent: u32) {
    if show_progress {
        if percent==0{crate::setup_visual::start(0);}else if percent>=100{crate::setup_visual::stage(2);}
    }
}

fn raw_read_sector_from_drive(index: u8, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), FsError> {
    let old = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(index, Ordering::SeqCst);
    let mut last = FsError::Io;
    let mut attempt = 0usize;
    while attempt < 8 {
        match read_sector_ata(lba, out) {
            Ok(()) => {
                ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
                return Ok(());
            }
            Err(e) => {
                last = e;
                ata_400ns_delay();
            }
        }
        attempt += 1;
    }
    ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
    Err(last)
}

fn raw_write_sector_to_drive(index: u8, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), FsError> {
    let old = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(index, Ordering::SeqCst);
    let mut last = FsError::Io;
    let mut attempt = 0usize;
    while attempt < 8 {
        match write_sector_ata(lba, data) {
            Ok(()) => {
                ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
                return Ok(());
            }
            Err(e) => {
                last = e;
                ata_400ns_delay();
            }
        }
        attempt += 1;
    }
    ACTIVE_ATA_DRIVE.store(old, Ordering::SeqCst);
    Err(last)
}

fn ata_drive_writable_probe(index: u8) -> bool {
    // v78 safer target filter: never probe-write the MBR/boot sector.
    // Earlier versions wrote sector 0 back to itself; that is normally
    // non-destructive, but on flaky BIOS/ATA paths it can crash or corrupt the
    // boot marker. Use KosmFS area instead and require read -> same-write ->
    // double-read verify before treating a drive as writable.
    if !ata_identify_drive_raw(index) { return false; }
    let probe_lba = ATA_WRITE_PROBE_LBA;
    let mut before = [0u8; SECTOR_SIZE];
    if raw_read_sector_from_drive(index, probe_lba, &mut before).is_err() { return false; }
    // v80 safety: never probe-write LBA0/MBR or the KosmFS header. Probe only a
    // reserved guard sector inside the FS area and write the exact same bytes back.
    if raw_write_sector_to_drive(index, probe_lba, &before).is_err() { return false; }
    let mut after1 = [0u8; SECTOR_SIZE];
    let mut after2 = [0u8; SECTOR_SIZE];
    if raw_read_sector_from_drive(index, probe_lba, &mut after1).is_err() { return false; }
    if raw_read_sector_from_drive(index, probe_lba, &mut after2).is_err() { return false; }
    before == after1 && after1 == after2
}

fn visible_ata_drive_count() -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    while i < 4 {
        if ata_drive_present_raw(i) { count += 1; }
        i += 1;
    }
    count
}

fn bios_marker_on_drive(index: u8) -> Option<[u8; BIOS_MARKER_LEN]> {
    if !ata_drive_present_raw(index as usize) { return None; }
    let mut sector = [0u8; SECTOR_SIZE];
    if raw_read_sector_from_drive(index, 0, &mut sector).is_err() { return None; }
    if sector[510] != 0x55 || sector[511] != 0xAA { return None; }
    let mut marker = [0u8; BIOS_MARKER_LEN];
    marker.copy_from_slice(&sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN]);
    Some(marker)
}

fn find_bios_installer_source_drive() -> Option<u8> {
    let mut i = 0u8;
    while i < 4 {
        if let Some(marker) = bios_marker_on_drive(i) {
            if is_installer_usb_marker(&marker) { return Some(i); }
        }
        i += 1;
    }
    None
}

fn find_bios_installed_drive() -> Option<u8> {
    let mut i = 0u8;
    while i < 4 {
        if let Some(marker) = bios_marker_on_drive(i) {
            if is_installed_main_marker(&marker) { return Some(i); }
        }
        i += 1;
    }
    None
}

// BIOS images use KOSUSB72/K7 (partition starts at LBA 1).
// UEFI images use KOSUSB82/K8 (partition starts at LBA 2048).
fn is_uefi_image_sector(sector: &[u8; SECTOR_SIZE]) -> bool {
    &sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN] == UEFI_USB_MARKER
        && sector[450] == 0x0C
        && u32::from_le_bytes([sector[454], sector[455], sector[456], sector[457]]) == 2048
}

fn installer_target_marker() -> &'static [u8; BIOS_MARKER_LEN] {
    let mut sector = [0u8; SECTOR_SIZE];
    if crate::usb_hid::mass_storage_read_sector_stable(0, &mut sector)
        && is_uefi_image_sector(&sector) {
        return UEFI_MAIN_MARKER;
    }
    if let Some(source) = find_bios_installer_source_drive() {
        let mut mbr = [0u8; SECTOR_SIZE];
        if raw_read_sector_stable_from_drive(source, 0, &mut mbr).is_ok()
            && is_uefi_image_sector(&mbr) {
            return UEFI_MAIN_MARKER;
        }
    }
    // An already-installed UEFI disk must retain its marker even after the
    // installer USB is removed. Otherwise an FS prepare could downgrade it.
    if ahci_marker_is(UEFI_MAIN_MARKER) { return UEFI_MAIN_MARKER; }
    BIOS_MAIN_MARKER
}

fn mark_bios_main_disk(index: u8) -> Result<(), FsError> {
    let mut sector = [0u8; SECTOR_SIZE];
    raw_read_sector_stable_from_drive(index, 0, &mut sector)?;
    if sector[510] != 0x55 || sector[511] != 0xAA {
        crate::console::write_fmt(format_args!("Refusing to mark {}: boot signature missing.\n", drive_letter(index as usize)));
        return Err(FsError::Io);
    }
    let new_marker = installer_target_marker();
    sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN].copy_from_slice(new_marker);
    raw_write_sector_verified_to_drive(index, 0, &sector)?;
    let mut verify = [0u8; SECTOR_SIZE];
    raw_read_sector_stable_from_drive(index, 0, &mut verify)?;
    if &verify[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN] != new_marker || verify[510] != 0x55 || verify[511] != 0xAA {
        return Err(FsError::Io);
    }
    Ok(())
}

fn mark_ahci_main_disk() -> Result<(), FsError> {
    if !AHCI_FS_WRITE_UNLOCKED.load(Ordering::SeqCst) { return Err(FsError::NoDisk); }
    let mut sector = [0u8; SECTOR_SIZE];
    if !crate::ahci::read_sector_stable(0, &mut sector) { return Err(FsError::Io); }
    if sector[510] != 0x55 || sector[511] != 0xAA { return Err(FsError::Io); }
    let new_marker = installer_target_marker();
    sector[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN].copy_from_slice(new_marker);
    if !crate::ahci::write_sector_verified(0, &sector) { return Err(FsError::Io); }
    let mut verify = [0u8; SECTOR_SIZE];
    if !crate::ahci::read_sector_stable(0, &mut verify) { return Err(FsError::Io); }
    if verify[510] != 0x55 || verify[511] != 0xAA
        || &verify[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN] != new_marker
    {
        return Err(FsError::Io);
    }
    Ok(())
}

fn native_usb_source_stable() -> bool {
    let mut a = [0u8; SECTOR_SIZE];
    let mut b = [0u8; SECTOR_SIZE];
    crate::usb_hid::mass_storage_read_sector_stable(0, &mut a)
        && crate::usb_hid::mass_storage_read_sector_stable(0, &mut b)
        && a == b
        && a[510] == 0x55
        && a[511] == 0xAA
        && is_installer_usb_marker(&a[BIOS_MARKER_OFFSET..BIOS_MARKER_OFFSET + BIOS_MARKER_LEN])
}


/// FileBoot still needs the rust-osdev FAT metadata and boot stages. Only the
/// contiguous, builder-validated kernel data slot and raw ich.bin are redundant.
#[derive(Clone,Copy)]
struct FileOnlyPlan { kernel_start:u32,kernel_end:u32,boot_start:u32,boot_end:u32 }
impl FileOnlyPlan {
    fn skip(&self,lba:u32)->u32 {
        if lba>=self.kernel_start&&lba<self.kernel_end {self.kernel_end}
        else if lba>=self.boot_start&&lba<self.boot_end {self.boot_end}
        else {lba}
    }
    fn skipped(&self)->u32{self.kernel_end-self.kernel_start+self.boot_end-self.boot_start}
}
fn footer_word(b:&[u8;512],off:usize)->u32{u32::from_le_bytes(b[off..off+4].try_into().unwrap())}
fn file_only_plan(source:System64ImageSource,count:u32)->Result<Option<FileOnlyPlan>,FsError>{
    let mut mbr=[0u8;512];system64_read(source,0,&mut mbr)?;
    if parse_installer_boot_sectors(&mbr)?!=count{return Err(FsError::Io);}
    if &mbr[432..440]!=BIOS_USB_MARKER{return Ok(None);} // UEFI separate existing path
    if &mbr[424..428]!=b"FBV9"||footer_word(&mbr,440)!=BIOS_CURRENT_VERSION_CODE{return Err(FsError::Io);}
    let mut f=[0u8;512];system64_read(source,count-1,&mut f)?;
    if &f[..8]!=b"K64SYS2\0"||&f[36..44]!=b"SYSTEM64"||footer_word(&f,8)!=BIOS_CURRENT_VERSION_CODE{return Err(FsError::Io);}
    let cluster=footer_word(&f,20);let len=footer_word(&f,24);let spc=f[56] as u32;
    let data=footer_word(&f,48);let fat=footer_word(&f,44);let original=footer_word(&f,64);
    let boot_start=footer_word(&f,12);let boot_len=footer_word(&f,16);
    if cluster<2||spc==0||spc>128||!spc.is_power_of_two()||!matches!(f[57],16|32)||len<4096||len>64*1024*1024||boot_len<4||boot_len>65024||fat==0||fat>=data||footer_word(&f,52)==0||cluster>=footer_word(&f,60).saturating_add(2){return Err(FsError::Io);}
    let kernel_start=data.checked_add((cluster-2).checked_mul(spc).ok_or(FsError::Io)?).ok_or(FsError::Io)?;
    let kernel_end=kernel_start.checked_add(len.div_ceil(512)).ok_or(FsError::Io)?;
    let boot_end=boot_start.checked_add(boot_len.div_ceil(512)).ok_or(FsError::Io)?;
    if kernel_start==0||kernel_end>=original||original.checked_add(1)!=Some(boot_start)||boot_end!=count-1{return Err(FsError::Io);}
    // Validate the full contiguous FAT chain before any SSD writes. FileBoot's
    // sector redirect relies on precisely this geometry.
    let clusters=len.div_ceil(spc*512);let eb=if f[57]==16{2}else{4};
    let mut cache=[0u8;512];let mut last=u32::MAX;
    for i in 0..clusters.saturating_sub(1){
        let c=cluster.checked_add(i).ok_or(FsError::Io)?;
        let byte=c.checked_mul(eb).ok_or(FsError::Io)?;
        if byte/512>=footer_word(&f,52){return Err(FsError::Io);}
        let lba=fat.checked_add(byte/512).ok_or(FsError::Io)?;
        if lba>=data{return Err(FsError::Io);}
        if lba!=last{system64_read(source,lba,&mut cache)?;last=lba;}
        let off=(byte%512)as usize;
        let next=if eb==2{u16::from_le_bytes(cache[off..off+2].try_into().unwrap())as u32}else{footer_word(&cache,off)&0x0fff_ffff};
        if next!=c+1{return Err(FsError::Io);}
    }
    Ok(Some(FileOnlyPlan{kernel_start,kernel_end,boot_start,boot_end}))
}
fn file_only_marker(mbr:&[u8;512])->bool{&mbr[428..432]==b"FBP1"||&mbr[428..432]==b"FBO1"}
fn prepare_file_only_sector(plan:Option<FileOnlyPlan>,lba:u32,data:&mut[u8;512]){
    if plan.is_some()&&lba==0{data[428..432].copy_from_slice(b"FBP1");}
}
fn report_file_only(plan:Option<FileOnlyPlan>,count:u32){
    if let Some(p)=plan{crate::console::write_fmt(format_args!("Preloader copy: {} sectors; skipping {} redundant kernel/ich.bin sectors. SYSTEM/64 comes from USB.\n",count-p.skipped(),p.skipped()));}
}

fn copy_native_usb_to_ahci(show_progress: bool) -> Result<bool, FsError> {
    if !crate::usb_hid::mass_storage_ready() || !native_usb_source_stable() {
        return Err(FsError::NoDisk);
    }
    let boot_sectors = native_usb_installer_boot_sectors()?;
    let plan=file_only_plan(System64ImageSource::NativeUsb,boot_sectors)?;
    report_file_only(plan,boot_sectors);
    if crate::usb_hid::mass_storage_block_count() < boot_sectors {
        return Err(FsError::Io);
    }
    if !crate::ahci::is_active() || !unlock_ahci_after_verified_same_sector_probe() {
        return Err(FsError::NoDisk);
    }

    if show_progress {
        crate::console::write_fmt(format_args!("Native installer path: verified USB mass-storage -> AHCI SSD.\n"));
        crate::console::write_fmt(format_args!("Only used boot sectors are written and verified; 64 MiB padding is NOT copied.\n"));
    }
    install_progress(show_progress, 0);
    let mut lba = 0u32;
    let mut source = [0u8; SECTOR_SIZE];
    let mut checkpoint = [0u8; SECTOR_SIZE];
    let mut checkpoint_lba = 0u64;
    let mut have_checkpoint = false;
    let mut written_since_flush = 0u32;

    while lba < boot_sectors {
        if let Some(p)=plan{let next=p.skip(lba);if next!=lba{lba=next;continue;}}
        // Revalidate the actual installer disk regularly. A device removal or
        // USB bus reset must abort before any unrelated data reaches the SSD.
        if (lba & 0xFF) == 0 && !native_usb_source_stable() {
            crate::console::write_fmt(format_args!("Native image copy aborted: USB source disappeared at LBA {}.\n", lba));
            return Err(FsError::Io);
        }

        if !crate::usb_hid::mass_storage_read_sector_stable(lba, &mut source) {
            crate::console::write_fmt(format_args!("Native USB stable read failed at LBA {}.\n", lba));
            return Err(FsError::Io);
        }

        prepare_file_only_sector(plan,lba,&mut source);
        // Rewrite every required boot-support sector even when the old disk
        // already contains the same bytes. This guarantees that an old image,
        // partition table, boot sector, and stale install marker are replaced.
        if !crate::ahci::write_sector_readback(u64::from(lba), &source) {
            crate::console::write_fmt(format_args!("AHCI write/readback failed at LBA {}.\n", lba));
            return Err(FsError::Io);
        }
        checkpoint.copy_from_slice(&source);
        checkpoint_lba = u64::from(lba);
        have_checkpoint = true;
        written_since_flush = written_since_flush.saturating_add(1);

        // Bound the amount of data only present in the SSD cache. After each
        // batch, flush and re-read the last newly written sector twice.
        if written_since_flush >= 128 {
            if !crate::ahci::flush_cache() {
                crate::console::write_fmt(format_args!("AHCI cache flush failed near LBA {}.\n", lba));
                return Err(FsError::Io);
            }
            let mut verify = [0u8; SECTOR_SIZE];
            if !have_checkpoint
                || !crate::ahci::read_sector_stable(checkpoint_lba, &mut verify)
                || verify != checkpoint
            {
                crate::console::write_fmt(format_args!("AHCI post-flush checkpoint verify failed at LBA {}.\n", checkpoint_lba));
                return Err(FsError::Io);
            }
            written_since_flush = 0;
        }

        lba += 1;
        if show_progress { crate::setup_visual::progress(lba as u64,boot_sectors as u64); }
    }

    if !crate::ahci::flush_cache() { return Err(FsError::Io); }
    if have_checkpoint {
        let mut verify = [0u8; SECTOR_SIZE];
        if !crate::ahci::read_sector_stable(checkpoint_lba, &mut verify) || verify != checkpoint {
            return Err(FsError::Io);
        }
    }
    mark_ahci_main_disk()?;
    install_progress(show_progress, 100);
    Ok(true)
}


fn copy_bios_source_to_ahci(source_drive: u8, show_progress: bool) -> Result<bool, FsError> {
    if !stable_bios_marker(source_drive, installer_source_marker_for(source_drive)) {
        crate::console::write_fmt(format_args!(
            "BIOS/ATA installer source {} is not stable.\n",
            drive_letter(source_drive as usize)
        ));
        return Err(FsError::Io);
    }
    let boot_sectors = ata_installer_boot_sectors(source_drive)?;
    let plan=file_only_plan(System64ImageSource::AtaUsb(source_drive),boot_sectors)?;
    report_file_only(plan,boot_sectors);
    if !crate::ahci::is_active() || !unlock_ahci_after_verified_same_sector_probe() {
        return Err(FsError::NoDisk);
    }

    if show_progress {
        crate::console::write_fmt(format_args!(
            "FUTRO installer path: BIOS-visible {} source -> native AHCI SSD.\n",
            drive_letter(source_drive as usize)
        ));
        crate::console::write_fmt(format_args!(
            "Only used boot payload sectors are read and verified; data filesystem is outside this range.\n"
        ));
    }
    install_progress(show_progress, 0);

    let mut lba = 0u32;
    let mut source = [0u8; SECTOR_SIZE];
    let mut checkpoint = [0u8; SECTOR_SIZE];
    let mut checkpoint_lba = 0u64;
    let mut have_checkpoint = false;
    let mut written_since_flush = 0u32;

    while lba < boot_sectors {
        if let Some(p)=plan{let next=p.skip(lba);if next!=lba{lba=next;continue;}}
        if (lba & 0xFF) == 0 && !stable_bios_marker(source_drive, installer_source_marker_for(source_drive)) {
            crate::console::write_fmt(format_args!(
                "Image copy aborted: installer source {} disappeared at LBA {}.\n",
                drive_letter(source_drive as usize), lba
            ));
            return Err(FsError::Io);
        }
        raw_read_sector_stable_from_drive(source_drive, lba, &mut source)?;
        prepare_file_only_sector(plan,lba,&mut source);

        if !crate::ahci::write_sector_readback(u64::from(lba), &source) {
            crate::console::write_fmt(format_args!(
                "AHCI write/readback failed at LBA {} while copying {}.\n",
                lba, drive_letter(source_drive as usize)
            ));
            return Err(FsError::Io);
        }
        checkpoint.copy_from_slice(&source);
        checkpoint_lba = u64::from(lba);
        have_checkpoint = true;
        written_since_flush = written_since_flush.saturating_add(1);

        if written_since_flush >= 128 {
            if !crate::ahci::flush_cache() { return Err(FsError::Io); }
            let mut verify = [0u8; SECTOR_SIZE];
            if !have_checkpoint
                || !crate::ahci::read_sector_stable(checkpoint_lba, &mut verify)
                || verify != checkpoint
            {
                crate::console::write_fmt(format_args!(
                    "AHCI post-flush verify failed at LBA {}.\n", checkpoint_lba
                ));
                return Err(FsError::Io);
            }
            written_since_flush = 0;
        }

        lba += 1;
        if show_progress { crate::setup_visual::progress(lba as u64,boot_sectors as u64); }
    }

    if !crate::ahci::flush_cache() { return Err(FsError::Io); }
    if have_checkpoint {
        let mut verify = [0u8; SECTOR_SIZE];
        if !crate::ahci::read_sector_stable(checkpoint_lba, &mut verify) || verify != checkpoint {
            return Err(FsError::Io);
        }
    }
    mark_ahci_main_disk()?;
    install_progress(show_progress, 100);
    Ok(true)
}

fn installer_source_marker_for(index: u8) -> &'static [u8; BIOS_MARKER_LEN] {
    if matches!(bios_marker_on_drive(index), Some(m) if &m == UEFI_USB_MARKER) {
        UEFI_USB_MARKER
    } else {
        BIOS_USB_MARKER
    }
}

fn stable_bios_marker(index: u8, expected: &[u8; BIOS_MARKER_LEN]) -> bool {
    // 7.80.020 safety: require the same boot marker five times.
    // This avoids continuing if BIOS drive order/device state flickers while setup runs.
    let mut n = 0u8;
    while n < 5 {
        if !matches!(bios_marker_on_drive(index), Some(m) if &m == expected) {
            return false;
        }
        ata_400ns_delay();
        n += 1;
    }
    true
}

fn raw_read_sector_stable_from_drive(index: u8, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), FsError> {
    // 7.80.020: for installer/image-copy, accept BIOS/ATA reads only if
    // three consecutive reads are identical. This is slower but much safer on
    // flaky USB-stick BIOS emulation.
    let mut a = [0u8; SECTOR_SIZE];
    let mut b = [0u8; SECTOR_SIZE];
    let mut c = [0u8; SECTOR_SIZE];
    raw_read_sector_from_drive(index, lba, &mut a)?;
    raw_read_sector_from_drive(index, lba, &mut b)?;
    raw_read_sector_from_drive(index, lba, &mut c)?;
    if a != b || b != c { return Err(FsError::Io); }
    out.copy_from_slice(&a);
    Ok(())
}

fn raw_write_sector_verified_to_drive(index: u8, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), FsError> {
    raw_write_sector_to_drive(index, lba, data)?;
    let mut verify = [0u8; SECTOR_SIZE];
    raw_read_sector_stable_from_drive(index, lba, &mut verify)?;
    if &verify != data { return Err(FsError::Io); }
    Ok(())
}

fn copy_installer_image_to_active_drive_inner(show_progress: bool) -> Result<bool, FsError> {
    ensure_storage_alive();
    if show_progress { bios_install_drive_report(); }

    // Preferred FUTRO S900 path: the installer stick is a native OHCI USB
    // mass-storage device and the internal SSD is native AHCI. This path does
    // not depend on BIOS C:/D:/E:/F: emulation.
    if crate::usb_hid::mass_storage_ready() && crate::ahci::is_active() {
        return copy_native_usb_to_ahci(show_progress);
    }

    // On the FUTRO the BIOS may expose the boot stick as C: even when native
    // USB mass-storage enumeration is unavailable. Use that verified read-only
    // ATA view as the source and the native AHCI SSD as the destination.
    if crate::ahci::is_active() {
        if let Some(source) = find_bios_installer_source_drive() {
            return copy_bios_source_to_ahci(source, show_progress);
        }
    }

    // Legacy BIOS/ATA fallback for VMs and machines that expose both disks as IDE.
    // - raw image copy is only real when BOTH source and target are visible as BIOS/ATA disks.
    // - if the USB stick is not visible as ATA but the SSD is native AHCI, do a
    //   verified AHCI gate and let setup create a real KosmFS on the SSD instead
    //   of reporting a fake image copy.
    let visible = visible_ata_drive_count();
    if visible < 2 {
        if crate::ahci::is_active() {
            if show_progress {
                crate::console::write_fmt(format_args!("Native AHCI main SSD found.\n"));
                crate::console::write_fmt(format_args!("USB stick is not exposed as an ATA source, so raw image copy cannot be real here.\n"));
                crate::console::write_fmt(format_args!("Trying real AHCI SSD write gate so setup can create verified KosmFS instead.\n"));
            }
            if unlock_ahci_after_verified_same_sector_probe() {
                return Ok(false);
            }
            return Err(FsError::NoDisk);
        }

        let target = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst);
        if ata_drive_writable_probe(target) {
            let _ = mark_bios_main_disk(target);
            RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
            ACTIVE_ATA_DRIVE.store(target, Ordering::SeqCst);
            write_header(&EMPTY_HEADER)?;
            verify_header_roundtrip()?;
            if show_progress {
                crate::console::write_fmt(format_args!("Single visible IDE disk prepared and verified as install target: {}.\n", drive_letter(target as usize)));
            }
            return Ok(false);
        }

        if show_progress {
            crate::console::write_fmt(format_args!("No writable ATA/AHCI target found; NOT using fake RAM install in installer path.\n"));
        }
        return Err(FsError::NoDisk);
    }

    let explicit_source = find_bios_installer_source_drive();
    let source = match explicit_source {
        Some(s) => s,
        None => {
            if show_progress {
                crate::console::write_fmt(format_args!("Installer marker KOSUSB not found; refusing unsafe image-copy source fallback.\n"));
            }
            return Err(FsError::NoDisk);
        }
    };

    if !stable_bios_marker(source, installer_source_marker_for(source)) {
        if show_progress {
            crate::console::write_fmt(format_args!("Installer source marker is unstable; refusing copy for safety.\n"));
        }
        return Err(FsError::Io);
    }

    let boot_sectors = ata_installer_boot_sectors(source)?;
    let plan=file_only_plan(System64ImageSource::AtaUsb(source),boot_sectors)?;
    report_file_only(plan,boot_sectors);
    let mut target: Option<u8> = None;
    let mut candidate = 0u8;
    while candidate < 4 {
        if candidate != source && ata_drive_present_raw(candidate as usize) {
            let marker = bios_marker_on_drive(candidate);
            if marker.map(|m| !is_installer_usb_marker(&m)).unwrap_or(true) {
                if ata_drive_writable_probe(candidate) {
                    target = Some(candidate);
                    break;
                } else if show_progress {
                    crate::console::write_fmt(format_args!("Skipping {} as image target: present but not writable.\n", drive_letter(candidate as usize)));
                }
            }
        }
        candidate += 1;
    }

    let target = match target {
        Some(t) => t,
        None => {
            if crate::ahci::is_active() {
                if show_progress {
                    crate::console::write_fmt(format_args!("No separate ATA target; AHCI SSD detected but AHCI write is locked in SAFE mode.\n"));
                }
                return Err(FsError::NoDisk);
            }
            if show_progress {
                crate::console::write_fmt(format_args!("No separate target disk is visible; refusing to copy {} onto itself.\n", drive_letter(source as usize)));
            }
            return Err(FsError::NoDisk);
        }
    };

    if !ata_drive_writable_probe(target) {
        if show_progress {
            crate::console::write_fmt(format_args!("Target {} failed final writable probe; aborting before image copy.\n", drive_letter(target as usize)));
        }
        return Err(FsError::Io);
    }
    if show_progress {
        crate::console::write_fmt(format_args!("Image source: {}  target: {}\n", drive_letter(source as usize), drive_letter(target as usize)));
        crate::console::write_fmt(format_args!("7.80.020 verified copy: stable marker + triple-read source + read-back target verification.\n"));
    }
    install_progress(show_progress, 0);
    let mut lba = 0u32;
    let mut sector = [0u8; SECTOR_SIZE];
    while lba < boot_sectors {
        if let Some(p)=plan{let next=p.skip(lba);if next!=lba{lba=next;continue;}}
        // v80 safety: re-check source marker periodically. If BIOS drive order changes
        // or a device disappears mid-copy, abort instead of copying garbage.
        if (lba & 0x7F) == 0 {
            if !stable_bios_marker(source, installer_source_marker_for(source)) {
                crate::console::write_fmt(format_args!("Image copy aborted: source marker vanished/unstable at LBA {}.\n", lba));
                return Err(FsError::Io);
            }
        }
        // 7.80.020: source sector must be stable across three reads before any write.
        if raw_read_sector_stable_from_drive(source, lba, &mut sector).is_err() {
            crate::console::write_fmt(format_args!("Image copy source unstable at LBA {}. Aborting before write.\n", lba));
            return Err(FsError::Io);
        }
        prepare_file_only_sector(plan,lba,&mut sector);
        // Write then verify using the same three-read stability check.
        if raw_write_sector_verified_to_drive(target, lba, &sector).is_err() {
            crate::console::write_fmt(format_args!("Image copy stable verify failed at LBA {}. Aborting before continuing.\n", lba));
            return Err(FsError::Io);
        }
        lba += 1;
        if show_progress { crate::setup_visual::progress(lba as u64,boot_sectors as u64); }
    }
    mark_bios_main_disk(target)?;
    ACTIVE_ATA_DRIVE.store(target, Ordering::SeqCst);
    install_progress(show_progress, 100);
    Ok(true)
}

pub fn format_empty_filesystem() -> Result<(), FsError> {
    ensure_storage_alive();
    write_header(&EMPTY_HEADER)?;
    verify_header_roundtrip()?;
    Ok(())
}


fn raw_read_active_absolute(lba:u32,out:&mut [u8;SECTOR_SIZE])->Result<(),FsError>{
    if crate::ahci::is_active(){
        if crate::ahci::read_sector(lba as u64,out){Ok(())}else{Err(FsError::Io)}
    }else{
        read_sector_ata(lba,out)
    }
}

#[derive(Clone,Copy)]
enum System64ImageSource{Active,NativeUsb,AtaUsb(u8)}

fn system64_read(source:System64ImageSource,lba:u32,out:&mut [u8;SECTOR_SIZE])->Result<(),FsError>{
    match source{
        System64ImageSource::Active=>raw_read_active_absolute(lba,out),
        System64ImageSource::NativeUsb=>if crate::usb_hid::mass_storage_read_sector_stable(lba,out){Ok(())}else{Err(FsError::Io)},
        System64ImageSource::AtaUsb(d)=>raw_read_sector_stable_from_drive(d,lba,out),

    }
}
fn sum32(data:&[u8])->u32{data.iter().fold(0u32,|a,&b|a.wrapping_add(b as u32))}
fn push_dec(out:&mut Vec<u8>,mut n:u64){
    let mut tmp=[0u8;20];let mut i=0usize;
    loop{tmp[i]=b'0'+(n%10)as u8;i+=1;n/=10;if n==0{break;}}
    while i>0{i-=1;out.push(tmp[i]);}
}
fn push_hex(out:&mut Vec<u8>,bytes:&[u8]){const H:&[u8;16]=b"0123456789abcdef";for &b in bytes{out.push(H[(b>>4)as usize]);out.push(H[(b&15)as usize]);}}
fn system64_kernel_header_bytes(tag:u32,kernel:&[u8],original_boot_lba:u32,fat_kernel_lba:u32,kernel_sectors:u32)->Vec<u8>{
    let kh=Sha256::digest(kernel);let mut o=Vec::new();
    o.extend_from_slice(b"KOSMOS-HOCHELF-1\nversion=");push_dec(&mut o,((tag>>24)&255)as u64);o.push(b'.');push_dec(&mut o,((tag>>16)&255)as u64);o.push(b'.');push_dec(&mut o,(tag&65535)as u64);
    o.extend_from_slice(b"\nsize=");push_dec(&mut o,kernel.len()as u64);o.extend_from_slice(b"\nsha256=");push_hex(&mut o,&kh);
    o.extend_from_slice(b"\noriginal_boot_lba=");push_dec(&mut o,original_boot_lba as u64);o.extend_from_slice(b"\nfat_kernel_lba=");push_dec(&mut o,fat_kernel_lba as u64);o.extend_from_slice(b"\nkernel_sectors=");push_dec(&mut o,kernel_sectors as u64);o.push(b'\n');o
}
fn system64_boot_header_bytes(tag:u32,boot:&[u8])->Vec<u8>{
    let bh=Sha256::digest(boot);let mut o=Vec::new();
    o.extend_from_slice(b"KOSMOS-ICHBIN-1\nversion=");push_dec(&mut o,((tag>>24)&255)as u64);o.push(b'.');push_dec(&mut o,((tag>>16)&255)as u64);o.push(b'.');push_dec(&mut o,(tag&65535)as u64);
    o.extend_from_slice(b"\nsize=");push_dec(&mut o,boot.len()as u64);o.extend_from_slice(b"\nsha256=");push_hex(&mut o,&bh);o.push(b'\n');o
}

fn system64_bundle_blob(source:System64ImageSource,start:u32,len:usize)->Result<Vec<u8>,FsError>{
    if len==0||len>64*1024*1024{return Err(FsError::InvalidName);}
    let mut out=Vec::new();out.resize(len,0);let mut done=0usize;let mut sec=0u32;
    while done<len{let mut b=[0u8;SECTOR_SIZE];system64_read(source,start.saturating_add(sec),&mut b)?;let n=min(SECTOR_SIZE,len-done);out[done..done+n].copy_from_slice(&b[..n]);done+=n;sec=sec.saturating_add(1);}
    Ok(out)
}

/// Read the already-existing kernel-x86_64 file from the rust-osdev bootloader
/// FAT partition. SYSTEM64 v2 stores only FAT geometry + the first cluster in
/// its footer, so hoch.elf is not duplicated in the raw boot payload.
fn system64_fat_kernel_blob(
    source:System64ImageSource,
    fat_start:u32,data_start:u32,sectors_per_fat:u32,spc:u32,fat_type:u8,
    first_cluster:u32,clusters:u32,len:usize,payload_sectors:u32
)->Result<Vec<u8>,FsError>{
    if len<4096||len>64*1024*1024||spc==0||spc>128||(spc&(spc-1))!=0{return Err(FsError::Io);}
    if fat_type!=16&&fat_type!=32{return Err(FsError::Io);}
    if first_cluster<2||first_cluster>=clusters.saturating_add(2)||fat_start>=payload_sectors||data_start>=payload_sectors{return Err(FsError::Io);}
    let mut out=Vec::new();out.resize(len,0);
    let mut done=0usize;let mut cluster=first_cluster;let mut guard=0u32;
    let mut fat_cache=[0u8;SECTOR_SIZE];let mut cached_fat_lba=u32::MAX;
    while done<len{
        if cluster<2||cluster>=clusters.saturating_add(2){return Err(FsError::Io);}
        let rel=(cluster-2).checked_mul(spc).ok_or(FsError::Io)?;
        let first=data_start.checked_add(rel).ok_or(FsError::Io)?;
        for sec in 0..spc{
            if done>=len{break;}
            let lba=first.checked_add(sec).ok_or(FsError::Io)?;
            if lba>=payload_sectors{return Err(FsError::Io);}
            let mut b=[0u8;SECTOR_SIZE];system64_read(source,lba,&mut b)?;
            let n=min(SECTOR_SIZE,len-done);out[done..done+n].copy_from_slice(&b[..n]);done+=n;
            if (done & 0x3fff)==0 && crate::setup_visual::is_active(){crate::setup_visual::progress(done as u64,len as u64);}
        }
        if done>=len{break;}
        let entry_bytes=if fat_type==16{2u32}else{4u32};
        let idx=cluster.checked_mul(entry_bytes).ok_or(FsError::Io)?;
        if idx/SECTOR_SIZE as u32>=sectors_per_fat{return Err(FsError::Io);}
        let fat_lba=fat_start.checked_add(idx/SECTOR_SIZE as u32).ok_or(FsError::Io)?;
        if fat_lba>=payload_sectors{return Err(FsError::Io);}
        if cached_fat_lba!=fat_lba{system64_read(source,fat_lba,&mut fat_cache)?;cached_fat_lba=fat_lba;}
        let b=&fat_cache;
        let off=(idx%SECTOR_SIZE as u32) as usize;
        let next=if fat_type==16{
            if off+2>SECTOR_SIZE{return Err(FsError::Io);}
            let v=u16::from_le_bytes([b[off],b[off+1]]) as u32;
            if v>=0xfff8{return Err(FsError::Io);}v
        }else{
            if off+4>SECTOR_SIZE{return Err(FsError::Io);}
            let v=u32::from_le_bytes([b[off],b[off+1],b[off+2],b[off+3]])&0x0fff_ffff;
            if v>=0x0fff_fff8{return Err(FsError::Io);}v
        };
        if next<2||next>=clusters.saturating_add(2){return Err(FsError::Io);}
        cluster=next;guard=guard.saturating_add(1);if guard>clusters{return Err(FsError::Io);}
    }
    Ok(out)
}

const FILEBOOT_ABI_MARKER:u32=0x3142464B; // "KFB1" stable ABI marker for /SYSTEM/64/yo.shi
fn system64_marker(tag:u32)->[u8;12]{let mut b=[0u8;12];b[..4].copy_from_slice(&FILEBOOT_ABI_MARKER.to_le_bytes());b[4..8].copy_from_slice(&tag.to_le_bytes());b[8..12].copy_from_slice(&0u32.to_le_bytes());b}

fn sync_system64_from_source(source:System64ImageSource,expected_tag:Option<u32>,expected_count:Option<u32>)->Result<bool,FsError>{
    if matches!(source,System64ImageSource::Active)&&RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst){return Ok(false);}
    let mut mbr=[0u8;SECTOR_SIZE];system64_read(source,0,&mut mbr)?;
    if &mbr[BIOS_BOOT_LENGTH_MAGIC_OFFSET..BIOS_BOOT_LENGTH_MAGIC_OFFSET+4]!=BIOS_BOOT_LENGTH_MAGIC{return Ok(false);}
    let count=u32::from_le_bytes([mbr[420],mbr[421],mbr[422],mbr[423]]);
    if count<4||count>BOOT_PAYLOAD_MAX_SECTORS{return Err(FsError::Io);}
    if let Some(wanted)=expected_count{if count!=wanted{return Err(FsError::Io);}}
    let mut footer=[0u8;SECTOR_SIZE];system64_read(source,count-1,&mut footer)?;
    if &footer[0..8]!=b"K64SYS2\0"{return if expected_tag.is_some(){Err(FsError::Io)}else{Ok(false)};}
    let tag=u32::from_le_bytes([footer[8],footer[9],footer[10],footer[11]]);
    if let Some(wanted)=expected_tag{if tag!=wanted{return Err(FsError::Io);}}
    let boot_lba=u32::from_le_bytes([footer[12],footer[13],footer[14],footer[15]]);
    let boot_len=u32::from_le_bytes([footer[16],footer[17],footer[18],footer[19]]) as usize;
    let first_cluster=u32::from_le_bytes([footer[20],footer[21],footer[22],footer[23]]);
    let kernel_len=u32::from_le_bytes([footer[24],footer[25],footer[26],footer[27]]) as usize;
    let boot_sum=u32::from_le_bytes([footer[28],footer[29],footer[30],footer[31]]);
    let kernel_sum=u32::from_le_bytes([footer[32],footer[33],footer[34],footer[35]]);
    let fat_start=u32::from_le_bytes([footer[44],footer[45],footer[46],footer[47]]);
    let data_start=u32::from_le_bytes([footer[48],footer[49],footer[50],footer[51]]);
    let sectors_per_fat=u32::from_le_bytes([footer[52],footer[53],footer[54],footer[55]]);
    let spc=footer[56] as u32;let fat_type=footer[57];
    let clusters=u32::from_le_bytes([footer[60],footer[61],footer[62],footer[63]]);
    let original_boot_lba=u32::from_le_bytes([footer[64],footer[65],footer[66],footer[67]]);
    let fat_kernel_lba=data_start.checked_add((first_cluster.saturating_sub(2)).checked_mul(spc).ok_or(FsError::Io)?).ok_or(FsError::Io)?;
    let kernel_sectors=((kernel_len+SECTOR_SIZE-1)/SECTOR_SIZE) as u32;
    if &footer[36..44]!=b"SYSTEM64"||tag==0||boot_len==0||kernel_len<4096{return Err(FsError::Io);}
    if boot_lba>=count||sectors_per_fat==0||clusters==0{return Err(FsError::Io);}
    let boot_end=boot_lba.saturating_add(((boot_len+SECTOR_SIZE-1)/SECTOR_SIZE) as u32);
    if boot_end>count-1{return Err(FsError::Io);}

    let mut saved=[0u8;12];let saved_ok=read_file("/SYSTEM/64/yo.shi",&mut saved).ok()==Some(12);
    let saved_abi=if saved_ok{u32::from_le_bytes(saved[..4].try_into().unwrap())}else{0};
    let saved_tag=if saved_ok{u32::from_le_bytes(saved[4..8].try_into().unwrap())}else{0};
    let saved_mode=if saved_ok{u32::from_le_bytes(saved[8..12].try_into().unwrap())}else{0};
    let files_present=file_meta("/SYSTEM/64/ich.bin").map(|m|m.len>0).unwrap_or(false)
        &&file_meta("/SYSTEM/64/hoch.elf").map(|m|m.len>0).unwrap_or(false)
        &&file_meta("/SYSTEM/64/hoch.elf.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false)
        &&file_meta("/SYSTEM/64/ich.bin.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false);
    // A verified component update can intentionally be newer than the still-installed
    // boot image. Never let normal startup mirror the older image back over it.
    if matches!(source,System64ImageSource::Active)&&saved_ok&&saved_abi==FILEBOOT_ABI_MARKER&&saved_mode==1&&saved_tag>tag&&files_present{return Ok(false);}
    let already=matches!(source,System64ImageSource::Active)&&saved_ok&&saved_abi==FILEBOOT_ABI_MARKER&&saved_tag==tag&&saved_mode==0
        &&file_meta("/SYSTEM/64/ich.bin").map(|m|m.len as usize==boot_len).unwrap_or(false)
        &&file_meta("/SYSTEM/64/hoch.elf").map(|m|m.len as usize==kernel_len).unwrap_or(false)
        &&file_meta("/SYSTEM/64/hoch.elf.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false)
        &&file_meta("/SYSTEM/64/ich.bin.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false);
    if already{return Ok(false);}

    // Fully read and checksum the new pair BEFORE invalidating the old marker.
    // If extraction fails, the currently bootable SYSTEM/64 set remains valid.
    let boot=system64_bundle_blob(source,boot_lba,boot_len)?;
    let kernel=system64_fat_kernel_blob(source,fat_start,data_start,sectors_per_fat,spc,fat_type,first_cluster,clusters,kernel_len,count)?;
    if sum32(&boot)!=boot_sum||sum32(&kernel)!=kernel_sum{return Err(FsError::Io);}
    match mkdir("/SYSTEM"){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(e)}
    match mkdir("/SYSTEM/64"){Ok(())|Err(FsError::AlreadyExists)=>{},Err(e)=>return Err(e)}

    // yo.shi is the commit marker. Zero it first so a power loss can only cause
    // the BIOS preloader to fall back, never execute a half-updated ich.bin.
    write_file("/SYSTEM/64/yo.shi",&[0u8;12])?;
    write_file("/SYSTEM/64/ich.bin",&boot)?;
    write_file("/SYSTEM/64/hoch.elf",&kernel)?;
    let kernel_header=system64_kernel_header_bytes(tag,&kernel,original_boot_lba,fat_kernel_lba,kernel_sectors);
    let boot_header=system64_boot_header_bytes(tag,&boot);
    write_file("/SYSTEM/64/hoch.elf.header",&kernel_header)?;
    write_file("/SYSTEM/64/ich.bin.header",&boot_header)?;
    update_flush()?;
    let kh:[u8;32]=Sha256::digest(&kernel).into();
    let bh:[u8;32]=Sha256::digest(&boot).into();
    verify_file_sha256("/SYSTEM/64/hoch.elf",kernel_len,&kh)?;
    verify_file_sha256("/SYSTEM/64/ich.bin",boot_len,&bh)?;
    let marker=system64_marker(tag);write_file("/SYSTEM/64/yo.shi",&marker)?;
    update_flush()?;

    let mut verify=[0u8;12];
    if read_file("/SYSTEM/64/yo.shi",&mut verify).ok()!=Some(12)||verify!=marker{return Err(FsError::Io);}
    if !file_meta("/SYSTEM/64/ich.bin").map(|m|m.len as usize==boot_len).unwrap_or(false){return Err(FsError::Io);}
    if !file_meta("/SYSTEM/64/hoch.elf").map(|m|m.len as usize==kernel_len).unwrap_or(false){return Err(FsError::Io);}
    if !file_meta("/SYSTEM/64/hoch.elf.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false){return Err(FsError::Io);}
    if !file_meta("/SYSTEM/64/ich.bin.header").map(|m|m.len>0&&m.len<=512).unwrap_or(false){return Err(FsError::Io);}
    Ok(true)
}

/// Mirror SYSTEM/64 from the currently installed verified boot payload.
pub fn sync_system64_bundle()->Result<bool,FsError>{
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst){return Ok(false);}
    let mut mbr=[0u8;512];raw_read_active_absolute(0,&mut mbr)?;
    // Never mirror a sparse SSD FAT slot back over the real SYSTEM/64 files.
    if file_only_marker(&mbr){return Ok(false);}
    sync_system64_from_source(System64ImageSource::Active,None,None)
}

/// Finish the explicit BIOS USB install after the keep/erase decision.
/// Read actual components directly from the still-connected verified USB;
/// keep the sparse SSD footer for subsequent FileUpdate geometry checks.
pub fn finish_system64_install()->Result<bool,FsError>{
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst){return Err(FsError::NoDisk);}
    let mut mbr=[0u8;512];raw_read_active_absolute(0,&mut mbr)?;
    if !file_only_marker(&mbr){return sync_system64_bundle();}
    if &mbr[428..432]!=b"FBP1"{return Ok(false);}
    let count=footer_word(&mbr,420);let tag=footer_word(&mbr,440);
    if tag!=BIOS_CURRENT_VERSION_CODE{return Err(FsError::Io);}
    let source=if native_usb_source_stable(){System64ImageSource::NativeUsb}
        else if let Some(d)=find_bios_installer_source_drive(){System64ImageSource::AtaUsb(d)}
        else{return Err(FsError::NoDisk);};
    if file_only_plan(source,count)?.is_none(){return Err(FsError::Io);}
    let mut source_mbr=[0u8;512];system64_read(source,0,&mut source_mbr)?;
    // Require the exact same boot support layout as the installed preloader.
    let mut installed_footer=[0u8;512];let mut source_footer=[0u8;512];
    raw_read_active_absolute(count-1,&mut installed_footer)?;system64_read(source,count-1,&mut source_footer)?;
    if source_footer!=installed_footer||source_mbr[..428]!=mbr[..428]||source_mbr[440..]!=mbr[440..]{return Err(FsError::Io);}
    crate::console::write_fmt(format_args!("File copy from USB: ich.bin, hoch.elf, headers and yo.shi.\n"));
    let changed=sync_system64_from_source(source,Some(tag),Some(count))?;
    // A successful explicit install must have a committed set of the current tag.
    let mut marker=[0u8;12];if read_file("/SYSTEM/64/yo.shi",&mut marker).ok()!=Some(12)||marker!=system64_marker(tag){return Err(FsError::Io);}
    mbr[428..432].copy_from_slice(b"FBO1");
    if crate::ahci::is_active(){if !crate::ahci::write_sector_verified(0,&mbr){return Err(FsError::Io);}}
    else{raw_write_sector_verified_to_drive(ACTIVE_ATA_DRIVE.load(Ordering::SeqCst),0,&mbr)?;}
    update_flush()?;
    Ok(changed)
}

/// Fast normal-boot selection: the raw installed marker is enough to choose the
/// main disk. Do not scan/prepare/rewire the whole filesystem merely to prove
/// that the already-installed boot image exists.
pub fn select_installed_main_disk_fast() -> Result<(), FsError> {
    ensure_storage_alive();
    if crate::ahci::is_active()
        && (ahci_marker_is(BIOS_MAIN_MARKER) || ahci_marker_is(b"KOSHD72!") || ahci_marker_is(UEFI_MAIN_MARKER))
    {
        if !unlock_ahci_after_verified_same_sector_probe() { return Err(FsError::NoDisk); }
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        ACTIVE_ATA_DRIVE.store(0, Ordering::SeqCst);
        return Ok(());
    }
    if let Some(main)=find_bios_installed_drive(){
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        ACTIVE_ATA_DRIVE.store(main, Ordering::SeqCst);
        return Ok(());
    }
    Err(FsError::NoDisk)
}

pub fn auto_select_existing_drive() -> Result<(), FsError> {
    // Prefer an explicitly installed KOSHD disk. Never silently select the
    // KOSUSB installer as the persistent filesystem target.
    if let Some(main) = find_bios_installed_drive() {
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        ACTIVE_ATA_DRIVE.store(main, Ordering::SeqCst);
        return Ok(());
    }

    let mut i = 0usize;
    while i < 4 {
        if ata_drive_present_raw(i) {
            let is_installer = matches!(bios_marker_on_drive(i as u8), Some(m) if &m == BIOS_USB_MARKER);
            if !is_installer {
                RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
                ACTIVE_ATA_DRIVE.store(i as u8, Ordering::SeqCst);
                return Ok(());
            }
        }
        i += 1;
    }

    if crate::ahci::is_active() {
        if unlock_ahci_after_verified_same_sector_probe() {
            RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        } else {
            RAM_FALLBACK_ACTIVE.store(true, Ordering::SeqCst);
        }
        ACTIVE_ATA_DRIVE.store(0, Ordering::SeqCst);
        return Ok(());
    }
    RAM_FALLBACK_ACTIVE.store(true, Ordering::SeqCst);
    ACTIVE_ATA_DRIVE.store(0, Ordering::SeqCst);
    Ok(())
}


pub fn init() -> Result<(), FsError> {
    ensure_storage_alive();
    // Preserve an already selected install/data disk. If no IDE-compatible disk
    // is visible (common with USB-only UEFI hardware), transparently fall back to
    // a volatile RAM filesystem instead of spamming NoDisk.
    let active = ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) as usize;
    if !drive_present(active) { auto_select_existing_drive()?; }
    if read_header().is_ok() { return Ok(()); }
    let mut probe=[0u8;512];if read_sector(0,&mut probe).is_ok()&&probe[..6]==*b"KOSMFS"{return Err(FsError::Io);}
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) {
        crate::console::write_fmt(format_args!("Storage safe mode: using volatile RAM FS; no AHCI/SSD write attempted.\n"));
        return write_header(&EMPTY_HEADER);
    }

    // When booted from the installed BIOS-HDD image, do not
    // format LBA 0 as KosmFS because that would destroy the MBR bootloader.
    // Until the real offset-FS exists, keep setup/runtime files in RAM.
    if let Some(main) = find_bios_installed_drive() {
        RAM_FALLBACK_ACTIVE.store(false, Ordering::SeqCst);
        ACTIVE_ATA_DRIVE.store(main, Ordering::SeqCst);
        return write_header(&EMPTY_HEADER);
    }

    write_header(&EMPTY_HEADER)
}

pub fn is_dir(path: &str) -> Result<bool, FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    if normalized == "/" {
        return Ok(true);
    }

    let header = read_header()?;
    if let Some(idx) = find_entry_index(&header, &normalized) {
        return Ok(header.entries[idx].is_dir());
    }

    Err(FsError::NotFound)
}

pub fn mkdir(path: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    if normalized == "/" {
        return Err(FsError::AlreadyExists);
    }

    let mut header = read_header()?;
    if header.legacy && normalized.len()>LEGACY_PATH_LEN {return Err(FsError::InvalidName);}
    if find_entry_index(&header, &normalized).is_some() {
        return Err(FsError::AlreadyExists);
    }

    let parent = parent_path(&normalized);
    if parent != "/" {
        let parent_idx = find_entry_index(&header, parent).ok_or(FsError::NotFound)?;
        if !header.entries[parent_idx].is_dir() {
            return Err(FsError::NotDirectory);
        }
    }

    let slot = first_empty_index(&header,normalized).ok_or(FsError::NoSpace)?;
    header.entries[slot] = Entry {
        path: encode_path(&normalized),
        kind: ENTRY_KIND_DIR,
        start_sector: 0,
        len: 0,
    };
    header.entry_count = header.entry_count.saturating_add(1);
    write_header(&header)
}

pub fn list_dir(dir_path: &str, out: &mut [NodeMeta]) -> Result<usize, FsError> {
    ensure_storage_alive();
    let dir = normalize_abs_path(dir_path)?;
    if dir != "/" {
        let header = read_header()?;
        let dir_idx = find_entry_index(&header, &dir).ok_or(FsError::NotFound)?;
        if !header.entries[dir_idx].is_dir() {
            return Err(FsError::NotDirectory);
        }
        return list_dir_with_header(&header, &dir, out);
    }

    let header = read_header()?;
    list_dir_with_header(&header, &dir, out)
}

pub fn read_file(path: &str, out: &mut [u8]) -> Result<usize, FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    let header = read_header()?;
    let idx = find_entry_index(&header, &normalized).ok_or(FsError::NotFound)?;
    let entry = header.entries[idx];
    if entry.is_dir() {
        return Err(FsError::IsDirectory);
    }

    let required = entry.len as usize;
    if out.len() < required {
        return Err(FsError::BufferTooSmall);
    }

    read_extent(FileMeta{start_sector:entry.start_sector,len:entry.len},0,&mut out[..required])?;
    Ok(required)
}

pub fn read_file_range(path:&str,offset:usize,out:&mut[u8])->Result<usize,FsError>{let meta=file_meta(path)?;read_extent(meta,offset,out)}
pub(crate) fn read_extent(meta:FileMeta,offset:usize,out:&mut[u8])->Result<usize,FsError>{
    let count=out.len().min((meta.len as usize).saturating_sub(offset));let mut at=0;let mut buf=[0u8;SECTOR_SIZE];
    while at<count{let pos=offset+at;let sector=meta.start_sector.checked_add((pos/SECTOR_SIZE)as u32).ok_or(FsError::Io)?;read_sector(sector,&mut buf)?;let skip=pos%SECTOR_SIZE;let n=(count-at).min(SECTOR_SIZE-skip);out[at..at+n].copy_from_slice(&buf[skip..skip+n]);at+=n;}
    Ok(count)
}

/// Independent disk readback; hashes only file bytes, never sector padding.
/// No filesystem lock is held while hashing the already committed extent.
pub fn verify_file_sha256(path:&str,size:usize,expected:&[u8;32])->Result<(),FsError>{
    let meta=file_meta(path)?;
    if meta.len as usize!=size{return Err(FsError::Io);}
    let mut hash=Sha256::new();
    let mut left=size;
    let mut sec=0u32;
    let mut buf=[0u8;SECTOR_SIZE];
    while left>0{
        read_sector(meta.start_sector.checked_add(sec).ok_or(FsError::Io)?,&mut buf)?;
        let n=min(left,SECTOR_SIZE);hash.update(&buf[..n]);left-=n;sec+=1;
    }
    if hash.finalize()[..]!=expected[..]{return Err(FsError::Io);}
    let after=file_meta(path)?;
    if after.len!=meta.len||after.start_sector!=meta.start_sector{return Err(FsError::Io);}
    Ok(())
}

pub fn file_meta(path: &str) -> Result<FileMeta, FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    let header = read_header()?;
    let idx = find_entry_index(&header, &normalized).ok_or(FsError::NotFound)?;
    let entry = header.entries[idx];
    if entry.is_dir() {
        return Err(FsError::IsDirectory);
    }
    Ok(FileMeta {
        start_sector: entry.start_sector,
        len: entry.len,
    })
}

/// No writes for byte-identical data (preferences, credits, built-in assets).
pub fn write_file(path:&str,data:&[u8])->Result<(),FsError>{
    if let Ok(meta)=file_meta(path){if meta.len as usize==data.len(){let mut b=[0u8;512];let mut same=true;for (i,c) in data.chunks(512).enumerate(){if read_extent(meta,i*512,&mut b[..c.len()])?!=c.len()||&b[..c.len()]!=c{same=false;break;}}if same{return Ok(());}}}
    write_file_stream(path,data.len(),|offset,out|{out.copy_from_slice(&data[offset..offset+out.len()]);Ok(())})
}
/// Copy-on-write file data. Reserve a complete extent before writing, stream
/// sectors, flush, then commit metadata. Disk-full or input errors retain old data.
/// Metadata itself is not a power-loss-atomic journal.
pub fn write_file_stream(path:&str,len:usize,mut fill:impl FnMut(usize,&mut[u8])->Result<(),FsError>)->Result<(),FsError>{
    ensure_storage_alive();let path=normalize_abs_path(path)?;if path=="/"{return Err(FsError::InvalidName);}
    if len>file_limit(path)||len>u32::MAX as usize{return Err(FsError::NoSpace);}
    let mut header=read_header()?;if header.legacy&&path.len()>LEGACY_PATH_LEN{return Err(FsError::InvalidName);}
    let parent=parent_path(path);if parent!="/"{let p=find_entry_index(&header,parent).ok_or(FsError::NotFound)?;if !header.entries[p].is_dir(){return Err(FsError::NotDirectory);}}
    let existing=find_entry_index(&header,path);if let Some(i)=existing{if header.entries[i].is_dir(){return Err(FsError::IsDirectory);}}
    let idx=match existing{Some(i)=>i,None=>first_empty_index(&header,path).ok_or(FsError::NoSpace)?};
    let len=len as u32;let sectors=sectors_for_len(len);let start=if sectors==0{0}else{allocate_extent(&header,sectors)?};
    let mut b=[0u8;SECTOR_SIZE];let mut offset=0usize;
    for sec in 0..sectors{let n=(len as usize-offset).min(SECTOR_SIZE);b.fill(0);fill(offset,&mut b[..n])?;if crate::ahci::is_active()&&!RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst){if !AHCI_FS_WRITE_UNLOCKED.load(Ordering::SeqCst)||!crate::ahci::write_sector_readback(u64::from(STORAGE_LBA_BASE+start+sec),&b){return Err(FsError::Io);}if sec%128==127{update_flush()?;}}else{write_sector(start+sec,&b)?;}offset+=n;if sec%32==31&&crate::setup_visual::is_active(){crate::setup_visual::progress(offset as u64,len.max(1)as u64);}}
    if !RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst){update_flush()?;}
    header.entries[idx]=Entry{path:encode_path(path),kind:ENTRY_KIND_FILE,start_sector:start,len};if existing.is_none(){header.entry_count+=1;}write_header(&header)
}
fn allocate_extent(header:&Header,sectors:u32)->Result<u32,FsError>{
    let limit=fs_limit();let mut candidate=header_sectors(header);
    // First fit across live contiguous extents, without allocating a bitmap.
    loop{let end=candidate.checked_add(sectors).ok_or(FsError::NoSpace)?;if end>limit{return Err(FsError::NoSpace);}
        let mut next=candidate;for e in &header.entries[..capacity(header)]{if e.is_file()&&e.len>0{let stop=e.start_sector.saturating_add(sectors_for_len(e.len));if candidate<stop&&e.start_sector<end{next=next.max(stop);}}}if next==candidate{return Ok(candidate);}candidate=next;
    }
}

/// Commit a fully written, independently verified staging file to
/// its final path by switching only filesystem metadata. The previously live
/// data sectors are never overwritten. This is copy-on-write for FILE DATA;
/// the KosmFS header itself is not journaled or power-loss atomic.
/// The caller must have written/verified `staged` and backed up `target` first.
pub fn replace_file_from_staged(staged: &str, target: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let staged=normalize_abs_path(staged)?;
    let target=normalize_abs_path(target)?;
    if staged==target || target=="/" { return Err(FsError::InvalidName); }
    let mut header=read_header()?;
    if header.legacy && target.len()>LEGACY_PATH_LEN {return Err(FsError::InvalidName);}
    let stage_idx=find_entry_index(&header,staged).ok_or(FsError::NotFound)?;
    let stage=header.entries[stage_idx];
    if stage.is_dir() {return Err(FsError::IsDirectory);}
    let parent=parent_path(target);
    if parent!="/" {
        let p=find_entry_index(&header,parent).ok_or(FsError::NotFound)?;
        if !header.entries[p].is_dir(){return Err(FsError::NotDirectory);}
    }
    if let Some(dest_idx)=find_entry_index(&header,target) {
        if header.entries[dest_idx].is_dir(){return Err(FsError::IsDirectory);}
        header.entries[dest_idx].start_sector=stage.start_sector;
        header.entries[dest_idx].len=stage.len;
        header.entries[stage_idx]=Entry::EMPTY;
        header.entry_count=header.entry_count.saturating_sub(1);
    } else {
        if boot_path(target)&&!header.legacy&&!header.v8{
            let dest=first_empty_index(&header,target).ok_or(FsError::NoSpace)?;header.entries[dest]=Entry{path:encode_path(target),..stage};header.entries[stage_idx]=Entry::EMPTY;
        }else{header.entries[stage_idx].path=encode_path(target);}
    }
    write_header(&header)
}

/// Publish a fully staged SYSTEM/64 set in one directory commit. All targets
/// must exist in the reserved boot area. No component is published on a pre-commit error.
pub fn commit_system64_set(pairs:&[(&str,&str)])->Result<(),FsError>{
    let original=read_header()?;if original.legacy||original.v8{return Err(FsError::InvalidName);}
    let mut h=working_header(&original);
    for &(staged,target) in pairs{let a=find_entry_index(&h,staged).ok_or(FsError::NotFound)?;let b=find_entry_index(&h,target).ok_or(FsError::NotFound)?;if a==b||b>=BOOT_RESERVED_ENTRIES||!boot_path(target)||!h.entries[a].is_file()||!h.entries[b].is_file(){return Err(FsError::InvalidName);}let e=h.entries[a];h.entries[b].start_sector=e.start_sector;h.entries[b].len=e.len;h.entries[a]=Entry::EMPTY;h.entry_count-=1;}
    write_header(&h)
}

pub fn delete_file(path: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    if normalized == "/" {
        return Err(FsError::InvalidName);
    }

    let mut header = read_header()?;
    let idx = find_entry_index(&header, &normalized).ok_or(FsError::NotFound)?;
    if header.entries[idx].is_dir() {
        return Err(FsError::IsDirectory);
    }

    header.entries[idx] = Entry::EMPTY;
    if header.entry_count > 0 {
        header.entry_count -= 1;
    }
    write_header(&header)
}

pub fn delete_dir_recursive(path: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let normalized = normalize_abs_path(path)?;
    if normalized == "/" {
        return Err(FsError::InvalidName);
    }

    let mut header = read_header()?;
    let idx = find_entry_index(&header, &normalized).ok_or(FsError::NotFound)?;
    if !header.entries[idx].is_dir() {
        return Err(FsError::NotDirectory);
    }

    let mut removed = 0u16;
    let mut i = 0usize;
    while i < MAX_ENTRIES {
        let entry = header.entries[i];
        if entry.is_empty() {
            i += 1;
            continue;
        }

        let entry_path = path_from_bytes(&entry.path);
        if entry_path == normalized || is_path_under(entry_path, normalized) {
            header.entries[i] = Entry::EMPTY;
            removed = removed.saturating_add(1);
        }
        i += 1;
    }

    if removed == 0 {
        return Err(FsError::NotFound);
    }

    header.entry_count = header.entry_count.saturating_sub(removed);
    write_header(&header)
}

pub fn used_bytes() -> Result<u64, FsError> {
    ensure_storage_alive();
    let header = read_header()?;
    Ok((u64::from(header_sectors(&header))+header.entries.iter().filter(|e|e.is_file()).map(|e|u64::from(sectors_for_len(e.len))).sum::<u64>())*SECTOR_SIZE as u64)
}

fn list_dir_with_header(header: &Header, dir: &str, out: &mut [NodeMeta]) -> Result<usize, FsError> {
    let mut count = 0usize;
    let mut idx = 0usize;
    while idx < MAX_ENTRIES && count < out.len() {
        let entry = header.entries[idx];
        if entry.is_empty() {
            idx += 1;
            continue;
        }

        let path = path_from_bytes(&entry.path);
        if let Some(name) = immediate_child_name(path, dir) {
            out[count] = NodeMeta {
                name: encode_name(name),
                len: entry.len,
                is_dir: entry.is_dir(),
            };
            count += 1;
        }
        idx += 1;
    }
    Ok(count)
}

fn immediate_child_name<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    if path == "/" {
        return None;
    }

    if dir == "/" {
        if !path.starts_with('/') {
            return None;
        }
        let rest = &path[1..];
        if rest.is_empty() || rest.contains('/') {
            return None;
        }
        return Some(rest);
    }

    if !path.starts_with(dir) {
        return None;
    }
    let suffix = &path[dir.len()..];
    if !suffix.starts_with('/') {
        return None;
    }
    let rest = &suffix[1..];
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    Some(rest)
}

fn is_path_under(path: &str, parent: &str) -> bool {
    if !path.starts_with(parent) {
        return false;
    }

    let suffix = &path[parent.len()..];
    suffix.starts_with('/')
}

fn read_header()->Result<LockedGuard<'static,Header>,FsError>{
    let mut header = FS_HEADER.lock();
    let key=fs_cache_key();
    if FS_CACHE_VALID.load(Ordering::Acquire)&&FS_CACHE_KEY.load(Ordering::Relaxed)==key {
        let cached=FS_CACHE.lock();header.entry_count=cached.entry_count;header.legacy=cached.legacy;header.v8=cached.v8;header.entries.copy_from_slice(&cached.entries);return Ok(header);
    }
    let mut input=MetaReader::new()?;
    let mut magic=[0u8;8];input.take(&mut magic)?;
    let legacy=&magic==MAGIC;let v8=&magic==MAGIC_V8;
    if !legacy&&!v8&&&magic!=MAGIC_V9{return Err(FsError::Io);}
    let max=if legacy{LEGACY_MAX_ENTRIES}else if v8{V8_MAX_ENTRIES}else{MAX_ENTRIES};
    let path_size=if legacy{LEGACY_PATH_LEN}else{PATH_LEN};
    let mut count=[0u8;2];input.take(&mut count)?;
    let entry_count=u16::from_le_bytes(count);
    if entry_count as usize>max{return Err(FsError::Io);}
    let mut reserved=[0u8;6];input.take(&mut reserved)?;
    // Read directly INTO static storage. Assigning Header::EMPTY or returning
    // Header by value would create another huge stack temporary.
    header.legacy = legacy;header.v8=v8;
    header.entry_count = entry_count;
    for entry in header.entries.iter_mut() { *entry = Entry::EMPTY; }
    let mut occupied=0usize;
    let first=if legacy{LEGACY_HEADER_SECTORS}else if v8{V8_HEADER_SECTORS}else{HEADER_SECTORS};
    for entry in &mut header.entries[..max]{
        input.take(&mut entry.path[..path_size])?;
        let mut kind=[0u8;1];input.take(&mut kind)?;entry.kind=kind[0];
        let mut number=[0u8;4];input.take(&mut number)?;entry.start_sector=u32::from_le_bytes(number);
        input.take(&mut number)?;entry.len=u32::from_le_bytes(number);
        if !matches!(entry.kind,0|ENTRY_KIND_DIR|ENTRY_KIND_FILE){return Err(FsError::Io);}
        if entry.kind!=0 {
            occupied+=1;
            if entry.path[0]!=b'/' {return Err(FsError::Io);}
            if entry.kind==ENTRY_KIND_DIR && (entry.start_sector!=0||entry.len!=0){return Err(FsError::Io);}
            if entry.kind==ENTRY_KIND_FILE && entry.len>0
                && (entry.start_sector < first || entry.start_sector.checked_add(sectors_for_len(entry.len)).map_or(true,|end|end>fs_limit())){return Err(FsError::Io);}
        }
    }
    if occupied!=entry_count as usize{return Err(FsError::Io);}
    cache_header(&header,key);
    Ok(header)
}
fn cache_header(h:&Header,key:u8){let mut cached=FS_CACHE.lock();cached.entry_count=h.entry_count;cached.legacy=h.legacy;cached.v8=h.v8;cached.entries.copy_from_slice(&h.entries);FS_CACHE_KEY.store(key,Ordering::Relaxed);FS_CACHE_VALID.store(true,Ordering::Release);}
fn write_header(header:&Header)->Result<(),FsError>{
    let max=capacity(header);
    FS_CACHE_VALID.store(false,Ordering::Release);
    let path_size=if header.legacy{LEGACY_PATH_LEN}else{PATH_LEN};
    if header.entry_count as usize>max{return Err(FsError::NoSpace);}
    if header.legacy && header.entries[LEGACY_MAX_ENTRIES..].iter().any(|e|!e.is_empty()){return Err(FsError::NoSpace);}
    let mut output=MetaWriter::new();
    output.push(if header.legacy{MAGIC}else if header.v8{MAGIC_V8}else{MAGIC_V9})?;
    output.push(&header.entry_count.to_le_bytes())?;output.push(&[0u8;6])?;
    for entry in &header.entries[..max]{
        if header.legacy && entry.path[LEGACY_PATH_LEN..].iter().any(|&v|v!=0){return Err(FsError::InvalidName);}
        output.push(&entry.path[..path_size])?;
        output.push(&[entry.kind])?;
        output.push(&entry.start_sector.to_le_bytes())?;
        output.push(&entry.len.to_le_bytes())?;
    }
    output.finish(header_sectors(header))?;
    cache_header(header,fs_cache_key());FS_REVISION.fetch_add(1,Ordering::AcqRel);Ok(())
}


fn verify_header_roundtrip() -> Result<(), FsError> {
    FS_CACHE_VALID.store(false,Ordering::Release);
    let h = read_header()?;
    if h.entry_count as usize <= MAX_ENTRIES { Ok(()) } else { Err(FsError::Io) }
}

fn first_empty_index(header:&Header,path:&str)->Option<usize>{
    let range=if header.legacy||header.v8{0..capacity(header)}else if boot_path(path){0..BOOT_RESERVED_ENTRIES}else{BOOT_RESERVED_ENTRIES..MAX_ENTRIES};
    range.into_iter().find(|&i|header.entries[i].is_empty())
}

fn find_entry_index(header: &Header, path: &str) -> Option<usize> {
    let mut idx = 0usize;
    while idx < MAX_ENTRIES {
        let entry = header.entries[idx];
        if !entry.is_empty() && path_from_bytes(&entry.path) == path {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn next_free_sector(header: &Header) -> u32 {
    let mut max_end = header_sectors(header);
    let mut idx = 0usize;
    while idx < MAX_ENTRIES {
        let entry = header.entries[idx];
        if !entry.is_empty() && entry.is_file() && entry.len > 0 {
            let end = entry.start_sector.saturating_add(sectors_for_len(entry.len));
            if end > max_end {
                max_end = end;
            }
        }
        idx += 1;
    }
    max_end
}

fn sectors_for_len(len: u32) -> u32 {
    len.div_ceil(SECTOR_SIZE as u32)
}

fn normalize_abs_path(path: &str) -> Result<&str, FsError> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' || bytes.len() > PATH_LEN {
        return Err(FsError::InvalidName);
    }
    if path != "/" && bytes[bytes.len() - 1] == b'/' {
        return Err(FsError::InvalidName);
    }
    if path.contains("//") || path.contains(' ') || path.contains('\\') {
        return Err(FsError::InvalidName);
    }
    Ok(path)
}

fn parent_path(path: &str) -> &str {
    if path == "/" {
        return "/";
    }
    let bytes = path.as_bytes();
    let mut idx = bytes.len();
    while idx > 0 {
        idx -= 1;
        if bytes[idx] == b'/' {
            return if idx == 0 { "/" } else { &path[..idx] };
        }
    }
    "/"
}

fn encode_name(name: &str) -> [u8; PATH_LEN] {
    let mut out = [0u8; PATH_LEN];
    let bytes = name.as_bytes();
    let take = min(bytes.len(), PATH_LEN);
    out[..take].copy_from_slice(&bytes[..take]);
    out
}

fn encode_path(path: &str) -> [u8; PATH_LEN] {
    encode_name(path)
}

fn path_from_bytes(path: &[u8; PATH_LEN]) -> &str {
    let mut end = 0usize;
    while end < path.len() && path[end] != 0 {
        end += 1;
    }
    core::str::from_utf8(&path[..end]).unwrap_or("/")
}

fn read_sector(lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), FsError> {
    if lba >= MAX_FS_SECTORS { return Err(FsError::Io); }
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) {
        let idx = lba as usize;
        if idx >= RAM_FALLBACK_SECTORS { return Err(FsError::Io); }
        unsafe {
            let src = core::ptr::addr_of!(RAM_FALLBACK_DISK) as *const u8;
            core::ptr::copy_nonoverlapping(src.add(idx * SECTOR_SIZE), out.as_mut_ptr(), SECTOR_SIZE);
        }
        return Ok(());
    }
    if crate::ahci::is_active() {
        if !AHCI_FS_WRITE_UNLOCKED.load(Ordering::SeqCst) {
            return Err(FsError::NoDisk);
        }
        return if crate::ahci::read_sector(u64::from(lba.saturating_add(STORAGE_LBA_BASE)), out) { Ok(()) } else { Err(FsError::Io) };
    }
    read_sector_ata(lba.saturating_add(STORAGE_LBA_BASE), out)
}

fn read_sector_ata(lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), FsError> {
    if !poll_not_busy() {
        return Err(FsError::NoDisk);
    }

    select_drive_lba(lba)?;
    let io_base = ata_io_base();

    outb(io_base + 2, 1);
    outb(io_base + 3, (lba & 0xFF) as u8);
    outb(io_base + 4, ((lba >> 8) & 0xFF) as u8);
    outb(io_base + 5, ((lba >> 16) & 0xFF) as u8);
    outb(io_base + 7, ATA_CMD_READ);

    if !poll_drq() {
        return Err(FsError::Io);
    }

    let mut data_port: Port<u16> = Port::new(ata_io_base());
    let mut idx = 0usize;
    while idx < SECTOR_SIZE {
        let word = unsafe { data_port.read() };
        out[idx] = (word & 0xFF) as u8;
        out[idx + 1] = (word >> 8) as u8;
        idx += 2;
    }

    Ok(())
}

fn write_sector(lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), FsError> {
    if lba<HEADER_SECTORS{FS_CACHE_VALID.store(false,Ordering::Release);}
    if lba >= MAX_FS_SECTORS { return Err(FsError::NoSpace); }
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst) {
        let idx = lba as usize;
        if idx >= RAM_FALLBACK_SECTORS { return Err(FsError::NoSpace); }
        unsafe {
            let dst = core::ptr::addr_of_mut!(RAM_FALLBACK_DISK) as *mut u8;
            core::ptr::copy_nonoverlapping(data.as_ptr(), dst.add(idx * SECTOR_SIZE), SECTOR_SIZE);
        }
        return Ok(());
    }
    if crate::ahci::is_active() {
        if !AHCI_FS_WRITE_UNLOCKED.load(Ordering::SeqCst) {
            return Err(FsError::NoDisk);
        }
        return if crate::ahci::write_sector_verified(u64::from(lba.saturating_add(STORAGE_LBA_BASE)), data) { Ok(()) } else { Err(FsError::Io) };
    }
    write_sector_ata(lba.saturating_add(STORAGE_LBA_BASE), data)
}

fn write_sector_ata(lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), FsError> {
    if !poll_not_busy() {
        return Err(FsError::NoDisk);
    }

    select_drive_lba(lba)?;
    let io_base = ata_io_base();

    outb(io_base + 2, 1);
    outb(io_base + 3, (lba & 0xFF) as u8);
    outb(io_base + 4, ((lba >> 8) & 0xFF) as u8);
    outb(io_base + 5, ((lba >> 16) & 0xFF) as u8);
    outb(io_base + 7, ATA_CMD_WRITE);

    if !poll_drq() {
        return Err(FsError::Io);
    }

    let mut data_port: Port<u16> = Port::new(ata_io_base());
    let mut idx = 0usize;
    while idx < SECTOR_SIZE {
        let word = u16::from(data[idx]) | (u16::from(data[idx + 1]) << 8);
        unsafe { data_port.write(word) };
        idx += 2;
    }

    outb(ata_io_base() + 7, ATA_CMD_FLUSH);
    if !poll_ready() {
        return Err(FsError::Io);
    }

    Ok(())
}

fn ata_io_base() -> u16 {
    match ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) {
        0 | 1 => ATA_PRIMARY_IO_BASE,
        _ => ATA_SECONDARY_IO_BASE,
    }
}

fn ata_alt_status() -> u16 {
    match ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) {
        0 | 1 => ATA_PRIMARY_ALT_STATUS,
        _ => ATA_SECONDARY_ALT_STATUS,
    }
}

fn select_drive_lba(lba: u32) -> Result<(), FsError> {
    let base = if (ACTIVE_ATA_DRIVE.load(Ordering::SeqCst) & 1) == 0 { ATA_DRIVE_MASTER } else { ATA_DRIVE_SLAVE };
    let head = base | (((lba >> 24) & 0x0F) as u8);
    outb(ata_io_base() + 6, head);
    ata_400ns_delay();
    if !poll_not_busy() {
        return Err(FsError::NoDisk);
    }
    Ok(())
}

fn poll_not_busy() -> bool {
    let mut i = 0usize;
    while i < ATA_TIMEOUT {
        let status = inb(ata_io_base() + 7);
        // Floating ATA bus: 0xFF means no device decoded the port. Treat it as
        // NoDisk immediately instead of waiting and later showing a misleading
        // I/O failure.
        if status == 0xFF { return false; }
        if (status & ATA_STATUS_BSY) == 0 {
            return true;
        }
        i += 1;
    }
    false
}

fn poll_drq() -> bool {
    let mut i = 0usize;
    while i < ATA_TIMEOUT {
        let status = inb(ata_io_base() + 7);
        if status == 0xFF { return false; }
        if (status & ATA_STATUS_ERR) != 0 || (status & ATA_STATUS_DF) != 0 {
            return false;
        }
        if (status & ATA_STATUS_BSY) == 0 && (status & ATA_STATUS_DRQ) != 0 {
            return true;
        }
        i += 1;
    }
    false
}

fn poll_ready() -> bool {
    let mut i = 0usize;
    while i < ATA_TIMEOUT {
        let status = inb(ata_io_base() + 7);
        if status == 0xFF { return false; }
        if (status & ATA_STATUS_ERR) != 0 || (status & ATA_STATUS_DF) != 0 {
            return false;
        }
        if (status & ATA_STATUS_BSY) == 0 && (status & ATA_STATUS_RDY) != 0 {
            return true;
        }
        i += 1;
    }
    false
}


fn ata_400ns_delay() {
    let mut port: Port<u8> = Port::new(ata_alt_status());
    let _ = unsafe { port.read() };
    let _ = unsafe { port.read() };
    let _ = unsafe { port.read() };
    let _ = unsafe { port.read() };
}

fn inb(port: u16) -> u8 {
    let mut p: Port<u8> = Port::new(port);
    unsafe { p.read() }
}

fn inw(port: u16) -> u16 {
    let mut p: Port<u16> = Port::new(port);
    unsafe { p.read() }
}

fn outb(port: u16, value: u8) {
    let mut p: Port<u8> = Port::new(port);
    unsafe { p.write(value) };
}

/// FluentWave Explorer: rename/move within the active KosmFS volume.
/// Validate ALL renamed paths before committing the header; never implement a
/// move by a truncated directory copy followed by deletion of the source.
/// This is not a journaled transaction against sudden power loss.
pub fn rename_path_checked(src: &str, dst: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let src=normalize_abs_path(src)?;let dst=normalize_abs_path(dst)?;
    if src=="/"||dst=="/" {return Err(FsError::InvalidName);}
    if src==dst {return Ok(());}
    let original=read_header()?;
    let mut header=working_header(&original);
    let source=find_entry_index(&header,&src).ok_or(FsError::NotFound)?;
    if find_entry_index(&header,&dst).is_some(){return Err(FsError::AlreadyExists);}
    let parent=parent_path(&dst);
    if parent!="/" {let i=find_entry_index(&header,parent).ok_or(FsError::NotFound)?;if !header.entries[i].is_dir(){return Err(FsError::NotDirectory);}}
    if header.entries[source].is_dir() && dst.starts_with(src)
        && dst.as_bytes().get(src.len())==Some(&b'/') {return Err(FsError::InvalidName);}
    if header.legacy && dst.len()>LEGACY_PATH_LEN{return Err(FsError::InvalidName);}
    if boot_path(src)||boot_path(dst)||src=="/SYSTEM"||src=="/SYSTEM/64"{return Err(FsError::InvalidName);}
    let old=&original.entries;
    for i in 0..MAX_ENTRIES {
        if old[i].is_empty(){continue;}
        let path=path_from_bytes(&old[i].path);
        let belongs=path==src || (path.starts_with(src)&&path.as_bytes().get(src.len())==Some(&b'/'));
        if !belongs{continue;}
        let suffix=&path.as_bytes()[src.len()..];
        if dst.len()+suffix.len()>if header.legacy{LEGACY_PATH_LEN}else{PATH_LEN} {return Err(FsError::InvalidName);}
        let mut bytes=[0u8;PATH_LEN];bytes[..dst.len()].copy_from_slice(dst.as_bytes());bytes[dst.len()..dst.len()+suffix.len()].copy_from_slice(suffix);
        let new_path=core::str::from_utf8(&bytes[..dst.len()+suffix.len()]).map_err(|_|FsError::InvalidName)?;
        for j in 0..MAX_ENTRIES {if !old[j].is_empty() && path_from_bytes(&old[j].path)==new_path {return Err(FsError::AlreadyExists);}}
        header.entries[i].path=encode_path(new_path);
    }
    write_header(&header)
}



/// Copy a complete file/directory tree inside the active volume without
/// overwriting existing paths. Plan every entry before data writes; publish
/// the new directory entries only after every copied sector verifies.
/// As with the original KosmFS, header writes are NOT power-loss journaled.
pub fn copy_path_checked(src: &str, dst: &str) -> Result<(), FsError> {
    ensure_storage_alive();
    let src=normalize_abs_path(src)?;let dst=normalize_abs_path(dst)?;
    if src=="/"||src==dst||dst=="/"{return Err(FsError::InvalidName);}
    let original=read_header()?;
    let source=find_entry_index(&original,src).ok_or(FsError::NotFound)?;
    if find_entry_index(&original,dst).is_some(){return Err(FsError::AlreadyExists);}
    if original.entries[source].is_dir()&&dst.starts_with(src)&&dst.as_bytes().get(src.len())==Some(&b'/'){return Err(FsError::InvalidName);}
    let parent=parent_path(dst);
    if parent!="/"{let i=find_entry_index(&original,parent).ok_or(FsError::NotFound)?;if !original.entries[i].is_dir(){return Err(FsError::NotDirectory);}}
    let mut planned=working_header(&original);let mut sources=[usize::MAX;MAX_ENTRIES];
    for i in 0..MAX_ENTRIES{
        let e=original.entries[i];if e.is_empty(){continue;}
        let path=path_from_bytes(&e.path);
        if path!=src&&!(path.starts_with(src)&&path.as_bytes().get(src.len())==Some(&b'/')){continue;}
        let suffix=&path.as_bytes()[src.len()..];if dst.len()+suffix.len()>if original.legacy{LEGACY_PATH_LEN}else{PATH_LEN}{return Err(FsError::InvalidName);}
        let mut bytes=[0u8;PATH_LEN];bytes[..dst.len()].copy_from_slice(dst.as_bytes());bytes[dst.len()..dst.len()+suffix.len()].copy_from_slice(suffix);
        let target=core::str::from_utf8(&bytes[..dst.len()+suffix.len()]).map_err(|_|FsError::InvalidName)?;
        if find_entry_index(&planned,target).is_some(){return Err(FsError::AlreadyExists);}
        let slot=first_empty_index(&planned,target).ok_or(FsError::NoSpace)?;
        if e.is_file()&&e.len as usize>file_limit(target){return Err(FsError::NoSpace);}
        let count=if e.is_file(){sectors_for_len(e.len)}else{0};let start=if count==0{0}else{allocate_extent(&planned,count)?};
        let end=start.checked_add(count).ok_or(FsError::NoSpace)?;if end>MAX_FS_SECTORS{return Err(FsError::NoSpace);}
        if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst)&&end>RAM_FALLBACK_SECTORS as u32{return Err(FsError::NoSpace);}
        planned.entries[slot]=Entry{path:encode_path(target),kind:e.kind,start_sector:start,len:e.len};
        planned.entry_count=planned.entry_count.saturating_add(1);sources[slot]=i;
    }
    for slot in 0..MAX_ENTRIES{
        let from=sources[slot];if from==usize::MAX||!original.entries[from].is_file(){continue;}
        let a=original.entries[from];let b=planned.entries[slot];
        for sector in 0..sectors_for_len(a.len){let mut bytes=[0u8;SECTOR_SIZE];let mut check=[0u8;SECTOR_SIZE];
            read_sector(a.start_sector+sector,&mut bytes)?;write_sector(b.start_sector+sector,&bytes)?;
            read_sector(b.start_sector+sector,&mut check)?;if bytes!=check{return Err(FsError::Io);}
        }
    }
    write_header(&planned)
}

/// Read installed boot geometry, never write the preloader from WebUpdate.
pub fn read_installed_boot_sector(lba:u32,out:&mut[u8;512])->Result<(),FsError>{
    if RAM_FALLBACK_ACTIVE.load(Ordering::SeqCst)||lba>=BOOT_PAYLOAD_MAX_SECTORS{return Err(FsError::InvalidName);}
    if crate::ahci::is_active(){if crate::ahci::read_sector_stable(lba as u64,out){Ok(())}else{Err(FsError::Io)}}else{raw_read_sector_stable_from_drive(ACTIVE_ATA_DRIVE.load(Ordering::Relaxed),lba,out)}
}
pub fn update_flush()->Result<(),FsError>{if crate::ahci::is_active(){if crate::ahci::flush_cache(){Ok(())}else{Err(FsError::Io)}}else{Ok(())}}

pub fn is_v9_format()->Result<bool,FsError>{let h=read_header()?;Ok(!h.legacy&&!h.v8)}
