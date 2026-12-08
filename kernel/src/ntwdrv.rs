//! KosmOS native Realtek RTL8111/RTL8168 network driver - phase 2.4.
//!
//! v7.80.073 restores the early hardware probe used by the older working
//! network builds and makes PCI discovery deliberately exhaustive. The driver
//! caches an Ethernet candidate before native USB takeover, then reuses it for
//! the full Realtek/DMA initialization. The driver owns PCI binding, register access and physical DMA
//! descriptor rings.  `networkhandle.rs` owns Ethernet/ARP/IP/UDP/TCP.
//!
//! Design goals for the FUTRO S900:
//! - no heap allocation,
//! - 256-byte-or-better aligned descriptor rings,
//! - one page per packet buffer so a DMA buffer never crosses a virtual page,
//! - physical addresses are obtained from the active page tables,
//! - PCI bus mastering is enabled only after every descriptor/buffer address was
//!   translated successfully,
//! - interrupt mask stays disabled; KosmOS polls the rings from the main loop.
#![allow(dead_code)]

use core::sync::atomic::{compiler_fence, AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use x86_64::instructions::interrupts as cpu_interrupts;
use x86_64::instructions::port::Port;

// PCI CF8/CFC are a shared address/data pair, NOT independent CPU-local ports.
// Serialize accesses from the network probe across cores (and protect the pair
// from its own IRQ handlers). A concurrent scan used to corrupt device reads.


static LAN_RETRAIN_RESULT:AtomicU32=AtomicU32::new(0); // 0=untested,1=not applicable,2=recovered attempt,3=NIC visible
// One automatic recovery at boot plus at most one explicit `ntw rescan` retry.
// No repeated bus resets from browser requests or background polling.
static FUTRO_RECOVERY_COUNT:AtomicU32=AtomicU32::new(0);
static LAN_RECOVERY_STAGE:AtomicU32=AtomicU32::new(0); // 0=none 1=gate 2=D0 3=retrain 4=link toggle 5=bus reset 6=done
static LAN_LINK_BEFORE:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_LINK_AFTER:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_PM_BEFORE:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_PM_AFTER:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_LAST_CLOCK_OK:AtomicBool=AtomicBool::new(false);
static LAN_LAST_PRETRAIN_IDLE:AtomicBool=AtomicBool::new(false);
static LAN_ECAM_ID:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_ECAM_ROOT:AtomicU32=AtomicU32::new(0xffff_ffff);
static LAN_ECAM_PRESENT:AtomicBool=AtomicBool::new(false);
static NEXT_LATE_LINK_CHECK:AtomicU64=AtomicU64::new(0);
// A warm reboot can leave the RTL8111 PHY a little behind the MAC/DMA setup.
// Retry link training asynchronously, so normal boot stays fast.  At most one
// complete MAC/DMA reinitialization is attempted in the background.
static NEXT_LINK_SETTLE_TICK:AtomicU64=AtomicU64::new(0);
static LINK_REINIT_DONE:AtomicBool=AtomicBool::new(false);
// A failed first setup-time settle must rebuild the complete state once.
static INITIAL_LINK_RETRY:AtomicBool=AtomicBool::new(false);

// 8.1.8: Compare the very FIRST kernel-side CF8/CFC reads with the working
// standalone BIOS C-kernel (FUTRO S900: 00:04.0=15121022, 01:00.0=816810EC).
// Stage 0 is captured before framebuffer/GDT/paging/SMP/USB initialization.
// This is read-only PCI inspection: it never touches device BARs, Command,
// Link Control, Reset, or DMA. Configuration-address writes to CF8 are the
// required part of reading PCI configuration space (same mechanism as C).
const BOOT_PCI_STAGES:usize=8;
static BOOT_PCI_DONE:AtomicU32=AtomicU32::new(0);
static BOOT_PCI_NIC:[AtomicU32;BOOT_PCI_STAGES]=[const{AtomicU32::new(u32::MAX)};BOOT_PCI_STAGES];
static BOOT_PCI_ROOT:[AtomicU32;BOOT_PCI_STAGES]=[const{AtomicU32::new(u32::MAX)};BOOT_PCI_STAGES];
static BOOT_PCI_BUS:[AtomicU32;BOOT_PCI_STAGES]=[const{AtomicU32::new(u32::MAX)};BOOT_PCI_STAGES];
static BOOT_PCI_CAP:[AtomicU32;BOOT_PCI_STAGES]=[const{AtomicU32::new(u32::MAX)};BOOT_PCI_STAGES];
static BOOT_PCI_LINK:[AtomicU32;BOOT_PCI_STAGES]=[const{AtomicU32::new(u32::MAX)};BOOT_PCI_STAGES];
const BOOT_STAGE_NAMES:[&str;BOOT_PCI_STAGES]=[
    "ENTRY", "DISPLAY", "PAGING", "NETWORK", "SMP", "THERMAL", "USB", "STORAGE"
];

/// First operation of kernel_main. Use the exact CF8/CFC read style of the
/// successful standalone C diagnostic, before any other kernel subsystem runs.
/// This is deliberately NOT full NIC/DMA init: page-table/physical mapping
/// setup is required for that and cannot safely be skipped.
pub fn probe_at_kernel_entry() {
    cpu_interrupts::without_interrupts(|| {
        let mut a=Port::<u32>::new(0xcf8);
        let mut d=Port::<u32>::new(0xcfc);
        let mut read=|bus:u8,dev:u8,func:u8,off:u8| -> u32 {
            let addr=0x8000_0000u32|((bus as u32)<<16)|((dev as u32)<<11)
                |((func as u32)<<8)|((off as u32)&0xfc);
            unsafe {a.write(addr);d.read()}
        };
        let root=read(0,4,0,0);
        BOOT_PCI_ROOT[0].store(root,Ordering::SeqCst);
        BOOT_PCI_BUS[0].store(read(0,4,0,0x18),Ordering::SeqCst);
        // Root-port capability pointer 0x58 was verified by BOTH test kernels.
        // On a different chipset this telemetry is marked unavailable.
        if root==0x1512_1022 {
            BOOT_PCI_CAP[0].store(read(0,4,0,0x64),Ordering::SeqCst);
            BOOT_PCI_LINK[0].store(read(0,4,0,0x68),Ordering::SeqCst);
        }
        BOOT_PCI_NIC[0].store(read(1,0,0,0),Ordering::SeqCst);
        BOOT_PCI_DONE.fetch_or(1,Ordering::SeqCst);
    });
}

/// Take a read-only snapshot after an individual kernel startup phase.
/// A disappearing 01:00.0 can now be tied to an exact initialization phase.
pub fn capture_boot_pci_stage(stage:usize) {
    if stage==0 || stage>=BOOT_PCI_STAGES {return;}
    let root=pci_read_u32(0,4,0,0);
    BOOT_PCI_ROOT[stage].store(root,Ordering::SeqCst);
    BOOT_PCI_BUS[stage].store(pci_read_u32(0,4,0,0x18),Ordering::SeqCst);
    if root==0x1512_1022 {
        // PCIe capability begins at 0x58 on the measured FUTRO Root Port;
        // +0x0c is Link Capabilities, +0x10 is Link Control/Status.
        BOOT_PCI_CAP[stage].store(pci_read_u32(0,4,0,0x64),Ordering::SeqCst);
        BOOT_PCI_LINK[stage].store(pci_read_u32(0,4,0,0x68),Ordering::SeqCst);
    }
    BOOT_PCI_NIC[stage].store(pci_read_u32(1,0,0,0),Ordering::SeqCst);
    BOOT_PCI_DONE.fetch_or(1u32<<stage,Ordering::SeqCst);
}

/// Read-only PCI snapshot immediately before the legacy i8042 warm reset.
/// Do not reset the Realtek MAC or PCIe root port: keep the 8.1.8 baseline.
pub fn pre_reboot_pci_report() {
    let root = pci_read_u32(0,4,0,0);
    let nic = pci_read_u32(1,0,0,0);
    let buses = pci_read_u32(0,4,0,0x18);
    let (cap, link) = if root == 0x1512_1022 {
        (pci_read_u32(0,4,0,0x64),pci_read_u32(0,4,0,0x68))
    } else { (u32::MAX,u32::MAX) };
    crate::console::write_fmt(format_args!(
        "PRE-REBOOT PCI: NIC={:08X} root={:08X} buses={:08X} LCAP={:08X} LCTL/STS={:08X}\n",
        nic,root,buses,cap,link));
}

fn boot_pci_report() {
    let mask=BOOT_PCI_DONE.load(Ordering::SeqCst);
    crate::console::write_fmt(format_args!(
        "  8.1.8 PCI-Fruehdiagnose (C-Referenz: NIC=816810EC, Link=70110040):\n"));
    for stage in 0..BOOT_PCI_STAGES {
        if (mask&(1u32<<stage))==0 {continue;}
        crate::console::write_fmt(format_args!(
            "    {:7} NIC={:08X} root={:08X} buses={:08X} LCAP={:08X} LCTL/STS={:08X}\n",
            BOOT_STAGE_NAMES[stage],
            BOOT_PCI_NIC[stage].load(Ordering::SeqCst),
            BOOT_PCI_ROOT[stage].load(Ordering::SeqCst),
            BOOT_PCI_BUS[stage].load(Ordering::SeqCst),
            BOOT_PCI_CAP[stage].load(Ordering::SeqCst),
            BOOT_PCI_LINK[stage].load(Ordering::SeqCst)
        ));
    }
    if (mask&1)!=0 {
        let early=BOOT_PCI_NIC[0].load(Ordering::SeqCst);
        let now=pci_read_u32(1,0,0,0);
        if early==0x8168_10ec && now==u32::MAX {
            crate::console::write_fmt(format_args!(
                "  WARN: Realtek war bei Kernel-ENTRY sichtbar, ist spaeter verschwunden!\n"));
        } else if early==u32::MAX {
            crate::console::write_fmt(format_args!(
                "  HINWEIS: Realtek bereits bei Kernel-ENTRY unsichtbar; BIOS-Bootpfad untersuchen.\n"));
        }
    }
}

const REALTEK_VENDOR: u16 = 0x10EC;
const RTL8168_DEVICE: u16 = 0x8168;
const RTL8169_DEVICE: u16 = 0x8169;
const RTL8136_DEVICE: u16 = 0x8136;

const ACCESS_NONE: u32 = 0;
const ACCESS_IO: u32 = 1;
const ACCESS_MMIO: u32 = 2;

const REG_MAC0: u16 = 0x00;
const REG_TX_DESC_LO: u16 = 0x20;
const REG_TX_DESC_HI: u16 = 0x24;
const REG_CHIP_CMD: u16 = 0x37;
const REG_TX_POLL: u16 = 0x38;
const REG_INTR_MASK: u16 = 0x3C;
const REG_INTR_STATUS: u16 = 0x3E;
const REG_TX_CONFIG: u16 = 0x40;
const REG_RX_CONFIG: u16 = 0x44;
const REG_CFG9346: u16 = 0x50;
const REG_PHY_ACCESS: u16 = 0x60;
const REG_PHY_STATUS: u16 = 0x6C;
const REG_RX_MAX_SIZE: u16 = 0xDA;
const REG_CPLUS_CMD: u16 = 0xE0;
const REG_INTR_MITIGATE: u16 = 0xE2;
const REG_RX_DESC_LO: u16 = 0xE4;
const REG_RX_DESC_HI: u16 = 0xE8;
const REG_MAX_TX_PACKET: u16 = 0xEC;

const CMD_RESET: u8 = 0x10;
const CMD_RX_ENABLE: u8 = 0x08;
const CMD_TX_ENABLE: u8 = 0x04;
const TX_POLL_NORMAL: u8 = 0x40;
const CFG_UNLOCK: u8 = 0xC0;
const CFG_LOCK: u8 = 0x00;

const PHY_LINK_STATUS: u8 = 0x02;
const PHY_10: u8 = 0x04;
const PHY_100: u8 = 0x08;
const PHY_1000: u8 = 0x10;
const PHY_FULL_DUPLEX: u8 = 0x01;
const PHYAR_FLAG: u32 = 1 << 31;
const MII_BMSR: u8 = 1;
const BMSR_LINK_STATUS: u16 = 1 << 2;

const DESC_OWN: u32 = 1 << 31;
const DESC_EOR: u32 = 1 << 30;
const DESC_FS: u32 = 1 << 29;
const DESC_LS: u32 = 1 << 28;
const RX_ERROR_SUMMARY: u32 = 1 << 21;
const DESC_LEN_MASK: u32 = 0x3FFF;

const RX_DESC_COUNT: usize = 8;
const TX_DESC_COUNT: usize = 4;
const DMA_PAGE_SIZE: usize = 4096;
const PACKET_BUFFER_SIZE: usize = 2048;
const ETHERNET_MIN_FRAME_NO_FCS: usize = 60;
const ETHERNET_MAX_FRAME: usize = 1536;
const MAX_RX_PER_POLL: usize = 16;

const ERR_NONE: u32 = 0;
const ERR_UNSUPPORTED: u32 = 1;
const ERR_NO_BAR: u32 = 2;
const ERR_MMIO_MAP: u32 = 3;
const ERR_RESET_TIMEOUT: u32 = 4;
const ERR_BAD_MAC: u32 = 5;
const ERR_DMA_TRANSLATE: u32 = 6;
const ERR_DMA_REGISTER: u32 = 7;
const ERR_TX_BUSY: u32 = 8;

static DETECTED: AtomicBool = AtomicBool::new(false);
static SUPPORTED: AtomicBool = AtomicBool::new(false);
static INITIALIZED: AtomicBool = AtomicBool::new(false);
static EARLY_PROBED: AtomicBool = AtomicBool::new(false);
static SCAN_VALID_FUNCTIONS: AtomicU32 = AtomicU32::new(0);
static SCAN_NETWORK_FUNCTIONS: AtomicU32 = AtomicU32::new(0);
// PCI configuration sanity telemetry for the S900 01:00.0 Realtek function.
// Captured on every scan; read-only and safe even when the NIC is absent.
static PCI_HOST_BRIDGE_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_FUTRO_NIC_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_FUTRO_NIC_CLASS: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_EARLY_ROOTPORT_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_EARLY_ROOTPORT_BUSES: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_EARLY_NIC_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);
static PCI_POST_USB_NIC_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);

// PCI-to-PCI / PCIe bridge bus windows discovered in the exhaustive scan.
// Read-only: changing firmware-assigned bus numbers may disconnect storage,
// graphics, or USB devices, so this driver never rewrites them automatically.
#[derive(Clone,Copy)]
struct PciBridgeRoute {bdf:u32,id:u32,buses:u32,command:u32}
const EMPTY_PCI_BRIDGE:PciBridgeRoute=PciBridgeRoute{bdf:u32::MAX,id:0,buses:0,command:0};
struct PciBridgeRoutes {items:[PciBridgeRoute;12],count:usize,total:usize,bad:usize}
static PCI_BRIDGE_ROUTES:crate::sync::Locked<PciBridgeRoutes>=crate::sync::Locked::new(PciBridgeRoutes{
    items:[EMPTY_PCI_BRIDGE;12],count:0,total:0,bad:0,
});

static DMA_READY: AtomicBool = AtomicBool::new(false);
// Record the failing stage, virtual address and translated
// physical ring base make the FUTRO DMA problem diagnosable from `ntw`.
static DMA_STAGE: AtomicU32 = AtomicU32::new(0);
static DMA_BAD_VIRT: AtomicU64 = AtomicU64::new(0);
static DMA_RX_RING_PHYS: AtomicU64 = AtomicU64::new(0);
static DMA_TX_RING_PHYS: AtomicU64 = AtomicU64::new(0);
static LINK_UP: AtomicBool = AtomicBool::new(false);
static BDF: AtomicU32 = AtomicU32::new(u32::MAX);
static PCI_ID: AtomicU32 = AtomicU32::new(0xffff_ffff);
static ACCESS_KIND: AtomicU32 = AtomicU32::new(ACCESS_NONE);
static REG_BASE: AtomicU64 = AtomicU64::new(0);
static MAC_PACKED: AtomicU64 = AtomicU64::new(0);
static PHY_STATUS: AtomicU32 = AtomicU32::new(0);
static MDIO_LINK_UP: AtomicBool = AtomicBool::new(false);
static LAST_MDIO_PROBE_TICK: AtomicU64 = AtomicU64::new(u64::MAX);
// A valid received Ethernet frame is definitive proof that the physical link is up,
// even on RTL8111E revisions whose shortcut PHY status byte is occasionally stale.
static LAST_RX_LINK_TICK: AtomicU64 = AtomicU64::new(u64::MAX);
static LAST_ERROR: AtomicU32 = AtomicU32::new(ERR_NONE);
static RX_CURSOR: AtomicUsize = AtomicUsize::new(0);
static TX_CURSOR: AtomicUsize = AtomicUsize::new(0);
static RX_HW_FRAMES: AtomicU64 = AtomicU64::new(0);
static RX_HW_BAD: AtomicU64 = AtomicU64::new(0);
static TX_HW_FRAMES: AtomicU64 = AtomicU64::new(0);
static TX_HW_BUSY: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct RtlDescriptor {
    opts1: u32,
    opts2: u32,
    addr: u64,
}

const EMPTY_DESC: RtlDescriptor = RtlDescriptor { opts1: 0, opts2: 0, addr: 0 };

// The controller requires the descriptor ring to start on a 256-byte boundary.
// A page alignment also makes translation/debugging simple.
#[repr(C, align(4096))]
struct DescriptorPage {
    desc: [RtlDescriptor; RX_DESC_COUNT],
    _padding: [u8; DMA_PAGE_SIZE - RX_DESC_COUNT * core::mem::size_of::<RtlDescriptor>()],
}

#[repr(C, align(4096))]
struct TxDescriptorPage {
    desc: [RtlDescriptor; TX_DESC_COUNT],
    _padding: [u8; DMA_PAGE_SIZE - TX_DESC_COUNT * core::mem::size_of::<RtlDescriptor>()],
}

#[repr(C, align(4096))]
struct RxBufferPages {
    bytes: [[u8; DMA_PAGE_SIZE]; RX_DESC_COUNT],
}

#[repr(C, align(4096))]
struct TxBufferPages {
    bytes: [[u8; DMA_PAGE_SIZE]; TX_DESC_COUNT],
}

static mut RX_RING: DescriptorPage = DescriptorPage {
    desc: [EMPTY_DESC; RX_DESC_COUNT],
    _padding: [0; DMA_PAGE_SIZE - RX_DESC_COUNT * core::mem::size_of::<RtlDescriptor>()],
};
static mut TX_RING: TxDescriptorPage = TxDescriptorPage {
    desc: [EMPTY_DESC; TX_DESC_COUNT],
    _padding: [0; DMA_PAGE_SIZE - TX_DESC_COUNT * core::mem::size_of::<RtlDescriptor>()],
};
static mut RX_BUFFERS: RxBufferPages = RxBufferPages { bytes: [[0; DMA_PAGE_SIZE]; RX_DESC_COUNT] };
static mut TX_BUFFERS: TxBufferPages = TxBufferPages { bytes: [[0; DMA_PAGE_SIZE]; TX_DESC_COUNT] };

#[derive(Clone, Copy, Debug)]
pub struct NetworkStatus {
    pub detected: bool,
    pub supported: bool,
    pub initialized: bool,
    pub dma_ready: bool,
    pub link_up: bool,
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub mac: [u8; 6],
    pub speed_mbps: u16,
    pub full_duplex: bool,
    pub error_code: u32,
    pub rx_frames: u64,
    pub rx_bad: u64,
    pub tx_frames: u64,
    pub tx_busy: u64,
}

fn pci_read_u32(bus:u8,slot:u8,func:u8,offset:u8)->u32{crate::pci::read_u32(bus,slot,func,offset)}

// PCI-SIG CRS (Configuration Request Retry Status) uses vendor 0001/device
// FFFF and is NOT a discovered endpoint; it means "retry later".
fn pci_id_is_present(id:u32)->bool{
    let vendor=(id&0xffff) as u16;
    id!=u32::MAX && vendor!=0 && vendor!=0xffff && vendor!=0x0001
}


// Legacy PCI capabilities occupy the first 256 bytes of config space.
// Walk the linked list instead of treating PCIe capability offset as fixed.
fn pci_capability(bus:u8, slot:u8, func:u8, wanted:u8)->Option<u8>{
    let hdr=pci_read_u32(bus,slot,func,0x04);
    if ((hdr>>16)&0x10)==0 { return None; } // PCI Status: Capabilities List
    let mut ptr=(pci_read_u32(bus,slot,func,0x34)&0xFC) as u8;
    for _ in 0..48 {
        if ptr<0x40 || ptr>0xFC { return None; }
        let entry=pci_read_u32(bus,slot,func,ptr);
        if (entry&0xff)as u8==wanted { return Some(ptr); }
        let next=((entry>>8)&0xFC)as u8;
        if next==0 || next==ptr { return None; }
        ptr=next;
    }
    None
}
fn pcie_capability(bus:u8,slot:u8,func:u8)->Option<u8>{
    pci_capability(bus,slot,func,0x10)
}
fn pcie_link_status(bus:u8,slot:u8,func:u8)->Option<(u16,u16)>{
    let cap=pcie_capability(bus,slot,func)?;
    let reg=pci_read_u32(bus,slot,func,cap.wrapping_add(0x10));
    if reg==0xffff_ffff{return None;}
    Some((reg as u16,(reg>>16)as u16))
}

// Store raw Link Control/Status DWORD for diagnostics, not an inferred speed.
fn futro_sample_link() -> u32 {
    let Some(cap)=pcie_capability(0,4,0) else { return 0xffff_ffff; };
    if cap > 0xec { return 0xffff_ffff; }
    pci_read_u32(0,4,0,cap+0x10)
}

// PCIe wait steps use the PIT hardware clock, including before IRQ0 starts.
// The routine returns false if the counter stops; never reset a bridge on
// guessed CPU-cycle timing.
fn recovery_delay(ms:u32)->bool {
    let ok=crate::interrupts::pci_probe_wait_ms(ms);
    LAN_LAST_CLOCK_OK.store(ok,Ordering::SeqCst);
    ok
}

fn futro_link_status_bits() -> Option<u16> {
    pcie_link_status(0,4,0).map(|(_,s)|s)
}

// Link-training bit 11 must clear before requesting retraining. When no
// device is present, only a bounded observation is appropriate.
fn futro_wait_training_idle(timeout_ms:u32)->bool {
    let mut passed=0;
    loop {
        let Some(s)=futro_link_status_bits() else{return false;};
        if (s&(1<<11))==0 {return true;}
        if passed>=timeout_ms {return false;}
        if !recovery_delay(10) {return false;}
        passed+=10;
    }
}

fn futro_wait_for_nic_or_link(timeout_ms:u32)->bool {
    let mut passed=0u32;
    loop {
        if futro_nic_is_visible() {return true;}
        let raw=futro_sample_link();
        LAN_LINK_AFTER.store(raw,Ordering::SeqCst);
        // Even a live DLL requires a config-accessible endpoint before this
        // routine succeeds. Caller separately handles DLL-active anomaly.
        if passed>=timeout_ms {break;}
        if !recovery_delay(10) {break;}
        passed+=10;
    }
    futro_nic_is_visible()
}

fn futro_dll_active() -> bool {
    futro_link_status_bits().map_or(false,|s|s&(1<<13)!=0)
}

// Link width/speed must not exceed the Root Port's advertised capabilities.
// A 0x1900 status on a max-x1 port is NOT evidence of an x16 connection.
fn futro_link_status_inconsistent()->bool {
    let Some(cap)=pcie_capability(0,4,0) else {return true;};
    if cap>0xec{return true;}
    let max=pci_read_u32(0,4,0,cap+0x0c);
    let Some((_control,link))=pcie_link_status(0,4,0) else {return true;};
    if max==u32::MAX{return true;}
    let max_width=(max>>4)&0x3f;
    let width=(link>>4)&0x3f;
    let speed=link&0x0f;
    width>max_width as u16 || (speed==0 && width!=0) || speed>6
}

#[inline]
fn futro_nic_is_visible()->bool {
    let id=pci_read_u32(1,0,0,0);
    pci_id_is_present(id)
}

// A narrow *automatic* link-recovery path for the FUTRO S900 / Fujitsu D3003.
// The onboard RTL8111/8168 is attached to AMD 1022:1512 at 00:04.0, bus 01.
// It cannot respond to PCI config-space reads while this root port's link is
// disabled/untrained. The original recovery rejected the FUTRO's anomalous
// 'speed=0, width=16' value, so it never tried to bring the NIC back.
//
// Do not touch arbitrary bridges or populated buses. A populated bus is never
// reset. No vendor-specific undocumented chipset writes are used.
fn recover_futro_onboard_pcie()->bool {
    const BUS:u8=0; const SLOT:u8=4; const FUNCTION:u8=0;
    const ROOT_PORT:u32=0x1512_1022;
    LAN_RECOVERY_STAGE.store(1,Ordering::SeqCst);
    LAN_LAST_PRETRAIN_IDLE.store(false,Ordering::SeqCst);
    LAN_LAST_CLOCK_OK.store(false,Ordering::SeqCst);
    LAN_LINK_BEFORE.store(futro_sample_link(),Ordering::SeqCst);
    LAN_LINK_AFTER.store(LAN_LINK_BEFORE.load(Ordering::SeqCst),Ordering::SeqCst);
    LAN_PM_BEFORE.store(0xffff_ffff,Ordering::SeqCst);
    LAN_PM_AFTER.store(0xffff_ffff,Ordering::SeqCst);

    // Do not manipulate an unknown port or any populated secondary bus.
    if pci_read_u32(BUS,SLOT,FUNCTION,0)!=ROOT_PORT {
        LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
    }
    let class=pci_read_u32(BUS,SLOT,FUNCTION,0x08);
    let buses=pci_read_u32(BUS,SLOT,FUNCTION,0x18);
    if ((class>>16)&0xffff)!=0x0604 || (buses&0x00ff_ffff)!=0x0001_0100 {
        LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
    }
    for slot in 0..32u8 {for func in 0..8u8 {
        let id=pci_read_u32(1,slot,func,0);
        if pci_id_is_present(id) {
            LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
        }
    }}
    let Some(cap)=pcie_capability(BUS,SLOT,FUNCTION) else {
        LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
    };
    if cap>0xec {LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;}
    let Some((_ctrl,status))=pcie_link_status(BUS,SLOT,FUNCTION) else {
        LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
    };
    // Never reset a DLL-active port even if config accesses to NIC fail.
    if status&(1<<13)!=0 {
        LAN_RETRAIN_RESULT.store(5,Ordering::SeqCst);return false;
    }
    LAN_RETRAIN_RESULT.store(2,Ordering::SeqCst);
    LAN_RECOVERY_STAGE.store(2,Ordering::SeqCst);

    // PCI PMCSR D0 transition, preserving PME_Status W1C bit.
    if let Some(pm)=pci_capability(BUS,SLOT,FUNCTION,0x01){
        let pmcsr=pm.wrapping_add(4);
        if pmcsr<=0xfc{
            let reg=pci_read_u32(BUS,SLOT,FUNCTION,pmcsr);
            let old=if pmcsr&2!=0 {(reg>>16) as u16} else {reg as u16};
            LAN_PM_BEFORE.store(old as u32,Ordering::SeqCst);
            if old&3!=0 {crate::pci::write_u16(BUS,SLOT,FUNCTION,pmcsr,old & !0x8003);}
            let reg=pci_read_u32(BUS,SLOT,FUNCTION,pmcsr);
            let new=if pmcsr&2!=0 {(reg>>16) as u16} else {reg as u16};
            LAN_PM_AFTER.store(new as u32,Ordering::SeqCst);
            if new&3!=0 {LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;}
        }
    }
    if !recovery_delay(10) {LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;}

    // A training link must reach idle BEFORE retrain. If it never reaches
    // idle, do not stack resets on top of an in-progress state.
    LAN_RECOVERY_STAGE.store(3,Ordering::SeqCst);
    let idle=futro_wait_training_idle(200);
    LAN_LAST_PRETRAIN_IDLE.store(idle,Ordering::SeqCst);
    if !idle {
        LAN_LINK_AFTER.store(futro_sample_link(),Ordering::SeqCst);
        LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;
    }
    if futro_dll_active() {LAN_RETRAIN_RESULT.store(5,Ordering::SeqCst);return false;}

    let lc=cap+0x10;
    // Preserve ASPM and Link Control bits other than Retrain and Link Disable.
    crate::pci::update_u16(BUS,SLOT,FUNCTION,lc,1<<5,1<<4);
    if futro_wait_for_nic_or_link(250) {
        LAN_RETRAIN_RESULT.store(3,Ordering::SeqCst);LAN_RECOVERY_STAGE.store(6,Ordering::SeqCst);return true;
    }
    if futro_dll_active() {LAN_RETRAIN_RESULT.store(5,Ordering::SeqCst);return false;}
    // If config reads report an impossible x16 link on a max-x1 port, don't
    // execute destructive Link Disable or bus reset based on those bad reads.
    if futro_link_status_inconsistent() {
        LAN_RETRAIN_RESULT.store(6,Ordering::SeqCst);return false;
    }
    // A still-training link should not be reset again.
    if !futro_wait_training_idle(200) {
        LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;
    }

    // Only on the exact S900 empty port; enforce a measured disable interval.
    LAN_RECOVERY_STAGE.store(4,Ordering::SeqCst);
    crate::pci::update_u16(BUS,SLOT,FUNCTION,lc,1<<4,0);
    if !recovery_delay(100){LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;}
    crate::pci::update_u16(BUS,SLOT,FUNCTION,lc,0,1<<4);
    if futro_wait_for_nic_or_link(250) {
        LAN_RETRAIN_RESULT.store(3,Ordering::SeqCst);LAN_RECOVERY_STAGE.store(6,Ordering::SeqCst);return true;
    }
    if futro_dll_active() {LAN_RETRAIN_RESULT.store(5,Ordering::SeqCst);return false;}
    if !futro_wait_training_idle(200) {LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;}

    // Secondary-bus reset is the LAST resort, only on the still-empty bus.
    for slot in 0..32u8 {for func in 0..8u8 {
        let id=pci_read_u32(1,slot,func,0);
        if pci_id_is_present(id) {
            LAN_RETRAIN_RESULT.store(1,Ordering::SeqCst);return false;
        }
    }}
    LAN_RECOVERY_STAGE.store(5,Ordering::SeqCst);
    crate::pci::update_u16(BUS,SLOT,FUNCTION,0x3e,1<<6,0);
    if !recovery_delay(100) {
        // A timeout should not leave the bridge reset asserted.
        crate::pci::update_u16(BUS,SLOT,FUNCTION,0x3e,0,1<<6);
        LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;
    }
    crate::pci::update_u16(BUS,SLOT,FUNCTION,0x3e,0,1<<6);
    // Linux PCI bridge reset behavior: device config space may need >=100ms
    // after deasserting the secondary reset. Avoid premature all-ones reads.
    if !recovery_delay(100) {LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);return false;}
    if futro_wait_for_nic_or_link(500){
        LAN_RETRAIN_RESULT.store(3,Ordering::SeqCst);LAN_RECOVERY_STAGE.store(6,Ordering::SeqCst);return true;
    }
    LAN_RETRAIN_RESULT.store(4,Ordering::SeqCst);false
}

fn pci_update_command_bits(bus:u8,slot:u8,func:u8,set_bits:u16,clear_bits:u16){crate::pci::update_u16(bus,slot,func,0x04,set_bits,clear_bits);}

fn encode_bdf(bus: u8, slot: u8, func: u8) -> u32 {
    ((bus as u32) << 16) | ((slot as u32) << 8) | func as u32
}

fn decode_bdf(v: u32) -> (u8, u8, u8) {
    (((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
}

fn is_supported_realtek(device: u16) -> bool {
    matches!(device, RTL8168_DEVICE | RTL8169_DEVICE | RTL8136_DEVICE)
}

fn find_ethernet_controller() -> Option<(u8, u8, u8, u16, u16)> {
    {
        let mut routes=PCI_BRIDGE_ROUTES.lock();
        routes.count=0;routes.total=0;routes.bad=0;
    }
    // Do not trust the PCI multifunction hint here.  Some old BIOS/bridge
    // combinations expose useful functions even when function 0 reports a
    // misleading header type.  A full 256 x 32 x 8 scan is cheap at boot and
    // avoids silently skipping a real NIC.
    // Hardware-focused fast path: the Fujitsu FUTRO S900/D3003 frequently
    // exposes its onboard RTL8111E as 01:00.0.  The old exhaustive scan
    // remains the fallback for all other systems and for QEMU.
    // Multiple read-only samples cope with intermittent config-port ownership
    // contention during firmware/USB controller transitions.
    PCI_HOST_BRIDGE_ID.store(pci_read_u32(0, 0, 0, 0), Ordering::SeqCst);
    let mut target_id = 0xffff_ffff;
    for _ in 0..4 {
        let id = pci_read_u32(1, 0, 0, 0);
        if pci_id_is_present(id) {
            target_id = id;
            break;
        }
    }
    PCI_FUTRO_NIC_ID.store(target_id, Ordering::SeqCst);
    PCI_FUTRO_NIC_CLASS.store(pci_read_u32(1, 0, 0, 0x08), Ordering::SeqCst);
    if (target_id & 0xffff) as u16 == REALTEK_VENDOR
        && is_supported_realtek((target_id >> 16) as u16)
    {
        SCAN_VALID_FUNCTIONS.store(1, Ordering::SeqCst);
        SCAN_NETWORK_FUNCTIONS.store(1, Ordering::SeqCst);
        return Some((1, 0, 0, REALTEK_VENDOR, (target_id >> 16) as u16));
    }
    let mut first_network: Option<(u8, u8, u8, u16, u16)> = None;
    let mut first_realtek: Option<(u8, u8, u8, u16, u16)> = None;
    let mut valid_functions = 0u32;
    let mut network_functions = 0u32;

    let mut bus = 0u16;
    while bus < 256 {
        let mut slot = 0u8;
        while slot < 32 {
            let mut func = 0u8;
            while func < 8 {
                let id = pci_read_u32(bus as u8, slot, func, 0x00);
                if pci_id_is_present(id) {
                    valid_functions = valid_functions.saturating_add(1);
                    let vendor = (id & 0xffff) as u16;
                    let device = ((id >> 16) & 0xffff) as u16;
                    let class_reg = pci_read_u32(bus as u8, slot, func, 0x08);
                    let class = ((class_reg >> 24) & 0xff) as u8;
                    let subclass = ((class_reg >> 16) & 0xff) as u8;
                    if class==0x06 && subclass==0x04 {
                        let buses=pci_read_u32(bus as u8,slot,func,0x18);
                        let cmd=pci_read_u32(bus as u8,slot,func,0x04);
                        let secondary=(buses>>8)&0xff;
                        let subordinate=(buses>>16)&0xff;
                        let mut routes=PCI_BRIDGE_ROUTES.lock();
                        routes.total+=1;
                        if secondary==0 || subordinate<secondary {routes.bad+=1;}
                        if routes.count<routes.items.len(){
                            let n=routes.count;
                            routes.items[n]=PciBridgeRoute{bdf:encode_bdf(bus as u8,slot,func),id,buses,command:cmd};
                            routes.count+=1;
                        }
                    }

                    // Known RTL8111/8168-family IDs win even if firmware reports
                    // a broken class code.  This is the hardware KosmOS targets.
                    if vendor == REALTEK_VENDOR && is_supported_realtek(device) {
                        SCAN_VALID_FUNCTIONS.store(valid_functions, Ordering::SeqCst);
                        SCAN_NETWORK_FUNCTIONS.store(network_functions.saturating_add(if class == 0x02 { 1 } else { 0 }), Ordering::SeqCst);
                        return Some((bus as u8, slot, func, vendor, device));
                    }

                    if vendor == REALTEK_VENDOR && first_realtek.is_none() {
                        first_realtek = Some((bus as u8, slot, func, vendor, device));
                    }
                    if class == 0x02 {
                        network_functions = network_functions.saturating_add(1);
                        // Ethernet is subclass 00, but remembering any network
                        // controller is better than falsely reporting no hardware.
                        if first_network.is_none() || subclass == 0x00 {
                            first_network = Some((bus as u8, slot, func, vendor, device));
                            if subclass == 0x00 && vendor == REALTEK_VENDOR {
                                SCAN_VALID_FUNCTIONS.store(valid_functions, Ordering::SeqCst);
                                SCAN_NETWORK_FUNCTIONS.store(network_functions, Ordering::SeqCst);
                                return first_network;
                            }
                        }
                    }
                }
                func += 1;
            }
            slot += 1;
        }
        bus += 1;
    }

    SCAN_VALID_FUNCTIONS.store(valid_functions, Ordering::SeqCst);
    SCAN_NETWORK_FUNCTIONS.store(network_functions, Ordering::SeqCst);
    first_network.or(first_realtek)
}

/// Early, read-only PCI probe.  Run this before native USB takeover so a NIC
/// that the BIOS exposes correctly at boot is cached before other PCI drivers
/// touch controller state.  No BARs, command registers or DMA are changed here.
pub fn probe_early() -> bool {
    EARLY_PROBED.store(true, Ordering::SeqCst);
    PCI_EARLY_ROOTPORT_ID.store(pci_read_u32(0,4,0,0), Ordering::SeqCst);
    PCI_EARLY_ROOTPORT_BUSES.store(pci_read_u32(0,4,0,0x18), Ordering::SeqCst);
    PCI_EARLY_NIC_ID.store(pci_read_u32(1,0,0,0), Ordering::SeqCst);
    let Some((bus, slot, func, vendor, device)) = find_ethernet_controller() else {
        DETECTED.store(false, Ordering::SeqCst);
        BDF.store(u32::MAX, Ordering::SeqCst);
        PCI_ID.store(0xffff_ffff, Ordering::SeqCst);
        return false;
    };
    DETECTED.store(true, Ordering::SeqCst);
    BDF.store(encode_bdf(bus, slot, func), Ordering::SeqCst);
    PCI_ID.store((vendor as u32) | ((device as u32) << 16), Ordering::SeqCst);
    true
}

fn choose_register_bar(bus: u8, slot: u8, func: u8) -> Option<(u32, u64)> {
    let mut first_mmio: Option<u64> = None;
    let mut i = 0u8;
    while i < 6 {
        let offset = 0x10u8.saturating_add(i.saturating_mul(4));
        let raw = pci_read_u32(bus, slot, func, offset);
        if raw == 0 || raw == 0xffff_ffff {
            i += 1;
            continue;
        }
        if (raw & 1) != 0 {
            let base = (raw & 0xffff_fffc) as u64;
            if base != 0 && base.saturating_add(0xff) <= u16::MAX as u64 {
                return Some((ACCESS_IO, base));
            }
        } else {
            let typ = (raw >> 1) & 0x3;
            let mut base = (raw & 0xffff_fff0) as u64;
            if typ == 0x2 && i < 5 {
                let high = pci_read_u32(bus, slot, func, offset.saturating_add(4));
                base |= (high as u64) << 32;
                i += 1;
            }
            if base != 0 && first_mmio.is_none() { first_mmio = Some(base); }
        }
        i += 1;
    }
    first_mmio.map(|base| (ACCESS_MMIO, base))
}

fn reg_addr(offset: u16) -> Option<(u32, u64)> {
    let kind = ACCESS_KIND.load(Ordering::SeqCst);
    let base = REG_BASE.load(Ordering::SeqCst);
    if kind == ACCESS_NONE { return None; }
    Some((kind, base.saturating_add(offset as u64)))
}

fn reg_read_u8(offset: u16) -> Option<u8> {
    let (kind, addr) = reg_addr(offset)?;
    match kind {
        ACCESS_IO => {
            if addr > u16::MAX as u64 { return None; }
            let mut p: Port<u8> = Port::new(addr as u16);
            Some(unsafe { p.read() })
        }
        ACCESS_MMIO => {
            let virt = crate::paging::phys_to_virt(addr)? as *const u8;
            Some(unsafe { core::ptr::read_volatile(virt) })
        }
        _ => None,
    }
}

fn reg_read_u16(offset: u16) -> Option<u16> {
    let (kind, addr) = reg_addr(offset)?;
    match kind {
        ACCESS_IO => {
            if addr.saturating_add(1) > u16::MAX as u64 { return None; }
            let mut p: Port<u16> = Port::new(addr as u16);
            Some(unsafe { p.read() })
        }
        ACCESS_MMIO => {
            let virt = crate::paging::phys_to_virt(addr)? as *const u16;
            Some(unsafe { core::ptr::read_volatile(virt) })
        }
        _ => None,
    }
}

fn reg_read_u32(offset: u16) -> Option<u32> {
    let (kind, addr) = reg_addr(offset)?;
    match kind {
        ACCESS_IO => {
            if addr.saturating_add(3) > u16::MAX as u64 { return None; }
            let mut p: Port<u32> = Port::new(addr as u16);
            Some(unsafe { p.read() })
        }
        ACCESS_MMIO => {
            let virt = crate::paging::phys_to_virt(addr)? as *const u32;
            Some(unsafe { core::ptr::read_volatile(virt) })
        }
        _ => None,
    }
}

fn reg_write_u8(offset: u16, value: u8) -> bool {
    let Some((kind, addr)) = reg_addr(offset) else { return false; };
    match kind {
        ACCESS_IO => {
            if addr > u16::MAX as u64 { return false; }
            let mut p: Port<u8> = Port::new(addr as u16);
            unsafe { p.write(value); }
            true
        }
        ACCESS_MMIO => {
            let Some(virt) = crate::paging::phys_to_virt(addr) else { return false; };
            unsafe { core::ptr::write_volatile(virt as *mut u8, value); }
            true
        }
        _ => false,
    }
}

fn reg_write_u16(offset: u16, value: u16) -> bool {
    let Some((kind, addr)) = reg_addr(offset) else { return false; };
    match kind {
        ACCESS_IO => {
            if addr.saturating_add(1) > u16::MAX as u64 { return false; }
            let mut p: Port<u16> = Port::new(addr as u16);
            unsafe { p.write(value); }
            true
        }
        ACCESS_MMIO => {
            let Some(virt) = crate::paging::phys_to_virt(addr) else { return false; };
            unsafe { core::ptr::write_volatile(virt as *mut u16, value); }
            true
        }
        _ => false,
    }
}

fn reg_write_u32(offset: u16, value: u32) -> bool {
    let Some((kind, addr)) = reg_addr(offset) else { return false; };
    match kind {
        ACCESS_IO => {
            if addr.saturating_add(3) > u16::MAX as u64 { return false; }
            let mut p: Port<u32> = Port::new(addr as u16);
            unsafe { p.write(value); }
            true
        }
        ACCESS_MMIO => {
            let Some(virt) = crate::paging::phys_to_virt(addr) else { return false; };
            unsafe { core::ptr::write_volatile(virt as *mut u32, value); }
            true
        }
        _ => false,
    }
}

fn read_mac() -> Option<[u8; 6]> {
    let mut mac = [0u8; 6];
    let mut i = 0usize;
    while i < mac.len() {
        mac[i] = reg_read_u8(REG_MAC0 + i as u16)?;
        i += 1;
    }
    let all_zero = mac.iter().all(|&v| v == 0);
    let all_ff = mac.iter().all(|&v| v == 0xff);
    if all_zero || all_ff || (mac[0] & 1) != 0 { None } else { Some(mac) }
}

fn pack_mac(mac: [u8; 6]) -> u64 {
    (mac[0] as u64)
        | ((mac[1] as u64) << 8)
        | ((mac[2] as u64) << 16)
        | ((mac[3] as u64) << 24)
        | ((mac[4] as u64) << 32)
        | ((mac[5] as u64) << 40)
}

fn unpack_mac(v: u64) -> [u8; 6] {
    [v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8, (v >> 32) as u8, (v >> 40) as u8]
}

fn mdio_read(reg: u8) -> Option<u16> {
    // Classic RTL8111/RTL8168 PHYAR path. 8.3.0 deliberately uses a real
    // PIT-timed timeout here instead of a CPU-iteration count. With Thin-LTO,
    // adding TLS changed code generation enough that the old spin count was no
    // longer a stable amount of real time on the FUTRO S900.
    if !reg_write_u32(REG_PHY_ACCESS, ((reg as u32) & 0x1f) << 16) { return None; }
    let mut elapsed_ms = 0u32;
    loop {
        let value = reg_read_u32(REG_PHY_ACCESS)?;
        if (value & PHYAR_FLAG) != 0 { return Some((value & 0xffff) as u16); }
        if elapsed_ms >= 40 { break; }
        // The probe PIT is armed before ntwdrv::init(). If it is unavailable,
        // retain a tiny bounded spin fallback rather than hanging the kernel.
        if !crate::interrupts::pci_probe_wait_ms(1) {
            for _ in 0..2_000 { core::hint::spin_loop(); }
        }
        elapsed_ms += 1;
    }
    None
}

fn mdio_link_status() -> Option<bool> {
    // IEEE MII BMSR link is latch-low, therefore read it twice and use the
    // second sample for the current state.
    let _ = mdio_read(MII_BMSR)?;
    let bmsr = mdio_read(MII_BMSR)?;
    Some((bmsr & BMSR_LINK_STATUS) != 0)
}

fn refresh_phy_status() {
    let phy = reg_read_u8(REG_PHY_STATUS).unwrap_or(0);
    PHY_STATUS.store(phy as u32, Ordering::SeqCst);
    let direct = (phy & PHY_LINK_STATUS) != 0;

    // The phase-1 driver on the FUTRO reported 0x6C correctly. After enabling
    // native DMA some RTL8111 revisions can transiently/stubbornly report that
    // shortcut byte as down. Probe the PHY's real MII BMSR at most 5 times/sec
    // and combine both sources instead of declaring a false cable-down state.
    let now = crate::networkhandle::clock_ticks();
    let last = LAST_MDIO_PROBE_TICK.load(Ordering::Relaxed);
    if direct {
        MDIO_LINK_UP.store(true, Ordering::SeqCst);
    } else if last == u64::MAX || now.saturating_sub(last) >= 4 {
        LAST_MDIO_PROBE_TICK.store(now, Ordering::Relaxed);
        // Do not keep a stale UP forever after the cable is removed. If PHYAR
        // is unavailable on this revision, the direct 0x6C DOWN state wins.
        let mdio_up = mdio_link_status().unwrap_or(false);
        MDIO_LINK_UP.store(mdio_up, Ordering::SeqCst);
    }
    let rx_tick=LAST_RX_LINK_TICK.load(Ordering::Relaxed);
    let recent_rx=rx_tick!=u64::MAX && now.saturating_sub(rx_tick)<200; // 10 s at 20 Hz
    LINK_UP.store(direct || MDIO_LINK_UP.load(Ordering::SeqCst) || recent_rx, Ordering::SeqCst);
}

fn reset_mac() -> bool {
    if !reg_write_u8(REG_CHIP_CMD, CMD_RESET) { return false; }
    // Real elapsed time, not compiler-/binary-layout-dependent loop counts.
    // This keeps the 8.1.8 reset sequence but makes its timing deterministic
    // after the much larger TLS 1.3 code was linked into 8.2.x.
    let mut elapsed_ms = 0u32;
    loop {
        if reg_read_u8(REG_CHIP_CMD).map(|v| (v & CMD_RESET) == 0).unwrap_or(false) {
            return true;
        }
        if elapsed_ms >= 150 { break; }
        if !crate::interrupts::pci_probe_wait_ms(1) {
            for _ in 0..4_000 { core::hint::spin_loop(); }
        }
        elapsed_ms += 1;
    }
    false
}

/// Give the already-configured PHY time to settle after the MAC/DMA setup.
/// No PHY reset, no forced autonegotiation and no PCIe reset is performed.
/// The known-good 8.1.8 firmware/PHY configuration is preserved; we only wait
/// for either RTL PHY_STATUS or the real MII BMSR link bit to report UP.
fn wait_for_phy_link_settle(max_ms: u32) -> bool {
    let mut elapsed_ms = 0u32;
    loop {
        let phy = reg_read_u8(REG_PHY_STATUS).unwrap_or(0);
        PHY_STATUS.store(phy as u32, Ordering::SeqCst);
        let direct = (phy & PHY_LINK_STATUS) != 0;
        let mdio = if direct { true } else { mdio_link_status().unwrap_or(false) };
        MDIO_LINK_UP.store(mdio, Ordering::SeqCst);
        let up = direct || mdio;
        LINK_UP.store(up, Ordering::SeqCst);
        if up { return true; }
        if elapsed_ms >= max_ms { return false; }
        let step = core::cmp::min(50, max_ms - elapsed_ms);
        if step == 0 { return false; }
        if !crate::interrupts::pci_probe_wait_ms(step) {
            // Fallback is intentionally short and bounded; normal hardware uses PIT.
            for _ in 0..20_000 { core::hint::spin_loop(); }
        }
        elapsed_ms = elapsed_ms.saturating_add(step);
    }
}

unsafe fn rx_desc_ptr(index: usize) -> *mut RtlDescriptor {
    unsafe {
        let base = core::ptr::addr_of_mut!(RX_RING.desc) as *mut RtlDescriptor;
        base.add(index)
    }
}

unsafe fn tx_desc_ptr(index: usize) -> *mut RtlDescriptor {
    unsafe {
        let base = core::ptr::addr_of_mut!(TX_RING.desc) as *mut RtlDescriptor;
        base.add(index)
    }
}

unsafe fn rx_buffer_ptr(index: usize) -> *mut u8 {
    unsafe {
        let base = core::ptr::addr_of_mut!(RX_BUFFERS.bytes) as *mut u8;
        base.add(index.saturating_mul(DMA_PAGE_SIZE))
    }
}

unsafe fn tx_buffer_ptr(index: usize) -> *mut u8 {
    unsafe {
        let base = core::ptr::addr_of_mut!(TX_BUFFERS.bytes) as *mut u8;
        base.add(index.saturating_mul(DMA_PAGE_SIZE))
    }
}

fn phys_of_ptr(ptr: *const u8) -> Option<u64> {
    match crate::paging::virt_to_phys(ptr as u64) {
        Some(phys) if phys >= 0x1000 => Some(phys),
        _ => {
            DMA_BAD_VIRT.store(ptr as u64, Ordering::SeqCst);
            None
        }
    }
}

fn setup_dma_rings(bus: u8, slot: u8, func: u8, access: u32) -> bool {
    DMA_READY.store(false, Ordering::SeqCst);
    DMA_STAGE.store(1, Ordering::SeqCst);
    DMA_BAD_VIRT.store(0, Ordering::SeqCst);
    DMA_RX_RING_PHYS.store(0, Ordering::SeqCst);
    DMA_TX_RING_PHYS.store(0, Ordering::SeqCst);
    RX_CURSOR.store(0, Ordering::SeqCst);
    TX_CURSOR.store(0, Ordering::SeqCst);

    let rx_ring_virt = core::ptr::addr_of!(RX_RING) as *const u8;
    let tx_ring_virt = core::ptr::addr_of!(TX_RING) as *const u8;
    let Some(rx_ring_phys) = phys_of_ptr(rx_ring_virt) else { return false; };
    DMA_STAGE.store(2, Ordering::SeqCst);
    let Some(tx_ring_phys) = phys_of_ptr(tx_ring_virt) else { return false; };
    DMA_STAGE.store(3, Ordering::SeqCst);
    if (rx_ring_phys & 0xff) != 0 || (tx_ring_phys & 0xff) != 0 { return false; }
    DMA_RX_RING_PHYS.store(rx_ring_phys, Ordering::SeqCst);
    DMA_TX_RING_PHYS.store(tx_ring_phys, Ordering::SeqCst);

    unsafe {
        let mut i = 0usize;
        while i < RX_DESC_COUNT {
            DMA_STAGE.store(10 + i as u32, Ordering::SeqCst);
            let buf = rx_buffer_ptr(i);
            let Some(buf_phys) = phys_of_ptr(buf as *const u8) else { return false; };
            let desc = rx_desc_ptr(i);
            core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).opts2), 0);
            core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).addr), buf_phys);
            let end = if i + 1 == RX_DESC_COUNT { DESC_EOR } else { 0 };
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!((*desc).opts1),
                DESC_OWN | end | (PACKET_BUFFER_SIZE as u32 & DESC_LEN_MASK),
            );
            i += 1;
        }
        let mut j = 0usize;
        while j < TX_DESC_COUNT {
            DMA_STAGE.store(20 + j as u32, Ordering::SeqCst);
            let buf = tx_buffer_ptr(j);
            let Some(buf_phys) = phys_of_ptr(buf as *const u8) else { return false; };
            let desc = tx_desc_ptr(j);
            core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).opts1), if j + 1 == TX_DESC_COUNT { DESC_EOR } else { 0 });
            core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).opts2), 0);
            core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).addr), buf_phys);
            j += 1;
        }
    }
    compiler_fence(Ordering::SeqCst);

    // The register path is already known-good.  Program rings first, then enable
    // bus mastering.  This ordering prevents the NIC from ever DMAing to an
    // uninitialised descriptor address.
    DMA_STAGE.store(30, Ordering::SeqCst);
    let command_bits: u16 = (if access == ACCESS_IO { 1 << 0 } else { 1 << 1 }) | (1 << 2);
    pci_update_command_bits(bus, slot, func, command_bits, 0);

    DMA_STAGE.store(40, Ordering::SeqCst);
    let cplus = reg_read_u16(REG_CPLUS_CMD).unwrap_or(0) | (1 << 3); // PCIMulRW
    // Stop at the exact failing register. The status command reports the stage.
    let ok = (|| {
        DMA_STAGE.store(41, Ordering::SeqCst);
        if !reg_write_u16(REG_INTR_MASK, 0) { return false; }
        DMA_STAGE.store(42, Ordering::SeqCst);
        if !reg_write_u16(REG_INTR_STATUS, 0xFFFF) { return false; }
        DMA_STAGE.store(43, Ordering::SeqCst);
        if !reg_write_u8(REG_CFG9346, CFG_UNLOCK) { return false; }
        DMA_STAGE.store(44, Ordering::SeqCst);
        if !reg_write_u16(REG_CPLUS_CMD, cplus) { return false; }
        DMA_STAGE.store(45, Ordering::SeqCst);
        if !reg_write_u16(REG_INTR_MITIGATE, 0) { return false; }
        DMA_STAGE.store(46, Ordering::SeqCst);
        if !reg_write_u32(REG_RX_CONFIG, 0x0000_E70E) { return false; }
        DMA_STAGE.store(47, Ordering::SeqCst);
        if !reg_write_u8(REG_CHIP_CMD, CMD_TX_ENABLE) { return false; }
        DMA_STAGE.store(48, Ordering::SeqCst);
        if !reg_write_u32(REG_TX_CONFIG, 0x0300_0700) { return false; }
        DMA_STAGE.store(49, Ordering::SeqCst);
        if !reg_write_u16(REG_RX_MAX_SIZE, PACKET_BUFFER_SIZE as u16) { return false; }
        DMA_STAGE.store(50, Ordering::SeqCst);
        if !reg_write_u8(REG_MAX_TX_PACKET, 0x3B) { return false; }
        DMA_STAGE.store(51, Ordering::SeqCst);
        if !reg_write_u32(REG_TX_DESC_LO, tx_ring_phys as u32) { return false; }
        DMA_STAGE.store(52, Ordering::SeqCst);
        if !reg_write_u32(REG_TX_DESC_HI, (tx_ring_phys >> 32) as u32) { return false; }
        DMA_STAGE.store(53, Ordering::SeqCst);
        if !reg_write_u32(REG_RX_DESC_LO, rx_ring_phys as u32) { return false; }
        DMA_STAGE.store(54, Ordering::SeqCst);
        if !reg_write_u32(REG_RX_DESC_HI, (rx_ring_phys >> 32) as u32) { return false; }
        DMA_STAGE.store(55, Ordering::SeqCst);
        if !reg_write_u8(REG_CHIP_CMD, CMD_TX_ENABLE | CMD_RX_ENABLE) { return false; }
        DMA_STAGE.store(56, Ordering::SeqCst);
        if !reg_write_u8(REG_CFG9346, CFG_LOCK) { return false; }
        true
    })();

    if !ok {
        let _ = reg_write_u8(REG_CHIP_CMD, 0);
        pci_update_command_bits(bus, slot, func, if access == ACCESS_IO { 1 << 0 } else { 1 << 1 }, 1 << 2);
        LAST_ERROR.store(ERR_DMA_REGISTER, Ordering::SeqCst);
        return false;
    }
    compiler_fence(Ordering::SeqCst);
    DMA_STAGE.store(100, Ordering::SeqCst);
    DMA_READY.store(true, Ordering::SeqCst);
    true
}

/// A true post-USB sample. The NIC driver itself now starts before USB,
/// so reading POST_USB during init would produce a misleading diagnostic.
pub fn capture_post_usb() {
    PCI_POST_USB_NIC_ID.store(pci_read_u32(1,0,0,0),Ordering::SeqCst);
}

pub fn init() { init_with_recovery(false); }

fn init_with_recovery(manual_retry: bool) {
    // Preserve a successful early read-only probe.  If there was none, perform
    // the same exhaustive scan now.  This separates "PCI NIC exists" from all
    // later BAR/reset/DMA failure modes.
    let cached = if DETECTED.load(Ordering::SeqCst) {
        let bdf = BDF.load(Ordering::SeqCst);
        let id = PCI_ID.load(Ordering::SeqCst);
        if bdf != u32::MAX && id != 0xffff_ffff {
            let (bus, slot, func) = decode_bdf(bdf);
            Some((bus, slot, func, (id & 0xffff) as u16, ((id >> 16) & 0xffff) as u16))
        } else { None }
    } else { None };

    SUPPORTED.store(false, Ordering::SeqCst);
    INITIALIZED.store(false, Ordering::SeqCst);
    DMA_READY.store(false, Ordering::SeqCst);
    DMA_STAGE.store(0, Ordering::SeqCst);
    LINK_UP.store(false, Ordering::SeqCst);
    ACCESS_KIND.store(ACCESS_NONE, Ordering::SeqCst);
    REG_BASE.store(0, Ordering::SeqCst);
    MAC_PACKED.store(0, Ordering::SeqCst);
    PHY_STATUS.store(0, Ordering::SeqCst);
    MDIO_LINK_UP.store(false, Ordering::SeqCst);
    LAST_MDIO_PROBE_TICK.store(u64::MAX, Ordering::SeqCst);
    LAST_RX_LINK_TICK.store(u64::MAX, Ordering::SeqCst);
    LAST_ERROR.store(ERR_NONE, Ordering::SeqCst);
    RX_HW_FRAMES.store(0, Ordering::SeqCst);
    RX_HW_BAD.store(0, Ordering::SeqCst);
    TX_HW_FRAMES.store(0, Ordering::SeqCst);
    TX_HW_BUSY.store(0, Ordering::SeqCst);

    let mut candidate = cached.filter(|&(b,s,f,v,d)| {
        let id = pci_read_u32(b,s,f,0);
        (id & 0xffff) as u16 == v && ((id >> 16)&0xffff) as u16 == d
    }).or_else(find_ethernet_controller);
    // 8.1.8 diagnostic build: NEVER automatically reset the root port on
    // boot. The C baseline has a functional link BEFORE touching hardware.
    // Only an explicit `ntw rescan` can authorize recovery; an earlier reset
    // could itself destroy the precise firmware state we're trying to retain.
    if candidate.is_none() && manual_retry {
        let attempted=FUTRO_RECOVERY_COUNT.load(Ordering::SeqCst);
        if attempted<2 {
            if FUTRO_RECOVERY_COUNT.compare_exchange(attempted,attempted+1,
                Ordering::SeqCst,Ordering::SeqCst).is_ok() {
                if recover_futro_onboard_pcie() {
                    candidate=find_ethernet_controller();
                }
            }
        }
    }
    let Some((bus, slot, func, vendor, device)) = candidate else {
        DETECTED.store(false, Ordering::SeqCst);
        BDF.store(u32::MAX, Ordering::SeqCst);
        PCI_ID.store(0xffff_ffff, Ordering::SeqCst);
        return;
    };
    DETECTED.store(true, Ordering::SeqCst);
    BDF.store(encode_bdf(bus, slot, func), Ordering::SeqCst);
    PCI_ID.store((vendor as u32) | ((device as u32) << 16), Ordering::SeqCst);

    if vendor != REALTEK_VENDOR || !is_supported_realtek(device) {
        LAST_ERROR.store(ERR_UNSUPPORTED, Ordering::SeqCst);
        return;
    }
    SUPPORTED.store(true, Ordering::SeqCst);

    let Some((access, base)) = choose_register_bar(bus, slot, func) else {
        LAST_ERROR.store(ERR_NO_BAR, Ordering::SeqCst);
        return;
    };
    if access == ACCESS_MMIO {
        if !crate::paging::mark_mmio_uncached(base, 0x1000) || crate::paging::phys_to_virt(base).is_none() {
            LAST_ERROR.store(ERR_MMIO_MAP, Ordering::SeqCst);
            return;
        }
    }
    ACCESS_KIND.store(access, Ordering::SeqCst);
    REG_BASE.store(base, Ordering::SeqCst);

    // BAR access first. Explicitly clear Bus Master until all physical DMA
    // addresses are translated and descriptor rings are fully initialized.
    pci_update_command_bits(
        bus, slot, func,
        if access == ACCESS_IO { 1 << 0 } else { 1 << 1 },
        1 << 2,
    );

    let mac_before = read_mac();
    if !reset_mac() {
        LAST_ERROR.store(ERR_RESET_TIMEOUT, Ordering::SeqCst);
        return;
    }
    let Some(mac) = read_mac().or(mac_before) else {
        LAST_ERROR.store(ERR_BAD_MAC, Ordering::SeqCst);
        return;
    };
    MAC_PACKED.store(pack_mac(mac), Ordering::SeqCst);
    INITIALIZED.store(true, Ordering::SeqCst);

    if !setup_dma_rings(bus, slot, func, access) {
        if LAST_ERROR.load(Ordering::SeqCst) == ERR_NONE {
            LAST_ERROR.store(ERR_DMA_TRANSLATE, Ordering::SeqCst);
        }
    } else {
        LAST_ERROR.store(ERR_NONE, Ordering::SeqCst);
    }
    // 8.3.0: the RTL8111E can need real wall-clock time after MAC/DMA setup
    // before the PHY reports the cable again. 8.1.8 happened to provide enough
    // timing with its smaller binary; TLS/Thin-LTO made CPU-loop timing unstable.
    // Preserve the PHY configuration and wait up to 3 seconds for the link.
    if !wait_for_phy_link_settle(3_000) {
        refresh_phy_status();
        if !INITIAL_LINK_RETRY.swap(true,Ordering::SeqCst) {
            init_with_recovery(manual_retry);
            if LINK_UP.load(Ordering::Relaxed) { return; }
        }
        NEXT_LINK_SETTLE_TICK.store(crate::networkhandle::clock_ticks().saturating_add(200),Ordering::Relaxed);
    }
}

pub fn refresh_link() -> bool {
    if INITIALIZED.load(Ordering::SeqCst) { refresh_phy_status(); }
    LINK_UP.load(Ordering::SeqCst)
}

/// Transmit one complete Ethernet-II frame. The NIC appends the FCS itself.
pub fn transmit(frame: &[u8]) -> bool {
    if !DMA_READY.load(Ordering::SeqCst) || frame.is_empty() || frame.len() > ETHERNET_MAX_FRAME {
        return false;
    }
    let idx = TX_CURSOR.load(Ordering::Relaxed) % TX_DESC_COUNT;
    unsafe {
        let desc = tx_desc_ptr(idx);
        let old = core::ptr::read_volatile(core::ptr::addr_of!((*desc).opts1));
        if (old & DESC_OWN) != 0 {
            TX_HW_BUSY.fetch_add(1, Ordering::SeqCst);
            LAST_ERROR.store(ERR_TX_BUSY, Ordering::SeqCst);
            return false;
        }
        let buffer = tx_buffer_ptr(idx);
        let len = frame.len().max(ETHERNET_MIN_FRAME_NO_FCS);
        core::ptr::copy_nonoverlapping(frame.as_ptr(), buffer, frame.len());
        if len > frame.len() {
            core::ptr::write_bytes(buffer.add(frame.len()), 0, len - frame.len());
        }
        let end = if idx + 1 == TX_DESC_COUNT { DESC_EOR } else { 0 };
        core::ptr::write_volatile(core::ptr::addr_of_mut!((*desc).opts2), 0);
        compiler_fence(Ordering::Release);
        core::ptr::write_volatile(
            core::ptr::addr_of_mut!((*desc).opts1),
            DESC_OWN | end | DESC_FS | DESC_LS | (len as u32 & DESC_LEN_MASK),
        );
        compiler_fence(Ordering::SeqCst);
    }
    let _ = reg_write_u8(REG_TX_POLL, TX_POLL_NORMAL);
    TX_CURSOR.store((idx + 1) % TX_DESC_COUNT, Ordering::Relaxed);
    TX_HW_FRAMES.fetch_add(1, Ordering::SeqCst);
    LAST_ERROR.store(ERR_NONE, Ordering::SeqCst);
    true
}

/// Poll completed RX descriptors and hand frames to networkhandle.rs.
pub fn poll() {
    if !DMA_READY.load(Ordering::SeqCst) {
        // Firmware can expose the FUTRO PCIe RTL8111 only after late power
        // initialization. Do not continuously reset/retrain bridges: simply
        // notice a newly visible 01:00.0 every ~10 s and bind it once.
        let now=crate::networkhandle::clock_ticks();
        if now>=NEXT_LATE_LINK_CHECK.load(Ordering::Relaxed) {
            NEXT_LATE_LINK_CHECK.store(now.saturating_add(200),Ordering::Relaxed);
            if futro_nic_is_visible() {
                DETECTED.store(false,Ordering::SeqCst);
                init();
            }
        }
        return;
    }
    let now=crate::networkhandle::clock_ticks();
    if !LINK_UP.load(Ordering::Relaxed) && now>=NEXT_LINK_SETTLE_TICK.load(Ordering::Relaxed) {
        // This path is only entered after the initial settle window failed.
        // The bounded retry handles a late PHY/PCIe link without adding work
        // to the normal UP path or to the image-copy loop.
        NEXT_LINK_SETTLE_TICK.store(now.saturating_add(200),Ordering::Relaxed);
        if wait_for_phy_link_settle(500) {
            crate::networkhandle::dhcp_restart();
        } else if !LINK_REINIT_DONE.swap(true,Ordering::SeqCst) {
            // One fresh MAC/DMA setup is useful after warm reboot firmware
            // leaves the controller initialized but its PHY link down.
            init();
            if DMA_READY.load(Ordering::Relaxed) { crate::networkhandle::dhcp_restart(); }
        }
    }
    refresh_phy_status();
    let mut idx = RX_CURSOR.load(Ordering::Relaxed) % RX_DESC_COUNT;
    let mut handled = 0usize;
    while handled < MAX_RX_PER_POLL {
        unsafe {
            let desc = rx_desc_ptr(idx);
            compiler_fence(Ordering::Acquire);
            let opts = core::ptr::read_volatile(core::ptr::addr_of!((*desc).opts1));
            if (opts & DESC_OWN) != 0 { break; }
            let raw_len = (opts & DESC_LEN_MASK) as usize;
            let has_error = (opts & RX_ERROR_SUMMARY) != 0;
            let whole_frame = (opts & (DESC_FS | DESC_LS)) == (DESC_FS | DESC_LS);
            // Realtek includes the four-byte Ethernet FCS in the reported RX size.
            let frame_len = raw_len.saturating_sub(4).min(PACKET_BUFFER_SIZE);
            if !has_error && whole_frame && frame_len >= 14 && frame_len <= ETHERNET_MAX_FRAME {
                let ptr = rx_buffer_ptr(idx) as *const u8;
                let frame = core::slice::from_raw_parts(ptr, frame_len);
                RX_HW_FRAMES.fetch_add(1, Ordering::SeqCst);
                LAST_RX_LINK_TICK.store(crate::networkhandle::clock_ticks(),Ordering::Relaxed);
                LINK_UP.store(true,Ordering::SeqCst);
                let _ = crate::networkhandle::receive_frame(frame);
            } else {
                RX_HW_BAD.fetch_add(1, Ordering::SeqCst);
            }
            let end = if idx + 1 == RX_DESC_COUNT { DESC_EOR } else { 0 };
            compiler_fence(Ordering::Release);
            core::ptr::write_volatile(
                core::ptr::addr_of_mut!((*desc).opts1),
                DESC_OWN | end | (PACKET_BUFFER_SIZE as u32 & DESC_LEN_MASK),
            );
            compiler_fence(Ordering::SeqCst);
        }
        idx = (idx + 1) % RX_DESC_COUNT;
        handled += 1;
    }
    RX_CURSOR.store(idx, Ordering::Relaxed);
    if let Some(status) = reg_read_u16(REG_INTR_STATUS) {
        if status != 0 { let _ = reg_write_u16(REG_INTR_STATUS, status); }
    }
}

fn speed_from_phy(phy: u8) -> u16 {
    if (phy & PHY_1000) != 0 { 1000 }
    else if (phy & PHY_100) != 0 { 100 }
    else if (phy & PHY_10) != 0 { 10 }
    else { 0 }
}

pub fn rescan() -> bool {
    // Do not tear down live descriptor rings or zero driver state while the
    // Realtek controller may still be bus mastering them.
    // A live link must never be torn down. If DMA is configured but the PHY
    // is down, however, this is exactly the recovery path needed after a
    // failed setup-time initialization.
    if DMA_READY.load(Ordering::SeqCst) && LINK_UP.load(Ordering::SeqCst) { return true; }
    // An explicit rescan permits ONE additional gated recovery after the
    // initial attempt; never reset a populated bus or active PCIe link.
    // Force a fresh exhaustive PCI scan instead of reusing early cached BDF.
    DETECTED.store(false, Ordering::SeqCst);
    LINK_REINIT_DONE.store(false,Ordering::SeqCst);
    INITIAL_LINK_RETRY.store(false,Ordering::SeqCst);
    NEXT_LINK_SETTLE_TICK.store(0,Ordering::SeqCst);
    BDF.store(u32::MAX, Ordering::SeqCst);
    PCI_ID.store(0xffff_ffff, Ordering::SeqCst);
    init_with_recovery(true);
    DETECTED.load(Ordering::SeqCst)
}

pub fn ensure_detected() -> bool {
    if DETECTED.load(Ordering::SeqCst) { return true; }
    rescan()
}

/// One-shot recovery path used by Browser/WebAccess. A firmware/USB ownership
/// transition can leave the early PCI candidate cached while reset/DMA setup
/// failed. Retrying init here is cheap compared with making the browser remain
/// permanently offline until a manual `ntw rescan`.
pub fn ensure_packet_io_ready() -> bool {
    if DMA_READY.load(Ordering::SeqCst) { return true; }
    init();
    DMA_READY.load(Ordering::SeqCst)
}

pub fn driver_name() -> &'static str {
    let device = ((PCI_ID.load(Ordering::SeqCst) >> 16) & 0xffff) as u16;
    match device {
        RTL8168_DEVICE => "Realtek RTL8111/RTL8168",
        RTL8169_DEVICE => "Realtek RTL8169/RTL8110",
        RTL8136_DEVICE => "Realtek RTL810xE/RTL8136",
        _ if DETECTED.load(Ordering::SeqCst) => "unbekannter Ethernet-Controller",
        _ => "kein Ethernet-Controller",
    }
}

pub fn register_access_name() -> &'static str {
    match ACCESS_KIND.load(Ordering::SeqCst) {
        ACCESS_IO => "PCI I/O",
        ACCESS_MMIO => "MMIO",
        _ => "none",
    }
}

pub fn register_base() -> u64 { REG_BASE.load(Ordering::SeqCst) }
pub fn packet_io_ready() -> bool { DMA_READY.load(Ordering::SeqCst) }
/// Cheap GUI snapshot: no MDIO reads or polling while painting the taskbar.
pub fn taskbar_link_snapshot()->(bool,bool,bool){(DETECTED.load(Ordering::Relaxed),INITIALIZED.load(Ordering::Relaxed),LINK_UP.load(Ordering::Relaxed))}
pub fn mac_address() -> [u8; 6] { unpack_mac(MAC_PACKED.load(Ordering::SeqCst)) }

pub fn error_text() -> &'static str {
    match LAST_ERROR.load(Ordering::SeqCst) {
        ERR_NONE => "none",
        ERR_UNSUPPORTED => "Ethernet-Hardware erkannt, aber Treiber noch nicht unterstuetzt",
        ERR_NO_BAR => "kein nutzbarer PCI BAR gefunden",
        ERR_MMIO_MAP => "MMIO BAR konnte nicht sicher gemappt werden",
        ERR_RESET_TIMEOUT => "Realtek MAC reset timeout",
        ERR_BAD_MAC => "ungueltige/fehlende MAC-Adresse",
        ERR_DMA_TRANSLATE => "DMA-Ring/Buffer konnte nicht sicher in physische Adressen uebersetzt werden",
        ERR_DMA_REGISTER => "DMA-Register konnten nicht programmiert werden",
        ERR_TX_BUSY => "TX descriptor noch im Besitz der Netzwerkkarte",
        _ => "unbekannter NTWDRV-Fehler",
    }
}

pub fn status() -> NetworkStatus {
    if INITIALIZED.load(Ordering::SeqCst) { refresh_phy_status(); }
    let bdf = BDF.load(Ordering::SeqCst);
    let (bus, slot, func) = if bdf == u32::MAX { (0, 0, 0) } else { decode_bdf(bdf) };
    let id = PCI_ID.load(Ordering::SeqCst);
    let phy = PHY_STATUS.load(Ordering::SeqCst) as u8;
    NetworkStatus {
        detected: DETECTED.load(Ordering::SeqCst),
        supported: SUPPORTED.load(Ordering::SeqCst),
        initialized: INITIALIZED.load(Ordering::SeqCst),
        dma_ready: DMA_READY.load(Ordering::SeqCst),
        link_up: LINK_UP.load(Ordering::SeqCst),
        bus,
        slot,
        func,
        vendor: (id & 0xffff) as u16,
        device: ((id >> 16) & 0xffff) as u16,
        mac: unpack_mac(MAC_PACKED.load(Ordering::SeqCst)),
        speed_mbps: speed_from_phy(phy),
        full_duplex: (phy & PHY_FULL_DUPLEX) != 0,
        error_code: LAST_ERROR.load(Ordering::SeqCst),
        rx_frames: RX_HW_FRAMES.load(Ordering::SeqCst),
        rx_bad: RX_HW_BAD.load(Ordering::SeqCst),
        tx_frames: TX_HW_FRAMES.load(Ordering::SeqCst),
        tx_busy: TX_HW_BUSY.load(Ordering::SeqCst),
    }
}

fn pci_bridge_report() {
    let routes=PCI_BRIDGE_ROUTES.lock();
    crate::console::write_fmt(format_args!(
        "  PCI-Bridges: {} (ungueltige Busfenster: {}, Liste max 12)\n",
        routes.total,routes.bad));
    for b in &routes.items[..routes.count] {
        let (bus,slot,func)=decode_bdf(b.bdf);
        let primary=b.buses&0xff;
        let secondary=(b.buses>>8)&0xff;
        let subordinate=(b.buses>>16)&0xff;
        let status=if secondary==0 || subordinate<secondary {"FEHLER"} else {"OK"};
        crate::console::write_fmt(format_args!(
            "    {:02X}:{:02X}.{} ID={:08X} bus {} -> {}..{} cmd={:04X} {}\n",
            bus,slot,func,b.id,primary,secondary,subordinate,b.command&0xffff,status));
        if let Some((ctrl,link))=pcie_link_status(bus,slot,func){
            // The PCIe Link Status offset is cap+0x12 (upper half of cap+0x10).
            // Dump capability pointer, PCIe type, link capabilities and raw
            // control/status so anomalous FUTRO measurements can be verified.
            if let Some(cap)=pcie_capability(bus,slot,func){
                if cap<=0xec {
                    let pcie_caps=pci_read_u32(bus,slot,func,cap);
                    let link_caps=pci_read_u32(bus,slot,func,cap+0x0c);
                    crate::console::write_fmt(format_args!(
                        "      PCIe cap={:02X} type={} link-cap={:08X} link-ctl/status={:04X}/{:04X}\n",
                        cap,(pcie_caps>>20)&0xf,link_caps,ctrl,link));
                }
            }
            let speed=link&0xF;let width=(link>>4)&0x3F;
            crate::console::write_fmt(format_args!(
                "      PCIe Link: speed={} width={} DLL={} training={} retrain={}\n",
                speed,width,(link&(1<<13))!=0,(link&(1<<11))!=0,(ctrl&(1<<5))!=0));
            if (speed==0 && width!=0)||speed>6||width>32{
                crate::console::write_fmt(format_args!("      WARN: Link-Status unplausibel; BIOS/PCIe-Register pruefen, kein blinder Retrain.\n"));
            }
        }
    }
}

pub fn status_report() {
    boot_pci_report();
    let s = status();
    crate::console::write_fmt(format_args!(
        "  PCI pre-USB: 00:04.0={:08X} buses={:08X} 01:00.0={:08X}\n  PCI post-USB: 01:00.0={:08X} now={:08X}\n",
        PCI_EARLY_ROOTPORT_ID.load(Ordering::SeqCst),
        PCI_EARLY_ROOTPORT_BUSES.load(Ordering::SeqCst),
        PCI_EARLY_NIC_ID.load(Ordering::SeqCst),
        PCI_POST_USB_NIC_ID.load(Ordering::SeqCst),
        pci_read_u32(1,0,0,0)));
    if PCI_EARLY_NIC_ID.load(Ordering::SeqCst)!=0xffff_ffff
        && pci_read_u32(1,0,0,0)==0xffff_ffff {
        crate::console::write_fmt(format_args!("  WARN: NIC was visible early, disappeared after device init; check PCIe power/bridge/USB takeover.\n"));
    }
    crate::console::write_fmt(format_args!("NTWDRV 2.5.1 - earliest PCI snapshot + first-priority NIC + polling DMA\n"));
    if !s.detected {
        crate::console::write_fmt(format_args!("  PCI Ethernet: nicht erkannt; `ntw rescan` startet einen Vollscan\n"));
        crate::console::write_fmt(format_args!("  PCI-Diagnose: {} gueltige Funktionen, {} Netzwerkklasse; Early-Probe={}\n",
            SCAN_VALID_FUNCTIONS.load(Ordering::SeqCst),
            SCAN_NETWORK_FUNCTIONS.load(Ordering::SeqCst),
            if EARLY_PROBED.load(Ordering::SeqCst) { "JA" } else { "NEIN" }));
        crate::console::write_fmt(format_args!("  PCI 00:00.0={:08X}, 01:00.0={:08X}, class={:08X}\n",
            PCI_HOST_BRIDGE_ID.load(Ordering::SeqCst),
            PCI_FUTRO_NIC_ID.load(Ordering::SeqCst),
            PCI_FUTRO_NIC_CLASS.load(Ordering::SeqCst)));
        pci_bridge_report();
        // Compare legacy CF8 against MCFG/ECAM only if ACPI advertises a
        // valid segment-zero region and its MMIO page is mapped.
        let ecam_root=crate::pci::read_mcfg_u32(0,4,0,0);
        let ecam_nic=crate::pci::read_mcfg_u32(1,0,0,0);
        LAN_ECAM_PRESENT.store(ecam_root.is_some() || ecam_nic.is_some(),Ordering::SeqCst);
        LAN_ECAM_ROOT.store(ecam_root.unwrap_or(u32::MAX),Ordering::SeqCst);
        LAN_ECAM_ID.store(ecam_nic.unwrap_or(u32::MAX),Ordering::SeqCst);
        crate::console::write_fmt(format_args!("  MCFG/ECAM: {}; 00:04.0={:08X} 01:00.0={:08X} (CF8={:08X})\n",
            if LAN_ECAM_PRESENT.load(Ordering::SeqCst){"verfuegbar"}else{"nicht gemappt/fehlend"},
            LAN_ECAM_ROOT.load(Ordering::SeqCst),LAN_ECAM_ID.load(Ordering::SeqCst),pci_read_u32(1,0,0,0)));
        crate::console::write_fmt(format_args!("  PIT clock: {} / training idle before retrain: {}\n",
            if LAN_LAST_CLOCK_OK.load(Ordering::SeqCst){"OK"}else{"nicht bestaetigt"},
            if LAN_LAST_PRETRAIN_IDLE.load(Ordering::SeqCst){"JA"}else{"NEIN"}));
        crate::console::write_fmt(format_args!("  PCIe 00:04.0 recovery={} (0=none 1=skip 2=started 3=NIC 4=failed 5=link active 6=invalid PCIe status)\n",LAN_RETRAIN_RESULT.load(Ordering::SeqCst)));
        crate::console::write_fmt(format_args!("  Recovery step={} retries={} / max 2; Link before={:08X} after={:08X}; PM before={:04X} after={:04X}\n",
            LAN_RECOVERY_STAGE.load(Ordering::SeqCst),FUTRO_RECOVERY_COUNT.load(Ordering::SeqCst),
            LAN_LINK_BEFORE.load(Ordering::SeqCst),LAN_LINK_AFTER.load(Ordering::SeqCst),
            LAN_PM_BEFORE.load(Ordering::SeqCst),LAN_PM_AFTER.load(Ordering::SeqCst)));
        crate::console::write_fmt(format_args!("  Keine Netzwerkkarte im PCI-Scan: noch KEIN DMA-Fehler.\n"));
        crate::console::write_fmt(format_args!("  BIOS: Onboard LAN/PCIe-Bridge pruefen; erst wenn NIC in PCI sichtbar ist, kann HTTP funktionieren.\n"));
        return;
    }
    crate::console::write_fmt(format_args!("  FUTRO 01:00.0 PCI ID: {:08X} (Host bridge {:08X})\n",
        PCI_FUTRO_NIC_ID.load(Ordering::SeqCst), PCI_HOST_BRIDGE_ID.load(Ordering::SeqCst)));
    crate::console::write_fmt(format_args!(
        "  PCI: {:02X}:{:02X}.{}  {:04X}:{:04X}\n",
        s.bus, s.slot, s.func, s.vendor, s.device
    ));
    crate::console::write_fmt(format_args!("  Controller: {}\n", driver_name()));
    if !s.supported || !s.initialized {
        crate::console::write_fmt(format_args!("  Hardware-Connect: FEHLER - {}\n", error_text()));
        return;
    }
    crate::console::write_fmt(format_args!("  Registerzugriff: {} @ {:#x}\n", register_access_name(), register_base()));
    crate::console::write_fmt(format_args!(
        "  MAC: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}\n",
        s.mac[0], s.mac[1], s.mac[2], s.mac[3], s.mac[4], s.mac[5]
    ));
    if s.link_up {
        if s.speed_mbps > 0 {
            crate::console::write_fmt(format_args!("  Ethernet-Link: UP - {} Mbit/s {}\n", s.speed_mbps, if s.full_duplex { "Full Duplex" } else { "Half Duplex" }));
        } else {
            crate::console::write_fmt(format_args!("  Ethernet-Link: UP (PHY/MII; Geschwindigkeit wird noch ausgehandelt)\n"));
        }
    } else {
        crate::console::write_fmt(format_args!("  Ethernet-Link: DOWN\n"));
    }
    crate::console::write_fmt(format_args!("  RX/TX DMA rings: {}\n", if s.dma_ready { "READY (PCI Bus Master aktiv)" } else { "FEHLER" }));
    if !s.dma_ready {
        crate::console::write_fmt(format_args!("  DMA Grund: {}\n", error_text()));
        crate::console::write_fmt(format_args!(
            "  DMA Schritt={} Fehler-VA={:#x} RX-PA={:#x} TX-PA={:#x} Paging={}\n",
            DMA_STAGE.load(Ordering::SeqCst),
            DMA_BAD_VIRT.load(Ordering::SeqCst),
            DMA_RX_RING_PHYS.load(Ordering::SeqCst),
            DMA_TX_RING_PHYS.load(Ordering::SeqCst),
            crate::paging::status_text(),
        ));
    }
    crate::console::write_fmt(format_args!("  HW RX: {} frames / {} bad, TX: {} frames / {} busy\n", s.rx_frames, s.rx_bad, s.tx_frames, s.tx_busy));
}
