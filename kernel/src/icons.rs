// KosmOS Icon Set v1.0 - tiny built-in 16x16 pixel icons.
// No heap, no filesystem dependency: icons render straight into the graphics backbuffer.
// Transparent pixels are achieved simply by not drawing them.

use crate::console;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconId {
    Folder, File, TextFile, ImageFile, Settings, Shell, Network,
    Drive, Usb, Hardware, Temperature, Ram, Cpu, Info, Browser, App, Unknown,
}

pub fn icon_for_name(name: &str, is_dir: bool) -> IconId {
    if is_dir { return IconId::Folder; }
    let lower = name.as_bytes();
    if ends_ci(lower, b".txt") || ends_ci(lower, b".log") { IconId::TextFile }
    else if ends_ci(lower, b".png") || ends_ci(lower, b".bmp") || ends_ci(lower, b".jpg") || ends_ci(lower, b".jpeg") { IconId::ImageFile }
    else if ends_ci(lower, b".run") || ends_ci(lower, b".xc") || ends_ci(lower, b".krnl") { IconId::App }
    else { IconId::File }
}

fn ends_ci(s: &[u8], suffix: &[u8]) -> bool {
    if s.len() < suffix.len() { return false; }
    let start = s.len() - suffix.len();
    let mut i = 0usize;
    while i < suffix.len() {
        if s[start+i].to_ascii_lowercase() != suffix[i].to_ascii_lowercase() { return false; }
        i += 1;
    }
    true
}

#[inline]
fn rect(x: usize, y: usize, w: usize, h: usize, c: (u8,u8,u8)) {
    console::gfx_fill_rect_rgb(x,y,w,h,c.0,c.1,c.2);
}
#[inline]
fn frame(x: usize, y: usize, w: usize, h: usize, c: (u8,u8,u8)) {
    console::gfx_frame_rect_rgb(x,y,w,h,1,c.0,c.1,c.2);
}

/// Draw one 16x16 icon aligned to a text cell. Coordinates are text cells.
pub fn draw_icon_cell(id: IconId, cell_x: usize, cell_y: usize) {
    if console::pixel_dimensions().is_none() { return; }
    draw_icon_px(id, cell_x.saturating_mul(8), cell_y.saturating_mul(16));
}

pub fn draw_icon_px(id: IconId, x: usize, y: usize) {
    match id {
        IconId::Folder => {
            rect(x+1,y+4,14,10,(244,181,35)); rect(x+2,y+2,7,4,(255,205,66));
            rect(x+2,y+5,12,8,(255,202,54)); frame(x+1,y+4,14,10,(166,105,11));
            rect(x+3,y+6,10,1,(255,231,135));
        }
        IconId::File | IconId::Unknown => {
            rect(x+3,y+1,10,14,(248,250,252)); frame(x+3,y+1,10,14,(91,106,126));
            rect(x+9,y+1,4,4,(211,221,232)); rect(x+5,y+11,6,1,(172,187,205));
        }
        IconId::TextFile => {
            rect(x+3,y+1,10,14,(248,250,252)); frame(x+3,y+1,10,14,(91,106,126));
            rect(x+5,y+5,6,1,(104,130,163)); rect(x+5,y+8,6,1,(104,130,163)); rect(x+5,y+11,5,1,(104,130,163));
        }
        IconId::ImageFile => {
            rect(x+2,y+2,12,12,(232,246,255)); frame(x+2,y+2,12,12,(65,111,150));
            rect(x+4,y+10,8,2,(48,154,73)); rect(x+6,y+8,6,4,(74,181,89)); rect(x+10,y+4,2,2,(255,190,46));
        }
        IconId::Settings => {
            rect(x+6,y+1,4,14,(167,180,196)); rect(x+1,y+6,14,4,(167,180,196));
            rect(x+3,y+3,10,10,(198,208,220)); frame(x+3,y+3,10,10,(83,98,115));
            rect(x+6,y+6,4,4,(38,55,72));
        }
        IconId::Shell => {
            rect(x+1,y+2,14,12,(20,24,29)); frame(x+1,y+2,14,12,(142,157,172));
            rect(x+4,y+5,1,1,(240,245,248)); rect(x+5,y+6,1,1,(240,245,248)); rect(x+4,y+7,1,1,(240,245,248));
            rect(x+7,y+9,4,1,(240,245,248));
        }
        IconId::Network => {
            rect(x+7,y+2,2,12,(48,126,230)); rect(x+3,y+5,10,2,(55,143,239)); rect(x+1,y+8,14,2,(63,163,246));
            rect(x+6,y+12,4,3,(40,113,214));
        }
        IconId::Drive => { rect(x+2,y+6,12,7,(190,199,207)); frame(x+2,y+6,12,7,(74,83,92)); rect(x+4,y+10,6,1,(91,101,111)); rect(x+12,y+10,1,1,(33,184,88)); }
        IconId::Usb => { rect(x+7,y+2,2,11,(154,164,175)); rect(x+5,y+8,6,2,(154,164,175)); rect(x+11,y+6,2,4,(154,164,175)); rect(x+6,y+1,4,3,(103,113,124)); }
        IconId::Hardware => { rect(x+3,y+3,10,10,(120,130,142)); frame(x+3,y+3,10,10,(50,58,66)); rect(x+6,y+6,4,4,(65,73,82)); }
        IconId::Temperature => { rect(x+7,y+2,3,9,(234,44,52)); rect(x+5,y+10,7,5,(234,44,52)); rect(x+8,y+1,1,10,(255,220,220)); }
        IconId::Ram => { rect(x+2,y+5,12,7,(51,173,75)); frame(x+2,y+5,12,7,(24,99,39)); rect(x+4,y+7,2,3,(43,53,55)); rect(x+8,y+7,2,3,(43,53,55)); }
        IconId::Cpu => { rect(x+3,y+3,10,10,(167,169,166)); frame(x+3,y+3,10,10,(79,76,68)); rect(x+6,y+6,4,4,(113,116,113)); }
        IconId::Info => { rect(x+3,y+2,10,12,(48,111,228)); rect(x+7,y+5,2,2,(255,255,255)); rect(x+7,y+8,2,5,(255,255,255)); }
        IconId::Browser => {
            // Small globe: distinct from the generic network-signal icon.
            rect(x+3,y+3,10,10,(78,163,235)); frame(x+2,y+2,12,12,(28,92,166));
            rect(x+7,y+3,2,10,(225,246,255)); rect(x+3,y+7,10,2,(225,246,255));
            rect(x+4,y+4,2,2,(62,181,92)); rect(x+10,y+9,2,2,(62,181,92));
        }
        IconId::App => { rect(x+2,y+2,12,12,(83,137,226)); frame(x+2,y+2,12,12,(37,76,146)); rect(x+5,y+5,6,6,(239,246,255)); }
    }
}
