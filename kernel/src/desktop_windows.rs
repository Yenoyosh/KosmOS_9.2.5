
fn desktop_mark_window_opened(shell: &mut Shell, idx: usize) {
    fluent_adjust_opened(shell, idx);
    fluent_invalidate_taskbar();
    if idx >= shell.desktop.windows.len() { return; }
    if !shell.desktop.windows[idx].open { return; }
    // New windows belong on top even when a vacant slot below existing windows
    // was reused. Keep the same task identity while reordering z slots.
    let raised = desktop_raise_window(shell, idx);
    let w = shell.desktop.windows[raised];
    desktop_mark_dirty_rect(shell, w.x.saturating_sub(2), w.y.saturating_sub(2), w.w.saturating_add(6), w.h.saturating_add(6));
    if let Some((cols, rows)) = console::dimensions() {
        desktop_mark_dirty_rect(shell, 0, desktop_taskbar_y(rows), cols, 1);
    }
}

fn desktop_close_window(shell: &mut Shell, idx: usize) { fluent_request_close(shell,idx); }

fn desktop_force_close_window(shell: &mut Shell, idx: usize) {
    fluent_invalidate_taskbar();
    if idx >= shell.desktop.windows.len() || !shell.desktop.windows[idx].open { return; }
    let old = shell.desktop.windows[idx];
    if old.kind==DesktopWindowKind::Editor{edt_close(old.terminal_id);}
    if old.kind == DesktopWindowKind::Tetris { shell.tetris.running = false; }
    // Browser networking, image fetches and media are global subsystems in
    // KosmOS. Closing any browser window must therefore hard-stop the complete
    // browser/media pipeline; otherwise a hidden player can keep consuming CPU
    // and network bandwidth after the window disappeared.
    if old.kind == DesktopWindowKind::Browser {
        crate::media::close();
        crate::browser_images::reset();
        crate::browser::stop();
        crate::webaccess::reset();
    }
    shell.desktop.windows[idx] = DesktopWindow::empty();
    if shell.desktop.active == Some(idx) { shell.desktop.active = None; }
    shell.desktop.dragging = None;
    shell.desktop.resizing = None;
    shell.desktop.dragging_entry = None;
    DESKTOP_LAST_HOVER_CELL.store(usize::MAX, Ordering::SeqCst);
    desktop_mark_dirty_rect(shell, old.x.saturating_sub(4), old.y.saturating_sub(4), old.w.saturating_add(10), old.h.saturating_add(10));
    if let Some((cols, rows)) = console::dimensions() {
        desktop_mark_dirty_rect(shell, 0, desktop_taskbar_y(rows), cols, 1);
    }
}

fn desktop_raise_window(shell: &mut Shell, idx: usize) -> usize {
    if idx >= shell.desktop.windows.len() || !shell.desktop.windows[idx].open {
        return idx;
    }
    let mut top = idx;
    let mut i = idx + 1;
    while i < shell.desktop.windows.len() {
        if shell.desktop.windows[i].open {
            top = i;
        }
        i += 1;
    }
    if top != idx {
        let w = shell.desktop.windows[idx];
        let mut j = idx;
        while j < top {
            shell.desktop.windows[j] = shell.desktop.windows[j + 1];
            j += 1;
        }
        shell.desktop.windows[top] = w;
    }
    shell.desktop.active = Some(top);
    top
}


fn desktop_taskbar_y(rows: usize) -> usize {
    fluent_work_bottom_cell(rows)
}

fn desktop_minimize_window(shell: &mut Shell, idx: usize) {
    fluent_invalidate_taskbar();
    if idx >= shell.desktop.windows.len() || !shell.desktop.windows[idx].open { return; }
    let old = shell.desktop.windows[idx];
    shell.desktop.windows[idx].minimized = true;
    if shell.desktop.active == Some(idx) {
        shell.desktop.active = None;
        let mut j = shell.desktop.windows.len();
        while j > 0 {
            j -= 1;
            if j != idx && shell.desktop.windows[j].open && !shell.desktop.windows[j].minimized {
                shell.desktop.active = Some(j);
                let next = shell.desktop.windows[j];
                desktop_mark_dirty_rect(shell, next.x.saturating_sub(1), next.y, next.w.saturating_add(2), 2);
                break;
            }
        }
    }
    shell.desktop.dragging = None;
    shell.desktop.resizing = None;
    DESKTOP_LAST_HOVER_CELL.store(usize::MAX, Ordering::SeqCst);
    desktop_mark_dirty_rect(shell, old.x.saturating_sub(2), old.y.saturating_sub(2), old.w.saturating_add(6), old.h.saturating_add(6));
    if let Some((cols, rows)) = console::dimensions() {
        desktop_mark_dirty_rect(shell, 0, desktop_taskbar_y(rows), cols, 1);
    }
}

fn desktop_toggle_maximize_window(shell: &mut Shell, idx: usize) {
    if idx>=shell.desktop.windows.len()||!shell.desktop.windows[idx].open{return;}
    let(cols,rows)=console::dimensions().unwrap_or((80,30));let bottom=fluent_work_bottom_cell(rows);
    let old=shell.desktop.windows[idx];let mut w=old;
    if w.maximized {
        w.w=w.restore_w.max(12).min(cols);w.h=w.restore_h.max(8).min(bottom);
        w.x=w.restore_x.min(cols.saturating_sub(w.w));w.y=w.restore_y.min(bottom.saturating_sub(w.h));w.maximized=false;
    }else{
        w.restore_x=w.x;w.restore_y=w.y;w.restore_w=w.w;w.restore_h=w.h;
        w.x=0;w.y=0;w.w=cols;w.h=bottom;w.maximized=true;
    }
    w.minimized=false;shell.desktop.windows[idx]=w;shell.desktop.active=Some(idx);
    desktop_mark_dirty_rect(shell,old.x.saturating_sub(2),old.y.saturating_sub(2),old.w.saturating_add(4),old.h.saturating_add(4));
    desktop_mark_dirty_rect(shell,w.x.saturating_sub(2),w.y.saturating_sub(2),w.w.saturating_add(4),w.h.saturating_add(4));
    fluent_invalidate_taskbar();
}

fn desktop_critical_battery_popup_rect(cols: usize, rows: usize) -> (usize, usize, usize, usize) {
    let w = cols.min(72).max(40);
    let h = 7usize.min(rows.saturating_sub(2)).max(5);
    let x = cols.saturating_sub(w) / 2;
    let y = rows.saturating_sub(h) / 2;
    (x, y, w, h)
}

fn draw_critical_battery_popup(cols: usize, rows: usize) {
    if !crate::batteryhandle::critical_shutdown_pending() { return; }
    let (x, y, w, h) = desktop_critical_battery_popup_rect(cols, rows);
    draw_box(x, y, w, h);
    if w > 4 && h > 4 {
        let title = "!!! AKKU KRITISCH !!!";
        let msg1 = "PC wird in einer Minute heruntergefahren";
        let msg2 = "Befehl: battery shutdown off";
        let msg3 = "Ladegeraet anschliessen oder Schutz deaktivieren";
        draw_text_limited(x + 2, y + 1, x + w.saturating_sub(3), title);
        draw_text_limited(x + 2, y + 2, x + w.saturating_sub(3), msg1);
        draw_text_limited(x + 2, y + 3, x + w.saturating_sub(3), msg2);
        draw_text_limited(x + 2, y + 4, x + w.saturating_sub(3), msg3);
    }
}


const START_MENU_ANIM_STEPS: u8 = 6;




fn desktop_alloc_task_id(shell: &mut Shell) -> u8 {
    // Never reuse an ID that still belongs to an open window, including when
    // the 8-bit creation counter wraps after many launches.
    let mut id = shell.desktop.next_terminal_id.max(1);
    for _ in 0..255 {
        if !shell.desktop.windows.iter().any(|w| w.open && w.terminal_id == id) {
            shell.desktop.next_terminal_id = id.wrapping_add(1).max(1);
            return id;
        }
        id = id.wrapping_add(1).max(1);
    }
    1 // Only six windows exist, so this branch cannot be reached.
}

fn desktop_taskbar_order(shell: &Shell) -> ([usize; 6], usize) {
    // Stable creation order instead of raw z-order/array order. Focusing or raising
    // a window must never shuffle its taskbar button to a seemingly random place.
    let mut out = [0usize; 6];
    let mut count = 0usize;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if shell.desktop.windows[i].open {
            out[count] = i;
            count += 1;
        }
        i += 1;
    }
    let mut a = 1usize;
    while a < count {
        let key = out[a];
        let key_id = shell.desktop.windows[key].terminal_id;
        let mut b = a;
        while b > 0 {
            let prev = out[b - 1];
            let prev_id = shell.desktop.windows[prev].terminal_id;
            let prev_key = if prev_id == 0 { 0xFFu8 } else { prev_id };
            let this_key = if key_id == 0 { 0xFFu8 } else { key_id };
            if prev_key <= this_key { break; }
            out[b] = prev;
            b -= 1;
        }
        out[b] = key;
        a += 1;
    }
    (out, count)
}





fn desktop_mark_file_entry_dirty(shell: &mut Shell, idx: usize) {
    if idx >= EXPLORER_MAX_ENTRIES { return; }
    let mut ix = shell.desktop.file_icon_x[idx];
    let mut iy = shell.desktop.file_icon_y[idx];
    if ix == 0 && iy == 0 {
        let col = idx % 3;
        let row = idx / 3;
        ix = 2 + col * DESKTOP_FILE_COL_WIDTH;
        iy = 12 + row * 3;
    }
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let right = desktop_file_area_right(cols);
    let bottom = desktop_file_area_bottom(rows);
    if iy >= bottom { return; }
    if ix > right { ix = right.saturating_sub(DESKTOP_FILE_HIT_WIDTH); }
    desktop_mark_dirty_rect(shell, ix.saturating_sub(1), iy, DESKTOP_FILE_HIT_WIDTH.saturating_add(3).min(right.saturating_sub(ix).saturating_add(3)), 2);
}

fn desktop_open_xc_window(shell: &mut Shell, file_name: &str) {
    // Open a normal Desktop-Shell window and run XC directly inside it.
    // Important: do not call desktop_execute_command("xc ...") here, because that
    // re-enters desktop_open_xc_window and crashes by recursion.
    desktop_open_terminal(shell);
    let Some(i) = shell.desktop.active else { return; };
    if i >= shell.desktop.windows.len() || !shell.desktop.windows[i].open { return; }
    desktop_window_push_line(&mut shell.desktop.windows[i], "Doubleclick .XC -> Shell-XC");
    let mut cmd = [0u8; DESKTOP_LINE_CAP];
    let mut len = 0usize;
    for b in b"xc ".iter().copied() { if len < cmd.len() { cmd[len] = b; len += 1; } }
    for b in file_name.bytes() { if len < cmd.len() { cmd[len] = b; len += 1; } }
    if let Ok(text) = core::str::from_utf8(&cmd[..len]) {
        desktop_window_push_line(&mut shell.desktop.windows[i], text);
    }
    desktop_execute_xc_in_window(shell, i, file_name);
}

fn desktop_open_run_window(shell: &mut Shell, file_name: &str) {
    // Double-clicking a .run file behaves like opening a shell in that folder
    // and executing: cd <current folder>; run <file>.
    desktop_open_terminal(shell);
    let Some(i) = shell.desktop.active else { return; };
    if i >= shell.desktop.windows.len() || !shell.desktop.windows[i].open {
        return;
    }
    let mut cmd = [0u8; DESKTOP_INPUT_CAP];
    let mut len = 0usize;
    for b in b"run ".iter().copied() {
        if len >= DESKTOP_INPUT_CAP - 1 { break; }
        cmd[len] = b;
        len += 1;
    }
    for b in file_name.bytes() {
        if len >= DESKTOP_INPUT_CAP - 1 { break; }
        cmd[len] = b;
        len += 1;
    }
    let cwd_owned_len = shell.cwd_len.min(PATH_LEN);
    let mut cwd_owned = [0u8; PATH_LEN];
    cwd_owned[..cwd_owned_len].copy_from_slice(&shell.cwd[..cwd_owned_len]);
    let cwd = core::str::from_utf8(&cwd_owned[..cwd_owned_len]).unwrap_or("/");
    desktop_window_push_line(&mut shell.desktop.windows[i], "Doubleclick .run -> Shell");
    let mut line = [0u8; DESKTOP_LINE_CAP];
    let mut line_len = 0usize;
    for b in b"cd ".iter().copied() { if line_len < DESKTOP_LINE_CAP { line[line_len] = b; line_len += 1; } }
    for b in cwd.bytes() { if line_len < DESKTOP_LINE_CAP { line[line_len] = b; line_len += 1; } }
    if let Ok(text) = core::str::from_utf8(&line[..line_len]) {
        desktop_window_push_line(&mut shell.desktop.windows[i], text);
    }
    if let Ok(text) = core::str::from_utf8(&cmd[..len]) {
        desktop_window_push_line(&mut shell.desktop.windows[i], text);
        desktop_execute_command(shell, i, text, 0);
    }
}

fn desktop_open_terminal(shell: &mut Shell) {
    let mut idx = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open {
            idx = Some(i);
            break;
        }
        i += 1;
    }
    let Some(i) = idx else {
        return;
    };
    let offset = i * 2;
    let term = desktop_alloc_task_id(shell);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Shell,
        x: 50 + offset,
        y: 5 + offset,
        w: 58,
        h: 16,
        terminal_id: term,
        input: [0; DESKTOP_INPUT_CAP],
        input_len: 0,
        cursor: 0,
        lines: [[0; DESKTOP_LINE_CAP]; DESKTOP_SCROLLBACK],
        line_lens: [0; DESKTOP_SCROLLBACK],
        line_count: 0,
        shell_scroll: 0,
        ..DesktopWindow::empty()
    };
    desktop_window_push_line(&mut shell.desktop.windows[i], "KosmOS Shell im Desktop-Fenster");
    desktop_window_push_line(&mut shell.desktop.windows[i], "Tippe help, REGRESS, fs ls, fs pwd, print, clear oder exit.");
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}









fn desktop_cwd_copy(shell: &Shell, out: &mut [u8; PATH_LEN]) -> usize {
    let len = shell.cwd_len.min(PATH_LEN);
    out[..len].copy_from_slice(&shell.cwd[..len]);
    len
}

fn desktop_load_history_into_window(shell: &mut Shell, win_idx: usize, idx: usize) {
    if win_idx >= shell.desktop.windows.len() || idx >= shell.history_len { return; }
    let len = shell.history_lens[idx].min(DESKTOP_INPUT_CAP - 1);
    shell.desktop.windows[win_idx].input.fill(0);
    shell.desktop.windows[win_idx].input[..len].copy_from_slice(&shell.history[idx][..len]);
    shell.desktop.windows[win_idx].input_len = len;
    shell.desktop.windows[win_idx].cursor = len;
    shell.desktop.windows[win_idx].shell_scroll = 0;
    shell.desktop.desktop_history_nav = Some(idx);
}

fn desktop_execute_active_window(shell: &mut Shell) {
    let Some(i) = shell.desktop.active else { return; };
    if i >= shell.desktop.windows.len() || !shell.desktop.windows[i].open {
        return;
    }
    let mut cmd_buf = [0u8; DESKTOP_INPUT_CAP];
    let len = shell.desktop.windows[i].input_len;
    cmd_buf[..len].copy_from_slice(&shell.desktop.windows[i].input[..len]);
    let input_owned = cmd_buf;
    let input = core::str::from_utf8(&input_owned[..len]).unwrap_or("").trim();
    let echo = core::str::from_utf8(&input_owned[..len]).unwrap_or("");
    desktop_window_push_line(&mut shell.desktop.windows[i], echo);
    shell.desktop.windows[i].input.fill(0);
    shell.desktop.windows[i].input_len = 0;
    shell.desktop.windows[i].cursor = 0;

    if input.is_empty() {
        return;
    }
    push_history(shell, input.as_bytes());
    shell.desktop.desktop_history_nav = None;
    desktop_execute_command(shell, i, input, 0);
}


fn desktop_execute_xc_in_window(shell: &mut Shell, i: usize, path: &str) {
    if i >= shell.desktop.windows.len() || !shell.desktop.windows[i].open { return; }
    let trimmed = path.trim();
    if !is_xc_path(trimmed) {
        desktop_window_push_line(&mut shell.desktop.windows[i], "XC: Nur .xc/.XC Dateien erlaubt.");
        return;
    }
    if !ensure_fs_ready() {
        desktop_window_push_line(&mut shell.desktop.windows[i], "XC: Dateisystem nicht bereit.");
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), trimmed, &mut resolved) {
        Ok(v) => v,
        Err(()) => {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: Ungültiger Pfad.");
            return;
        }
    };

    let mut data = [0u8; SCRIPT_BUF_CAP];
    let len = match storage::read_file(target, &mut data) {
        Ok(v) => v,
        Err(err) => {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: Datei konnte nicht gelesen werden.");
            fs_error(err);
            return;
        }
    };
    let text = match core::str::from_utf8(&data[..len]) {
        Ok(v) => v,
        Err(_) => {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: ungültige UTF-8/Textdaten.");
            return;
        }
    };

    // XC v2-light: Desktop-XC wird nicht mehr über die globale Shell/console ausgeführt.
    // Dadurch kann eine kaputte .XC-Datei kein rekursives Fenster öffnen und kein Full-Screen-Clear crashen.
    let mut tokens = [""; 256];
    let mut count = 0usize;
    for raw in text.split("//") {
        let t = raw.trim();
        if t.is_empty() { continue; }
        if count >= tokens.len() {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: zu viele Tokens.");
            return;
        }
        tokens[count] = t;
        count += 1;
    }
    if count < 3 || tokens[0] != xc::MAGIC {
        desktop_window_push_line(&mut shell.desktop.windows[i], "XC: ungültiger Header.");
        desktop_window_push_line(&mut shell.desktop.windows[i], "Erwartet: KosmOS\\XC // Rng(n) // DF");
        return;
    }
    let rng = match xc::parse_rng(tokens[1]) {
        Some(v) => v,
        None => {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: ungültiger Rng-Header.");
            return;
        }
    };
    let mode = match xc::parse_mode(tokens[2]) {
        Some(v) => v,
        None => {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC: ungültiger Modus. Nutze DF/FEF/CR.");
            return;
        }
    };

    shell.desktop.windows[i].kind = DesktopWindowKind::XcGame;
    shell.desktop.windows[i].line_count = 0;
    shell.desktop.windows[i].line_lens.fill(0);
    shell.desktop.windows[i].lines.fill([0; DESKTOP_LINE_CAP]);
    desktop_window_push_line(&mut shell.desktop.windows[i], "XC v2-light gestartet");
    desktop_window_push_line(&mut shell.desktop.windows[i], target);
    match rng {
        xc::RNG_FULL => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: inf"),
        0 => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: 0 kernel"),
        1 => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: 1 system"),
        2 => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: 2 recovery"),
        3 => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: 3 dev"),
        4 => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: 4 user"),
        _ => desktop_window_push_line(&mut shell.desktop.windows[i], "Rng: unbekannt"),
    }
    crate::smp::request_xc_boost();

    let old_perms_inf = shell.perms_inf;
    if rng == xc::RNG_FULL || rng == 0 || rng == 1 { shell.perms_inf = true; }

    let mut j = 3usize;
    while j < count {
        let token = tokens[j].trim();
        if token.is_empty() || token.starts_with('#') { j += 1; continue; }
        if mode == xc::XcMode::Cr {
            if !xc::cr_allowed(rng, token) {
                desktop_window_push_line(&mut shell.desktop.windows[i], "XC CR: Befehl durch Rng blockiert.");
                break;
            }
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC CR: CPU-Befehl registriert/übersprungen (safe desktop).");
            j += 1;
            continue;
        }
        if xc::is_event_token(token) {
            desktop_window_push_line(&mut shell.desktop.windows[i], "XC Event registriert");
            // Tick/key events werden in diesem Build durch die Desktop-XC/Snake-Brücke bedient.
            j += 1;
            continue;
        }
        if let Some((name, args)) = xc::function_name_and_args(token) {
            let n = name.trim();
            match n {
                "sound" | "SOUND" => {let _=crate::snddrv::named(args);}
                "tone" | "TONE" => {let mut parts=args.split(',');if let (Some(hz),Some(ms))=(parts.next().and_then(|x|x.trim().parse::<u16>().ok()),parts.next().and_then(|x|x.trim().parse::<u16>().ok())){crate::snddrv::tone(hz,ms.min(3000));}}
                "window" | "WINDOW" | "title" | "TITLE" => {
                    desktop_window_push_line(&mut shell.desktop.windows[i], args.trim());
                }
                "size" | "SIZE" => {
                    let mut parts = args.splitn(2, ',');
                    let w = parts.next().unwrap_or("80").trim().parse::<usize>().unwrap_or(80) / 8;
                    let h = parts.next().unwrap_or("40").trim().parse::<usize>().unwrap_or(40) / 16;
                    shell.desktop.windows[i].w = w.max(32).min(96);
                    shell.desktop.windows[i].h = h.max(14).min(40);
                }
                "print" | "PRINT" | "println" | "label" | "LABEL" | "text" | "TEXT" => {
                    desktop_window_push_line(&mut shell.desktop.windows[i], args.trim());
                }
                "clear" | "CLEAR" => {
                    shell.desktop.windows[i].line_count = 0;
                    shell.desktop.windows[i].line_lens.fill(0);
                    shell.desktop.windows[i].lines.fill([0; DESKTOP_LINE_CAP]);
                }
                "ramvar" | "setramvar" | "SET" => {
                    let mut parts = args.splitn(2, ',');
                    let key = parts.next().unwrap_or("").trim();
                    let value = parts.next().unwrap_or("").trim();
                    if !key.is_empty() && key.len() <= RAM_VAR_NAME_MAX && value.len() <= RAM_VAR_VALUE_MAX {
                        let _ = set_ram_var_value(shell, key, value);
                    }
                }
                "addram" | "subram" | "mulram" | "divram" => {
                    let mut parts = args.splitn(2, ',');
                    let key = parts.next().unwrap_or("").trim();
                    let rhs = parts.next().unwrap_or("0").trim();
                    let left = parse_value_token(shell, key).unwrap_or(0.0);
                    let right = parse_value_token(shell, rhs).unwrap_or(0.0);
                    let value = if n == "subram" { left - right } else if n == "mulram" { left * right } else if n == "divram" { if right == 0.0 { left } else { left / right } } else { left + right };
                    let mut buf = [0u8; 64];
                    if let Some(txt) = number_to_ascii(value, &mut buf) { let _ = set_ram_var_value(shell, key, txt); }
                }
                "rndm" | "random" | "KOSMRANDOM" => {
                    let mut parts = args.splitn(3, ',');
                    let var = parts.next().unwrap_or("").trim();
                    let min = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
                    let max = parts.next().unwrap_or("100").trim().parse::<i64>().unwrap_or(100);
                    if !var.is_empty() && var.len() <= RAM_VAR_NAME_MAX {
                        let value = crate::rndm::range_i64(min, max);
                        let mut buf = [0u8; 64];
                        if let Some(txt) = number_to_ascii(value as f64, &mut buf) {
                            let _ = set_ram_var_value(shell, var, txt);
                        }
                    }
                }
                "storageleft" | "diskfree" | "fsfree" => {
                    let var = args.trim();
                    let total = storage::CONFIGURED_STORAGE_BYTES;
                    if let Ok(used) = storage::used_bytes() {
                        let left = total.saturating_sub(used);
                        let mut buf = [0u8; 32];
                        if let Some(txt) = number_to_ascii(left as f64, &mut buf) {
                            if !var.is_empty() { let _ = set_ram_var_value(shell, var, txt); }
                            desktop_window_push_line(&mut shell.desktop.windows[i], txt);
                        }
                    }
                }
                "fsread" => {
                    let mut parts = args.splitn(2, ',');
                    let path = parts.next().unwrap_or("").trim();
                    let var = parts.next().unwrap_or("").trim();
                    let mut buf = [0u8; RAM_VAR_VALUE_MAX];
                    if !path.is_empty() && !var.is_empty() {
                        match storage::read_file(path, &mut buf) {
                            Ok(blen) => if let Ok(txt) = core::str::from_utf8(&buf[..blen.min(RAM_VAR_VALUE_MAX)]) { let _ = set_ram_var_value(shell, var, txt.trim()); },
                            Err(_) => { let _ = set_ram_var_value(shell, var, "0"); },
                        }
                    }
                }
                "fswrite" => {
                    if rng <= 3 || rng == xc::RNG_FULL {
                        let mut parts = args.splitn(2, ',');
                        let path = parts.next().unwrap_or("").trim();
                        let value_src = parts.next().unwrap_or("").trim();
                        let value = get_ram_var(shell, value_src).unwrap_or(value_src);
                        if !path.is_empty() { let _ = storage::write_file(path, value.as_bytes()); }
                    }
                }
                "fsappend" => {
                    if rng <= 3 || rng == xc::RNG_FULL {
                        let mut parts = args.splitn(2, ',');
                        let path = parts.next().unwrap_or("").trim();
                        let value_src = parts.next().unwrap_or("").trim();
                        let value = get_ram_var(shell, value_src).unwrap_or(value_src);
                        let mut old = [0u8; RAM_VAR_VALUE_MAX];
                        let old_len = storage::read_file(path, &mut old).unwrap_or(0).min(RAM_VAR_VALUE_MAX);
                        let mut out = [0u8; RAM_VAR_VALUE_MAX];
                        let mut out_len = 0usize;
                        while out_len < old_len && out_len < out.len() { out[out_len] = old[out_len]; out_len += 1; }
                        for b in value.bytes() { if out_len < out.len() { out[out_len] = b; out_len += 1; } }
                        if !path.is_empty() { let _ = storage::write_file(path, &out[..out_len]); }
                    }
                }
                "exists" => {
                    let mut parts = args.splitn(2, ',');
                    let path = parts.next().unwrap_or("").trim();
                    let var = parts.next().unwrap_or("exists").trim();
                    let ok = storage::file_meta(path).is_ok() || storage::is_dir(path).unwrap_or(false);
                    let _ = set_ram_var_value(shell, var, if ok { "1" } else { "0" });
                }
                "mkdir" => { let _ = storage::mkdir(args.trim()); }
                "snake_reset" | "SNAKE_RESET" => { desktop_xc_snake_reset(shell); }
                "snake_dir" | "SNAKE_DIR" => {
                    let mut parts = args.splitn(2, ',');
                    let dx = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
                    let dy = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
                    desktop_xc_snake_set_dir(shell, dx, dy);
                }
                "snake_step" | "SNAKE_STEP" => { shell.snake_game.step(); }
                "snake_draw_body" | "SNAKE_DRAW_BODY" => {
                    shell.snake_game.ensure_started(20, 20);
                    let mut high_buf = [0u8; 32];
                    let mut high_len = 0usize;
                    if let Some(src) = get_ram_var(shell, "high") {
                        for b in src.bytes() {
                            if high_len >= high_buf.len() { break; }
                            high_buf[high_len] = b;
                            high_len += 1;
                        }
                    } else {
                        high_buf[0] = b'0';
                        high_len = 1;
                    }
                    let high_txt = core::str::from_utf8(&high_buf[..high_len]).unwrap_or("0");
                    let free = storage::used_bytes().map(|used| storage::CONFIGURED_STORAGE_BYTES.saturating_sub(used)).unwrap_or(0);
                    let game_copy = SnakeGameState { xs: shell.snake_game.xs, ys: shell.snake_game.ys, len: shell.snake_game.len, dx: shell.snake_game.dx, dy: shell.snake_game.dy, food_x: shell.snake_game.food_x, food_y: shell.snake_game.food_y, score: shell.snake_game.score, dead: shell.snake_game.dead, tick_acc: shell.snake_game.tick_acc, seed: shell.snake_game.seed, board_w: shell.snake_game.board_w, board_h: shell.snake_game.board_h, dirty: shell.snake_game.dirty, game_over_drawn: shell.snake_game.game_over_drawn };
                    desktop_window_push_snake_board(&mut shell.desktop.windows[i], &game_copy, high_txt, free);
                }
                "button" | "BUTTON" | "textbox" | "TEXTBOX" | "rect" | "RECT" | "line" | "LINE" | "color" | "COLOR" | "bg" | "BG" | "dirty" | "DIRTY" | "redraw" | "REDRAW" | "editor_draw" | "editor_key" | "editor_save" | "editor_autosave" => {
                    // accepted by XC v2-light; native widgets/rendering come later
                }
                "boost" | "BOOST" => { crate::smp::request_xc_boost(); }
                "exit" | "EXIT" => { break; }
                _ => {
                    desktop_window_push_line(&mut shell.desktop.windows[i], "XC: unbekannte Funktion akzeptiert/übersprungen.");
                }
            }
        } else {
            desktop_window_push_line(&mut shell.desktop.windows[i], token);
        }
        j += 1;
    }
    shell.perms_inf = old_perms_inf;
    let w = shell.desktop.windows[i];
    desktop_mark_dirty_rect(shell, w.x.saturating_sub(1), w.y.saturating_sub(1), w.w.saturating_add(2), w.h.saturating_add(2));
}


fn desktop_execute_command(shell: &mut Shell, i: usize, input: &str, depth: usize) {
    if i >= shell.desktop.windows.len() || !shell.desktop.windows[i].open {
        return;
    }
    if depth > MAX_RUN_DEPTH {
        desktop_window_push_line(&mut shell.desktop.windows[i], "Abbruch: zu tiefe Desktop-Befehlskette.");
        return;
    }
    let input = input.trim();
    if input.is_empty() {
        return;
    }

    if input.eq_ignore_ascii_case("regress") {
        fluent_shell::fluent_run_regress(shell, i);
        return;
    }
    if input == "exit" || input == "close" {
        let old = shell.desktop.windows[i];
        shell.desktop.windows[i] = DesktopWindow::empty();
        shell.desktop.active = None;
        desktop_mark_dirty_rect(shell, old.x.saturating_sub(2), old.y.saturating_sub(2), old.w.saturating_add(6), old.h.saturating_add(6));
        if let Some((cols, rows)) = console::dimensions() {
            desktop_mark_dirty_rect(shell, 0, desktop_taskbar_y(rows), cols, 1);
        }
        return;
    }
    if let Some(path) = input.strip_prefix("gui xc ") {
        desktop_execute_xc_in_window(shell, i, path);
        return;
    }
    if input == "gui xc" {
        desktop_window_push_line(&mut shell.desktop.windows[i], "Nutzung: gui xc <datei.XC>");
        return;
    }
    if let Some(path) = input.strip_prefix("xc ") {
        desktop_execute_xc_in_window(shell, i, path);
        return;
    }
    if let Some(path) = input.strip_prefix("run ") {
        if is_xc_path(path) {
            desktop_execute_xc_in_window(shell, i, path);
            return;
        }
    }
    if input == "recenv" || input == "recovery" {
        desktop_window_push_line(&mut shell.desktop.windows[i], "RecEnv wurde entfernt.");
        desktop_mark_window_dirty(shell, i);
        return;
    }
    if input == "tetris" {
        desktop_open_tetris(shell);
        return;
    }
    if input.eq_ignore_ascii_case("version") {
        // Explicit desktop-terminal implementation: do not rely on console
        // capture, so this command is a simple post-update version check.
        desktop_window_push_line(&mut shell.desktop.windows[i], "KosmOS 9.2.5");
        desktop_window_push_line(&mut shell.desktop.windows[i], "Architecture: x86_64");
        desktop_window_push_line(&mut shell.desktop.windows[i], "FileBoot: see KERNEL READ boot message (actual disk source)");
        desktop_window_push_line(&mut shell.desktop.windows[i], "Updater: component-only SYSTEM/64 install");
        desktop_mark_window_dirty(shell, i);
        return;
    }
    if matches!(input,"scrndrv"|"scrndrv status"|"scrndrv probe"|"scrndrv reset"|"scrndrv recover"){
        if matches!(input,"scrndrv reset"|"scrndrv recover"){let _=crate::scrndrv::reset_display();}
        else if input=="scrndrv probe"{let _=crate::scrndrv::probe_now();}
        desktop_window_push_line(&mut shell.desktop.windows[i],crate::scrndrv::status());
        desktop_mark_window_dirty(shell,i);return;
    }
    if input == "info" || input == "systeminfo" {
        desktop_open_info_window(shell);
        return;
    }
    if let Some(path) = input.strip_prefix("edt ") {
        if !protect::allow_editor() {
            desktop_window_push_line(&mut shell.desktop.windows[i], "edt: durch protecthardware ram deaktiviert.");
        } else if !desktop_open_editor_window(shell, path) {
            desktop_window_push_line(&mut shell.desktop.windows[i], "edt: konnte Datei nicht öffnen.");
        }
        return;
    }
    if input == "edt" {
        desktop_window_push_line(&mut shell.desktop.windows[i], tr("EDT-Dateiauswahl geöffnet.", "EDT file picker opened."));
        desktop_open_file_picker(shell);
        return;
    }
    if input == "desktop" {
        desktop_window_push_line(&mut shell.desktop.windows[i], "Du bist schon im Desktop.");
        return;
    }
    if input == "shellonly" {
        save_start_mode_shell_only(true);
        console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
        console::clear_screen();
        show_kernel_banner_green();
        move_cursor_below_banner();
        console::write_fmt(format_args!("{}\n", tr("Startmodus gespeichert: Shell-only. Wechsle sofort.", "Start mode saved: Shell-only. Switching now.")));
        return;
    }
    if input == "desktopmode" {
        save_start_mode_shell_only(false);
        desktop_window_push_line(&mut shell.desktop.windows[i], "Startmodus gespeichert: Desktop. Du bist schon im Desktop.");
        return;
    }
    if input == "color" || input.starts_with("color ") {
        desktop_window_push_line(&mut shell.desktop.windows[i], tr("color geht nur im Shell-only Modus.", "color only works in shell-only mode."));
        return;
    }
    if input == "font" || input.starts_with("font ") {
        desktop_window_push_line(&mut shell.desktop.windows[i], tr("font geht nur im Shell-only Modus. Desktop nutzt Modern Sans.", "font only works in shell-only mode. Desktop uses Modern Sans."));
        apply_desktop_font();
        return;
    }

    if input == "clear" || input == "clear console" {
        shell.desktop.windows[i].line_count = 0;
        shell.desktop.windows[i].line_lens.fill(0);
        shell.desktop.windows[i].lines.fill([0; DESKTOP_LINE_CAP]);
        return;
    }
    if input.eq_ignore_ascii_case("museum") {
        for line in [
            "KosmOS Museum of Infamous Bugs",
            "------------------------------",
            "USB native init: the breakthrough that made real hardware usable.",
            "Triple faults: when one bad handoff rebooted the entire lesson.",
            "Realtek: cold boot READY, warm boot OFFLINE - until the workaround.",
            "FileUpdate: compares hoch.elf.header + ich.bin.header and downloads only the changed component; incompatible layouts require USB.",
            "FluentWave: the GUI that refused to be sacrificed for power saving.",
            "DNS 8.9.0: HTTPS timed out before DNS had finished retrying.",
        ] { desktop_window_push_line(&mut shell.desktop.windows[i], line); }
        desktop_mark_window_dirty(shell, i);
        return;
    }

    console::capture_begin();
    let old_mode = shell.mode;
    shell.mode = ShellMode::Shell;
    let changed_screen = if let Some(rest) = input.strip_prefix("killprocess ") {
        kill_process(rest, shell);
        false
    } else if input == "killprocess" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>", "Usage: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>")));
        false
    } else if let Some(rest) = input.strip_prefix("fault ") {
        fault_cmd(rest);
        false
    } else if input == "fault" {
        fault_usage();
        false
    } else if input == "crash" || input == "bs" || input == "bluescreen" {
        kernel_fault_bluescreen("MANUAL_TEST_CRASH");
        false
    } else if let Some(rest) = input.strip_prefix("enduserprofile ") {
        enduserprofile_cmd(rest, shell);
        false
    } else if input == "enduserprofile" {
        enduserprofile_cmd("", shell);
        false
    } else {
        run_script_command(input, shell)
    };
    let mut captured = [0u8; DESKTOP_CAPTURE_CAP];
    let (cap_len, clear_requested) = console::capture_end(&mut captured);
    if shell.mode == ShellMode::Editor {
        shell.mode = ShellMode::Desktop;
    } else if shell.mode == ShellMode::Tetris {
        shell.mode = ShellMode::Desktop;
        desktop_open_tetris(shell);
    } else {
        shell.mode = old_mode;
    }

    if clear_requested {
        shell.desktop.windows[i].line_count = 0;
        shell.desktop.windows[i].line_lens.fill(0);
        shell.desktop.windows[i].lines.fill([0; DESKTOP_LINE_CAP]);
    }
    let print_width = desktop_terminal_inner_width(&shell.desktop.windows[i]);
    desktop_push_captured_output(&mut shell.desktop.windows[i], &captured[..cap_len], print_width);
    if changed_screen && cap_len == 0 {
        desktop_window_push_line(&mut shell.desktop.windows[i], "Befehl hat eine grafische Ansicht angefordert.");
    }
}













fn browser_set_status(win: &mut DesktopWindow, msg: &str) {
    win.editor_status.fill(0);
    let bytes = msg.as_bytes();
    let len = bytes.len().min(win.editor_status.len());
    win.editor_status[..len].copy_from_slice(&bytes[..len]);
    win.editor_status_len = len;
}

fn desktop_browser_set_address(win: &mut DesktopWindow, address: &str) {
    desktop_browser_set_address_bytes(win, address.as_bytes());
}

fn desktop_browser_set_address_bytes(win: &mut DesktopWindow, bytes: &[u8]) {
    win.editor_view_line=0; // A navigation changes documents; DOM updates do not.
    win.input.fill(0);
    let len = bytes.len().min(win.input.len());
    win.input[..len].copy_from_slice(&bytes[..len]);
    win.input_len = len;
    win.cursor = len;
}

fn desktop_browser_go(shell: &mut Shell, idx: usize) {
    if idx >= shell.desktop.windows.len() || shell.desktop.windows[idx].kind != DesktopWindowKind::Browser { return; }
    let len = shell.desktop.windows[idx].input_len.min(shell.desktop.windows[idx].input.len());
    let mut address = [0u8; DESKTOP_INPUT_CAP];
    address[..len].copy_from_slice(&shell.desktop.windows[idx].input[..len]);
    let url = core::str::from_utf8(&address[..len]).unwrap_or("");
    let result = crate::browser::queue_navigate(url);
    shell.desktop.windows[idx].ui_page=if url.eq_ignore_ascii_case("about:parsertest"){1}else{0};
    let mut normalized = [0u8; DESKTOP_INPUT_CAP];
    let n = crate::browser::current_copy(&mut normalized);
    if n > 0 { desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx], &normalized[..n]); }
    shell.desktop.windows[idx].shell_scroll = 0;
    browser_set_status(&mut shell.desktop.windows[idx], crate::browser::navigation_message(result, LANG_US.load(Ordering::SeqCst)));
    if result==crate::browser::NavigationResult::StartFailed{
        let mut err=[0u8;96];let en=crate::webaccess::error_copy(&mut err);if en>0{if let Ok(msg)=core::str::from_utf8(&err[..en]){browser_set_status(&mut shell.desktop.windows[idx],msg);}}
    }
    desktop_mark_window_dirty(shell, idx);
}

fn desktop_browser_google_basic_mode(url:&mut [u8;256], len:&mut usize){
    let n=(*len).min(url.len());let b=&url[..n];
    let google=b.windows(7).any(|w|w.eq_ignore_ascii_case(b"google."));let search=b.windows(7).any(|w|w.eq_ignore_ascii_case(b"/search"));if !google||!search{return;}
    // Prefer Google's server-rendered Web result mode to avoid the JS-heavy shell.
    let mut p=n;for (key,val) in [(&b"gbv="[..],&b"gbv=1"[..]),(&b"udm="[..],&b"udm=14"[..]),(&b"hl="[..],&b"hl=de"[..]),(&b"num="[..],&b"num=20"[..]),(&b"filter="[..],&b"filter=0"[..]),(&b"pws="[..],&b"pws=0"[..]),(&b"nfpr="[..],&b"nfpr=1"[..])]{
        if url[..p].windows(key.len()).any(|w|w.eq_ignore_ascii_case(key)){continue;}let sep=if url[..p].contains(&b'?'){b'&'}else{b'?'};if p+1+val.len()>url.len(){break;}url[p]=sep;p+=1;url[p..p+val.len()].copy_from_slice(val);p+=val.len();
    }*len=p;
}

fn desktop_browser_form_activate(shell:&mut Shell,idx:usize){
    if idx>=shell.desktop.windows.len(){return;}
    let a=crate::webaccess::form_activate();
    desktop_browser_dispatch(shell,idx,a);
}
fn desktop_browser_dispatch(shell:&mut Shell,idx:usize,a:crate::browser_forms::ControlAction){
    use crate::browser_forms::ActionKind;
    match a.kind{
        ActionKind::None=>browser_set_status(&mut shell.desktop.windows[idx],tr("Formular-Steuerelement aktiviert.","Form control activated.")),
        ActionKind::Navigate=>{
            let mut url=[0u8;256];if let Some(n)=crate::browser::resolve_url(&a.data[..a.len],&mut url){if let Ok(t)=core::str::from_utf8(&url[..n]){let r=crate::browser::queue_navigate(t);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],&url[..n]);browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Ungueltiger Link.","Invalid link."));}}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Link konnte nicht aufgeloest werden.","Could not resolve link."));}
        }
        ActionKind::Download=>{
            let mut url=[0u8;256];if let Some(n)=crate::browser::resolve_url(&a.data[..a.len],&mut url){if let Ok(t)=core::str::from_utf8(&url[..n]){match crate::browser_downloads::download_https(t,None){Ok(_)=>browser_set_status(&mut shell.desktop.windows[idx],tr("Download gespeichert: /USER/DESKTOP/Downloads","Download saved: /USER/DESKTOP/Downloads")),Err(_)=>browser_set_status(&mut shell.desktop.windows[idx],tr("Download fehlgeschlagen (HTTPS erforderlich).","Download failed (HTTPS required).")),}}}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Download-Link ungueltig.","Invalid download link."));}
        }
        ActionKind::SubmitGet=>{
            let mut base=[0u8;256];if let Some(n)=crate::browser::resolve_url(&a.data[..a.len],&mut base){let mut url=[0u8;256];let mut p=n.min(url.len());url[..p].copy_from_slice(&base[..p]);if a.body_len>0&&p<url.len(){let sep=if base[..n].contains(&b'?'){b'&'}else{b'?'};url[p]=sep;p+=1;if a.body_len>url.len().saturating_sub(p){browser_set_status(&mut shell.desktop.windows[idx],"Search/form URL too long");desktop_mark_window_dirty(shell,idx);return;}let q=a.body_len;url[p..p+q].copy_from_slice(&a.body[..q]);p+=q;}desktop_browser_google_basic_mode(&mut url,&mut p);if let Ok(t)=core::str::from_utf8(&url[..p]){
                if crate::browser::chatgpt_dpu_action(t){
                    let r=crate::browser::queue_chatgpt_compat(&a.body[..a.body_len]);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],b"https://chatgpt.com/");browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));
                }else{let r=crate::browser::queue_navigate(t);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],&url[..p]);browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));}
            }}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Formular-Action ungueltig.","Invalid form action."));}
        }
        ActionKind::SubmitPost=>{
            let mut url=[0u8;256];if let Some(n)=crate::browser::resolve_url(&a.data[..a.len],&mut url){if let Ok(t)=core::str::from_utf8(&url[..n]){
                if crate::browser::chatgpt_dpu_action(t){let r=crate::browser::queue_chatgpt_compat(&a.body[..a.body_len]);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],b"https://chatgpt.com/");browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));}else{let r=crate::browser::queue_post(t,&a.body[..a.body_len]);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],&url[..n]);browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));}
            }}else{browser_set_status(&mut shell.desktop.windows[idx],tr("POST-Action ungueltig.","Invalid POST action."));}
        }
        ActionKind::SubmitMultipart=>{
            let mut url=[0u8;256];if let Some(post)=crate::browser_upload::take_post(){if let Some(n)=crate::browser::resolve_url(&a.data[..a.len],&mut url){if let Ok(t)=core::str::from_utf8(&url[..n]){
                let r=crate::browser::queue_post_typed(t,&post.body,&post.content_type);desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx],&url[..n]);browser_set_status(&mut shell.desktop.windows[idx],crate::browser::navigation_message(r,LANG_US.load(Ordering::SeqCst)));
            }}}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Upload/Formular zu gross oder unvollstaendig.","Upload/form is too large or incomplete."));}
        }
        ActionKind::ChooseFile=>{crate::browser_upload::begin(a.body_len as u16);desktop_open_file_picker(shell);if let Some(pi)=shell.desktop.active{if shell.desktop.windows[pi].kind==DesktopWindowKind::FilePicker{shell.desktop.windows[pi].ui_page=90;browser_set_status(&mut shell.desktop.windows[idx],tr("Datei im Explorer waehlen und oeffnen.","Choose a file in Explorer and open it."));}}}
        ActionKind::Video=>{match crate::webaccess::video_open_node(a.body_len as u16){Ok(())=>browser_set_status(&mut shell.desktop.windows[idx],tr("Video wird geladen.","Video queued/loading.")),Err(e)=>browser_set_status(&mut shell.desktop.windows[idx],e)}}
        ActionKind::MediaToggle=>{if crate::media::loading(){browser_set_status(&mut shell.desktop.windows[idx],"VIDEO: preload running");}else if crate::media::active(){crate::media::toggle();browser_set_status(&mut shell.desktop.windows[idx],if crate::media::playing(){"PLAY"}else{"PAUSE"});}else{match crate::webaccess::video_open_node(a.body_len as u16){Ok(())=>browser_set_status(&mut shell.desktop.windows[idx],"PLAY: Video wird geladen."),Err(e)=>browser_set_status(&mut shell.desktop.windows[idx],e)}}}
        ActionKind::MediaFullscreen=>{if crate::media::active(){crate::media::toggle_fullscreen();browser_set_status(&mut shell.desktop.windows[idx],"FULLSCREEN");}else{crate::media::request_fullscreen_after_open();match crate::webaccess::video_open_node(a.body_len as u16){Ok(())=>browser_set_status(&mut shell.desktop.windows[idx],"FULLSCREEN: Video wird geladen."),Err(e)=>browser_set_status(&mut shell.desktop.windows[idx],e)}}}
        ActionKind::MediaSeekBack=>{if crate::media::active(){crate::media::seek_delta(-10_000);}else{crate::media::request_seek_after_open(0);let _=crate::webaccess::video_open_node(a.body_len as u16);}browser_set_status(&mut shell.desktop.windows[idx],"VIDEO -10s");}
        ActionKind::MediaSeekForward=>{if crate::media::active(){crate::media::seek_delta(10_000);}else{crate::media::request_seek_after_open(10_000);let _=crate::webaccess::video_open_node(a.body_len as u16);}browser_set_status(&mut shell.desktop.windows[idx],"VIDEO +10s");}
        ActionKind::Handler=>{}
    }
    fluent_sync_browser_alert(shell);
    desktop_mark_window_dirty(shell,idx);
}

fn desktop_browser_toolbar_click(shell: &mut Shell, idx: usize, mx: usize) -> bool {
    if idx >= shell.desktop.windows.len() || shell.desktop.windows[idx].kind != DesktopWindowKind::Browser { return false; }
    let left = shell.desktop.windows[idx].x.saturating_add(1);
    let mut url = [0u8; DESKTOP_INPUT_CAP];

    if mx >= left && mx < left.saturating_add(4) {
        if let Some(n) = crate::browser::back_queued(&mut url) {
            desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx], &url[..n]);
            browser_set_status(&mut shell.desktop.windows[idx], tr("Zurueck: Navigation gestartet.", "Back: navigation started."));
        } else { browser_set_status(&mut shell.desktop.windows[idx], tr("Kein vorheriger Verlaufseintrag.", "No previous history entry.")); }
    } else if mx >= left.saturating_add(5) && mx < left.saturating_add(9) {
        if let Some(n) = crate::browser::forward_queued(&mut url) {
            desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx], &url[..n]);
            browser_set_status(&mut shell.desktop.windows[idx], tr("Vor: Navigation gestartet.", "Forward: navigation started."));
        } else { browser_set_status(&mut shell.desktop.windows[idx], tr("Kein naechster Verlaufseintrag.", "No next history entry.")); }
    } else if mx >= left.saturating_add(10) && mx < left.saturating_add(18) {
        if let Some(n) = crate::browser::reload_queued(&mut url) {
            desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx], &url[..n]);
            browser_set_status(&mut shell.desktop.windows[idx], tr("Seite wird neu geladen.", "Reloading page."));
        } else { browser_set_status(&mut shell.desktop.windows[idx], tr("Noch keine Seite zum Neuladen.", "No page to reload yet.")); }
    } else if mx >= left.saturating_add(19) && mx < left.saturating_add(25) {
        let result = crate::browser::home(&mut url);
        let n = crate::browser::current_copy(&mut url);
        if n > 0 { desktop_browser_set_address_bytes(&mut shell.desktop.windows[idx], &url[..n]); }
        browser_set_status(&mut shell.desktop.windows[idx], crate::browser::navigation_message(result, LANG_US.load(Ordering::SeqCst)));
    } else if mx >= left.saturating_add(26) && mx < left.saturating_add(31) {
        desktop_browser_go(shell, idx);
    } else if mx >= left.saturating_add(32) && mx < left.saturating_add(38) {
        crate::browser::stop();
        browser_set_status(&mut shell.desktop.windows[idx], tr("Navigation gestoppt.", "Navigation stopped."));
    } else if mx >= left.saturating_add(39) && mx < left.saturating_add(44) {
        shell.desktop.windows[idx].shell_scroll = 1;
        shell.desktop.windows[idx].editor_view_line = 0;
        browser_set_status(&mut shell.desktop.windows[idx], tr("RAW: unveraenderte TCP/HTTP-Antwort.", "RAW: unchanged TCP/HTTP response."));
    } else if mx >= left.saturating_add(45) && mx < left.saturating_add(50) {
        shell.desktop.windows[idx].shell_scroll = 2;
        shell.desktop.windows[idx].editor_view_line = 0;
        browser_set_status(&mut shell.desktop.windows[idx], tr("SRC: originaler HTML/Text-Quellcode.", "SRC: original HTML/text source."));
    } else if mx >= left.saturating_add(51) && mx < left.saturating_add(61) {
        desktop_browser_set_address(&mut shell.desktop.windows[idx], crate::browser::HTTP_TEST_URL);
        desktop_browser_go(shell, idx);
    } else if mx >= left.saturating_add(62) && mx < left.saturating_add(68) {
        match crate::browser_downloads::save_current() {
            Ok(info)=>{let _=info;browser_set_status(&mut shell.desktop.windows[idx],tr("Download gespeichert: /USER/DESKTOP/Downloads","Download saved: /USER/DESKTOP/Downloads"));},
            Err(_)=>browser_set_status(&mut shell.desktop.windows[idx],tr("Download fehlgeschlagen oder kein Dokument bereit.","Download failed or no document ready.")),
        }
    } else if mx >= left.saturating_add(69) && mx < left.saturating_add(76) {
        shell.desktop.windows[idx].ui_page=if shell.desktop.windows[idx].ui_page==1{0}else{1};
        if shell.desktop.windows[idx].ui_page==1{browser_set_status(&mut shell.desktop.windows[idx],tr("FORM-Modus: NEXT/Oben/Unten waehlt, Enter/ACT aktiviert.","FORM mode: NEXT/Up/Down selects, Enter/ACT activates."));}else{browser_set_status(&mut shell.desktop.windows[idx],tr("Adressmodus aktiv.","Address mode active."));}
    } else if mx >= left.saturating_add(77) && mx < left.saturating_add(84) {
        shell.desktop.windows[idx].ui_page=1;let _=crate::webaccess::form_focus_next();browser_set_status(&mut shell.desktop.windows[idx],tr("Naechstes Formularelement.","Next form control."));
    } else if mx >= left.saturating_add(85) && mx < left.saturating_add(91) {
        shell.desktop.windows[idx].ui_page=1;desktop_browser_form_activate(shell,idx);
    } else if mx >= left.saturating_add(92) && mx < left.saturating_add(99) {
        desktop_browser_set_address(&mut shell.desktop.windows[idx], crate::browser::PARSER_TEST_URL);
        desktop_browser_go(shell,idx);
        shell.desktop.windows[idx].ui_page=1;
        browser_set_status(&mut shell.desktop.windows[idx],tr("Parser-Test geladen: FORM/NEXT/ACT benutzen.","Parser test loaded: use FORM/NEXT/ACT."));
    } else if mx>=left.saturating_add(100)&&mx<left.saturating_add(107){
        if crate::media::active(){crate::media::toggle();browser_set_status(&mut shell.desktop.windows[idx],if crate::media::playing(){"VIDEO: PLAY"}else{"VIDEO: PAUSE"});}
        else{match crate::webaccess::open_page_video(){Ok(())=>browser_set_status(&mut shell.desktop.windows[idx],"VIDEO: preload queued"),Err(e)=>browser_set_status(&mut shell.desktop.windows[idx],e)}}
    } else {
        return false;
    }
    desktop_mark_window_dirty(shell, idx);
    true
}

fn draw_browser_number(mut col: usize, row: usize, right: usize, value: usize) -> usize {
    let mut tmp = [0u8; 16];
    if let Some(v) = u32_to_ascii(value.min(u32::MAX as usize) as u32, &mut tmp) {
        col = draw_text_limited(col, row, right, v);
    }
    col
}

fn draw_browser_ip(mut col: usize, row: usize, right: usize, ip: [u8; 4]) -> usize {
    let mut i = 0usize;
    while i < 4 && col <= right {
        let mut tmp = [0u8; 16];
        if let Some(v) = u32_to_ascii(ip[i] as u32, &mut tmp) {
            col = draw_text_limited(col, row, right, v);
        }
        if i < 3 { col = draw_text_limited(col, row, right, "."); }
        i += 1;
    }
    col
}

/// Render a text-safe preview while keeping WebAccess' stored RAW bytes untouched.
/// CR/LF become visual line breaks; non-printable bytes are shown as '.'.
fn render_browser_stream(left: usize, mut row: usize, right: usize, bottom: usize, view: u8, skip_lines: usize) -> usize {
    if left > right || row > bottom { return row; }
    let mut offset = 0usize;
    let total = match view {1=>crate::webaccess::raw_len(),2=>crate::webaccess::body_len(),_=>crate::webaccess::preview_len()};
    let mut src = [0u8; 256];
    let width = right.saturating_sub(left).saturating_add(1).max(1);
    let mut logical_line = 0usize;
    let mut logical_col = 0usize;
    let mut col = left;
    while offset < total && row <= bottom {
        let want = (total - offset).min(src.len());
        let got = match view {
            1=>crate::webaccess::raw_copy(offset, &mut src[..want]),
            2=>crate::webaccess::body_copy(offset, &mut src[..want]),
            _=>crate::webaccess::preview_copy(offset, &mut src[..want]),
        };
        if got == 0 { break; }
        let mut i = 0usize;
        while i < got && row <= bottom {
            let b = src[i];
            if b == b'\r' {
                // CR is paired with LF in HTTP and is intentionally not drawn.
            } else if b == b'\n' {
                logical_line = logical_line.saturating_add(1);
                logical_col = 0;
                if logical_line > skip_lines {
                    row = row.saturating_add(1);
                    col = left;
                }
            } else {
                if logical_col >= width {
                    logical_line = logical_line.saturating_add(1);
                    logical_col = 0;
                    if logical_line > skip_lines {
                        row = row.saturating_add(1);
                        col = left;
                        if row > bottom { break; }
                    }
                }
                if logical_line >= skip_lines {
                    let ch = if b == b'\t' { ' ' } else if (0x20..=0x7e).contains(&b) { b as char } else { '.' };
                    console::set_cell(col, row, Some(ch));
                    col = col.saturating_add(1);
                }
                logical_col = logical_col.saturating_add(1);
            }
            i += 1;
        }
        offset += got;
    }
    if offset < total && row <= bottom {
        let _ = draw_text_limited(left, bottom, right, tr("...[weiter scrollen]", "...[scroll for more]"));
        bottom
    } else {
        row
    }
}


fn render_browser_visual(left:usize,row:usize,right:usize,bottom:usize,skip_lines:usize)->bool{
    let total=crate::browser_engine::visual_len();if total==0{return false;}
    let x=left.saturating_mul(8);let mut y=row.saturating_mul(16);let bottom_px=bottom.saturating_add(1).saturating_mul(16);let width_px=right.saturating_sub(left).saturating_add(1).saturating_mul(8);
    let mut i=skip_lines.min(total);let mut buf=[0u8;512];
    while i<total{
        if let Some((node,iw,ih))=crate::browser_engine::visual_image(i){
            if iw>0&&ih>0{let dw=iw.min(width_px).max(1);let dh=ih.saturating_mul(dw)/iw.max(1);if y.saturating_add(dh)>bottom_px{break;}let _=crate::browser_images::draw(node,x,y,dw,dh);y=y.saturating_add(dh).saturating_add(8);i+=1;continue;}
        }
        let Some((n,scale,color,style))=crate::browser_engine::visual_copy(i,&mut buf)else{break;};let sc=(scale as usize).clamp(1,3);let line_h=16usize.saturating_mul(sc).saturating_add(4);if y.saturating_add(line_h)>bottom_px{break;}
        let cap=(width_px/(8*sc)).max(1);let mut start=0;
        while start<n&&y+line_h<=bottom_px{let end=crate::browser_engine::wrapped_end(&buf[..n],start,cap);let text=core::str::from_utf8(&buf[start..end]).unwrap_or("");console::gfx_draw_text_rgb(x,y,sc,text,color[0],color[1],color[2]);if style&8!=0{console::gfx_draw_text_rgb(x+1,y,sc,text,color[0],color[1],color[2]);}let q=text.chars().count();if style&2!=0{console::gfx_draw_line_rgb(x as isize,(y+line_h-3)as isize,(x+q*8*sc)as isize,(y+line_h-3)as isize,color[0],color[1],color[2]);}if style&4!=0{console::gfx_draw_line_rgb(x as isize,(y+line_h/2)as isize,(x+q*8*sc)as isize,(y+line_h/2)as isize,color[0],color[1],color[2]);}y+=line_h;start=end;}
        i+=1;
    }
    true
}

fn render_window_browser(win: &DesktopWindow, left: usize, top: usize, right: usize, bottom: usize, active: bool) {
    if right <= left || bottom <= top { return; }
    gui_clear_text_rect(left, top, right.saturating_sub(left).saturating_add(1), bottom.saturating_sub(top).saturating_add(1));

    gui_draw_button(left, top, 4, "<");
    gui_draw_button(left + 5, top, 4, ">");
    gui_draw_button(left + 10, top, 8, tr("Neu", "Reload"));
    gui_draw_button(left + 19, top, 6, "Home");
    gui_draw_button(left + 26, top, 5, "Go");
    gui_draw_button(left + 32, top, 6, "Stop");
    gui_draw_button(left + 39, top, 5, "RAW");
    gui_draw_button(left + 45, top, 5, "SRC");
    gui_draw_button(left + 51, top, 10, "HTTP Test");
    gui_draw_button(left + 62, top, 6, "DL");
    gui_draw_button(left + 69, top, 7, "FORM");
    gui_draw_button(left + 77, top, 7, "NEXT");
    gui_draw_button(left + 85, top, 6, "ACT");
    gui_draw_button(left + 92, top, 7, "PTEST");
    if left+106<=right{gui_draw_button(left+100,top,7,"VIDEO");}

    let address_row = top + 2;
    let mut col = draw_text_limited(left, address_row, right, if win.ui_page==1{tr("FORM | Adresse: ","FORM | Address: ")}else{tr("Adresse: ", "Address: ")});
    let cursor_visual = win.cursor.min(win.input_len);
    col = draw_utf8_bytes_with_cursor(col, address_row, right, &win.input, win.input_len, cursor_visual, active && win.ui_page==0);
    let _ = col;

    let net = crate::ntwdrv::status();
    let stack = crate::networkhandle::status();
    let view = win.shell_scroll;
    let mut row = top + 4;

    if view == 1 {
        if row <= bottom {
            let mut c = draw_text_limited(left, row, right, "RAW RESPONSE: ");
            c = draw_browser_number(c, row, right, crate::webaccess::raw_len());
            let _ = draw_text_limited(c, row, right, tr(" Bytes - UNGEPARST / unveraendert gespeichert", " bytes - UNPARSED / stored unchanged"));
            row += 2;
        }
        if crate::webaccess::raw_len() == 0 {
            if row <= bottom { draw_text_limited(left, row, right, tr("Noch keine TCP/HTTP-Daten empfangen.", "No TCP/HTTP bytes received yet.")); }
        } else {
            let _ = render_browser_stream(left, row, right, bottom, 1, win.editor_view_line);
        }
        return;
    }

    if view == 2 {
        let meta = crate::webaccess::meta();
        if row <= bottom {
            let mut c = draw_text_limited(left, row, right, "DOCUMENT SOURCE: ");
            if meta.parsed {
                c = draw_text_limited(c, row, right, "status=");
                c = draw_browser_number(c, row, right, meta.status_code as usize);
                c = draw_text_limited(c, row, right, " body=");
                c = draw_browser_number(c, row, right, meta.body_len);
                let _ = draw_text_limited(c, row, right, " B");
            } else {
                let _ = draw_text_limited(c, row, right, tr("HTTP-Body noch nicht bereit", "HTTP body not ready yet"));
            }
            row += 1;
        }
        if row <= bottom {
            let mut ct=[0u8;192];
            let n=crate::webaccess::content_type_copy(&mut ct);
            let mut c=draw_text_limited(left,row,right,"Content-Type: ");
            if n>0 { draw_bytes_at(c,row,&ct,n.min(right.saturating_sub(c).saturating_add(1))); }
            else { let _=draw_text_limited(c,row,right,"-"); }
            row += 1;
        }
        if row <= bottom {
            let mut loc=[0u8;192];
            let n=crate::webaccess::location_copy(&mut loc);
            if n>0 {
                let c=draw_text_limited(left,row,right,"Location: ");
                draw_bytes_at(c,row,&loc,n.min(right.saturating_sub(c).saturating_add(1)));
                row += 1;
            }
        }
        if row <= bottom { draw_text_limited(left,row,right,tr("BODY/SOURCE (Parser-Engine aktiv):","BODY/SOURCE (parser engine active):")); row += 1; }
        if meta.parsed && meta.body_len>0 { let _=render_browser_stream(left,row,right,bottom,2, win.editor_view_line); }
        else if row<=bottom { draw_text_limited(left,row,right,tr("Noch kein fertiger HTTP-Body vorhanden.","No completed HTTP body available yet.")); }
        return;
    }

    // Primary tab uses the bounded visual HTML/CSS renderer. RAW/SRC keep the
    // byte/text diagnostics so parser bugs remain inspectable.
    if crate::browser::document_ready() {
        let meta=crate::webaccess::meta();
        if row<=bottom {
            let mut c=draw_text_limited(left,row,right,"PAGE | HTTP ");
            c=draw_browser_number(c,row,right,meta.status_code as usize);
            c=draw_text_limited(c,row,right," | DOM/CSS visual | controls=");
            c=draw_browser_number(c,row,right,crate::webaccess::form_count());
            let(img_ok,img_fail,_)=crate::browser_images::stats();c=draw_text_limited(c,row,right," | img=");c=draw_browser_number(c,row,right,img_ok);if img_fail>0{c=draw_text_limited(c,row,right,"/");c=draw_browser_number(c,row,right,img_fail);}
            c=draw_text_limited(c,row,right," | redir=");let _=draw_browser_number(c,row,right,crate::browser::redirect_count() as usize);row+=1;
            if row<=bottom&&win.editor_status_len>0{draw_bytes_at(left,row,&win.editor_status,win.editor_status_len.min(right.saturating_sub(left).saturating_add(1)));}
            else if row<=bottom&&meta.status_code>=400{let _=draw_text_limited(left,row,right,"HTTP error: check RAW/SRC; webstatus for details");}
            row+=1;
        }
        if row<=bottom && !render_browser_visual(left,row,right,bottom,win.editor_view_line) {
            let _=render_browser_stream(left,row,right,bottom,0,win.editor_view_line);
        }
        if crate::media::active()&&!crate::media::fullscreen(){let px=left*8;let py=(top+6)*16;let pw=right.saturating_sub(left).saturating_add(1)*8;let ph=bottom.saturating_sub(top+6).saturating_add(1)*16;if ph>100{crate::media::draw_embedded(px,py,pw,ph);}}
        return;
    }
    if row <= bottom {
        let hw = if !net.detected { tr("Ethernet: Controller noch nicht erkannt; ntw rescan verfuegbar", "Ethernet: controller not detected yet; ntw rescan available") }
            else if !net.supported { tr("Ethernet: Controller erkannt, Treiber fehlt", "Ethernet: controller detected, driver missing") }
            else if !net.initialized { tr("Ethernet: Treiber-Init nicht bereit", "Ethernet: driver init not ready") }
            else if !net.dma_ready { tr("Ethernet: RX/TX DMA NICHT bereit", "Ethernet: RX/TX DMA NOT ready") }
            else if net.link_up { tr("Ethernet: Link UP | RX/TX DMA READY", "Ethernet: link UP | RX/TX DMA READY") }
            else { tr("Ethernet: Link DOWN | DMA bereit", "Ethernet: link DOWN | DMA ready") };
        draw_text_limited(left, row, right, hw);
        row += 1;
    }
    if row <= bottom {
        let mut c=draw_text_limited(left,row,right,"IPv4/DHCP: ");
        c=draw_text_limited(c,row,right,crate::networkhandle::dhcp_state_name(stack.dhcp_state));
        if stack.configured {
            c=draw_text_limited(c,row,right," | IP ");
            let _=draw_browser_ip(c,row,right,stack.ip);
        }
        row += 1;
    }
    if row <= bottom {
        let mut c=draw_text_limited(left,row,right,tr("Netzwerk: Ethernet+ARP+IPv4+ICMP+UDP+DHCP+DNS+TCP", "Network: Ethernet+ARP+IPv4+ICMP+UDP+DHCP+DNS+TCP"));
        let _=c;
        row += 1;
    }
    if row <= bottom {
        let mut c=draw_text_limited(left,row,right,"WebAccess: ");
        c=draw_text_limited(c,row,right,crate::webaccess::state_text());
        let phase=crate::webaccess::tls_phase_text();if phase!="IDLE"{c=draw_text_limited(c,row,right," | TLS ");c=draw_text_limited(c,row,right,phase);}
        c=draw_text_limited(c,row,right," | RAW ");
        c=draw_browser_number(c,row,right,crate::webaccess::raw_len());
        let _=draw_text_limited(c,row,right," B");
        row += 1;
    }
    if row<=bottom && crate::webaccess::tls_phase_text()!="IDLE" {
        let (rx,tx)=crate::tls_transport::byte_counts();
        let c=draw_text_limited(left,row,right,"TLS bytes RX/TX: ");
        let c=draw_browser_number(c,row,right,rx);let c=draw_text_limited(c,row,right," / ");draw_browser_number(c,row,right,tx);row+=1;
    }
    if row<=bottom&&crate::webaccess::tls_phase_text()!="IDLE"{
        let mut detail=[0u8;160];let n=crate::tls_verify::detail_copy(&mut detail);
        if n>0{let c=draw_text_limited(left,row,right,"TLS detail: ");draw_text_limited(c,row,right,core::str::from_utf8(&detail[..n]).unwrap_or("?"));row+=1;}
    }
    let transport_error=crate::tls_transport::last_error();
    if row<=bottom&&!transport_error.is_empty()&&crate::webaccess::tls_phase_text()!="IDLE"{
        let c=draw_text_limited(left,row,right,"TCP: ");draw_text_limited(c,row,right,transport_error);row+=1;
    }
    if row <= bottom {
        let meta=crate::webaccess::meta();
        let mut c=draw_text_limited(left,row,right,"Browser: ");
        if crate::browser::navigation_active() {
            c=draw_text_limited(c,row,right,tr("LAEDT", "LOADING"));
        } else if crate::browser::document_ready() {
            c=draw_text_limited(c,row,right,"DOCUMENT READY | HTTP ");
            c=draw_browser_number(c,row,right,meta.status_code as usize);
            c=draw_text_limited(c,row,right," | ");
            c=draw_browser_number(c,row,right,meta.body_len);
            let _=draw_text_limited(c,row,right," B");
        } else {
            let _=draw_text_limited(c,row,right,crate::webaccess::state_text());
        }
        row += 1;
    }
    if row <= bottom {
        draw_text_limited(left,row,right,tr("Browserkern: Verlauf + Back/Forward + Reload + Redirects + Stop + Source", "Browser core: history + back/forward + reload + redirects + stop + source"));
        row += 1;
    }
    if row <= bottom {
        draw_text_limited(left,row,right,tr("HTML/DOM/Basic-CSS/KosmJS/HTTPS verfuegbar. Teste ntw status.", "HTML/DOM/basic CSS/KosmJS/HTTPS available. Check ntw status."));
        row += 2;
    }
    if row <= bottom {
        let mut c=draw_text_limited(left,row,right,tr("Status: ","Status: "));
        if win.editor_status_len>0 {
            draw_bytes_at(c,row,&win.editor_status,win.editor_status_len.min(right.saturating_sub(c).saturating_add(1)));
        } else {
            let _=draw_text_limited(c,row,right,tr("Bereit.","Ready."));
        }
    }
}

fn desktop_open_browser_window(shell: &mut Shell) {
    let mut slot = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open { slot = Some(i); break; }
        i += 1;
    }
    let Some(i) = slot else { return; };
    let task_id = desktop_alloc_task_id(shell);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Browser,
        x: 34 + i * 2,
        y: 4 + i,
        w: 78,
        h: 24,
        terminal_id: task_id,
        shell_scroll: 0,
        ..DesktopWindow::empty()
    };
    desktop_browser_set_address(&mut shell.desktop.windows[i], crate::browser::DEFAULT_URL);
    let result=crate::browser::navigate(crate::browser::DEFAULT_URL);
    browser_set_status(&mut shell.desktop.windows[i],crate::browser::navigation_message(result,LANG_US.load(Ordering::SeqCst)));
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}







fn desktop_resolve_path<'a>(shell: &Shell, path: &str, out: &'a mut [u8; PATH_LEN]) -> Option<&'a str> {
    let mut cwd_buf = [0u8; PATH_LEN];
    let cwd_len = desktop_cwd_copy(shell, &mut cwd_buf);
    let cwd = core::str::from_utf8(&cwd_buf[..cwd_len]).unwrap_or("/");
    resolve_path(cwd, path, out).ok()
}





fn render_explorer() {
    let mut cwd_buf = [0u8; PATH_LEN];
    let cwd_len = {
        let shell = SHELL.lock();
        if shell.mode != ShellMode::Explorer {
            return;
        }
        let len = shell.cwd_len.min(PATH_LEN);
        cwd_buf[..len].copy_from_slice(&shell.cwd[..len]);
        len
    };
    let cwd = core::str::from_utf8(&cwd_buf[..cwd_len]).unwrap_or("/");

    if !ensure_fs_ready() {
        return;
    }

    let mut entries = [NodeMeta {
        name: [0; PATH_LEN],
        len: 0,
        is_dir: false,
    }; EXPLORER_MAX_ENTRIES];
    let count = match storage::list_dir(cwd, &mut entries) {
        Ok(n) => n,
        Err(err) => {
            console::clear_screen();
            console::write_fmt(format_args!("Explorer-Fehler:\n"));
            fs_error(err);
            return;
        }
    };
    let (_, rows) = console::dimensions().unwrap_or((80, 25));
    let visible_rows = rows.saturating_sub(EXPLORER_TOP_ROWS).max(1);
    let (selected, scroll) = {
        let mut shell = SHELL.lock();
        if shell.mode != ShellMode::Explorer {
            return;
        }
        shell.explorer.list_len = count;
        if count == 0 {
            shell.explorer.selected = 0;
            shell.explorer.scroll = 0;
        } else if shell.explorer.selected >= count {
            shell.explorer.selected = count - 1;
        }
        if shell.explorer.selected < shell.explorer.scroll {
            shell.explorer.scroll = shell.explorer.selected;
        }
        if shell.explorer.selected >= shell.explorer.scroll + visible_rows {
            shell.explorer.scroll = shell.explorer.selected + 1 - visible_rows;
        }
        if shell.explorer.scroll > count.saturating_sub(visible_rows) {
            shell.explorer.scroll = count.saturating_sub(visible_rows);
        }
        (shell.explorer.selected, shell.explorer.scroll)
    };

    console::clear_screen();
    console::write_fmt(format_args!("KosmOS Explorer (Stufe 1)\n"));
    console::write_fmt(format_args!("Pfad: {cwd}\n"));
    console::write_fmt(format_args!("Pfeile: Auswahl | Enter: Ordner öffnen | Ctrl+H: zurück\n"));
    console::write_fmt(format_args!("----------------------------------------\n"));

    let mut row = 0usize;
    while row < visible_rows {
        let idx = scroll + row;
        if idx >= count {
            break;
        }
        let name = entry_name(&entries[idx].name);
        let selected_row = idx == selected;
        if entries[idx].is_dir {
            if selected_row {
                console::write_fmt(format_args!("> [D] {name}/\n"));
            } else {
                console::write_fmt(format_args!("  [D] {name}/\n"));
            }
        } else if selected_row {
            console::write_fmt(format_args!("> [F] {name} ({} B)\n", entries[idx].len));
        } else {
            console::write_fmt(format_args!("  [F] {name} ({} B)\n", entries[idx].len));
        }
        row += 1;
    }
}


fn desktop_battery_status_if_laptop() -> Option<(u8, bool)> {
    let state = crate::batteryhandle::refresh_cached();
    if let Some(percent) = state.percent {
        return Some((percent, state.charging));
    }
    None
}

fn desktop_is_vm() -> bool {
    matches!(
        cpuhandle::hypervisor_kind(),
        cpuhandle::HypervisorKind::Qemu | cpuhandle::HypervisorKind::Kvm | cpuhandle::HypervisorKind::VirtualBox
    )
}


fn desktop_should_show_battery_indicator() -> bool {
    let state = crate::batteryhandle::refresh_cached();
    desktop_is_vm() || state.present || state.percent.is_some()
}

fn update_power_save_from_battery(percent: u8, charging: bool) {
    BATTERY_LAST_PERCENT.store(percent as usize, Ordering::SeqCst);
    crate::batteryhandle::apply_power_rules(percent, charging);
    if crate::batteryhandle::power_save_active() {
        POWER_SAVE_MODE.store(true, Ordering::SeqCst);
        BATTERY_LOW_WARNED.store(true, Ordering::SeqCst);
    } else {
        POWER_SAVE_MODE.store(false, Ordering::SeqCst);
        if charging || percent > 25 || !crate::batteryhandle::power_save_threshold_enabled() {
            BATTERY_LOW_WARNED.store(false, Ordering::SeqCst);
        }
    }
}


fn battery_set_cmd(rest: &str) {
    let mut parts = rest.trim().split_whitespace();
    let first = parts.next().unwrap_or("");
    if first.eq_ignore_ascii_case("recognize") {
        crate::batteryhandle::set_recognize_mode();
        console::write_fmt(format_args!("Battery-Modus: recognize/echte Erkennung aktiv.\n"));
        let (_cols, rows) = console::dimensions().unwrap_or((80, 25));
        desktop_mark_dirty_line(desktop_taskbar_y(rows));
        return;
    }
    let pct_txt = first.trim_end_matches('%');
    let mut pct: u32 = 0;
    let mut ok = false;
    for b in pct_txt.bytes() {
        if b >= b'0' && b <= b'9' { ok = true; pct = pct.saturating_mul(10).saturating_add((b - b'0') as u32); }
        else { ok = false; break; }
    }
    if !ok {
        console::write_fmt(format_args!("Nutzung: battery set recognize oder battery set <xx%> <ticks>\n"));
        return;
    }
    let mut ticks: usize = 256;
    if let Some(t) = parts.next() {
        let mut n: usize = 0;
        let mut tok = false;
        for b in t.bytes() {
            if b >= b'0' && b <= b'9' { tok = true; n = n.saturating_mul(10).saturating_add((b - b'0') as usize); }
            else { break; }
        }
        if tok { ticks = n.max(1); }
    }
    let percent = pct.min(100) as u8;
    crate::batteryhandle::set_manual_percent(percent, ticks);
    console::write_fmt(format_args!("Battery-Manuell: {}% für {} Refreshes gesetzt.\n", percent, ticks));
    console::write_fmt(format_args!("Mit 'battery set recognize' zurück zur echten Erkennung.\n"));
    let (_cols, rows) = console::dimensions().unwrap_or((80, 25));
    desktop_mark_dirty_line(desktop_taskbar_y(rows));
}

fn power_save_mode_active() -> bool {
    POWER_SAVE_MODE.load(Ordering::SeqCst)
}

fn desktop_terminal_inner_width(win: &DesktopWindow) -> usize {
    let (cols, _rows) = console::dimensions().unwrap_or((80, 25));
    if !win.open || win.w < 4 || win.x >= cols {
        return 20;
    }
    let max_x = win.x.saturating_add(win.w).saturating_sub(1).min(cols.saturating_sub(1));
    let left = win.x.saturating_add(1);
    let right = max_x.saturating_sub(1);
    right.saturating_sub(left).saturating_add(1).max(1).min(DESKTOP_LINE_CAP - 1)
}

fn desktop_push_captured_output(win: &mut DesktopWindow, bytes: &[u8], print_width: usize) {
    // Store command output wrapped to the *current* shell-window width.
    // Wichtig: UTF-8 behalten. Alte Builds haben jedes Nicht-ASCII-Byte zu '?'
    // gemacht, dadurch wurde "verfügbar" im Desktop-Fenster zu "verf??gbar".
    let wrap = print_width.max(1).min(DESKTOP_LINE_CAP - 1);
    let mut line = [0u8; DESKTOP_LINE_CAP];
    let mut len = 0usize;
    let mut visible = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' {
            if len > 0 || b == b'\n' {
                let text = core::str::from_utf8(&line[..len]).unwrap_or("");
                desktop_window_push_line(win, text);
                line.fill(0);
                len = 0;
                visible = 0;
            }
            i += 1;
            continue;
        }

        let decoded = crate::text::decode_next(bytes, i).unwrap_or(crate::text::Utf8Char { ch: '?', byte_len: 1 });
        let mut tmp = [0u8; 4];
        let ch = match decoded.ch {
            'ä' | 'ö' | 'ü' | 'ß' | 'Ä' | 'Ö' | 'Ü' | '€' | '´' | '²' | '³' => decoded.ch,
            '–' | '—' => '-',
            '„' | '“' | '”' => '"',
            '‚' | '‘' | '’' => '\'',
            c if c.is_ascii() => c,
            _ => '?',
        };
        let enc = ch.encode_utf8(&mut tmp).as_bytes();
        if visible >= wrap || len + enc.len() >= DESKTOP_LINE_CAP {
            let text = core::str::from_utf8(&line[..len]).unwrap_or("");
            desktop_window_push_line(win, text);
            line.fill(0);
            len = 0;
            visible = 0;
        }
        let mut j = 0usize;
        while j < enc.len() && len < DESKTOP_LINE_CAP {
            line[len] = enc[j];
            len += 1;
            j += 1;
        }
        visible += 1;
        i = i.saturating_add(decoded.byte_len.max(1));
    }
    if len > 0 {
        let text = core::str::from_utf8(&line[..len]).unwrap_or("");
        desktop_window_push_line(win, text);
    }
}

fn desktop_open_file_picker(shell: &mut Shell) {
    let mut slot = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open { slot = Some(i); break; }
        i += 1;
    }
    let Some(i) = slot else { return; };
    let task_id = desktop_alloc_task_id(shell);
    let mut picker_path = [0u8; PATH_LEN];
    let cwd = cwd_str(shell);
    let plen = cwd.as_bytes().len().min(PATH_LEN);
    picker_path[..plen].copy_from_slice(&cwd.as_bytes()[..plen]);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::FilePicker,
        x: 46 + i * 2,
        y: 5 + i,
        w: 42,
        h: 18,
        terminal_id: task_id,
        editor_path: picker_path,
        editor_path_len: plen,
        shell_scroll: 0,
        ..DesktopWindow::empty()
    };
    desktop_refresh_file_count(shell);
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}


fn desktop_open_info_window(shell: &mut Shell) {
    let mut slot = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open { slot = Some(i); break; }
        i += 1;
    }
    let Some(i) = slot else { return; };
    let task_id = desktop_alloc_task_id(shell);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Info,
        x: 38 + i * 2,
        y: 4 + i,
        w: 72,
        h: 29,
        terminal_id: task_id,
        shell_scroll: 0,
        ..DesktopWindow::empty()
    };
    let perms_inf = shell.perms_inf;
    desktop_fill_info_window(&mut shell.desktop.windows[i], perms_inf);
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}

fn desktop_fill_info_window(win: &mut DesktopWindow, perms_inf: bool) {
    win.line_count = 0;
    win.shell_scroll = 0;
    desktop_window_push_line(win, "KosmOS v9");
    desktop_window_push_line(win, "================================");
    desktop_window_push_line(win, "Version: 9.2.5 / FluentWave + Yoshu");
    desktop_window_push_line(win, "Build: Installer v1 + XC v2-light + CoreSplit + GDT/Paging + Batterie");
    desktop_window_push_line(win, if load_start_mode_shell_only() { "Startmodus: Shell-only" } else { "Startmodus: Desktop" });
    desktop_window_push_line(win, "Bootpfade: BIOS und UEFI");
    desktop_window_push_line(win, "Aktiver Kernelstart: bootloader_api (sicherer Legacy-Pfad)");
    desktop_window_push_line(win, "SYSTEM/64: echter BIOS FileBoot-Versuch; Fallback bleibt bootloader_api");
    desktop_window_push_line(win, "FileBoot-Aktivierung: noch NICHT aktiv; Legacy-Fallback bleibt bootfaehig");
    desktop_window_push_line(win, "Architektur: 64-bit x86_64");
    desktop_window_push_u64(win,"ColorFusion drag cache bytes: ",crate::console::colorfusion_cache_bytes() as u64, " B");
    desktop_window_push_line(win,"Credits: /SYSTEM/credits.txt");
    let info = cpuhandle::info();
    desktop_window_push_line(win, "CPU-Hersteller:");
    desktop_window_push_line(win, info.vendor.friendly_name());
    let brand = core::str::from_utf8(&info.brand[..info.brand_len]).unwrap_or("CPU unbekannt");
    desktop_window_push_line(win, "CPU-Modell:");
    desktop_window_push_line(win, brand);
    desktop_window_push_u64(win, "Logische Kerne: ", info.logical_cores as u64, "");
    desktop_window_push_u64(win, "Aktive Kerne: ", info.active_cores as u64, "");
    desktop_window_push_line(win, if info.smp_enabled { "SMP: aktiv" } else { "SMP: Single-Core/Fallback" });
    desktop_window_push_line(win, if crate::smp::ap_idle_ready() { "SMP-Idle bereit: ja" } else { "SMP-Idle bereit: nein" });
    desktop_window_push_line(win, if info.smp_requested { "Multi-Core angefordert: ja" } else { "Multi-Core angefordert: nein" });
    desktop_window_push_line(win, if info.fallback_single_core { "AP-Start: stabiler Fallback" } else { "AP-Start: normal/guarded" });
    desktop_window_push_line(win, "Core-Aufgaben:");
    desktop_window_push_line(win, "Dynamische Verteilung: aktiv");
    if info.logical_cores <= 1 {
        desktop_window_push_line(win, "Kern 0: alles (Single-Core-Fallback)");
    } else if info.logical_cores == 2 {
        desktop_window_push_line(win, "Kern 0: Kernel, Input, Timer, FS");
        desktop_window_push_line(win, "Kern 1: GUI, Apps, .run/XC, Hintergrund");
    } else if info.logical_cores == 3 {
        desktop_window_push_line(win, "Kern 0: Kernel, Input, Timer");
        desktop_window_push_line(win, "Kern 1: GUI/Desktop");
        desktop_window_push_line(win, "Kern 2: FS, .run/XC, Hintergrund");
    } else if info.logical_cores == 4 {
        desktop_window_push_line(win, "Kern 0: Kernel/BSP, Interrupts/Input");
        desktop_window_push_line(win, "Kern 1: GUI/Desktop");
        desktop_window_push_line(win, "Kern 2: .run/XC/Apps, Boost");
        desktop_window_push_line(win, "Kern 3: Dateisystem/Speicher");
    } else {
        desktop_window_push_line(win, "Kern 0: Kernel/BSP");
        desktop_window_push_line(win, "Kern 1: GUI/Desktop");
        desktop_window_push_line(win, "Kern 2: .run/XC/Apps");
        desktop_window_push_line(win, "Kern 3: Dateisystem/Speicher");
        desktop_window_push_line(win, "Kern 4+: Input, Timer, Idle, Hintergrund");
    }
    desktop_window_push_line(win, "GDT:");
    desktop_window_push_line(win, crate::gdt::status_text());
    desktop_window_push_line(win, "Paging:");
    desktop_window_push_line(win, crate::paging::status_text());
    desktop_window_push_line(win, "Hypervisor:");
    desktop_window_push_line(win, info.hypervisor.friendly_name());
    if info.hypervisor_vendor_len > 0 {
        let hv = core::str::from_utf8(&info.hypervisor_vendor[..info.hypervisor_vendor_len]).unwrap_or("unbekannt");
        desktop_window_push_line(win, "Hypervisor-ID:");
        desktop_window_push_line(win, hv);
    }
    desktop_window_push_u64(win, "BSP APIC-ID: ", info.bsp_apic_id as u64, "");
    if let Some((px_w, px_h)) = console::pixel_dimensions() {
        desktop_window_push_u64(win, "Bildschirm Breite: ", px_w as u64, " px");
        desktop_window_push_u64(win, "Bildschirm Höhe: ", px_h as u64, " px");
    }
    if let Some((cols, rows)) = console::dimensions() {
        desktop_window_push_u64(win, "Text-Spalten: ", cols as u64, "");
        desktop_window_push_u64(win, "Text-Zeilen: ", rows as u64, "");
    }
    desktop_window_push_line(win, if console::desktop_backbuffer_available() {
        "GUI-Backbuffer: 16 MiB SoftwareFrameComposer aktiv"
    } else {
        "GUI-Backbuffer: direkter Fallback"
    });
    desktop_window_push_line(win, "Dateisystem:");
    desktop_window_push_line(win, storage::active_drive_name());
    let total = storage::CONFIGURED_STORAGE_BYTES;
    match storage::used_bytes() {
        Ok(used) => {
            let left = total.saturating_sub(used);
            desktop_window_push_u64(win, "Freier Speicher: ", left, " B");
            desktop_window_push_u64(win, "Freier Speicher: ", left / (1024 * 1024), " MiB");
            desktop_window_push_u64(win, "Storage gesamt: ", total / (1024 * 1024), " MiB");
        }
        Err(_) => desktop_window_push_line(win, "Freier Speicher: FS nicht bereit"),
    }
    desktop_window_push_line(win, if perms_inf { "Perms: inf" } else { "Perms: nom" });
    desktop_window_push_line(win, "VERSION: KosmOS v9.2.5 / FluentWave 5.0 ModernLight");
    desktop_window_push_line(win, if DESKTOP_BLACK_GUI.load(Ordering::SeqCst) { "Design: Dark" } else { "Design: Modern Light" });
    desktop_window_push_line(win, "UI: FluentWave, Light/Dark, Sidebar-Apps, Logo-Taskbar");
    desktop_window_push_line(win, "Settings: kategorisierte Seiten; Start und Kontextmenues nativ");
    if let Some((percent, charging)) = desktop_battery_status_if_laptop() {
        desktop_window_push_u64(win, "Batterie: ", percent as u64, if charging { "% / lädt" } else { "%" });
        desktop_window_push_line(win, if power_save_mode_active() { "Stromsparmodus: aktiv" } else { "Stromsparmodus: aus" });
        if crate::batteryhandle::critical_shutdown_pending() {
            desktop_window_push_line(win, "!!! AKKU KRITISCH: Shutdown in 1 Minute !!!");
        }
        if power_save_mode_active() {
            desktop_window_push_line(win, "Akku <= 25%: Idle-Kerne/Boost deaktiviert");
            desktop_window_push_line(win, "Unnötige Rollen werden auf aktive Kerne gelegt");
        }
    } else {
        if desktop_should_show_battery_indicator() {
            desktop_window_push_line(win, "Batterie-Erkennung: aktiv");
            if desktop_is_vm() {
                desktop_window_push_line(win, "Batterie: VM erkannt; Wert vom bisherigen Provider");
                desktop_window_push_line(win, "Taskleiste: Akku ... bis echter Wert gefunden");
            } else {
                desktop_window_push_line(win, "Akkuwert: Suche läuft / noch nicht verfügbar");
                desktop_window_push_line(win, "Taskleiste: Akku ... bis Wert gefunden");
            }
            desktop_window_push_line(win, "Quelle: Provider / VM / ACPI/AML-Suche");
            desktop_window_push_line(win, "Stromsparmodus: aus (wartet auf Prozentwert)");
            desktop_window_push_line(win, "Warnschwelle: 25%");
        } else {
            desktop_window_push_line(win, "Batterie: echter PC ohne Akku / nicht angezeigt");
            desktop_window_push_line(win, "Stromsparmodus: aus");
        }
    }
    desktop_window_push_line(win, "XC: aktiv (.XC, gui xc, run .XC)");
    desktop_window_push_line(win, "XC-GUI: Desktop-Fenster, Snake-Test, FS-Access");
    desktop_window_push_line(win, "Dateityp: .XC wird als [XC] angezeigt");
    desktop_window_push_line(win, "VERSION: KosmOS v9.2.5 / FluentWave 5.0 ModernLight RealGUI");
    desktop_window_push_line(win, "FULL redraw: first desktop load, language change, GUI type change, framebuffer change");
    desktop_window_push_line(win, "FULL redraw: restore/unmaximize from maximized or fullscreen window");
    desktop_window_push_line(win, "NO full redraw: typing, EDT single-char/line edit, normal click, cursor move");
    desktop_window_push_line(win, "NO full redraw: desktop file move, rename, XC tick/input, hover, press, dropdown");
    desktop_window_push_line(win, "Dropdowns: real local menu rectangles; Start/Settings/context menus stay GUI-native");
    desktop_window_push_line(win, "Window controls: vector minimize/maximize/close icons with local hover");
    desktop_window_push_line(win, "Buttons: ganzer Control-Hover, Schrift aus .075 unveraendert");
    desktop_window_push_line(win, "BIOS installer: boot support + SYSTEM/64 files (no raw kernel copy)");
    desktop_window_push_line(win, "Battery: einmal pro Sekunde; keine Firmware-Abfrage im Hit-Test");
}

fn render_window_info(win: &DesktopWindow, left: usize, top: usize, right: usize, bottom: usize) {
    if right <= left || bottom <= top { return; }
    gui_clear_text_rect(left,top,right.saturating_sub(left).saturating_add(1),bottom.saturating_sub(top).saturating_add(1));
    let available_pixels=right.saturating_sub(left).saturating_add(1).saturating_mul(8).saturating_sub(6);
    let mut row=top;
    let mut idx=win.shell_scroll;
    while idx<win.line_count && row<bottom {
        let len=win.line_lens[idx].min(DESKTOP_LINE_CAP);
        if let Ok(text)=core::str::from_utf8(&win.lines[idx][..len]) {
            let mut start=0usize;
            let mut pos=0usize;
            let mut used_px=0usize;
            for (byte,ch) in text.char_indices() {
                let char_w=crate::ui_font::advance(ch);
                if used_px+char_w>available_pixels && byte>start {
                    draw_ui_label_limited(left,row,right,&text[start..byte]);
                    row+=1;
                    if row>=bottom { break; }
                    start=byte;
                    used_px=0;
                }
                used_px=used_px.saturating_add(char_w);
                pos=byte+ch.len_utf8();
            }
            if row<bottom && start<pos { draw_ui_label_limited(left,row,right,&text[start..pos]); }
            else if row<bottom && text.is_empty() { /* intentionally empty line */ }
        }
        row+=1;
        idx+=1;
    }
    draw_ui_label_limited(left,bottom,right,tr("Info-App: System, CPU, Bildschirm, Speicher", "Info: System, CPU, display, storage"));
}

fn desktop_open_settings_window(shell: &mut Shell) {
    let mut slot = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open { slot = Some(i); break; }
        i += 1;
    }
    let Some(i) = slot else { return; };
    let task_id = desktop_alloc_task_id(shell);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Settings,
        x: 50 + i * 2,
        y: 4 + i,
        w: 56,
        h: 21,
        terminal_id: task_id,
        shell_scroll: 0,
        ..DesktopWindow::empty()
    };
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}

fn render_window_file_picker(_win: &DesktopWindow, left: usize, top: usize, right: usize, bottom: usize, cwd: &str, selected_entry: usize) {
    fluent_draw_explorer(_win);
}

fn render_window_settings(_win: &DesktopWindow, left: usize, top: usize, right: usize, bottom: usize, perms_inf: bool) {
    fluent_draw_settings(_win, perms_inf);
}



fn desktop_settings_click(shell: &mut Shell, rel: usize) {
    match rel {
        0 => {
            let next = if LANG_TS.load(Ordering::SeqCst) { 0 } else if LANG_US.load(Ordering::SeqCst) { 2 } else { 1 };
            select_ui_language(shell, next);
        }
        1 => { let shell_only = !load_start_mode_shell_only(); save_start_mode_shell_only(shell_only); desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS); }
        2 => {
            shell.perms_inf = !shell.perms_inf;
            shell.perms_inf_confirm_pending = false;
            let _ = save_protect_settings();
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        3 => {
            // Font switching is shell-only; the Desktop always keeps Modern Sans for stable layout.
            if let Some(i) = shell.desktop.active {
                if i < shell.desktop.windows.len() {
                    desktop_window_push_line(&mut shell.desktop.windows[i], tr("Font ist nur im Shell-only Modus aenderbar.", "Font can only be changed in shell-only mode."));
                }
            }
            apply_desktop_font();
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        4 => {
            // Settings theme switch: Modern Light is the default; the dark theme remains optional.
            // A GUI type change intentionally gets one full redraw so all old titlebars/panels vanish.
            DESKTOP_BLACK_GUI.store(!DESKTOP_BLACK_GUI.load(Ordering::SeqCst), Ordering::SeqCst);
            desktop_mark_dirty(DESKTOP_DIRTY_FULL);
        }
        5 => {
            DESKTOP_WALLPAPER_ACCENT.store(!DESKTOP_WALLPAPER_ACCENT.load(Ordering::SeqCst), Ordering::SeqCst);
            desktop_mark_dirty(DESKTOP_DIRTY_FULL);
        }
        6 => {
            PRIMARY_MOUSE_RIGHT.store(!PRIMARY_MOUSE_RIGHT.load(Ordering::SeqCst), Ordering::SeqCst);
            shell.mouse_left_prev = false;
            shell.mouse_right_prev = false;
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        7 => {
            let enabled = !crate::batteryhandle::critical_shutdown_enabled();
            crate::batteryhandle::set_critical_shutdown_enabled(enabled);
            let _ = save_battery_rule_settings();
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        8 => {
            let enabled = !crate::batteryhandle::power_save_threshold_enabled();
            crate::batteryhandle::set_power_save_threshold_enabled(enabled);
            let _ = save_battery_rule_settings();
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        9 => {
            let next = !(protect::cpu_enabled() || protect::ram_enabled());
            protect::set_cpu(next);
            protect::set_ram(next);
            let _ = save_protect_settings();
            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
        }
        10 => desktop_open_terminal(shell),
        11 => desktop_open_file_picker(shell),
        12 => desktop_open_info_window(shell),
        13 => reboot(),
        14 => shutdown(),
        _ => {}
    }
}



fn desktop_browser_body_click(shell:&mut Shell,idx:usize,px:usize,py:usize){
 let w=shell.desktop.windows[idx];
 if crate::media::active()&&!crate::media::fullscreen(){let rx=(w.x+1)*8;let ry=(w.y+9)*16;let rw=w.w.saturating_sub(2)*8;let rh=w.h.saturating_sub(10)*16;if crate::media::pointer(px,py,rx,ry,rw,rh){desktop_mark_window_dirty(shell,idx);return;}}
 if py/16==w.y+5{shell.desktop.windows[idx].ui_page=0;desktop_mark_window_dirty(shell,idx);return;}
 if w.shell_scroll!=0||!crate::browser::document_ready(){return;}
 let x=(w.x+1)*8;let width_px=w.w.saturating_sub(2).saturating_mul(8);let mut y=(w.y+9)*16;let mut line=w.editor_view_line.min(crate::browser_engine::visual_len());let mut buf=[0;512];
 while line<crate::browser_engine::visual_len(){
  if let Some((_node,iw,ih))=crate::browser_engine::visual_image(line){let dw=iw.min(width_px).max(1);let dh=ih.saturating_mul(dw)/iw.max(1);if py>=y&&py<y+dh{return;}y=y.saturating_add(dh).saturating_add(8);line+=1;continue;}
  let Some((len,scale,_,_style))=crate::browser_engine::visual_copy(line,&mut buf)else{break};
  let sc=(scale as usize).clamp(1,3);let h=16*sc+4;
  let columns=(w.w.saturating_sub(2)/sc).max(1);let mut start=0;
  while start<len{let end=crate::browser_engine::wrapped_end(&buf[..len],start,columns);
   if py>=y&&py<y+h&&px>=x&&px<x+columns*8*sc{let column=(px-x)/(8*sc);let at=core::str::from_utf8(&buf[start..end]).ok().and_then(|s|s.char_indices().nth(column).map(|(b,_)|start+b));
    let target=at.and_then(|at|crate::browser_engine::visual_hit(line,at)).or_else(||crate::browser_engine::visual_control(line));
    if let Some(node)=target{if let Some(action)=crate::webaccess::media_click_action(node){desktop_browser_dispatch(shell,idx,action);return;}if let Some(kind)=crate::webaccess::form_focus_node(node){shell.desktop.windows[idx].ui_page=1;if matches!(kind,crate::browser_forms::ControlKind::Video){match crate::webaccess::video_open_node(node){Ok(())=>browser_set_status(&mut shell.desktop.windows[idx],tr("Video wird geladen; Play/Pause startet nach dem Preload.","Video queued/loading; play/pause starts after preload.")),Err(e)=>browser_set_status(&mut shell.desktop.windows[idx],e)}}else if !matches!(kind,crate::browser_forms::ControlKind::Input|crate::browser_forms::ControlKind::TextArea|crate::browser_forms::ControlKind::Editable){desktop_browser_form_activate(shell,idx);}desktop_mark_window_dirty(shell,idx);}}return;
   }y+=h;start=end;
  }
  line+=1;if y>(w.y+w.h)*16{break;}
 }
}

