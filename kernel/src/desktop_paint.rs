fn render_desktop() {
    fluent_render_full();
}

fn render_desktop_window_only(idx: usize) {
    fluent_redraw_window(idx);
}

fn desktop_mark_text_input_dirty(shell:&mut Shell, idx:usize) {
    if idx>=shell.desktop.windows.len(){return;}
    let w=&shell.desktop.windows[idx];
    if !w.open || w.minimized {return;}
    // Text edits do not require the entire ColorWave scene and window shadow.
    // The terminal prompt uses the last printable row, the browser URL is top+2.
    match w.kind {
        DesktopWindowKind::Shell => {
            let row=w.y.saturating_add(w.h).saturating_sub(2);
            crate::fluent::invalidate(crate::fluent::Rect::new(
                w.x.saturating_add(1).saturating_mul(8),row.saturating_mul(16),
                w.w.saturating_sub(2).saturating_mul(8),16));
        },
        DesktopWindowKind::Browser => {
            crate::fluent::invalidate(crate::fluent::Rect::new(
                w.x.saturating_add(1).saturating_mul(8),w.y.saturating_add(5).saturating_mul(16),
                w.w.saturating_sub(2).saturating_mul(8),16));
        },
        _ => desktop_mark_window_dirty(shell,idx),
    }
}

fn desktop_mark_editor_text_dirty(shell:&mut Shell,idx:usize) {
    if idx>=shell.desktop.windows.len(){return;}
    let w=&shell.desktop.windows[idx];
    if !w.open || w.minimized || w.kind!=DesktopWindowKind::Editor {return;}
    let mut need_window_fallback=false;
    // Insertion/deletion in the middle may shift every following line;
    // render the body in that case. Appending near EOF is the common typing
    // path and only affects the caret line (plus a potential wrapping line).
    if w.editor_cursor<w.editor_len || w.editor_select_active || w.editor_view_line>0 {
        crate::fluent::invalidate(crate::fluent::Rect::new(
            w.x.saturating_add(1).saturating_mul(8),
            desktop_editor_content_top(w).saturating_mul(16),
            w.w.saturating_sub(2).saturating_mul(8),
            w.h.saturating_sub(9).saturating_mul(16)));
    } else {
        let width=w.w.saturating_sub(2).max(1);
        let mut row=0usize;let mut col=0usize;let mut i=0usize;
        while i<w.editor_cursor.min(w.editor_len) {
            let Some(ch)=edt_decode(w,i) else{break;};
            if ch.ch=='\n'{row+=1;col=0;}else {if col>=width{row+=1;col=0;}col+=1;}
            i+=ch.byte_len;
        }
        if col>=width{row+=1;}
        if row>=w.editor_view_line {
            let yy=desktop_editor_content_top(w).saturating_add(row-w.editor_view_line).saturating_mul(16);
            crate::fluent::invalidate(crate::fluent::Rect::new(
                w.x.saturating_add(1).saturating_mul(8), yy.saturating_sub(16),
                w.w.saturating_sub(2).saturating_mul(8),48));
        } else {need_window_fallback=true;}
    }
    // EDT status footer includes cursor position, length and unsaved marker.
    crate::fluent::invalidate(crate::fluent::Rect::new(
        w.x.saturating_mul(8),w.y.saturating_add(w.h).saturating_sub(2).saturating_mul(16),
        w.w.saturating_mul(8),32));
    if need_window_fallback {desktop_mark_window_dirty(shell,idx);}
}

fn render_desktop_shell_prompt_line_only(idx: usize) {
    let mut shell=SHELL.lock();desktop_mark_text_input_dirty(&mut shell,idx);
}

fn render_desktop_editor_toolbar_line_only(idx: usize) {
    fluent_redraw_window(idx);
}

fn render_desktop_settings_live_rows_only(idx: usize) {
    fluent_redraw_settings_live(idx);
}

fn render_desktop_editor_current_line_only(idx: usize) {
    let mut shell=SHELL.lock();desktop_mark_editor_text_dirty(&mut shell,idx);
}

fn render_desktop_tetris_windows_only() {
    fluent_invalidate_workspace();
}

fn gui_clear_text_rect(x: usize, y: usize, w: usize, h: usize) {
    console::clear_cells_region(x, y, w, h);
}


fn wallpaper_accent_enabled() -> bool {
    DESKTOP_WALLPAPER_ACCENT.load(Ordering::SeqCst)
}


// Existing call sites switched to gfx_round_rect_rgb, which blends true
// rounded corners with the wallpaper. No destructive corner-erasure pass.



fn gui_draw_button(x: usize, y: usize, w: usize, label: &str) {
    if w == 0 { return; }
    // Width is *exactly* the caller's hitbox: expanding painted button width
    // without expanding the click rect broke the taskbar and titlebar controls.
    let black = DESKTOP_BLACK_GUI.load(Ordering::SeqCst);
    let hovered = console::mouse_cell()
        .map(|(mx,my)| my == y
                     && mx>=x && mx<x.saturating_add(w))
        .unwrap_or(false);
    console::clear_cells_region(x,y,w,1);
    let px=x.saturating_mul(8);
    let py=y.saturating_mul(16);
    let pw=w.saturating_mul(8);
    let taskbar_button=console::dimensions().map(|(_,rows)| y==desktop_taskbar_y(rows)).unwrap_or(false);
    let (button_y,button_h,text_y)=if taskbar_button {
        (py.saturating_sub(10),22usize,py.saturating_sub(4))
    } else {
        (py,16usize,py)
    };
    if black {
        let fill=if hovered { [49,75,112] } else { [30,43,68] };
        let border=if hovered { [122,180,238] } else { [66,94,139] };
        console::gfx_round_rect_rgb(px,button_y,pw,button_h,8,fill,Some(border));
    } else {
        let fill=if hovered { [229,241,255] } else { [246,249,254] };
        let border=if hovered { [119,173,231] } else { [211,220,233] };
        console::gfx_round_rect_rgb(px,button_y,pw,button_h,8,fill,Some(border));
    }
    // All labels use real variable-width glyphs in a bounded 16px atlas.
    // Center *inside* the logical button width and leave a 4px safety margin.
    let text_width=console::gfx_proportional_text_width(label);
    let available=pw.saturating_sub(8);
    let offset=available.saturating_sub(text_width.min(available))/2;
    let label_x=px.saturating_add(4).saturating_add(offset);
    let [r,g,b]=if black { [239,244,253] } else { [33,46,66] };
    console::gfx_draw_proportional_text_rgb_clipped(label_x,text_y,px.saturating_add(pw).saturating_sub(4),label,r,g,b);
}



/// One layout calculator for hover and clicks. A taskbar control owns its
/// whole button: crossing individual glyph cells cannot change its hover key.





fn render_desktop_files_only() {
    fluent_invalidate_workspace();
}


fn render_desktop_dirty() {
    fluent_render_dirty();
}


fn draw_window(
    win: &DesktopWindow,
    active: bool,
    cols: usize,
    rows: usize,
    cwd: &str,
    tetris: &TetrisState,
    selected_entry: usize,
    perms_inf: bool,
) {
    let x = win.x;
    let y = win.y;
    let w = win.w;
    let h = win.h;
    if w < 12 || h < 5 || x >= cols || y >= rows { return; }
    let max_x = (x + w - 1).min(cols - 1);
    let max_y = (y + h - 1).min(rows - 1);
    let px = x.saturating_mul(8);
    let py = y.saturating_mul(16);
    let pw = (max_x.saturating_sub(x).saturating_add(1)).saturating_mul(8);
    let ph = (max_y.saturating_sub(y).saturating_add(1)).saturating_mul(16);
    gui_clear_text_rect(x, y, max_x.saturating_sub(x).saturating_add(1), max_y.saturating_sub(y).saturating_add(1));
    fluent_draw_window_chrome(win,active);
    console::with_clip_pixels(px+8,py+32,pw.saturating_sub(16),ph.saturating_sub(40),|| {
    match win.kind {
        DesktopWindowKind::Shell => {
            let _=console::set_font_style_no_redraw("terminal");
            render_window_terminal(win,x+1,y+3,max_x.saturating_sub(1),max_y.saturating_sub(1),cwd,active);
            apply_desktop_font();
        },
        DesktopWindowKind::XcGame => render_window_terminal_no_prompt(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1)),
        DesktopWindowKind::Tetris => render_window_tetris(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1), tetris),
        DesktopWindowKind::Editor => render_window_editor(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1), active),
        DesktopWindowKind::FilePicker => {
            let picker_cwd = core::str::from_utf8(&win.editor_path[..win.editor_path_len]).unwrap_or(cwd);
            render_window_file_picker(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1), picker_cwd, selected_entry)
        },
        DesktopWindowKind::Settings => render_window_settings(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1), perms_inf),
        DesktopWindowKind::Info => {if win.ui_page==12{fluent_draw_more_apps(win);}else if win.ui_page==13{crate::wallpaper_store::draw(crate::fluent::Rect::new(px+8,py+36,pw.saturating_sub(16),ph.saturating_sub(48)));}else if win.ui_page==14{crate::connect_four::draw(crate::fluent::Rect::new(px+8,py+36,pw.saturating_sub(16),ph.saturating_sub(48)));}else if matches!(win.ui_page,11|15|16){crate::file_apps::draw(crate::fluent::Rect::new(px+8,py+36,pw.saturating_sub(16),ph.saturating_sub(48)),win.ui_page==16);}else if win.ui_page==10{crate::tic_tac_toe::draw(crate::fluent::Rect::new(px+8,py+36,pw.saturating_sub(16),ph.saturating_sub(48)));}else if win.ui_page==9{yoshu_draw(win);}else if win.ui_page==8{fluent_draw_performance(win);}else{render_window_info(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1));crate::fluent::button(credits_rect(win),"Credits",false);}},
        DesktopWindowKind::Browser => render_window_browser(win, x + 1, y + 3, max_x.saturating_sub(1), max_y.saturating_sub(1), active),
    }
    });
}

fn render_window_terminal(
    win: &DesktopWindow,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
    cwd: &str,
    active: bool,
) {
    if right <= left || bottom <= top { return; }
    gui_clear_text_rect(left, top, right.saturating_sub(left).saturating_add(1), bottom.saturating_sub(top).saturating_add(1));

    let width = right.saturating_sub(left).saturating_add(1);
    if width == 0 { return; }
    let prompt_row = bottom;
    let mut out_row = prompt_row.saturating_sub(1);
    let mut used_any = false;
    let mut skip_rows = win.shell_scroll;
    let mut src_i = win.line_count;
    while src_i > 0 && out_row >= top {
        src_i -= 1;
        let len = win.line_lens[src_i];
        if len == 0 {
            if skip_rows > 0 {
                skip_rows -= 1;
            } else {
                if out_row == 0 { break; }
                out_row -= 1;
                used_any = true;
            }
            continue;
        }
        let mut end = len;
        while end > 0 && out_row >= top {
            let start = end.saturating_sub(width);
            if skip_rows > 0 {
                skip_rows -= 1;
            } else {
                draw_bytes_at(left, out_row, &win.lines[src_i][start..], end - start);
                if out_row == top { break; }
                out_row -= 1;
                used_any = true;
            }
            end = start;
        }
        if out_row == top && used_any { break; }
    }
    if win.shell_scroll > 0 && left <= right {
        draw_text_limited(right.saturating_sub(8), top, right, "[scroll]");
    }

    let mut col = left;
    if width < 18 {
        col = draw_text_limited(col, prompt_row, right, "> ");
    } else {
        col = draw_text_limited(col, prompt_row, right, cwd);
        col = draw_text_limited(col, prompt_row, right, "> ");
    }
    let cursor_visual = win.cursor.min(win.input_len);
    col = draw_utf8_bytes_with_cursor(col, prompt_row, right, &win.input, win.input_len, cursor_visual, active);
}

fn render_window_terminal_no_prompt(
    win: &DesktopWindow,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
) {
    if right <= left || bottom <= top { return; }
    gui_clear_text_rect(left, top, right.saturating_sub(left).saturating_add(1), bottom.saturating_sub(top).saturating_add(1));

    let width = right.saturating_sub(left).saturating_add(1);
    if width == 0 { return; }
    let mut out_row = bottom;
    let mut used_any = false;
    let mut skip_rows = win.shell_scroll;
    let mut src_i = win.line_count;
    while src_i > 0 && out_row >= top {
        src_i -= 1;
        let len = win.line_lens[src_i];
        if len == 0 {
            if skip_rows > 0 {
                skip_rows -= 1;
            } else {
                if out_row == 0 { break; }
                out_row -= 1;
                used_any = true;
            }
            continue;
        }
        let mut end = len;
        while end > 0 && out_row >= top {
            let start = end.saturating_sub(width);
            if skip_rows > 0 {
                skip_rows -= 1;
            } else {
                draw_bytes_at(left, out_row, &win.lines[src_i][start..], end - start);
                if out_row == top { break; }
                out_row -= 1;
                used_any = true;
            }
            end = start;
        }
        if out_row == top && used_any { break; }
    }
    if win.shell_scroll > 0 && left <= right {
        draw_text_limited(right.saturating_sub(8), top, right, "[scroll]");
    }
}

fn draw_bytes_at(x: usize, y: usize, bytes: &[u8], len: usize) {
    draw_utf8_bytes_at(x, y, usize::MAX, bytes, len);
}

fn draw_utf8_bytes_at(mut x: usize, y: usize, right: usize, bytes: &[u8], len: usize) -> usize {
    let limit = len.min(bytes.len());
    let mut pos = 0usize;
    while pos < limit && x <= right {
        if let Some(decoded) = crate::text::decode_next(&bytes[..limit], pos) {
            console::set_cell(x, y, Some(decoded.ch));
            pos = pos.saturating_add(decoded.byte_len);
        } else {
            console::set_cell(x, y, Some('?'));
            pos += 1;
        }
        x += 1;
    }
    x
}

fn gui_draw_text_caret(x: usize, y: usize) {
    if console::pixel_dimensions().is_some() {
        let px = x.saturating_mul(8).saturating_add(1);
        let py = y.saturating_mul(16).saturating_add(2);
        // restore the lighter pre-NoRecEnv caret behavior.
        // It stays an overlay, so it does not shift or type a real character.
        let (r, g, b) = if DESKTOP_BLACK_GUI.load(Ordering::SeqCst) { (180, 225, 255) } else { (0, 70, 140) };
        console::gfx_fill_rect_rgb(px, py, 2, 12, r, g, b);
    } else {
        // Text-only fallback from the stable pre-NoRecEnv cursor path.
        console::set_cell(x, y, Some('|'));
    }
}

fn draw_utf8_bytes_with_cursor(mut x: usize, y: usize, right: usize, bytes: &[u8], len: usize, cursor_byte: usize, active: bool) -> usize {
    let limit = len.min(bytes.len());
    let mut pos = 0usize;
    let mut caret_x = x;
    let mut caret_set = false;
    while pos < limit && x <= right {
        if active && pos == cursor_byte {
            caret_x = x;
            caret_set = true;
        }
        if let Some(decoded) = crate::text::decode_next(&bytes[..limit], pos) {
            console::set_cell(x, y, Some(decoded.ch));
            pos = pos.saturating_add(decoded.byte_len);
        } else {
            console::set_cell(x, y, Some('?'));
            pos += 1;
        }
        x += 1;
    }
    if active {
        if !caret_set {
            caret_x = x.min(right);
        }
        if caret_x <= right {
            gui_draw_text_caret(caret_x, y);
        }
    }
    x
}

fn draw_ui_label_limited(x: usize, y: usize, right: usize, text: &str) {
    if right<x { return; }
    let dark=DESKTOP_BLACK_GUI.load(Ordering::SeqCst);
    let (r,g,b)=if dark { (231,239,251) } else { (38,49,69) };
    console::gfx_draw_proportional_text_rgb_clipped(
        x.saturating_mul(8), y.saturating_mul(16),
        right.saturating_add(1).saturating_mul(8), text,r,g,b);
}

fn draw_text_limited(mut x: usize, y: usize, right: usize, text: &str) -> usize {
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    if y >= rows || x >= cols { return x; }
    let right = right.min(cols.saturating_sub(1));
    for ch in text.chars() {
        if x > right || x >= cols { return x; }
        console::set_cell(x, y, Some(ch));
        x += 1;
    }
    x
}


fn draw_box(x: usize, y: usize, w: usize, h: usize) {
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    if w < 2 || h < 2 || x >= cols || y >= rows { return; }
    gui_clear_text_rect(x, y, w, h);
    if console::pixel_dimensions().is_some() {
        if DESKTOP_BLACK_GUI.load(Ordering::SeqCst) {
            console::gfx_fill_rect_rgb(x.saturating_mul(8), y.saturating_mul(16), w.saturating_mul(8), h.saturating_mul(16), 18, 27, 40);
            console::gfx_frame_rect_rgb(x.saturating_mul(8), y.saturating_mul(16), w.saturating_mul(8), h.saturating_mul(16), 1, 78, 140, 215);
        } else {
            console::gfx_fill_rect_rgb(x.saturating_mul(8), y.saturating_mul(16), w.saturating_mul(8), h.saturating_mul(16), 235, 246, 252);
            console::gfx_frame_rect_rgb(x.saturating_mul(8), y.saturating_mul(16), w.saturating_mul(8), h.saturating_mul(16), 1, 105, 170, 225);
        }
    }
}


fn desktop_mark_dirty(flags: usize) {
    DESKTOP_DIRTY_FLAGS.fetch_or(flags, Ordering::SeqCst);
    if (flags & DESKTOP_DIRTY_FULL) != 0 {
        DESKTOP_FULL_REDRAW_REQUESTED.store(true, Ordering::SeqCst);
    }
}

fn desktop_take_dirty() -> usize {
    let mut flags = DESKTOP_DIRTY_FLAGS.swap(DESKTOP_DIRTY_NONE, Ordering::SeqCst);
    if DESKTOP_FULL_REDRAW_REQUESTED.swap(false, Ordering::SeqCst) {
        flags |= DESKTOP_DIRTY_FULL;
    }
    flags
}

fn desktop_mark_dirty_line(row: usize) {
    DESKTOP_DIRTY_LINE_ROW.store(row, Ordering::SeqCst);
    DESKTOP_DIRTY_FLAGS.fetch_or(DESKTOP_DIRTY_LINE, Ordering::SeqCst);
}

fn desktop_take_dirty_line() -> Option<usize> {
    let row = DESKTOP_DIRTY_LINE_ROW.swap(usize::MAX, Ordering::SeqCst);
    if row == usize::MAX { None } else { Some(row) }
}

fn desktop_clear_dirty_rects(shell: &mut Shell) {
    shell.desktop.dirty_rect_active = false;
    shell.desktop.dirty_x = 0;
    shell.desktop.dirty_y = 0;
    shell.desktop.dirty_w = 0;
    shell.desktop.dirty_h = 0;
    shell.desktop.dirty2_active = false;
    shell.desktop.dirty2_x = 0;
    shell.desktop.dirty2_y = 0;
    shell.desktop.dirty2_w = 0;
    shell.desktop.dirty2_h = 0;
    shell.desktop.dirty3_active = false;
    shell.desktop.dirty3_x = 0;
    shell.desktop.dirty3_y = 0;
    shell.desktop.dirty3_w = 0;
    shell.desktop.dirty3_h = 0;
    shell.desktop.dirty4_active = false;
    shell.desktop.dirty4_x = 0;
    shell.desktop.dirty4_y = 0;
    shell.desktop.dirty4_w = 0;
    shell.desktop.dirty4_h = 0;
}

fn desktop_has_dirty_rect(shell: &Shell) -> bool {
    shell.desktop.dirty_rect_active || shell.desktop.dirty2_active || shell.desktop.dirty3_active || shell.desktop.dirty4_active
}

fn desktop_rect_union(a_x: usize, a_y: usize, a_w: usize, a_h: usize, b_x: usize, b_y: usize, b_w: usize, b_h: usize) -> (usize, usize, usize, usize) {
    let x1 = a_x.min(b_x);
    let y1 = a_y.min(b_y);
    let x2 = a_x.saturating_add(a_w).max(b_x.saturating_add(b_w));
    let y2 = a_y.saturating_add(a_h).max(b_y.saturating_add(b_h));
    (x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
}


fn desktop_rect_area(w: usize, h: usize) -> usize { w.saturating_mul(h) }

fn desktop_mark_window_dirty(shell: &mut Shell, idx: usize) {
    if idx >= shell.desktop.windows.len() { return; }
    let w = shell.desktop.windows[idx];
    if !w.open { return; }
    desktop_mark_dirty_rect(shell, w.x.saturating_sub(2), w.y.saturating_sub(2), w.w.saturating_add(6), w.h.saturating_add(6));
}

fn desktop_rect_union_growth(ax: usize, ay: usize, aw: usize, ah: usize, bx: usize, by: usize, bw: usize, bh: usize) -> usize {
    let (_, _, uw, uh) = desktop_rect_union(ax, ay, aw, ah, bx, by, bw, bh);
    desktop_rect_area(uw, uh).saturating_sub(desktop_rect_area(aw, ah))
}

fn desktop_mark_dirty_rect(shell: &mut Shell, x: usize, y: usize, w: usize, h: usize) {
    if w == 0 || h == 0 { return; }
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let x = x.min(cols);
    let y = y.min(rows);
    let w = w.min(cols.saturating_sub(x));
    let h = h.min(rows.saturating_sub(y));
    if w == 0 || h == 0 { return; }

    // // Do not choose between "missing repaint" and "huge repaint". Keep up to four
    // independent rectangles (old hover, new hover, old window, new window/taskbar).
    // Only after those are full do we merge into the rectangle with the smallest
    // area growth. This preserves required updates without turning hover into a
    // vertical stripe or a full redraw.
    if !shell.desktop.dirty_rect_active {
        shell.desktop.dirty_rect_active = true;
        shell.desktop.dirty_x = x;
        shell.desktop.dirty_y = y;
        shell.desktop.dirty_w = w;
        shell.desktop.dirty_h = h;
    } else if !shell.desktop.dirty2_active {
        shell.desktop.dirty2_active = true;
        shell.desktop.dirty2_x = x;
        shell.desktop.dirty2_y = y;
        shell.desktop.dirty2_w = w;
        shell.desktop.dirty2_h = h;
    } else if !shell.desktop.dirty3_active {
        shell.desktop.dirty3_active = true;
        shell.desktop.dirty3_x = x;
        shell.desktop.dirty3_y = y;
        shell.desktop.dirty3_w = w;
        shell.desktop.dirty3_h = h;
    } else if !shell.desktop.dirty4_active {
        shell.desktop.dirty4_active = true;
        shell.desktop.dirty4_x = x;
        shell.desktop.dirty4_y = y;
        shell.desktop.dirty4_w = w;
        shell.desktop.dirty4_h = h;
    } else {
        let g1 = desktop_rect_union_growth(shell.desktop.dirty_x, shell.desktop.dirty_y, shell.desktop.dirty_w, shell.desktop.dirty_h, x, y, w, h);
        let g2 = desktop_rect_union_growth(shell.desktop.dirty2_x, shell.desktop.dirty2_y, shell.desktop.dirty2_w, shell.desktop.dirty2_h, x, y, w, h);
        let g3 = desktop_rect_union_growth(shell.desktop.dirty3_x, shell.desktop.dirty3_y, shell.desktop.dirty3_w, shell.desktop.dirty3_h, x, y, w, h);
        let g4 = desktop_rect_union_growth(shell.desktop.dirty4_x, shell.desktop.dirty4_y, shell.desktop.dirty4_w, shell.desktop.dirty4_h, x, y, w, h);
        if g1 <= g2 && g1 <= g3 && g1 <= g4 {
            let (nx, ny, nw, nh) = desktop_rect_union(shell.desktop.dirty_x, shell.desktop.dirty_y, shell.desktop.dirty_w, shell.desktop.dirty_h, x, y, w, h);
            shell.desktop.dirty_x = nx; shell.desktop.dirty_y = ny; shell.desktop.dirty_w = nw.min(cols.saturating_sub(nx)); shell.desktop.dirty_h = nh.min(rows.saturating_sub(ny));
        } else if g2 <= g3 && g2 <= g4 {
            let (nx, ny, nw, nh) = desktop_rect_union(shell.desktop.dirty2_x, shell.desktop.dirty2_y, shell.desktop.dirty2_w, shell.desktop.dirty2_h, x, y, w, h);
            shell.desktop.dirty2_x = nx; shell.desktop.dirty2_y = ny; shell.desktop.dirty2_w = nw.min(cols.saturating_sub(nx)); shell.desktop.dirty2_h = nh.min(rows.saturating_sub(ny));
        } else if g3 <= g4 {
            let (nx, ny, nw, nh) = desktop_rect_union(shell.desktop.dirty3_x, shell.desktop.dirty3_y, shell.desktop.dirty3_w, shell.desktop.dirty3_h, x, y, w, h);
            shell.desktop.dirty3_x = nx; shell.desktop.dirty3_y = ny; shell.desktop.dirty3_w = nw.min(cols.saturating_sub(nx)); shell.desktop.dirty3_h = nh.min(rows.saturating_sub(ny));
        } else {
            let (nx, ny, nw, nh) = desktop_rect_union(shell.desktop.dirty4_x, shell.desktop.dirty4_y, shell.desktop.dirty4_w, shell.desktop.dirty4_h, x, y, w, h);
            shell.desktop.dirty4_x = nx; shell.desktop.dirty4_y = ny; shell.desktop.dirty4_w = nw.min(cols.saturating_sub(nx)); shell.desktop.dirty4_h = nh.min(rows.saturating_sub(ny));
        }
    }
    // Rectangular damage is handled independently of broad
    // WINDOWS bit as a wake-up flag.  If another path consumed/cleared the rect
    // first, the remaining WINDOWS bit could repaint the active window on the
    // next mouse packet.  Keeping RECT damage separate makes hover/cursor motion
    // strictly local and prevents self-redrawing windows.
    desktop_mark_dirty(DESKTOP_DIRTY_RECTS);
}

fn desktop_normalized_ascii<'a>(ch: char, tmp: &'a mut [u8; 4]) -> &'a [u8] {
    // KosmOS v7: keep real UTF-8 for German characters and render them with the Modern Sans atlas.
    let mapped = match ch {
        'ä' | 'ö' | 'ü' | 'ß' | 'Ä' | 'Ö' | 'Ü' | '€' | '´' | '²' | '³' => ch,
        '–' | '—' => '-',
        '„' | '“' | '”' => '"',
        '‚' | '‘' | '’' => '\'',
        _ if ch.is_ascii() => ch,
        _ => '?',
    };
    mapped.encode_utf8(tmp).as_bytes()
}


fn desktop_apply_text_colors() {
    console::set_text_transparent(true);
    let palette=crate::fluent::palette();
    console::set_text_rgb_no_redraw(palette.text, palette.surface);
}

fn apply_desktop_font() {
    // FluentWave 5.0: Modern Sans is desktop-only. Setup/login/shell use the
    // dedicated fixed-width Terminal Mono atlas.
    let _ = console::set_font_style_no_redraw("sans");
}

fn apply_terminal_font() {
    let _ = console::set_font_style_no_redraw("terminal");
}

fn enter_desktop_mode(shell: &mut Shell) {
    fluent_load_preferences();
    console::set_text_transparent(true);
    shell.mode = ShellMode::Desktop;
    crate::snddrv::play(crate::snddrv::Sound::Desktop);
    fluent_begin_startup();
    shell.mouse_left_prev = false;
    shell.desktop.dragging = None;
    shell.desktop.resizing = None;
    shell.desktop.dragging_entry = None;
    apply_desktop_font();
}



fn desktop_file_area_right(cols: usize) -> usize {
    // Three normal desktop file columns plus a little padding. This keeps icons
    // and filenames from drifting into the logo/empty fullscreen area.
    let natural = 2usize
        .saturating_add(DESKTOP_FILE_COL_WIDTH.saturating_mul(3))
        .saturating_add(DESKTOP_FILE_HIT_WIDTH)
        .saturating_add(3);
    cols.saturating_sub(1).min(natural)
}

fn desktop_file_area_bottom(rows: usize) -> usize {
    desktop_taskbar_y(rows).saturating_sub(1)
}

fn desktop_files_visible_limit(rows: usize) -> usize {
    let bottom = desktop_file_area_bottom(rows);
    if bottom <= 12 { return 3; }
    let visible_rows = bottom.saturating_sub(12) / 3 + 1;
    visible_rows.saturating_mul(3).min(DESKTOP_FILE_ROWS).max(3)
}

fn desktop_refresh_file_count(shell: &mut Shell) {
    let cwd = cwd_str(shell);
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
    if let Ok(count) = storage::list_dir(cwd, &mut entries) {
        shell.desktop.file_list_len = count.min(EXPLORER_MAX_ENTRIES).min(desktop_files_visible_limit(console::dimensions().unwrap_or((80, 25)).1));
        if shell.desktop.file_list_len == 0 { shell.desktop.selected_entry = 0; }
        else if shell.desktop.selected_entry >= shell.desktop.file_list_len { shell.desktop.selected_entry = shell.desktop.file_list_len - 1; }
    }
}

fn desktop_mark_fs_view_changed(shell: &mut Shell) {
    // path changes are not optional redraws.
    // Redraw the full file viewer strip, including cwd line, [..] Back row, icon grid
    // and open windows above it, avoiding stale SYSTEM/autostart/cache entries
    // after opening a folder or going back.
    shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
    shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
    shell.desktop.selected_entry = 0;
    desktop_refresh_file_count(shell);
    desktop_mark_dirty(DESKTOP_DIRTY_FILES);
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let taskbar_y = desktop_taskbar_y(rows);
    let file_w = desktop_file_area_right(cols).saturating_add(2).min(cols);
    desktop_mark_dirty_rect(shell, 0, 8, file_w, taskbar_y.saturating_sub(8));
}


fn desktop_entry_hit_except(shell: &Shell, mx: usize, my: usize, skip: usize) -> Option<usize> {
    let cwd = cwd_str(shell);
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
    let count = storage::list_dir(cwd, &mut entries).ok()?;
    let (cols2, rows2) = console::dimensions().unwrap_or((80, 25));
    let right2 = desktop_file_area_right(cols2);
    let bottom2 = desktop_file_area_bottom(rows2);
    let visible = desktop_files_visible_limit(rows2);
    let mut i = 0usize;
    while i < count && i < EXPLORER_MAX_ENTRIES && i < visible {
        if i != skip && entries[i].is_dir {
            let mut ix = shell.desktop.file_icon_x[i];
            let mut iy = shell.desktop.file_icon_y[i];
            if ix == 0 && iy == 0 {
                let col = i % 3;
                let row = i / 3;
                ix = 2 + col * DESKTOP_FILE_COL_WIDTH;
                iy = 12 + row * 3;
            }
            if ix > right2 { ix = right2.saturating_sub(DESKTOP_FILE_HIT_WIDTH); }
            // IMPORTANT: use the folder's real icon/label rectangle only.
            // DESKTOP_FILE_HIT_WIDTH is 25 and columns are 26 cells apart; the old
            // +/-2 padding made neighbouring drop targets overlap. The first folder
            // in directory order (often SYSTEM) could therefore win a drop that was
            // never aimed at it. Exact non-overlapping targets make moves deterministic.
            let hit_left = ix;
            let hit_right = ix.saturating_add(DESKTOP_FILE_HIT_WIDTH).min(right2);
            let hit_top = iy;
            let hit_bottom = iy.saturating_add(2).min(bottom2);
            if iy <= bottom2 && mx >= hit_left && mx <= hit_right && my >= hit_top && my <= hit_bottom {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn desktop_open_entry(shell: &mut Shell, idx: usize) {
    if !ensure_fs_ready() {
        return;
    }
    let cwd = cwd_str(shell);
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
    let Ok(count) = storage::list_dir(cwd, &mut entries) else { return; };
    if idx >= count || idx >= EXPLORER_MAX_ENTRIES { return; }
    let name = entry_name(&entries[idx].name);
    if entries[idx].is_dir {
        let mut path_buf = [0u8; PATH_LEN];
        let path_len = match join_path(cwd, name, &mut path_buf) {
            Ok(path) => path.len(),
            Err(_) => return,
        };
        set_cwd_bytes(shell, &path_buf[..path_len]);
        desktop_mark_fs_view_changed(shell);
    } else {
        let mut path_buf = [0u8; PATH_LEN];
        let Ok(path) = join_path(cwd, name, &mut path_buf) else { return; };
        if name.ends_with(".xc") || name.ends_with(".XC") {
            desktop_open_xc_window(shell, name);
        } else if name.ends_with(".run") {
            desktop_open_run_window(shell, name);
        } else if name.ends_with(".krnl") {
            let _ = run_krnl(path, shell);
        } else if protect::allow_editor() {
            let _ = desktop_open_editor_window(shell, path);
        }
    }
}



fn desktop_entry_path_by_idx<'a>(shell: &Shell, idx: usize, out: &'a mut [u8; PATH_LEN]) -> Option<(&'a str, bool)> {
    let cwd = cwd_str(shell);
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
    let count = storage::list_dir(cwd, &mut entries).ok()?;
    if idx >= count || idx >= EXPLORER_MAX_ENTRIES { return None; }
    let name = entry_name(&entries[idx].name);
    let path = join_path(cwd, name, out).ok()?;
    Some((path, entries[idx].is_dir))
}

fn desktop_move_path_to_dir(shell: &mut Shell, idx: usize, target_dir: &str) {
    if !ensure_fs_ready() { return; }
    let mut src_buf = [0u8; PATH_LEN];
    let (src_len, is_dir, leaf_buf, leaf_len) = {
        let cwd = cwd_str(shell);
        let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
        let Ok(count) = storage::list_dir(cwd, &mut entries) else { return; };
        if idx >= count || idx >= EXPLORER_MAX_ENTRIES { return; }
        let name = entry_name(&entries[idx].name);
        let Ok(src) = join_path(cwd, name, &mut src_buf) else { return; };
        let mut leaf = [0u8; PATH_LEN];
        let n = name.as_bytes().len().min(PATH_LEN);
        leaf[..n].copy_from_slice(&name.as_bytes()[..n]);
        (src.len(), entries[idx].is_dir, leaf, n)
    };
    let src = core::str::from_utf8(&src_buf[..src_len]).unwrap_or("");
    let leaf = core::str::from_utf8(&leaf_buf[..leaf_len]).unwrap_or("");
    if src.is_empty() || leaf.is_empty() { return; }
    let mut dst_buf = [0u8; PATH_LEN];
    let Ok(dst) = join_path(target_dir, leaf, &mut dst_buf) else { return; };
    if src == dst { return; }
    if !shell.perms_inf && (is_system_path(src) || is_system_path(dst)) { return; }
    if fs_path_exists(dst).unwrap_or(true) { return; }
    if storage::rename_path_checked(src, dst).is_ok() {
        shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
        shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
        shell.desktop.dragging_entry = None;
        shell.desktop.selected_entry = 0;
        desktop_refresh_file_count(shell);
        desktop_mark_files_area_dirty(shell);
    }
}

fn desktop_drop_entry(shell: &mut Shell, idx: usize, mx: usize, my: usize) {
    if idx >= EXPLORER_MAX_ENTRIES { return; }

    // [..] Back is evaluated before all launcher/cancel zones. Besides the mouse
    // point, accept overlap of the dragged icon rectangle with the visible Back
    // row. This makes dropping from /games onto [..] reliable on real hardware.
    let icon_x = shell.desktop.file_icon_x[idx];
    let icon_y = shell.desktop.file_icon_y[idx];
    let pointer_on_back = mx <= 30 && my >= 8 && my <= 12;
    let icon_on_back = icon_x <= 30
        && icon_x.saturating_add(DESKTOP_FILE_HIT_WIDTH) >= 1
        && icon_y <= 11
        && icon_y.saturating_add(2) >= 8;
    if pointer_on_back || icon_on_back {
        let mut parent_buf = [0u8; PATH_LEN];
        let cwd = cwd_str(shell);
        if cwd != "/" {
            if let Ok(parent) = resolve_path(cwd, "..", &mut parent_buf) {
                desktop_move_path_to_dir(shell, idx, parent);
            }
        }
        if shell.desktop.dragging_entry.is_some() {
            shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
            shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
            desktop_refresh_file_count(shell);
            desktop_mark_files_area_dirty(shell);
        }
        return;
    }

    // Files/folders must not be dropped onto launcher buttons or topbar controls.
    // Treat that as a cancelled drop and snap the icon grid back to the clean file area.
    if my == 0 {
        shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
        shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
        desktop_refresh_file_count(shell);
        desktop_mark_dirty(DESKTOP_DIRTY_FILES);
        return;
    }
    let target = desktop_entry_hit_except(shell, mx, my, idx);
    let Some(target_idx) = target else {
        desktop_refresh_file_count(shell);
        desktop_mark_dirty(DESKTOP_DIRTY_FILES);
        return;
    };
    if target_idx == idx { return; }
    let mut target_buf = [0u8; PATH_LEN];
    let Some((target_path, is_dir)) = desktop_entry_path_by_idx(shell, target_idx, &mut target_buf) else { return; };
    if !is_dir { return; }
    let mut dir_buf = [0u8; PATH_LEN];
    let len = target_path.as_bytes().len().min(PATH_LEN);
    dir_buf[..len].copy_from_slice(&target_path.as_bytes()[..len]);
    let dir = core::str::from_utf8(&dir_buf[..len]).unwrap_or("/");
    desktop_move_path_to_dir(shell, idx, dir);
    if shell.desktop.dragging_entry.is_some() {
        // A refused/failed move (for example because the destination name already
        // exists) snaps the dragged icon back instead of leaving it on top of the folder.
        shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
        shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
        desktop_refresh_file_count(shell);
        desktop_mark_dirty(DESKTOP_DIRTY_FILES);
    }
}


fn desktop_mark_files_area_dirty(shell: &mut Shell) {
    // File creation/deletion/path-list mutations must visibly refresh the desktop
    // immediately, but they still do not justify a full-screen redraw.
    desktop_mark_dirty(DESKTOP_DIRTY_FILES);
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let taskbar_y = desktop_taskbar_y(rows);
    let file_w = desktop_file_area_right(cols).saturating_add(2).min(cols);
    desktop_mark_dirty_rect(shell, 0, 8, file_w, taskbar_y.saturating_sub(8));
}

fn desktop_mark_rename_box_dirty(shell: &mut Shell) {
    // Use the desktop file area geometry for the rename input.
    // The rename box is deliberately repainted independently from desktop icons
    // and open windows so typing never destroys EDT text beneath the mouse.
    desktop_refresh_file_count(shell);
    let count = shell.desktop.file_list_len;
    let rows_needed = if count == 0 { 5 } else { ((count + 2) / 3).saturating_mul(3).saturating_add(4) };
    let panel_h = rows_needed.max(7).min(24);
    let rename_y = 9usize.saturating_add(panel_h.saturating_sub(5));
    desktop_mark_dirty_rect(shell, 1, rename_y.saturating_sub(1), 44, 6);
}


fn desktop_finish_rename(shell: &mut Shell) {
    if !shell.desktop.rename_active { return; }
    // Erase the input field even if validation/rename fails below.
    desktop_mark_rename_box_dirty(shell);
    let idx = shell.desktop.rename_entry;
    let new_name = core::str::from_utf8(&shell.desktop.rename_buf[..shell.desktop.rename_len]).unwrap_or("");
    if new_name.is_empty() || new_name.contains('/') || new_name.contains('\\') || new_name.contains(' ') {
        shell.desktop.rename_active = false;
        return;
    }
    let mut src_buf = [0u8; PATH_LEN];
    let Some((src, is_dir)) = desktop_entry_path_by_idx(shell, idx, &mut src_buf) else {
        shell.desktop.rename_active = false;
        return;
    };
    let cwd = cwd_str(shell);
    let mut dst_buf = [0u8; PATH_LEN];
    let Ok(dst) = join_path(cwd, new_name, &mut dst_buf) else {
        shell.desktop.rename_active = false;
        return;
    };
    if !shell.perms_inf && (is_system_path(src) || is_system_path(dst)) {
        shell.desktop.rename_active = false;
        return;
    }
    if src != dst && fs_path_exists(dst).unwrap_or(true) == false && copy_path_recursive(src, dst).is_ok() {
        let _ = if is_dir { storage::delete_dir_recursive(src) } else { storage::delete_file(src) };
    }
    shell.desktop.rename_active = false;
    shell.desktop.rename_entry = EXPLORER_MAX_ENTRIES;
    shell.desktop.rename_len = 0;
    shell.desktop.rename_buf.fill(0);
    shell.desktop.file_icon_x = [0; EXPLORER_MAX_ENTRIES];
    shell.desktop.file_icon_y = [0; EXPLORER_MAX_ENTRIES];
    desktop_refresh_file_count(shell);
    desktop_mark_files_area_dirty(shell);
}


