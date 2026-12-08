pub fn init() {
    console::set_text_background_color_no_redraw(0x0F, 0x00);

    // On a real BIOS-stick boot, install the verified image before entering
    // setup. Skip the copy when the internal disk already has that image.
    let hv = crate::cpuhandle::hypervisor_kind();
    let real_hardware = matches!(hv, crate::cpuhandle::HypervisorKind::None);

    if real_hardware && !INSTALL_COPY_SKIP_STICK_MODE.load(Ordering::SeqCst) {
        // First make the cheap marker/version decision. Normal boots from an
        // already-installed main disk must not enter the slow installer verify UI.
        let installer_source_present = storage::installer_source_drive_present();
        let main_image_ready = crate::setup::installer_main_disk_image_ready();
        let installed_version = storage::main_disk_image_version_code();
        let current_version = storage::current_image_version_code();
        let update_needed = installer_source_present
            && (!main_image_ready || installed_version.map(|v| v < current_version).unwrap_or(true));
        let uefi_file_update = !installer_source_present
            && crate::uefi_file_installer::usb_file_installer_present()
            && (!main_image_ready || installed_version.map(|v|v<current_version).unwrap_or(true));

        let installer_work = update_needed || uefi_file_update || (installer_source_present && !main_image_ready);
        if installer_work {
            // The copy path starts its own progress screen; no separate pre-check splash.
            console::write_fmt(format_args!("KosmOS 9.2.5 INSTALLER\n"));
            console::write_fmt(format_args!("Install boot support and SYSTEM/64; preserve user files during upgrades.\n\n"));
        }

        if !installer_source_present && main_image_ready && !uefi_file_update {
            // Marker is enough here: this is a normal boot, not an install pass.
            // The old full prepare/verify path could sit on "Pruefe Installationsdateien".
            if let Err(err)=storage::select_installed_main_disk_fast(){
                fs_error(err);
                console::write_fmt(format_args!("Installed marker found, but main disk selection failed; normal fallback handling continues.\n"));
            }
        } else if installer_source_present && main_image_ready && !update_needed {
            match installed_version {
                Some(v) if v == current_version => {
                    console::write_fmt(format_args!("Boot payload already matches; no repeat copy.\n"));
                }
                Some(v) if v > current_version => {
                    console::write_fmt(format_args!("Main disk contains a newer KosmOS image than this installer stick; refusing an automatic downgrade.\n"));
                }
                _ => {}
            }
            if let Err(err)=storage::select_installed_main_disk_fast(){
                fs_error(err);
                console::write_fmt(format_args!("Installed marker found, but main disk selection failed.\n"));
            }
        } else if !installer_source_present {
            // The file-copy UEFI installer is a DIFFERENT path from the legacy
            // BIOS/raw-sector installer: it requires BOTH KOSUSB82.TAG and a
            // validated INSTALL.K8 file on the native FAT32 USB medium.
            // Never copy the arbitrary sectors of a user-formatted 2-GB stick.
            if uefi_file_update {
                console::write_fmt(format_args!("Verified UEFI USB file installer (KOSUSB82.TAG + INSTALL.K8).\n"));
                console::write_fmt(format_args!("INSTALL UEFI replaces the SSD's FAT32 boot region (KosmFS stays behind the reserved update staging area).\n"));
                console::write_fmt(format_args!("Type INSTALL UEFI to confirm, or SKIP to boot without installing.\n"));
                let mut shell = SHELL.lock();
                shell.auth_state = AuthState::SetupUefiFileInstallConfirm;
                setup_draw(&shell);
                return;
            }
            if main_image_ready {
                console::write_fmt(format_args!("Installed system present. Skipping UEFI file install.\n"));
                let _ = storage::select_installed_main_disk_fast();
            } else {
                console::write_fmt(format_args!("No verified raw or UEFI file installer; no SSD write.\n"));
            }
        } else {
            if main_image_ready {
                console::write_fmt(format_args!("New boot payload detected; preserving existing KosmFS.\n"));
            } else {
                console::write_fmt(format_args!("Verified installer source detected; installing boot payload and new KosmFS.\n"));
            }
            let mut copied = false;
            let mut attempt = 1u8;
            while attempt <= 3 {
                console::write_fmt(format_args!("Preloader copy attempt {}/3...\n", attempt));
                match storage::copy_installer_stick_to_main_disk_first_with_progress() {
                    Ok(true) => {
                        copied = true;
                        INSTALL_COPY_FAILS.store(0, Ordering::SeqCst);
                        break;
                    }
                    Ok(false) => {
                        console::write_fmt(format_args!("No boot support was installed on this attempt.\n"));
                    }
                    Err(err) => {
                        fs_error(err);
                        console::write_fmt(format_args!("Preloader install attempt {} failed safely.\n", attempt));
                    }
                }
                INSTALL_COPY_FAILS.store(attempt, Ordering::SeqCst);
                attempt += 1;
            }

            if copied {
                // 9.2.5: the KosmFS keep/erase decision must happen BEFORE
                // ich.bin / hoch.elf / yo.shi are written.  The previous
                // ordering copied SYSTEM/64 first and only then asked whether
                // KosmFS should be erased, which could both waste time and
                // invalidate the just-installed FileBoot set.
                crate::setup_visual::stop();
                console::write_fmt(format_args!("Boot support copied and verified. The kernel is installed only as a file.\n"));
                console::write_fmt(format_args!("KosmFS ERASE (optional, DELETES ALL FILES) must be decided before SYSTEM/64 installation.\n"));
                console::write_fmt(format_args!("Type ERASE KOSMFS to wipe KosmFS, or press Enter to KEEP existing files.\n"));
                let mut shell = SHELL.lock();
                shell.auth_state = AuthState::SetupKosmfsEraseChoice;
                setup_draw(&shell);
                return;
            }

            console::write_fmt(format_args!("Boot support copy failed 3 times.\n"));
            console::write_fmt(format_args!("Type yes/ja to continue without image copy and still try KosmFS, or no/nein to stay here.\n"));
            let mut shell = SHELL.lock();
            shell.auth_state = AuthState::SetupCopyFailChoice;
            crate::setup_visual::stop();setup_draw(&shell);
            return;
        }
    }

    if !ensure_fs_ready() {
        console::write_fmt(format_args!(
            "Warnung: RAM-Disk konnte beim Start nicht geladen werden.\n"
        ));
    }
    match storage::sync_system64_bundle(){
        Ok(true)=>console::write_fmt(format_args!("SYSTEM/64 synchronized: ich.bin + hoch.elf + yo.shi verified.\n")),
        Ok(false)=>{},
        Err(e)=>console::write_fmt(format_args!("SYSTEM/64 sync skipped safely: {:?}.\n",e)),
    }
    {
        let mut shell = SHELL.lock();
        init_system_files_minimal(&mut shell);
        if shell.install_dir_len == 0 {
            // New sessions start at the filesystem root, outside /SYSTEM.
            let d = b"/";
            shell.install_dir[..d.len()].copy_from_slice(d);
            shell.install_dir_len = d.len();
        }
    }
    {
        let shell = SHELL.lock();
        // The saved language was already restored by init_system_files_minimal().
        // set_lang_us() would clear LANG_TS here on every reboot.
        LANG_US.store(shell.lang_us, Ordering::SeqCst);
        if shell.auth_state == AuthState::Ready {
            show_kernel_banner_green();
            move_cursor_below_banner();
            console::write_fmt(format_args!(
                "{}\n",
                tr("MiniShell gestartet.", "MiniShell started.")
            ));
            console::write_fmt(format_args!(
                "{}\n",
                tr("Tippe 'help' für Hilfe.", "Type 'help' for help.")
            ));
        }
    }
    prompt();
}

pub fn editor_active() -> bool {
    let shell = SHELL.lock();
    shell.mode == ShellMode::Editor
}

pub fn desktop_active() -> bool {
    let shell = SHELL.lock();
    shell.mode == ShellMode::Desktop
}

static KEY_BATCH_ACTIVE:AtomicBool=AtomicBool::new(false);
static UI_PENDING_TICKS: AtomicUsize = AtomicUsize::new(0);

pub fn tick() {
    crate::networkhandle::timer_tick();
    UI_PENDING_TICKS.fetch_add(1, Ordering::Relaxed);
}

fn process_ui_tick() {
    if !SHELL_ALIVE.load(Ordering::SeqCst) {
        return;
    }
    let mut redraw_shell = false;
    let mut redraw_editor = false;
    let mut redraw_tetris = false;
    let mut redraw_xc_window: Option<usize> = None;
    let mut redraw_settings_live: Option<usize> = None;
    let mut redraw_start_menu_anim = false;
    let mut tetris_exit_score: Option<u32> = None;

    // Keep network protocol time separate from packet processing: the IRQ only
    // advances a cheap counter; RX/TX remains in the normal kernel main loop.


    // Thermal polling is independent of the UI lock. A confirmed emergency
    // condition uses the normal ACPI shutdown path after three >=100 C samples.
    let thermal_updated = crate::thermal::tick();
    if crate::thermal::emergency_shutdown_pending() {
        shutdown();
    }

    {
        let mut shell = SHELL.lock();
        run_boot_phase_step(&mut shell);
    }

    {
        let mut shell = SHELL.lock();
        shell.desktop.click_ticks = shell.desktop.click_ticks.saturating_add(1);
        match shell.mode {
            ShellMode::Shell | ShellMode::Recovery => {
                shell.blink_ticks = shell.blink_ticks.saturating_add(1);
                if shell.blink_ticks >= CURSOR_BLINK_TICKS {
                    shell.blink_ticks = 0;
                    shell.cursor_visible = !shell.cursor_visible;
                    redraw_shell = true;
                }
            }
            ShellMode::Editor => {
                let editor = &mut shell.editor;
                editor.blink_ticks = editor.blink_ticks.saturating_add(1);
                if editor.blink_ticks >= CURSOR_BLINK_TICKS {
                    editor.blink_ticks = 0;
                    editor.cursor_visible = !editor.cursor_visible;
                    redraw_editor = true;
                }
            }
            ShellMode::Explorer => {}
            ShellMode::Tetris => {
                let (redraw, exit_score) = tetris_tick_inner(&mut shell);
                redraw_tetris = redraw;
                tetris_exit_score = exit_score;
            }
            ShellMode::Desktop => {
                // Start menu animation: six short timer-driven steps, bottom anchored
                // to the taskbar. Only the menu rectangle is dirtied/recomposited.
                if shell.desktop.start_menu_open {
                    let old = shell.desktop.start_menu_anim;
                    if shell.desktop.start_menu_closing {
                        if shell.desktop.start_menu_anim > 0 { shell.desktop.start_menu_anim -= 1; }
                        if shell.desktop.start_menu_anim == 0 {
                            shell.desktop.start_menu_open = false;
                            shell.desktop.start_menu_closing = false;
                        }
                    } else if shell.desktop.start_menu_anim < START_MENU_ANIM_STEPS {
                        shell.desktop.start_menu_anim += 1;
                    }
                    if old != shell.desktop.start_menu_anim || !shell.desktop.start_menu_open {
                        let (cols, rows) = console::dimensions().unwrap_or((80, 25));
                        let tb = desktop_taskbar_y(rows);
                        desktop_mark_dirty_rect(&mut shell, 0, tb.saturating_sub(11), 32.min(cols), 12.min(rows));
                        redraw_start_menu_anim = true;
                    }
                }
                // Live Settings rows: temperature, RAM occupancy and CPU MHz.
                // Refresh about once per second even when no thermal sensor exists.
                if thermal_updated || shell.desktop.click_ticks % 20 == 0 {
                    let mut i = 0usize;
                    while i < shell.desktop.windows.len() {
                        let w = shell.desktop.windows[i];
                        if w.open && !w.minimized && w.kind == DesktopWindowKind::Settings {
                            redraw_settings_live = Some(i);
                            break;
                        }
                        i += 1;
                    }
                }
                if let Some((percent, charging)) = desktop_battery_status_if_laptop() {
                    update_power_save_from_battery(percent, charging);
                }
                if crate::batteryhandle::critical_shutdown_pending() && crate::batteryhandle::critical_shutdown_enabled() {
                    let t = CRITICAL_SHUTDOWN_TICKS.fetch_add(1, Ordering::SeqCst).saturating_add(1);
                    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
                    let (px, py, pw, ph) = desktop_critical_battery_popup_rect(cols, rows);
                    desktop_mark_dirty_rect(&mut shell, px, py, pw, ph);
                    desktop_mark_dirty_rect(&mut shell, cols.saturating_sub(40), desktop_taskbar_y(rows), 40, 1);
                    if t >= CRITICAL_SHUTDOWN_TICK_LIMIT {
                        shutdown();
                    }
                } else {
                    CRITICAL_SHUTDOWN_TICKS.store(0, Ordering::SeqCst);
                }
                // Akku/Uhr in der Taskleiste aktualisieren: nur rechtes Taskbar-Rechteck,
                // kein Full-Redraw und keine Hover-Dauerupdates.
                if shell.desktop.click_ticks % 20 == 0 {
                    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
                    let y = desktop_taskbar_y(rows);
                    desktop_mark_dirty_rect(&mut shell, cols.saturating_sub(30), y, 30, 1);
                }
                if desktop_has_open_tetris(&shell) {
                    let (redraw, exit_score) = tetris_tick_inner(&mut shell);
                    redraw_tetris = redraw;
                    tetris_exit_score = exit_score;
                }
                // Im Stromsparmodus laufen XC/Game-Ticks langsamer. Das spart GUI-Updates
                // und simuliert abgeschaltete Idle-/Boost-Kerne.
                if !power_save_mode_active() || shell.desktop.click_ticks % 3 == 0 {
                    redraw_xc_window = desktop_xc_snake_tick(&mut shell);
                }
            }
        }
    }

    if redraw_shell {
        let mut shell = SHELL.lock();
        render_shell_input(&mut shell);
    }

    if redraw_editor {
        render_editor();
    }
    if let Some(idx) = redraw_xc_window {
        render_desktop_window_only(idx);
    }
    if let Some(idx) = redraw_settings_live {
        render_desktop_settings_live_rows_only(idx);
    }
    if redraw_start_menu_anim {
        render_desktop_dirty();
    }

    if redraw_tetris {
        let mode = { SHELL.lock().mode };
        if mode == ShellMode::Desktop {
            render_desktop_tetris_windows_only();
        } else {
            render_tetris();
        }
    }
    if let Some(score) = tetris_exit_score {
        let mode = { SHELL.lock().mode };
        if mode == ShellMode::Desktop {
            let mut shell = SHELL.lock();
            desktop_push_to_tetris_window(&mut shell, score);
            drop(shell);
            render_desktop_tetris_windows_only();
        } else {
            console::clear_screen();
            console::write_fmt(format_args!(
                "Tetris beendet: Spalte voll. Score: {score}\n"
            ));
            prompt();
        }
    }

    if { let s=SHELL.lock(); s.mode != ShellMode::Desktop && s.auth_state == AuthState::Ready } {
        draw_mez_clock();
    }
}

pub fn push_char(ch: char) {
    if ch == '\n' || ch == '\r' {
        handle_event(InputEvent::Enter);
    } else {
        handle_event(InputEvent::Printable(ch));
    }
}

pub fn backspace() {
    handle_event(InputEvent::Backspace);
}

pub fn handle_event(event: InputEvent) {
    if !SHELL_ALIVE.load(Ordering::SeqCst) {
        return;
    }
    match crate::scrndrv::on_input(){3=>return,2=>{screen_recovery_redraw();return;},1=>screen_recovery_redraw(),_=>{}}
    {let mut shell=SHELL.lock();if setup_screen(shell.auth_state){setup_key(&mut shell,event);let desktop=shell.mode==ShellMode::Desktop;drop(shell);if desktop{render_desktop();}return;}}
    if matches!(event,InputEvent::Printable('\t'|'\u{19}')){
        let shell=SHELL.lock();let browser=shell.mode==ShellMode::Desktop&&shell.desktop.active.map(|i|shell.desktop.windows[i].kind==DesktopWindowKind::Browser).unwrap_or(false);if !browser{return;}
    }
    let mode = {
        let shell = SHELL.lock();
        shell.mode
    };

    match mode {
        ShellMode::Shell => handle_shell_event(event),
        ShellMode::Editor => handle_editor_event(event),
        ShellMode::Explorer => handle_explorer_event(event),
        ShellMode::Tetris => handle_tetris_event(event),
        ShellMode::Desktop => handle_desktop_event(event),
        ShellMode::Recovery => handle_shell_event(event), // Legacy mode uses normal shell input
    }
}

pub fn signal_ctrl_c() {
    request_run_abort();
}

fn handle_shell_event(event: InputEvent) {
    {
        let shell = SHELL.lock();
        if shell.auth_state == AuthState::IntroContinue {
            drop(shell);
            if let InputEvent::Enter = event {
                EXEC_PENDING.store(true, Ordering::SeqCst);
            }
            return;
        }
    }
    match event {
        InputEvent::Printable(ch) => shell_push_char(ch),
        InputEvent::Enter => {
            EXEC_PENDING.store(true, Ordering::SeqCst);
        },
        InputEvent::Backspace => shell_backspace(),
        InputEvent::CtrlC => shell_ctrl_c(),
        InputEvent::Left => shell_move_left(),
        InputEvent::Right => shell_move_right(),
        InputEvent::Up => shell_history_up(),
        InputEvent::Down => shell_history_down(),
        InputEvent::CtrlS | InputEvent::CtrlH | InputEvent::CtrlV | InputEvent::CtrlK | InputEvent::CtrlE => {}
    }
}

fn handle_explorer_event(event: InputEvent) {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Explorer {
        return;
    }
    let mut needs_render = false;
    match event {
        InputEvent::Up => {
            if shell.explorer.selected > 0 {
                shell.explorer.selected -= 1;
            }
            if shell.explorer.selected < shell.explorer.scroll {
                shell.explorer.scroll = shell.explorer.selected;
            }
            needs_render = true;
        }
        InputEvent::Down => {
            if shell.explorer.selected + 1 < shell.explorer.list_len {
                shell.explorer.selected += 1;
            }
            needs_render = true;
        }
        InputEvent::Enter => {
            drop(shell);
            explorer_open_selected();
            return;
        }
        InputEvent::CtrlH | InputEvent::Backspace => {
            console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
            shell.explorer.reset();
            drop(shell);
            console::clear_screen();
            prompt();
            return;
        }
        _ => {}
    }
    drop(shell);
    if needs_render {
        render_explorer();
    }
}

fn handle_tetris_event(event: InputEvent) {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Tetris {
        return;
    }
    match event {
        InputEvent::CtrlH | InputEvent::Backspace => {
            console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
            drop(shell);
            console::clear_screen();
            prompt();
            return;
        }
        InputEvent::Enter => {
            shell.tetris.reset();
            drop(shell);
            render_tetris();
            return;
        }
        InputEvent::Left => {
            let t = &mut shell.tetris;
            if t.running {
                let _ = tetris_try_move(t, -1, 0);
            }
        }
        InputEvent::Right => {
            let t = &mut shell.tetris;
            if t.running {
                let _ = tetris_try_move(t, 1, 0);
            }
        }
        InputEvent::Down => {
            let t = &mut shell.tetris;
            if t.running {
                drop(shell);
                if let Some(score) = tetris_step_down() {
                    console::clear_screen();
                    console::write_fmt(format_args!(
                        "Tetris beendet: Spalte voll. Score: {score}\n"
                    ));
                    prompt();
                } else {
                    render_tetris();
                }
                return;
            }
        }
        InputEvent::Up => {
            let t = &mut shell.tetris;
            if t.running {
                tetris_try_rotate(t);
            }
        }
        _ => {}
    }
    drop(shell);
    render_tetris();
}

fn handle_desktop_event(event: InputEvent) { fluent_enqueue_key(event); }

fn shell_push_char(ch: char) {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery {
        return;
    }
    if shell.auth_state == AuthState::IntroContinue {
        return;
    }

    if matches!(
        shell.auth_state,
        AuthState::SetupAskPassword
            | AuthState::SetupConfirmPassword
            | AuthState::SetupAskBackupCode
            | AuthState::SetupCopyFailChoice
            | AuthState::LoginPrompt
            | AuthState::LoginResetCode
            | AuthState::LoginResetNewPassword
            | AuthState::LoginResetConfirmPassword
    ) && shell.len >= AUTH_MAX_LEN
    {
        return;
    }

    let mut encoded = [0u8; 4];
    let encoded = shell_encoded_bytes(ch, &mut encoded);
    if shell.len + encoded.len() >= shell.buffer.len() {
        return;
    }
    let cursor = shell.cursor;
    let len = shell.len;
    let encoded_len = encoded.len();
    shell.buffer.copy_within(cursor..len, cursor + encoded_len);
    shell.buffer[cursor..cursor + encoded_len].copy_from_slice(encoded);
    shell.cursor = cursor + encoded_len;
    shell.len = len + encoded_len;
    shell.history_nav = None;
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    render_shell_input(&mut shell);
}

fn shell_encoded_bytes<'a>(ch: char, fallback: &'a mut [u8; 4]) -> &'a [u8] {
    match ch {
        _ => ch.encode_utf8(fallback).as_bytes(),
    }
}

fn shell_backspace() {
    let mut shell = SHELL.lock();
    if (shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery) || shell.cursor == 0 || shell.len == 0 {
        return;
    }
    let remove_start = prev_char_boundary(&shell.buffer[..shell.len], shell.cursor);
    let removed = shell.cursor - remove_start;
    let cursor = shell.cursor;
    let len = shell.len;
    shell.buffer.copy_within(cursor..len, remove_start);
    shell.len = len - removed;
    shell.cursor = remove_start;
    let new_len = shell.len;
    shell.buffer[new_len..new_len + removed].fill(0);
    shell.history_nav = None;
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    render_shell_input(&mut shell);
}

fn shell_move_left() {
    let mut shell = SHELL.lock();
    if (shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery) || shell.cursor == 0 {
        return;
    }
    shell.cursor = prev_char_boundary(&shell.buffer[..shell.len], shell.cursor);
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    render_shell_input(&mut shell);
}

fn shell_move_right() {
    let mut shell = SHELL.lock();
    if (shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery) || shell.cursor >= shell.len {
        return;
    }
    shell.cursor = next_char_boundary(&shell.buffer[..shell.len], shell.cursor);
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    render_shell_input(&mut shell);
}

fn shell_history_up() {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery || shell.history_len == 0 {
        return;
    }

    let new_idx = match shell.history_nav {
        None => shell.history_len - 1,
        Some(0) => 0,
        Some(i) => i - 1,
    };
    load_history_entry(&mut shell, new_idx);
}

fn shell_history_down() {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery {
        return;
    }

    let Some(current) = shell.history_nav else {
        return;
    };

    if current + 1 >= shell.history_len {
        shell.history_nav = None;
        shell.buffer.fill(0);
        shell.len = 0;
        shell.cursor = 0;
        render_shell_input(&mut shell);
        return;
    }

    load_history_entry(&mut shell, current + 1);
}

fn shell_ctrl_c() {
    request_run_abort();

    let mut canceled_wait = false;
    {
        let mut shell = SHELL.lock();
        if shell.mode == ShellMode::Shell && shell.awaiting_ramvar_input {
            shell.awaiting_ramvar_input = false;
            shell.pending_ramvar_name_len = 0;
            shell.pending_ramvar_name.fill(0);
            shell.run_resume_active = false;
            shell.run_resume_len = 0;
            shell.run_resume_pc = 0;
            shell.run_resume_data.fill(0);
            shell.run_goto_pending = false;
            shell.run_goto_target = 0;
            shell.len = 0;
            shell.cursor = 0;
            shell.history_nav = None;
            shell.buffer.fill(0);
            shell.cursor_visible = true;
            shell.blink_ticks = 0;
            canceled_wait = true;
        }
    }

    if canceled_wait {
        clear_run_abort_request();
        console::write_fmt(format_args!("\nrun: abgebrochen (Ctrl+C).\n"));
        prompt();
    }
}

/// Repaint an open Browser window when network/WebAccess state changes over time.
///
/// This deliberately runs from the normal kernel main loop, not shell::tick():
/// the timer handler executes in IRQ context and must never render a window that
/// acquires network/WebAccess locks. IRQ handlers only queue input and ticks;
/// painting stays in the main loop with interrupts enabled.
pub fn network_ui_poll() {
    if crate::interrupts::keyboard_input_pending()||!SHELL_ALIVE.load(Ordering::SeqCst) { return; }
    let tick = crate::networkhandle::clock_ticks();
    let bucket = tick / 10; // about twice per second at the current 20 Hz timer
    let last = BROWSER_LIVE_LAST_TICK.load(Ordering::Relaxed);
    if last == bucket { return; }
    BROWSER_LIVE_LAST_TICK.store(bucket, Ordering::Relaxed);

    let mut redirected = [0u8; DESKTOP_INPUT_CAP];
    let redirected_len = crate::browser::take_redirected_address(&mut redirected);

    let meta=crate::webaccess::meta();let(rx,tx)=crate::tls_transport::byte_counts();
    let mut error=[0u8;160];let n=crate::webaccess::error_copy(&mut error);
    let mut hash=0usize;for b in &error[..n]{hash=hash.wrapping_mul(31).wrapping_add(*b as usize);}
    let media_error=crate::media::last_load_error();let mut media_hash=0usize;for b in media_error.as_bytes(){media_hash=media_hash.wrapping_mul(31).wrapping_add(*b as usize);}
    let media_state=(crate::media::loading()as usize)|((crate::media::active()as usize)<<1);
    let signature=[crate::webaccess::state_code()as usize,crate::webaccess::raw_len(),meta.body_len,meta.status_code as usize,rx,tx,hash,crate::browser::document_ready()as usize,crate::browser::navigation_active()as usize,media_state,media_hash];
    static LAST:crate::spinlock::SpinLock<[usize;11]>=crate::spinlock::SpinLock::new([usize::MAX;11]);
    {let mut last=LAST.lock();if *last==signature&&redirected_len.is_none(){return;}*last=signature;}
    {
        let idx = {
            let mut shell = SHELL.lock();
            if shell.mode != ShellMode::Desktop { return; }
            let mut found = None;
            let mut i = 0usize;
            while i < shell.desktop.windows.len() {
                let w = shell.desktop.windows[i];
                if w.open && !w.minimized && w.kind == DesktopWindowKind::Browser {
                    if let Some(n) = redirected_len {
                        desktop_browser_set_address_bytes(&mut shell.desktop.windows[i], &redirected[..n]);
                        browser_set_status(&mut shell.desktop.windows[i], tr("HTTP-Redirect gefolgt.", "Followed HTTP redirect."));
                    }
                    if crate::media::loading(){browser_set_status(&mut shell.desktop.windows[i],tr("Video wird geladen - Eingaben bleiben aktiv.","Video loading - input remains active."));}
                    else if !media_error.is_empty(){browser_set_status(&mut shell.desktop.windows[i],media_error);}
                    else if crate::media::active(){browser_set_status(&mut shell.desktop.windows[i],tr("Video bereit: Play/Pause, Seek und Vollbild aktiv.","Video ready: play/pause, seek and fullscreen active."));}
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            found
        };
        if let Some(i) = idx { render_desktop_window_only(i); }
    }
}

pub fn poll() {
    // Read the same legacy port used by the early Enter test. No controller or
    // keyboard command is issued. IRQ1 and this fallback share one decoder.
    crate::interrupts::poll_legacy_input();
    crate::interrupts::dispatch_queued_keyboard(96);
    crate::interrupts::dispatch_queued_mouse(48);
    crate::usb_hid::poll();
    {
        if !crate::updater::busy() && EXEC_PENDING.swap(false, Ordering::SeqCst) {
            execute();
        }

        if EDITOR_COPY_PENDING.swap(false, Ordering::SeqCst) {
            copy_editor_selection_now();
            render_editor();
        }

        if EDITOR_PASTE_PENDING.swap(false, Ordering::SeqCst) {
            paste_editor_clipboard_now();
            render_editor();
        }

        if EDITOR_SAVE_PENDING.swap(false, Ordering::SeqCst) {
            save_editor_now();
            render_editor();
        }
    }
    // UI painting may take milliseconds. Keep IRQ1/IRQ12 enabled:
    // their handlers now only enqueue raw input, never acquire GUI locks.
    // This prevents the i8042 controller from losing scancodes during redraw.
    {
        // Keyboard input is higher priority than animations and telemetry.
        // The old order ran up to eight expensive UI ticks before dispatching
        // any queued desktop keystrokes, unlike the responsive shell mode.
        fluent_poll();
        let ticks=UI_PENDING_TICKS.swap(0,Ordering::Relaxed).min(2);
        for _ in 0..ticks { process_ui_tick(); fluent_tick(); }
        setup_flush();
    }
}

fn prompt() {
    crate::setup_visual::stop();
    {let shell=SHELL.lock();if setup_screen(shell.auth_state){setup_draw(&shell);return;}}
    apply_terminal_font();
    let mut shell = SHELL.lock();
    shell.buffer.fill(0);
    shell.len = 0;
    shell.cursor = 0;
    shell.history_nav = None;
    shell.mouse_left_prev = false;
    shell.cursor_visible = true;
    shell.blink_ticks = 0;

    if matches!(
        shell.auth_state,
        AuthState::LoginPrompt
            | AuthState::LoginResetConfirm
            | AuthState::LoginResetCode
            | AuthState::LoginResetNewPassword
            | AuthState::LoginResetConfirmPassword
    ) {
        draw_auth_ui(shell.auth_state);
        let (field_row, field_col, _) = login_field_layout();
        shell.prompt_col = field_col;
        shell.prompt_row = field_row;
        shell.login_field_active = true;
        return;
    }
    if shell.auth_state != AuthState::Ready {
        shell.prompt_col = 0;
        shell.prompt_row = 0;
    }

    let cwd = cwd_str(&shell);
    let prompt_text = match shell.auth_state {
        AuthState::SetupChooseLanguage => format_args!("SETUP LANG> "),
        AuthState::SetupAskPassword => format_args!("SETUP PW> "),
        AuthState::SetupConfirmPassword => format_args!("SETUP PW2> "),
        AuthState::SetupAskBackupCode => if LANG_US.load(Ordering::SeqCst) { format_args!("SETUP CODE> ") } else { format_args!("SETUP CODE> ") },
        AuthState::SetupAppearance => if LANG_US.load(Ordering::SeqCst) { format_args!("SETUP STYLE> ") } else { format_args!("SETUP STYLE> ") },
        AuthState::SetupChooseInstallDir => if LANG_US.load(Ordering::SeqCst) { format_args!("INSTALL DRIVE> ") } else { format_args!("LAUFWERK> ") },
        AuthState::SetupRemoveUsbBeforeReboot => if LANG_US.load(Ordering::SeqCst) { format_args!("REMOVE USB> ") } else { format_args!("USB RAUS> ") },
        AuthState::SetupCopyFailChoice => if LANG_US.load(Ordering::SeqCst) { format_args!("COPY ABORT?> ") } else { format_args!("COPY ABBRUCH?> ") },
        AuthState::SetupUefiFileInstallConfirm => format_args!("UEFI INSTALL> "),
        AuthState::SetupKosmfsEraseChoice => format_args!("ERASE?> "),
        AuthState::LoginPrompt => format_args!("PW> "),
        AuthState::LoginResetConfirm => format_args!("RESET?> "),
        AuthState::LoginResetCode => format_args!("RESET CODE> "),
        AuthState::LoginResetNewPassword => format_args!("RESET PW> "),
        AuthState::LoginResetConfirmPassword => format_args!("RESET PW2> "),
        AuthState::SetupChooseStartMode => if LANG_US.load(Ordering::SeqCst) { format_args!("START MODE> ") } else { format_args!("STARTMODUS> ") },
        AuthState::IntroContinue => format_args!(""),
        AuthState::Ready => format_args!("{cwd}> "),
    };
    let (cols, _) = console::dimensions().unwrap_or((80, 25));
    let cols = cols.max(1);
    let (start_col, start_row) = console::cursor_pos().unwrap_or((0, 0));
    console::write_fmt(prompt_text);

    let prompt_len = match shell.auth_state {
        AuthState::SetupChooseLanguage => 12,
        AuthState::SetupAskPassword => 10,
        AuthState::SetupConfirmPassword => 11,
        AuthState::SetupAskBackupCode => 12,
        AuthState::SetupAppearance => 12,
        AuthState::SetupChooseInstallDir => if LANG_US.load(Ordering::SeqCst) { 15 } else { 10 },
        AuthState::SetupRemoveUsbBeforeReboot => if LANG_US.load(Ordering::SeqCst) { 12 } else { 9 },
        AuthState::SetupCopyFailChoice => if LANG_US.load(Ordering::SeqCst) { 12 } else { 14 },
        AuthState::SetupUefiFileInstallConfirm => 14,
        AuthState::SetupKosmfsEraseChoice => 8,
        AuthState::LoginPrompt => 7,
        AuthState::LoginResetConfirm => 8,
        AuthState::LoginResetCode => 12,
        AuthState::LoginResetNewPassword => 10,
        AuthState::LoginResetConfirmPassword => 11,
        AuthState::SetupChooseStartMode => if LANG_US.load(Ordering::SeqCst) { 12 } else { 11 },
        AuthState::IntroContinue => 0,
        AuthState::Ready => cwd_str(&shell).len() + 2,
    };
    let total = start_col + prompt_len;
    shell.prompt_row = start_row + total / cols;
    shell.prompt_col = total % cols;
}

fn render_shell_input(shell: &mut Shell) {
    if setup_screen(shell.auth_state){if matches!(shell.auth_state,AuthState::SetupAskPassword|AuthState::SetupConfirmPassword|AuthState::SetupAskBackupCode){SETUP_REDRAW.fetch_max(1,Ordering::Relaxed);}return;}
    if shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery {
        return;
    }
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    if cols == 0 || rows == 0 {
        return;
    }

    if auth_uses_modern_card(shell.auth_state) && console::pixel_dimensions().is_some(){
        // All password-reset steps use the same pixel field. Never display
        // the password or backup code as terminal text, even during cursor blink.
        let (x,y,w,h)=modern_login_input();
        let colors=login_colors();
        let buffered=console::desktop_backbuffer_begin_region_pixels(x,y,w,h);
        console::begin_bulk_draw();
        console::gfx_round_rect_rgb(x,y,w,h,9,colors.input,Some(colors.input_border));
        let n=shell.buffer[..shell.len].iter().filter(|&&b| b<0x80 || b>=0xC0).count().min(AUTH_MAX_LEN);
        if shell.auth_state==AuthState::LoginResetConfirm {
            let typed=core::str::from_utf8(&shell.buffer[..shell.len]).unwrap_or("");
            login_draw_text(x+16,y+14,typed,colors.dot);
        } else {
            for i in 0..n {
                console::gfx_round_rect_rgb(x+18+i*18,y+19,7,7,3,colors.dot,None);
            }
        }
        if shell.cursor_visible {
            let caret=(x+17+n*18).min(x+w.saturating_sub(11));
            console::gfx_fill_rect_rgb(caret,y+12,2,21,colors.caret[0],colors.caret[1],colors.caret[2]);
        }
        console::end_bulk_draw();
        if buffered {console::desktop_backbuffer_present();}
        return;
    }
    let prompt_row = shell.prompt_row.min(rows.saturating_sub(1));
    let prompt_col = shell.prompt_col.min(cols.saturating_sub(1));
    let available = cols.saturating_sub(prompt_col);
    if available == 0 {
        return;
    }

    let text = core::str::from_utf8(&shell.buffer[..shell.len]).unwrap_or("");
    let cursor_visual = byte_index_to_visual(&shell.buffer[..shell.len], shell.cursor);
    let mut rendered_cols = 0usize;

    // Important final polish: keypresses in shell-only mode update only the
    // current input/print row. Bulk mode prevents per-cell mouse redraw/flicker.
    console::begin_bulk_draw();
    for ch in text.chars().take(available) {
        console::set_cell(prompt_col + rendered_cols, prompt_row, Some(ch));
        rendered_cols += 1;
    }

    while rendered_cols < available {
        console::set_cell(prompt_col + rendered_cols, prompt_row, None);
        rendered_cols += 1;
    }
    // Force this one line to be re-rasterized with the active font/colors now.
    // set_cell intentionally skips unchanged bytes, so after font/style changes the
    // row could otherwise look old until the next mouse click/full redraw.
    console::redraw_cells_region(prompt_col, prompt_row, available, 1);
    if shell.cursor_visible {
        let caret_col = prompt_col.saturating_add(cursor_visual.min(available.saturating_sub(1)));
        draw_text_insertion_cursor(caret_col, prompt_row);
    }
    console::end_bulk_draw();
}

fn prev_char_boundary(bytes: &[u8], mut idx: usize) -> usize {
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && (bytes[idx] & 0b1100_0000) == 0b1000_0000 {
        idx -= 1;
    }
    idx
}

fn next_char_boundary(bytes: &[u8], mut idx: usize) -> usize {
    if idx >= bytes.len() {
        return bytes.len();
    }
    idx += 1;
    while idx < bytes.len() && (bytes[idx] & 0b1100_0000) == 0b1000_0000 {
        idx += 1;
    }
    idx.min(bytes.len())
}

fn byte_index_to_visual(bytes: &[u8], byte_idx: usize) -> usize {
    let text = core::str::from_utf8(bytes).unwrap_or("");
    let mut visual = 0usize;
    let mut idx = 0usize;
    for ch in text.chars() {
        if idx >= byte_idx {
            break;
        }
        idx += ch.len_utf8();
        visual += 1;
    }
    visual
}

fn visual_to_byte_index(bytes: &[u8], visual_col: usize) -> usize {
    let text = core::str::from_utf8(bytes).unwrap_or("");
    let mut idx = 0usize;
    for (count, ch) in text.chars().enumerate() {
        if count >= visual_col {
            break;
        }
        idx += ch.len_utf8();
    }
    idx.min(bytes.len())
}

fn push_history(shell: &mut Shell, input: &[u8]) {
    if input.is_empty() {
        return;
    }

    let cap = SHELL_HISTORY_MAX;
    if cap == 0 {
        return;
    }

    if shell.history_len > cap {
        shell.history_len = cap;
    }

    if shell.history_len > 0 {
        let last = shell.history_len - 1;
        let last_len = shell.history_lens[last];
        if last_len == input.len() && shell.history[last][..last_len] == *input {
            return;
        }
    }

    if shell.history_len < cap {
        let idx = shell.history_len;
        shell.history[idx].fill(0);
        shell.history[idx][..input.len()].copy_from_slice(input);
        shell.history_lens[idx] = input.len();
        shell.history_len += 1;
        return;
    }

    let mut i = 1usize;
    while i < cap {
        let prev = i - 1;
        let len = shell.history_lens[i];
        let (older, newer) = shell.history.split_at_mut(i);
        older[prev].fill(0);
        older[prev][..len].copy_from_slice(&newer[0][..len]);
        shell.history_lens[prev] = len;
        i += 1;
    }
    let last = cap - 1;
    shell.history[last].fill(0);
    shell.history[last][..input.len()].copy_from_slice(input);
    shell.history_lens[last] = input.len();
}

fn load_history_entry(shell: &mut Shell, idx: usize) {
    if idx >= shell.history_len {
        return;
    }
    let len = shell.history_lens[idx];
    shell.buffer.fill(0);
    shell.buffer[..len].copy_from_slice(&shell.history[idx][..len]);
    shell.len = len;
    shell.cursor = len;
    shell.history_nav = Some(idx);
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    render_shell_input(shell);
}

fn draw_mez_clock() {
    let Some((h, m)) = rtc_time_mez() else {
        return;
    };
    let mut text = [b' '; 10];
    text[0] = b'M';
    text[1] = b'E';
    text[2] = b'Z';
    text[3] = b' ';
    text[4] = b'0' + (h / 10);
    text[5] = b'0' + (h % 10);
    text[6] = b':';
    text[7] = b'0' + (m / 10);
    text[8] = b'0' + (m % 10);
    text[9] = b' ';

    let (cols, _) = console::dimensions().unwrap_or((80, 25));
    if cols < text.len() {
        return;
    }
    let start_col = cols - text.len();
    for (i, ch) in text.iter().enumerate() {
        console::set_cell(start_col + i, 0, Some(*ch as char));
    }
}

fn cmos_read(reg: u8) -> u8 {
    let mut idx: Port<u8> = Port::new(0x70);
    let mut data: Port<u8> = Port::new(0x71);
    unsafe {
        idx.write(reg);
        data.read()
    }
}

fn bcd_to_bin(v: u8) -> u8 {
    ((v >> 4) * 10) + (v & 0x0F)
}

fn rtc_time_mez()->Option<(u8,u8)>{crate::tls_clock::time().map(|(h,m,_)|(h,m))}

fn reboot() -> ! {
    crate::ntwdrv::pre_reboot_pci_report();
    console::write_fmt(format_args!("Reboot...\n"));
    cpu_interrupts::disable();

    let mut status_port: Port<u8> = Port::new(0x64);
    let mut command_port: Port<u8> = Port::new(0x64);
    loop {
        let status = unsafe { status_port.read() };
        if (status & 0x02) == 0 {
            break;
        }
    }
    unsafe {
        command_port.write(0xFEu8);
    }
    loop {
        hlt();
    }
}

fn shutdown() -> ! {
    console::write_fmt(format_args!("Shutdown...\n"));
    // Stop timer/keyboard activity before ACPI ownership and S5 writes. The old
    // path kept interrupts enabled while following firmware tables and could
    // fault or re-enter console code during shutdown.
    cpu_interrupts::disable();

    match crate::cpuhandle::hypervisor_kind() {
        crate::cpuhandle::HypervisorKind::Qemu
        | crate::cpuhandle::HypervisorKind::Kvm
        | crate::cpuhandle::HypervisorKind::VirtualBox => unsafe {
            // Emulator-specific power-off fallbacks.
            let mut qemu_new: Port<u16> = Port::new(0x604);
            qemu_new.write(0x2000);
            let mut qemu_old: Port<u16> = Port::new(0xB004);
            qemu_old.write(0x2000);
            let mut bochs: Port<u16> = Port::new(0x4004);
            bochs.write(0x3400);
            let mut vbox: Port<u16> = Port::new(0x4004);
            vbox.write(0x2000);
        },
        _ => {
            // The ACPI parser now uses the bootloader physical-memory mapping;
            // it never dereferences raw physical addresses such as 0x40e.
            // Invalid/missing tables fail closed and simply return here.
            crate::acpi::try_poweroff();
        }
    }

    console::write_fmt(format_args!("Power-off was not accepted; system halted safely.\n"));
    loop { hlt(); }
}
