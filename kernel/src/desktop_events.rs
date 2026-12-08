pub fn mouse_event(left_down: bool, right_down: bool, wheel: i8) {
    let raw_left_down = left_down;
    let raw_right_down = right_down;
    let left_down = if PRIMARY_MOUSE_RIGHT.load(Ordering::SeqCst) { raw_right_down } else { raw_left_down };
    let right_down = if PRIMARY_MOUSE_RIGHT.load(Ordering::SeqCst) { raw_left_down } else { raw_right_down };
    if !MOUSE_ALIVE.load(Ordering::SeqCst) {
        return;
    }
    if desktop_active() { fluent_enqueue_pointer(left_down, right_down, wheel); return; }
    // do not hide the cursor for a mouse event that may not repaint.
    // Pixel drawing functions restore their own affected framebuffer region.
    let mut trigger_reset_prompt = false;
    let mut handled_shell = false;
    {
        let mut shell = SHELL.lock();
        if shell.mode == ShellMode::Shell || shell.mode == ShellMode::Recovery {
            handled_shell = true;
            if setup_screen(shell.auth_state){
                if left_down&&!shell.mouse_left_prev{if let Some((px,py))=console::mouse_pixel_pos(){setup_click(&mut shell,px,py);}}
                shell.mouse_left_prev=left_down;let desktop=shell.mode==ShellMode::Desktop;drop(shell);if desktop{render_desktop();}return;
            }
            if shell.auth_state == AuthState::IntroContinue {
                if left_down && !shell.mouse_left_prev {
                    if let Some((col, row)) = console::mouse_cell() {
                        let (btn_row, btn_start, btn_end, _) = intro_continue_button_layout();
                        if row == btn_row && col >= btn_start && col <= btn_end {
                            finish_intro_continue(&mut shell);
                            shell.mouse_left_prev = left_down;
                            drop(shell);
                            let mode = { SHELL.lock().mode };
                            if mode == ShellMode::Desktop { render_desktop(); } else { prompt(); }
                            return;
                        }
                    }
                }
                shell.mouse_left_prev = left_down;
            } else if auth_uses_modern_card(shell.auth_state) {
                if left_down && !shell.mouse_left_prev {
                    if console::pixel_dimensions().is_some() {
                        if let Some((px,py))=console::mouse_pixel_pos(){
                            let (bx,by,bw,bh)=modern_login_submit();
                            if px>=bx && px<bx.saturating_add(bw) && py>=by && py<by.saturating_add(bh){
                                shell.mouse_left_prev=left_down;
                                drop(shell);
                                handle_event(InputEvent::Enter);
                                return;
                            }
                            if shell.auth_state != AuthState::LoginPrompt {
                                let (cx,cy,cw,_)=modern_login_card();
                                if px>=cx+32 && px<cx+cw.saturating_sub(28) && py>=cy+220 && py<cy+247 {
                                    shell.auth_state=AuthState::LoginPrompt;
                                    shell.len=0; shell.cursor=0; shell.buffer.fill(0);
                                    shell.cursor_visible=true; shell.blink_ticks=0;
                                    trigger_reset_prompt=true;
                                }
                            }
                        }
                    }
                    if let Some((col, row)) = console::mouse_cell() {
                        let (btn_row, btn_start, btn_end) = forgot_button_layout();
                        if shell.auth_state == AuthState::LoginPrompt && row == btn_row && col >= btn_start && col <= btn_end {
                            shell.auth_state = AuthState::LoginResetConfirm;
                            shell.len = 0;
                            shell.cursor = 0;
                            shell.buffer.fill(0);
                            shell.cursor_visible = true;
                            shell.blink_ticks = 0;
                            trigger_reset_prompt = true;
                        }
                    }
                }
                shell.login_field_active = true;
                shell.mouse_left_prev = left_down;
            } else {
                if left_down && !shell.mouse_left_prev {
                    if let Some((col, row)) = console::mouse_cell() {
                        if row == shell.prompt_row && col >= shell.prompt_col {
                            let visual = col - shell.prompt_col;
                            shell.cursor = visual_to_byte_index(&shell.buffer[..shell.len], visual);
                            shell.cursor_visible = true;
                            shell.blink_ticks = 0;
                            render_shell_input(&mut shell);
                        }
                    }
                }
                shell.mouse_left_prev = left_down;
            }
        }
        if shell.mode == ShellMode::Explorer {
            // Stage 1 stability mode: explorer uses keyboard only.
            shell.explorer.mouse_left_prev = left_down;
            return;
        }
    }
    if handled_shell {
        if trigger_reset_prompt {
            // Avoid deadlock: prompt() takes SHELL lock internally.
            prompt();
        } else {
            console::mouse_draw_now();
        }
        return;
    }
    let mut should_render = false;
    let mut maybe_mouse = None;
    let mut maybe_dims = None;

    {
        let mut shell = SHELL.lock();
        if shell.mode != ShellMode::Editor {
            return;
        }

        let editor = &mut shell.editor;
        let wheel_steps = i16::from(wheel);
        if wheel_steps > 0 {
            let old = editor.view_line;
            editor.view_line = editor.view_line.saturating_sub(wheel_steps as usize);
            should_render |= editor.view_line != old;
        } else if wheel_steps < 0 {
            let down = (-wheel_steps) as usize;
            editor.view_line = editor.view_line.saturating_add(down);
            should_render = true;
        }

        maybe_mouse = console::mouse_cell();
        maybe_dims = console::dimensions();
        let was_left = editor.mouse_left_prev;
        editor.mouse_left_prev = left_down;

        if left_down && !was_left {
            if let (Some((col, row)), Some((_, rows))) = (maybe_mouse, maybe_dims) {
                if row >= EDITOR_TOP_ROWS && row < rows {
                    let logical_line = editor.view_line + (row - EDITOR_TOP_ROWS);
                    let idx = line_col_to_index(editor, logical_line, col);
                    editor.cursor = idx;
                    editor.select_anchor = idx;
                    editor.select_cursor = idx;
                    editor.select_active = false;
                    editor.mouse_dragging = true;
                    should_render = true;
                } else {
                    editor.select_active = false;
                    editor.mouse_dragging = false;
                    should_render = true;
                }
            }
        } else if !left_down && was_left {
            if editor.mouse_dragging && !editor.select_active {
                editor.select_active = false;
            }
            editor.mouse_dragging = false;
        }

        if left_down && editor.mouse_dragging {
            should_render = true;
        }
        if should_render {
            editor.cursor_visible = true;
            editor.blink_ticks = 0;
        }
    }

    if let (Some((col, row)), Some((_, rows))) = (maybe_mouse, maybe_dims) {
        if row >= EDITOR_TOP_ROWS && row < rows {
            let mut shell = SHELL.lock();
            if shell.mode == ShellMode::Editor {
                let editor = &mut shell.editor;
                if left_down && editor.mouse_dragging && row >= rows.saturating_sub(1) {
                    let old = editor.view_line;
                    editor.view_line = editor.view_line.saturating_add(1);
                    clamp_view(editor, rows);
                    if editor.view_line != old {
                        let logical_line = editor.view_line + rows.saturating_sub(EDITOR_TOP_ROWS + 1);
                        let idx = line_col_to_index(editor, logical_line, col);
                        editor.cursor = idx;
                        editor.select_cursor = idx;
                        editor.select_active = editor.select_cursor != editor.select_anchor;
                        should_render = true;
                    }
                }
                let logical_line = editor.view_line + (row - EDITOR_TOP_ROWS);
                let idx = line_col_to_index(editor, logical_line, col);
                if left_down && editor.mouse_dragging {
                    editor.cursor = idx;
                    editor.select_cursor = idx;
                    editor.select_active = editor.select_cursor != editor.select_anchor;
                    editor.cursor_visible = true;
                    editor.blink_ticks = 0;
                    should_render = true;
                }
            }
        } else if left_down {
            let mut shell = SHELL.lock();
            if shell.mode == ShellMode::Editor {
                let editor = &mut shell.editor;
                if editor.mouse_dragging {
                    if row < EDITOR_TOP_ROWS {
                        let old = editor.view_line;
                        editor.view_line = editor.view_line.saturating_sub(1);
                        if editor.view_line != old {
                            let idx = line_col_to_index(editor, editor.view_line, col);
                            editor.cursor = idx;
                            editor.select_cursor = idx;
                            editor.select_active = editor.select_cursor != editor.select_anchor;
                            should_render = true;
                        }
                    } else if row >= rows.saturating_sub(1) {
                        let old = editor.view_line;
                        editor.view_line = editor.view_line.saturating_add(1);
                        clamp_view(editor, rows);
                        if editor.view_line != old {
                            let logical_line = editor.view_line + rows.saturating_sub(EDITOR_TOP_ROWS + 1);
                            let idx = line_col_to_index(editor, logical_line, col);
                            editor.cursor = idx;
                            editor.select_cursor = idx;
                            editor.select_active = editor.select_cursor != editor.select_anchor;
                            should_render = true;
                        }
                    }
                }
            }
        }
    }

    if should_render {
        render_editor();
    }
}

fn process_desktop_event(event: InputEvent) {
    // Media keys must be handled before FluentWave's generic browser/window
    // shortcuts, otherwise arrows/Space/Enter get consumed before the player
    // can seek, change volume or toggle playback.
    if crate::media::active() {
        let browser_active = {
            let shell = SHELL.lock();
            shell.mode == ShellMode::Desktop
                && shell.desktop.active.map(|i| {
                    i < shell.desktop.windows.len()
                        && shell.desktop.windows[i].open
                        && shell.desktop.windows[i].kind == DesktopWindowKind::Browser
                }).unwrap_or(false)
        };
        if crate::media::fullscreen() || browser_active {
            let handled = match event {
                InputEvent::Left => { crate::media::seek_delta(-5000); true }
                InputEvent::Right => { crate::media::seek_delta(5000); true }
                InputEvent::Up => {
                    let v = crate::media::volume().saturating_add(5).min(100);
                    crate::media::set_volume(v);
                    true
                }
                InputEvent::Down => {
                    let v = crate::media::volume().saturating_sub(5);
                    crate::media::set_volume(v);
                    true
                }
                InputEvent::Printable(' ') | InputEvent::Enter => {
                    crate::media::toggle();
                    true
                }
                _ => false,
            };
            if handled {
                if crate::media::fullscreen() {
                    fluent_render_full();
                } else {
                    let target = { SHELL.lock().desktop.active };
                    if let Some(i) = target { render_desktop_window_only(i); }
                    else { render_desktop_dirty(); }
                }
                return;
            }
        }
    }
    if fluent_key_event(event) { return; }
    let mut needs_render = false;
    let mut needs_tetris_render = false;
    let mut render_window_only: Option<usize> = None;
    let mut render_shell_prompt_only: Option<usize> = None;
    let mut render_editor_status_only: Option<usize> = None;
    let mut render_editor_line_only: Option<usize> = None;
    let mut render_files_only = false;
    let mut defer_browser_form_render = false;
    {
        let mut shell = SHELL.lock();
        if shell.mode != ShellMode::Desktop {
            return;
        }

        if shell.desktop.rename_active {
            match event {
                InputEvent::Printable(ch) => {
                    let b = ch as u32;
                    if b >= 32 && b < 127 && ch != '/' && ch != '\\' && ch != ' ' && shell.desktop.rename_len < shell.desktop.rename_buf.len() {
                        let rename_idx = shell.desktop.rename_len;
                        shell.desktop.rename_buf[rename_idx] = b as u8;
                        shell.desktop.rename_len = rename_idx + 1;
                    }
                    // renaming is a tiny text-field update. Do not
                    // repaint the desktop body or any open EDT/Shell window.
                    desktop_mark_rename_box_dirty(&mut shell);
                    needs_render = true;
                    render_files_only = false;
                }
                InputEvent::Backspace => {
                    if shell.desktop.rename_len > 0 {
                        let rename_idx = shell.desktop.rename_len - 1;
                        shell.desktop.rename_len = rename_idx;
                        shell.desktop.rename_buf[rename_idx] = 0;
                    }
                    desktop_mark_rename_box_dirty(&mut shell);
                    needs_render = true;
                    render_files_only = false;
                }
                InputEvent::Enter => {
                    desktop_finish_rename(&mut shell);
                    needs_render = true;
                    render_files_only = false;
                }
                InputEvent::CtrlH => {
                    desktop_mark_rename_box_dirty(&mut shell);
                    shell.desktop.rename_active = false;
                    shell.desktop.rename_entry = EXPLORER_MAX_ENTRIES;
                    shell.desktop.rename_len = 0;
                    shell.desktop.rename_buf.fill(0);
                    needs_render = true;
                    render_files_only = false;
                }
                _ => {}
            }
        } else {
        match event {
            InputEvent::CtrlH => {
                console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
                shell.mouse_left_prev = false;
                shell.desktop.dragging = None;
                shell.desktop.resizing = None;
                drop(shell);
                console::clear_screen();
                prompt();
                return;
            }
            InputEvent::Printable(ch) => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        match shell.desktop.windows[i].kind {
                            DesktopWindowKind::Shell => {
                                if desktop_window_is_xc_snake(&shell.desktop.windows[i]) && desktop_xc_snake_handle_char(&mut shell, ch) {
                                    render_window_only = Some(i);
                                } else {
                                    desktop_window_insert_char(&mut shell.desktop.windows[i], ch);
                                    render_shell_prompt_only = Some(i);
                                }
                            }
                            DesktopWindowKind::XcGame => {
                                if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
                                    let _ = desktop_xc_snake_handle_char(&mut shell, ch);
                                }
                                render_window_only = Some(i);
                            }
                            DesktopWindowKind::Editor => {
                                desktop_editor_insert_char(&mut shell.desktop.windows[i], ch);
                                render_editor_line_only = Some(i);
                            }
                            DesktopWindowKind::Browser => {
                                if ch=='\t'||ch=='\u{19}' {
                                    shell.desktop.windows[i].ui_page=1;
                                    if ch=='\u{19}'{let _=crate::webaccess::form_focus_prev();}else{let _=crate::webaccess::form_focus_next();}
                                    render_window_only=Some(i);
                                } else if shell.desktop.windows[i].ui_page==1 {
                                    let _=crate::webaccess::form_type_char(ch);
                                    defer_browser_form_render=true;
                                } else {
                                    // URL edits redraw the address line, not the entire browser window.
                                    desktop_window_insert_char(&mut shell.desktop.windows[i], ch);
                                    render_shell_prompt_only = Some(i);
                                }
                            }
                            DesktopWindowKind::Tetris | DesktopWindowKind::FilePicker | DesktopWindowKind::Settings | DesktopWindowKind::Info => {}
                        }
                        needs_render = true;
                    }
                }
            }
            InputEvent::Backspace => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                            desktop_close_window(&mut shell, i);
                            render_window_only = None;
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::XcGame {
                            render_window_only = Some(i);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            desktop_editor_backspace(&mut shell.desktop.windows[i]);
                            render_editor_line_only = Some(i);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Shell {
                            desktop_window_backspace(&mut shell.desktop.windows[i]);
                            render_shell_prompt_only = Some(i);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Browser {
                            if shell.desktop.windows[i].ui_page==1 {let _=crate::webaccess::form_backspace();defer_browser_form_render=true;}else{desktop_window_backspace(&mut shell.desktop.windows[i]);render_shell_prompt_only = Some(i);}
                        }
                        needs_render = true;
                        if !defer_browser_form_render && render_shell_prompt_only.is_none() && render_editor_line_only.is_none() { render_window_only = Some(i); }
                    }
                }
            }
            InputEvent::Left => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
                            desktop_xc_snake_set_dir(&mut shell, -1, 0);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                            let _ = tetris_try_move(&mut shell.tetris, -1, 0);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            if shell.desktop.windows[i].editor_cursor > 0 { shell.desktop.windows[i].editor_cursor = edt_prev(&shell.desktop.windows[i]); desktop_editor_keep_cursor_visible(&mut shell.desktop.windows[i]); render_editor_line_only = Some(i); }
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::FilePicker {
                            if shell.desktop.selected_entry > 0 { shell.desktop.selected_entry -= 1; }
                        } else if shell.desktop.windows[i].cursor > 0 {
                            shell.desktop.windows[i].cursor = crate::text::prev_char_boundary(&shell.desktop.windows[i].input[..shell.desktop.windows[i].input_len], shell.desktop.windows[i].cursor);
                            render_shell_prompt_only = Some(i);
                        }
                        needs_render = true;
                        if render_shell_prompt_only.is_none() && render_editor_line_only.is_none() { render_window_only = Some(i); }
                    }
                }
            }
            InputEvent::Right => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
                            desktop_xc_snake_set_dir(&mut shell, 1, 0);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                            let _ = tetris_try_move(&mut shell.tetris, 1, 0);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            if shell.desktop.windows[i].editor_cursor < shell.desktop.windows[i].editor_len { shell.desktop.windows[i].editor_cursor = edt_next(&shell.desktop.windows[i]); desktop_editor_keep_cursor_visible(&mut shell.desktop.windows[i]); render_editor_line_only = Some(i); }
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::FilePicker {
                            desktop_refresh_file_count(&mut shell);
                            if shell.desktop.selected_entry + 1 < shell.desktop.file_list_len { shell.desktop.selected_entry += 1; }
                        } else if shell.desktop.windows[i].cursor < shell.desktop.windows[i].input_len {
                            shell.desktop.windows[i].cursor = crate::text::next_char_boundary(&shell.desktop.windows[i].input[..shell.desktop.windows[i].input_len], shell.desktop.windows[i].cursor);
                            render_shell_prompt_only = Some(i);
                        }
                        needs_render = true;
                        if render_shell_prompt_only.is_none() && render_editor_line_only.is_none() { render_window_only = Some(i); }
                    }
                }
            }
            InputEvent::Up => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
                            desktop_xc_snake_set_dir(&mut shell, 0, -1);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                            tetris_try_rotate(&mut shell.tetris);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            if desktop_editor_move_vertical(&mut shell.desktop.windows[i], -1) {
                                render_editor_line_only = Some(i);
                            }
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Browser {
                            if shell.desktop.windows[i].ui_page==1 {let _=crate::webaccess::form_focus_prev();render_window_only=Some(i);}else{shell.desktop.windows[i].editor_view_line = shell.desktop.windows[i].editor_view_line.saturating_sub(1);}
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::FilePicker {
                            if shell.desktop.selected_entry > 0 { shell.desktop.selected_entry -= 1; }
                        } else if shell.history_len > 0 {
                            let new_idx = match shell.desktop.desktop_history_nav { None => shell.history_len - 1, Some(0) => 0, Some(n) => n - 1 };
                            desktop_load_history_into_window(&mut shell, i, new_idx);
                            render_shell_prompt_only = Some(i);
                        }
                        needs_render = true;
                        if render_shell_prompt_only.is_none() && render_editor_line_only.is_none() { render_window_only = Some(i); }
                    }
                } else {
                    desktop_refresh_file_count(&mut shell);
                    if shell.desktop.selected_entry > 0 {
                        let new_idx = shell.desktop.selected_entry - 1;
                        desktop_set_selected_entry(&mut shell, new_idx);
                    }
                    needs_render = true;
                    render_files_only = true;
                }
            }
            InputEvent::Down => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
                            desktop_xc_snake_set_dir(&mut shell, 0, 1);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                            if let Some(score) = tetris_step_down_with(&mut shell) {
                                desktop_push_to_tetris_window(&mut shell, score);
                            }
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            if desktop_editor_move_vertical(&mut shell.desktop.windows[i], 1) {
                                render_editor_line_only = Some(i);
                            }
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Browser {
                            if shell.desktop.windows[i].ui_page==1 {let _=crate::webaccess::form_focus_next();render_window_only=Some(i);}else{shell.desktop.windows[i].editor_view_line = shell.desktop.windows[i].editor_view_line.saturating_add(1);}
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::FilePicker {
                            desktop_refresh_file_count(&mut shell);
                            if shell.desktop.selected_entry + 1 < shell.desktop.file_list_len { shell.desktop.selected_entry += 1; }
                        } else if let Some(cur) = shell.desktop.desktop_history_nav {
                            if cur + 1 < shell.history_len {
                                desktop_load_history_into_window(&mut shell, i, cur + 1);
                            } else {
                                shell.desktop.desktop_history_nav = None;
                                shell.desktop.windows[i].input.fill(0);
                                shell.desktop.windows[i].input_len = 0;
                                shell.desktop.windows[i].cursor = 0;
                            }
                            render_shell_prompt_only = Some(i);
                        }
                        needs_render = true;
                        if render_shell_prompt_only.is_none() && render_editor_line_only.is_none() { render_window_only = Some(i); }
                    }
                } else {
                    desktop_refresh_file_count(&mut shell);
                    if shell.desktop.selected_entry + 1 < shell.desktop.file_list_len {
                        let new_idx = shell.desktop.selected_entry + 1;
                        desktop_set_selected_entry(&mut shell, new_idx);
                    }
                    needs_render = true;
                    render_files_only = true;
                }
            }
            InputEvent::Enter => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
                        shell.tetris.reset();
                        needs_tetris_render = true;
                    } else if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                        // Enter in EDT must not redraw the whole window.
                        // Redraw only the cursor/new-line area; full redraw only on real mode/GUI events.
                        desktop_editor_insert_char(&mut shell.desktop.windows[i], '\n');
                        render_editor_line_only = Some(i);
                    } else if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::XcGame {
                        // XC/Game windows keep focus and do not expose a Shell prompt.
                        render_window_only = Some(i);
                    } else if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Browser {
                        if shell.desktop.windows[i].ui_page==1{desktop_browser_form_activate(&mut shell,i);}else{desktop_browser_go(&mut shell, i);}
                        render_window_only = Some(i);
                    } else if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Shell {
                        // Commands can append output lines, clear the terminal, or open windows.
                        // Redraw exactly this terminal window after Enter so output appears,
                        // but keep normal keypresses on prompt-line-only updates.
                        desktop_execute_active_window(&mut shell);
                        if shell.mode == ShellMode::Desktop && i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                            render_window_only = Some(i);
                        } else {
                            desktop_mark_dirty(DESKTOP_DIRTY_WINDOWS);
                        }
                    } else {
                        desktop_execute_active_window(&mut shell);
                        render_window_only = Some(i);
                    }
                } else {
                    let idx = shell.desktop.selected_entry;
                    desktop_open_entry(&mut shell, idx);
                    render_files_only = true;
                }
                needs_render = true;
            }
            InputEvent::CtrlC => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
                        if shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                            desktop_editor_copy_selection(&mut shell, i);
                            render_window_only = Some(i);
                        } else if shell.desktop.windows[i].kind == DesktopWindowKind::Browser {
                            // Browser has no selection/copy implementation yet. Keep URL untouched.
                            render_window_only = Some(i);
                        } else {
                            desktop_window_push_line(&mut shell.desktop.windows[i], "^C");
                            shell.desktop.windows[i].input_len = 0;
                            shell.desktop.windows[i].cursor = 0;
                            shell.desktop.windows[i].input.fill(0);
                            render_window_only = Some(i);
                        }
                        needs_render = true;
                    }
                }
            }
            InputEvent::CtrlS => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                        desktop_save_editor_window(&mut shell, i);
                        needs_render = true;
                        render_editor_status_only = Some(i);
                    }
                }
            }
            InputEvent::CtrlV | InputEvent::CtrlK | InputEvent::CtrlE => {
                if let Some(i) = shell.desktop.active {
                    if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Editor {
                        desktop_editor_paste_clipboard(&mut shell, i);
                        needs_render = true;
                        render_window_only = Some(i);
                    }
                }
            }
        }
        }
    }
    if defer_browser_form_render { needs_render=false; }
    let mode_after = { SHELL.lock().mode };
    if mode_after == ShellMode::Shell {
        prompt();
        return;
    }
    if mode_after == ShellMode::Editor {
        render_editor();
        return;
    }
    if needs_tetris_render {
        render_desktop_tetris_windows_only();
        return;
    }
    if needs_render {
        // one desktop composite for the entire keyboard queue,
        // instead of repainting after every key in the same USB burst.
        if KEY_BATCH_ACTIVE.load(Ordering::Relaxed) && mode_after==ShellMode::Desktop {
            if let Some(idx)=render_editor_status_only.or(render_editor_line_only).or(render_shell_prompt_only).or(render_window_only){
                let mut sh=SHELL.lock();if idx<sh.desktop.windows.len(){
                    if render_editor_line_only==Some(idx){desktop_mark_editor_text_dirty(&mut sh,idx);}
                    else if render_shell_prompt_only==Some(idx){desktop_mark_text_input_dirty(&mut sh,idx);}
                    else {desktop_mark_window_dirty(&mut sh,idx);}
                }
            }else {desktop_mark_dirty(DESKTOP_DIRTY_FULL);}
            return;
        }
        if let Some(idx) = render_editor_status_only {
            render_desktop_editor_toolbar_line_only(idx);
        } else if let Some(idx) = render_editor_line_only {
            render_desktop_editor_current_line_only(idx);
        } else if let Some(idx) = render_shell_prompt_only {
            render_desktop_shell_prompt_line_only(idx);
        } else if let Some(idx) = render_window_only {
            let has_rect = { let sh = SHELL.lock(); desktop_has_dirty_rect(&sh) };
            if has_rect {
                // Pending hover/taskbar damage must never steal the repaint requested
                // by Enter in Desktop Shell or Ctrl+V in EDT. Add the actual window
                // to the same damage batch so new output/text is visible immediately.
                {
                    let mut sh = SHELL.lock();
                    desktop_mark_window_dirty(&mut sh, idx);
                }
                render_desktop_dirty();
            } else {
                render_desktop_window_only(idx);
            }
        } else if render_files_only {
            render_desktop_files_only();
        } else {
            render_desktop_dirty();
        }
    }
}

fn desktop_set_selected_entry(shell: &mut Shell, idx: usize) {
    let old = shell.desktop.selected_entry;
    if old != idx {
        desktop_mark_file_entry_dirty(shell, old);
        shell.desktop.selected_entry = idx;
        desktop_mark_file_entry_dirty(shell, idx);
    } else {
        shell.desktop.selected_entry = idx;
        desktop_mark_file_entry_dirty(shell, idx);
    }
}







fn desktop_mouse_drag(shell: &mut Shell, mx: usize, my: usize) -> bool {
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let mut changed = false;
    if let Some(idx) = shell.desktop.dragging_entry {
        if idx < EXPLORER_MAX_ENTRIES {
            let start_x = shell.desktop.dragging_entry_start_x;
            let start_y = shell.desktop.dragging_entry_start_y;
            let dx = if mx >= start_x { mx - start_x } else { start_x - mx };
            let dy = if my >= start_y { my - start_y } else { start_y - my };
            // one actual cell of movement is enough to arm a drag.
            // Folder targets are now exact/non-overlapping, so this stays safe while
            // making [..] and folder drops respond immediately on real hardware.
            if !shell.desktop.dragging_entry_moved && dx == 0 && dy == 0 {
                return changed;
            }
            shell.desktop.dragging_entry_moved = true;
            let old_x = shell.desktop.file_icon_x[idx];
            let old_y = shell.desktop.file_icon_y[idx];
            let min_x = 1usize;
            let max_x = desktop_file_area_right(cols).saturating_sub(DESKTOP_FILE_HIT_WIDTH).max(min_x);
            // Allow a dragged file to reach the [..] row at y=9/10. The launcher zone
            // still ends at y=8, so this cannot collide with app buttons.
            let min_y = 9usize;
            let max_y = desktop_file_area_bottom(rows).saturating_sub(1).max(min_y);
            shell.desktop.file_icon_x[idx] = mx.max(min_x).min(max_x);
            shell.desktop.file_icon_y[idx] = my.max(min_y).min(max_y);
            let moved = old_x != shell.desktop.file_icon_x[idx] || old_y != shell.desktop.file_icon_y[idx];
            changed = changed || moved;
            if moved {
                // moving a desktop file icon changes position only, not path.
                // Redraw old and new icon/text cells, never the whole desktop/files body.
                desktop_mark_dirty_rect(shell, old_x.saturating_sub(1), old_y.saturating_sub(1), 24, 4);
                desktop_mark_dirty_rect(shell, shell.desktop.file_icon_x[idx].saturating_sub(1), shell.desktop.file_icon_y[idx].saturating_sub(1), 24, 4);
            }
        }
    }
    if let Some(i) = shell.desktop.active {
        if i < shell.desktop.windows.len() && shell.desktop.windows[i].open && shell.desktop.windows[i].editor_mouse_dragging {
            let idx_at = desktop_editor_index_at(&shell.desktop.windows[i], mx, my);
            let moved = {
                let win = &mut shell.desktop.windows[i];
                let old_cursor = win.editor_cursor;
                let old_sel = win.editor_sel_cursor;
                win.editor_cursor = idx_at.min(win.editor_len);
                win.editor_sel_cursor = win.editor_cursor;
                win.editor_select_active = win.editor_sel_cursor != win.editor_sel_anchor;
                desktop_editor_keep_cursor_visible(win);
                old_cursor != win.editor_cursor || old_sel != win.editor_sel_cursor
            };
            // dragging the EDT caret must not create a dirty window rect.
            // The caller renders only the previous/current caret line.
            changed = changed || moved;
        }
    }
    if let Some(i) = shell.desktop.dragging {
        if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
            let mut w = shell.desktop.windows[i];
            let old_x = w.x;
            let old_y = w.y;
            let taskbar_y = desktop_taskbar_y(rows);
            let max_x = cols.saturating_sub(w.w).max(1);
            let max_y = taskbar_y.saturating_sub(w.h);
            w.x = mx.saturating_sub(shell.desktop.drag_dx).min(max_x);
            w.y = my.saturating_sub(shell.desktop.drag_dy).min(max_y);
            shell.desktop.windows[i] = w;
            let moved = old_x != w.x || old_y != w.y;
            changed = changed || moved;
            if moved {
                let pad = 2usize;
                let old_rx = old_x.saturating_sub(pad);
                let old_ry = old_y.saturating_sub(pad);
                let new_rx = w.x.saturating_sub(pad);
                let new_ry = w.y.saturating_sub(pad);
                let rw = w.w.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let rh = w.h.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let dx=old_rx.abs_diff(new_rx);
                let dy=old_ry.abs_diff(new_ry);
                if dx>2 || dy>2 {
                    // Separate damage regions when movement is large, preserving
                    // the no-flicker backbuffer while avoiding huge union fills.
                    desktop_mark_dirty_rect(shell,old_rx,old_ry,rw,rh);
                    desktop_mark_dirty_rect(shell,new_rx,new_ry,rw,rh);
                } else {
                    let (rx,ry,rw2,rh2)=desktop_rect_union(old_rx,old_ry,rw,rh,new_rx,new_ry,rw,rh);
                    desktop_mark_dirty_rect(shell,rx,ry,rw2,rh2);
                }
            }
        }
    }
    if let Some(i) = shell.desktop.resizing {
        if i < shell.desktop.windows.len() && shell.desktop.windows[i].open {
            let mut w = shell.desktop.windows[i];
            let old_w = w.w;
            let old_h = w.h;
            let min_w = 12usize;
            let min_h = 5usize;
            let new_w = mx.saturating_sub(w.x).saturating_add(1).max(min_w);
            let new_h = my.saturating_sub(w.y).saturating_add(1).max(min_h);
            let taskbar_y = desktop_taskbar_y(rows);
            w.w = new_w.min(cols.saturating_sub(w.x).max(min_w));
            // Never let the resize grip disappear under the bottom taskbar.
            w.h = new_h.min(taskbar_y.saturating_sub(w.y).max(min_h));
            shell.desktop.windows[i] = w;
            let resized = old_w != w.w || old_h != w.h;
            changed = changed || resized;
            if resized {
                let pad = 2usize;
                let old_rx = w.x.saturating_sub(pad);
                let old_ry = w.y.saturating_sub(pad);
                let old_rw = old_w.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let old_rh = old_h.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let new_rw = w.w.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let new_rh = w.h.saturating_add(pad.saturating_mul(2)).saturating_add(2);
                let (rx,ry,rw,rh)=desktop_rect_union(old_rx,old_ry,old_rw,old_rh,old_rx,old_ry,new_rw,new_rh);
                desktop_mark_dirty_rect(shell,rx,ry,rw,rh);
            }
        }
    }
    changed
}

fn explorer_open_selected() {
    let (selected, cwd_len, cwd_buf) = {
        let shell = SHELL.lock();
        if shell.mode != ShellMode::Explorer {
            return;
        }
        let mut cwd = [0u8; PATH_LEN];
        let len = shell.cwd_len.min(PATH_LEN);
        cwd[..len].copy_from_slice(&shell.cwd[..len]);
        (shell.explorer.selected, len, cwd)
    };

    if !ensure_fs_ready() {
        return;
    }

    let cwd = core::str::from_utf8(&cwd_buf[..cwd_len]).unwrap_or("/");
    let mut entries = [NodeMeta {
        name: [0; PATH_LEN],
        len: 0,
        is_dir: false,
    }; EXPLORER_MAX_ENTRIES];
    let count = match storage::list_dir(cwd, &mut entries) {
        Ok(n) => n,
        Err(err) => {
            fs_error(err);
            return;
        }
    };
    if selected >= count || !entries[selected].is_dir {
        render_explorer();
        return;
    }

    let name = entry_name(&entries[selected].name);
    let mut new_path_buf = [0u8; PATH_LEN];
    let new_path = match join_path(cwd, name, &mut new_path_buf) {
        Ok(p) => p,
        Err(_) => {
            console::write_fmt(format_args!("{}\n", tr("Explorer: Pfadfehler.", "Explorer: path error.")));
            render_explorer();
            return;
        }
    };

    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Explorer {
        return;
    }
    set_cwd(&mut shell, new_path);
    shell.explorer.reset();
    drop(shell);
    render_explorer();
}






