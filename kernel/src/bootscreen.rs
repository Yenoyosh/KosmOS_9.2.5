use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::console;

const ST_PENDING: u8 = 0;
const ST_ACTIVE: u8 = 1;
const ST_READY: u8 = 2;
const ST_OFFLINE: u8 = 3;

const MSG_CORE: u8 = 0;
const MSG_WAIT_INPUT: u8 = 1;
const MSG_INPUT: u8 = 2;
const MSG_STORAGE: u8 = 3;
const MSG_NETWORK: u8 = 4;
const MSG_SESSION: u8 = 5;

static CORE: AtomicU8 = AtomicU8::new(ST_PENDING);
static STORAGE: AtomicU8 = AtomicU8::new(ST_PENDING);
static INPUT: AtomicU8 = AtomicU8::new(ST_PENDING);
static NETWORK: AtomicU8 = AtomicU8::new(ST_PENDING);
static MESSAGE: AtomicU8 = AtomicU8::new(MSG_CORE);
static SPINNER_FRAME: AtomicU8 = AtomicU8::new(0);
static BOOT_LOADING: AtomicBool = AtomicBool::new(false);

const BG: [u8; 3] = [246, 248, 252];
const SURFACE: [u8; 3] = [255, 255, 255];
const SHADOW: [u8; 3] = [226, 231, 239];
const TEXT: [u8; 3] = [23, 31, 43];
const MUTED: [u8; 3] = [105, 116, 134];
const ACCENT: [u8; 3] = [39, 104, 232];
const ACCENT_SOFT: [u8; 3] = [184, 205, 247];
const TRACK: [u8; 3] = [225, 230, 238];
const READY: [u8; 3] = [27, 157, 93];
const OFFLINE: [u8; 3] = [207, 78, 78];
const ACTIVE: [u8; 3] = [39, 104, 232];

#[inline]
fn fill(x: usize, y: usize, w: usize, h: usize, c: [u8; 3]) {
    console::gfx_fill_rect_rgb(x, y, w, h, c[0], c[1], c[2]);
}

fn rounded_rect(x: usize, y: usize, w: usize, h: usize, c: [u8; 3]) {
    if w < 16 || h < 16 {
        fill(x, y, w, h, c);
        return;
    }
    fill(x + 8, y, w - 16, h, c);
    fill(x, y + 8, w, h - 16, c);
    fill(x + 4, y + 2, w - 8, h - 4, c);
    fill(x + 2, y + 4, w - 4, h - 8, c);
}

#[inline]
fn text_width(text: &str, scale: usize) -> usize {
    text.len().saturating_mul(8).saturating_mul(scale)
}

fn text(x: usize, y: usize, scale: usize, s: &str, c: [u8; 3]) {
    console::gfx_draw_text_rgb(x, y, scale, s, c[0], c[1], c[2]);
}

fn centered(screen_w: usize, y: usize, scale: usize, s: &str, c: [u8; 3]) {
    let tw = text_width(s, scale);
    text(screen_w.saturating_sub(tw) / 2, y, scale, s, c);
}

fn dot(cx: usize, cy: usize, c: [u8; 3]) {
    if cx < 5 || cy < 5 { return; }
    fill(cx - 4, cy - 2, 9, 5, c);
    fill(cx - 2, cy - 4, 5, 9, c);
    fill(cx - 3, cy - 3, 7, 7, c);
}

fn check(x: usize, y: usize, c: [u8; 3]) {
    let mut i = 0isize;
    while i < 2 {
        console::gfx_draw_line_rgb(
            x as isize,
            y as isize + 5 + i,
            x as isize + 4,
            y as isize + 9 + i,
            c[0], c[1], c[2],
        );
        console::gfx_draw_line_rgb(
            x as isize + 4,
            y as isize + 9 + i,
            x as isize + 12,
            y as isize + 1 + i,
            c[0], c[1], c[2],
        );
        i += 1;
    }
}

fn status_name(status: u8) -> &'static str {
    match status {
        ST_ACTIVE => "WORKING",
        ST_READY => "READY",
        ST_OFFLINE => "OFFLINE",
        _ => "WAITING",
    }
}

fn status_color(status: u8) -> [u8; 3] {
    match status {
        ST_ACTIVE => ACTIVE,
        ST_READY => READY,
        ST_OFFLINE => OFFLINE,
        _ => TRACK,
    }
}

fn message_text() -> &'static str {
    match MESSAGE.load(Ordering::Relaxed) {
        MSG_WAIT_INPUT => "Press Enter to continue",
        MSG_INPUT => "Initializing input hardware...",
        MSG_STORAGE => "Checking storage path...",
        MSG_NETWORK => "Initializing network hardware...",
        MSG_SESSION => "Starting KosmOS session...",
        _ => "Initializing boot core...",
    }
}

fn draw_spinner(frame: u8) {
    let Some((w, h)) = console::pixel_dimensions() else { return; };
    let title_y = (h / 7).max(42);
    let cx = w / 2;
    let cy = title_y + 92;

    // Clear only the spinner box so waiting for Enter can animate cheaply.
    fill(cx.saturating_sub(50), cy.saturating_sub(50), 100, 100, BG);

    let points: [(isize, isize); 12] = [
        (0, -30), (15, -26), (26, -15), (30, 0), (26, 15), (15, 26),
        (0, 30), (-15, 26), (-26, 15), (-30, 0), (-26, -15), (-15, -26),
    ];
    let lead = (frame as usize) % points.len();
    let mut i = 0usize;
    while i < points.len() {
        let age = (lead + points.len() - i) % points.len();
        let c = if age == 0 {
            ACCENT
        } else if age <= 2 {
            ACCENT_SOFT
        } else {
            TRACK
        };
        let px = (cx as isize + points[i].0).max(0) as usize;
        let py = (cy as isize + points[i].1).max(0) as usize;
        dot(px, py, c);
        i += 1;
    }

    // Quiet center mark; it makes the spinner feel KosmOS-specific.
    rounded_rect(cx.saturating_sub(12), cy.saturating_sub(12), 24, 24, SURFACE);
    text(cx.saturating_sub(4), cy.saturating_sub(8), 1, "K", ACCENT);
}

fn draw_status_row(card_x: usize, row_y: usize, card_w: usize, label: &str, status: u8) {
    let c = status_color(status);
    dot(card_x + 28, row_y + 8, c);
    text(card_x + 48, row_y, 1, label, TEXT);

    let state = status_name(status);
    let state_w = text_width(state, 1);
    let state_x = card_x + card_w - 26 - state_w;
    text(state_x, row_y, 1, state, if status == ST_PENDING { MUTED } else { c });
    if status == ST_READY && state_x >= 22 {
        check(state_x - 20, row_y + 1, READY);
    }
}

fn progress_value() -> usize {
    let values = [
        CORE.load(Ordering::Relaxed),
        STORAGE.load(Ordering::Relaxed),
        INPUT.load(Ordering::Relaxed),
        NETWORK.load(Ordering::Relaxed),
    ];
    let mut units = 0usize;
    let mut i = 0usize;
    while i < values.len() {
        units += match values[i] {
            ST_READY | ST_OFFLINE => 2,
            ST_ACTIVE => 1,
            _ => 0,
        };
        i += 1;
    }
    units
}

fn render_all() {
    let Some((w, h)) = console::pixel_dimensions() else { return; };
    let buffered = console::desktop_backbuffer_begin_full();
    console::begin_bulk_draw();
    console::clear_text_layer();
    console::gfx_clear_rgb(BG[0], BG[1], BG[2]);

    let title_y = (h / 7).max(42);
    centered(w, title_y, 2, "KosmOS", TEXT);
    centered(w, title_y + 40, 1, crate::version::TEXT, MUTED);

    draw_spinner(SPINNER_FRAME.load(Ordering::Relaxed));
    centered(w, title_y + 148, 1, "Starting up", TEXT);
    centered(w, title_y + 174, 1, message_text(), MUTED);

    let card_w = if w >= 620 { 520 } else { w.saturating_sub(48).max(280) };
    let card_h = 196usize;
    let card_x = w.saturating_sub(card_w) / 2;
    let card_y = (title_y + 218).min(h.saturating_sub(card_h + 58));

    rounded_rect(card_x + 4, card_y + 7, card_w, card_h, SHADOW);
    rounded_rect(card_x, card_y, card_w, card_h, SURFACE);

    draw_status_row(card_x, card_y + 24, card_w, "BOOT CORE", CORE.load(Ordering::Relaxed));
    draw_status_row(card_x, card_y + 64, card_w, "STORAGE", STORAGE.load(Ordering::Relaxed));
    draw_status_row(card_x, card_y + 104, card_w, "INPUT", INPUT.load(Ordering::Relaxed));
    draw_status_row(card_x, card_y + 144, card_w, "NETWORK", NETWORK.load(Ordering::Relaxed));

    let track_w = card_w.saturating_sub(56);
    let track_x = card_x + 28;
    let track_y = card_y + card_h - 14;
    rounded_rect(track_x, track_y, track_w, 4, TRACK);
    let fill_w = track_w.saturating_mul(progress_value()) / 8;
    if fill_w > 0 {
        rounded_rect(track_x, track_y, fill_w.max(4), 4, ACCENT);
    }

    console::end_bulk_draw();
    if buffered {
        console::desktop_backbuffer_present();
    }
}

pub fn start() {
    BOOT_LOADING.store(true, Ordering::Relaxed);
    CORE.store(ST_ACTIVE, Ordering::Relaxed);
    STORAGE.store(ST_PENDING, Ordering::Relaxed);
    INPUT.store(ST_PENDING, Ordering::Relaxed);
    NETWORK.store(ST_PENDING, Ordering::Relaxed);
    MESSAGE.store(MSG_CORE, Ordering::Relaxed);
    SPINNER_FRAME.store(0, Ordering::Relaxed);
    render_all();
}

pub fn core_ready() {
    CORE.store(ST_READY, Ordering::Relaxed);
    MESSAGE.store(MSG_WAIT_INPUT, Ordering::Relaxed);
    INPUT.store(ST_ACTIVE, Ordering::Relaxed);
    tick_and_render();
}

pub fn waiting_for_enter() {
    MESSAGE.store(MSG_WAIT_INPUT, Ordering::Relaxed);
    INPUT.store(ST_ACTIVE, Ordering::Relaxed);
    render_progress();
}

pub fn initializing_input() {
    MESSAGE.store(MSG_INPUT, Ordering::Relaxed);
    INPUT.store(ST_ACTIVE, Ordering::Relaxed);
    tick_and_render();
}

pub fn input_ready() {
    INPUT.store(ST_READY, Ordering::Relaxed);
    MESSAGE.store(MSG_STORAGE, Ordering::Relaxed);
    STORAGE.store(ST_ACTIVE, Ordering::Relaxed);
    tick_and_render();
}

pub fn storage_result(ready: bool) {
    STORAGE.store(if ready { ST_READY } else { ST_OFFLINE }, Ordering::Relaxed);
    MESSAGE.store(MSG_NETWORK, Ordering::Relaxed);
    NETWORK.store(ST_ACTIVE, Ordering::Relaxed);
    tick_and_render();
}

pub fn network_result(ready: bool) {
    NETWORK.store(if ready { ST_READY } else { ST_OFFLINE }, Ordering::Relaxed);
    MESSAGE.store(MSG_SESSION, Ordering::Relaxed);
    tick_and_render();
}

pub fn session_starting() {
    MESSAGE.store(MSG_SESSION, Ordering::Relaxed);
    BOOT_LOADING.store(false, Ordering::Relaxed);
}

/// Called infrequently from synchronous USB waits. Never runs after desktop boot.
pub fn heartbeat_from_usb_wait(spins: usize) {
    if BOOT_LOADING.load(Ordering::Relaxed) && spins > 0 && (spins & 0x1fffff) == 0 {
        tick();
    }
}

pub fn tick() {
    let frame = SPINNER_FRAME.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    draw_spinner(frame);
}

fn tick_and_render() {
    SPINNER_FRAME.fetch_add(1, Ordering::Relaxed);
    render_progress();
}

// The title and background are immutable. Repaint only the live status elements.
fn render_progress(){
    let Some((w,h))=console::pixel_dimensions() else{return;};
    let title_y=(h/7).max(42);
    let card_w=if w>=620{520}else{w.saturating_sub(48).max(280)};
    let card_x=w.saturating_sub(card_w)/2;
    let card_y=(title_y+218).min(h.saturating_sub(196+58));
    // Extremely small framebuffers retain the proven full layout path.
    if w<320||h<460{render_all();return;}
    console::begin_bulk_draw();
    draw_spinner(SPINNER_FRAME.load(Ordering::Relaxed));
    fill(0,title_y+170,w,23,BG);
    centered(w,title_y+174,1,message_text(),MUTED);
    for (dy,label,state) in [(24,"BOOT CORE",CORE.load(Ordering::Relaxed)),(64,"STORAGE",STORAGE.load(Ordering::Relaxed)),(104,"INPUT",INPUT.load(Ordering::Relaxed)),(144,"NETWORK",NETWORK.load(Ordering::Relaxed))]{
        fill(card_x+16,card_y+dy-2,card_w-32,22,SURFACE);
        draw_status_row(card_x,card_y+dy,card_w,label,state);
    }
    let track_w=card_w.saturating_sub(56);let track_x=card_x+28;let track_y=card_y+182;
    rounded_rect(track_x,track_y,track_w,4,TRACK);let progress=track_w.saturating_mul(progress_value())/8;
    if progress>0{rounded_rect(track_x,track_y,progress.max(4),4,ACCENT);}
    console::end_bulk_draw();
}
