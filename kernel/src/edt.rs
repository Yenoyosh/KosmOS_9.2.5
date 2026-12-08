impl ExplorerState {
    const fn new() -> Self {
        Self {
            selected: 0,
            scroll: 0,
            mouse_left_prev: false,
            list_len: 0,
        }
    }

    fn reset(&mut self) {
        self.selected = 0;
        self.scroll = 0;
        self.mouse_left_prev = false;
        self.list_len = 0;
    }
}

impl EditorState {
    const fn new() -> Self {
        Self {
            path: [0; PATH_LEN],
            path_len: 0,
            content: crate::paged_edt::Document::new(),
            len: 0,
            cursor: 0,
            view_line: 0,
            status: [0; EDITOR_STATUS_CAP],
            status_len: 0,
            mouse_left_prev: false,
            cursor_visible: true,
            blink_ticks: 0,
            last_rows: 0,
            last_cols: 0,
            screen_init: false,
            screen: [[0; EDITOR_MAX_COLS]; EDITOR_MAX_ROWS],
            select_anchor: 0,
            select_cursor: 0,
            select_active: false,
            mouse_dragging: false,
            edge_repeat_count: 0,
        }
    }

    fn reset(&mut self) {
        self.path.fill(0);
        self.path_len = 0;
        self.content=crate::paged_edt::Document::new();
        self.len = 0;
        self.cursor = 0;
        self.view_line = 0;
        self.status.fill(0);
        self.status_len = 0;
        self.mouse_left_prev = false;
        self.cursor_visible = true;
        self.blink_ticks = 0;
        self.last_rows = 0;
        self.last_cols = 0;
        self.screen_init = false;
        for row in &mut self.screen {
            row.fill(0);
        }
        self.select_anchor = 0;
        self.select_cursor = 0;
        self.select_active = false;
        self.mouse_dragging = false;
        self.edge_repeat_count = 0;
    }

    fn path_str(&self) -> &str {
        core::str::from_utf8(&self.path[..self.path_len]).unwrap_or("/")
    }
}

fn handle_editor_event(event: InputEvent) {
    let mut should_render = false;
    let mut should_exit = false;

    {
        let mut shell = SHELL.lock();
        if shell.mode != ShellMode::Editor {
            return;
        }

        let editor = &mut shell.editor;
        editor.cursor_visible = true;
        editor.blink_ticks = 0;
        match event {
            InputEvent::Printable(ch) => {
                if ch.is_control() {
                    return;
                }
                if editor_delete_selection(editor) {
                    should_render = true;
                }
                if editor_insert_char(editor, ch) {
                    keep_cursor_visible(editor);
                    should_render = true;
                } else {
                    editor_set_status(editor, ui_msg_full());
                    should_render = true;
                }
            }
            InputEvent::Enter => {
                if editor_delete_selection(editor) {
                    should_render = true;
                }
                if editor_insert_char(editor, '\n') {
                    keep_cursor_visible(editor);
                    should_render = true;
                } else {
                    editor_set_status(editor, ui_msg_full());
                    should_render = true;
                }
            }
            InputEvent::Backspace => {
                if editor_delete_selection(editor) || editor_backspace(editor) {
                    keep_cursor_visible(editor);
                    should_render = true;
                }
            }
            InputEvent::CtrlS => {
                EDITOR_SAVE_PENDING.store(true, Ordering::SeqCst);
                editor_set_status(editor, ui_msg_saving());
                should_render = true;
            }
            InputEvent::CtrlH => {
                should_exit = true;
            }
            InputEvent::CtrlC | InputEvent::CtrlK => {
                EDITOR_COPY_PENDING.store(true, Ordering::SeqCst);
                editor_set_status(editor, ui_msg_copying());
                should_render = true;
            }
            InputEvent::CtrlV | InputEvent::CtrlE => {
                EDITOR_PASTE_PENDING.store(true, Ordering::SeqCst);
                editor_set_status(editor, ui_msg_pasting());
                should_render = true;
            }
            InputEvent::Left => {
                editor_clear_selection(editor);
                if editor_move_left(editor) {
                    keep_cursor_visible(editor);
                    should_render = true;
                }
            }
            InputEvent::Right => {
                editor_clear_selection(editor);
                if editor_move_right(editor) {
                    keep_cursor_visible(editor);
                    should_render = true;
                }
            }
            InputEvent::Up => {
                editor_clear_selection(editor);
                if editor_move_vertical_scrolling(editor, -1) {
                    should_render = true;
                }
            }
            InputEvent::Down => {
                editor_clear_selection(editor);
                if editor_move_vertical_scrolling(editor, 1) {
                    should_render = true;
                }
            }
        }
    }

    if should_exit {
        exit_editor();
        return;
    }

    if should_render {
        render_editor();
    }
}

fn save_editor_now() {
    let mut path_buf = [0u8; PATH_LEN];
    let path_len;

    {
        let shell = SHELL.lock();
        if shell.mode != ShellMode::Editor {
            return;
        }
        let editor = &shell.editor;
        path_len = editor.path_len;
        if path_len == 0 || path_len > PATH_LEN {
            kernel_fault_bluescreen("EDITOR_INVALID_SAVE_PATH_STATE");
        }
        path_buf[..path_len].copy_from_slice(&editor.path[..path_len]);
    }

    let path = match core::str::from_utf8(&path_buf[..path_len]) {
        Ok(path) => path,
        Err(_) => {
            let mut shell = SHELL.lock();
            if shell.mode == ShellMode::Editor {
                editor_set_status(&mut shell.editor, tr("Speichern fehlgeschlagen: Pfad kaputt", "Save failed: invalid path"));
            }
            return;
        }
    };

    let save_result = if ensure_fs_ready() {
        let mut shell = SHELL.lock();
        if shell.mode != ShellMode::Editor {
            Err(FsError::Io)
        } else {
            shell.editor.content.save(path)
        }
    } else {
        Err(FsError::Io)
    };

    let mut shell = SHELL.lock();
    if shell.mode == ShellMode::Editor {
        if let Err(err) = save_result {
            editor_set_status(&mut shell.editor,match err{FsError::NoSpace=>tr("Speicher voll: Datei unveraendert","Storage full: original unchanged"),_=>tr("Speichern fehlgeschlagen","Save failed")});
        } else {
            editor_set_status(&mut shell.editor, ui_msg_saved());
        }
    }
}

fn copy_editor_selection_now() {
    let mut data = [0u8; CLIPBOARD_MAX];
    let data_len;

    {
        let shell = SHELL.lock();
        if shell.mode != ShellMode::Editor {
            return;
        }
        let editor = &shell.editor;
        if let Some((start, end)) = editor_selection_range(editor) {
            data_len = (end - start).min(CLIPBOARD_MAX);
            if editor.content.read(start,&mut data[..data_len]).is_err(){return;}
        } else {
            drop(shell);
            let mut shell = SHELL.lock();
            if shell.mode == ShellMode::Editor {
                editor_set_status(&mut shell.editor, tr("Keine Markierung", "No selection"));
            }
            return;
        }
    }

    let copy_result = if ensure_cache_dir() {
        storage::write_file(CLIPBOARD_PATH, &data[..data_len])
    } else {
        Err(FsError::NoDisk)
    };

    let mut shell = SHELL.lock();
    if shell.mode == ShellMode::Editor {
        match copy_result {
            Ok(()) => editor_set_status(&mut shell.editor, tr("Clipboard gespeichert", "Clipboard saved")),
            Err(_) => editor_set_status(&mut shell.editor, tr("Clipboard speichern fehlgeschlagen", "Clipboard save failed")),
        }
    }
}

fn paste_editor_clipboard_now() {
    ensure_clearcacheclipboard_script();
    let mut clip = [0u8; CLIPBOARD_MAX];
    let clip_read = if ensure_cache_dir() {
        storage::read_file(CLIPBOARD_PATH, &mut clip)
    } else {
        Err(FsError::NoDisk)
    };

    let mut shell = SHELL.lock();
    if shell.mode == ShellMode::Editor {
        let mut run_clear_script = false;
        let editor = &mut shell.editor;
        match clip_read {
            Ok(len) => {
                let _ = editor_delete_selection(editor);
                if editor_insert_raw_bytes(editor, &clip[..len]) {
                    keep_cursor_visible(editor);
                    editor_set_status(editor, tr("Clipboard eingefügt", "Clipboard pasted"));
                } else {
                    editor_set_status(editor, ui_msg_full());
                }
            }
            Err(FsError::BufferTooSmall) => {
                editor_set_status(editor, tr("Clipboard >1024B, Cache wird geleert", "Clipboard >1024B, cache is cleared"));
                run_clear_script = true;
            }
            Err(_) => editor_set_status(editor, tr("Clipboard leer", "Clipboard empty")),
        }
        if run_clear_script {
            run_script(CLIPBOARD_CLEAR_SCRIPT_PATH, &mut shell);
        }
    }
}

fn editor_open(path: &str, shell: &mut Shell) -> bool {
    if !ensure_fs_ready() {
        return false;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return false;
        }
    };

    if !shell.perms_inf && is_system_path(target) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return false;
    }
    if is_read_protected_system_file(target) {
        console::write_fmt(format_args!("Keine Rechte: Datei ist geschützt.\n"));
        return false;
    }

    shell.editor.reset();
    let load_result = crate::paged_edt::Document::open(target);
    match load_result {
        Ok(doc) => {
            shell.editor.len = doc.len();shell.editor.content=doc;
            shell.editor.cursor = 0;
            editor_set_status(&mut shell.editor, tr("Datei geladen", "File loaded"));
        }
        Err(FsError::NotFound) => {
            editor_set_status(&mut shell.editor, tr("Neue Datei", "New file"));
        }
        Err(FsError::IsDirectory) => {
            console::write_fmt(format_args!("Pfad ist ein Ordner.\n"));
            return false;
        }
        Err(err) => {
            fs_error(err);
            return false;
        }
    }

    shell.mode = ShellMode::Editor;
    let bytes = target.as_bytes();
    shell.editor.path[..bytes.len()].copy_from_slice(bytes);
    shell.editor.path_len = bytes.len();

    true
}

fn exit_editor() {
    {
        let mut shell = SHELL.lock();
        console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
        shell.len = 0;
        shell.buffer.fill(0);
    }
    console::clear_screen();
    console::write_fmt(format_args!("Editor geschlossen.\n"));
    prompt();
}

fn render_editor() {
    let (cols, rows) = match console::dimensions() {
        Some(dim) => dim,
        None => return,
    };
    let cols = cols.min(EDITOR_MAX_COLS);
    let rows = rows.min(EDITOR_MAX_ROWS);
    if cols == 0 || rows == 0 {
        return;
    }

    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Editor {
        return;
    }

    let editor = &mut shell.editor;
    clamp_view(editor, rows);
    let (cursor_line, cursor_col) = cursor_line_col(editor);
    let selection = editor_selection_range(editor);
    let old_rows = editor.last_rows;
    let old_cols = editor.last_cols;

    console::begin_bulk_draw();
    let mut row = 0usize;
    while row < rows {
        let text_row = row.saturating_sub(EDITOR_TOP_ROWS);
        let logical_line = editor.view_line + text_row;
        let (actual_line,mut pos)=if row>=EDITOR_TOP_ROWS{editor.content.row_start(logical_line,usize::MAX)}else{(0,0)};
        let mut at_end=actual_line!=logical_line;
        let mut col = 0usize;
        while col < cols {
            let mut next=if row==0{header_cell(editor,col,cols)}else if row==1{status_cell(editor,col)}else{
                let mut value=0;
                if !at_end {
                    match editor.content.decode(pos) {
                        Some(ch) if ch.ch!='\n'=>{
                            value=display_code_for_char(ch.ch);
                            if selection.map_or(false,|(a,b)|pos>=a&&pos<b){value=if value==0{b'.'}else{b'~'};}
                            pos+=ch.byte_len;
                        },
                        _=>at_end=true,
                    }
                }
                value
            };
            if row>=EDITOR_TOP_ROWS&&editor.cursor_visible&&logical_line==cursor_line&&col==cursor_col.min(cols-1){next=b'|';}

            let prev = if editor.screen_init && row < old_rows && col < old_cols {
                editor.screen[row][col]
            } else {
                0
            };

            if !editor.screen_init || next != prev {
                let ch = if next == 0 { None } else { Some(display_char_from_code(next)) };
                console::set_cell(col, row, ch);
            }
            editor.screen[row][col] = next;
            col += 1;
        }
        row += 1;
    }

    let mut clear_row = rows;
    while clear_row < old_rows {
        let mut col = 0usize;
        while col < old_cols {
            if editor.screen[clear_row][col] != 0 {
                console::set_cell(col, clear_row, None);
                editor.screen[clear_row][col] = 0;
            }
            col += 1;
        }
        clear_row += 1;
    }

    let mut clear_row2 = 0usize;
    while clear_row2 < rows {
        let mut col = cols;
        while col < old_cols {
            if editor.screen[clear_row2][col] != 0 {
                console::set_cell(col, clear_row2, None);
                editor.screen[clear_row2][col] = 0;
            }
            col += 1;
        }
        clear_row2 += 1;
    }
    console::redraw_cells_region(0, 0, cols, rows);
    if editor.cursor_visible && cursor_line >= editor.view_line {
        let caret_row = EDITOR_TOP_ROWS.saturating_add(cursor_line.saturating_sub(editor.view_line));
        if caret_row < rows {
            draw_text_insertion_cursor(cursor_col.min(cols.saturating_sub(1)), caret_row);
        }
    }
    console::end_bulk_draw();

    editor.screen_init = true;
    editor.last_rows = rows;
    editor.last_cols = cols;
}

fn desktop_editor_set_status(win: &mut DesktopWindow, msg: &str) {
    win.editor_status.fill(0);
    let mut out = [0u8; 64];
    let mut len = 0usize;
    for ch in msg.chars() {
        let mut tmp = [0u8; 4];
        let b = desktop_normalized_ascii(ch, &mut tmp);
        let mut i = 0usize;
        while i < b.len() && len < out.len() {
            out[len] = b[i];
            len += 1;
            i += 1;
        }
        if len >= out.len() { break; }
    }
    win.editor_status[..len].copy_from_slice(&out[..len]);
    win.editor_status_len = len;
}

fn desktop_editor_selection_range(win: &DesktopWindow) -> Option<(usize, usize)> {
    if !win.editor_select_active || win.editor_sel_anchor == win.editor_sel_cursor { return None; }
    let a = win.editor_sel_anchor.min(win.editor_len);
    let b = win.editor_sel_cursor.min(win.editor_len);
    if a < b { Some((a, b)) } else { Some((b, a)) }
}

fn desktop_editor_clear_selection(win: &mut DesktopWindow) {
    win.editor_select_active = false;
    win.editor_sel_anchor = win.editor_cursor;
    win.editor_sel_cursor = win.editor_cursor;
}

fn desktop_editor_delete_selection(win: &mut DesktopWindow) -> bool {
    let Some((a,b))=desktop_editor_selection_range(win)else{return false;};if edt_replace(win,a,b,b"").is_err(){desktop_editor_set_status(win,tr("Aenderung fehlgeschlagen","Edit failed"));return false;}win.editor_len-=b-a;win.editor_cursor=a;desktop_editor_clear_selection(win);desktop_editor_keep_cursor_visible(win);win.editor_dirty=true;true
}

fn desktop_editor_copy_selection(shell: &mut Shell, win_idx: usize) {
    if win_idx >= shell.desktop.windows.len() { return; }
    let Some((start, end)) = desktop_editor_selection_range(&shell.desktop.windows[win_idx]) else {
        desktop_editor_set_status(&mut shell.desktop.windows[win_idx], tr("Keine Markierung", "No selection"));
        return;
    };
    let len = end.saturating_sub(start).min(DESKTOP_TEXT_CLIP_CAP);
    shell.desktop.text_clipboard.fill(0);
    let w=shell.desktop.windows[win_idx];
    if edt_with(&w,|d|d.read(start,&mut shell.desktop.text_clipboard[..len])).unwrap_or(Err(FsError::Io)).is_err(){return;}
    shell.desktop.text_clipboard_len = len;
    shell.desktop.clipboard_path_len = 0;
    desktop_editor_set_status(&mut shell.desktop.windows[win_idx], ui_msg_copy());
}

fn desktop_editor_paste_clipboard(shell: &mut Shell, win_idx: usize) {
    if win_idx >= shell.desktop.windows.len() { return; }
    if shell.desktop.text_clipboard_len == 0 {
        desktop_editor_set_status(&mut shell.desktop.windows[win_idx], tr("Clipboard leer", "Clipboard empty"));
        return;
    }
    // Normalize to the existing editor character set before the capacity check.
    // No partial paste and no deletion of the selection on failure.
    let mut bytes = [0u8; DESKTOP_EDITOR_CAP];
    let mut len = 0usize;
    let mut at = 0usize;
    let source_len = shell.desktop.text_clipboard_len.min(DESKTOP_TEXT_CLIP_CAP);
    while at < source_len {
        let Some(decoded) = crate::text::decode_next(&shell.desktop.text_clipboard[..source_len], at) else { break; };
        let mut tmp = [0u8;4];
        let normalized: &[u8] = if decoded.ch == '\n' { b"\n" } else { desktop_normalized_ascii(decoded.ch, &mut tmp) };
        if len + normalized.len() > bytes.len() {
            desktop_editor_set_status(&mut shell.desktop.windows[win_idx], tr("Einfuegen zu gross: Text unveraendert.", "Paste is too large: text unchanged."));
            return;
        }
        bytes[len..len + normalized.len()].copy_from_slice(normalized);
        len += normalized.len(); at += decoded.byte_len;
    }
    let win = &mut shell.desktop.windows[win_idx];
    let removed = desktop_editor_selection_range(win).map(|(a,b)|b-a).unwrap_or(0);
    if win.editor_len.saturating_sub(removed).saturating_add(len) > EDITOR_CAP {
        desktop_editor_set_status(win, tr("Einfuegen zu gross: Text unveraendert.", "Paste is too large: text unchanged."));
        return;
    }
    let(a,b)=desktop_editor_selection_range(win).unwrap_or((win.editor_cursor,win.editor_cursor));
    if edt_replace(win,a,b,&bytes[..len]).is_err(){desktop_editor_set_status(win,tr("Speicher voll: Text unveraendert","Storage limit: text unchanged"));return;}
    win.editor_len=win.editor_len-(b-a)+len;win.editor_cursor=a+len;win.editor_dirty=true;desktop_editor_clear_selection(win);
    desktop_editor_keep_cursor_visible(win);
    desktop_editor_set_status(win, ui_msg_paste());
}

fn desktop_editor_cursor_line_col(win: &DesktopWindow) -> (usize, usize) {
    edt_with(win,|d|d.position(win.editor_cursor,usize::MAX)).unwrap_or((0,0))
}

fn desktop_editor_total_lines(win: &DesktopWindow) -> usize {
    edt_with(win,|d|d.position(win.editor_len,usize::MAX).0+1).unwrap_or(1)
}

fn desktop_editor_line_col_to_index(win: &DesktopWindow, target_line: usize, target_col: usize) -> usize {
    edt_with(win,|d|d.index_at(target_line,target_col,usize::MAX)).unwrap_or(0)
}

fn desktop_editor_move_vertical(win: &mut DesktopWindow, delta: isize) -> bool {
    let (line, col) = desktop_editor_cursor_line_col(win);
    let target_line = if delta < 0 {
        if line == 0 { return false; }
        line - 1
    } else {
        let next = line.saturating_add(1);
        if !edt_with(win,|d|d.row_exists(next,usize::MAX)).unwrap_or(false) { return false; }
        next
    };
    let old_cursor = win.editor_cursor;
    let old_view = win.editor_view_line;
    let next_cursor = desktop_editor_line_col_to_index(win, target_line, col);
    if next_cursor == old_cursor { return false; }
    win.editor_cursor = next_cursor;
    desktop_editor_keep_cursor_visible(win);

    // Held arrow keys still arrive every 250 ms. When that movement pushes the
    // viewport itself, skip every fourth repeat: 3 scroll lines per second.
    if crate::input::repeat_dispatch() && win.editor_view_line != old_view {
        win.editor_edge_repeat_count = win.editor_edge_repeat_count.wrapping_add(1) & 3;
        if win.editor_edge_repeat_count == 0 {
            win.editor_cursor = old_cursor;
            win.editor_view_line = old_view;
            return false;
        }
    } else if win.editor_view_line == old_view {
        win.editor_edge_repeat_count = 0;
    }
    desktop_editor_clear_selection(win);
    true
}

fn desktop_editor_visible_rows(win: &DesktopWindow) -> usize {
    win.y.saturating_add(win.h).saturating_sub(3).saturating_sub(desktop_editor_content_top(win)).saturating_add(1).max(1)
}

fn desktop_editor_cursor_visual_row(win: &DesktopWindow) -> usize {
    edt_with(win,|d|d.position(win.editor_cursor,win.w.saturating_sub(2).max(1)).0).unwrap_or(0)
}

fn desktop_editor_keep_cursor_visible(win: &mut DesktopWindow) {
    let row = desktop_editor_cursor_visual_row(win);
    let visible = desktop_editor_visible_rows(win);
    if row < win.editor_view_line {
        win.editor_view_line = row;
    } else if row >= win.editor_view_line.saturating_add(visible) {
        win.editor_view_line = row.saturating_sub(visible.saturating_sub(1));
    }
}

fn desktop_editor_max_scroll(win: &DesktopWindow) -> usize {
    let width=win.w.saturating_sub(2).max(1);let visible=desktop_editor_visible_rows(win);let requested=win.editor_view_line.saturating_add(visible);let(row,_)=edt_row_start(win,requested,width);if row==requested{requested}else{row.saturating_add(1).saturating_sub(visible)}
}

fn desktop_editor_scroll(win: &mut DesktopWindow, delta: isize) -> bool {
    let old_view = win.editor_view_line;
    let desired=if delta<0{old_view.saturating_sub(delta.unsigned_abs())}else{old_view.saturating_add(delta as usize)};let visible=desktop_editor_visible_rows(win);let target=desired.saturating_add(visible-1);let(row,_)=edt_row_start(win,target,win.w.saturating_sub(2).max(1));win.editor_view_line=desired.min(row.saturating_add(1).saturating_sub(visible));
    // Wheel input scrolls the viewport ONLY, not the insertion caret.
    // Avoid a stale partial-caret render after scrolling.
    if old_view != win.editor_view_line {
        win.editor_last_view_line = usize::MAX;
        true
    } else { false }
}

fn desktop_shell_scroll(win: &mut DesktopWindow, delta: isize) {
    if win.kind != DesktopWindowKind::Shell { return; }
    if delta < 0 {
        win.shell_scroll = win.shell_scroll.saturating_sub((-delta) as usize);
    } else {
        let max_scroll = desktop_shell_max_scroll(win);
        win.shell_scroll = win.shell_scroll.saturating_add(delta as usize).min(max_scroll);
    }
}

fn desktop_shell_max_scroll(win: &DesktopWindow) -> usize {
    if win.w < 4 { return 0; }
    let width = win.w.saturating_sub(2).max(1);
    let visible_rows = win.h.saturating_sub(5);
    let mut total = 0usize;
    let mut i = 0usize;
    while i < win.line_count {
        let len = win.line_lens[i];
        total = total.saturating_add(if len == 0 { 1 } else { (len + width - 1) / width });
        i += 1;
    }
    total.saturating_sub(visible_rows)
}

fn desktop_editor_content_top(win: &DesktopWindow) -> usize {
    win.y.saturating_add(7)
}

fn desktop_editor_index_at(win: &DesktopWindow, mx: usize, my: usize) -> usize {
    let left=win.x.saturating_add(1);let top=desktop_editor_content_top(win);if my<top{return win.editor_cursor;}let width=win.w.saturating_sub(2).max(1);let row=win.editor_view_line.saturating_add(my-top);let col=mx.saturating_sub(left).min(width-1);edt_with(win,|d|d.index_at(row,col,width)).unwrap_or(win.editor_len)
}

fn render_window_editor(win: &DesktopWindow, left: usize, top: usize, right: usize, bottom: usize, active: bool) {
    fluent_draw_editor(win, active);
}

fn desktop_editor_insert_char(win: &mut DesktopWindow, ch: char) {
    let mut tmp=[0;4];let bytes=if ch=='\n'{b"\n".as_slice()}else{desktop_normalized_ascii(ch,&mut tmp)};let(a,b)=desktop_editor_selection_range(win).unwrap_or((win.editor_cursor,win.editor_cursor));if edt_replace(win,a,b,bytes).is_err(){desktop_editor_set_status(win,tr("EDT voll: Text unveraendert","EDT limit: text unchanged"));return;}win.editor_len=win.editor_len-(b-a)+bytes.len();win.editor_cursor=a+bytes.len();win.editor_dirty=true;desktop_editor_clear_selection(win);desktop_editor_keep_cursor_visible(win);
}

fn desktop_editor_backspace(win: &mut DesktopWindow) {
    if desktop_editor_delete_selection(win)||win.editor_cursor==0{return;}let at=edt_prev(win);if edt_replace(win,at,win.editor_cursor,b"").is_err(){desktop_editor_set_status(win,tr("Aenderung fehlgeschlagen","Edit failed"));return;}win.editor_len-=win.editor_cursor-at;win.editor_cursor=at;win.editor_dirty=true;desktop_editor_keep_cursor_visible(win);
}


fn desktop_save_editor_window(shell: &mut Shell, win_idx: usize) {
    fluent_save_editor(shell, win_idx);
}

fn desktop_open_editor_window(shell: &mut Shell, path_raw: &str) -> bool {
    if !ensure_fs_ready() || !protect::allow_editor() { return false; }
    let mut path_buf = [0u8; PATH_LEN];
    let Some(path) = desktop_resolve_path(shell, path_raw, &mut path_buf) else { return false; };
    let doc=match crate::paged_edt::Document::open(path){Ok(d)=>d,Err(_)=>return false};let len=doc.len();
    let mut slot = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if !shell.desktop.windows[i].open { slot = Some(i); break; }
        i += 1;
    }
    let Some(i) = slot else { return false; };
    let task_id = desktop_alloc_task_id(shell);if !edt_register(task_id,doc){return false;}
    let mut path_store = [0u8; PATH_LEN];
    let plen = path.len().min(PATH_LEN);
    path_store[..plen].copy_from_slice(&path.as_bytes()[..plen]);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Editor,
        x: 28 + i * 2,
        y: 6 + i,
        w: 58,
        h: 18,
        minimized: false,
        maximized: false,
        restore_x: 0,
        restore_y: 0,
        restore_w: 0,
        restore_h: 0,
        terminal_id: task_id,
        input: [0; DESKTOP_INPUT_CAP],
        input_len: 0,
        cursor: 0,
        lines: [[0; DESKTOP_LINE_CAP]; DESKTOP_SCROLLBACK],
        line_lens: [0; DESKTOP_SCROLLBACK],
        line_count: 0,
        shell_scroll: 0,
        editor_path: path_store,
        editor_path_len: plen,
        editor_content: [0;DESKTOP_EDITOR_CAP],
        editor_len: len,
        editor_cursor: 0,
        editor_view_line: 0,
        editor_last_caret_visual_row: usize::MAX,
        editor_last_view_line: 0,
        editor_edge_repeat_count: 0,
        editor_sel_anchor: 0,
        editor_sel_cursor: 0,
        editor_select_active: false,
        editor_mouse_dragging: false,
        editor_status: [0; 64],
        editor_status_len: 0,
        ..DesktopWindow::empty()
    };
    desktop_editor_set_status(&mut shell.desktop.windows[i], tr("Bereit", "Ready"));
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
    true
}

fn header_cell(editor: &EditorState, col: usize, cols: usize) -> u8 {
    let mut buf = [0u8; EDITOR_MAX_COLS];
    let mut len = 0usize;
    push_ascii(&mut buf, &mut len, b"EDITOR ");
    push_ascii(&mut buf, &mut len, editor.path_str().as_bytes());
    push_ascii(
        &mut buf,
        &mut len,
        b"  [Ctrl+S speichern] [Ctrl+K copy] [Ctrl+E paste] [Ctrl+H shell]",
    );
    if len > cols {
        len = cols;
    }
    if col < len {
        sanitize_ascii(buf[col])
    } else {
        0
    }
}

fn status_cell(editor: &EditorState, col: usize) -> u8 {
    if col < editor.status_len {
        sanitize_ascii(editor.status[col])
    } else {
        0
    }
}

fn editor_selection_range(editor: &EditorState) -> Option<(usize, usize)> {
    if !editor.select_active {
        return None;
    }
    let a = editor.select_anchor.min(editor.select_cursor);
    let b = editor.select_anchor.max(editor.select_cursor);
    if a == b {
        None
    } else {
        Some((a, b))
    }
}

fn editor_clear_selection(editor: &mut EditorState) {
    editor.select_active = false;
    editor.select_anchor = editor.cursor;
    editor.select_cursor = editor.cursor;
}

fn editor_delete_selection(editor: &mut EditorState) -> bool {
    let Some((start, end)) = editor_selection_range(editor) else {
        return false;
    };
    if editor.content.replace(start,end,b"").is_err(){return false;}
    editor.len -= end - start;
    editor.cursor = start;
    editor_clear_selection(editor);
    true
}

fn push_ascii(buf: &mut [u8; EDITOR_MAX_COLS], len: &mut usize, bytes: &[u8]) {
    let mut i = 0usize;
    while i < bytes.len() && *len < buf.len() {
        buf[*len] = sanitize_ascii(bytes[i]);
        *len += 1;
        i += 1;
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
        c if c.is_ascii() => c as u8,
        _ => b'?',
    }
}

fn display_char_from_code(code: u8) -> char {
    match code {
        0x80 => 'ä',
        0x81 => 'ö',
        0x82 => 'ü',
        0x83 => 'Ä',
        0x84 => 'Ö',
        0x85 => 'Ü',
        0x86 => 'ß',
        0x87 => '€',
        _ => code as char,
    }
}


fn sanitize_ascii(b: u8) -> u8 {
    if (0x20..=0x7E).contains(&b) {
        b
    } else {
        b'?'
    }
}


fn editor_set_status(editor: &mut EditorState, status: &str) {
    editor.status.fill(0);
    let bytes = status.as_bytes();
    let take = bytes.len().min(EDITOR_STATUS_CAP);
    editor.status[..take].copy_from_slice(&bytes[..take]);
    editor.status_len = take;
}

fn editor_insert_char(editor: &mut EditorState, ch: char) -> bool {
    let mut encoded = [0u8; 4];
    let enc = editor_encoded_bytes(ch, &mut encoded);

    if ch != '\n' {
        let cols = editor_text_cols();
        if cols > 0 {
            let (_, col) = cursor_line_col(editor);
            if col >= cols || col.saturating_add(enc.len()) > cols {
                if !editor_insert_raw_bytes(editor, b"\n") {
                    return false;
                }
            }
        }
    }
    editor_insert_raw_bytes(editor, enc)
}

fn editor_encoded_bytes<'a>(ch: char, fallback: &'a mut [u8; 4]) -> &'a [u8] {
    ch.encode_utf8(fallback).as_bytes()
}


fn editor_insert_raw_bytes(editor: &mut EditorState, bytes: &[u8]) -> bool {
    if editor.len + bytes.len() > EDITOR_CAP {
        return false;
    }

    if editor.content.replace(editor.cursor,editor.cursor,bytes).is_err(){return false;}
    editor.cursor += bytes.len();
    editor.len += bytes.len();
    true
}

fn editor_move_left(editor: &mut EditorState) -> bool {
    if editor.cursor == 0 {
        return false;
    }

    editor.cursor = editor.content.prev(editor.cursor);
    true
}

fn editor_move_right(editor: &mut EditorState) -> bool {
    if editor.cursor >= editor.len {
        return false;
    }

    editor.cursor = editor.content.next(editor.cursor);
    true
}

fn editor_move_vertical(editor: &mut EditorState, delta: isize) -> bool {
    let (line, col) = cursor_line_col(editor);
    let target_line = if delta < 0 {
        if line == 0 {
            return false;
        }
        line - 1
    } else {
        let next = line + 1;
        if !editor.content.row_exists(next,usize::MAX) {
            return false;
        }
        next
    };

    let new_cursor = line_col_to_index(editor, target_line, col);
    if new_cursor == editor.cursor {
        return false;
    }

    editor.cursor = new_cursor;
    true
}

fn editor_move_vertical_scrolling(editor: &mut EditorState, delta: isize) -> bool {
    let old_cursor = editor.cursor;
    let old_view = editor.view_line;
    if !editor_move_vertical(editor, delta) { return false; }
    keep_cursor_visible(editor);
    if crate::input::repeat_dispatch() && editor.view_line != old_view {
        editor.edge_repeat_count = editor.edge_repeat_count.wrapping_add(1) & 3;
        if editor.edge_repeat_count == 0 {
            editor.cursor = old_cursor;
            editor.view_line = old_view;
            return false;
        }
    } else if editor.view_line == old_view {
        editor.edge_repeat_count = 0;
    }
    true
}

fn editor_text_cols() -> usize {
    console::dimensions()
        .map(|(cols, _)| cols.min(EDITOR_MAX_COLS))
        .unwrap_or(80)
}

fn editor_backspace(editor: &mut EditorState) -> bool {
    if editor.cursor==0{return false;}let prev=editor.content.prev(editor.cursor);if editor.content.replace(prev,editor.cursor,b"").is_err(){return false;}editor.len=editor.content.len();editor.cursor=prev;true
}

fn line_bounds(editor: &EditorState, target_line: usize) -> Option<(usize, usize)> {
    editor.content.line_bounds(target_line)
}

fn cursor_line_col(editor: &EditorState) -> (usize, usize) {
    editor.content.position(editor.cursor,usize::MAX)
}

fn line_col_to_index(editor: &EditorState, target_line: usize, target_col: usize) -> usize {
    editor.content.index_at(target_line,target_col,usize::MAX)
}

fn total_lines(editor: &EditorState) -> usize {
    editor.content.position(editor.len,usize::MAX).0+1
}

fn clamp_view(editor: &mut EditorState, rows: usize) {
    let text_rows=rows.saturating_sub(EDITOR_TOP_ROWS).max(1);let requested=editor.view_line.saturating_add(text_rows-1);let(row,_)=editor.content.row_start(requested,usize::MAX);if row<requested{editor.view_line=row.saturating_sub(text_rows-1);}
}

fn keep_cursor_visible(editor: &mut EditorState) {
    let (_, rows) = console::dimensions().unwrap_or((80, 25));
    let text_rows = rows.saturating_sub(EDITOR_TOP_ROWS).max(1);
    let (line, _) = cursor_line_col(editor);

    if line < editor.view_line {
        editor.view_line = line;
    } else if line >= editor.view_line + text_rows {
        editor.view_line = line + 1 - text_rows;
    }
}

// GUI windows retain a small Copy descriptor; only actual EDT windows own documents.
static EDT_DOCS: Locked<[Option<(u8,crate::paged_edt::Document)>; 6]> = Locked::new([const {None};6]);
fn edt_with<R>(win:&DesktopWindow,f:impl FnOnce(&crate::paged_edt::Document)->R)->Option<R>{let docs=EDT_DOCS.lock();docs.iter().flatten().find(|(id,_)|*id==win.terminal_id).map(|(_,d)|f(d))}
fn edt_with_mut<R>(win:&DesktopWindow,f:impl FnOnce(&mut crate::paged_edt::Document)->R)->Option<R>{let mut docs=EDT_DOCS.lock();docs.iter_mut().flatten().find(|(id,_)|*id==win.terminal_id).map(|(_,d)|f(d))}
fn edt_close(id:u8){let mut docs=EDT_DOCS.lock();if let Some(slot)=docs.iter_mut().find(|v|v.as_ref().map_or(false,|(i,_)|*i==id)){*slot=None;}}
fn edt_register(id:u8,d:crate::paged_edt::Document)->bool{let mut docs=EDT_DOCS.lock();if let Some(slot)=docs.iter_mut().find(|v|v.is_none()){*slot=Some((id,d));true}else{false}}
fn edt_decode(w:&DesktopWindow,at:usize)->Option<crate::text::Utf8Char>{edt_with(w,|d|d.decode(at)).flatten()}
fn edt_prev(w:&DesktopWindow)->usize{edt_with(w,|d|d.prev(w.editor_cursor)).unwrap_or(0)}
fn edt_next(w:&DesktopWindow)->usize{edt_with(w,|d|d.next(w.editor_cursor)).unwrap_or(w.editor_len)}
fn edt_replace(w:&DesktopWindow,a:usize,b:usize,data:&[u8])->Result<(),FsError>{edt_with_mut(w,|d|d.replace(a,b,data)).unwrap_or(Err(FsError::Io))}
fn edt_save(w:&DesktopWindow,path:&str)->Result<(),FsError>{edt_with_mut(w,|d|d.save(path)).unwrap_or(Err(FsError::Io))}
fn edt_row_start(w:&DesktopWindow,row:usize,width:usize)->(usize,usize){edt_with(w,|d|d.row_start(row,width)).unwrap_or((0,0))}
