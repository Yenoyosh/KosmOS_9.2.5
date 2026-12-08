#![no_main]
#![no_std]

extern crate alloc;

#[path = "../../kernel/src/version.rs"]
mod version;

use alloc::vec::Vec;
use core::fmt::Write;
use core::time::Duration;
use core::sync::atomic::{AtomicBool, Ordering};
use log::info;
use uefi::boot::{self, LoadImageSource};
use uefi::prelude::*;
use uefi::proto::BootPolicy;
use uefi::proto::device_path::build::{self, DevicePathBuilder};
use uefi::proto::device_path::{DevicePath, DeviceSubType, DeviceType, LoadedImageDevicePath};
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};
use uefi::{cstr16, system};

mod boot_logo_ascii;
mod boot_logo_pixels;
mod ssd_boot_entry;
static SSD_BOOT_ENTRY_READY: AtomicBool = AtomicBool::new(false);

#[entry]
fn main() -> Status {
    if let Err(status) = run() {
        show_error(status);
        boot::stall(Duration::from_secs(8));
        return status;
    }
    Status::SUCCESS
}

fn run() -> Result<(), Status> {
    uefi::helpers::init().map_err(|_| Status::LOAD_ERROR)?;
    boot::set_watchdog_timer(0, 0x10000, None).ok();

    // A successful kernel-mode INSTALL UEFI cannot call UEFI boot services
    // after ExitBootServices. On the NEXT UEFI USB boot, register the already
    // verified SSD installation as a persistent firmware boot option.
    // Ignore a failed NVRAM write: USB boot must remain usable.
    match ssd_boot_entry::repair_installed_ssd_boot_option() {
        Ok(true) => {
            SSD_BOOT_ENTRY_READY.store(true, Ordering::Release);
            info!("KosmOS SSD UEFI Boot#### registered; select it after removing the USB stick");
        },
        Ok(false) => {},
        Err(status) => info!("SSD boot-entry repair unavailable: {:?}", status),
    }

    clear_screen();
    // Preserve the same small GOP mode across the UEFI handoff whenever the
    // firmware provides one. The child bootloader may have its own constraints.
    // 8.1.0: Preserve the known-good 8.0.5 GOP mode and framebuffer geometry.
    if draw_graphical_bootscreen(12).is_err() {
        print_logo();
    }


    // Do NOT load the original bootloader-api UEFI loader from a raw memory buffer.
    // That starts the loader, but the loader then often cannot resolve its own
    // device/path and panics with: "Failed to load kernel".
    //
    // Instead, build a full device path from the path that launched this custom
    // BOOTX64.EFI, replace only the final file-path node with "bootloader", and
    // ask UEFI to load that file from the device. This gives the original loader
    // the correct LoadedImage device handle + full LoadedImageDevicePath.
    let mut path_storage = Vec::new();
    let loader_path = kosmos_loader_device_path(&mut path_storage)?;

    let child = boot::load_image(
        boot::image_handle(),
        LoadImageSource::FromDevicePath {
            device_path: loader_path,
            boot_policy: BootPolicy::ExactMatch,
        },
    )
    .map_err(|e| e.status())?;

    // The loading steps below are real milestones, not a time-based fake bar.
    let _ = draw_graphical_bootscreen(92);
    info!("Starting original KosmOS UEFI kernel loader");
    boot::start_image(child).map_err(|e| e.status())?;
    Ok(())
}

fn kosmos_loader_device_path(storage: &mut Vec<u8>) -> Result<&DevicePath, Status> {
    let loaded_image_device_path = boot::open_protocol_exclusive::<LoadedImageDevicePath>(boot::image_handle())
        .map_err(|e| e.status())?;

    let mut builder = DevicePathBuilder::with_vec(storage);

    // Copy the physical/device nodes of our own BOOTX64.EFI path, but stop before
    // the file path node. Then add a root-level "bootloader" file path node.
    for node in loaded_image_device_path.node_iter() {
        if node.full_type() == (DeviceType::MEDIA, DeviceSubType::MEDIA_FILE_PATH) {
            break;
        }
        builder = builder.push(&node).map_err(|_| Status::LOAD_ERROR)?;
    }

    builder = builder
        .push(&build::media::FilePath {
            path_name: cstr16!(r"bootloader"),
        })
        .map_err(|_| Status::LOAD_ERROR)?;

    builder.finalize().map_err(|_| Status::LOAD_ERROR)
}


// UEFI GOP mode selection is done before starting the bootloader-api child.
// This is not UI scaling: it reduces the number of pixels FluentWave must copy.
// Prefer the same low-resolution modes used by the BIOS desktop; do not force
// an unsupported mode on the FUTRO S900's early AMI UEFI 2.1 firmware.
fn select_compact_gop_mode() -> Result<(), Status> {
    let handle = boot::get_handle_for_protocol::<GraphicsOutput>().map_err(|e| e.status())?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(handle).map_err(|e| e.status())?;
    // Prefer 1024x768; use sensible lower-cost alternatives. Never switch to
    // a mode with an unsupported pixel layout merely to save bandwidth.
    const PREFERRED: [(usize, usize); 5] = [
        (1024, 768), (1024, 600), (800, 600), (1280, 720), (1280, 800),
    ];
    for &(wanted_w, wanted_h) in PREFERRED.iter() {
        let found = gop.modes().find(|m| {
            let info = m.info();
            let (w, h) = info.resolution();
            w == wanted_w && h == wanted_h
                && matches!(info.pixel_format(), PixelFormat::Rgb | PixelFormat::Bgr)
        });
        if let Some(mode) = found {
            if gop.current_mode_info().resolution() != (wanted_w, wanted_h) {
                gop.set_mode(&mode).map_err(|e| e.status())?;
            }
            return Ok(());
        }
    }
    // On unknown video hardware retain the firmware's working GOP mode.
    Ok(())
}

fn fill_rect(fb: &mut [u8], sw: usize, sh: usize, stride: usize,
             format: PixelFormat, x: usize, y: usize, w: usize, h: usize,
             rgb: [u8; 3]) {
    let x1 = x.saturating_add(w).min(sw);
    let y1 = y.saturating_add(h).min(sh);
    for yy in y..y1 {
        for xx in x..x1 {
            put_pixel(fb, stride, format, xx, yy, rgb);
        }
    }
}

fn draw_graphical_bootscreen(progress: u8) -> Result<(), Status> {
    let handle = boot::get_handle_for_protocol::<GraphicsOutput>().map_err(|e| e.status())?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(handle).map_err(|e| e.status())?;
    let info = gop.current_mode_info();
    let (sw, sh) = info.resolution();
    let stride = info.stride();
    let format = info.pixel_format();
    if !matches!(format, PixelFormat::Rgb | PixelFormat::Bgr) {
        return Err(Status::UNSUPPORTED);
    }
    let mut fb = gop.frame_buffer();
    let pixels = unsafe { core::slice::from_raw_parts_mut(fb.as_mut_ptr(), fb.size()) };
    // Original KosmOS/QEMU identity: midnight-blue screen, framed card,
    // green orbit logo, two status lines and a slim blue progress bar.
    draw_boot_background(pixels, sw, sh, stride, format);
    let panel_w = sw.saturating_sub(48).min(688);
    let panel_h = sh.saturating_sub(90).min(388);
    let x = (sw.saturating_sub(panel_w)) / 2;
    let y = sh.saturating_sub(panel_h) / 2;
    fill_rect(pixels, sw, sh, stride, format, x, y, panel_w, panel_h, [0x02, 0x10, 0x37]);
    let inner_x = x + 11;
    let inner_y = y + 11;
    fill_rect(pixels, sw, sh, stride, format, inner_x, inner_y,
              panel_w.saturating_sub(22), panel_h.saturating_sub(22), [0x0c, 0x29, 0x60]);
    // Draw logo fully inside the frame, with fixed scaling and no cropping.
    let available_w = panel_w.saturating_sub(32);
    let available_h = panel_h.saturating_sub(30);
    let scale = if available_w >= boot_logo_pixels::LOGO_WIDTH * 2
        && available_h >= boot_logo_pixels::LOGO_HEIGHT * 2 { 2 } else { 1 };
    let logo_w = boot_logo_pixels::LOGO_WIDTH * scale;
    let logo_h = boot_logo_pixels::LOGO_HEIGHT * scale;
    let logo_x = x + panel_w.saturating_sub(logo_w) / 2;
    let logo_y = y + panel_h.saturating_sub(logo_h) / 2;
    draw_logo_mask(pixels, sw, sh, stride, format, logo_x, logo_y, scale);

    // Text below the card; no UEFI console mode switches after GOP drawing.
    let status_y = (y + panel_h + 9).min(sh.saturating_sub(35));
    draw_text_px(pixels, sw, sh, stride, format,
                 sw.saturating_sub(20 * 6) / 2, status_y, 1,
                 b"FRAMEBUFFER ONLINE OK", [0xb5, 0xce, 0xef]);
    let handoff = if progress >= 90 { b"KERNEL HANDOFF READY".as_slice() }
        else { b"UEFI GOP MODE READY".as_slice() };
    draw_text_px(pixels, sw, sh, stride, format,
                 sw.saturating_sub(handoff.len() * 6) / 2, status_y + 11, 1,
                 handoff, [0xb5, 0xce, 0xef]);
    let bar_y = status_y + 28;
    if bar_y + 9 < sh {
        draw_progress_bar(pixels, sw, sh, stride, format,
                          sw / 2, bar_y, 220.min(sw.saturating_sub(20)),
                          ((progress as u16 * 255) / 100) as u8);
    }
    if SSD_BOOT_ENTRY_READY.load(Ordering::Acquire) && bar_y + 24 < sh {
        let message = b"UEFI SSD BOOT ENTRY REGISTERED";
        draw_text_px(pixels, sw, sh, stride, format,
                     sw.saturating_sub(message.len() * 6) / 2, bar_y + 13, 1,
                     message, [0x81, 0xe2, 0x9a]);
    }
    Ok(())
}

fn clear_framebuffer(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, rgb: [u8; 3]) {
    let mut y = 0usize;
    while y < screen_h {
        let mut x = 0usize;
        while x < screen_w {
            put_pixel(fb, stride, format, x, y, rgb);
            x += 1;
        }
        y += 1;
    }
}
fn draw_boot_background(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat) {
    let mut y = 0usize;
    while y < screen_h {
        let band = ((y * 80) / screen_h.max(1)) as u8;
        let mut x = 0usize;
        while x < screen_w {
            let glow = if x > screen_w / 2 { ((screen_w - x) * 42 / screen_w.max(1)) as u8 } else { (x * 42 / screen_w.max(1)) as u8 };
            let r = 0x08u8.saturating_add(glow / 4);
            let g = 0x1au8.saturating_add(band / 3).saturating_add(glow / 5);
            let b = 0x46u8.saturating_add(band / 2).saturating_add(glow / 2);
            put_pixel(fb, stride, format, x, y, [r, g, b]);
            x += 1;
        }
        y += 1;
    }
}

fn draw_logo_shadow(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, x: usize, y: usize, w: usize, h: usize) {
    let pad = 14usize;
    let x0 = x.saturating_sub(pad);
    let y0 = y.saturating_sub(pad);
    let x1 = (x + w + pad).min(screen_w);
    let y1 = (y + h + pad).min(screen_h);
    let mut yy = y0;
    while yy < y1 {
        let mut xx = x0;
        while xx < x1 {
            if yy < y || yy >= y + h || xx < x || xx >= x + w {
                let dx = if xx < x { x - xx } else if xx >= x + w { xx - (x + w) + 1 } else { 0 };
                let dy = if yy < y { y - yy } else if yy >= y + h { yy - (y + h) + 1 } else { 0 };
                let d = dx + dy;
                if d < pad {
                    let v = (0x30usize.saturating_sub(d * 2)).min(0x30) as u8;
                    put_pixel(fb, stride, format, xx, yy, [0x05, 0x10u8.saturating_add(v / 4), 0x30u8.saturating_add(v)]);
                }
            }
            xx += 1;
        }
        yy += 1;
    }
}

fn center_text_x(screen_w: usize, chars: usize, scale: usize) -> usize {
    let text_w = chars.saturating_mul(6).saturating_mul(scale);
    screen_w.saturating_sub(text_w) / 2
}

fn draw_progress_bar(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, cx: usize, y: usize, w: usize, value: u8) {
    let h = 9usize;
    let x0 = cx.saturating_sub(w / 2);
    let fill = (w.saturating_sub(4) * value as usize) / 255;
    let mut yy = 0usize;
    while yy < h {
        let mut xx = 0usize;
        while xx < w {
            let x = x0 + xx;
            let py = y + yy;
            if x < screen_w && py < screen_h {
                let border = yy == 0 || yy + 1 == h || xx == 0 || xx + 1 == w;
                let color = if border { [0xb8, 0xdc, 0xff] }
                    else if xx >= 2 && xx < 2 + fill { [0x38, 0xaa, 0xff] }
                    else { [0x12, 0x2f, 0x65] };
                put_pixel(fb, stride, format, x, py, color);
            }
            xx += 1;
        }
        yy += 1;
    }
}

fn draw_text_px(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, mut x: usize, y: usize, scale: usize, text: &[u8], rgb: [u8; 3]) {
    let mut i = 0usize;
    while i < text.len() {
        draw_char_px(fb, screen_w, screen_h, stride, format, x, y, scale, text[i], rgb);
        x = x.saturating_add(6 * scale);
        i += 1;
    }
}

fn draw_char_px(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, x0: usize, y0: usize, scale: usize, ch: u8, rgb: [u8; 3]) {
    let glyph = glyph5x7(ch);
    let mut row = 0usize;
    while row < 7 {
        let bits = glyph[row];
        let mut col = 0usize;
        while col < 5 {
            if ((bits >> (4 - col)) & 1) != 0 {
                let mut sy = 0usize;
                while sy < scale {
                    let mut sx = 0usize;
                    while sx < scale {
                        let px = x0 + col * scale + sx;
                        let py = y0 + row * scale + sy;
                        if px < screen_w && py < screen_h { put_pixel(fb, stride, format, px, py, rgb); }
                        sx += 1;
                    }
                    sy += 1;
                }
            }
            col += 1;
        }
        row += 1;
    }
}

fn glyph5x7(ch: u8) -> [u8; 7] {
    match ch {
        b'A' => [0b01110,0b10001,0b10001,0b11111,0b10001,0b10001,0b10001],
        b'B' => [0b11110,0b10001,0b10001,0b11110,0b10001,0b10001,0b11110],
        b'C' => [0b01111,0b10000,0b10000,0b10000,0b10000,0b10000,0b01111],
        b'D' => [0b11110,0b10001,0b10001,0b10001,0b10001,0b10001,0b11110],
        b'E' => [0b11111,0b10000,0b10000,0b11110,0b10000,0b10000,0b11111],
        b'F' => [0b11111,0b10000,0b10000,0b11110,0b10000,0b10000,0b10000],
        b'G' => [0b01111,0b10000,0b10000,0b10011,0b10001,0b10001,0b01111],
        b'H' => [0b10001,0b10001,0b10001,0b11111,0b10001,0b10001,0b10001],
        b'I' => [0b11111,0b00100,0b00100,0b00100,0b00100,0b00100,0b11111],
        b'J' => [0b00111,0b00010,0b00010,0b00010,0b10010,0b10010,0b01100],
        b'K' => [0b10001,0b10010,0b10100,0b11000,0b10100,0b10010,0b10001],
        b'L' => [0b10000,0b10000,0b10000,0b10000,0b10000,0b10000,0b11111],
        b'M' => [0b10001,0b11011,0b10101,0b10101,0b10001,0b10001,0b10001],
        b'N' => [0b10001,0b11001,0b10101,0b10011,0b10001,0b10001,0b10001],
        b'O' => [0b01110,0b10001,0b10001,0b10001,0b10001,0b10001,0b01110],
        b'P' => [0b11110,0b10001,0b10001,0b11110,0b10000,0b10000,0b10000],
        b'Q' => [0b01110,0b10001,0b10001,0b10001,0b10101,0b10010,0b01101],
        b'R' => [0b11110,0b10001,0b10001,0b11110,0b10100,0b10010,0b10001],
        b'S' => [0b01111,0b10000,0b10000,0b01110,0b00001,0b00001,0b11110],
        b'T' => [0b11111,0b00100,0b00100,0b00100,0b00100,0b00100,0b00100],
        b'U' => [0b10001,0b10001,0b10001,0b10001,0b10001,0b10001,0b01110],
        b'V' => [0b10001,0b10001,0b10001,0b10001,0b10001,0b01010,0b00100],
        b'W' => [0b10001,0b10001,0b10001,0b10101,0b10101,0b10101,0b01010],
        b'X' => [0b10001,0b10001,0b01010,0b00100,0b01010,0b10001,0b10001],
        b'Y' => [0b10001,0b10001,0b01010,0b00100,0b00100,0b00100,0b00100],
        b'Z' => [0b11111,0b00001,0b00010,0b00100,0b01000,0b10000,0b11111],
        b'0' => [0b01110,0b10001,0b10011,0b10101,0b11001,0b10001,0b01110],
        b'1' => [0b00100,0b01100,0b00100,0b00100,0b00100,0b00100,0b01110],
        b'2' => [0b01110,0b10001,0b00001,0b00010,0b00100,0b01000,0b11111],
        b'3' => [0b11110,0b00001,0b00001,0b01110,0b00001,0b00001,0b11110],
        b'4' => [0b00010,0b00110,0b01010,0b10010,0b11111,0b00010,0b00010],
        b'5' => [0b11111,0b10000,0b10000,0b11110,0b00001,0b00001,0b11110],
        b'6' => [0b01110,0b10000,0b10000,0b11110,0b10001,0b10001,0b01110],
        b'7' => [0b11111,0b00001,0b00010,0b00100,0b01000,0b01000,0b01000],
        b'8' => [0b01110,0b10001,0b10001,0b01110,0b10001,0b10001,0b01110],
        b'9' => [0b01110,0b10001,0b10001,0b01111,0b00001,0b00001,0b01110],
        b' ' => [0,0,0,0,0,0,0],
        b'-' => [0,0,0,0b11111,0,0,0],
        b'.' => [0,0,0,0,0,0b01100,0b01100],
        b'/' => [0b00001,0b00010,0b00010,0b00100,0b01000,0b01000,0b10000],
        b':' => [0,0b01100,0b01100,0,0b01100,0b01100,0],
        _ => [0b11111,0b10001,0b00010,0b00100,0b00100,0,0b00100],
    }
}


fn put_pixel(fb: &mut [u8], stride: usize, format: PixelFormat, x: usize, y: usize, rgb: [u8; 3]) {
    let i = (y * stride + x) * 4;
    if i + 3 >= fb.len() { return; }
    match format {
        PixelFormat::Rgb => {
            fb[i] = rgb[0];
            fb[i + 1] = rgb[1];
            fb[i + 2] = rgb[2];
            fb[i + 3] = 0;
        }
        PixelFormat::Bgr => {
            fb[i] = rgb[2];
            fb[i + 1] = rgb[1];
            fb[i + 2] = rgb[0];
            fb[i + 3] = 0;
        }
        _ => {}
    }
}

fn draw_logo_mask(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, x0: usize, y0: usize, scale: usize) {
    let mut y = 0usize;
    while y < boot_logo_pixels::LOGO_HEIGHT {
        let mut x = 0usize;
        while x < boot_logo_pixels::LOGO_WIDTH {
            let a = boot_logo_pixels::LOGO_MASK[y * boot_logo_pixels::LOGO_WIDTH + x];
            if a > 0 {
                let g = (0x70u16 + ((a as u16) * 0x8f / 255)) as u8;
                let color = [0x20, g, 0x30];
                let mut sy = 0usize;
                while sy < scale {
                    let mut sx = 0usize;
                    while sx < scale {
                        let px = x0 + x * scale + sx;
                        let py = y0 + y * scale + sy;
                        if px < screen_w && py < screen_h { put_pixel(fb, stride, format, px, py, color); }
                        sx += 1;
                    }
                    sy += 1;
                }
            }
            x += 1;
        }
        y += 1;
    }
}

fn draw_disc(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, cx: isize, cy: isize, r: isize, rgb: [u8; 3]) {
    let mut y = -r;
    while y <= r {
        let mut x = -r;
        while x <= r {
            if x * x + y * y <= r * r {
                let px = cx + x;
                let py = cy + y;
                if px >= 0 && py >= 0 && (px as usize) < screen_w && (py as usize) < screen_h {
                    put_pixel(fb, stride, format, px as usize, py as usize, rgb);
                }
            }
            x += 1;
        }
        y += 1;
    }
}

fn graphical_spinner(fb: &mut [u8], screen_w: usize, screen_h: usize, stride: usize, format: PixelFormat, cx: usize, cy: usize) -> Result<(), Status> {
    // Windows-like orbit spinner: six dots brighten in sequence.
    const POS: [(isize, isize); 6] = [(0, -14), (12, -7), (12, 7), (0, 14), (-12, 7), (-12, -7)];
    let mut frame = 0usize;
    while frame < 36 {
        let mut i = 0usize;
        while i < POS.len() {
            let (dx, dy) = POS[i];
            draw_disc(fb, screen_w, screen_h, stride, format, cx as isize + dx, cy as isize + dy, 4, [0x00, 0x00, 0x00]);
            i += 1;
        }
        let mut i2 = 0usize;
        while i2 < POS.len() {
            let age = (i2 + POS.len() - (frame % POS.len())) % POS.len();
            let v = match age { 0 => 0xff, 1 => 0xc0, 2 => 0x80, 3 => 0x50, _ => 0x28 };
            let (dx, dy) = POS[i2];
            draw_disc(fb, screen_w, screen_h, stride, format, cx as isize + dx, cy as isize + dy, 3, [0x20, v, 0x35]);
            i2 += 1;
        }
        boot::stall(Duration::from_millis(75));
        frame += 1;
    }
    Ok(())
}

fn clear_screen() {
    system::with_stdout(|out| {
        let _ = out.clear();
    });
}

fn print_logo() {
    system::with_stdout(|out| {
        let _ = writeln!(out, "\r");
        for line in boot_logo_ascii::LOGO_LINES {
            let _ = writeln!(out, "{}\r", line);
        }
        let _ = writeln!(out, "\r");
        let _ = writeln!(out, "Schuhlader gestartet.\r");
        let _ = writeln!(out, "KosmOS 9.2.5\r");
        let _ = write!(out, "Starting up...");
    });
}

fn spinner() {
    // Text-mode, Windows-like soft dot spinner: compatible with UEFI stdout.
    let frames = ["   ", ".  ", ".. ", "..."];
    for i in 0..18 {
        system::with_stdout(|out| {
            let _ = write!(out, "{}", frames[i % frames.len()]);
        });
        boot::stall(Duration::from_millis(95));
        system::with_stdout(|out| {
            let _ = write!(out, "\u{8}\u{8}\u{8}");
        });
    }
    system::with_stdout(|out| {
        let _ = writeln!(out, "OK\r");
    });
}

fn show_error(status: Status) {
    system::with_stdout(|out| {
        let _ = out.clear();
        let _ = writeln!(out, "KosmOS Custom UEFI Bootloader error\r");
        let _ = writeln!(out, "Status: {:?}\r", status);
        let _ = writeln!(out, "Could not chainload root file: \\bootloader\r");
        let _ = writeln!(out, "Expected UEFI FAT layout:\r");
        let _ = writeln!(out, "  \\EFI\\BOOT\\BOOTX64.EFI  custom screen\r");
        let _ = writeln!(out, "  \\bootloader             original bootloader-api loader\r");
    });
}
