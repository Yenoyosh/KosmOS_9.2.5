#![allow(dead_code)]
use alloc::vec::Vec;
use core::cmp::min;
use core::sync::atomic::{AtomicUsize, Ordering};
/// 0=ColorWave, 1=gull, 2=Saturn, 3=Mystic Mountain; >=100=installed add-on.
pub static WALLPAPER_CHOICE:AtomicUsize=AtomicUsize::new(3);
use core::fmt::{self, Write};

use bootloader_api::info::{FrameBuffer, FrameBufferInfo, PixelFormat};
use crate::{modern_font, terminal_font, ui_font};
#[cfg(not(test))]
use x86_64::instructions::interrupts;
#[cfg(test)]
mod interrupts {pub fn disable(){} pub fn without_interrupts<R>(f:impl FnOnce()->R)->R{f()}}

use crate::input::InputEvent;
use crate::sync::Locked;


const GLYPH_WIDTH: usize = 8;
const GLYPH_HEIGHT: usize = 16;
const MAX_COLS: usize = 160;
const MAX_ROWS: usize = 64;
const HISTORY_ROWS: usize = 16;
const FG: [u8; 3] = [0xFF, 0xFF, 0xFF];
const BG: [u8; 3] = [0x05, 0x08, 0x12];
const MOUSE_COLOR: [u8; 3] = [0xFF, 0xFF, 0xFF];
const MOUSE_EDGE: [u8; 3] = [0x28, 0x33, 0x40];
const MOUSE_ACCENT: [u8; 3] = [0x78, 0xB8, 0xFF];
const MOUSE_SHADOW: [u8; 3] = [0x8C, 0x98, 0xA6];
const MOUSE_SIZE: usize = crate::fluent_cursor::SIZE;

// Framebuffer software composition and drawing helpers:
// Keep one preallocated RAM backbuffer so Desktop rendering can finish a frame
// off-screen and present it atomically. 16 MiB covers common BIOS/VBE modes
// up to 2560x1440x32bpp. Larger/odd framebuffers safely fall back to the old
// direct path instead of failing boot.
const DESKTOP_BACKBUFFER_CAP_BYTES: usize = 16 * 1024 * 1024;

#[repr(C, align(64))]
struct DesktopBackBuffer([u8; DESKTOP_BACKBUFFER_CAP_BYTES]);

static mut DESKTOP_BACKBUFFER: DesktopBackBuffer = DesktopBackBuffer([0; DESKTOP_BACKBUFFER_CAP_BYTES]);

#[inline(always)]
fn desktop_backbuffer_ptr() -> *mut u8 {
    core::ptr::addr_of_mut!(DESKTOP_BACKBUFFER) as *mut u8
}

static CONSOLE: Locked<Option<FrameBufferConsole>> = Locked::new(None);

const CAPTURE_CAP: usize = 8192;

struct ConsoleCapture {
    active: bool,
    clear_requested: bool,
    buf: [u8; CAPTURE_CAP],
    len: usize,
}

impl ConsoleCapture {
    const fn new() -> Self {
        Self { active: false, clear_requested: false, buf: [0; CAPTURE_CAP], len: 0 }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let mut i = 0usize;
        while i < bytes.len() && self.len + 1 < CAPTURE_CAP {
            self.buf[self.len] = bytes[i];
            self.len += 1;
            i += 1;
        }
    }
}

struct CaptureWriter<'a> {
    capture: &'a mut ConsoleCapture,
}

impl fmt::Write for CaptureWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            let mut tmp = [0u8; 4];
            let bytes = normalized_ascii_bytes(ch, &mut tmp);
            self.capture.push_bytes(bytes);
        }
        Ok(())
    }
}

static CAPTURE: Locked<ConsoleCapture> = Locked::new(ConsoleCapture::new());

fn normalized_ascii_bytes<'a>(ch: char, tmp: &'a mut [u8; 4]) -> &'a [u8] {
    let mapped = normalized_display_char(ch);
    mapped.encode_utf8(tmp).as_bytes()
}

fn normalized_display_char(ch: char) -> char {
    match ch {
        'ä' | 'ö' | 'ü' | 'ß' | 'Ä' | 'Ö' | 'Ü' | '€' | '´' | '²' | '³' | '{' | '}' => ch,
        '–' | '—' => '-',
        '„' | '“' | '”' => '"',
        '‚' | '‘' | '’' => '\'',
        _ if ch.is_ascii() => ch,
        _ => '?',
    }
}

pub fn capture_begin() {
    interrupts::without_interrupts(|| {
        let mut cap = CAPTURE.lock();
        cap.active = true;
        cap.clear_requested = false;
        cap.len = 0;
        cap.buf.fill(0);
    });
}

pub fn capture_end(out: &mut [u8]) -> (usize, bool) {
    interrupts::without_interrupts(|| {
        let mut cap = CAPTURE.lock();
        let len = cap.len.min(out.len());
        out[..len].copy_from_slice(&cap.buf[..len]);
        let clear = cap.clear_requested;
        cap.active = false;
        cap.clear_requested = false;
        cap.len = 0;
        (len, clear)
    })
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct FramebufferSnapshot{pub address:usize,pub width:usize,pub height:usize,pub stride:usize,pub bytes_per_pixel:usize,pub byte_len:usize,pub buffer_len:usize}
pub fn framebuffer_snapshot()->Option<FramebufferSnapshot>{
    interrupts::without_interrupts(||{let guard=CONSOLE.lock();let c=guard.as_ref()?;let width=c.info.width;let height=c.info.height;let stride=c.info.stride;let bytes_per_pixel=c.info.bytes_per_pixel;let byte_len=c.info.byte_len;if width==0||height==0||bytes_per_pixel==0||stride<width||c.buffer.len()<byte_len{return None;}Some(FramebufferSnapshot{address:c.buffer.as_ptr()as usize,width,height,stride,bytes_per_pixel,byte_len,buffer_len:c.buffer.len()})})
}
/// Writes black once to the physical framebuffer without destroying the saved
/// desktop/backbuffer state. The compositor is redrawn when ScrnDrv wakes.
pub fn blank_framebuffer(){
    interrupts::without_interrupts(||{let mut guard=CONSOLE.lock();if let Some(c)=guard.as_mut(){c.backbuffer_active=false;c.present_rect=None;c.mouse_saved=false;c.buffer.fill(0);}});
}
/// Restore the text console path. Desktop mode uses the full compositor repaint.
pub fn recover_framebuffer(){interrupts::without_interrupts(||{let mut guard=CONSOLE.lock();if let Some(c)=guard.as_mut(){c.redraw_all();}});}

pub fn init(framebuffer: FrameBuffer) {
    interrupts::without_interrupts(|| {
        let mut console = CONSOLE.lock();
        *console = Some(FrameBufferConsole::new(framebuffer));
        if let Some(console) = console.as_mut() {
            console.clear();
        }
    });
}

pub fn write_event(event: InputEvent) {
    if crate::scrndrv::energy_saver_active(){return;}
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.apply_event(event);
        }
    });
}

pub fn write_fmt(args: fmt::Arguments<'_>) {
    if crate::setup_visual::is_active()||crate::scrndrv::energy_saver_active(){return;}
    interrupts::without_interrupts(|| {
        {
            let mut cap = CAPTURE.lock();
            if cap.active {
                let mut writer = CaptureWriter { capture: &mut cap };
                let _ = writer.write_fmt(args);
                return;
            }
        }
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let _ = console.write_fmt(args);
        }
    });
}

pub fn clear_screen() {
    interrupts::without_interrupts(|| {
        {
            let mut cap = CAPTURE.lock();
            if cap.active {
                cap.clear_requested = true;
                cap.len = 0;
                cap.buf.fill(0);
                return;
            }
        }
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.clear();
        }
    });
}

pub fn blue_screen() {
    const BSOD_BG: [u8; 3] = [0x00, 0x20, 0xAA];
    const BSOD_FG: [u8; 3] = [0xF0, 0xF0, 0xF0];

    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            // Emergency output must always target the real framebuffer, even if
            // a Desktop frame was interrupted halfway through composition.
            console.backbuffer_active = false;
            console.present_rect = None;
            console.transparent_text = false;
            console.font_style = FontStyle::Terminal;
            if console.mouse_visible && console.mouse_saved {
                console.restore_mouse_region(console.mouse_saved_x, console.mouse_saved_y);
            }
            console.mouse_visible = false;
            console.bulk_draw = true;
            console.fg_color = BSOD_FG;
            console.bg_color = BSOD_BG;
            console.draw_clip = None;
            console.clear();

            console.bulk_draw = false;
        }
    });
}

pub fn dimensions() -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard.as_ref().map(|console| (console.state.cols, console.state.rows))
    })
}

pub fn cursor_pos() -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard
            .as_ref()
            .map(|console| (console.state.cursor_col, console.state.cursor_row))
    })
}

pub fn set_cursor_pos(col: usize, row: usize) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            if console.state.cols == 0 || console.state.rows == 0 {
                return;
            }
            console.state.cursor_col = min(col, console.state.cols.saturating_sub(1));
            console.state.cursor_row = min(row, console.state.rows.saturating_sub(1));
        }
    });
}

pub fn mouse_cell() -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard.as_ref().map(|console| {
            (
                min(console.mouse_x / GLYPH_WIDTH, console.state.cols - 1),
                min(console.mouse_y / GLYPH_HEIGHT, console.state.rows - 1),
            )
        })
    })
}

pub fn mouse_pixel_pos() -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard.as_ref().map(|c| (c.mouse_x, c.mouse_y))
    })
}

pub fn mouse_update(dx: i16, dy: i16, wheel: i8, left_button: bool) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.update_mouse(dx, dy, wheel, left_button);
        }
    });
}

pub fn mouse_set_enabled(enabled: bool) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.set_mouse_visible(enabled);
        }
    });
}

pub fn mouse_repair_now() {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            // Hide the software cursor before UI code redraws anything.
            // Do NOT draw it again here; otherwise UI drawing that follows may save
            // stale pixels and leave mouse trails/particles.
            if console.mouse_visible && console.mouse_saved {
                console.restore_mouse_region(console.mouse_saved_x, console.mouse_saved_y);
            }
        }
    });
}

pub fn mouse_draw_now() {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            if console.mouse_visible && !console.bulk_draw {
                console.draw_mouse();
            }
        }
    });
}

/// Restrict both framebuffer writes and text-layer changes to a cell-aligned
/// damage rectangle. The old clip is restored for nested callers. The enclosing
/// dirty renderer uses bulk drawing, so the cursor is redrawn after clipping.
/// Keep interrupts disabled across the callback: an IRQ must not inherit a
/// transient drawing clip while updating a different screen region.
pub fn with_clip_cells<R>(col: usize, row: usize, w: usize, h: usize, draw: impl FnOnce() -> R) -> R {
    interrupts::without_interrupts(|| {
        let old_clip = {
            let mut guard = CONSOLE.lock();
            if let Some(console) = guard.as_mut() {
                let old = console.draw_clip;
                let mut x0 = col.saturating_mul(GLYPH_WIDTH).min(console.info.width);
                let mut y0 = row.saturating_mul(GLYPH_HEIGHT).min(console.info.height);
                let mut x1 = col.saturating_add(w).saturating_mul(GLYPH_WIDTH).min(console.info.width);
                let mut y1 = row.saturating_add(h).saturating_mul(GLYPH_HEIGHT).min(console.info.height);
                if let Some((ox0, oy0, ox1, oy1)) = old {
                    x0 = x0.max(ox0); y0 = y0.max(oy0);
                    x1 = x1.min(ox1); y1 = y1.min(oy1);
                }
                console.draw_clip = Some((x0, y0, x1.max(x0), y1.max(y0)));
                old
            } else { None }
        };
        let result = draw();
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() { console.draw_clip = old_clip; }
        result
    })
}

pub fn set_cell(col: usize, row: usize, ch: Option<char>) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.set_cell(col, row, ch);
        }
    });
}

pub fn clear_text_layer() {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.state.clear();
            // Text cells are metadata, not framebuffer pixels. Invalidating
            // the *front-buffer* cursor backing here caused ghost cursors.
        }
    });
}

pub fn clear_cells_region(col: usize, row: usize, w: usize, h: usize) {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let max_row = row.saturating_add(h).min(console.state.rows);
            let max_col = col.saturating_add(w).min(console.state.cols);
            let mut yy = row.min(console.state.rows);
            while yy < max_row {
                let mut xx = col.min(console.state.cols);
                while xx < max_col {
                    if console.cell_in_draw_clip(xx, yy) {
                        console.state.cells[yy][xx] = 0;
                    }
                    xx += 1;
                }
                yy += 1;
            }
            // Do NOT invalidate mouse_saved: no pixel was written above.
        }
    });
}

pub fn redraw_cells_region(col: usize, row: usize, w: usize, h: usize) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let max_row = row.saturating_add(h).min(console.state.rows);
            let max_col = col.saturating_add(w).min(console.state.cols);
            let mut yy = row.min(console.state.rows);
            while yy < max_row {
                let mut xx = col.min(console.state.cols);
                while xx < max_col {
                    if console.state.cells[yy][xx] == 0 {
                        console.clear_cell(xx, yy);
                    } else {
                        console.draw_cell(xx, yy);
                    }
                    xx += 1;
                }
                yy += 1;
            }
            if console.mouse_visible && !console.bulk_draw {
                console.draw_mouse();
            }
        }
    });
}

pub fn set_text_transparent(enabled: bool) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.transparent_text = enabled;
        }
    });
}

pub fn pixel_dimensions() -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard.as_ref().map(|console| (console.info.width, console.info.height))
    })
}

/// Copy the currently visible front framebuffer as packed RGB888.
/// The mouse cursor is included exactly as the user sees it. This is used by
/// the F2 screenshot path; all reads happen under the framebuffer lock so the
/// saved PNG cannot contain a half-composited frame.
pub fn screenshot_rgb(out: &mut Vec<u8>) -> Option<(usize, usize)> {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        let c = guard.as_ref()?;
        let w = c.info.width;
        let h = c.info.height;
        let needed = w.checked_mul(h)?.checked_mul(3)?;
        out.clear();
        out.resize(needed, 0);
        let bpp = c.info.bytes_per_pixel;
        let src = c.buffer.as_ptr();
        let mut p = 0usize;
        for y in 0..h {
            for x in 0..w {
                let off = (y*c.info.stride+x)*bpp;
                if off+bpp > c.buffer.len() { return None; }
                let rgb = unsafe { match c.info.pixel_format {
                    PixelFormat::Rgb => [*src.add(off),*src.add(off+1),*src.add(off+2)],
                    PixelFormat::Bgr => [*src.add(off+2),*src.add(off+1),*src.add(off)],
                    PixelFormat::U8 => { let v=*src.add(off); [v,v,v] },
                    _ => return None,
                }};
                out[p..p+3].copy_from_slice(&rgb);
                p += 3;
            }
        }
        Some((w,h))
    })
}

/// Restore any framebuffer rectangle from the *same* immutable background used
/// during full desktop drawing. Important for window dragging, resizing and
/// hover damage: clearing to a flat color left visibly colored trails.
///
/// Resolution-independent nearest-neighbor RGB565, zero allocations, one lock.
pub fn gfx_colorwave_rect(x: usize, y: usize, w: usize, h: usize) {
    if w == 0 || h == 0 { return; }
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        let Some(c) = guard.as_mut() else { return; };
        let mut x0 = x.min(c.info.width);
        let mut y0 = y.min(c.info.height);
        let mut x1 = x.saturating_add(w).min(c.info.width);
        let mut y1 = y.saturating_add(h).min(c.info.height);
        if let Some((cx0,cy0,cx1,cy1)) = c.draw_clip {
            x0=x0.max(cx0); y0=y0.max(cy0);
            x1=x1.min(cx1); y1=y1.min(cy1);
        }
        if x0>=x1 || y0>=y1 { return; }
        let dark=crate::fluent::DARK.load(Ordering::Relaxed);
        crate::wallpaper::with_pixels(WALLPAPER_CHOICE.load(Ordering::Relaxed),dark,|wallpaper,iw,ih|{
            if wallpaper.len()!=iw*ih*2{
                let bg=if dark{[5,8,18]}else{[228,236,248]};
                for py in y0..y1{for px in x0..x1{c.set_pixel(px,py,bg);}}return;
            }
            // Center crop (cover), preserving the aspect ratio on 16:9 and 4:3 screens.
            let sw=c.info.width.max(1);let sh=c.info.height.max(1);
            let (vw,vh)=if iw*sh>ih*sw{((ih*sw/sh).max(1),ih)}else{(iw,(iw*sh/sw).max(1))};
            let scale_x=((vw as u64)<<16)/sw as u64;let scale_y=((vh as u64)<<16)/sh as u64;
            let ox=(iw-vw)/2;let oy=(ih-vh)/2;
            for py in y0..y1{
                let sy=(oy+((py as u64*scale_y)>>16)as usize).min(ih-1);
                let mut scaled_x=(x0 as u64)*scale_x;
                for px in x0..x1{
                    let sx=(ox+(scaled_x>>16)as usize).min(iw-1);
                    let offset=(sy*iw+sx)*2;let packed=u16::from_le_bytes([wallpaper[offset],wallpaper[offset+1]]);
                    c.set_pixel(px,py,[(((packed>>11)&31)*255/31)as u8,(((packed>>5)&63)*255/63)as u8,((packed&31)*255/31)as u8]);
                    scaled_x+=scale_x;
                }
            }
        });
        if c.mouse_visible && !c.bulk_draw { c.draw_mouse(); }
    });
}

pub fn gfx_clear_rgb(r: u8, g: u8, b: u8) {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let color = [r, g, b];
            let mut y = 0usize;
            while y < console.info.height {
                let mut x = 0usize;
                while x < console.info.width {
                    console.set_pixel(x, y, color);
                    x += 1;
                }
                y += 1;
            }
        }
    });
}

pub fn gfx_fill_rect_rgb(x: usize, y: usize, w: usize, h: usize, r: u8, g: u8, b: u8) {
    if w == 0 || h == 0 {
        return;
    }
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let mut start_x = x.min(console.info.width);
            let mut start_y = y.min(console.info.height);
            let mut max_x = (x.saturating_add(w)).min(console.info.width);
            let mut max_y = (y.saturating_add(h)).min(console.info.height);
            if let Some((cx0, cy0, cx1, cy1)) = console.draw_clip {
                start_x = start_x.max(cx0); start_y = start_y.max(cy0);
                max_x = max_x.min(cx1); max_y = max_y.min(cy1);
            }
            let color = [r, g, b];
            let mut py = start_y;
            while py < max_y {
                let mut px = start_x;
                while px < max_x {
                    console.set_pixel(px, py, color);
                    px += 1;
                }
                py += 1;
            }
            if console.mouse_visible && !console.bulk_draw {
                console.draw_mouse();
            }
        }
    });
}

pub fn gfx_frame_rect_rgb(x: usize, y: usize, w: usize, h: usize, t: usize, r: u8, g: u8, b: u8) {
    if w == 0 || h == 0 || t == 0 {
        return;
    }
    let t = t.min(w).min(h);
    gfx_fill_rect_rgb(x, y, w, t, r, g, b);
    gfx_fill_rect_rgb(x, y.saturating_add(h - t), w, t, r, g, b);
    gfx_fill_rect_rgb(x, y, t, h, r, g, b);
    gfx_fill_rect_rgb(x.saturating_add(w - t), y, t, h, r, g, b);
}

/// Full-width 16x16 Arimo antialiased UI typography, independent from 8x16
/// console/editor cell positioning.  No fixed-cell glyph is used for GUI labels.
/// Pixels are clipped before blending, so no glyph can bleed into the next
/// control and m/w/W/O cannot be truncated by the 8-pixel cell edge.
pub fn gfx_proportional_text_width(s: &str) -> usize {
    s.chars().fold(0usize, |w, ch| w.saturating_add(ui_font::advance(normalized_display_char(ch))))
}

pub fn gfx_draw_proportional_text_rgb(x: usize, y: usize, text: &str, r: u8, g: u8, b: u8) {
    gfx_draw_proportional_text_rgb_clipped(x, y, usize::MAX, text, r, g, b);
}

/// max_x is exclusive; all access is bounded in both X and framebuffer Y.
pub fn gfx_draw_proportional_text_rgb_clipped(x: usize, y: usize, max_x: usize, text: &str, r: u8, g: u8, b: u8) {
    if text.is_empty() || max_x <= x { return; }
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        let Some(c) = guard.as_mut() else { return; };
        if c.mouse_visible && c.mouse_saved {
            c.restore_mouse_region(c.mouse_saved_x, c.mouse_saved_y);
        }
        let limit = max_x.min(c.info.width);
        let ink = [r, g, b];
        let available=limit.saturating_sub(x);
        let needs_ellipsis=gfx_proportional_text_width(text)>available;
        let dot_advance=ui_font::advance('.');
        let ellipsis_width=if needs_ellipsis { 3usize.saturating_mul(dot_advance) } else { 0 };
        let content_end=limit.saturating_sub(ellipsis_width);
        let mut pen=x;
        for ch in text.chars() {
            let normalized=normalized_display_char(ch);
            let advance=ui_font::advance(normalized);
            // Only draw a complete glyph that fits into the control.
            if pen.saturating_add(advance)>content_end { break; }
            let glyph=ui_font::rows_for(normalized);
            for gy in 0..ui_font::HEIGHT {
                if y.saturating_add(gy)>=c.info.height { break; }
                for gx in 0..ui_font::WIDTH {
                    let px=pen.saturating_add(gx);
                    if px>=content_end { break; }
                    let a=ui_font::alpha(glyph,gx,gy);
                    if a!=0 { c.blend_pixel(px,y.saturating_add(gy),ink,a); }
                }
            }
            pen=pen.saturating_add(advance);
        }
        if needs_ellipsis && available>=ellipsis_width {
            let dot=ui_font::rows_for('.');
            for _ in 0..3 {
                for gy in 0..ui_font::HEIGHT {
                    if y.saturating_add(gy)>=c.info.height { break; }
                    for gx in 0..ui_font::WIDTH {
                        let px=pen.saturating_add(gx);
                        if px>=limit { break; }
                        let a=ui_font::alpha(dot,gx,gy);
                        if a!=0 { c.blend_pixel(px,y.saturating_add(gy),ink,a); }
                    }
                }
                pen=pen.saturating_add(dot_advance);
            }
        }
        if c.mouse_visible && !c.bulk_draw { c.draw_mouse(); }
    });
}

/// Coverage-test for a subpixel sample (4x pixel coordinate scale).
/// Coordinates are local to a rounded rectangle, with `r` in pixels.
#[inline]
fn smoothgui_round_sample(sx: usize, sy: usize, w: usize, h: usize, r: usize) -> bool {
    if r == 0 { return true; }
    let r4 = (r as i64) * 4;
    let x4 = sx as i64;
    let y4 = sy as i64;
    let min_x = r4;
    let max_x = (w.saturating_sub(r) as i64) * 4;
    let min_y = r4;
    let max_y = (h.saturating_sub(r) as i64) * 4;
    let cx = x4.clamp(min_x, max_x);
    let cy = y4.clamp(min_y, max_y);
    let dx = x4-cx;
    let dy = y4-cy;
    dx*dx+dy*dy <= r4*r4
}

#[inline]
fn smoothgui_round_coverage(x: usize, y: usize, w: usize, h: usize, r: usize) -> u8 {
    if r == 0 || (x >= r && x < w.saturating_sub(r))
              || (y >= r && y < h.saturating_sub(r)) { return 4; }
    let mut cover=0u8;
    for oy in [1usize,3usize] {
        for ox in [1usize,3usize] {
            if smoothgui_round_sample(x*4+ox,y*4+oy,w,h,r) { cover += 1; }
        }
    }
    cover
}

/// True antialiased rounded rectangle, optional 1px outline. Unlike the old
/// triangular corner-cut hack, it preserves the wallpaper behind the corners.
pub fn gfx_round_rect_rgb(x: usize,y: usize,w: usize,h: usize,radius: usize,fill: [u8;3],outline: Option<[u8;3]>) {
    if w == 0 || h == 0 { return; }
    gui_draw(|| {
        let mut guard=CONSOLE.lock();
        let Some(c)=guard.as_mut() else { return; };
        let r = radius.min(w/2).min(h/2);
        let end_x=x.saturating_add(w).min(c.info.width);
        let end_y=y.saturating_add(h).min(c.info.height);
        let (clip_l,clip_t,clip_r,clip_b)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));
        for py in y.max(clip_t)..end_y.min(clip_b) {
            for px in x.max(clip_l)..end_x.min(clip_r) {
                let lx=px-x;
                let ly=py-y;
                let outer=smoothgui_round_coverage(lx,ly,w,h,r);
                if outer==0 { continue; }
                let edge_cov=if outline.is_some() && w>2 && h>2 && lx>0 && ly>0 && lx<w-1 && ly<h-1 {
                    let inner=smoothgui_round_coverage(lx-1,ly-1,w-2,h-2,r.saturating_sub(1));
                    outer.saturating_sub(inner)
                } else if outline.is_some() { outer } else { 0 };
                let base=c.get_pixel(px,py);
                let mix=|bg: [u8;3],fg: [u8;3],a: u8| -> [u8;3] {
                    let av=a as u16;
                    [0usize,1,2].map(|i| ((bg[i] as u16*(4-av)+fg[i] as u16*av+2)/4) as u8)
                };
                let result=if let Some(border)=outline {
                    let fill_cov=outer.saturating_sub(edge_cov);
                    mix(mix(base,fill,fill_cov),border,edge_cov)
                } else { mix(base,fill,outer) };
                c.set_pixel(px,py,result);
            }
        }
        if c.mouse_visible && !c.bulk_draw { c.draw_mouse(); }
    });
}

pub fn gfx_draw_text_rgb(x: usize, y: usize, scale: usize, text: &str, r: u8, g: u8, b: u8) {
    if scale == 0 || text.is_empty() { return; }
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        let Some(console) = guard.as_mut() else { return; };
        let color = [r, g, b];
        let mut pen_x = x;
        for ch in text.chars() {
            let rows = modern_font::rows_for(normalized_display_char(ch));
            let mut gy = 0usize;
            while gy < modern_font::HEIGHT {
                let mut gx = 0usize;
                while gx < modern_font::WIDTH {
                    let alpha = modern_font::alpha(rows, gx, gy);
                    if alpha != 0 {
                        let mut sy = 0usize;
                        while sy < scale {
                            let mut sx = 0usize;
                            while sx < scale {
                                console.blend_pixel(
                                    pen_x.saturating_add(gx.saturating_mul(scale)).saturating_add(sx),
                                    y.saturating_add(gy.saturating_mul(scale)).saturating_add(sy),
                                    color,
                                    alpha,
                                );
                                sx += 1;
                            }
                            sy += 1;
                        }
                    }
                    gx += 1;
                }
                gy += 1;
            }
            pen_x = pen_x.saturating_add(GLYPH_WIDTH.saturating_mul(scale));
        }
    });
}

/// Subpixel-covered strokes for small GUI symbols. Work is linear in the
/// stroke length, with at most two blended pixels per step and no allocation.
pub fn gfx_draw_ui_line_rgb(mut x0:isize,mut y0:isize,mut x1:isize,mut y1:isize,r:u8,g:u8,b:u8){
    if x0==x1||y0==y1{return gfx_draw_line_rgb(x0,y0,x1,y1,r,g,b);}
    let steep=(y1-y0).abs()>(x1-x0).abs();
    if steep{core::mem::swap(&mut x0,&mut y0);core::mem::swap(&mut x1,&mut y1);}
    if x0>x1{core::mem::swap(&mut x0,&mut x1);core::mem::swap(&mut y0,&mut y1);}
    let dx=x1-x0;let dy=y1-y0;
    gui_draw(||{
        let mut guard=CONSOLE.lock();let Some(c)=guard.as_mut()else{return;};
        for x in x0..=x1{
            let yf=y0*256+dy*256*(x-x0)/dx;
            let y=yf.div_euclid(256);let fraction=yf.rem_euclid(256)as u16;
            let second=((fraction*15+128)/256)as u8;
            for (yy,a) in [(y,15-second),(y+1,second)]{
                let(px,py)=if steep{(yy,x)}else{(x,yy)};
                if px>=0&&py>=0{c.blend_pixel(px as usize,py as usize,[r,g,b],a);}
            }
        }
    });
}

/// Small integer Bresenham line helper for boot/UI glyphs (checks, dividers, icons).
pub fn gfx_draw_line_rgb(x0: isize, y0: isize, x1: isize, y1: isize, r: u8, g: u8, b: u8) {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        let Some(console) = guard.as_mut() else { return; };
        let color = [r, g, b];
        let mut x = x0;
        let mut y = y0;
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            if x >= 0 && y >= 0 {
                console.set_pixel(x as usize, y as usize, color);
            }
            if x == x1 && y == y1 { break; }
            let e2 = err.saturating_mul(2);
            if e2 >= dy { err += dy; x += sx; }
            if e2 <= dx { err += dx; y += sy; }
        }
    });
}

pub fn set_text_background_color(text_code: u8, bg_code: u8) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.fg_color = vga_color_to_rgb(text_code);
            console.bg_color = vga_color_to_rgb(bg_code);
            console.redraw_all();
        }
    });
}

pub fn set_text_background_color_no_redraw(text_code: u8, bg_code: u8) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.fg_color = vga_color_to_rgb(text_code);
            console.bg_color = vga_color_to_rgb(bg_code);
        }
    });
}

/// Set exact RGB text/background colors without forcing a full redraw.
/// The modern desktop uses this to avoid harsh VGA-black text while the legacy
/// shell color command can keep using the classic 16-color palette.
pub fn set_text_rgb_no_redraw(fg: [u8; 3], bg: [u8; 3]) {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.fg_color = fg;
            console.bg_color = bg;
        }
    });
}

pub fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    const BSOD_BG: [u8; 3] = [0x00, 0x20, 0xAA];
    const BSOD_FG: [u8; 3] = [0xF0, 0xF0, 0xF0];

    interrupts::disable();
    {
        let Some(mut console) = CONSOLE.try_lock() else { loop { x86_64::instructions::hlt(); } };
        if let Some(console) = console.as_mut() {
            console.backbuffer_active = false;
            console.present_rect = None;
            console.transparent_text = false;
            console.font_style = FontStyle::Terminal;
            if console.mouse_visible && console.mouse_saved {
                console.restore_mouse_region(console.mouse_saved_x, console.mouse_saved_y);
            }
            console.mouse_visible = false;
            console.bulk_draw = true;
            console.fg_color = BSOD_FG;
            console.bg_color = BSOD_BG;
            console.draw_clip = None;
            console.clear();
            console.bulk_draw = false;
            let _ = writeln!(console, "KERNEL PANIC");
            let _ = writeln!(console, "{info}");
            console.redraw_all();
        }
    }

    loop {
        x86_64::instructions::hlt();
    }
}

struct FrameBufferConsole {
    buffer: &'static mut [u8],
    info: FrameBufferInfo,
    state: ConsoleState,
    fg_color: [u8; 3],
    bg_color: [u8; 3],
    mouse_x: usize,
    mouse_y: usize,
    mouse_visible: bool,
    mouse_shape: crate::fluent_cursor::CursorKind,
    drag_cache: DragCacheMeta,
    mouse_saved: bool,
    mouse_saved_x: usize,
    mouse_saved_y: usize,
    mouse_saved_w: usize,
    mouse_saved_h: usize,
    mouse_backing: [[u8; 3]; MOUSE_SIZE * MOUSE_SIZE],
    bulk_draw: bool,
    font_style: FontStyle,
    transparent_text: bool,
    draw_clip: Option<(usize, usize, usize, usize)>,
    backbuffer_supported: bool,
    backbuffer_active: bool,
    present_rect: Option<(usize, usize, usize, usize)>,
}

impl FrameBufferConsole {
    fn new(framebuffer: FrameBuffer) -> Self {
        let info = framebuffer.info();
        let cols = min(info.width / GLYPH_WIDTH, MAX_COLS).max(1);
        let rows = min(info.height / GLYPH_HEIGHT, MAX_ROWS).max(1);
        let buffer = framebuffer.into_buffer();
        let backbuffer_supported = buffer.len() <= DESKTOP_BACKBUFFER_CAP_BYTES;

        Self {
            buffer,
            info,
            state: ConsoleState::new(cols, rows),
            fg_color: FG,
            bg_color: BG,
            mouse_x: cols.saturating_mul(GLYPH_WIDTH) / 2,
            mouse_y: rows.saturating_mul(GLYPH_HEIGHT) / 2,
            mouse_visible: true,
            mouse_shape: crate::fluent_cursor::CursorKind::Arrow,
            drag_cache: DragCacheMeta::EMPTY,
            mouse_saved: false,
            mouse_saved_x: 0,
            mouse_saved_y: 0,
            mouse_saved_w: 0,
            mouse_saved_h: 0,
            mouse_backing: [[0; 3]; MOUSE_SIZE * MOUSE_SIZE],
            bulk_draw: false,
            font_style: FontStyle::Terminal,
            transparent_text: false,
            draw_clip: None,
            backbuffer_supported,
            backbuffer_active: false,
            present_rect: None,
        }
    }

    fn begin_backbuffer_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, copy_front: bool) -> bool {
        if !self.backbuffer_supported || self.backbuffer_active || self.buffer.len() > DESKTOP_BACKBUFFER_CAP_BYTES {
            return false;
        }
        let x0 = x0.min(self.info.width);
        let y0 = y0.min(self.info.height);
        let x1 = x1.min(self.info.width).max(x0);
        let y1 = y1.min(self.info.height).max(y0);
        if x0 >= x1 || y0 >= y1 {
            return false;
        }

        // v.079: keep the *front-buffer* cursor visible throughout offscreen
        // composition. Removing it here caused a long blank cursor interval.
        // A partial RAM copy must use the cursor's underlying saved pixels.

        if copy_front {
            let bpp = self.info.bytes_per_pixel;
            let row_bytes = x1.saturating_sub(x0).saturating_mul(bpp);
            let src = self.buffer.as_ptr();
            let dst = desktop_backbuffer_ptr();
            let mut y = y0;
            while y < y1 {
                let offset = (y.saturating_mul(self.info.stride).saturating_add(x0)).saturating_mul(bpp);
                if offset.saturating_add(row_bytes) <= self.buffer.len() {
                    unsafe { core::ptr::copy_nonoverlapping(src.add(offset), dst.add(offset), row_bytes); }
                }
                y += 1;
            }
            if self.mouse_saved {
                let bx=self.mouse_saved_x; let by=self.mouse_saved_y;
                let left=bx.max(x0); let top=by.max(y0);
                let right=bx.saturating_add(self.mouse_saved_w).min(x1);
                let bottom=by.saturating_add(self.mouse_saved_h).min(y1);
                for yy in top..bottom {for xx in left..right {
                    let off=(yy*self.info.stride+xx)*bpp;
                    if off+bpp<=self.buffer.len() {
                        let rgb=self.mouse_backing[(yy-by)*MOUSE_SIZE+(xx-bx)];
                        // Convert exact RGB pixels to the firmware's pixel format
                        // through the same encoding used by set_pixel.
                        let (c0,c1,c2)=if matches!(self.info.pixel_format,bootloader_api::info::PixelFormat::Bgr){(rgb[2],rgb[1],rgb[0])}else{(rgb[0],rgb[1],rgb[2])};
                        unsafe {*dst.add(off)=c0; *dst.add(off+1)=c1; *dst.add(off+2)=c2;}
                    }
                }}
            }
        }

        self.present_rect = Some((x0, y0, x1, y1));
        self.backbuffer_active = true;
        true
    }

    fn present_backbuffer(&mut self) {
        if !self.backbuffer_active { return; }
        let rect=self.present_rect;
        let saved=self.mouse_visible && self.mouse_saved;
        let cursor_overwritten=saved && rect.map_or(false, |(x0,y0,x1,y1)| {
            x0<self.mouse_saved_x.saturating_add(self.mouse_saved_w) &&
            x1>self.mouse_saved_x && y0<self.mouse_saved_y.saturating_add(self.mouse_saved_h) &&
            y1>self.mouse_saved_y
        });
        self.backbuffer_active=false;
        if let Some((x0,y0,x1,y1))=rect {
            let bpp=self.info.bytes_per_pixel;
            let src=desktop_backbuffer_ptr() as *const u8;
            let dst=self.buffer.as_mut_ptr();
            for y in y0..y1 {
                let offset=(y*self.info.stride+x0)*bpp;
                let len=(x1-x0)*bpp;
                if offset.saturating_add(len)>self.buffer.len() {continue;}
                if cursor_overwritten && y>=self.mouse_saved_y && y<self.mouse_saved_y+self.mouse_saved_h {
                    // Copy only the scene AROUND the cursor: never expose an
                    // unpainted cursor-shaped gap during an offscreen present.
                    let ml=self.mouse_saved_x.max(x0).min(x1);
                    let mr=(self.mouse_saved_x+self.mouse_saved_w).max(x0).min(x1);
                    let pre=(ml-x0)*bpp;
                    let suffix=(x1-mr)*bpp;
                    unsafe {
                        if pre>0 {core::ptr::copy_nonoverlapping(src.add(offset),dst.add(offset),pre);}
                        if suffix>0 {
                            let off=(y*self.info.stride+mr)*bpp;
                            core::ptr::copy_nonoverlapping(src.add(off),dst.add(off),suffix);
                        }
                    }
                } else {
                    unsafe {core::ptr::copy_nonoverlapping(src.add(offset),dst.add(offset),len);}
                }
            }
            if cursor_overwritten {
                let left=x0.max(self.mouse_saved_x);
                let right=x1.min(self.mouse_saved_x+self.mouse_saved_w);
                let top=y0.max(self.mouse_saved_y);
                let bottom=y1.min(self.mouse_saved_y+self.mouse_saved_h);
                for y in top..bottom {for x in left..right {
                    let off=(y*self.info.stride+x)*bpp;
                    if off+bpp>self.buffer.len() {continue;}
                    let rgb=unsafe {match self.info.pixel_format {
                        PixelFormat::Rgb=>[*src.add(off),*src.add(off+1),*src.add(off+2)],
                        PixelFormat::Bgr=>[*src.add(off+2),*src.add(off+1),*src.add(off)],
                        PixelFormat::U8=>{let v=*src.add(off);[v,v,v]},
                        _=>self.bg_color,
                    }};
                    self.mouse_backing[(y-self.mouse_saved_y)*MOUSE_SIZE+(x-self.mouse_saved_x)]=rgb;
                }}
                self.paint_saved_mouse();
            }
        }
        self.present_rect=None;
        if self.mouse_visible && !self.mouse_saved {self.draw_mouse();}
    }

    /// Repaint the existing saved cursor after updating its scene backing.
    /// Unlike draw_mouse, this does NOT capture already-painted cursor pixels.
    fn paint_saved_mouse(&mut self) {
        if !self.mouse_visible || !self.mouse_saved {return;}
        let (hx,hy)=crate::fluent_cursor::hotspot(self.mouse_shape);
        let ox=self.mouse_x as isize-hx as isize;
        let oy=self.mouse_y as isize-hy as isize;
        let image=crate::fluent_cursor::sprite(self.mouse_shape);
        for yy in 0..self.mouse_saved_h {for xx in 0..self.mouse_saved_w {
            let x=self.mouse_saved_x+xx;let y=self.mouse_saved_y+yy;
            let sx=x as isize-ox;let sy=y as isize-oy;
            let bg=self.mouse_backing[yy*MOUSE_SIZE+xx];
            if sx<0 || sy<0 || sx>=MOUSE_SIZE as isize || sy>=MOUSE_SIZE as isize {continue;}
            let i=(sy as usize*MOUSE_SIZE+sx as usize)*4;
            let a=image[i+3] as u16;
            let rgb=if a==0 {bg} else {
                [0usize,1,2].map(|k|((bg[k] as u16*(255-a)+image[i+k] as u16*a+127)/255)as u8)
            };
            self.put_front_pixel(x,y,rgb);
        }}
    }

    fn clear(&mut self) {
        self.state.clear();
        // set_pixel updates the saved background under the visible cursor.
        self.clear_pixels();
        self.maybe_draw_mouse();
    }

    fn apply_event(&mut self, event: InputEvent) {
        let action = match event {
            InputEvent::Printable(ch) => self.state.put_char(ch),
            InputEvent::Enter => self.state.newline(),
            InputEvent::Backspace => self.state.backspace(),
            InputEvent::CtrlS
            | InputEvent::CtrlH
            | InputEvent::CtrlC
            | InputEvent::CtrlV
            | InputEvent::CtrlK
            | InputEvent::CtrlE
            | InputEvent::Left
            | InputEvent::Right
            | InputEvent::Up
            | InputEvent::Down => ConsoleAction::None,
        };

        match action {
            ConsoleAction::None => {}
            ConsoleAction::WriteCell { col, row } => self.draw_cell(col, row),
            ConsoleAction::ClearCell { col, row } => self.clear_cell(col, row),
            ConsoleAction::RedrawAll => self.redraw_all(),
        }

        self.maybe_draw_mouse();
    }

    fn redraw_all(&mut self) {
        // Front-buffer pixel writes update the underlying cursor backing in-place.
        // Do not hide the pointer during redraws; it must remain visible at idle.
        self.clear_pixels();
        for row in 0..self.state.rows {
            for col in 0..self.state.cols {
                if self.state.displayed_char(row, col) != 0 {
                    self.draw_cell(col, row);
                }
            }
        }
        self.maybe_draw_mouse();
    }

    fn update_mouse(&mut self, dx: i16, dy: i16, wheel: i8, _left_button: bool) {
        if wheel != 0 && self.state.scroll_wheel(wheel) {
            self.redraw_all();
        }

        if !self.mouse_visible {
            return;
        }

        let old_x = self.mouse_x;
        let old_y = self.mouse_y;
        let new_x = self.mouse_x as i32 + i32::from(dx);
        let new_y = self.mouse_y as i32 - i32::from(dy);

        let max_x = self.info.width.saturating_sub(1) as i32;
        let max_y = self.info.height.saturating_sub(1) as i32;

        self.mouse_x = new_x.clamp(0, max_x) as usize;
        self.mouse_y = new_y.clamp(0, max_y) as usize;

        if self.mouse_x == old_x && self.mouse_y == old_y {
            return;
        }
        if self.bulk_draw {
            return;
        }

        if self.mouse_saved {
            self.restore_mouse_region(self.mouse_saved_x, self.mouse_saved_y);
        }
        self.draw_mouse();
    }

    fn set_mouse_visible(&mut self, visible: bool) {
        if self.mouse_visible == visible {
            return;
        }

        if visible {
            self.mouse_visible = true;
            self.mouse_saved = false;
            self.draw_mouse();
        } else {
            if self.mouse_saved {
                self.restore_mouse_region(self.mouse_saved_x, self.mouse_saved_y);
            }
            self.mouse_visible = false;
        }
    }

    fn cell_in_draw_clip(&self, col: usize, row: usize) -> bool {
        if row >= self.state.rows || col >= self.state.cols { return false; }
        if let Some((x0, y0, x1, y1)) = self.draw_clip {
            let px = col.saturating_mul(GLYPH_WIDTH);
            let py = row.saturating_mul(GLYPH_HEIGHT);
            return px >= x0 && px < x1 && py >= y0 && py < y1;
        }
        true
    }

    fn set_cell(&mut self, col: usize, row: usize, ch: Option<char>) {
        if !self.cell_in_draw_clip(col, row) {
            return;
        }

        // Text pixels are composited beneath the cursor by set_pixel().
        let byte = ch.map(display_code_for_char).unwrap_or(0);

        // In CleanGUI/desktop mode text can be transparent over pixel panels.
        // A caller may have repainted the pixel background but kept the same
        // character in the text layer; in that case we still must redraw the
        // glyph, otherwise the line only looks correct after the next click or
        // full redraw. For non-transparent terminal text we can keep the old
        // fast path.
        if self.state.cells[row][col] == byte && !self.transparent_text {
            return;
        }

        self.state.cells[row][col] = byte;
        if byte == 0 {
            self.clear_cell(col, row);
        } else {
            self.draw_cell(col, row);
        }
        self.maybe_draw_mouse();
    }

    // MODERN CURSOR COMPOSITOR: cursor pixels always belong to the *front*
    // framebuffer, never to the scene being composed in the RAM backbuffer.
    // These primitives ignore the scene clipping rectangle intentionally.
    #[inline]
    fn front_pixel(&self, x: usize, y: usize) -> [u8; 3] {
        if x >= self.info.width || y >= self.info.height { return self.bg_color; }
        let bpp = self.info.bytes_per_pixel;
        let off = (y*self.info.stride+x)*bpp;
        if off+bpp > self.buffer.len() { return self.bg_color; }
        let src=self.buffer.as_ptr();
        unsafe { match self.info.pixel_format {
            PixelFormat::Rgb => [*src.add(off),*src.add(off+1),*src.add(off+2)],
            PixelFormat::Bgr => [*src.add(off+2),*src.add(off+1),*src.add(off)],
            PixelFormat::U8 => {let v=*src.add(off);[v,v,v]},
            _ => self.bg_color,
        }}
    }
    #[inline]
    fn put_front_pixel(&mut self, x: usize, y: usize, color: [u8;3]) {
        if x >= self.info.width || y >= self.info.height { return; }
        let bpp=self.info.bytes_per_pixel;
        let off=(y*self.info.stride+x)*bpp;
        if off+bpp>self.buffer.len(){return;}
        let dst=self.buffer.as_mut_ptr();
        unsafe { match self.info.pixel_format {
            PixelFormat::Rgb => {*dst.add(off)=color[0];*dst.add(off+1)=color[1];*dst.add(off+2)=color[2];},
            PixelFormat::Bgr => {*dst.add(off)=color[2];*dst.add(off+1)=color[1];*dst.add(off+2)=color[0];},
            PixelFormat::U8 => {*dst.add(off)=((color[0] as u16+color[1] as u16+color[2] as u16)/3) as u8;},
            _=>{},
        }}
    }

    fn maybe_draw_mouse(&mut self) {
        if self.mouse_visible && !self.bulk_draw {
            self.draw_mouse();
        }
    }

    fn draw_mouse(&mut self) {
        if !self.mouse_visible || self.draw_clip.is_some() || self.backbuffer_active { return; }
        // Idempotent when neither the scene nor the pointer changed.
        // This eliminates repeated cursor erase/repaint on idle GUI ticks.
        let (hx,hy)=crate::fluent_cursor::hotspot(self.mouse_shape);
        let ox=self.mouse_x as isize-hx as isize;
        let oy=self.mouse_y as isize-hy as isize;
        let left=ox.max(0) as usize;
        let top=oy.max(0) as usize;
        let right=(ox+MOUSE_SIZE as isize).max(0).min(self.info.width as isize) as usize;
        let bottom=(oy+MOUSE_SIZE as isize).max(0).min(self.info.height as isize) as usize;
        if self.mouse_saved && self.mouse_saved_x==left && self.mouse_saved_y==top
            && self.mouse_saved_w==right.saturating_sub(left)
            && self.mouse_saved_h==bottom.saturating_sub(top) {
            return;
        }
        if self.mouse_saved { self.restore_mouse_region(self.mouse_saved_x,self.mouse_saved_y); }
        self.save_mouse_region();
        let (hx,hy)=crate::fluent_cursor::hotspot(self.mouse_shape);
        let ox=self.mouse_x as isize-hx as isize;
        let oy=self.mouse_y as isize-hy as isize;
        let image=crate::fluent_cursor::sprite(self.mouse_shape);
        for sy in 0..MOUSE_SIZE {
            let y=oy+sy as isize; if y<0 || y>=self.info.height as isize {continue;}
            for sx in 0..MOUSE_SIZE {
                let x=ox+sx as isize;if x<0 || x>=self.info.width as isize {continue;}
                let i=(sy*MOUSE_SIZE+sx)*4;let a=image[i+3] as u16;if a==0{continue;}
                let bg=self.front_pixel(x as usize,y as usize);
                let color=[0usize,1,2].map(|c|((bg[c] as u16*(255-a)+image[i+c] as u16*a+127)/255) as u8);
                self.put_front_pixel(x as usize,y as usize,color);
            }
        }
    }

    fn save_mouse_region(&mut self) {
        let (hx,hy)=crate::fluent_cursor::hotspot(self.mouse_shape);
        let ox=self.mouse_x as isize-hx as isize;
        let oy=self.mouse_y as isize-hy as isize;
        let left=ox.max(0) as usize; let top=oy.max(0) as usize;
        let right=(ox+MOUSE_SIZE as isize).max(0).min(self.info.width as isize) as usize;
        let bottom=(oy+MOUSE_SIZE as isize).max(0).min(self.info.height as isize) as usize;
        let w=right.saturating_sub(left);let h=bottom.saturating_sub(top);
        for yy in 0..h {for xx in 0..w {
            self.mouse_backing[yy*MOUSE_SIZE+xx]=self.front_pixel(left+xx,top+yy);
        }}
        self.mouse_saved_x=left;self.mouse_saved_y=top;
        self.mouse_saved_w=w;self.mouse_saved_h=h;self.mouse_saved=w>0&&h>0;
    }

    fn restore_mouse_region(&mut self, _x: usize, _y: usize) {
        // NEVER write cursor restoration into the offscreen scene. It would
        // then turn into a cloned pointer when that scene was presented.
        if !self.mouse_saved || self.backbuffer_active { return; }
        let x=self.mouse_saved_x;let y=self.mouse_saved_y;
        for yy in 0..self.mouse_saved_h {for xx in 0..self.mouse_saved_w {
            self.put_front_pixel(x+xx,y+yy,self.mouse_backing[yy*MOUSE_SIZE+xx]);
        }}
        self.mouse_saved=false;
    }

    fn draw_cell(&mut self, col: usize, row: usize) {
        if !self.cell_in_draw_clip(col, row) { return; }
        let character = display_char_for_code(self.state.displayed_char(row, col));
        let pixel_x = col * GLYPH_WIDTH;
        let pixel_y = row * GLYPH_HEIGHT;

        if self.font_style == FontStyle::Sans || self.font_style == FontStyle::Terminal {
            let rows = if self.font_style == FontStyle::Sans {
                modern_font::rows_for(character)
            } else {
                terminal_font::rows_for(character)
            };
            let mut gy = 0usize;
            while gy < GLYPH_HEIGHT {
                let mut gx = 0usize;
                while gx < GLYPH_WIDTH {
                    let alpha = ((rows[gy] >> (gx * 4)) & 0x0F) as u8;
                    let px = pixel_x + gx;
                    let py = pixel_y + gy;
                    if alpha == 0 {
                        if !self.transparent_text { self.set_pixel(px, py, self.bg_color); }
                    } else if self.transparent_text {
                        self.blend_pixel(px, py, self.fg_color, alpha);
                    } else {
                        let inv = 15u16.saturating_sub(alpha as u16);
                        let a = alpha as u16;
                        let color = [
                            ((self.bg_color[0] as u16 * inv + self.fg_color[0] as u16 * a + 7) / 15) as u8,
                            ((self.bg_color[1] as u16 * inv + self.fg_color[1] as u16 * a + 7) / 15) as u8,
                            ((self.bg_color[2] as u16 * inv + self.fg_color[2] as u16 * a + 7) / 15) as u8,
                        ];
                        self.set_pixel(px, py, color);
                    }
                    gx += 1;
                }
                gy += 1;
            }
            return;
        }

        let glyph = if self.font_style == FontStyle::Binary { glyph_for_binary(character) } else { glyph_for(character) };
        for (glyph_row, row_bits) in glyph.iter().copied().enumerate() {
            let styled = apply_font_style(self.font_style, row_bits, glyph_row);
            for scale_y in 0..2 {
                let y = pixel_y + glyph_row * 2 + scale_y;
                for x in 0..GLYPH_WIDTH {
                    if (styled >> x) & 1 == 1 {
                        self.set_pixel(pixel_x + x, y, self.fg_color);
                    } else if !self.transparent_text {
                        self.set_pixel(pixel_x + x, y, self.bg_color);
                    }
                }
            }
        }
    }

    fn clear_cell(&mut self, col: usize, row: usize) {
        if !self.cell_in_draw_clip(col, row) { return; }
        let start_x = col * GLYPH_WIDTH;
        let start_y = row * GLYPH_HEIGHT;
        for y in start_y..start_y + GLYPH_HEIGHT {
            for x in start_x..start_x + GLYPH_WIDTH {
                self.set_pixel(x, y, self.bg_color);
            }
        }
    }

    fn clear_pixels(&mut self) {
        for y in 0..self.info.height {
            for x in 0..self.info.width {
                self.set_pixel(x, y, self.bg_color);
            }
        }
    }

    #[inline]
    fn blend_pixel(&mut self, x: usize, y: usize, fg: [u8; 3], alpha_4bit: u8) {
        let a = alpha_4bit.min(15) as u16;
        if a == 0 { return; }
        if a == 15 { self.set_pixel(x, y, fg); return; }
        let bg = self.get_pixel(x, y);
        let inv = 15u16 - a;
        let out = [
            ((bg[0] as u16 * inv + fg[0] as u16 * a + 7) / 15) as u8,
            ((bg[1] as u16 * inv + fg[1] as u16 * a + 7) / 15) as u8,
            ((bg[2] as u16 * inv + fg[2] as u16 * a + 7) / 15) as u8,
        ];
        self.set_pixel(x, y, out);
    }

    fn get_pixel(&self, x: usize, y: usize) -> [u8; 3] {
        if x >= self.info.width || y >= self.info.height {
            return self.bg_color;
        }
        let bytes_per_pixel = self.info.bytes_per_pixel;
        let offset = (y * self.info.stride + x) * bytes_per_pixel;
        if offset + bytes_per_pixel > self.buffer.len() {
            return self.bg_color;
        }
        if !self.backbuffer_active && self.mouse_saved &&
           x >= self.mouse_saved_x && y >= self.mouse_saved_y &&
           x - self.mouse_saved_x < self.mouse_saved_w &&
           y - self.mouse_saved_y < self.mouse_saved_h {
            return self.mouse_backing[(y-self.mouse_saved_y)*MOUSE_SIZE+(x-self.mouse_saved_x)];
        }
        let src = if self.backbuffer_active {
            desktop_backbuffer_ptr() as *const u8
        } else {
            self.buffer.as_ptr()
        };
        unsafe {
            match self.info.pixel_format {
                PixelFormat::Rgb => [*src.add(offset), *src.add(offset + 1), *src.add(offset + 2)],
                PixelFormat::Bgr => [*src.add(offset + 2), *src.add(offset + 1), *src.add(offset)],
                PixelFormat::U8 => {
                    let v = *src.add(offset);
                    [v, v, v]
                }
                _ => self.bg_color,
            }
        }
    }

    fn set_pixel(&mut self, x: usize, y: usize, color: [u8; 3]) {
        if let Some((x0, y0, x1, y1)) = self.draw_clip {
            if x < x0 || x >= x1 || y < y0 || y >= y1 { return; }
        }
        if x >= self.info.width || y >= self.info.height {
            return;
        }

        let bytes_per_pixel = self.info.bytes_per_pixel;
        let offset = (y * self.info.stride + x) * bytes_per_pixel;
        if offset + bytes_per_pixel > self.buffer.len() {
            return;
        }

        // Scene drawing does not erase the on-screen cursor. The backing
        // stores what the pixel should look like without the pointer sprite.
        if !self.backbuffer_active && self.mouse_saved &&
           x >= self.mouse_saved_x && y >= self.mouse_saved_y &&
           x - self.mouse_saved_x < self.mouse_saved_w &&
           y - self.mouse_saved_y < self.mouse_saved_h {
            self.mouse_backing[(y-self.mouse_saved_y)*MOUSE_SIZE+(x-self.mouse_saved_x)]=color;
            let (hx,hy)=crate::fluent_cursor::hotspot(self.mouse_shape);
            let ox=self.mouse_x as isize-hx as isize;
            let oy=self.mouse_y as isize-hy as isize;
            let sx=x as isize-ox;let sy=y as isize-oy;
            if sx>=0 && sy>=0 && (sx as usize)<MOUSE_SIZE && (sy as usize)<MOUSE_SIZE {
                let image=crate::fluent_cursor::sprite(self.mouse_shape);
                let i=((sy as usize)*MOUSE_SIZE+sx as usize)*4;
                let a=image[i+3] as u16;
                if a>0 {
                    let overlay=[0usize,1,2].map(|c| ((color[c] as u16*(255-a)+image[i+c] as u16*a+127)/255) as u8);
                    self.put_front_pixel(x,y,overlay);
                    return;
                }
            }
            self.put_front_pixel(x,y,color);
            return;
        }
        let dst = if self.backbuffer_active {
            desktop_backbuffer_ptr()
        } else {
            self.buffer.as_mut_ptr()
        };

        unsafe {
            match self.info.pixel_format {
                PixelFormat::Rgb => {
                    *dst.add(offset) = color[0];
                    *dst.add(offset + 1) = color[1];
                    *dst.add(offset + 2) = color[2];
                    if bytes_per_pixel > 3 {
                        *dst.add(offset + 3) = 0;
                    }
                }
                PixelFormat::Bgr => {
                    *dst.add(offset) = color[2];
                    *dst.add(offset + 1) = color[1];
                    *dst.add(offset + 2) = color[0];
                    if bytes_per_pixel > 3 {
                        *dst.add(offset + 3) = 0;
                    }
                }
                PixelFormat::U8 => {
                    *dst.add(offset) =
                        ((u16::from(color[0]) + u16::from(color[1]) + u16::from(color[2])) / 3) as u8;
                }
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FontStyle {
    Classic,
    Bold,
    ExtraBold,
    Sans,
    Terminal,
    Mono,
    Pixel,
    Binary,
}

pub fn set_font_style(style: &str) -> bool {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let new_style = match style {
                "classic" | "classicx" => FontStyle::Classic,
                "bold" => FontStyle::Bold,
                "extrabold" => FontStyle::ExtraBold,
                "sans" => FontStyle::Sans,
                "terminal" | "mono" => FontStyle::Terminal,
                "pixel" => FontStyle::Pixel,
                "binary" => FontStyle::Binary,
                _ => return false,
            };
            console.font_style = new_style;
            console.redraw_all();
            true
        } else {
            false
        }
    })
}

pub fn set_font_style_no_redraw(style: &str) -> bool {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let new_style = match style {
                "classic" | "classicx" => FontStyle::Classic,
                "bold" => FontStyle::Bold,
                "extrabold" => FontStyle::ExtraBold,
                "sans" => FontStyle::Sans,
                "terminal" | "mono" => FontStyle::Terminal,
                "pixel" => FontStyle::Pixel,
                "binary" => FontStyle::Binary,
                _ => return false,
            };
            console.font_style = new_style;
            true
        } else {
            false
        }
    })
}

fn apply_font_style(style: FontStyle, row_bits: u8, row: usize) -> u8 {
    match style {
        FontStyle::Classic => row_bits,
        FontStyle::Bold => row_bits | ((row_bits >> 1) & 0b0010_0010),
        FontStyle::ExtraBold => row_bits | (row_bits >> 1),
        FontStyle::Terminal => row_bits,
        FontStyle::Sans => {
            // Slightly smoother, sans-like silhouette.
            let expanded = row_bits | (row_bits >> 1);
            let softened = expanded & !(expanded << 1);
            softened | (expanded & 0b0011_1110)
        }
        FontStyle::Mono => {
            // Stricter vertical rhythm for terminal-like look.
            if row % 2 == 0 {
                row_bits
            } else {
                row_bits & 0b0111_1110
            }
        }
        FontStyle::Pixel => {
            // Retro pixel vibe: stronger strokes + subtle scanline feel.
            let thick = row_bits | (row_bits >> 1);
            if row % 2 == 1 {
                thick & 0b1111_1101
            } else {
                thick
            }
        }
        FontStyle::Binary => row_bits,
    }
}

/// Begin a full-screen desktop frame in RAM. Returns false when the firmware
/// framebuffer is larger than the fixed safe backbuffer; callers then keep the
/// original direct-render behavior.
pub fn desktop_backbuffer_begin_full() -> bool {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let w = console.info.width;
            let h = console.info.height;
            console.begin_backbuffer_rect(0, 0, w, h, false)
        } else {
            false
        }
    })
}

/// Begin a cell-aligned partial desktop frame. The current front-buffer pixels
/// in that rectangle are copied into RAM first so transparent text and tiny
/// dirty updates compose over the exact existing scene.
pub fn desktop_backbuffer_begin_cells(col: usize, row: usize, w: usize, h: usize) -> bool {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            let x0 = col.saturating_mul(GLYPH_WIDTH);
            let y0 = row.saturating_mul(GLYPH_HEIGHT);
            let x1 = col.saturating_add(w).saturating_mul(GLYPH_WIDTH);
            let y1 = row.saturating_add(h).saturating_mul(GLYPH_HEIGHT);
            console.begin_backbuffer_rect(x0, y0, x1, y1, true)
        } else {
            false
        }
    })
}

/// Present the pending RAM frame with row-wise memcpy-style copies.
pub fn desktop_backbuffer_present() {
    gui_draw(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.present_backbuffer();
        }
    });
}

pub fn desktop_backbuffer_available() -> bool {
    interrupts::without_interrupts(|| {
        let guard = CONSOLE.lock();
        guard.as_ref().map(|console| console.backbuffer_supported).unwrap_or(false)
    })
}

pub fn begin_bulk_draw() {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.bulk_draw = true;
        }
    });
}

pub fn end_bulk_draw() {
    interrupts::without_interrupts(|| {
        let mut guard = CONSOLE.lock();
        if let Some(console) = guard.as_mut() {
            console.bulk_draw = false;
            // A buffered frame must be presented before the software cursor is
            // drawn. Otherwise the cursor would become part of the RAM scene.
            if console.mouse_visible && !console.backbuffer_active {
                console.draw_mouse();
            }
        }
    });
}

impl Write for FrameBufferConsole {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            if ch == '\n' {
                self.apply_event(InputEvent::Enter);
            } else {
                self.apply_event(InputEvent::Printable(normalized_display_char(ch)));
            }
        }

        Ok(())
    }
}

fn display_code_for_char(ch: char) -> u8 {
    match ch {
        'ä' => 0x80,
        'ö' => 0x81,
        'ü' => 0x82,
        'Ä' => 0x83,
        'Ö' => 0x84,
        'Ü' => 0x85,
        'ß' => 0x86,
        '€' => 0x87,
        '´' => 0x88,
        '²' => 0x89,
        '³' => 0x8A,
        '{' => 0x8B,
        '}' => 0x8C,
        c if c.is_ascii() => c as u8,
        _ => b'?',
    }
}

fn display_char_for_code(code: u8) -> char {
    match code {
        0x80 => 'ä',
        0x81 => 'ö',
        0x82 => 'ü',
        0x83 => 'Ä',
        0x84 => 'Ö',
        0x85 => 'Ü',
        0x86 => 'ß',
        0x87 => '€',
        0x88 => '´',
        0x89 => '²',
        0x8A => '³',
        0x8B => '{',
        0x8C => '}',
        _ => code as char,
    }
}

fn glyph_for(character: char) -> [u8; 8] {
    modern_font::mono8(character)
}

fn glyph_for_binary(character: char) -> [u8; 8] {
    match character {
        '0' => [
            0b00111100,
            0b01100110,
            0b01101110,
            0b01110110,
            0b01100110,
            0b01100110,
            0b00111100,
            0b00000000,
        ],
        '1' => [
            0b00011000,
            0b00011100,
            0b00011000,
            0b00011000,
            0b00011000,
            0b00011000,
            0b00111100,
            0b00000000,
        ],
        _ => [0; 8],
    }
}

fn vga_color_to_rgb(code: u8) -> [u8; 3] {
    match code & 0x0F {
        0x0 => [0x00, 0x00, 0x00],
        0x1 => [0x00, 0x00, 0xAA],
        0x2 => [0x00, 0xAA, 0x00],
        0x3 => [0x00, 0xAA, 0xAA],
        0x4 => [0xAA, 0x00, 0x00],
        0x5 => [0xAA, 0x00, 0xAA],
        0x6 => [0xAA, 0x55, 0x00],
        0x7 => [0xAA, 0xAA, 0xAA],
        0x8 => [0x55, 0x55, 0x55],
        0x9 => [0x55, 0x55, 0xFF],
        0xA => [0x55, 0xFF, 0x55],
        0xB => [0x55, 0xFF, 0xFF],
        0xC => [0xFF, 0x55, 0x55],
        0xD => [0xFF, 0x55, 0xFF],
        0xE => [0xFF, 0xFF, 0x55],
        _ => [0xFF, 0xFF, 0xFF],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsoleAction {
    None,
    WriteCell { col: usize, row: usize },
    ClearCell { col: usize, row: usize },
    RedrawAll,
}

#[derive(Debug)]
struct ConsoleState {
    cols: usize,
    rows: usize,
    cursor_col: usize,
    cursor_row: usize,
    cells: [[u8; MAX_COLS]; MAX_ROWS],
    history: [[u8; MAX_COLS]; HISTORY_ROWS],
    history_start: usize,
    history_len: usize,
    scroll_offset: usize,
}

impl ConsoleState {
    fn new(cols: usize, rows: usize) -> Self {
        assert!(cols > 0 && cols <= MAX_COLS);
        assert!(rows > 0 && rows <= MAX_ROWS);

        Self {
            cols,
            rows,
            cursor_col: 0,
            cursor_row: 0,
            cells: [[0; MAX_COLS]; MAX_ROWS],
            history: [[0; MAX_COLS]; HISTORY_ROWS],
            history_start: 0,
            history_len: 0,
            scroll_offset: 0,
        }
    }

    fn clear(&mut self) {
        for row in 0..self.rows {
            for col in 0..self.cols {
                self.cells[row][col] = 0;
            }
        }

        self.cursor_col = 0;
        self.cursor_row = 0;
        self.history_start = 0;
        self.history_len = 0;
        self.scroll_offset = 0;
    }

    fn put_char(&mut self, ch: char) -> ConsoleAction {
        if ch == '\n' {
            return self.newline();
        }
        let was_scrolled = self.scroll_offset != 0;
        self.scroll_offset = 0;

        let row = self.cursor_row;
        let col = self.cursor_col;
        self.cells[row][col] = display_code_for_char(ch);

        if was_scrolled {
            let _ = self.advance_cursor();
            return ConsoleAction::RedrawAll;
        }

        let scrolled = self.advance_cursor();
        if scrolled {
            ConsoleAction::RedrawAll
        } else {
            ConsoleAction::WriteCell { col, row }
        }
    }

    fn newline(&mut self) -> ConsoleAction {
        let was_scrolled = self.scroll_offset != 0;
        self.scroll_offset = 0;

        self.cursor_col = 0;
        self.cursor_row += 1;
        if self.cursor_row >= self.rows {
            self.scroll_up_live();
            self.cursor_row = self.rows - 1;
            ConsoleAction::RedrawAll
        } else if was_scrolled {
            ConsoleAction::RedrawAll
        } else {
            ConsoleAction::None
        }
    }

    fn backspace(&mut self) -> ConsoleAction {
        let was_scrolled = self.scroll_offset != 0;
        self.scroll_offset = 0;

        if self.cursor_row == 0 && self.cursor_col == 0 {
            return ConsoleAction::None;
        }

        if self.cursor_col == 0 {
            self.cursor_row -= 1;
            self.cursor_col = self.line_length(self.cursor_row);
        }

        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        }

        self.cells[self.cursor_row][self.cursor_col] = 0;
        if was_scrolled {
            ConsoleAction::RedrawAll
        } else {
            ConsoleAction::ClearCell {
                col: self.cursor_col,
                row: self.cursor_row,
            }
        }
    }

    fn advance_cursor(&mut self) -> bool {
        self.cursor_col += 1;
        if self.cursor_col < self.cols {
            return false;
        }

        self.cursor_col = 0;
        self.cursor_row += 1;
        if self.cursor_row < self.rows {
            return false;
        }

        self.scroll_up_live();
        self.cursor_row = self.rows - 1;
        true
    }

    fn scroll_up_live(&mut self) {
        let mut top_line = [0u8; MAX_COLS];
        top_line[..self.cols].copy_from_slice(&self.cells[0][..self.cols]);
        self.push_history_line(&top_line);

        for row in 1..self.rows {
            let (upper, lower) = self.cells.split_at_mut(row);
            let dst = &mut upper[row - 1][..self.cols];
            let src = &lower[0][..self.cols];
            dst.copy_from_slice(src);
        }

        self.cells[self.rows - 1][..self.cols].fill(0);
    }

    fn push_history_line(&mut self, line: &[u8; MAX_COLS]) {
        let idx = if self.history_len < HISTORY_ROWS {
            let idx = (self.history_start + self.history_len) % HISTORY_ROWS;
            self.history_len += 1;
            idx
        } else {
            let idx = self.history_start;
            self.history_start = (self.history_start + 1) % HISTORY_ROWS;
            idx
        };

        self.history[idx][..self.cols].copy_from_slice(&line[..self.cols]);
        if self.cols < MAX_COLS {
            self.history[idx][self.cols..].fill(0);
        }
    }

    fn history_line_at(&self, chronological_idx: usize) -> &[u8; MAX_COLS] {
        let idx = (self.history_start + chronological_idx) % HISTORY_ROWS;
        &self.history[idx]
    }

    fn displayed_char(&self, row: usize, col: usize) -> u8 {
        let top = self.history_len.saturating_sub(self.scroll_offset);
        let logical_row = top + row;
        if logical_row < self.history_len {
            self.history_line_at(logical_row)[col]
        } else {
            self.cells[logical_row - self.history_len][col]
        }
    }

    fn scroll_wheel(&mut self, wheel: i8) -> bool {
        if wheel == 0 {
            return false;
        }

        if wheel > 0 {
            let old = self.scroll_offset;
            self.scroll_offset = min(self.scroll_offset + wheel as usize, self.history_len);
            return self.scroll_offset != old;
        }

        let old = self.scroll_offset;
        let mut steps = (-wheel) as usize;
        while steps > 0 {
            self.scroll_offset = self.scroll_offset.saturating_sub(1);
            steps -= 1;
        }
        self.scroll_offset != old
    }

    fn line_length(&self, row: usize) -> usize {
        self.cells[row][..self.cols]
            .iter()
            .rposition(|cell| *cell != 0)
            .map(|idx| idx + 1)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::ConsoleState;

    #[test]
    fn writes_characters_in_order() {
        let mut state = ConsoleState::new(8, 4);

        state.put_char('a');
        state.put_char('b');
        state.put_char('c');

        assert_eq!(state.cells[0][0], b'a');
        assert_eq!(state.cells[0][1], b'b');
        assert_eq!(state.cells[0][2], b'c');
        assert_eq!(state.cursor_row, 0);
        assert_eq!(state.cursor_col, 3);
    }

    #[test]
    fn newline_moves_cursor_to_next_line() {
        let mut state = ConsoleState::new(8, 4);

        state.put_char('a');
        state.newline();
        state.put_char('b');

        assert_eq!(state.cells[0][0], b'a');
        assert_eq!(state.cells[1][0], b'b');
        assert_eq!(state.cursor_row, 1);
        assert_eq!(state.cursor_col, 1);
    }

    #[test]
    fn backspace_can_remove_previous_line_character() {
        let mut state = ConsoleState::new(4, 4);

        state.put_char('a');
        state.put_char('b');
        state.newline();
        state.backspace();

        assert_eq!(state.cells[0][0], b'a');
        assert_eq!(state.cells[0][1], 0);
        assert_eq!(state.cursor_row, 0);
        assert_eq!(state.cursor_col, 1);
    }

    #[test]
    fn scrolls_when_last_row_is_exceeded() {
        let mut state = ConsoleState::new(4, 2);

        state.put_char('a');
        state.newline();
        state.put_char('b');
        state.newline();
        state.put_char('c');

        assert_eq!(state.cells[0][0], b'b');
        assert_eq!(state.cells[1][0], b'c');
        assert_eq!(state.cursor_row, 1);
        assert_eq!(state.cursor_col, 1);
    }

    #[test]
    fn wheel_can_show_history_and_return() {
        let mut state = ConsoleState::new(4, 2);

        state.put_char('a');
        state.newline();
        state.put_char('b');
        state.newline();
        state.put_char('c');

        assert_eq!(state.displayed_char(0, 0), b'b');
        assert_eq!(state.displayed_char(1, 0), b'c');

        assert!(state.scroll_wheel(1));
        assert_eq!(state.displayed_char(0, 0), b'a');
        assert_eq!(state.displayed_char(1, 0), b'b');

        assert!(state.scroll_wheel(-1));
        assert_eq!(state.displayed_char(0, 0), b'b');
        assert_eq!(state.displayed_char(1, 0), b'c');
    }
}


// FluentWave pixel APIs. Font data, glyph metrics, and blend_pixel remain .075.
pub fn cursor_set_shape(shape: crate::fluent_cursor::CursorKind) {
    interrupts::without_interrupts(|| {
        let mut g=CONSOLE.lock();let Some(c)=g.as_mut() else{return;};
        if c.mouse_shape==shape {return;}
        if c.mouse_saved {c.restore_mouse_region(c.mouse_saved_x,c.mouse_saved_y);}
        c.mouse_shape=shape;c.maybe_draw_mouse();
    });
}
pub fn with_clip_pixels<R>(x:usize,y:usize,w:usize,h:usize,draw:impl FnOnce()->R)->R {
    let old=interrupts::without_interrupts(||{
        let mut g=CONSOLE.lock();let Some(c)=g.as_mut() else{return None;};
        let old=c.draw_clip;
        let mut r=(x.min(c.info.width),y.min(c.info.height),x.saturating_add(w).min(c.info.width),y.saturating_add(h).min(c.info.height));
        if let Some((a,b,d,e))=old {r.0=r.0.max(a);r.1=r.1.max(b);r.2=r.2.min(d);r.3=r.3.min(e);}
        c.draw_clip=Some(r);old
    });
    let result=draw();
    interrupts::without_interrupts(||{if let Some(c)=CONSOLE.lock().as_mut(){c.draw_clip=old;}});
    result
}
pub fn clip_intersects(x:usize,y:usize,w:usize,h:usize)->bool {
    interrupts::without_interrupts(||{
        let g=CONSOLE.lock();let Some(c)=g.as_ref() else{return false;};
        let (a,b,d,e)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));
        x<d && x.saturating_add(w)>a && y<e && y.saturating_add(h)>b
    })
}
/// Pixel-aligned dirty composition for login input. Copy front (without the
/// cursor sprite) so alpha corners preserve their original background.
pub fn desktop_backbuffer_begin_region_pixels(x:usize,y:usize,w:usize,h:usize)->bool {
    gui_draw(||{
        let mut g=CONSOLE.lock();let Some(c)=g.as_mut() else{return false;};
        c.begin_backbuffer_rect(x,y,x.saturating_add(w),y.saturating_add(h),true)
    })
}
pub fn desktop_backbuffer_begin_pixels(x:usize,y:usize,w:usize,h:usize)->bool {
    gui_draw(||{
        let mut g=CONSOLE.lock();let Some(c)=g.as_mut() else{return false;};
        c.begin_backbuffer_rect(x,y,x.saturating_add(w),y.saturating_add(h),false)
    })
}
pub fn gfx_rgba_scaled(x:usize,y:usize,w:usize,h:usize,sw:usize,sh:usize,data:&[u8]) {
    if w==0||h==0||sw==0||sh==0||data.len()<sw.saturating_mul(sh).saturating_mul(4){return;}
    gui_draw(||{
        let mut guard=CONSOLE.lock();let Some(c)=guard.as_mut() else{return;};
        let (a,b,d,e)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));
        for py in y.max(b)..y.saturating_add(h).min(e).min(c.info.height) {
            let sy=(py-y)*sh/h;
            for px in x.max(a)..x.saturating_add(w).min(d).min(c.info.width) {
                let sx=(px-x)*sw/w;let i=(sy*sw+sx)*4;let alpha=data[i+3] as u16;if alpha==0{continue;}
                // Video/JPEG pixels are normally fully opaque.  Avoid the old
                // read-modify-write alpha blend in that hot path: at 854x480
                // and 30 Hz it saves a framebuffer read and three divisions
                // for every presented pixel.  Transparent browser images keep
                // the existing blend path.
                if alpha==255{c.set_pixel(px,py,[data[i],data[i+1],data[i+2]]);continue;}
                let bg=c.get_pixel(px,py);
                let color=[0usize,1,2].map(|k|((bg[k] as u16*(255-alpha)+data[i+k] as u16*alpha+127)/255)as u8);
                c.set_pixel(px,py,color);
            }
        }
        if !c.bulk_draw {c.draw_mouse();}
    });
}
/// Bilinear RGBA scaler for heavily enlarged media previews. This is kept
/// separate from the normal UI scaler so ordinary desktop drawing stays cheap.
pub fn gfx_rgba_scaled_smooth(x:usize,y:usize,w:usize,h:usize,sw:usize,sh:usize,data:&[u8]) {
    if w==0||h==0||sw==0||sh==0||data.len()<sw.saturating_mul(sh).saturating_mul(4){return;}
    gui_draw(||{
        let mut guard=CONSOLE.lock();let Some(c)=guard.as_mut() else{return;};
        let (a,b,d,e)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));
        for py in y.max(b)..y.saturating_add(h).min(e).min(c.info.height){
            let fy=if h<=1||sh<=1{0u64}else{(((py-y) as u64 * (sh-1) as u64) << 16) / (h-1) as u64};
            let y0=(fy>>16)as usize;let y1=(y0+1).min(sh-1);let wy=(fy&0xffff)as u32;
            for px in x.max(a)..x.saturating_add(w).min(d).min(c.info.width){
                let fx=if w<=1||sw<=1{0u64}else{(((px-x) as u64 * (sw-1) as u64) << 16) / (w-1) as u64};
                let x0=(fx>>16)as usize;let x1=(x0+1).min(sw-1);let wx=(fx&0xffff)as u32;
                let i00=(y0*sw+x0)*4;let i10=(y0*sw+x1)*4;let i01=(y1*sw+x0)*4;let i11=(y1*sw+x1)*4;
                let mut rgba=[0u8;4];
                for k in 0..4{
                    let top=((data[i00+k]as u32*(65536-wx)+data[i10+k]as u32*wx)>>16)as u32;
                    let bot=((data[i01+k]as u32*(65536-wx)+data[i11+k]as u32*wx)>>16)as u32;
                    rgba[k]=(((top*(65536-wy)+bot*wy)>>16).min(255))as u8;
                }
                let alpha=rgba[3]as u16;if alpha==0{continue;}let bg=c.get_pixel(px,py);
                c.set_pixel(px,py,[0usize,1,2].map(|k|((bg[k]as u16*(255-alpha)+rgba[k]as u16*alpha+127)/255)as u8));
            }
        }
        if !c.bulk_draw{c.draw_mouse();}
    });
}

/// Transparent shadow ring. Pixels are blended over the current composition,
/// never replaced by an opaque gray slab. Called after background restoration.
pub fn gfx_soft_shadow(x:usize,y:usize,w:usize,h:usize,radius:usize) {
    if w<8||h<8{return;}
    gui_draw(||{
        let mut guard=CONSOLE.lock();let Some(c)=guard.as_mut() else{return;};
        let dark=crate::fluent::DARK.load(core::sync::atomic::Ordering::Relaxed);
        let reach=8usize;
        let left=x.saturating_sub(reach);let top=y.saturating_sub(reach);
        let right=x.saturating_add(w).saturating_add(reach).min(c.info.width);
        let bottom=y.saturating_add(h).saturating_add(reach).min(c.info.height);
        let (a,b,d,e)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));
        for py in top.max(b)..bottom.min(e) {for px in left.max(a)..right.min(d) {
            if px>=x&&px<x+w&&py>=y&&py<y+h {continue;}
            let dx=if px<x{x-px}else{px.saturating_sub(x+w-1)};
            let dy=if py<y{y-py}else{py.saturating_sub(y+h-1)};
            // At diagonals, falloff is round rather than the old rectangular max(dx,dy) ring.
            let far=dx.max(dy);let near=dx.min(dy);
            let distance=far.saturating_add(near/2);
            if distance>=reach{continue;}
            let alpha=if dark{((reach-distance)*5).min(40)}else{((reach-distance)*(reach-distance)*55/(reach*reach)).min(55)} as u16;
            if alpha==0{continue;}
            let bg=c.get_pixel(px,py);
            let tint=if dark{[0u8,0,0]}else{[33u8,47,72]};
            c.set_pixel(px,py,[0usize,1,2].map(|k|((bg[k] as u16*(255-alpha)+tint[k] as u16*alpha)/255) as u8));
        }}
        let _=radius;
    });
}

// ColorFusion stores only actual rows during a drag, using run encoding where smaller.
const DRAG_CACHE_CAP:usize=8*1024*1024;
struct DragImages{window:Option<crate::colorfusion::Image>,background:Option<crate::colorfusion::Image>}
static DRAG_IMAGES:Locked<DragImages>=Locked::new(DragImages{window:None,background:None});
pub fn colorfusion_cache_bytes()->usize{let d=DRAG_IMAGES.lock();d.window.as_ref().map_or(0,|i|i.bytes())+d.background.as_ref().map_or(0,|i|i.bytes())}
#[derive(Clone,Copy)]
struct DragCacheMeta{valid:bool,background:bool,presented:bool,x:usize,y:usize,w:usize,h:usize,last_x:usize,last_y:usize,bottom:usize}
impl DragCacheMeta{const EMPTY:Self=Self{valid:false,background:false,presented:false,x:0,y:0,w:0,h:0,last_x:0,last_y:0,bottom:0};}
pub fn desktop_drag_cache_capture_window(x:usize,y:usize,w:usize,h:usize,work_bottom:usize)->bool{
 interrupts::without_interrupts(||{
  let mut g=CONSOLE.lock();let Some(c)=g.as_mut()else{return false;};c.drag_cache=DragCacheMeta::EMPTY;
  let mut imgs=DRAG_IMAGES.lock();imgs.window=None;imgs.background=None;
  if !c.backbuffer_supported||c.backbuffer_active||c.buffer.len()>DRAG_CACHE_CAP||w<20||h<20||x+w>c.info.width||y+h>c.info.height{return false;}
  let bpp=c.info.bytes_per_pixel;if !matches!(c.info.pixel_format,PixelFormat::Rgb|PixelFormat::Bgr)||!(3..=4).contains(&bpp){return false;}
  let Some(mut img)=crate::colorfusion::Image::new(w,bpp,h)else{return false;};let mut row=Vec::new();if row.try_reserve_exact(w*bpp).is_err(){return false;}row.resize(w*bpp,0);
  for yy in 0..h{let py=y+yy;let off=(py*c.info.stride+x)*bpp;let Some(src)=c.buffer.get(off..off+w*bpp)else{return false;};row.copy_from_slice(src);
   if c.mouse_saved&&py>=c.mouse_saved_y&&py<c.mouse_saved_y+c.mouse_saved_h{for px in x.max(c.mouse_saved_x)..(x+w).min(c.mouse_saved_x+c.mouse_saved_w){let rgb=c.mouse_backing[(py-c.mouse_saved_y)*MOUSE_SIZE+(px-c.mouse_saved_x)];let p=(px-x)*bpp;let (r,g,b)=if matches!(c.info.pixel_format,PixelFormat::Bgr){(rgb[2],rgb[1],rgb[0])}else{(rgb[0],rgb[1],rgb[2])};row[p..p+3].copy_from_slice(&[r,g,b]);}}
   if img.push(&row).is_none(){return false;}
  }img.finish();imgs.window=Some(img);c.drag_cache=DragCacheMeta{valid:true,background:false,presented:false,x,y,w,h,last_x:x,last_y:y,bottom:work_bottom.min(c.info.height)};true
 })
}
/// Capture background without presenting the skipped foreground window.
pub fn desktop_drag_cache_capture_background()->bool{
 interrupts::without_interrupts(||{
  let mut g=CONSOLE.lock();let Some(c)=g.as_mut()else{return false;};if !c.drag_cache.valid||!c.backbuffer_active||c.buffer.len()>DRAG_CACHE_CAP{return false;}
  let stride=c.info.stride;let bpp=c.info.bytes_per_pixel;let h=c.info.height;let Some(mut img)=crate::colorfusion::Image::new(stride,bpp,h)else{return false;};let row_bytes=stride*bpp;
  if row_bytes.saturating_mul(h)>c.buffer.len(){return false;}
  for y in 0..h{let row=unsafe{core::slice::from_raw_parts(desktop_backbuffer_ptr().add(y*row_bytes),row_bytes)};if img.push(row).is_none(){return false;}}
  img.finish();DRAG_IMAGES.lock().background=Some(img);c.backbuffer_active=false;c.present_rect=None;c.drag_cache.background=true;true
 })
}
pub fn desktop_drag_cache_present(x:usize,y:usize)->bool{
    interrupts::without_interrupts(||{
        let mut g=CONSOLE.lock();let Some(c)=g.as_mut()else{return false;};let m=c.drag_cache;
        if !m.valid||!m.background||c.backbuffer_active{return false;}
        let x=x.min(c.info.width.saturating_sub(m.w));let y=y.min(m.bottom.saturating_sub(m.h));
        if m.presented&&m.last_x==x&&m.last_y==y{return true;}
        let left=m.last_x.min(x).saturating_sub(8);let top=m.last_y.min(y).saturating_sub(8);
        let right=(m.last_x.max(x)+m.w+8).min(c.info.width);let bottom=(m.last_y.max(y)+m.h+8).min(m.bottom);
        let bpp=c.info.bytes_per_pixel;let stride=c.info.stride;let bgr=matches!(c.info.pixel_format,PixelFormat::Bgr);
        let images=DRAG_IMAGES.lock();let(Some(background),Some(window))=(&images.background,&images.window)else{return false;};let back=desktop_backbuffer_ptr();
        for py in top..bottom{let off=(py*stride+left)*bpp;let dst=unsafe{core::slice::from_raw_parts_mut(back.add(off),(right-left)*bpp)};if !background.copy(py,left,dst){return false;}}
        c.backbuffer_active=true;c.present_rect=Some((left,top,right,bottom));let old_clip=c.draw_clip;c.draw_clip=Some((left,top,right,bottom));
        // Match the common shadow ring; darken existing background, never paint
        // a gray rectangle or move a piece of the old wallpaper with the window.
        let sl=x.saturating_sub(6);let st=y.saturating_sub(3);let sr=(x+m.w+6).min(c.info.width);let sb=(y+m.h+8).min(m.bottom);
        let tint=if crate::fluent::DARK.load(core::sync::atomic::Ordering::Relaxed){[0u8,0,0]}else{[28u8,38,62]};
        for py in st..sb{for px in sl..sr{if px>=x&&px<x+m.w&&py>=y&&py<y+m.h{continue;}
            let dx=if px<x{x-px}else{px.saturating_sub(x+m.w-1)};let dy=if py<y+2{y+2-py}else{py.saturating_sub(y+m.h+1)};let distance=dx.max(dy);if distance>7{continue;}
            let a=((8-distance)*3).min(24) as u16;let bg=c.get_pixel(px,py);c.set_pixel(px,py,[0usize,1,2].map(|k|((bg[k] as u16*(255-a)+tint[k] as u16*a)/255) as u8));
        }}
        for row in 0..m.h{
            let edge_row=row<10||row>=m.h-10;let pad=if edge_row{10}else{0};
            let dest=((y+row)*stride+x+pad)*bpp;
            let dst=unsafe{core::slice::from_raw_parts_mut(back.add(dest),(m.w-2*pad)*bpp)};if !window.copy(row,pad,dst){c.backbuffer_active=false;c.present_rect=None;c.draw_clip=old_clip;return false;}
            if edge_row{for col in (0..10).chain(m.w-10..m.w){
                let coverage=smoothgui_round_coverage(col,row,m.w,m.h,10) as i32;if coverage==0{continue;}
                let stored=window.rgb(row,col,bgr);
                if coverage==4{c.set_pixel(x+col,y+row,stored);}else{
                    let old=background.rgb(m.y+row,m.x+col,bgr);let bg=c.get_pixel(x+col,y+row);
                    // Remove the old corner background before composing it at
                    // the new position. Coverage uses the existing .075 mask.
                    let foreground=[0usize,1,2].map(|k|((stored[k] as i32*4-old[k] as i32*(4-coverage))/coverage).clamp(0,255));
                    c.set_pixel(x+col,y+row,[0usize,1,2].map(|k|((foreground[k]*coverage+bg[k] as i32*(4-coverage)+2)/4) as u8));
                }
            }}
        }
        c.draw_clip=old_clip;c.drag_cache.last_x=x;c.drag_cache.last_y=y;c.drag_cache.presented=true;
        c.present_backbuffer();true
    })
}
pub fn desktop_drag_cache_end(){interrupts::without_interrupts(||{if let Some(c)=CONSOLE.lock().as_mut(){c.drag_cache=DragCacheMeta::EMPTY;let mut imgs=DRAG_IMAGES.lock();imgs.window=None;imgs.background=None;}});}

/// Discard an off-screen preparation without exposing an incomplete scene.
pub fn desktop_backbuffer_cancel(){interrupts::without_interrupts(||{if let Some(c)=CONSOLE.lock().as_mut(){c.backbuffer_active=false;c.present_rect=None;}});}

/// Small setup previews. Release the console lock between rows; preserve IRQs.
pub fn gfx_rgb565_preview(x:usize,y:usize,w:usize,h:usize,data:&[u8]) {
 if w==0||h==0||data.len()<96*60*2{return;}
 for yy in 0..h {gui_draw(||{
  let mut guard=CONSOLE.lock();let Some(c)=guard.as_mut()else{return;};
  let(a,b,d,e)=c.draw_clip.unwrap_or((0,0,c.info.width,c.info.height));let py=y+yy;
  if py<b||py>=e||py>=c.info.height{return;}
  for px in x.max(a)..(x+w).min(d).min(c.info.width){let i=((yy*60/h)*96+(px-x)*96/w)*2;
   let v=u16::from_le_bytes([data[i],data[i+1]]);c.set_pixel(px,py,[((v>>11)*255/31)as u8,(((v>>5)&63)*255/63)as u8,((v&31)*255/31)as u8]);
  }
 });}
}

// Main-loop graphics must not mask IRQ1/IRQ12 for a full frame. Timer and input
// IRQ handlers only update atomics / raw queues and never acquire CONSOLE.
// Keep mutual exclusion via CONSOLE, and preserve the caller's interrupt state
// (early boot may still call these routines with interrupts disabled).
#[inline] fn gui_draw<R:Default>(draw:impl FnOnce()->R)->R{if crate::scrndrv::energy_saver_active(){R::default()}else{draw()}}
