//! Desktop terminal input editing and bounded output buffering.
//! The shell command dispatcher remains the owner of command execution.
use super::*;

pub(super) fn desktop_window_insert_char(win: &mut DesktopWindow, ch: char) {
    win.shell_scroll = 0;
    let mut tmp = [0u8; 4];
    let bytes = desktop_normalized_ascii(ch, &mut tmp);
    if win.input_len + bytes.len() >= DESKTOP_INPUT_CAP { return; }
    let mut i = win.input_len;
    while i > win.cursor {
        win.input[i + bytes.len() - 1] = win.input[i - 1];
        i -= 1;
    }
    let mut j = 0usize;
    while j < bytes.len() {
        win.input[win.cursor + j] = bytes[j];
        j += 1;
    }
    win.input_len += bytes.len();
    win.cursor += bytes.len();
}

pub(super) fn desktop_window_backspace(win: &mut DesktopWindow) {
    if win.cursor == 0 || win.input_len == 0 { return; }
    let remove_at = crate::text::prev_char_boundary(&win.input[..win.input_len], win.cursor);
    let removed = win.cursor.saturating_sub(remove_at).max(1);
    let mut i = remove_at;
    while i + removed < win.input_len {
        win.input[i] = win.input[i + removed];
        i += 1;
    }
    win.input_len = win.input_len.saturating_sub(removed);
    let mut j = win.input_len;
    while j < win.input.len() { win.input[j] = 0; j += 1; }
    win.cursor = remove_at;
}

pub(super) fn desktop_window_push_line(win: &mut DesktopWindow, text: &str) {
    win.shell_scroll = 0;
    if win.line_count == DESKTOP_SCROLLBACK {
        let mut i = 1usize;
        while i < DESKTOP_SCROLLBACK {
            win.lines[i - 1] = win.lines[i];
            win.line_lens[i - 1] = win.line_lens[i];
            i += 1;
        }
        win.line_count -= 1;
    }
    let idx = win.line_count;
    win.lines[idx].fill(0);
    let mut len = 0usize;
    for ch in text.chars() {
        let mut tmp = [0u8; 4];
        let bytes = desktop_normalized_ascii(ch, &mut tmp);
        let mut bi = 0usize;
        while bi < bytes.len() && len < DESKTOP_LINE_CAP {
            let b = bytes[bi];
            win.lines[idx][len] = b;
            len += 1;
            bi += 1;
        }
        if len >= DESKTOP_LINE_CAP { break; }
    }
    win.line_lens[idx] = len;
    win.line_count += 1;
}

pub(super) fn desktop_window_push_u64(win: &mut DesktopWindow, prefix: &str, mut value: u64, suffix: &str) {
    win.shell_scroll = 0;
    let mut buf = [0u8; DESKTOP_LINE_CAP];
    let mut len = 0usize;
    for ch in prefix.chars() {
        let mut tmp = [0u8; 4];
        let bytes = desktop_normalized_ascii(ch, &mut tmp);
        let mut bi = 0usize;
        while bi < bytes.len() && len < DESKTOP_LINE_CAP {
            buf[len] = bytes[bi];
            len += 1;
            bi += 1;
        }
        if len >= DESKTOP_LINE_CAP { break; }
    }
    let mut digits = [0u8; 20];
    let mut dlen = 0usize;
    if value == 0 {
        digits[0] = b'0';
        dlen = 1;
    } else {
        while value > 0 && dlen < digits.len() {
            digits[dlen] = b'0' + (value % 10) as u8;
            value /= 10;
            dlen += 1;
        }
    }
    while dlen > 0 && len < DESKTOP_LINE_CAP {
        dlen -= 1;
        buf[len] = digits[dlen];
        len += 1;
    }
    for ch in suffix.chars() {
        let mut tmp = [0u8; 4];
        let bytes = desktop_normalized_ascii(ch, &mut tmp);
        let mut bi = 0usize;
        while bi < bytes.len() && len < DESKTOP_LINE_CAP {
            buf[len] = bytes[bi];
            len += 1;
            bi += 1;
        }
        if len >= DESKTOP_LINE_CAP { break; }
    }
    if win.line_count == DESKTOP_SCROLLBACK {
        let mut i = 1usize;
        while i < DESKTOP_SCROLLBACK {
            win.lines[i - 1] = win.lines[i];
            win.line_lens[i - 1] = win.line_lens[i];
            i += 1;
        }
        win.line_count -= 1;
    }
    let idx = win.line_count;
    win.lines[idx].fill(0);
    win.lines[idx][..len].copy_from_slice(&buf[..len]);
    win.line_lens[idx] = len;
    win.line_count += 1;
}
