fn finish_first_setup(shell: &mut Shell) {
    let _=save_start_mode_shell_only(false);
    let _=storage::write_file(INTRO_MARKER_PATH,b"done\n");
    shell.auth_state=AuthState::Ready;shell.login_field_active=false;
    run_autostart_scripts(shell);enter_desktop_mode(shell);
}

fn handle_auth_input(shell: &mut Shell, input: &str) -> bool {
    if matches!(shell.auth_state, AuthState::LoginResetConfirm | AuthState::LoginResetCode |
                AuthState::LoginResetNewPassword | AuthState::LoginResetConfirmPassword)
        && (input.eq_ignore_ascii_case("abbrechen") || input.eq_ignore_ascii_case("cancel")) {
        shell.auth_state=AuthState::LoginPrompt;
        return true;
    }
    match shell.auth_state {
        AuthState::SetupChooseLanguage => {
            let lang = input.trim();
            if lang.eq_ignore_ascii_case("DE") {
                select_ui_language(shell, 0);
                shell.auth_state = AuthState::SetupAskPassword;
                console::write_fmt(format_args!("{}\n", tr("Setup: Sprache = Deutsch.", "Setup: language = German.")));
                setup_line("Setup: Passwort eingeben.", "Setup: Enter password.");
            } else if lang.eq_ignore_ascii_case("TS") {
                select_ui_language(shell, 2);
                shell.auth_state = AuthState::SetupAskPassword;
                setup_line("Setup: Passwort eingeben.", "Setup: Enter password.");
            } else if lang.eq_ignore_ascii_case("US") {
                select_ui_language(shell, 1);
                shell.auth_state = AuthState::SetupAskPassword;
                console::write_fmt(format_args!("Setup: Language = English.\n"));
                console::write_fmt(format_args!("Setup: Enter password.\n"));
            } else {
                console::write_fmt(format_args!("{}\n", tr("Setup: Bitte DE, US oder TS eingeben.", "Setup: Please enter DE, US or TS.")));
            }
            true
        }
        AuthState::SetupAskPassword => {
            let pw = input.trim();
            if pw.is_empty() {
                console::write_fmt(format_args!("{}\n", tr("Setup: Passwort darf nicht leer sein.", "Setup: Password cannot be empty.")));
                return true;
            }
            if pw.len() > AUTH_MAX_LEN {
                console::write_fmt(format_args!("{} {}.\n", tr("Setup: Passwort zu lang, max", "Setup: Password too long, max"), AUTH_MAX_LEN));
                return true;
            }
            shell.setup_first_password.fill(0);
            shell.setup_first_password[..pw.len()].copy_from_slice(pw.as_bytes());
            shell.setup_first_password_len = pw.len();
            shell.auth_state = AuthState::SetupConfirmPassword;
            setup_line("Setup: Passwort erneut eingeben.", "Setup: Enter password again.");
            true
        }
        AuthState::SetupConfirmPassword => {
            let pw = input.trim();
            let first = core::str::from_utf8(&shell.setup_first_password[..shell.setup_first_password_len])
                .unwrap_or("");
            if pw != first {
                console::write_fmt(format_args!("{}\n", tr("Setup: Passwoerter stimmen nicht ueberein.", "Setup: Passwords do not match.")));
                shell.setup_first_password.fill(0);
                shell.setup_first_password_len = 0;
                shell.auth_state = AuthState::SetupAskPassword;
                setup_line("Setup: Neues Passwort eingeben.", "Setup: Enter a new password.");
                return true;
            }
            if save_auth_password(pw) {
                shell.auth_password.fill(0);
                let mut encoded = [0u8; crate::hsh::ENCODED_LEN];
                crate::hsh::encode(pw, &mut encoded);
                shell.auth_password[..crate::hsh::ENCODED_LEN].copy_from_slice(&encoded);
                shell.auth_password_len = crate::hsh::ENCODED_LEN;
                shell.auth_state = AuthState::SetupAskBackupCode;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("Setup: Backup-Resetcode festlegen.", "Setup: Set backup reset code.")
                ));
            } else {
                setup_line("Setup: Passwort konnte nicht gespeichert werden.", "Setup: Password could not be saved.");
            }
            true
        }
        AuthState::SetupAskBackupCode => {
            let code = input.trim();
            if code.is_empty() {
                setup_line("Setup: Backup-Code darf nicht leer sein.", "Setup: Backup code cannot be empty.");
                return true;
            }
            if code.len() > AUTH_MAX_LEN {
                setup_line("Setup: Backup-Code zu lang.", "Setup: Backup code too long.");
                return true;
            }
            if save_backup_reset_code(code) {
                shell.auth_state = AuthState::SetupAppearance;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("Setup: Font wählen (terminal|classic|bold|extrabold|sans|pixel|binary).", "Setup: Choose font (terminal|classic|bold|extrabold|sans|pixel|binary).")
                ));
            } else {
                setup_line("Setup: Backup-Code konnte nicht gespeichert werden.", "Setup: Backup code could not be saved.");
            }
            true
        }
        AuthState::SetupAppearance => {
            setup_advance(shell);
            true
        }
        AuthState::SetupChooseInstallDir => {
            let arg = input.trim();
            if arg.is_empty() || arg.eq_ignore_ascii_case("list") || arg.eq_ignore_ascii_case("select") {
                install_drive_cmd("list");
                console::write_fmt(format_args!("{}\n", tr("Setup: Bitte verfuegbares Laufwerk eingeben, z.B. C, D, 0 oder 1.", "Setup: Please enter an available drive, e.g. C, D, 0 or 1.")));
                return true;
            }
            let idx = match storage::drive_index_from_token(arg) {
                Some(v) => v,
                None => {
                    setup_line("Setup: Bitte Laufwerksbuchstabe oder Nummer eingeben, z.B. C, D, 0 oder 1.", "Setup: Please enter a drive letter or number, e.g. C, D, 0 or 1.");
                    install_drive_cmd("list");
                    return true;
                }
            };
            match storage::select_install_drive(idx) {
                Ok(()) => {
                    match storage::init() {
                        Ok(()) => {
                            console::write_fmt(format_args!("{} {}\n", tr("Install-Laufwerk gesetzt:", "Install drive set:"), storage::active_drive_name()));
                            if crate::setup::installer_main_disk_image_ready() {
                                console::write_fmt(format_args!("{}\n", crate::setup::installer_image_already_on_main_disk_message()));
                            } else {
                                console::write_fmt(format_args!("Image copy is optional now and is only attempted at boot before setup. Setup continues on the currently visible drive/stick.\n"));
                            }
                            shell.auth_state = AuthState::SetupChooseStartMode;
                            console::write_fmt(format_args!(
                                "{}\n",
                                tr(
                                    "Setup: Standard-Startmodus wählen (desktop|shellonly).",
                                    "Setup: Choose default start mode (desktop|shellonly)."
                                )
                            ));
                            console::write_fmt(format_args!(
                                "{}\n",
                                tr(
                                    "Setup-Hinweis: Desktop Mode ist extrem empfohlen, besonders für GUI-XC und Spiele.",
                                    "Setup note: Desktop mode is strongly recommended, especially for GUI-XC and games."
                                )
                            ));
                        }
                        Err(err) => fs_error(err),
                    }
                }
                Err(FsError::NoDisk) => {
                    setup_line("Dieses Laufwerk ist nicht verfügbar.", "This drive is not available.");
                    install_drive_cmd("list");
                }
                Err(err) => fs_error(err),
            }
            true
        }
        AuthState::SetupUefiFileInstallConfirm => {
            if input.trim() == "INSTALL UEFI" {
                // Requires explicit exact consent: file-copy USB boot does not
                // imply permission to overwrite the AHCI SSD.
                let already_installed = crate::setup::installer_main_disk_image_ready();
                match crate::uefi_file_installer::install_to_ahci() {
                    Ok(()) => {
                        let result = storage::uefi_file_installer_prepare_kosmfs(already_installed);
                        match result {
                            Ok(()) => match crate::uefi_file_installer::finalize_installed_marker() {
                                Ok(()) => {
                                    console::write_fmt(format_args!("UEFI SSD files checked and installed: KOSHD82! / KOSHD82.TAG. Reboot with UEFI SSD entry.\n"));
                                    if already_installed {
                                        shell.auth_state=AuthState::SetupKosmfsEraseChoice;
                                        console::write_fmt(format_args!("Optional KosmFS ERASE: type EXACTLY ERASE KOSMFS, or Enter to keep files.\n"));
                                    } else {
                                        shell.auth_state=AuthState::SetupRemoveUsbBeforeReboot;
                                        console::write_fmt(format_args!("Remove USB stick, then Enter to reboot from SSD.\n"));
                                    }
                                }
                                Err(err) => {
                                    fs_error(err);
                                    console::write_fmt(format_args!("SSD marker finalization failed; installation NOT confirmed.\n"));
                                    shell.auth_state=AuthState::SetupCopyFailChoice;
                                }
                            },
                            Err(err) => {
                                fs_error(err);
                                console::write_fmt(format_args!("KosmFS setup failed; SSD not marked installed.\n"));
                                shell.auth_state=AuthState::SetupCopyFailChoice;
                            }
                        }
                    }
                    Err(err) => {
                        fs_error(err);
                        console::write_fmt(format_args!("UEFI file IMAGECOPY failed, SSD install not confirmed.\n"));
                        shell.auth_state=AuthState::SetupCopyFailChoice;
                    }
                }
            } else if input.trim().eq_ignore_ascii_case("SKIP") || input.trim().eq_ignore_ascii_case("NEIN") {
                console::write_fmt(format_args!("UEFI file installer skipped.\n"));
                shell.auth_state=AuthState::SetupChooseLanguage;
                setup_line("Setup: Sprache waehlen: DE, US oder TS", "Setup: Choose language: DE, US or TS");
            } else {
                console::write_fmt(format_args!("Enter EXACTLY INSTALL UEFI to overwrite SSD boot area, or SKIP.\n"));
            }
            true
        }
        AuthState::SetupRemoveUsbBeforeReboot => {
            reboot();
        }
        AuthState::SetupCopyFailChoice => {
            let answer = input.trim();
            if answer.eq_ignore_ascii_case("yes") || answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("ja") || answer.eq_ignore_ascii_case("j") || answer.eq_ignore_ascii_case("stick") || answer.eq_ignore_ascii_case("continue") || answer.eq_ignore_ascii_case("weiter") {
                INSTALL_COPY_SKIP_STICK_MODE.store(true, Ordering::SeqCst);
                console::write_fmt(format_args!("Image copy skipped by user. Trying to create KosmFS on the main disk now.
"));
                match storage::prepare_main_disk_filesystem_with_progress() {
                    Ok(()) => console::write_fmt(format_args!("Setup continues on the main-disk filesystem without image copy.
")),
                    Err(err) => {
                        fs_error(err);
                        console::write_fmt(format_args!("No writable main disk was available. Setup does NOT create a fake RAM install; fix AHCI/USB storage first.
"));
                    }
                }
                shell.auth_state = AuthState::SetupChooseLanguage;
                setup_line("Setup: Sprache wählen: DE, US oder TS", "Setup: Choose language: DE, US or TS");
            } else if answer.eq_ignore_ascii_case("no") || answer.eq_ignore_ascii_case("n") || answer.eq_ignore_ascii_case("nein") || answer.eq_ignore_ascii_case("retry") || answer.eq_ignore_ascii_case("nochmal") {
                INSTALL_COPY_FAILS.store(0, Ordering::SeqCst);
                console::write_fmt(format_args!("Image copy retry enabled. Reboot or run install again after changing BIOS disk mode.
"));
                shell.auth_state = AuthState::SetupChooseLanguage;
                setup_line("Setup: Sprache wählen: DE, US oder TS", "Setup: Choose language: DE, US or TS");
            } else {
                console::write_fmt(format_args!("Image copy failed 3 times. Type yes/ja to abort copy and keep running from stick, or no/nein to retry later.
"));
            }
            true
        }
        AuthState::SetupChooseStartMode => {
            let mode = input.trim();
            if mode.eq_ignore_ascii_case("desktop") || mode.eq_ignore_ascii_case("desktopmode") {
                let _ = save_start_mode_shell_only(false);
                finish_first_setup(shell);
            } else if mode.eq_ignore_ascii_case("shell") || mode.eq_ignore_ascii_case("shellonly") || mode.eq_ignore_ascii_case("shell-only") {
                let _ = save_start_mode_shell_only(true);
                finish_first_setup(shell);
            } else {
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "Setup: Bitte desktop oder shellonly eingeben.",
                        "Setup: Please enter desktop or shellonly."
                    )
                ));
            }
            true
        }
        AuthState::SetupKosmfsEraseChoice => {
            let choice = input.trim();
            let erase = choice == "ERASE KOSMFS";
            if !erase && !choice.is_empty() && !choice.eq_ignore_ascii_case("no") && !choice.eq_ignore_ascii_case("nein") {
                console::write_fmt(format_args!("No erase performed: type EXACTLY ERASE KOSMFS or press Enter to preserve files.\n"));
                return true;
            }

            // From this point onward the user has made the destructive choice.
            // Show a live finalization spinner while KosmFS and SYSTEM/64 are
            // prepared; no long invisible 'Installation wird abgeschlossen' freeze.
            crate::setup_visual::start(2);
            let fs_result = if erase {
                storage::prepare_main_disk_filesystem_fresh_with_progress()
            } else {
                storage::prepare_main_disk_filesystem_with_progress()
            };
            if let Err(e)=fs_result {
                crate::setup_visual::stop();
                console::write_fmt(format_args!("KosmFS preparation failed: {:?}\n",e));
                shell.auth_state=AuthState::SetupCopyFailChoice;
                return true;
            }
            if erase {
                console::write_fmt(format_args!("KosmFS ERASE finished. Boot sectors were NOT overwritten.\n"));
            } else {
                console::write_fmt(format_args!("KosmFS preserved/prepared.\n"));
            }

            if !storage::is_v9_format().unwrap_or(false) {
                crate::setup_visual::stop();
                setup_line("KosmFS V9 erforderlich. Daten extern sichern; nur ERASE KOSMFS startet die Neuformatierung.", "KosmFS V9 required. Back up files externally; only ERASE KOSMFS starts reformatting.");
                return true;
            }
            crate::setup_visual::stage(2);
            match storage::finish_system64_install(){
                Ok(true)=>console::write_fmt(format_args!("SYSTEM/64 installed: ich.bin + hoch.elf + yo.shi verified.\n")),
                Ok(false)=>console::write_fmt(format_args!("SYSTEM/64 already matches this installation.\n")),
                Err(e)=>{
                    crate::setup_visual::stop();
                    console::write_fmt(format_args!("SYSTEM/64 install failed: {:?}. Keep USB for recovery and retry.\n",e));
                    shell.auth_state=AuthState::SetupCopyFailChoice;
                    return true;
                }
            }

            // Raw UEFI installs use the same finalization point.  BIOS installs
            // simply skip this marker conversion.
            if storage::uefi_main_marker_on_ahci() {
                let _=crate::uefi_file_installer::finalize_installed_marker();
            }
            crate::setup_visual::stage(3);
            crate::setup_visual::progress(1000,1000);
            crate::setup_visual::pulse();
            crate::setup_visual::stop();
            shell.auth_state=AuthState::SetupRemoveUsbBeforeReboot;
            console::write_fmt(format_args!("Installation complete. Remove USB, then press Enter to reboot from internal SSD.\n"));
            true
        }
        AuthState::LoginPrompt => {
            shell.login_field_active = true;
            let pw = input.trim();
            if pw.eq_ignore_ascii_case("pw vergessen") || pw.eq_ignore_ascii_case("forgot password") {
                shell.auth_state = AuthState::LoginResetConfirm;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "PW Reset: Wirklich zurücksetzen? (ja/nein)",
                        "PW Reset: Really reset? (yes/no)"
                    )
                ));
                return true;
            }
            if crate::hsh::verify(pw, &shell.auth_password[..shell.auth_password_len]) {
                crate::snddrv::play(crate::snddrv::Sound::LoginOk);
                shell.auth_state = AuthState::Ready;
                shell.login_field_active = false;
                console::clear_screen();
                show_kernel_banner_green();
                move_cursor_below_banner();
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("Login erfolgreich.", "Login successful.")
                ));
                show_first_setup_intro_gate(shell);
            } else {
                crate::snddrv::play(crate::snddrv::Sound::LoginBad);
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("Login fehlgeschlagen.", "Login failed.")
                ));
            }
            true
        }
        AuthState::LoginResetConfirm => {
            let answer = input.trim();
            if answer.eq_ignore_ascii_case("ja") || answer.eq_ignore_ascii_case("yes") {
                shell.auth_state = AuthState::LoginResetCode;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "PW Reset: Backup-Resetcode eingeben:",
                        "PW Reset: Enter backup reset code:"
                    )
                ));
            } else {
                shell.auth_state = AuthState::LoginPrompt;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("PW Reset abgebrochen.", "PW Reset canceled.")
                ));
            }
            true
        }
        AuthState::LoginResetCode => {
            let code = input.trim();
            if verify_backup_reset_code(code) {
                shell.auth_state = AuthState::LoginResetNewPassword;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("PW Reset: Neues Passwort eingeben.", "PW Reset: Enter new password.")
                ));
            } else {
                shell.auth_state = AuthState::LoginPrompt;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("PW Reset: Code falsch.", "PW Reset: Wrong code.")
                ));
            }
            true
        }
        AuthState::LoginResetNewPassword => {
            let pw = input.trim();
            if pw.is_empty() {
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "PW Reset: Passwort darf nicht leer sein.",
                        "PW Reset: Password must not be empty."
                    )
                ));
                return true;
            }
            if pw.len() > AUTH_MAX_LEN {
                if LANG_US.load(Ordering::SeqCst) {
                    console::write_fmt(format_args!("PW Reset: Password too long (max {}).\n", AUTH_MAX_LEN));
                } else {
                    console::write_fmt(format_args!("PW Reset: Passwort zu lang (max {}).\n", AUTH_MAX_LEN));
                }
                return true;
            }
            shell.setup_first_password.fill(0);
            shell.setup_first_password[..pw.len()].copy_from_slice(pw.as_bytes());
            shell.setup_first_password_len = pw.len();
            shell.auth_state = AuthState::LoginResetConfirmPassword;
            console::write_fmt(format_args!(
                "{}\n",
                tr("PW Reset: Passwort erneut eingeben.", "PW Reset: Enter password again.")
            ));
            true
        }
        AuthState::LoginResetConfirmPassword => {
            let pw = input.trim();
            let first = core::str::from_utf8(&shell.setup_first_password[..shell.setup_first_password_len])
                .unwrap_or("");
            if pw != first {
                shell.auth_state = AuthState::LoginResetNewPassword;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "PW Reset: passt nicht. Neues Passwort nochmal:",
                        "PW Reset: does not match. Enter new password again:"
                    )
                ));
                return true;
            }
            if save_auth_password(pw) {
                shell.auth_password.fill(0);
                let mut encoded = [0u8; crate::hsh::ENCODED_LEN];
                crate::hsh::encode(pw, &mut encoded);
                shell.auth_password[..crate::hsh::ENCODED_LEN].copy_from_slice(&encoded);
                shell.auth_password_len = crate::hsh::ENCODED_LEN;
                shell.auth_state = AuthState::LoginPrompt;
                console::write_fmt(format_args!(
                    "{}\n",
                    tr(
                        "PW Reset: gespeichert. Bitte neu einloggen.",
                        "PW Reset: saved. Please log in again."
                    )
                ));
            } else {
                console::write_fmt(format_args!(
                    "{}\n",
                    tr("PW Reset: Speichern fehlgeschlagen.", "PW Reset: save failed.")
                ));
            }
            true
        }
        AuthState::IntroContinue => {
            finish_intro_continue(shell);
            true
        }
        AuthState::Ready => false,
    }
}

// The login card is pixel-based; the shell/setup terminal still uses text cells.
fn modern_login_card() -> (usize,usize,usize,usize) {
    let (sw,sh)=console::pixel_dimensions().unwrap_or((640,480));
    let w=sw.saturating_sub(20).min(460);
    let h=sh.saturating_sub(20).min(320);
    ((sw.saturating_sub(w))/2,(sh.saturating_sub(h))/2,w,h)
}
fn modern_login_input() -> (usize,usize,usize,usize) {
    let (x,y,w,_)=modern_login_card();
    (x+32,y+168,w.saturating_sub(64),44)
}
fn modern_login_submit() -> (usize,usize,usize,usize){
    let (x,y,w,_)=modern_login_card();
    (x+32,y+255,w.saturating_sub(64),36)
}
fn login_field_layout() -> (usize,usize,usize) {
    if console::pixel_dimensions().is_some(){
        let (x,y,w,_)=modern_login_input();
        let (cols,rows)=console::dimensions().unwrap_or((80,25));
        let row=(y/16).min(rows.saturating_sub(1));
        let col=((x+12)/8).min(cols.saturating_sub(1));
        return (row,col,(col+AUTH_MAX_LEN+1).min(cols.saturating_sub(1)).min((x+w)/8));
    }
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let box_w = 42usize.min(cols.saturating_sub(2));
    let box_h = 11usize.min(rows.saturating_sub(2));
    let left = (cols.saturating_sub(box_w)) / 2;
    let top = (rows.saturating_sub(box_h)) / 2;
    let field_row = (top + 7).min(rows.saturating_sub(1));
    let field_col = (left + 3).min(cols.saturating_sub(1));
    let desired_width = AUTH_MAX_LEN + 4;
    let max_end = (left + box_w.saturating_sub(4)).min(cols.saturating_sub(1));
    let field_end = (field_col + desired_width).min(max_end);
    (field_row, field_col, field_end)
}

// Shared light/dark login colors; input redraws MUST use these same values.
#[derive(Clone, Copy)]
struct LoginColors {
    background:[u8;3], halo:[u8;3], card:[u8;3], border:[u8;3],
    text:[u8;3], secondary:[u8;3], input:[u8;3], input_border:[u8;3],
    link:[u8;3], dot:[u8;3], caret:[u8;3], button:[u8;3], button_border:[u8;3],
    button_text:[u8;3], hint:[u8;3],
}
fn login_colors() -> LoginColors {
    if crate::fluent::DARK.load(Ordering::Relaxed) {
        LoginColors {background:[10,16,30],halo:[16,27,49],card:[29,39,59],border:[75,94,126],
            text:[242,247,255],secondary:[176,195,222],input:[18,27,44],input_border:[101,157,227],
            link:[136,189,255],dot:[225,239,255],caret:[138,196,255],button:[64,133,219],
            button_border:[106,177,255],button_text:[255,255,255],hint:[152,171,201]}
    } else {
        LoginColors {background:[241,246,254],halo:[222,231,244],card:[255,255,255],border:[194,208,229],
            text:[30,44,68],secondary:[83,103,134],input:[255,255,255],input_border:[85,141,222],
            link:[29,100,198],dot:[40,57,82],caret:[27,106,212],button:[49,113,211],
            button_border:[33,91,186],button_text:[255,255,255],hint:[95,109,133]}
    }
}
fn login_draw_text(x:usize,y:usize,text:&str,color:[u8;3]) {
    console::gfx_draw_proportional_text_rgb(x,y,text,color[0],color[1],color[2]);
}
// One consistent password + reset presentation. Password reset never switches
// back to the old text box while the graphical login card is visible.
fn draw_modern_auth(state: AuthState) {
    let colors=login_colors();
    let (sw,sh)=console::pixel_dimensions().unwrap_or((640,480));
    let (x,y,w,h)=modern_login_card();
    let buffered=console::desktop_backbuffer_begin_full();
    console::begin_bulk_draw();
    console::gfx_fill_rect_rgb(0,0,sw,sh,colors.background[0],colors.background[1],colors.background[2]);
    console::gfx_round_rect_rgb(x.saturating_sub(5),y.saturating_sub(5),w+10,h+10,22,colors.halo,None);
    console::gfx_round_rect_rgb(x,y,w,h,18,colors.card,Some(colors.border));
    crate::fluent::logo(crate::fluent_layout::Rect::new(x+w/2-28,y+14,56,56));
    let heading="KosmOS";
    let hw=console::gfx_proportional_text_width(heading);
    login_draw_text(x+w.saturating_sub(hw)/2,y+79,heading,colors.text);
    let (subtitle, label, help):(&str,&str,&str)=match state {
        AuthState::LoginPrompt=>(tr("Willkommen zurueck", "Welcome back"),tr("Passwort", "Password"),tr("Enter zum Anmelden", "Press Enter to sign in")),
        AuthState::LoginResetConfirm=>(tr("Passwort zuruecksetzen", "Reset password"),tr("Zuruecksetzen? ja / nein", "Reset? yes / no"),tr("ja bestaetigt, nein bricht ab", "yes confirms, no cancels")),
        AuthState::LoginResetCode=>(tr("Identitaet pruefen", "Verify identity"),tr("Backup-Resetcode", "Backup reset code"),tr("Gespeicherten Backup-Code eingeben", "Enter your saved backup code")),
        AuthState::LoginResetNewPassword=>(tr("Neues Passwort", "New password"),tr("Neues Passwort", "New password"),tr("Maximal 12 Zeichen", "Maximum 12 characters")),
        AuthState::LoginResetConfirmPassword=>(tr("Passwort bestaetigen", "Confirm password"),tr("Passwort erneut", "Repeat password"),tr("Zur Kontrolle erneut eingeben", "Repeat to confirm")),
        _=>("KosmOS", "", ""),
    };
    let tw=console::gfx_proportional_text_width(subtitle);
    login_draw_text(x+w.saturating_sub(tw)/2,y+110,subtitle,colors.secondary);
    login_draw_text(x+34,y+144,label,colors.text);
    let (fx,fy,fw,fh)=modern_login_input();
    console::gfx_round_rect_rgb(fx,fy,fw,fh,9,colors.input,Some(colors.input_border));
    if state == AuthState::LoginPrompt {
        let (linkrow,linkstart,_) = forgot_button_layout();
        login_draw_text(linkstart*8,linkrow*16,tr("Passwort vergessen?", "Forgot password?"),colors.link);
    } else {
        login_draw_text(x+34,y+224,tr("Zurueck zur Anmeldung: nein / Abbrechen", "Back to sign-in: no / Cancel"),colors.link);
    }
    let (bx,by,bw,bh)=modern_login_submit();
    console::gfx_round_rect_rgb(bx,by,bw,bh,9,colors.button,Some(colors.button_border));
    let button=if state==AuthState::LoginPrompt {tr("Anmelden", "Sign in")}else{tr("Weiter", "Continue")};
    let textw=console::gfx_proportional_text_width(button);
    login_draw_text(bx+bw.saturating_sub(textw)/2,by+10,button,colors.button_text);
    let hintw=console::gfx_proportional_text_width(help);
    login_draw_text(x+w.saturating_sub(hintw)/2,y+h.saturating_sub(17),help,colors.hint);
    console::end_bulk_draw();
    if buffered {console::desktop_backbuffer_present();}
}

fn auth_uses_modern_card(state: AuthState) -> bool {
    matches!(state, AuthState::LoginPrompt|AuthState::LoginResetConfirm|AuthState::LoginResetCode|AuthState::LoginResetNewPassword|AuthState::LoginResetConfirmPassword)
}
fn draw_auth_ui(state: AuthState) {
    apply_terminal_font();
    if auth_uses_modern_card(state) && console::pixel_dimensions().is_some() {
        // Clear metadata only: the full offscreen scene is presented once.
        console::clear_text_layer();
        draw_modern_auth(state);
        return;
    }
    if auth_uses_modern_card(state) { console::clear_screen(); }
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let box_w = 52usize.min(cols.saturating_sub(2));
    let box_h = 11usize.min(rows.saturating_sub(2));
    let left = (cols.saturating_sub(box_w)) / 2;
    let top = (rows.saturating_sub(box_h)) / 2;
    let right = left + box_w - 1;
    let bottom = top + box_h - 1;

    console::begin_bulk_draw();
    let mut x = left;
    while x <= right {
        console::set_cell(x, top, Some('-'));
        console::set_cell(x, bottom, Some('-'));
        x += 1;
    }
    let mut y = top;
    while y <= bottom {
        console::set_cell(left, y, Some('|'));
        console::set_cell(right, y, Some('|'));
        y += 1;
    }
    console::set_cell(left, top, Some('+'));
    console::set_cell(right, top, Some('+'));
    console::set_cell(left, bottom, Some('+'));
    console::set_cell(right, bottom, Some('+'));
    console::end_bulk_draw();

    console::write_fmt(format_args!("\n"));
    draw_centered_line(2, "===KOSMOS SECURE===");
    console::write_fmt(format_args!("\n\n"));

    match state {
        AuthState::SetupChooseLanguage => {
            draw_centered_line(5, "Welcome to KosmOS Secure setup");
            draw_centered_line(6, "Please choose language");
            draw_centered_line(7, "DE = Deutsch, US = English, TS = Taushiro");
            draw_centered_line(9, tr("Eingabe: DE, US oder TS", "Input: DE, US or TS"));
        }
        AuthState::SetupAskPassword => {
            draw_centered_line(5, "KosmOS Secure first boot");
            draw_centered_line(6, "Please create your setup password now");
                draw_centered_line(9, "Type help for setup help");
            draw_centered_line(10, "Disk install warnings appear before destructive actions");
            draw_centered_line(11, "Press Enter after typing your password");
        }
        AuthState::SetupConfirmPassword => {
            draw_centered_line(6, tr("Setup: Passwort bestätigen", "Setup: Confirm password"));
            draw_centered_line(7, tr("Passwort erneut eingeben", "Enter password again"));
        }
        AuthState::SetupAskBackupCode => {
            draw_centered_line(6, tr("Setup: Backup-Resetcode festlegen", "Setup: Set backup reset code"));
            draw_centered_line(7, tr("Wird für PW vergessen benoetigt", "Used for password reset"));
            draw_centered_line(8, tr("Maximal 12 Zeichen", "Maximum 12 characters"));
        }
        AuthState::SetupAppearance => { draw_centered_line(5,tr("Darstellung wählen","Choose appearance")); }
        AuthState::SetupChooseInstallDir => {
            draw_centered_line(5, tr("Setup: Install-Laufwerk", "Setup: Install drive"));
            draw_centered_line(6, tr("Nur verfügbare KosmOS-Laufwerke sind erlaubt", "Only available KosmOS drives are allowed"));
            draw_centered_line(7, tr("Tippe: list oder Laufwerksnummer", "Type: list or drive number"));
            draw_centered_line(8, tr("Beispiele: 0 oder 1", "Examples: 0 or 1"));
        }
        AuthState::LoginPrompt => {
            draw_centered_line(5, "LOGIN");
            draw_centered_line(6, tr("Passwort eingeben", "Enter password"));
            draw_centered_line(7, tr("Maximal 12 Zeichen", "Maximum 12 characters"));
            draw_centered_line(8, tr("PW vergessen? Klick hier", "Forgot password? Click here"));
            let (field_row, field_col, field_end) = login_field_layout();
            console::begin_bulk_draw();
            let mut c = field_col;
            while c <= field_end {
                console::set_cell(c, field_row, Some('_'));
                c += 1;
            }
            console::end_bulk_draw();
        }
        AuthState::LoginResetConfirm => {
            draw_centered_line(5, tr("PASSWORT RESET", "PASSWORD RESET"));
            draw_centered_line(6, tr("Wirklich zurücksetzen", "Really reset"));
            draw_centered_line(7, tr("Backup-Resetcode wird abgefragt", "Backup reset code will be requested"));
            draw_centered_line(8, tr("Antwort: ja / nein", "Answer: yes / no"));
        }
        AuthState::LoginResetCode => {
            draw_centered_line(5, tr("PASSWORT RESET", "PASSWORD RESET"));
            draw_centered_line(6, tr("Backup-Resetcode eingeben", "Enter backup reset code"));
        }
        AuthState::LoginResetNewPassword => {
            draw_centered_line(5, tr("PASSWORT RESET", "PASSWORD RESET"));
            draw_centered_line(6, tr("Neues Passwort eingeben", "Enter new password"));
            draw_centered_line(7, tr("Maximal 12 Zeichen", "Maximum 12 characters"));
        }
        AuthState::LoginResetConfirmPassword => {
            draw_centered_line(5, tr("PASSWORT RESET", "PASSWORD RESET"));
            draw_centered_line(6, tr("Neues Passwort bestätigen", "Confirm new password"));
        }
        AuthState::SetupRemoveUsbBeforeReboot => {
            draw_centered_line(10, tr("USB-Stick jetzt entfernen.", "Remove the USB stick now."));
            draw_centered_line(11, tr("Enter drücken zum Neustart.", "Press Enter to reboot."));
        }
        AuthState::SetupKosmfsEraseChoice => {
            draw_centered_line(5, "KosmFS ERASE - optional, irreversible");
            draw_centered_line(6, "ERASE KOSMFS or press Enter to keep data");
        }
        AuthState::SetupUefiFileInstallConfirm => {
            draw_centered_line(5, "UEFI file IMAGECOPY - AHCI SSD boot area will be overwritten");
            draw_centered_line(6, "INSTALL UEFI = install, SKIP = no SSD writes");
        }
        AuthState::SetupCopyFailChoice => {
            draw_centered_line(5, tr("Image-Kopie fehlgeschlagen", "Image copy failed"));
            draw_centered_line(6, tr("Nach 3 Versuchen: weiter ohne Image-Kopie möglich", "After 3 attempts: continue without image copy is possible"));
            draw_centered_line(7, tr("ja = KosmFS auf Main-Disk versuchen", "yes = try KosmFS on main disk"));
            draw_centered_line(8, tr("nein = später nach BIOS-Änderung erneut versuchen", "no = retry later after BIOS change"));
        }
        AuthState::SetupChooseStartMode => {}
        AuthState::IntroContinue => {}
        AuthState::Ready => {}
    }
}

fn forgot_button_layout() -> (usize, usize, usize) {
    if console::pixel_dimensions().is_some() {
        let (x,y,w,_)=modern_login_card();
        let text=tr("Passwort vergessen?", "Forgot password?");
        let row=(y+228)/16;
        let start=(x+32)/8;
        let end=(x+w.saturating_sub(32))/8;
        let _=text;
        return (row,start,end);
    }
    let text = tr("PW vergessen? Klick hier", "Forgot password? Click here");
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let row = 8usize.min(rows.saturating_sub(1));
    let width = text.chars().count();
    let start = cols.saturating_sub(width) / 2;
    let end = start.saturating_add(width.saturating_sub(1));
    (row, start, end)
}

fn draw_centered_line(row: usize, text: &str) {
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    if row >= rows { return; }
    let mut clear_col = 0usize;
    while clear_col < cols {
        console::set_cell(clear_col, row, Some(' '));
        clear_col += 1;
    }
    let mut text_len = 0usize;
    for ch in text.chars() {
        let mut tmp = [0u8; 4];
        text_len += desktop_normalized_ascii(ch, &mut tmp).len();
    }
    let start_col = cols.saturating_sub(text_len) / 2;
    let _ = draw_text_limited(start_col, row, cols.saturating_sub(1), text);
}


fn draw_text_insertion_cursor(col: usize, row: usize) {
    // Draw the caret as a framebuffer overlay between cells instead of writing '|'
    // into the text layer. That keeps the character under/after the cursor intact
    // and lets a normal row redraw erase the old caret cleanly.
    if console::pixel_dimensions().is_some() {
        let x = col.saturating_mul(8);
        let y = row.saturating_mul(16).saturating_add(2);
        console::gfx_fill_rect_rgb(x, y, 2, 13, 0, 96, 210);
    }
}

fn hash_cmd(text: &str) {
    let value = crate::hsh::grid_4x16_hash(text);
    console::write_fmt(format_args!("HSH1:{:08X}\n", value));
}

fn write_hashed_secret(path: &str, text: &str) -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let mut encoded = [0u8; crate::hsh::ENCODED_LEN];
    crate::hsh::encode(text, &mut encoded);
    storage::write_file(path, &encoded).is_ok()
}

fn save_auth_password(pw: &str) -> bool {
    write_hashed_secret(AUTH_PATH, pw)
}

fn save_backup_reset_code(code: &str) -> bool {
    write_hashed_secret(BACKUP_RESET_CODE_PATH, code)
}

fn load_auth_password(out: &mut [u8; crate::hsh::ENCODED_LEN]) -> Option<usize> {
    if !ensure_userinfo_dir() {
        return None;
    }
    let mut raw = [0u8; 64];
    let len = storage::read_file(AUTH_PATH, &mut raw).ok()?;
    if len == 0 {
        return None;
    }
    if crate::hsh::is_encoded(&raw[..len]) {
        out.fill(0);
        out[..len].copy_from_slice(&raw[..len]);
        return Some(len);
    }

    // Convert passwords stored using the older plaintext format.
    // Hash it immediately and replace the on-disk value before login continues.
    let old = core::str::from_utf8(&raw[..len]).ok()?.trim();
    if old.is_empty() { return None; }
    let mut encoded = [0u8; crate::hsh::ENCODED_LEN];
    crate::hsh::encode(old, &mut encoded);
    if storage::write_file(AUTH_PATH, &encoded).is_err() { return None; }
    out.fill(0);
    out[..crate::hsh::ENCODED_LEN].copy_from_slice(&encoded);
    Some(crate::hsh::ENCODED_LEN)
}

fn save_selected_font(style: &str) -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    storage::write_file(USER_FONT_PATH, style.as_bytes()).is_ok()
}

fn save_selected_language(us: bool) -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let value = if LANG_TS.load(Ordering::SeqCst) { "TS" } else if us { "US" } else { "DE" };
    if storage::write_file(USER_LANG_PATH, value.as_bytes()).is_err() { return false; }
    let mut check = [0u8; 8];
    matches!(storage::read_file(USER_LANG_PATH, &mut check), Ok(n) if &check[..n] == value.as_bytes())
}

fn load_selected_language() -> Option<bool> {
    if !ensure_userinfo_dir() {
        return None;
    }
    let mut buf = [0u8; 8];
    let len = storage::read_file(USER_LANG_PATH, &mut buf).ok()?;
    if len == 0 {
        return None;
    }
    let raw = core::str::from_utf8(&buf[..len]).ok()?.trim();
    if raw.eq_ignore_ascii_case("TS") {
        LANG_TS.store(true, Ordering::SeqCst);
        Some(false)
    } else if raw.eq_ignore_ascii_case("US") {
        LANG_TS.store(false, Ordering::SeqCst);
        Some(true)
    } else if raw.eq_ignore_ascii_case("DE") {
        LANG_TS.store(false, Ordering::SeqCst);
        Some(false)
    } else {
        None
    }
}

fn load_and_apply_saved_font() -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let mut buf = [0u8; 32];
    let Ok(len) = storage::read_file(USER_FONT_PATH, &mut buf) else {
        return false;
    };
    if len == 0 {
        return false;
    }
    let style = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
    if style.is_empty() {
        return false;
    }
    let effective = if style == "sans" || style == "mono" { "terminal" } else { style };
    console::set_font_style(effective)
}

fn perms_cmd(mode: &str, shell: &mut Shell) {
    match mode.trim() {
        "nom" => {
            shell.perms_inf = false;
            shell.perms_inf_confirm_pending = false;
            shell.enduserprofile_confirm_stage = 0;
            console::write_fmt(format_args!("perms: nom aktiv (SYSTEM schreibgeschützt)\n"));
        }
        "inf" => {
            shell.perms_inf_confirm_pending = true;
            console::write_fmt(format_args!(
                "perms: WARNUNG! /SYSTEM wird bearbeitbar. Mit 'perms inf yes' bestätigen.\n"
            ));
        }
        "inf yes" => {
            if !shell.perms_inf_confirm_pending {
                console::write_fmt(format_args!("perms: erst 'perms inf' eingeben.\n"));
                return;
            }
            shell.perms_inf = true;
            shell.perms_inf_confirm_pending = false;
            shell.enduserprofile_confirm_stage = 0;
            console::write_fmt(format_args!("perms: inf aktiv (SYSTEM bearbeitbar)\n"));
        }
        _ => {
            shell.perms_inf_confirm_pending = false;
            console::write_fmt(format_args!("{}\n", tr("Nutzung: perms <nom|inf|inf yes>", "Usage: perms <nom|inf|inf yes>")));
        }
    }
}

fn enduserprofile_cmd(raw: &str, shell: &mut Shell) {
    if !shell.perms_inf {
        shell.enduserprofile_confirm_stage = 0;
        console::write_fmt(format_args!(
            "enduserprofile: nur mit perms inf erlaubt.\n"
        ));
        return;
    }

    let arg = raw.trim();
    if arg.is_empty() {
        shell.enduserprofile_confirm_stage = 1;
        console::write_fmt(format_args!(
            "WARNUNG: enduserprofile löscht Profil + Datenträger.\n"
        ));
        console::write_fmt(format_args!(
            "Bestätigung 1/3: tippe 'enduserprofile yes'\n"
        ));
        return;
    }

    if !arg.eq_ignore_ascii_case("yes") {
        shell.enduserprofile_confirm_stage = 0;
        console::write_fmt(format_args!(
            "enduserprofile: abgebrochen (nur 'yes' gültig).\n"
        ));
        return;
    }

    if shell.enduserprofile_confirm_stage == 0 {
        shell.enduserprofile_confirm_stage = 1;
        console::write_fmt(format_args!(
            "Bestätigung 1/3: tippe erneut 'enduserprofile yes'\n"
        ));
        return;
    }

    shell.enduserprofile_confirm_stage = shell.enduserprofile_confirm_stage.saturating_add(1);
    if shell.enduserprofile_confirm_stage < 4 {
        console::write_fmt(format_args!(
            "Bestätigung {}/3 akzeptiert. Nochmal 'enduserprofile yes'.\n",
            shell.enduserprofile_confirm_stage - 1
        ));
        return;
    }

    shell.enduserprofile_confirm_stage = 0;
    match wipe_all_storage_content() {
        Ok(()) => {
            console::write_fmt(format_args!("enduserprofile: Profil und Datenträger wurden gelöscht.\n"));
            shell.perms_inf = false;
            shell.perms_inf_confirm_pending = false;
            shell.auth_password.fill(0);
            shell.auth_password_len = 0;
            shell.setup_first_password.fill(0);
            shell.setup_first_password_len = 0;
            init_system_files_minimal(shell);
            console::write_fmt(format_args!(
                "enduserprofile: Setup wird neu gestartet.\n"
            ));
        }
        Err(err) => {
            console::write_fmt(format_args!("enduserprofile: Fehler beim Löschen.\n"));
            fs_error(err);
        }
    }
}

fn wipe_all_storage_content() -> Result<(), FsError> {
    if !ensure_fs_ready() {
        return Err(FsError::Io);
    }

    let mut guard = 0usize;
    loop {
        if guard > 128 {
            return Err(FsError::Io);
        }
        guard += 1;

        let mut entries = [NodeMeta {
            name: [0; PATH_LEN],
            len: 0,
            is_dir: false,
        }; 16];
        let count = storage::list_dir("/", &mut entries)?;
        if count == 0 {
            break;
        }

        let mut i = 0usize;
        while i < count {
            let name = entry_name(&entries[i].name);
            if name.is_empty() {
                i += 1;
                continue;
            }
            let mut path_buf = [0u8; PATH_LEN];
            let path = join_path("/", name, &mut path_buf)?;
            if entries[i].is_dir {
                storage::delete_dir_recursive(path)?;
            } else {
                storage::delete_file(path)?;
            }
            i += 1;
        }
    }
    Ok(())
}

fn check_component_cmd(raw: &str) {
    let target = raw.trim();
    match target {
        "cpu" => {
            console::write_fmt(format_args!("ch cpu: OK (CPU reagiert).\n"));
        }
        "ramdisk" | "storage" => match storage::init() {
            Ok(()) => {
                let mut probe = [NodeMeta {
                    name: [0; PATH_LEN],
                    len: 0,
                    is_dir: false,
                }; 1];
                match storage::list_dir("/", &mut probe) {
                    Ok(_) => {
                        if target.eq_ignore_ascii_case("ramdisk") {
                            console::set_text_background_color_no_redraw(0x0A, 0x00);
                            console::write_fmt(format_args!("ch {target}: OK (zugreifbar).\n"));
                            console::set_text_background_color_no_redraw(0x0F, 0x00);
                        } else {
                            console::write_fmt(format_args!("ch {target}: OK (zugreifbar).\n"));
                        }
                    }
                    Err(err) => {
                        console::set_text_background_color_no_redraw(0x0C, 0x00);
                        console::write_fmt(format_args!("ch {target}: FEHLER (kein Zugriff).\n"));
                        console::set_text_background_color_no_redraw(0x0F, 0x00);
                        fs_error(err);
                    }
                }
            }
            Err(err) => {
                console::set_text_background_color_no_redraw(0x0C, 0x00);
                console::write_fmt(format_args!("ch {target}: FEHLER (nicht gefunden).\n"));
                console::set_text_background_color_no_redraw(0x0F, 0x00);
                fs_error(err);
            }
        },
        _ => {
            console::write_fmt(format_args!(
                "{}\n",
                tr("Nutzung: ch <ramdisk|cpu|storage>", "Usage: ch <ramdisk|cpu|storage>")
            ));
        }
    }
}

fn is_system_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 7 {
        return false;
    }
    if !bytes[0..7].eq_ignore_ascii_case(b"/SYSTEM") {
        return false;
    }
    bytes.len() == 7 || bytes[7] == b'/'
}

fn is_read_protected_system_file(path: &str) -> bool {
    path.eq_ignore_ascii_case(AUTH_PATH)
        || path.eq_ignore_ascii_case(BACKUP_RESET_CODE_PATH)
        || path.eq_ignore_ascii_case(USER_FONT_PATH)
}

fn verify_backup_reset_code(code: &str) -> bool {
    if !ensure_userinfo_dir() {
        return false;
    }
    let mut buf = [0u8; 64];
    let Ok(len) = storage::read_file(BACKUP_RESET_CODE_PATH, &mut buf) else {
        return false;
    };
    if crate::hsh::is_encoded(&buf[..len]) {
        return crate::hsh::verify(code, &buf[..len]);
    }
    // Defensive migration if an old profile reaches reset before boot migration.
    let expected = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
    if expected.is_empty() || expected != code { return false; }
    let _ = save_backup_reset_code(code);
    true
}
