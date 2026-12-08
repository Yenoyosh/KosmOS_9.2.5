//! KosmOS IPv4 network stack - v1.2 (v7.80.073).
//!
//! The stack is intentionally small and bounded: no heap, one DHCP lease, an
//! eight-entry ARP cache, one DNS query and one TCP connection at a time.  That
//! is enough for the KosmOS browser while keeping the code explainable for the
//! project.  `ntwdrv.rs` owns RTL8168 DMA; this file owns Ethernet/ARP/IPv4,
//! ICMP, UDP, DHCP, DNS and TCP.
#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use crate::spinlock::SpinLock;

pub const ETH_HEADER_LEN: usize = 14;
pub const ARP_PACKET_LEN: usize = 28;
pub const IPV4_MIN_HEADER_LEN: usize = 20;
pub const UDP_HEADER_LEN: usize = 8;
pub const TCP_MIN_HEADER_LEN: usize = 20;
pub const ICMP_ECHO_HEADER_LEN: usize = 8;

pub const ETHERTYPE_IPV4: u16 = 0x0800;
pub const ETHERTYPE_ARP: u16 = 0x0806;
pub const IP_PROTO_ICMP: u8 = 1;
pub const IP_PROTO_TCP: u8 = 6;
pub const IP_PROTO_UDP: u8 = 17;

const DHCP_CLIENT_PORT: u16 = 68;
const DHCP_SERVER_PORT: u16 = 67;
const DNS_CLIENT_PORT: u16 = 49153;
const DNS_SERVER_PORT: u16 = 53;
const DHCP_MAGIC: [u8; 4] = [99, 130, 83, 99];
const TICKS_PER_SECOND: u64 = 20;
const DHCP_RETRY_TICKS: u64 = TICKS_PER_SECOND * 3;
const DNS_RETRY_TICKS: u64 = TICKS_PER_SECOND * 2;
const DNS_MAX_RETRIES: u8 = 6;
const DNS_CACHE_TICKS: u64 = TICKS_PER_SECOND * 300;
const TCP_RETRY_TICKS: u64 = TICKS_PER_SECOND * 2;
const ARP_RETRY_TICKS: u64 = TICKS_PER_SECOND;
const ARP_CACHE_SIZE: usize = 8;
const DNS_HOST_CAP: usize = 96;

const DHCP_IDLE: u8 = 0;
const DHCP_DISCOVER: u8 = 1;
const DHCP_REQUEST: u8 = 2;
const DHCP_BOUND: u8 = 3;
const DHCP_FAILED: u8 = 4;

const TCP_CLOSED: u8 = 0;
const TCP_WAIT_ARP: u8 = 1;
const TCP_SYN_SENT: u8 = 2;
const TCP_ESTABLISHED: u8 = 3;
const TCP_FIN_WAIT: u8 = 4;
const TCP_REMOTE_CLOSED: u8 = 5;
const TCP_ERROR: u8 = 6;

const TCP_FIN: u16 = 0x01;
const TCP_SYN: u16 = 0x02;
const TCP_RST: u16 = 0x04;
const TCP_PSH: u16 = 0x08;
const TCP_ACK: u16 = 0x10;

static INITIALIZED: AtomicBool = AtomicBool::new(false);
static TIMER_TICKS: AtomicU64 = AtomicU64::new(0);
static RX_FRAMES: AtomicU64 = AtomicU64::new(0);
static RX_ARP: AtomicU64 = AtomicU64::new(0);
static RX_IPV4: AtomicU64 = AtomicU64::new(0);
static RX_UDP: AtomicU64 = AtomicU64::new(0);
static RX_TCP: AtomicU64 = AtomicU64::new(0);
static RX_ICMP: AtomicU64 = AtomicU64::new(0);
static RX_OTHER: AtomicU64 = AtomicU64::new(0);
static RX_BAD: AtomicU64 = AtomicU64::new(0);
static TX_FRAMES: AtomicU64 = AtomicU64::new(0);
static LAST_ETHERTYPE: AtomicU32 = AtomicU32::new(0);
static IP_IDENT: AtomicU32 = AtomicU32::new(1);
static DNS_ID_COUNTER: AtomicU32 = AtomicU32::new(1);

// 8.2.2: keep the 8.1.8 TCP state machine intact.  TLS only selects
// which upper layer receives callbacks; it does not replace tcp_send(),
// ACK handling, retransmission timing, or the hardware/boot path.
const TCP_OWNER_WEB: u32 = 0;
const TCP_OWNER_TLS: u32 = 1;
static TCP_OWNER: AtomicU32 = AtomicU32::new(TCP_OWNER_WEB);
pub fn tcp_owner_web() { TCP_OWNER.store(TCP_OWNER_WEB, Ordering::Release); }
pub fn tcp_owner_tls() { TCP_OWNER.store(TCP_OWNER_TLS, Ordering::Release); }
fn tcp_is_tls_owner() -> bool { TCP_OWNER.load(Ordering::Acquire) == TCP_OWNER_TLS }

#[derive(Clone, Copy, Debug)]
pub struct EthernetHeader {
    pub destination: [u8; 6],
    pub source: [u8; 6],
    pub ether_type: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct ArpPacket {
    pub operation: u16,
    pub sender_mac: [u8; 6],
    pub sender_ip: [u8; 4],
    pub target_mac: [u8; 6],
    pub target_ip: [u8; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct Ipv4Header {
    pub header_len: usize,
    pub total_len: usize,
    pub protocol: u8,
    pub source: [u8; 4],
    pub destination: [u8; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct NetworkConfig {
    pub configured: bool,
    pub ip: [u8; 4],
    pub subnet: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub dhcp_server: [u8; 4],
    pub lease_seconds: u32,
}

impl NetworkConfig {
    const fn empty() -> Self {
        Self {
            configured: false,
            ip: [0; 4],
            subnet: [0; 4],
            gateway: [0; 4],
            dns: [0; 4],
            dhcp_server: [0; 4],
            lease_seconds: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NetworkHandleStatus {
    pub initialized: bool,
    pub hardware_ready: bool,
    pub link_up: bool,
    pub packet_io_ready: bool,
    pub configured: bool,
    pub dhcp_state: u8,
    pub dns_pending: bool,
    pub tcp_state: u8,
    pub ip: [u8; 4],
    pub subnet: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub rx_frames: u64,
    pub rx_bad: u64,
    pub tx_frames: u64,
    pub last_ethertype: u16,
}

#[derive(Clone, Copy)]
struct ArpEntry {
    valid: bool,
    ip: [u8; 4],
    mac: [u8; 6],
    stamp: u64,
}

const EMPTY_ARP: ArpEntry = ArpEntry { valid: false, ip: [0; 4], mac: [0; 6], stamp: 0 };

struct NetState {
    config: NetworkConfig,
    dhcp_state: u8,
    dhcp_xid: u32,
    dhcp_offer: [u8; 4],
    dhcp_server: [u8; 4],
    dhcp_last_tx: u64,
    dhcp_retries: u8,

    arp: [ArpEntry; ARP_CACHE_SIZE],
    last_arp_ip: [u8; 4],
    last_arp_tx: u64,

    dns_pending: bool,
    dns_failed: bool,
    dns_id: u16,
    dns_host: [u8; DNS_HOST_CAP],
    dns_host_len: usize,
    dns_result: [u8; 4],
    dns_last_tx: u64,
    dns_retries: u8,
    dns_cache_host: [u8; DNS_HOST_CAP],
    dns_cache_host_len: usize,
    dns_cache_result: [u8; 4],
    dns_cache_stamp: u64,

    tcp_state: u8,
    tcp_remote_ip: [u8; 4],
    tcp_remote_port: u16,
    tcp_local_port: u16,
    tcp_seq: u32,
    tcp_ack: u32,
    tcp_last_tx: u64,
    tcp_retries: u8,
    tcp_route_mac: [u8; 6],
    tcp_route_valid: bool,
    tcp_connected_event: bool,
    tls_pending: [u8; 1360],
    tls_pending_len: usize,
    tls_pending_seq: u32,
    tls_pending_tick: u64,
    tls_pending_retries: u8,

    ping_pending: bool,
    ping_target: [u8; 4],
    ping_id: u16,
    ping_seq: u16,
    ping_reply: bool,
    ping_timed_out: bool,
    ping_last_tx: u64,
}

impl NetState {
    const fn new() -> Self {
        Self {
            config: NetworkConfig::empty(),
            dhcp_state: DHCP_IDLE,
            dhcp_xid: 0,
            dhcp_offer: [0; 4],
            dhcp_server: [0; 4],
            dhcp_last_tx: 0,
            dhcp_retries: 0,
            arp: [EMPTY_ARP; ARP_CACHE_SIZE],
            last_arp_ip: [0; 4],
            last_arp_tx: 0,
            dns_pending: false,
            dns_failed: false,
            dns_id: 0,
            dns_host: [0; DNS_HOST_CAP],
            dns_host_len: 0,
            dns_result: [0; 4],
            dns_last_tx: 0,
            dns_retries: 0,
            dns_cache_host: [0; DNS_HOST_CAP],
            dns_cache_host_len: 0,
            dns_cache_result: [0; 4],
            dns_cache_stamp: 0,
            tcp_state: TCP_CLOSED,
            tcp_remote_ip: [0; 4],
            tcp_remote_port: 0,
            tcp_local_port: 49152,
            tcp_seq: 0,
            tcp_ack: 0,
            tcp_last_tx: 0,
            tcp_retries: 0,
            tcp_route_mac: [0; 6],
            tcp_route_valid: false,
            tcp_connected_event: false,
            tls_pending: [0; 1360], tls_pending_len: 0, tls_pending_seq: 0,
            tls_pending_tick: 0, tls_pending_retries: 0,
            ping_pending: false,
            ping_target: [0; 4],
            ping_id: 0x4B4F,
            ping_seq: 0,
            ping_reply: false,
            ping_timed_out: false,
            ping_last_tx: 0,
        }
    }
}

static TCP_PORT_COUNTER: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static STATE: SpinLock<NetState> = SpinLock::new(NetState::new());

fn now() -> u64 { TIMER_TICKS.load(Ordering::Relaxed) }
pub fn timer_tick() { TIMER_TICKS.fetch_add(1, Ordering::Relaxed); }
pub fn clock_ticks() -> u64 { now() }

fn read_be_u16(bytes: &[u8], off: usize) -> Option<u16> {
    if off.checked_add(2)? > bytes.len() { return None; }
    Some(((bytes[off] as u16) << 8) | bytes[off + 1] as u16)
}

fn read_be_u32(bytes: &[u8], off: usize) -> Option<u32> {
    if off.checked_add(4)? > bytes.len() { return None; }
    Some(((bytes[off] as u32) << 24) | ((bytes[off + 1] as u32) << 16) | ((bytes[off + 2] as u32) << 8) | bytes[off + 3] as u32)
}

fn write_be_u16(bytes: &mut [u8], off: usize, value: u16) -> bool {
    if off.saturating_add(2) > bytes.len() { return false; }
    bytes[off] = (value >> 8) as u8;
    bytes[off + 1] = value as u8;
    true
}

fn write_be_u32(bytes: &mut [u8], off: usize, value: u32) -> bool {
    if off.saturating_add(4) > bytes.len() { return false; }
    bytes[off] = (value >> 24) as u8;
    bytes[off + 1] = (value >> 16) as u8;
    bytes[off + 2] = (value >> 8) as u8;
    bytes[off + 3] = value as u8;
    true
}

fn copy6(src: &[u8]) -> Option<[u8; 6]> {
    if src.len() < 6 { return None; }
    Some([src[0], src[1], src[2], src[3], src[4], src[5]])
}
fn copy4(src: &[u8]) -> Option<[u8; 4]> {
    if src.len() < 4 { return None; }
    Some([src[0], src[1], src[2], src[3]])
}
fn ip_zero(ip: [u8; 4]) -> bool { ip == [0, 0, 0, 0] }
fn ip_broadcast(ip: [u8; 4]) -> bool { ip == [255, 255, 255, 255] }

pub fn init() {
    INITIALIZED.store(true, Ordering::SeqCst);
    RX_FRAMES.store(0, Ordering::SeqCst);
    RX_ARP.store(0, Ordering::SeqCst);
    RX_IPV4.store(0, Ordering::SeqCst);
    RX_UDP.store(0, Ordering::SeqCst);
    RX_TCP.store(0, Ordering::SeqCst);
    RX_ICMP.store(0, Ordering::SeqCst);
    RX_OTHER.store(0, Ordering::SeqCst);
    RX_BAD.store(0, Ordering::SeqCst);
    TX_FRAMES.store(0, Ordering::SeqCst);
    LAST_ETHERTYPE.store(0, Ordering::SeqCst);
    let mut s = STATE.lock();
    *s = NetState::new();
    let mac = crate::ntwdrv::mac_address();
    s.dhcp_xid = 0x4B4F_5300u32 ^ ((mac[2] as u32) << 16) ^ ((mac[4] as u32) << 8) ^ mac[5] as u32;
}

pub fn protocol_core_ready() -> bool { INITIALIZED.load(Ordering::SeqCst) }
pub fn packet_io_ready() -> bool { crate::ntwdrv::packet_io_ready() }
pub fn config() -> NetworkConfig { STATE.lock().config }
pub fn is_configured() -> bool { STATE.lock().config.configured }

pub fn status() -> NetworkHandleStatus {
    let hw = crate::ntwdrv::status();
    let s = STATE.lock();
    NetworkHandleStatus {
        initialized: INITIALIZED.load(Ordering::SeqCst),
        hardware_ready: hw.supported && hw.initialized,
        link_up: hw.link_up,
        packet_io_ready: hw.dma_ready,
        configured: s.config.configured,
        dhcp_state: s.dhcp_state,
        dns_pending: s.dns_pending,
        tcp_state: s.tcp_state,
        ip: s.config.ip,
        subnet: s.config.subnet,
        gateway: s.config.gateway,
        dns: s.config.dns,
        rx_frames: RX_FRAMES.load(Ordering::SeqCst),
        rx_bad: RX_BAD.load(Ordering::SeqCst),
        tx_frames: TX_FRAMES.load(Ordering::SeqCst),
        last_ethertype: LAST_ETHERTYPE.load(Ordering::SeqCst) as u16,
    }
}

pub fn parse_ethernet_header(frame: &[u8]) -> Option<EthernetHeader> {
    if frame.len() < ETH_HEADER_LEN { return None; }
    Some(EthernetHeader { destination: copy6(&frame[0..6])?, source: copy6(&frame[6..12])?, ether_type: read_be_u16(frame, 12)? })
}

pub fn parse_arp(payload: &[u8]) -> Option<ArpPacket> {
    if payload.len() < ARP_PACKET_LEN { return None; }
    if read_be_u16(payload, 0)? != 1 || read_be_u16(payload, 2)? != ETHERTYPE_IPV4 || payload[4] != 6 || payload[5] != 4 { return None; }
    Some(ArpPacket {
        operation: read_be_u16(payload, 6)?,
        sender_mac: copy6(&payload[8..14])?, sender_ip: copy4(&payload[14..18])?,
        target_mac: copy6(&payload[18..24])?, target_ip: copy4(&payload[24..28])?,
    })
}

pub fn parse_ipv4_header(packet: &[u8]) -> Option<Ipv4Header> {
    if packet.len() < IPV4_MIN_HEADER_LEN || packet[0] >> 4 != 4 { return None; }
    let ihl = ((packet[0] & 0x0f) as usize).checked_mul(4)?;
    if ihl < IPV4_MIN_HEADER_LEN || ihl > packet.len() { return None; }
    let total = read_be_u16(packet, 2)? as usize;
    if total < ihl || total > packet.len() { return None; }
    if internet_checksum(&packet[..ihl]) != 0 { return None; }
    // This compact stack intentionally rejects fragmented IPv4 packets.
    let frag = read_be_u16(packet, 6)?;
    if (frag & 0x1fff) != 0 || (frag & 0x2000) != 0 { return None; }
    Some(Ipv4Header { header_len: ihl, total_len: total, protocol: packet[9], source: copy4(&packet[12..16])?, destination: copy4(&packet[16..20])? })
}

pub fn internet_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0usize;
    while i + 1 < data.len() {
        sum = sum.wrapping_add(((data[i] as u32) << 8) | data[i + 1] as u32);
        while (sum >> 16) != 0 { sum = (sum & 0xffff) + (sum >> 16); }
        i += 2;
    }
    if i < data.len() { sum = sum.wrapping_add((data[i] as u32) << 8); }
    while (sum >> 16) != 0 { sum = (sum & 0xffff) + (sum >> 16); }
    !(sum as u16)
}

fn checksum_with_pseudo(src: [u8; 4], dst: [u8; 4], proto: u8, segment: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let add_word = |sum: &mut u32, word: u16| {
        *sum = sum.wrapping_add(word as u32);
        while (*sum >> 16) != 0 { *sum = (*sum & 0xffff) + (*sum >> 16); }
    };
    add_word(&mut sum, u16::from_be_bytes([src[0], src[1]]));
    add_word(&mut sum, u16::from_be_bytes([src[2], src[3]]));
    add_word(&mut sum, u16::from_be_bytes([dst[0], dst[1]]));
    add_word(&mut sum, u16::from_be_bytes([dst[2], dst[3]]));
    add_word(&mut sum, proto as u16);
    add_word(&mut sum, segment.len() as u16);
    let mut i = 0usize;
    while i + 1 < segment.len() {
        add_word(&mut sum, u16::from_be_bytes([segment[i], segment[i + 1]]));
        i += 2;
    }
    if i < segment.len() { add_word(&mut sum, (segment[i] as u16) << 8); }
    !(sum as u16)
}

pub fn build_ipv4_header(source: [u8; 4], destination: [u8; 4], protocol: u8, payload_len: usize, identification: u16, ttl: u8, out: &mut [u8]) -> Option<usize> {
    if out.len() < IPV4_MIN_HEADER_LEN { return None; }
    let total = IPV4_MIN_HEADER_LEN.checked_add(payload_len)?;
    if total > u16::MAX as usize { return None; }
    out[..IPV4_MIN_HEADER_LEN].fill(0);
    out[0] = 0x45;
    write_be_u16(out, 2, total as u16);
    write_be_u16(out, 4, identification);
    write_be_u16(out, 6, 0x4000);
    out[8] = ttl.max(1); out[9] = protocol;
    out[12..16].copy_from_slice(&source); out[16..20].copy_from_slice(&destination);
    let sum = internet_checksum(&out[..IPV4_MIN_HEADER_LEN]);
    write_be_u16(out, 10, sum);
    Some(IPV4_MIN_HEADER_LEN)
}

pub fn build_udp_header(source_port: u16, destination_port: u16, payload_len: usize, out: &mut [u8]) -> Option<usize> {
    let len = UDP_HEADER_LEN.checked_add(payload_len)?;
    if len > u16::MAX as usize || out.len() < UDP_HEADER_LEN { return None; }
    out[..UDP_HEADER_LEN].fill(0);
    write_be_u16(out, 0, source_port); write_be_u16(out, 2, destination_port); write_be_u16(out, 4, len as u16);
    Some(UDP_HEADER_LEN)
}

fn transmit(frame: &[u8]) -> bool {
    if crate::ntwdrv::transmit(frame) { TX_FRAMES.fetch_add(1, Ordering::SeqCst); true } else { false }
}

fn build_ethernet(out: &mut [u8], dst: [u8; 6], src: [u8; 6], ether_type: u16) -> bool {
    if out.len() < ETH_HEADER_LEN { return false; }
    out[0..6].copy_from_slice(&dst); out[6..12].copy_from_slice(&src); write_be_u16(out, 12, ether_type)
}

fn arp_cache_put(s: &mut NetState, ip: [u8; 4], mac: [u8; 6]) {
    if ip_zero(ip) || mac == [0; 6] { return; }
    let stamp = now();
    let mut oldest = 0usize;
    let mut oldest_stamp = u64::MAX;
    let mut i = 0usize;
    while i < s.arp.len() {
        if s.arp[i].valid && s.arp[i].ip == ip {
            s.arp[i] = ArpEntry { valid: true, ip, mac, stamp };
            return;
        }
        if !s.arp[i].valid { oldest = i; oldest_stamp = 0; break; }
        if s.arp[i].stamp < oldest_stamp { oldest = i; oldest_stamp = s.arp[i].stamp; }
        i += 1;
    }
    let _ = oldest_stamp;
    s.arp[oldest] = ArpEntry { valid: true, ip, mac, stamp };
}

fn arp_cache_get(s: &NetState, ip: [u8; 4]) -> Option<[u8; 6]> {
    for e in &s.arp { if e.valid && e.ip == ip { return Some(e.mac); } }
    None
}

fn same_subnet(ip: [u8; 4], other: [u8; 4], mask: [u8; 4]) -> bool {
    let mut i = 0usize;
    while i < 4 {
        if (ip[i] & mask[i]) != (other[i] & mask[i]) { return false; }
        i += 1;
    }
    true
}

fn next_hop(s: &NetState, destination: [u8; 4]) -> [u8; 4] {
    if same_subnet(s.config.ip, destination, s.config.subnet) || ip_zero(s.config.gateway) { destination } else { s.config.gateway }
}

fn send_arp_request_locked(s: &mut NetState, target_ip: [u8; 4]) -> bool {
    if !s.config.configured || ip_zero(target_ip) { return false; }
    let t = now();
    if s.last_arp_ip == target_ip && t.saturating_sub(s.last_arp_tx) < ARP_RETRY_TICKS { return false; }
    let mac = crate::ntwdrv::mac_address();
    let mut frame = [0u8; 64];
    build_ethernet(&mut frame, [0xff; 6], mac, ETHERTYPE_ARP);
    let p = ETH_HEADER_LEN;
    write_be_u16(&mut frame, p, 1); write_be_u16(&mut frame, p + 2, ETHERTYPE_IPV4);
    frame[p + 4] = 6; frame[p + 5] = 4; write_be_u16(&mut frame, p + 6, 1);
    frame[p + 8..p + 14].copy_from_slice(&mac); frame[p + 14..p + 18].copy_from_slice(&s.config.ip);
    frame[p + 18..p + 24].fill(0); frame[p + 24..p + 28].copy_from_slice(&target_ip);
    s.last_arp_ip = target_ip; s.last_arp_tx = t;
    transmit(&frame[..ETH_HEADER_LEN + ARP_PACKET_LEN])
}

fn send_arp_reply_locked(s: &mut NetState, request: ArpPacket) -> bool {
    if !s.config.configured || request.target_ip != s.config.ip { return false; }
    let mac = crate::ntwdrv::mac_address();
    let mut frame = [0u8; 64];
    build_ethernet(&mut frame, request.sender_mac, mac, ETHERTYPE_ARP);
    let p = ETH_HEADER_LEN;
    write_be_u16(&mut frame, p, 1); write_be_u16(&mut frame, p + 2, ETHERTYPE_IPV4);
    frame[p + 4] = 6; frame[p + 5] = 4; write_be_u16(&mut frame, p + 6, 2);
    frame[p + 8..p + 14].copy_from_slice(&mac); frame[p + 14..p + 18].copy_from_slice(&s.config.ip);
    frame[p + 18..p + 24].copy_from_slice(&request.sender_mac); frame[p + 24..p + 28].copy_from_slice(&request.sender_ip);
    transmit(&frame[..ETH_HEADER_LEN + ARP_PACKET_LEN])
}

fn route_mac_locked(s: &mut NetState, destination: [u8; 4]) -> Option<[u8; 6]> {
    if ip_broadcast(destination) { return Some([0xff; 6]); }
    let hop = next_hop(s, destination);
    if let Some(mac) = arp_cache_get(s, hop) { return Some(mac); }
    let _ = send_arp_request_locked(s, hop);
    None
}

fn send_ipv4_locked(s: &mut NetState, destination: [u8; 4], protocol: u8, payload: &[u8], forced_mac: Option<[u8; 6]>) -> bool {
    let src_ip = if s.config.configured { s.config.ip } else { [0; 4] };
    let Some(dst_mac) = forced_mac.or_else(|| route_mac_locked(s, destination)) else { return false; };
    if payload.len().saturating_add(ETH_HEADER_LEN + IPV4_MIN_HEADER_LEN) > 1536 { return false; }
    let mut frame = [0u8; 1536];
    let src_mac = crate::ntwdrv::mac_address();
    build_ethernet(&mut frame, dst_mac, src_mac, ETHERTYPE_IPV4);
    let ip_off = ETH_HEADER_LEN;
    let ident = IP_IDENT.fetch_add(1, Ordering::Relaxed) as u16;
    if build_ipv4_header(src_ip, destination, protocol, payload.len(), ident, 64, &mut frame[ip_off..]).is_none() { return false; }
    let data_off = ip_off + IPV4_MIN_HEADER_LEN;
    frame[data_off..data_off + payload.len()].copy_from_slice(payload);
    transmit(&frame[..data_off + payload.len()])
}

fn send_udp_locked(s: &mut NetState, dst_ip: [u8; 4], src_port: u16, dst_port: u16, data: &[u8], forced_mac: Option<[u8; 6]>) -> bool {
    if data.len().saturating_add(UDP_HEADER_LEN) > 1472 { return false; }
    let mut udp = [0u8; 1480];
    build_udp_header(src_port, dst_port, data.len(), &mut udp);
    udp[UDP_HEADER_LEN..UDP_HEADER_LEN + data.len()].copy_from_slice(data);
    send_ipv4_locked(s, dst_ip, IP_PROTO_UDP, &udp[..UDP_HEADER_LEN + data.len()], forced_mac)
}

fn dhcp_build(s: &NetState, msg_type: u8, out: &mut [u8]) -> Option<usize> {
    if out.len() < 300 { return None; }
    out.fill(0);
    out[0] = 1; out[1] = 1; out[2] = 6; out[3] = 0;
    write_be_u32(out, 4, s.dhcp_xid);
    write_be_u16(out, 10, 0x8000);
    let mac = crate::ntwdrv::mac_address();
    out[28..34].copy_from_slice(&mac);
    out[236..240].copy_from_slice(&DHCP_MAGIC);
    let mut p = 240usize;
    out[p] = 53; out[p + 1] = 1; out[p + 2] = msg_type; p += 3;
    out[p] = 61; out[p + 1] = 7; out[p + 2] = 1; out[p + 3..p + 9].copy_from_slice(&mac); p += 9;
    if msg_type == 3 {
        out[p] = 50; out[p + 1] = 4; out[p + 2..p + 6].copy_from_slice(&s.dhcp_offer); p += 6;
        if !ip_zero(s.dhcp_server) { out[p] = 54; out[p + 1] = 4; out[p + 2..p + 6].copy_from_slice(&s.dhcp_server); p += 6; }
    }
    // subnet, router, DNS, lease time, server id
    out[p] = 55; out[p + 1] = 5; out[p + 2..p + 7].copy_from_slice(&[1, 3, 6, 51, 54]); p += 7;
    out[p] = 255; p += 1;
    Some(p)
}

fn send_dhcp_locked(s: &mut NetState, msg_type: u8) -> bool {
    let mut packet = [0u8; 576];
    let Some(len) = dhcp_build(s, msg_type, &mut packet) else { return false; };
    let ok = send_udp_locked(s, [255; 4], DHCP_CLIENT_PORT, DHCP_SERVER_PORT, &packet[..len], Some([0xff; 6]));
    if ok { s.dhcp_last_tx = now(); s.dhcp_retries = s.dhcp_retries.saturating_add(1); }
    ok
}

pub fn dhcp_restart() {
    let mut s = STATE.lock();
    s.config = NetworkConfig::empty();
    s.dhcp_state = DHCP_IDLE;
    s.dhcp_offer = [0; 4];
    s.dhcp_server = [0; 4];
    s.dhcp_retries = 0;
    s.dhcp_last_tx = 0;
    s.arp.fill(EMPTY_ARP);
    s.last_arp_ip = [0; 4];
    s.last_arp_tx = 0;

    // A new lease invalidates every transaction that depended on the old IP,
    // route or DNS server.  Start them cleanly instead of letting stale state
    // survive a manual DHCP restart or link reconfiguration.
    s.dns_pending = false;
    s.dns_failed = false;
    s.dns_result = [0; 4];
    s.dns_last_tx = 0;
    s.dns_retries = 0;
    s.dns_cache_host.fill(0);
    s.dns_cache_host_len = 0;
    s.dns_cache_result = [0; 4];
    s.dns_cache_stamp = 0;
    s.tls_pending_len = 0;
    s.tcp_state = TCP_CLOSED;
    s.tcp_remote_ip = [0; 4];
    s.tcp_remote_port = 0;
    s.tcp_ack = 0;
    s.tcp_retries = 0;
    s.tcp_last_tx = 0;
    s.tcp_route_mac = [0; 6];
    s.tcp_route_valid = false;
    s.tcp_connected_event = false;
    s.ping_pending = false;
    s.ping_reply = false;
}

fn dhcp_parse_options(data: &[u8], start: usize, msg_type: &mut u8, subnet: &mut [u8; 4], gateway: &mut [u8; 4], dns: &mut [u8; 4], server: &mut [u8; 4], lease: &mut u32) {
    let mut p = start;
    while p < data.len() {
        let code = data[p]; p += 1;
        if code == 255 { break; }
        if code == 0 { continue; }
        if p >= data.len() { break; }
        let len = data[p] as usize; p += 1;
        if p.saturating_add(len) > data.len() { break; }
        match code {
            53 if len >= 1 => *msg_type = data[p],
            1 if len >= 4 => subnet.copy_from_slice(&data[p..p + 4]),
            3 if len >= 4 => gateway.copy_from_slice(&data[p..p + 4]),
            6 if len >= 4 => dns.copy_from_slice(&data[p..p + 4]),
            54 if len >= 4 => server.copy_from_slice(&data[p..p + 4]),
            51 if len >= 4 => *lease = read_be_u32(data, p).unwrap_or(0),
            _ => {}
        }
        p += len;
    }
}

fn handle_dhcp_locked(s: &mut NetState, data: &[u8]) {
    if data.len() < 244 || data[0] != 2 || read_be_u32(data, 4) != Some(s.dhcp_xid) || data[236..240] != DHCP_MAGIC { return; }
    let yiaddr = match copy4(&data[16..20]) { Some(v) => v, None => return };
    let mut msg = 0u8; let mut subnet = [255,255,255,0]; let mut gateway = [0;4]; let mut dns = [0;4]; let mut server = [0;4]; let mut lease = 0u32;
    dhcp_parse_options(data, 240, &mut msg, &mut subnet, &mut gateway, &mut dns, &mut server, &mut lease);
    match msg {
        2 if s.dhcp_state == DHCP_DISCOVER => {
            s.dhcp_offer = yiaddr; s.dhcp_server = server; s.dhcp_state = DHCP_REQUEST; s.dhcp_retries = 0;
            let _ = send_dhcp_locked(s, 3);
        }
        5 if s.dhcp_state == DHCP_REQUEST => {
            s.config = NetworkConfig { configured: true, ip: yiaddr, subnet, gateway, dns, dhcp_server: if ip_zero(server) { s.dhcp_server } else { server }, lease_seconds: lease };
            s.dhcp_state = DHCP_BOUND; s.dhcp_retries = 0; s.arp.fill(EMPTY_ARP);
        }
        6 => { s.config = NetworkConfig::empty(); s.dhcp_state = DHCP_IDLE; s.dhcp_retries = 0; }
        _ => {}
    }
}

fn encode_dns_name(host: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut src = 0usize; let mut dst = 0usize;
    while src < host.len() {
        let start = src;
        while src < host.len() && host[src] != b'.' { src += 1; }
        let len = src - start;
        if len == 0 || len > 63 || dst + 1 + len >= out.len() { return None; }
        out[dst] = len as u8; dst += 1;
        out[dst..dst + len].copy_from_slice(&host[start..src]); dst += len;
        if src < host.len() { src += 1; }
    }
    if dst >= out.len() { return None; }
    out[dst] = 0; Some(dst + 1)
}

fn dns_skip_name(data: &[u8], mut p: usize) -> Option<usize> {
    let mut guard = 0usize;
    while p < data.len() && guard < 128 {
        let b = data[p];
        if b == 0 { return Some(p + 1); }
        if (b & 0xC0) == 0xC0 { if p + 1 < data.len() { return Some(p + 2); } else { return None; } }
        let len = b as usize; p = p.checked_add(1 + len)?; guard += 1;
    }
    None
}

fn dns_server_for_attempt(s: &NetState) -> [u8; 4] {
    // Prefer DHCP DNS. If it drops packets or is missing, retry via two public
    // resolvers instead of turning one lost UDP response into a browser outage.
    if s.dns_retries < 3 && !ip_zero(s.config.dns) { return s.config.dns; }
    if s.dns_retries < 5 { [1, 1, 1, 1] } else { [8, 8, 8, 8] }
}

fn send_dns_query_locked(s: &mut NetState) -> bool {
    if !s.config.configured || s.dns_host_len == 0 { return false; }
    let mut dns = [0u8; 512];
    write_be_u16(&mut dns, 0, s.dns_id); write_be_u16(&mut dns, 2, 0x0100); write_be_u16(&mut dns, 4, 1);
    let Some(name_len) = encode_dns_name(&s.dns_host[..s.dns_host_len], &mut dns[12..]) else { return false; };
    let p = 12 + name_len;
    write_be_u16(&mut dns, p, 1); write_be_u16(&mut dns, p + 2, 1);
    let dns_ip = dns_server_for_attempt(s);
    let ok = send_udp_locked(s, dns_ip, DNS_CLIENT_PORT, DNS_SERVER_PORT, &dns[..p + 4], None);
    if ok { s.dns_last_tx = now(); s.dns_retries = s.dns_retries.saturating_add(1); }
    ok
}

pub fn parse_ipv4_text(text: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4]; let mut i = 0usize;
    for part in text.split('.') {
        if i >= 4 || part.is_empty() { return None; }
        out[i] = part.parse::<u8>().ok()?; i += 1;
    }
    if i == 4 { Some(out) } else { None }
}

pub fn dns_begin(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.');
    if let Some(ip) = parse_ipv4_text(host) {
        let mut s = STATE.lock(); s.dns_result = ip; s.dns_pending = false; s.dns_failed = false; return true;
    }
    let bytes = host.as_bytes();
    if bytes.is_empty() || bytes.len() > DNS_HOST_CAP { return false; }
    let mut s = STATE.lock();

    // Never overwrite a different in-flight query. 8.9.0 could do exactly
    // that when browser/updater/TLS overlapped, making the eventual response
    // look like a random transaction-ID mismatch/timeout.
    if s.dns_pending {
        return s.dns_host_len == bytes.len() && s.dns_host[..bytes.len()].eq_ignore_ascii_case(bytes);
    }

    let cache_hit = s.dns_cache_host_len == bytes.len()
        && s.dns_cache_host[..bytes.len()].eq_ignore_ascii_case(bytes)
        && !ip_zero(s.dns_cache_result)
        && now().saturating_sub(s.dns_cache_stamp) <= DNS_CACHE_TICKS;
    if cache_hit {
        s.dns_result = s.dns_cache_result; s.dns_pending = false; s.dns_failed = false; return true;
    }

    s.dns_host.fill(0); s.dns_host[..bytes.len()].copy_from_slice(bytes); s.dns_host_len = bytes.len();
    let seq = DNS_ID_COUNTER.fetch_add(1, Ordering::Relaxed) as u16;
    s.dns_id = 0x4B53u16.wrapping_add(seq).wrapping_add(now() as u16);
    if s.dns_id == 0 { s.dns_id = 1; }
    s.dns_result = [0;4]; s.dns_pending = true; s.dns_failed = false; s.dns_retries = 0; s.dns_last_tx = 0;
    true
}

/// Cancel only the outstanding DNS transaction. Cached successful answers stay
/// available so Back/Reload and repeated asset requests do not hit DNS again.
pub fn dns_cancel() {
    let mut s = STATE.lock();
    s.dns_pending = false; s.dns_failed = false; s.dns_result = [0;4];
    s.dns_host_len = 0; s.dns_last_tx = 0; s.dns_retries = 0;
}

pub fn dns_result() -> Option<[u8; 4]> {
    let s = STATE.lock(); if !s.dns_pending && !s.dns_failed && !ip_zero(s.dns_result) { Some(s.dns_result) } else { None }
}
pub fn dns_pending() -> bool { STATE.lock().dns_pending }
pub fn dns_failed() -> bool { STATE.lock().dns_failed }

fn handle_dns_locked(s: &mut NetState, data: &[u8]) {
    if !s.dns_pending || data.len() < 12 || read_be_u16(data, 0) != Some(s.dns_id) { return; }
    let flags = read_be_u16(data, 2).unwrap_or(0);
    if (flags & 0x8000) == 0 { return; }
    let rcode = flags & 0x000F;
    if rcode == 3 { s.dns_pending = false; s.dns_failed = true; return; } // NXDOMAIN is definitive.
    if rcode != 0 || (flags & 0x0200) != 0 {
        // SERVFAIL/REFUSED/truncated: keep the transaction alive so drive_dns()
        // can retry another resolver instead of failing the whole browser.
        if s.dns_retries >= DNS_MAX_RETRIES { s.dns_pending=false; s.dns_failed=true; }
        else { s.dns_last_tx = 0; }
        return;
    }
    let qd = read_be_u16(data, 4).unwrap_or(0) as usize;
    let an = read_be_u16(data, 6).unwrap_or(0) as usize;
    let ns = read_be_u16(data, 8).unwrap_or(0) as usize;
    let ar = read_be_u16(data, 10).unwrap_or(0) as usize;
    let mut p = 12usize;
    let mut q = 0usize;
    while q < qd {
        let Some(n) = dns_skip_name(data, p) else { s.dns_pending=false; s.dns_failed=true; return; };
        p = n.saturating_add(4); if p > data.len() { s.dns_pending=false; s.dns_failed=true; return; } q += 1;
    }
    // Some resolvers put the final A record in authority/additional after a
    // CNAME. 8.9.0 scanned answers only, then falsely reported DNS failure.
    let total = an.saturating_add(ns).saturating_add(ar);
    let mut a = 0usize;
    while a < total && p < data.len() {
        let Some(n) = dns_skip_name(data, p) else { break; }; p = n;
        if p + 10 > data.len() { break; }
        let typ = read_be_u16(data, p).unwrap_or(0); let class = read_be_u16(data, p + 2).unwrap_or(0); let rdlen = read_be_u16(data, p + 8).unwrap_or(0) as usize; p += 10;
        if p + rdlen > data.len() { break; }
        if typ == 1 && class == 1 && rdlen == 4 {
            let ip = [data[p], data[p+1], data[p+2], data[p+3]];
            s.dns_result = ip; s.dns_pending = false; s.dns_failed = false;
            let hn=s.dns_host_len.min(DNS_HOST_CAP);let mut cache_host=[0u8;DNS_HOST_CAP];cache_host[..hn].copy_from_slice(&s.dns_host[..hn]);
            s.dns_cache_host=cache_host;s.dns_cache_host_len=hn;s.dns_cache_result=ip;s.dns_cache_stamp=now();
            return;
        }
        p += rdlen; a += 1;
    }
    if s.dns_retries >= DNS_MAX_RETRIES { s.dns_pending = false; s.dns_failed = true; } else { s.dns_last_tx = 0; }
}

fn tcp_checksum(src: [u8; 4], dst: [u8; 4], segment: &[u8]) -> u16 { checksum_with_pseudo(src, dst, IP_PROTO_TCP, segment) }

// This encoder is shared by the actual wire sender and packet regression tests.
fn encode_tcp_segment(s: &NetState, flags: u16, payload: &[u8], tcp: &mut [u8;1460]) -> usize {
    tcp.fill(0);
    let header_len = if flags & TCP_SYN != 0 { 24 } else { TCP_MIN_HEADER_LEN };
    write_be_u16(tcp, 0, s.tcp_local_port); write_be_u16(tcp, 2, s.tcp_remote_port);
    write_be_u32(tcp, 4, s.tcp_seq); write_be_u32(tcp, 8, s.tcp_ack);
    tcp[12] = ((header_len / 4) as u8) << 4;
    // MSS 1360, no IPv4 fragmentation.
    if flags & TCP_SYN != 0 { tcp[20..24].copy_from_slice(&[2, 4, 5, 80]); }
    tcp[13] = (flags & 0x3F) as u8;
    write_be_u16(tcp, 14, 32768);
    tcp[header_len..header_len + payload.len()].copy_from_slice(payload);
    let n = header_len + payload.len();
    let c = tcp_checksum(s.config.ip, s.tcp_remote_ip, &tcp[..n]);
    write_be_u16(tcp, 16, c);
    n
}
fn send_tcp_segment_locked(s: &mut NetState, flags: u16, payload: &[u8]) -> bool {
    if !s.config.configured || !s.tcp_route_valid || payload.len() > 1400 { return false; }
    let mut tcp = [0u8; 1460];
    let len = encode_tcp_segment(s, flags, payload, &mut tcp);
    let remote_ip = s.tcp_remote_ip;
    let route_mac = s.tcp_route_mac;
    let ok = send_ipv4_locked(s, remote_ip, IP_PROTO_TCP, &tcp[..len], Some(route_mac));
    if ok {
        let mut advance = payload.len() as u32;
        if (flags & TCP_SYN) != 0 { advance = advance.wrapping_add(1); }
        if (flags & TCP_FIN) != 0 { advance = advance.wrapping_add(1); }
        s.tcp_seq = s.tcp_seq.wrapping_add(advance);
        s.tcp_last_tx = now();
    }
    ok
}

pub fn tcp_connect(remote_ip: [u8; 4], remote_port: u16) -> bool {
    if ip_zero(remote_ip) || remote_port == 0 { return false; }
    let mut s = STATE.lock();
    if !s.config.configured { return false; }
    s.tls_pending_len = 0;
    s.tcp_state = TCP_WAIT_ARP; s.tcp_remote_ip = remote_ip; s.tcp_remote_port = remote_port;
    s.tcp_local_port = 49152u16 + ((TCP_PORT_COUNTER.fetch_add(1,Ordering::Relaxed) as u16) & 0x3fff);
    s.tcp_seq = 0x4B4F_0000u32 ^ (now() as u32).rotate_left(7) ^ (s.tcp_local_port as u32).rotate_left(17); s.tcp_ack = 0;
    s.tcp_retries = 0; s.tcp_last_tx = 0; s.tcp_route_valid = false; s.tcp_connected_event = false;
    true
}

pub fn tcp_connected() -> bool { STATE.lock().tcp_state == TCP_ESTABLISHED }

/// Drop the single bounded TCP transaction locally.  Used before a new browser
/// navigation so stale packets from an older request cannot own the state.
pub fn tcp_abort() {
    let mut s = STATE.lock();
    s.tls_pending_len = 0;
    s.tcp_state = TCP_CLOSED;
    s.tcp_remote_ip = [0; 4];
    s.tcp_remote_port = 0;
    s.tcp_ack = 0;
    s.tcp_retries = 0;
    s.tcp_last_tx = 0;
    s.tcp_route_mac = [0; 6];
    s.tcp_route_valid = false;
    s.tcp_connected_event = false;
}

pub fn tcp_state_code() -> u8 { STATE.lock().tcp_state }
pub fn tcp_state_name() -> &'static str {
    match tcp_state_code() { TCP_CLOSED=>"CLOSED", TCP_WAIT_ARP=>"WAIT_ARP", TCP_SYN_SENT=>"SYN_SENT", TCP_ESTABLISHED=>"ESTABLISHED", TCP_FIN_WAIT=>"FIN_WAIT", TCP_REMOTE_CLOSED=>"REMOTE_CLOSED", _=>"ERROR" }
}

pub fn tcp_send(payload: &[u8]) -> bool {
    let mut s = STATE.lock();
    if s.tcp_state != TCP_ESTABLISHED { return false; }
    send_tcp_segment_locked(&mut s, TCP_ACK | TCP_PSH, payload)
}

/// One outstanding TLS segment, retained until cumulatively acknowledged.
/// HTTP keeps its existing non-blocking sender; the blocking TLS adapter waits.
pub fn tcp_tls_send(payload: &[u8]) -> bool {
    let mut s = STATE.lock();
    if s.tcp_state != TCP_ESTABLISHED || s.tls_pending_len != 0 || payload.len() > 1360 { return false; }
    let seq = s.tcp_seq;
    if !send_tcp_segment_locked(&mut s, TCP_ACK | TCP_PSH, payload) { return false; }
    s.tls_pending[..payload.len()].copy_from_slice(payload);
    s.tls_pending_len = payload.len(); s.tls_pending_seq = seq;
    s.tls_pending_tick = now(); s.tls_pending_retries = 0;
    true
}
pub fn tcp_tls_acked() -> bool { STATE.lock().tls_pending_len == 0 }

pub fn tcp_close() {
    let mut s = STATE.lock();
    if s.tcp_state == TCP_ESTABLISHED {
        if send_tcp_segment_locked(&mut s, TCP_ACK | TCP_FIN, &[]) { s.tcp_state = TCP_FIN_WAIT; }
    } else { s.tcp_state = TCP_CLOSED; }
}

#[derive(Clone, Copy)]
struct TcpDispatch<'a> {
    data: Option<&'a [u8]>,
    closed: bool,
    error: Option<&'static str>,
}

impl<'a> TcpDispatch<'a> {
    const fn none() -> Self { Self { data: None, closed: false, error: None } }
}

fn handle_tcp_locked<'a>(s: &mut NetState, src_ip: [u8; 4], dst_ip: [u8; 4], seg: &'a [u8]) -> TcpDispatch<'a> {
    let mut dispatch = TcpDispatch::none();
    if seg.len() < TCP_MIN_HEADER_LEN || !s.config.configured || dst_ip != s.config.ip { return dispatch; }
    let src_port = read_be_u16(seg, 0).unwrap_or(0); let dst_port = read_be_u16(seg, 2).unwrap_or(0);
    if src_ip != s.tcp_remote_ip || src_port != s.tcp_remote_port || dst_port != s.tcp_local_port { return dispatch; }
    if tcp_checksum(src_ip, dst_ip, seg) != 0 { RX_BAD.fetch_add(1, Ordering::SeqCst); return dispatch; }
    let seq = read_be_u32(seg, 4).unwrap_or(0); let ack = read_be_u32(seg, 8).unwrap_or(0);
    let data_off = ((seg[12] >> 4) as usize).saturating_mul(4);
    if data_off < TCP_MIN_HEADER_LEN || data_off > seg.len() { return dispatch; }
    let flags = seg[13] as u16;
    if (flags & TCP_RST) != 0 {
        s.tcp_state = TCP_ERROR;
        dispatch.error = Some("TCP RST");
        return dispatch;
    }
    if s.tcp_state == TCP_SYN_SENT && (flags & (TCP_SYN | TCP_ACK)) == (TCP_SYN | TCP_ACK) {
        if ack != s.tcp_seq { return dispatch; }
        s.tcp_ack = seq.wrapping_add(1);
        s.tcp_state = TCP_ESTABLISHED;
        s.tcp_retries = 0;
        s.tcp_connected_event = true;
        let _ = send_tcp_segment_locked(s, TCP_ACK, &[]);
        return dispatch;
    }
    if s.tcp_state != TCP_ESTABLISHED && s.tcp_state != TCP_FIN_WAIT { return dispatch; }
    if flags & TCP_ACK != 0 && s.tls_pending_len != 0 {
        let end = s.tls_pending_seq.wrapping_add(s.tls_pending_len as u32);
        if ack == end { s.tls_pending_len = 0; }
    }
    let payload = &seg[data_off..];
    if !payload.is_empty() {
        // Accept an unseen suffix of a retransmission overlapping the receive
        // edge, as well as an exact in-order segment. Never append duplicates.
        let overlap = s.tcp_ack.wrapping_sub(seq) as usize;
        if overlap < payload.len() {
            let fresh = &payload[overlap..];
            s.tcp_ack = s.tcp_ack.wrapping_add(fresh.len() as u32);
            dispatch.data = Some(fresh);
        }
        // Duplicate/out-of-order data is not appended. ACK the next byte we
        // actually expect; a conforming sender will retransmit the gap.
        let _ = send_tcp_segment_locked(s, TCP_ACK, &[]);
    }
    if (flags & TCP_FIN) != 0 {
        let fin_seq = seq.wrapping_add(payload.len() as u32);
        if fin_seq == s.tcp_ack {
            s.tcp_ack = s.tcp_ack.wrapping_add(1);
            let _ = send_tcp_segment_locked(s, TCP_ACK, &[]);
            s.tcp_state = TCP_REMOTE_CLOSED;
            dispatch.closed = true;
        } else {
            // FIN arrived beyond a missing data range.  Keep the connection
            // open and ACK the current receive edge so the sender retransmits.
            let _ = send_tcp_segment_locked(s, TCP_ACK, &[]);
        }
    }
    dispatch
}

fn send_icmp_echo_locked(s: &mut NetState, target: [u8; 4], id: u16, seq: u16, reply: bool, payload: &[u8]) -> bool {
    let mut icmp = [0u8; 256]; let len = 8usize.saturating_add(payload.len()); if len > icmp.len() { return false; }
    icmp[0] = if reply {0} else {8}; icmp[1] = 0; write_be_u16(&mut icmp, 4, id); write_be_u16(&mut icmp, 6, seq); icmp[8..len].copy_from_slice(payload);
    let c = internet_checksum(&icmp[..len]); write_be_u16(&mut icmp, 2, c);
    send_ipv4_locked(s, target, IP_PROTO_ICMP, &icmp[..len], None)
}

pub fn ping_start(target: [u8; 4]) -> bool {
    let mut s = STATE.lock(); if !s.config.configured { return false; }
    s.ping_seq = s.ping_seq.wrapping_add(1);
    s.ping_target = target;
    s.ping_pending = true;
    s.ping_reply = false;
    s.ping_timed_out = false;
    s.ping_last_tx = now();
    let id=s.ping_id; let seq=s.ping_seq;
    if send_icmp_echo_locked(&mut s, target, id, seq, false, b"KosmOS ping") { true }
    else { s.ping_pending = false; false }
}
pub fn ping_reply_received() -> bool { STATE.lock().ping_reply }
pub fn ping_timed_out() -> bool { STATE.lock().ping_timed_out }

fn handle_icmp_locked(s: &mut NetState, src: [u8;4], packet: &[u8]) {
    if packet.len() < 8 || internet_checksum(packet) != 0 { return; }
    let typ = packet[0]; let id = read_be_u16(packet,4).unwrap_or(0); let seq=read_be_u16(packet,6).unwrap_or(0);
    if typ == 8 && s.config.configured {
        let _ = send_icmp_echo_locked(s, src, id, seq, true, &packet[8..]);
    } else if typ == 0 && s.ping_pending && src == s.ping_target && id == s.ping_id && seq == s.ping_seq {
        s.ping_reply = true; s.ping_pending = false; s.ping_timed_out = false;
    }
}

fn handle_udp_locked(s: &mut NetState, src_ip: [u8;4], data: &[u8]) {
    if data.len() < UDP_HEADER_LEN { return; }
    let src_port=read_be_u16(data,0).unwrap_or(0); let dst_port=read_be_u16(data,2).unwrap_or(0); let len=read_be_u16(data,4).unwrap_or(0) as usize;
    if len < UDP_HEADER_LEN || len > data.len() { return; }
    let payload=&data[UDP_HEADER_LEN..len];
    if dst_port == DHCP_CLIENT_PORT && src_port == DHCP_SERVER_PORT { handle_dhcp_locked(s,payload); }
    else if dst_port == DNS_CLIENT_PORT && src_port == DNS_SERVER_PORT { let _=src_ip; handle_dns_locked(s,payload); }
}

fn handle_ipv4_locked<'a>(s: &mut NetState, payload: &'a [u8]) -> (bool, TcpDispatch<'a>) {
    let Some(ip) = parse_ipv4_header(payload) else { return (false, TcpDispatch::none()); };
    if s.config.configured && ip.destination != s.config.ip && !ip_broadcast(ip.destination) {
        return (true, TcpDispatch::none());
    }
    let body=&payload[ip.header_len..ip.total_len];
    let mut tcp_dispatch = TcpDispatch::none();
    match ip.protocol {
        IP_PROTO_ICMP => { RX_ICMP.fetch_add(1,Ordering::SeqCst); handle_icmp_locked(s,ip.source,body); }
        IP_PROTO_UDP => { RX_UDP.fetch_add(1,Ordering::SeqCst); handle_udp_locked(s,ip.source,body); }
        IP_PROTO_TCP => { RX_TCP.fetch_add(1,Ordering::SeqCst); tcp_dispatch=handle_tcp_locked(s,ip.source,ip.destination,body); }
        _ => { RX_OTHER.fetch_add(1,Ordering::SeqCst); }
    }
    (true, tcp_dispatch)
}

pub fn receive_frame(frame: &[u8]) -> bool {
    let Some(eth)=parse_ethernet_header(frame) else { RX_BAD.fetch_add(1,Ordering::SeqCst); return false; };
    RX_FRAMES.fetch_add(1,Ordering::SeqCst); LAST_ETHERTYPE.store(eth.ether_type as u32,Ordering::SeqCst);
    let payload=&frame[ETH_HEADER_LEN..];
    let mut dispatch = TcpDispatch::none();
    let result = {
        let mut s=STATE.lock();
        match eth.ether_type {
            ETHERTYPE_ARP => {
                let Some(arp)=parse_arp(payload) else { RX_BAD.fetch_add(1,Ordering::SeqCst); return false; };
                RX_ARP.fetch_add(1,Ordering::SeqCst); arp_cache_put(&mut s,arp.sender_ip,arp.sender_mac);
                if arp.operation==1 { let _=send_arp_reply_locked(&mut s,arp); }
                true
            }
            ETHERTYPE_IPV4 => {
                let (ok, event)=handle_ipv4_locked(&mut s,payload);
                dispatch=event;
                if ok { RX_IPV4.fetch_add(1,Ordering::SeqCst); true } else { RX_BAD.fetch_add(1,Ordering::SeqCst); false }
            }
            _ => { RX_OTHER.fetch_add(1,Ordering::SeqCst); true }
        }
    };

    // Upper layers have their own locks.  Never call them while STATE is held:
    // WebAccess can in turn call tcp_send()/tcp_close(), which needs STATE.
    if tcp_is_tls_owner() {
        if let Some(msg)=dispatch.error { crate::tls_transport::on_tcp_error(msg); }
        if let Some(data)=dispatch.data { crate::tls_transport::on_tcp_data(data); }
        if dispatch.closed { crate::tls_transport::on_tcp_closed(); }
    } else {
        if let Some(msg)=dispatch.error { crate::webaccess::on_tcp_error(msg); }
        if let Some(data)=dispatch.data { crate::webaccess::on_tcp_data(data); }
        if dispatch.closed { crate::webaccess::on_tcp_closed(); }
    }
    result
}

fn drive_dhcp(s: &mut NetState) {
    if s.config.configured { s.dhcp_state=DHCP_BOUND; return; }
    let t=now();
    match s.dhcp_state {
        DHCP_IDLE => { s.dhcp_state=DHCP_DISCOVER; s.dhcp_retries=0; let _=send_dhcp_locked(s,1); }
        DHCP_DISCOVER => {
            if t.saturating_sub(s.dhcp_last_tx)>=DHCP_RETRY_TICKS {
                if s.dhcp_retries>=5 { s.dhcp_state=DHCP_FAILED; } else { let _=send_dhcp_locked(s,1); }
            }
        }
        DHCP_REQUEST => {
            if t.saturating_sub(s.dhcp_last_tx)>=DHCP_RETRY_TICKS {
                if s.dhcp_retries>=5 { s.dhcp_state=DHCP_IDLE; s.dhcp_retries=0; } else { let _=send_dhcp_locked(s,3); }
            }
        }
        DHCP_FAILED => { if t.saturating_sub(s.dhcp_last_tx)>=TICKS_PER_SECOND*10 { s.dhcp_state=DHCP_IDLE; s.dhcp_retries=0; } }
        _=>{}
    }
}

fn drive_ping(s: &mut NetState) {
    if s.ping_pending && now().saturating_sub(s.ping_last_tx) >= TICKS_PER_SECOND * 2 {
        s.ping_pending = false;
        s.ping_reply = false;
        s.ping_timed_out = true;
    }
}

fn drive_dns(s: &mut NetState) {
    if !s.dns_pending { return; }
    let t=now();
    if s.dns_last_tx==0 || t.saturating_sub(s.dns_last_tx)>=DNS_RETRY_TICKS {
        if s.dns_retries>=DNS_MAX_RETRIES { s.dns_pending=false; s.dns_failed=true; return; }
        let _=send_dns_query_locked(s);
    }
}

fn drive_tcp(s: &mut NetState) -> Option<&'static str> {
    match s.tcp_state {
        TCP_WAIT_ARP => {
            let remote_ip = s.tcp_remote_ip;
            if let Some(mac)=route_mac_locked(s,remote_ip) {
                s.tcp_route_mac=mac; s.tcp_route_valid=true; s.tcp_retries=0;
                if send_tcp_segment_locked(s,TCP_SYN,&[]) { s.tcp_state=TCP_SYN_SENT; s.tcp_retries=1; }
            }
        }
        TCP_SYN_SENT => {
            if now().saturating_sub(s.tcp_last_tx)>=TCP_RETRY_TICKS {
                if s.tcp_retries>=5 {
                    s.tcp_state=TCP_ERROR;
                    return Some("TCP connect timeout");
                } else {
                    // send_tcp_segment advances seq for SYN. Retransmit with the
                    // original sequence number and restore it if the NIC was busy.
                    let advanced_seq=s.tcp_seq;
                    s.tcp_seq=s.tcp_seq.wrapping_sub(1);
                    if send_tcp_segment_locked(s,TCP_SYN,&[]) {
                        s.tcp_retries=s.tcp_retries.saturating_add(1);
                    } else {
                        s.tcp_seq=advanced_seq;
                    }
                }
            }
        }
        TCP_ESTABLISHED if s.tls_pending_len != 0 => {
            if now().saturating_sub(s.tls_pending_tick) >= TICKS_PER_SECOND {
                if s.tls_pending_retries >= 6 {
                    s.tcp_state = TCP_ERROR;
                    return Some("TCP TLS data acknowledgement timeout");
                }
                let data = s.tls_pending;
                let len = s.tls_pending_len;
                let next = s.tcp_seq;
                s.tcp_seq = s.tls_pending_seq;
                let _ = send_tcp_segment_locked(s, TCP_ACK | TCP_PSH, &data[..len]);
                s.tcp_seq = next;
                s.tls_pending_tick = now();
                s.tls_pending_retries += 1;
            }
        }
        _=>{}
    }
    None
}

/// Main-loop poll. Hardware RX is polled before protocol timers so replies can
/// advance DHCP/DNS/TCP state in the same iteration.
pub fn poll() {
    if !INITIALIZED.load(Ordering::SeqCst) { return; }
    crate::ntwdrv::poll();
    let hw=crate::ntwdrv::status();
    if !hw.initialized || !hw.dma_ready { return; }
    // Do not gate DHCP/DNS/TCP on the RTL shortcut link bit. RX/TX and DHCP
    // provide a stronger liveness signal on the FUTRO S900 / RTL8111E path.

    // Drive protocol state while holding the network lock, then dispatch any
    // upper-layer callback after releasing it.  This is important because the
    // HTTP connected callback immediately sends data through tcp_send(), which
    // itself needs STATE and would otherwise deadlock the non-reentrant lock.
    let (connected_event, tcp_error) = {
        let mut s=STATE.lock();
        drive_dhcp(&mut s);
        drive_ping(&mut s);
        let mut tcp_error=None;
        if s.config.configured {
            drive_dns(&mut s);
            tcp_error=drive_tcp(&mut s);
        }
        let event=s.tcp_connected_event;
        s.tcp_connected_event=false;
        (event,tcp_error)
    };
    if tcp_is_tls_owner() {
        if let Some(msg)=tcp_error { crate::tls_transport::on_tcp_error(msg); }
        if connected_event { crate::tls_transport::on_tcp_connected(); }
    } else {
        if let Some(msg)=tcp_error { crate::webaccess::on_tcp_error(msg); }
        if connected_event { crate::webaccess::on_tcp_connected(); }
    }
}

pub fn dhcp_state_name(code:u8)->&'static str { match code {DHCP_IDLE=>"IDLE",DHCP_DISCOVER=>"DISCOVER",DHCP_REQUEST=>"REQUEST",DHCP_BOUND=>"BOUND",DHCP_FAILED=>"FAILED",_=>"?"} }

fn print_ip(label:&str,ip:[u8;4]) { crate::console::write_fmt(format_args!("  {}: {}.{}.{}.{}\n",label,ip[0],ip[1],ip[2],ip[3])); }

pub fn status_report() {
    let st=status(); let hw=crate::ntwdrv::status();
    let (dhcp_retries, dns_failed, dns_retries, tcp_retries, ping_pending, ping_reply, ping_timeout, lease, arp_entries) = {
        let s = STATE.lock();
        let mut arp_entries = 0usize;
        let mut i = 0usize;
        while i < s.arp.len() { if s.arp[i].valid { arp_entries += 1; } i += 1; }
        (s.dhcp_retries, s.dns_failed, s.dns_retries, s.tcp_retries, s.ping_pending, s.ping_reply, s.ping_timed_out, s.config.lease_seconds, arp_entries)
    };
    crate::console::write_fmt(format_args!("NETWORKHANDLE 3.2 - Ethernet/ARP/IPv4/ICMP/UDP/DHCP/DNS/TCP\n"));
    crate::console::write_fmt(format_args!("  NIC/DMA: {}   Link: {}\n",if st.packet_io_ready{"READY"}else{"NOT READY"},if st.link_up{"UP"}else{"DOWN"}));
    crate::console::write_fmt(format_args!("  DHCP: {} (retries {})\n",dhcp_state_name(st.dhcp_state),dhcp_retries));
    if st.configured {
        print_ip("IPv4",st.ip); print_ip("Subnet",st.subnet); print_ip("Gateway",st.gateway); print_ip("DNS",st.dns);
        crate::console::write_fmt(format_args!("  DHCP lease: {} s   ARP cache: {}/{}\n",lease,arp_entries,ARP_CACHE_SIZE));
    }
    crate::console::write_fmt(format_args!("  DNS: {} (retries {})   TCP: {} (retries {})\n",if st.dns_pending{"PENDING"}else if dns_failed{"FAILED"}else{"IDLE/READY"},dns_retries,tcp_state_name(),tcp_retries));
    crate::console::write_fmt(format_args!("  ICMP ping: {}\n",if ping_pending{"WAITING"}else if ping_reply{"REPLY RECEIVED"}else if ping_timeout{"TIMEOUT"}else{"IDLE"}));
    crate::console::write_fmt(format_args!("  SW RX: {} (bad {}) TX: {} | ARP {} IPv4 {} ICMP {} UDP {} TCP {}\n",st.rx_frames,st.rx_bad,st.tx_frames,RX_ARP.load(Ordering::Relaxed),RX_IPV4.load(Ordering::Relaxed),RX_ICMP.load(Ordering::Relaxed),RX_UDP.load(Ordering::Relaxed),RX_TCP.load(Ordering::Relaxed)));
    crate::console::write_fmt(format_args!("  HW RX: {} (bad {}) TX: {} (busy {})  last EtherType: 0x{:04X}\n",hw.rx_frames,hw.rx_bad,hw.tx_frames,hw.tx_busy,st.last_ethertype));
    crate::console::write_fmt(format_args!("  Pipeline: NIC -> DHCP -> ARP -> DNS/ICMP -> TCP -> HTTP RAW -> Parser\n"));
    crate::console::write_fmt(format_args!("  Browser transport: HTTP/1.1 + HTTPS/TLS 1.3 bereit.\n"));
}

#[cfg(test)] mod tls_tcp_tests {
 use super::*;
 fn state()->NetState{let mut s=NetState::new();s.config.configured=true;s.config.ip=[10,0,0,2];s.tcp_remote_ip=[10,0,0,1];s.tcp_remote_port=443;s.tcp_local_port=50000;s.tcp_state=TCP_ESTABLISHED;s.tcp_seq=103;s.tcp_ack=500;s.tls_pending_seq=100;s.tls_pending_len=3;s}
 fn segment(s:&NetState,seq:u32,ack:u32,data:&[u8])->std::vec::Vec<u8>{let mut p=std::vec![0;20+data.len()];write_be_u16(&mut p,0,443);write_be_u16(&mut p,2,50000);write_be_u32(&mut p,4,seq);write_be_u32(&mut p,8,ack);p[12]=0x50;p[13]=TCP_ACK as u8;p[20..].copy_from_slice(data);let c=tcp_checksum(s.tcp_remote_ip,s.config.ip,&p);write_be_u16(&mut p,16,c);p}
 #[test]fn acknowledges_only_sent_tls_end(){let mut s=state();for(ack,expected)in [(104,3),(101,3),(103,0)]{let p=segment(&s,500,ack,&[]);let(src,dst)=(s.tcp_remote_ip,s.config.ip);handle_tcp_locked(&mut s,src,dst,&p);assert_eq!(s.tls_pending_len,expected);}}
 #[test]fn duplicate_and_gap_do_not_corrupt_tls_stream(){let mut s=state();let(src,dst)=(s.tcp_remote_ip,s.config.ip);let p=segment(&s,500,103,b"abc");assert_eq!(handle_tcp_locked(&mut s,src,dst,&p).data,Some(&b"abc"[..]));assert!(handle_tcp_locked(&mut s,src,dst,&p).data.is_none());let p=segment(&s,506,103,b"ghi");assert!(handle_tcp_locked(&mut s,src,dst,&p).data.is_none());assert_eq!(s.tcp_ack,503);let p=segment(&s,503,103,b"def");assert_eq!(handle_tcp_locked(&mut s,src,dst,&p).data,Some(&b"def"[..]));}
}

#[cfg(test)] mod outgoing_packet_tests {
 use super::*;
 #[test] fn wire_flags_window_options_and_checksum() {
  let mut s=NetState::new();s.config.ip=[192,168,2,114];s.tcp_remote_ip=[93,184,216,34];
  s.tcp_local_port=49153;s.tcp_remote_port=443;s.tcp_seq=123456;s.tcp_ack=67890;
  for flags in [TCP_SYN,TCP_ACK,TCP_ACK|TCP_PSH,TCP_ACK|TCP_FIN] {
   let payload:&[u8]=if flags&TCP_PSH!=0 {b"TLS data"}else{b""};
   let mut bytes=[0u8;1460];let n=encode_tcp_segment(&s,flags,payload,&mut bytes);
   let h=if flags&TCP_SYN!=0{24}else{20};
   assert_eq!(bytes[13],flags as u8);assert_eq!(&bytes[14..16],&[128,0]);
   assert_eq!((bytes[12]>>4)as usize*4,h);assert_eq!(n,h+payload.len());
   assert_eq!(&bytes[h..n],payload);assert_eq!(tcp_checksum(s.config.ip,s.tcp_remote_ip,&bytes[..n]),0);
   assert_eq!(&bytes[4..8],&123456u32.to_be_bytes());assert_eq!(&bytes[8..12],&67890u32.to_be_bytes());
   if h==24{assert_eq!(&bytes[20..24],&[2,4,5,80]);}
  }
 }
}
