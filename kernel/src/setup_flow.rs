fn install_dir_collect(shell: &Shell, dirs: &mut [[u8; PATH_LEN]; 16], lens: &mut [usize; 16]) -> usize {
    let mut count = 0usize;
    let mut add = |path: &str, dirs: &mut [[u8; PATH_LEN]; 16], lens: &mut [usize; 16], count: &mut usize| {
        if *count >= dirs.len() { return; }
        if storage::list_dir(path, &mut [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; 1]).is_ok() {
            let bytes = path.as_bytes();
            let take = bytes.len().min(PATH_LEN);
            dirs[*count] = [0; PATH_LEN];
            dirs[*count][..take].copy_from_slice(&bytes[..take]);
            lens[*count] = take;
            *count += 1;
        }
    };
    add("/", dirs, lens, &mut count);
    add("/SYSTEM", dirs, lens, &mut count);
    add("/USER", dirs, lens, &mut count);
    add("/DESKTOP", dirs, lens, &mut count);
    let cwd = cwd_str(shell);
    if cwd != "/" && cwd != "/SYSTEM" && cwd != "/USER" && cwd != "/DESKTOP" {
        add(cwd, dirs, lens, &mut count);
    }
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; EXPLORER_MAX_ENTRIES];
    if let Ok(n) = storage::list_dir("/", &mut entries) {
        let mut i = 0usize;
        while i < n && i < EXPLORER_MAX_ENTRIES && count < dirs.len() {
            if entries[i].is_dir {
                let name = entry_name(&entries[i].name);
                let mut path_buf = [0u8; PATH_LEN];
                if let Ok(path) = join_path("/", name, &mut path_buf) {
                    let mut exists = false;
                    let mut j = 0usize;
                    while j < count {
                        if lens[j] == path.len() && &dirs[j][..lens[j]] == path.as_bytes() { exists = true; break; }
                        j += 1;
                    }
                    if !exists {
                        let bytes = path.as_bytes();
                        dirs[count] = [0; PATH_LEN];
                        dirs[count][..bytes.len()].copy_from_slice(bytes);
                        lens[count] = bytes.len();
                        count += 1;
                    }
                }
            }
            i += 1;
        }
    }
    count
}

fn install_dir_cmd(shell: &mut Shell, rest: &str) {
    let arg = rest.trim();
    if arg.is_empty() || arg == "list" || arg == "select" {
        let active = core::str::from_utf8(&shell.install_dir[..shell.install_dir_len]).unwrap_or("/SYSTEM");
        console::write_fmt(format_args!("Aktives Install-Laufwerk: {}\n", active));
        console::write_fmt(format_args!("Verfügbare Install-Verzeichnisse:\n"));
        let mut dirs = [[0u8; PATH_LEN]; 16];
        let mut lens = [0usize; 16];
        let count = install_dir_collect(shell, &mut dirs, &mut lens);
        let mut i = 0usize;
        while i < count {
            let p = core::str::from_utf8(&dirs[i][..lens[i]]).unwrap_or("/");
            console::write_fmt(format_args!("  {}: {}\n", i, p));
            i += 1;
        }
        console::write_fmt(format_args!("Nutzung: installdir <nummer> oder installdir <existierender-pfad>\n"));
        return;
    }
    if let Ok(idx) = arg.parse::<usize>() {
        let mut dirs = [[0u8; PATH_LEN]; 16];
        let mut lens = [0usize; 16];
        let count = install_dir_collect(shell, &mut dirs, &mut lens);
        if idx >= count {
            console::write_fmt(format_args!("Install-Verzeichnis Nummer {} existiert nicht. Nutze: installdir list\n", idx));
            return;
        }
        shell.install_dir = [0; PATH_LEN];
        shell.install_dir[..lens[idx]].copy_from_slice(&dirs[idx][..lens[idx]]);
        shell.install_dir_len = lens[idx];
        let p = core::str::from_utf8(&shell.install_dir[..shell.install_dir_len]).unwrap_or("/SYSTEM");
        console::write_fmt(format_args!("Install-Verzeichnis gesetzt: {}\n", p));
        return;
    }
    let mut path_buf = [0u8; PATH_LEN];
    let path = if arg.starts_with('/') {
        arg
    } else {
        let cwd = cwd_str(shell);
        match join_path(cwd, arg, &mut path_buf) {
            Ok(p) => p,
            Err(_) => { console::write_fmt(format_args!("Pfad zu lang oder ungültig.\n")); return; }
        }
    };
    let mut entries = [NodeMeta { name: [0; PATH_LEN], len: 0, is_dir: false }; 1];
    if storage::list_dir(path, &mut entries).is_err() {
        console::write_fmt(format_args!("Install-Verzeichnis existiert nicht oder ist kein Ordner.\n"));
        return;
    }
    let bytes = path.as_bytes();
    let take = bytes.len().min(PATH_LEN);
    shell.install_dir = [0; PATH_LEN];
    shell.install_dir[..take].copy_from_slice(&bytes[..take]);
    shell.install_dir_len = take;
    console::write_fmt(format_args!("Install-Verzeichnis gesetzt: {}\n", path));
}

fn install_drive_cmd(rest: &str) {
    let arg = rest.trim();
    if arg.is_empty() || arg == "list" {
        console::write_fmt(format_args!("{}\n", tr("Gefundene Installationslaufwerke:", "Detected install drives:")));
        let mut idx = 0usize;
        while idx < 4 {
            if storage::drive_present(idx) {
                let active = if storage::active_drive_index() == idx { tr(" *aktiv", " *active") } else { "" };
                let name = storage::drive_name(idx);
                console::write_fmt(format_args!("  {}: {}{}\n", idx, name, active));
            }
            idx += 1;
        }
        console::write_fmt(format_args!("{}\n", tr("Nutzung: laufwerk <C|D|nummer>  (oder: installdrive <C|D|nummer>)", "Usage: drive <C|D|number>  (or: installdrive <C|D|number>)")));
        console::write_fmt(format_args!("{}\n", tr("Es werden nur vorhandene KosmOS-Laufwerke angezeigt.", "Only existing KosmOS drives are shown.")));
        return;
    }
    let idx = match storage::drive_index_from_token(arg) {
        Some(v) => v,
        None => {
            console::write_fmt(format_args!("{}\n", tr("Nutzung: laufwerk <C|D|nummer>  (oder: installdrive <C|D|nummer>)", "Usage: drive <C|D|number>  (or: installdrive <C|D|number>)")));
            return;
        }
    };
    match storage::select_install_drive(idx) {
        Ok(()) => {
            match storage::init() {
                Ok(()) => console::write_fmt(format_args!("{} {}\n", tr("Installationslaufwerk aktiv:", "Install drive active:"), storage::active_drive_name())),
                Err(err) => fs_error(err),
            }
        }
        Err(FsError::NoDisk) => console::write_fmt(format_args!("{}\n", tr("Dieses Laufwerk ist nicht verfügbar.", "This drive is not available."))),
        Err(err) => fs_error(err),
    }
}

fn fs_error(err: FsError) {
    console::set_text_background_color_no_redraw(0x0C, 0x00);
    match err {
        FsError::NoDisk => console::write_fmt(format_args!("{}", tr("Kein Datenträger verfügbar. Prüfe IDE/AHCI-Modus.\n", "No storage device available. Check IDE/AHCI mode.\n"))),
        FsError::Io => console::write_fmt(format_args!("{}", tr("I/O-Fehler.\n", "I/O error.\n"))),
        FsError::InvalidName => console::write_fmt(format_args!("{}", tr("Ungültiger Dateiname.\n", "Invalid filename.\n"))),
        FsError::NotFound => console::write_fmt(format_args!("{}", tr("Pfad nicht gefunden.\n", "Path not found.\n"))),
        FsError::NoSpace => console::write_fmt(format_args!("{}", tr("Kein Speicherplatz frei.\n", "No free storage space.\n"))),
        FsError::BufferTooSmall => console::write_fmt(format_args!("{}", tr("Datei ist zu groß.\n", "File is too large.\n"))),
        FsError::AlreadyExists => console::write_fmt(format_args!("{}", tr("Pfad existiert bereits.\n", "Path already exists.\n"))),
        FsError::NotDirectory => console::write_fmt(format_args!("{}", tr("Kein Ordner.\n", "Not a directory.\n"))),
        FsError::IsDirectory => console::write_fmt(format_args!("{}", tr("Pfad ist ein Ordner.\n", "Path is a directory.\n"))),
    }
    console::set_text_background_color_no_redraw(0x0F, 0x00);
}

fn ensure_fs_ready() -> bool {
    match storage::init() {
        Ok(()) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

fn ensure_system_dir() -> bool {
    if !ensure_fs_ready() {
        return false;
    }
    match storage::mkdir("/SYSTEM") {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

fn ensure_userinfo_dir() -> bool {
    if !ensure_system_dir() {
        return false;
    }
    match storage::mkdir(USERINFO_DIR_PATH) {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

const SNAKE_XC_TEXT: &str = "KosmOS\\XC // Rng(3) // DF // .window(Snake XC) // .size(520,460) // .bg(black) // .ramvar(game,snake) // .ramvar(board_w,20) // .ramvar(board_h,20) // .ramvar(score,0) // .ramvar(high,0) // .ramvar(snake_x,10) // .ramvar(snake_y,10) // .ramvar(dx,1) // .ramvar(dy,0) // .ramvar(food_x,5) // .ramvar(food_y,5) // .fsread(/games/snake.high,high) // .storageleft(free) // .print(Snake XC gestartet) // .print(WASD/Pfeile = bewegen, R = Neustart) // .print(Freier Speicher: $(ramvar free) Bytes) // .boost() // .snake_reset() // .snake_draw_body() // ky(W).pressed .snake_dir(0,-1) // ky(S).pressed .snake_dir(0,1) // ky(A).pressed .snake_dir(-1,0) // ky(D).pressed .snake_dir(1,0) // ky(UP).pressed .snake_dir(0,-1) // ky(DOWN).pressed .snake_dir(0,1) // ky(LEFT).pressed .snake_dir(-1,0) // ky(RIGHT).pressed .snake_dir(1,0) // ky(R).pressed .snake_reset() // IP(always).tick .snake_step() // .snake_draw_body()\n";

fn ensure_games_dir() -> bool {
    if !ensure_fs_ready() {
        return false;
    }
    let ok = match storage::mkdir(GAMES_DIR_PATH) {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    };
    ok
}

fn ensure_builtin_games() {
    if !ensure_games_dir() {
        return;
    }
    let mut probe = [0u8; 4];
    // Snake is built in. Keep only the normal lowercase games folder.
    let _ = storage::write_file(SNAKE_XC_PATH, SNAKE_XC_TEXT.as_bytes());
    if storage::read_file("/games/snake.high", &mut probe).is_err() {
        let _ = storage::write_file("/games/snake.high", b"0");
    }
}

fn init_system_files_minimal(shell: &mut Shell) {
    // Built-in demo files are user-visible and should exist even if /SYSTEM
    // setup cannot be written yet on a fragile first real-hardware boot.
    ensure_builtin_games();
    if !ensure_system_dir() {
        return;
    }
    let credits=include_bytes!("../../credits.txt");
    if !storage::using_ram_fallback(){let _=storage::write_file("/SYSTEM/credits.txt",credits);}
    let mut probe = [0u8; 8];
    let first_boot = storage::read_file(SETUP_MARKER_PATH, &mut probe).is_err();
    if first_boot {
        let _ = storage::write_file(SETUP_MARKER_PATH, b"done\n");
    }

    shell.lang_us = load_selected_language().unwrap_or(false);
    let restored_ts = LANG_TS.load(Ordering::SeqCst);
    set_lang_us(shell.lang_us);
    LANG_TS.store(restored_ts, Ordering::SeqCst);
    fluent_load_login_theme();
    if let Some(len) = load_auth_password(&mut shell.auth_password) {
        shell.auth_password_len = len;
        shell.auth_state = AuthState::LoginPrompt;
        shell.login_field_active = false;
    } else {
        shell.auth_state = AuthState::SetupChooseLanguage;
        shell.login_field_active = false;
        // The native wizard draws the initial language page in prompt().
    }
    apply_terminal_font();
    ensure_builtin_games();
}

fn run_boot_phase_step(shell: &mut Shell) {
    match shell.boot_phase {
        BootPhase::LoadSystemFiles => {
            let _ = ensure_tools_dir();
            let _ = ensure_cache_dir();
            let _ = ensure_autostart_dir();
            ensure_builtin_games();
            ensure_clearcacheclipboard_script();
            ensure_backup_reset_code_file();
            shell.boot_phase = BootPhase::LoadProtectSettings;
        }
        BootPhase::LoadProtectSettings => {
            load_protect_settings();
            load_battery_rule_settings();
            shell.boot_phase = BootPhase::Done;
        }
        BootPhase::Done => {}
    }
}

fn show_first_setup_intro() {
    if !ensure_system_dir() {
        return;
    }
    let mut probe = [0u8; 8];
    if storage::read_file(INTRO_MARKER_PATH, &mut probe).is_ok() {
        return;
    }
    let _ = storage::write_file(INTRO_MARKER_PATH, b"done\n");
    print_intro_text();
}

fn print_intro_text() {
    console::write_fmt(format_args!("\n{}\n", tr(
        "========== KOSMOS V6 ERSTE-SCHRITTE ==========" ,
        "========== KOSMOS V6 FIRST STEPS =========="
    )));
    console::write_fmt(format_args!("{}\n\n", tr("Willkommen bei KosmOS v7.", "Welcome to KosmOS v7.")));
    console::write_fmt(format_args!("{}\n", tr("1) Grundidee", "1) Basic idea")));
    console::write_fmt(format_args!("{}\n", tr(
        "KosmOS v7 ist ein Lern- und Hobby-OS mit Konsole, Dateisystem, Desktop,",
        "KosmOS v7 is a learning and hobby OS with console, file system, desktop,"
    )));
    console::write_fmt(format_args!("{}\n\n", tr(
        "Editor, Skriptlogik und Low-Level-Komponenten in Rust.",
        "editor, scripting logic and low-level components in Rust."
    )));
    console::write_fmt(format_args!("{}\n", tr("2) Schnellstart", "2) Quick start")));
    console::write_fmt(format_args!("{}\n", tr(" - help                  -> alle Befehle anzeigen", " - help                  -> show all commands")));
    console::write_fmt(format_args!("{}\n", tr(" - desktop              -> Desktop starten", " - desktop              -> start Desktop")));
    console::write_fmt(format_args!("{}\n", tr(" - shellonly            -> künftig Shell-only starten", " - shellonly            -> boot shell-only next time")));
    console::write_fmt(format_args!("{}\n", tr(" - desktopmode          -> künftig Desktop starten", " - desktopmode          -> boot Desktop next time")));
    console::write_fmt(format_args!("{}\n\n", tr(" - clear                -> Konsole leeren", " - clear                -> clear console")));
    console::write_fmt(format_args!("{}\n", tr("3) Dateisystem", "3) File system")));
    console::write_fmt(format_args!("{}\n", tr(" - fs ls [pfad]         -> Inhalte anzeigen", " - fs ls [path]         -> list contents")));
    console::write_fmt(format_args!("{}\n", tr(" - fs cd <pfad>         -> Verzeichnis wechseln", " - fs cd <path>         -> change directory")));
    console::write_fmt(format_args!("{}\n", tr(" - fs mkdir <pfad>      -> Ordner anlegen", " - fs mkdir <path>      -> create folder")));
    console::write_fmt(format_args!("{}\n\n", tr(" - fs write <p> <text>  -> Datei schreiben", " - fs write <p> <text>  -> write file")));
    console::write_fmt(format_args!("{}\n", tr("4) Editor, Desktop und Apps", "4) Editor, Desktop and apps")));
    console::write_fmt(format_args!("{}\n", tr(" - edt <pfad>           -> Datei im Editor öffnen", " - edt <path>           -> open file in editor")));
    console::write_fmt(format_args!("{}\n", tr(" - tetris               -> Minispiel starten", " - tetris               -> start minigame")));
    console::write_fmt(format_args!("{}\n", tr(" - Rechtsklick im Desktop: neu, editieren, kopieren, einfuegen", " - right-click on Desktop: new, edit, copy, paste")));
    console::write_fmt(format_args!("{}\n\n", tr(" - Desktop-EDT scrollt automatisch beim Schreiben.", " - Desktop EDT auto-scrolls while typing.")));
    console::write_fmt(format_args!("{}\n", tr("5) Sicherheit", "5) Security")));
    console::write_fmt(format_args!("{}\n\n", tr(
        "SYSTEM-Dateien sind standardmaessig geschützt. Nutze perms inf für Wartung.",
        "SYSTEM files are protected by default. Use perms inf for maintenance."
    )));
    console::write_fmt(format_args!("{}\n", tr("Viel Spaß beim Bauen. Danke, dass du KosmOS v7 nutzt!", "Have fun building. Thanks for using KosmOS v7!")));
    console::write_fmt(format_args!("===============================================\n\n"));
}


fn intro_continue_button_layout() -> (usize, usize, usize, usize) {
    let (cols, _) = console::dimensions().unwrap_or((80, 25));
    let label = tr("Weiter", "Continue");
    let width = label.len().saturating_add(4).max(10);
    let start = cols.saturating_sub(width) / 2;
    (18, start, start + width, width)
}

fn draw_intro_continue_screen() {
    console::clear_screen();
    console::begin_bulk_draw();
    if let Some((px_w, px_h)) = console::pixel_dimensions() {
        console::gfx_clear_rgb(5, 9, 20);
        console::gfx_fill_rect_rgb(80, 70, px_w.saturating_sub(160), px_h.saturating_sub(140), 9, 16, 36);
        console::gfx_frame_rect_rgb(80, 70, px_w.saturating_sub(160), px_h.saturating_sub(140), 2, 94, 145, 210);
    }
    draw_centered_line(3, tr("KosmOS Secure ist bereit", "KosmOS Secure is ready"));
    draw_centered_line(5, tr("Der Desktop wird gleich sicher vorbereitet.", "The desktop will be prepared securely."));
    draw_centered_line(7, tr("FluentWave Desktop, Smart-Redraws, Akku-Status und Setup Secure.", "FluentWave desktop, smart redraws, battery status and Setup Secure."));
    draw_centered_line(9, tr("Klicke Weiter oder druecke Enter zum Start.", "Click Continue or press Enter to start."));
    let (row, start, _, width) = intro_continue_button_layout();
    gui_draw_button(start, row, width, tr("Weiter", "Continue"));
    draw_centered_line(row + 2, tr("Enter funktioniert ebenfalls.", "Enter works too."));
    console::end_bulk_draw();
}

fn show_first_setup_intro_gate(shell: &mut Shell) {
    let mut probe = [0u8; 8];
    if storage::read_file(INTRO_MARKER_PATH, &mut probe).is_ok() {
        shell.auth_state = AuthState::Ready;
        run_autostart_scripts(shell);
        if load_start_mode_shell_only() {
            console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
            console::clear_screen();
            show_kernel_banner_green();
            move_cursor_below_banner();
            console::write_fmt(format_args!("{}\n", tr("Shell-only Modus gestartet.", "Shell-only mode started.")));
            console::write_fmt(format_args!("{}\n", tr("Tippe 'desktopmode' für Desktop oder 'desktop' für einmal Desktop.", "Type 'desktopmode' for Desktop or 'desktop' once.")));
        } else {
            enter_desktop_mode(shell);
        }
        return;
    }
    shell.auth_state = AuthState::IntroContinue;
    shell.mode = ShellMode::Shell;
    shell.len = 0;
    shell.cursor = 0;
    shell.buffer.fill(0);
    shell.mouse_left_prev = false;
    let _ = storage::write_file(INTRO_MARKER_PATH, b"done\n");
    draw_intro_continue_screen();
}

fn finish_intro_continue(shell: &mut Shell) {
    shell.auth_state = AuthState::Ready;
    run_autostart_scripts(shell);
    if load_start_mode_shell_only() {
        console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
        console::clear_screen();
        show_kernel_banner_green();
        move_cursor_below_banner();
        console::write_fmt(format_args!("{}\n", tr("Shell-only Modus gestartet.", "Shell-only mode started.")));
        console::write_fmt(format_args!("{}\n", tr("Tippe 'desktopmode' zum Speichern des Desktop-Starts oder 'desktop' für einmal Desktop.", "Type 'desktopmode' to save Desktop startup or 'desktop' once.")));
    } else {
        enter_desktop_mode(shell);
    }
}

fn save_start_mode_shell_only(shell_only: bool) -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let value = if shell_only { b"shell\n" as &[u8] } else { b"desktop\n" as &[u8] };
    storage::write_file(START_MODE_PATH, value).is_ok()
}

fn load_start_mode_shell_only() -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let mut buf = [0u8; 16];
    let Ok(len) = storage::read_file(START_MODE_PATH, &mut buf) else {
        return false;
    };
    let raw = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
    raw.eq_ignore_ascii_case("shell") || raw.eq_ignore_ascii_case("shellonly")
}

fn show_kernel_banner_green() {
    console::set_text_background_color(0x0A, 0x00);
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let start_row = 0;

    let mut r = 0usize;
    while r < BANNER.len() {
        let line = BANNER[r];
        let width = line.chars().count();
        let start_col = if cols > width { (cols - width) / 2 } else { 0 };
        for (c, ch) in line.chars().enumerate() {
            if start_row + r >= rows || start_col + c >= cols {
                break;
            }
            console::set_cell(start_col + c, start_row + r, Some(ch));
        }
        r += 1;
    }
}

fn move_cursor_below_banner() {
    console::set_text_background_color_no_redraw(0x0F, 0x00);
    let mut i = 0usize;
    while i < 13 {
        console::write_fmt(format_args!("\n"));
        i += 1;
    }
}

fn ensure_autostart_dir() -> bool {
    if !ensure_system_dir() {
        return false;
    }
    match storage::mkdir("/SYSTEM/autostart") {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

fn ensure_tools_dir() -> bool {
    if !ensure_system_dir() {
        return false;
    }
    match storage::mkdir("/SYSTEM/tools") {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

fn ensure_clearcacheclipboard_script() {
    if !ensure_tools_dir() {
        return;
    }
    let mut probe = [0u8; 64];
    if storage::read_file(CLIPBOARD_CLEAR_SCRIPT_PATH, &mut probe).is_ok() {
        return;
    }
    let _ = storage::write_file(CLIPBOARD_CLEAR_SCRIPT_PATH, b"clear cache\n");
}

fn ensure_backup_reset_code_file() {
    if !ensure_userinfo_dir() {
        return;
    }
    let mut probe = [0u8; 64];
    match storage::read_file(BACKUP_RESET_CODE_PATH, &mut probe) {
        Ok(len) if len > 0 && crate::hsh::is_encoded(&probe[..len]) => return,
        Ok(len) if len > 0 => {
            // Migrate the old plaintext reset code in place.
            if let Ok(old) = core::str::from_utf8(&probe[..len]) {
                let trimmed = old.trim();
                if !trimmed.is_empty() {
                    let _ = save_backup_reset_code(trimmed);
                    return;
                }
            }
        }
        _ => {}
    }
    // Recovery is opt-in. Never manufacture a publicly known fallback code.
}

fn ensure_cache_dir() -> bool {
    if !ensure_system_dir() {
        return false;
    }
    match storage::mkdir("/SYSTEM/cache") {
        Ok(()) | Err(FsError::AlreadyExists) => true,
        Err(err) => {
            fs_error(err);
            false
        }
    }
}

fn clear_cache_cmd() {
    if !ensure_cache_dir() {
        return;
    }
    match storage::delete_dir_recursive("/SYSTEM/cache") {
        Ok(()) => {}
        Err(FsError::NotFound) => {}
        Err(err) => {
            fs_error(err);
            return;
        }
    }
    match storage::mkdir("/SYSTEM/cache") {
        Ok(()) | Err(FsError::AlreadyExists) => {
            console::write_fmt(format_args!("Cache geleert.\n"));
        }
        Err(err) => fs_error(err),
    }
}

fn run_autostart_scripts(shell: &mut Shell) {
    if !ensure_autostart_dir() {
        return;
    }
    if !protect::allow_scripts() {
        console::write_fmt(format_args!("autostart: durch protecthardware RAM deaktiviert.\n"));
        return;
    }

    let mut entries = [NodeMeta {
        name: [0; PATH_LEN],
        len: 0,
        is_dir: false,
    }; 16];

    let count = match storage::list_dir("/SYSTEM/autostart", &mut entries) {
        Ok(n) => n,
        Err(err) => {
            fs_error(err);
            return;
        }
    };

    let mut i = 0usize;
    while i < count {
        if !entries[i].is_dir {
            let name = entry_name(&entries[i].name);
            if name.ends_with(".run") {
                let mut full = [0u8; PATH_LEN];
                let prefix = b"/SYSTEM/autostart/";
                let name_bytes = name.as_bytes();
                if prefix.len() + name_bytes.len() < PATH_LEN {
                    full[..prefix.len()].copy_from_slice(prefix);
                    full[prefix.len()..prefix.len() + name_bytes.len()].copy_from_slice(name_bytes);
                    if let Ok(path) = core::str::from_utf8(&full[..prefix.len() + name_bytes.len()]) {
                        console::write_fmt(format_args!("autostart: starte {name}\n"));
                        run_script(path, shell);
                    }
                }
            }
        }
        i += 1;
    }
}

fn load_battery_rule_settings() {
    if !ensure_userinfo_dir() {
        return;
    }
    let mut buf = [0u8; 96];
    let len = match storage::read_file(BATTERY_RULES_PATH, &mut buf) {
        Ok(n) => n,
        Err(_) => return,
    };
    for raw_line in buf[..len].split(|b| *b == b'\n') {
        let line = trim_ascii(raw_line);
        if line.is_empty() { continue; }
        let Some((key, value)) = split_once_byte(line, b'=') else { continue; };
        let key = trim_ascii(key);
        let value = trim_ascii(value);
        match key {
            b"critical_shutdown" => crate::batteryhandle::set_critical_shutdown_enabled(parse_bool_ascii(value)),
            b"power_save_25" => crate::batteryhandle::set_power_save_threshold_enabled(parse_bool_ascii(value)),
            _ => {}
        }
    }
}

fn save_battery_rule_settings() -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let mut out = [0u8; 96];
    let mut pos = 0usize;
    push_setting_bool(&mut out, &mut pos, b"critical_shutdown", crate::batteryhandle::critical_shutdown_enabled());
    push_setting_bool(&mut out, &mut pos, b"power_save_25", crate::batteryhandle::power_save_threshold_enabled());
    storage::write_file(BATTERY_RULES_PATH, &out[..pos]).is_ok()
}

fn load_protect_settings() {
    // Best-effort: if disk is missing or corrupted we just keep defaults.
    if !ensure_system_dir() {
        return;
    }

    let mut buf = [0u8; 96];
    let len = match storage::read_file(protect::SETTINGS_PATH, &mut buf) {
        Ok(n) => n,
        Err(FsError::NotFound) => return,
        Err(_) => return,
    };

    for raw_line in buf[..len].split(|b| *b == b'\n') {
        let line = trim_ascii(raw_line);
        if line.is_empty() {
            continue;
        }

        let Some((key, value)) = split_once_byte(line, b'=') else {
            continue;
        };

        let key = trim_ascii(key);
        let value = trim_ascii(value);
        match key {
            b"cpu" => protect::set_cpu(parse_bool_ascii(value)),
            b"ram" => protect::set_ram(parse_bool_ascii(value)),
            _ => {}
        }
    }
}

fn save_protect_settings() -> bool {
    if !ensure_system_dir() {
        return false;
    }

    let mut out = [0u8; 64];
    let mut pos = 0usize;

    push_setting_bool(&mut out, &mut pos, b"cpu", protect::cpu_enabled());
    push_setting_bool(&mut out, &mut pos, b"ram", protect::ram_enabled());

    storage::write_file(protect::SETTINGS_PATH, &out[..pos]).is_ok()
}

fn push_setting_bool(out: &mut [u8], pos: &mut usize, key: &[u8], value: bool) {
    let val = if value { b"1" } else { b"0" };
    if *pos + key.len() + 1 + val.len() + 1 > out.len() {
        return;
    }

    out[*pos..*pos + key.len()].copy_from_slice(key);
    *pos += key.len();
    out[*pos] = b'=';
    *pos += 1;
    out[*pos..*pos + val.len()].copy_from_slice(val);
    *pos += val.len();
    out[*pos] = b'\n';
    *pos += 1;
}

fn print_protect_settings() {
    console::write_fmt(format_args!("protecthardware settings:\n"));
    console::write_fmt(format_args!("  cpu:     {}\n", if protect::cpu_enabled() { "ON" } else { "off" }));
    console::write_fmt(format_args!("  ram:     {}\n", if protect::ram_enabled() { "ON" } else { "off" }));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("Hinweis:\n"));
    console::write_fmt(format_args!("  CPU/RAM-Protect ist aktivierbar, aber ohne extra Loop/Depth/Storage-Limits.\n"));
    console::write_fmt(format_args!("  editor erlaubt:  {}\n", if protect::allow_editor() { "ja" } else { "nein" }));
    console::write_fmt(format_args!("  scripts erlaubt: {}\n", if protect::allow_scripts() { "ja" } else { "nein" }));
}

fn protecthardware_cmd(rest: &str) {
    let mut parts = rest.trim().split_whitespace();
    let target = parts.next().unwrap_or("").trim();
    let mode = parts.next().unwrap_or("").trim();

    if target == "settings" {
        print_protect_settings();
        return;
    }

    let (new_state, label) = match target {
        "cpu" => (apply_toggle_mode_bool(mode, protect::cpu_enabled(), protect::toggle_cpu, protect::set_cpu), "cpu"),
        "ram" => (apply_toggle_mode_bool(mode, protect::ram_enabled(), protect::toggle_ram, protect::set_ram), "ram"),
        _ => {
            protecthardware_usage();
            return;
        }
    };

    let saved = save_protect_settings();
    console::write_fmt(format_args!(
        "protecthardware: {label} ist jetzt {}{}.\n",
        if new_state { "ON" } else { "off" },
        if saved { "" } else { " (konnte nicht gespeichert werden)" }
    ));
}

fn protecthardware_usage() {
    console::write_fmt(format_args!("Nutzung: protecthardware <ram|cpu> [on|off|toggle]\n"));
    console::write_fmt(format_args!("        protecthardware settings\n"));
}

fn apply_toggle_mode_bool(
    mode: &str,
    current: bool,
    toggle: fn() -> bool,
    set: fn(bool),
) -> bool {
    match mode {
        "" | "toggle" => toggle(),
        "on" | "1" | "true" => {
            set(true);
            true
        }
        "off" | "0" | "false" => {
            set(false);
            false
        }
        _ => {
            // Unknown mode: keep current.
            current
        }
    }
}

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let Some(b) = s.first().copied() {
        if b == b' ' || b == b'\r' || b == b'\t' {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(b) = s.last().copied() {
        if b == b' ' || b == b'\r' || b == b'\t' {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn split_once_byte(input: &[u8], delim: u8) -> Option<(&[u8], &[u8])> {
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == delim {
            return Some((&input[..i], &input[i + 1..]));
        }
        i += 1;
    }
    None
}

fn parse_bool_ascii(v: &[u8]) -> bool {
    match v {
        b"1" | b"true" | b"on" | b"yes" => true,
        _ => false,
    }
}

fn hex_nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn entry_name(raw: &[u8; PATH_LEN]) -> &str {
    let mut end = 0usize;
    while end < raw.len() && raw[end] != 0 {
        end += 1;
    }
    core::str::from_utf8(&raw[..end]).unwrap_or("invalid")
}
