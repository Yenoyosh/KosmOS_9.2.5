fn execute() {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Shell && shell.mode != ShellMode::Recovery {
        return;
    }

    shell.cursor_visible = false;
    render_shell_input(&mut shell);
    console::write_fmt(format_args!("\n"));

    let len = shell.len;
    shell.buffer[len] = 0;
    let mut command = [0u8; 256];
    command[..len].copy_from_slice(&shell.buffer[..len]);
    let raw_input = core::str::from_utf8(&command[..len]).unwrap_or("");
    let input = raw_input.trim();

    if handle_auth_input(&mut shell, input) {
        shell.len = 0;
        shell.cursor = 0;
        shell.history_nav = None;
        shell.mouse_left_prev = false;
        shell.cursor_visible = true;
        shell.blink_ticks = 0;
        shell.buffer.fill(0);
        let mode = shell.mode;
        drop(shell);
        match mode {
            ShellMode::Desktop => render_desktop(),
            ShellMode::Shell => prompt(),
            ShellMode::Recovery => prompt(),
            _ => {}
        }
        return;
    }

    if shell.awaiting_ramvar_input {
        if run_abort_requested() {
            shell.awaiting_ramvar_input = false;
            shell.pending_ramvar_name_len = 0;
            shell.pending_ramvar_name.fill(0);
            shell.run_resume_active = false;
            shell.run_resume_len = 0;
            shell.run_resume_pc = 0;
            shell.run_resume_data.fill(0);
            shell.run_goto_pending = false;
            shell.run_goto_target = 0;
            clear_run_abort_request();
            console::write_fmt(format_args!("run: abgebrochen (Ctrl+C).\n"));
        } else {
            apply_pending_ramvar_input(&mut shell, raw_input);
            if shell.run_resume_active {
                resume_run_script(&mut shell);
            }
        }
        shell.len = 0;
        shell.cursor = 0;
        shell.history_nav = None;
        shell.mouse_left_prev = false;
        shell.cursor_visible = true;
        shell.blink_ticks = 0;
        shell.buffer.fill(0);
        drop(shell);
        prompt();
        return;
    }

    if input.is_empty() {
        shell.len = 0;
        drop(shell);
        prompt();
        return;
    }

    if shell.mode == ShellMode::Recovery {
        // Preserve the legacy shell recovery command behavior, but the
        shell.mode = ShellMode::Shell;
    }

    push_history(&mut shell, input.as_bytes());

    if input == "help" {
        console::write_fmt(format_args!("  perfdiag           - boot phase TSC, heap and wallpaper sizes\n"));
        if LANG_US.load(Ordering::SeqCst) {
            console::write_fmt(format_args!("Available commands:\n"));
            console::write_fmt(format_args!("  help               - shows this help\n"));
            console::write_fmt(format_args!("  version            - show release, build and component status\n"));
            console::write_fmt(format_args!("  scrndrv status/probe/reset - display diagnostics/repaint\n"));
            console::write_fmt(format_args!("  HASH <text>        - hash text with the KosmOS 4x16 HSH algorithm\n"));
            console::write_fmt(format_args!("  about              - information about this OS\n"));
            console::write_fmt(format_args!("  intro              - shows the introduction again\n"));
            console::write_fmt(format_args!("  clear              - clears the console\n"));
            console::write_fmt(format_args!("  clear cache        - clears /SYSTEM/cache\n"));
            console::write_fmt(format_args!("  explorer           - safe file list (text)\n"));
            console::write_fmt(format_args!("  edt <path>         - starts editor\n"));
            console::write_fmt(format_args!("  run <file.run>     - executes script\n"));
            console::write_fmt(format_args!("  load <file.run>    - loads/executes another script\n"));
            console::write_fmt(format_args!("  protecthardware <ram|cpu> - protection on/off\n"));
            console::write_fmt(format_args!("  protecthardware settings - shows current limits\n"));
            console::write_fmt(format_args!("  color <fg><bg>      - set terminal colors (e.g. color 0F)\n"));
            console::write_fmt(format_args!(
                "  font <terminal|classic|bold|extrabold|sans|pixel|binary> - set font style\n"
            ));
            console::write_fmt(format_args!("  ch <ramdisk|cpu|storage> - checks availability/access\n"));
            console::write_fmt(format_args!("  installdrive          - choose KosmOS install/data drive\n"));
            console::write_fmt(format_args!("  installdir <path>     - choose install directory inside KosmOS\n"));
            console::write_fmt(format_args!("  cores               - show detected CPU cores\n"));
            console::write_fmt(format_args!("  start multicore     - starts/boots the CPU cores\n"));
            console::write_fmt(format_args!("  shutdown multicore - stops the multi-core task path\n"));
            console::write_fmt(format_args!("  battery             - show real battery/power status\n  thermal / temp      - show CPU Tctl sensor status\n  ntw                 - show native Ethernet hardware/link status\n  ntw rescan          - immediately rescan PCI Ethernet hardware\n  network / net       - show KosmOS protocol-core status\n  dhcp                - restart DHCP configuration\n  dns <host>          - resolve an IPv4 address\n  ping <IPv4>         - send an ICMP echo request\n  http <url>          - fetch HTTP/HTTPS into RAW response storage\n  https test <host>   - verified TLS 1.3 + HTTPS GET diagnostic\n  raw                 - show the unchanged HTTP raw response\n  parse               - parse RAW status/headers/body afterwards\n  webstatus           - show HTTP pipeline state\n"));
            console::write_fmt(format_args!("  perms <nom|inf>     - permissions for /SYSTEM (inf with confirmation)\n"));
            console::write_fmt(format_args!(
                "  enduserprofile      - deletes profile + storage (perms inf only, confirm 3x)\n"
            ));
            console::write_fmt(format_args!("  setramvar <name> <value> - sets temporary RAM variable (also $maths(...))\n"));
            console::write_fmt(format_args!("  setramvar <name> %input% - next input as value\n"));
            console::write_fmt(format_args!("  if [not] <name> = <value> <command> [else <command>] - conditional command\n"));
            console::write_fmt(format_args!("  loop <n> <command>  - repeats command n times\n"));
            console::write_fmt(format_args!("  maths a op b       - calculates (+,-,*,/,**,//)\n"));
            console::write_fmt(format_args!("  goto <NUM>         - only in .run files\n"));
            console::write_fmt(format_args!("  end                - ends .run script only\n"));
            console::write_fmt(format_args!("  timeout <ms>       - waits in .run for milliseconds\n"));
            console::write_fmt(format_args!("  fs erase  - verified installed disk only; requires exact confirmation\n  fs ls [path]       - lists directory contents\n"));
            console::write_fmt(format_args!("  fs cd <path>       - changes directory\n"));
            console::write_fmt(format_args!("  fs pwd             - shows current path\n"));
            console::write_fmt(format_args!("  storage left       - shows free storage\n"));
            console::write_fmt(format_args!("  fs free            - shows free storage\n"));
            console::write_fmt(format_args!("  fs mkdir <path>    - creates directory\n"));
            console::write_fmt(format_args!("  fs write <p> <txt> - writes file\n"));
            console::write_fmt(format_args!("  fs copy <src> <dst> - copies file/directory\n"));
            console::write_fmt(format_args!("  fs move <src> <dst> - moves file/directory\n"));
            console::write_fmt(format_args!("  fs rename <src> <dst> - same as move\n"));
            console::write_fmt(format_args!("  fs delf <path>     - deletes file\n"));
            console::write_fmt(format_args!("  fs delfol <path>   - deletes directory recursively\n"));
            console::write_fmt(format_args!("  restore <path>     - restores last deleted file\n"));
            console::write_fmt(format_args!("  mouse enable       - repair/enable mouse cursor\n"));
            console::write_fmt(format_args!("  tetris             - starts Tetris in terminal\n"));
            console::write_fmt(format_args!("  shellonly          - starts future boots in Shell-only mode\n"));
            console::write_fmt(format_args!("  desktopmode        - starts future boots in Desktop mode\n"));
            console::write_fmt(format_args!("  killprocess <name> - terminates safe kernel service\n"));
            console::write_fmt(format_args!("  crash/bs           - triggers test bluescreen\n"));
            console::write_fmt(format_args!("  fault <type>       - triggers real CPU exception (ud2|de|pf|gp|bp)\n"));
            console::write_fmt(format_args!("  left/right arrows = cursor, up/down = history\n"));
            console::write_fmt(format_args!("  reboot             - restart\n"));
            console::write_fmt(format_args!("  shutdown           - power off\n"));
            console::write_fmt(format_args!("  print <text>       - prints text\n"));
            shell.len = 0;
            shell.cursor = 0;
            shell.history_nav = None;
            shell.mouse_left_prev = false;
            shell.cursor_visible = true;
            shell.blink_ticks = 0;
            shell.buffer.fill(0);
            drop(shell);
            prompt();
            return;
        }
        console::write_fmt(format_args!("Verfügbare Befehle:\n"));
        console::write_fmt(format_args!("  help               - zeigt diese Hilfe\n"));
        console::write_fmt(format_args!("  version            - zeigt Release, Build und Komponenten\n"));
        console::write_fmt(format_args!("  scrndrv status/probe/reset - Displaydiagnose/Neuzeichnung\n"));
        console::write_fmt(format_args!("  HASH <text>        - hasht Text mit dem KosmOS-4x16-HSH-Verfahren\n"));
        console::write_fmt(format_args!("  about              - Infos über dieses OS\n"));
        console::write_fmt(format_args!("  intro              - zeigt die Einführung erneut\n"));
        console::write_fmt(format_args!("  clear              - löscht die Konsole\n"));
        console::write_fmt(format_args!("  clear cache        - leert /SYSTEM/cache\n"));
        console::write_fmt(format_args!("  explorer           - sichere Dateiliste (Text)\n"));
        console::write_fmt(format_args!("  edt <pfad>         - startet Editor\n"));
        console::write_fmt(format_args!("  run <datei.run|.xc> - führt Skript/XC aus\n"));
        console::write_fmt(format_args!("  load <datei.run|.xc>- lädt/führt Skript/XC aus\n"));
        console::write_fmt(format_args!("  protecthardware <ram|cpu> - Schutz ein/aus\n"));
        console::write_fmt(format_args!("  protecthardware settings - zeigt aktuelle Limits\n"));
        console::write_fmt(format_args!("  color <fg><bg>      - Terminalfarben setzen (z.B. color 0F)\n"));
        console::write_fmt(format_args!(
            "  font <terminal|classic|bold|extrabold|sans|pixel|binary> - Schriftstil setzen\n"
        ));
        console::write_fmt(format_args!("  ch <ramdisk|cpu|storage> - prüft Verfügbarkeit/Zugriff\n"));
        console::write_fmt(format_args!("  installdrive          - KosmOS-Installations-/Datenlaufwerk wählen\n"));
        console::write_fmt(format_args!("  installdir <pfad>     - Install-Verzeichnis in KosmOS auswählen\n"));
        console::write_fmt(format_args!("  cores               - verfügbare CPU-Kerne anzeigen\n"));
        console::write_fmt(format_args!("  start multicore     - CPU-Kerne hochfahren/starten\n"));
        console::write_fmt(format_args!("  shutdown multicore - Multi-Core-Aufgaben stoppen\n"));
        console::write_fmt(format_args!("  battery             - echten Akku-/Stromstatus anzeigen\n  thermal / temp      - CPU-Tctl/Sensorstatus anzeigen\n  ntw                 - nativen Ethernet-Hardware-/Linkstatus anzeigen\n  ntw rescan          - PCI-Ethernet-Suche sofort neu starten\n  network / net       - KosmOS-Protokollkernstatus anzeigen\n  dhcp                - DHCP-Konfiguration neu starten\n  dns <host>          - IPv4-Adresse per DNS aufloesen\n  ping <IPv4>         - ICMP-Echo senden\n  http <url>          - HTTP/HTTPS in RAW-Antwortspeicher laden\n  https test <host>   - TLS 1.3 + Zertifikat + HTTPS GET testen\n  raw                 - unveraenderte HTTP-Rohantwort anzeigen\n  parse               - RAW danach in Status/Header/Body zerlegen\n  webstatus           - Zustand der HTTP-Pipeline anzeigen\n"));
        console::write_fmt(format_args!("  perms <nom|inf>     - Rechte für /SYSTEM (inf mit Bestätigung)\n"));
        console::write_fmt(format_args!(
            "  enduserprofile      - löscht Profil + Datenträger (nur perms inf, 3x bestätigen)\n"
        ));
        console::write_fmt(format_args!("  setramvar <name> <wert> - setzt temporäre RAM-Variable (auch $maths(...))\n"));
        console::write_fmt(format_args!("  setramvar <name> %input% - nächste Eingabe als Wert\n"));
        console::write_fmt(format_args!("  if [not] <name> = <wert> <befehl> [else <befehl>] - bedingter Befehl\n"));
        console::write_fmt(format_args!("  loop <n> <befehl>  - wiederholt Befehl n-mal\n"));
        console::write_fmt(format_args!("  maths a op b       - rechnet (+,-,*,/,**,//)\n"));
        console::write_fmt(format_args!("  goto <NUM>         - nur in .run Dateien\n"));
        console::write_fmt(format_args!("  end                - beendet nur .run Skript\n"));
        console::write_fmt(format_args!("  timeout <ms>       - wartet in .run für Millisekunden\n"));
        console::write_fmt(format_args!("  fs ls [pfad]       - listet Ordnerinhalt\n"));
        console::write_fmt(format_args!("  fs cd <pfad>       - wechselt Ordner\n"));
        console::write_fmt(format_args!("  fs pwd             - zeigt aktuellen Pfad\n"));
        console::write_fmt(format_args!("  storage left       - zeigt freien Speicher\n"));
        console::write_fmt(format_args!("  fs mkdir <pfad>    - erstellt Ordner\n"));
        console::write_fmt(format_args!("  fs write <p> <txt> - schreibt Datei\n"));
        console::write_fmt(format_args!("  fs copy <src> <dst> - kopiert Datei/Ordner\n"));
        console::write_fmt(format_args!("  fs move <src> <dst> - verschiebt Datei/Ordner\n"));
        console::write_fmt(format_args!("  fs rename <src> <dst> - wie move\n"));
        console::write_fmt(format_args!("  fs delf <pfad>     - löscht Datei\n"));
        console::write_fmt(format_args!("  fs delfol <pfad>   - löscht Ordner rekursiv\n"));
        console::write_fmt(format_args!("  restore <pfad>     - stellt zuletzt gelöschte Datei wieder her\n"));
        console::write_fmt(format_args!("  mouse enable       - Maus reparieren/aktivieren\n"));
        console::write_fmt(format_args!("  tetris             - startet Tetris im Terminal\n"));
        console::write_fmt(format_args!("  shellonly          - künftig im Shell-only-Modus starten\n"));
        console::write_fmt(format_args!("  desktopmode        - künftig im Desktop-Modus starten\n"));
        console::write_fmt(format_args!("  killprocess <name> - beendet sicheren Kernel-Dienst\n"));
        console::write_fmt(format_args!("  crash/bs           - provoziert Test-Bluescreen\n"));
        console::write_fmt(format_args!("  fault <typ>        - erzeugt echte CPU-Exception (ud2|de|pf|gp|bp)\n"));
        console::write_fmt(format_args!("  Pfeile links/rechts = Cursor, hoch/runter = Verlauf\n"));
        console::write_fmt(format_args!("  reboot             - startet neu\n"));
        console::write_fmt(format_args!("  shutdown           - schaltet aus\n"));
        console::write_fmt(format_args!("  print <text>       - gibt Text aus\n"));
    } else if input == "museum" {
        console::write_fmt(format_args!("KosmOS Museum of Infamous Bugs\n"));
        console::write_fmt(format_args!("------------------------------\n"));
        console::write_fmt(format_args!("USB native init: the breakthrough that made real hardware usable.\n"));
        console::write_fmt(format_args!("Triple faults: when one bad handoff rebooted the entire lesson.\n"));
        console::write_fmt(format_args!("Realtek: cold boot READY, warm boot OFFLINE - until the workaround.\n"));
        console::write_fmt(format_args!("FileUpdate header + changed SYSTEM/64 files; no full-image fallback; incompatible updates require USB.\n"));
        console::write_fmt(format_args!("FluentWave: the GUI that refused to be sacrificed for power saving.\n"));
    } else if input == "make me a sandwich" {
        console::write_fmt(format_args!("No.\n"));
    } else if input == "sudo make me a sandwich" {
        console::write_fmt(format_args!("Okay.\n"));
    } else if input == "scrndrv status" {
        if let Some(fb)=crate::scrndrv::framebuffer_snapshot(){console::write_fmt(format_args!("ScrnDrv: {}\nFramebuffer: {}x{} stride={} bpp={} bytes={}\n",crate::scrndrv::status(),fb.width,fb.height,fb.stride,fb.bytes_per_pixel,fb.byte_len));}else{console::write_fmt(format_args!("ScrnDrv: {}\n",crate::scrndrv::status()));}
    } else if input == "scrndrv recover" || input == "scrndrv reset" {
        if crate::scrndrv::reset_display(){crate::scrndrv::request_recovery();console::write_fmt(format_args!("ScrnDrv: software framebuffer reset/re-presentation requested\n"));}else{console::write_fmt(format_args!("ScrnDrv: no valid framebuffer descriptor\n"));}
    } else if input == "scrndrv probe" {
        let changed=crate::scrndrv::probe_now();console::write_fmt(format_args!("ScrnDrv probe: descriptor {}\n",if changed{"changed"}else{"unchanged"}));
    } else if input == "energy" || input == "energy save" {
        crate::scrndrv::enter_energy_saver();
    } else if input == "perfdiag" {
        console::write_fmt(format_args!("Boot phase cumulative TSC ticks (display, paging, network, SMP, thermal, USB, storage, shell-init): {:?}\n",crate::boot_metrics::phases()));
        #[cfg(target_os="none")] {let (used,peak,cap)=crate::tls_heap::usage();console::write_fmt(format_args!("Heap requested bytes: {} / {} (peak {})\n",used,cap,peak));}
        console::write_fmt(format_args!("Wallpaper packed incl previews: {} bytes; cache: {} bytes; last decode: {} TSC ticks\n",crate::wallpaper::compressed_bytes(),crate::wallpaper::cache_bytes(),crate::wallpaper::last_decode_tsc()));
    } else if input == "version" {
        let build=if cfg!(debug_assertions){"debug"}else{"release"};
        console::write_fmt(format_args!("KosmOS {}\nArchitecture: x86_64\nKernel: KosmOS Bare Metal\nBuild: {}\nBoot mode: BIOS FileBoot preloader + bootloader_api handoff\nFileBoot: /SYSTEM/64/ich.bin attempted first; boot screen reports FALLBACK AUSGELOEST on fallback\nUpdater: independent hoch.elf/ich.bin headers + FileUpdate + USB recovery for incompatible layouts\nComponents: KosmFS / FluentWave / Yoshu / Media MJPEG / ScrnDrv\nFoundation: 9.2.5 BrowserCore 8\nBuild label: {}\nAudio: {}\n",crate::version::TEXT,build,crate::version::BUILD_LABEL,crate::media::audio_backend()));
    } else if input == "about" {
        console::write_fmt(format_args!("KosmOS v{}\n", crate::version::TEXT));
        console::write_fmt(format_args!("------------------------------\n"));
        console::write_fmt(format_args!(
            "KosmOS ist ein experimentelles Hobby-Betriebssystem, komplett in Rust gebaut.\n"
        ));
        console::write_fmt(format_args!(
            "Fokus: stabile Konsole, eigenes Dateisystem, Editor, Skriptbefehle und sichere Tests\n"
        ));
        console::write_fmt(format_args!(
            "für Low-Level-Features wie Interrupts, Speicher und Gerätezugriff.\n"
        ));
        console::write_fmt(format_args!("\n"));
        console::write_fmt(format_args!("Wichtige Komponenten:\n"));
        console::write_fmt(format_args!(
            "  - MiniShell mit Befehlen wie fs, run, maths, setramvar, if/loop\n"
        ));
        console::write_fmt(format_args!(
            "  - Einfaches persistentes Storage-System (KOSMFSV9)\n"
        ));
        console::write_fmt(format_args!(
            "  - Integrierter Texteditor (edt) mit Speichern, Clipboard-Cache und Mauscursor\n"
        ));
        console::write_fmt(format_args!(
            "  - Login/Setup-Flow mit Passwort, Backup-Resetcode und Autostart-Skripten\n"
        ));
        console::write_fmt(format_args!("  - Bluescreen-/Fault-Testpfade für Kernel-Debugging\n"));
        console::write_fmt(format_args!("\n"));
        cpu_print_core_info();
        console::write_fmt(format_args!("\n"));
        console::write_fmt(format_args!(
            "Hinweis: Das System ist ein Lern- und Bastelprojekt, kein produktives Desktop-OS.\n"
        ));
        console::write_fmt(format_args!(
            "Ziel ist es, Schritt für Schritt Funktionen aufzubauen und dabei Kernel-Konzepte\n"
        ));
        console::write_fmt(format_args!("praktisch zu verstehen.\n"));
    } else if input == "intro" {
        print_intro_text();
    } else if input == "clear cache" {
        clear_cache_cmd();
    } else if input == "clear" || input == "clear console" {
        console::clear_screen();
    } else if input == "explorer" {
        console::write_fmt(format_args!("Explorer (safe mode):\n"));
        fs_ls(None, &shell);
    } else if input == "fs erase" {
        console::write_fmt(format_args!("WARNING: Erases ALL KosmFS files on the verified installed main disk.\n"));
        console::write_fmt(format_args!("To confirm, type EXACTLY: fs erase ERASE KOSMFS\n"));
    } else if input == "fs erase ERASE KOSMFS" {
        match storage::erase_installed_kosmfs_confirmed() {
            Ok(()) => console::write_fmt(format_args!("KosmFS erased and empty filesystem verified.\n")),
            Err(e) => console::write_fmt(format_args!("KosmFS erase refused/failed: {:?}.\n", e)),
        }
    } else if input == "fs ls" {
        fs_ls(None, &shell);
    } else if let Some(path) = input.strip_prefix("fs ls ") {
        fs_ls(Some(path), &shell);
    } else if input == "fs pwd" {
        fs_pwd(&shell);
    } else if let Some(path) = input.strip_prefix("fs cat ") {
        fs_cat(path, &shell);
    } else if input == "storage left" || input == "fs free" || input == "disk free" {
        storage_left_cmd();
    } else if let Some(path) = input.strip_prefix("fs cd ") {
        fs_cd(path, &mut shell);
    } else if let Some(path) = input.strip_prefix("fs mkdir ") {
        fs_mkdir(path, &shell);
    } else if let Some(rest) = input.strip_prefix("fs write ") {
        fs_write(rest, &shell);
    } else if let Some(rest) = input.strip_prefix("fs copy ") {
        fs_copy(rest, &shell);
    } else if let Some(rest) = input.strip_prefix("fs move ") {
        fs_move(rest, &shell);
    } else if let Some(rest) = input.strip_prefix("fs rename ") {
        fs_move(rest, &shell);
    } else if let Some(path) = input.strip_prefix("fs delf ") {
        fs_delf(path, &mut shell);
    } else if let Some(path) = input.strip_prefix("fs delfol ") {
        fs_delfol(path, &shell);
    } else if let Some(path) = input.strip_prefix("restore ") {
        fs_restore(path, &mut shell);
    } else if input == "restore" {
        console::write_fmt(format_args!("{}", tr("Nutzung: restore <pfad>\n", "Usage: restore <path>\n")));
    } else if let Some(rest) = input.strip_prefix("setramvar ") {
        set_ram_var(&mut shell, rest);
    } else if input == "setramvar" {
        console::write_fmt(format_args!("{}", tr("Nutzung: setramvar <name> <wert>\n", "Usage: setramvar <name> <value>\n")));
    } else if let Some(rest) = input.strip_prefix("if ") {
        run_if(rest, &mut shell);
    } else if input == "if" {
        console::write_fmt(format_args!("{}", tr("Nutzung: if [not] <name> = <wert> <befehl> [else <befehl>]\n", "Usage: if [not] <name> = <value> <command> [else <command>]\n")));
    } else if let Some(rest) = input.strip_prefix("loop ") {
        run_loop(rest, &mut shell);
    } else if input == "loop" {
        console::write_fmt(format_args!("{}", tr("Nutzung: loop <count> <befehl>\n", "Usage: loop <count> <command>\n")));
    } else if let Some(rest) = input.strip_prefix("maths ") {
        maths_cmd(&shell, rest);
    } else if input == "maths" {
        console::write_fmt(format_args!("{}", tr("Nutzung: maths <zahl> <op> <zahl>\n", "Usage: maths <num> <op> <num>\n")));
    } else if let Some(path) = input.strip_prefix("run ") {
        if !protect::allow_scripts() {
            console::write_fmt(format_args!("{}", tr("run: durch protecthardware ram deaktiviert.\n", "run: disabled by protecthardware RAM setting.\n")));
        } else if is_xc_path(path) {
            run_xc_file(path, &mut shell);
        } else {
            run_script(path, &mut shell);
        }
    } else if let Some(path) = input.strip_prefix("gui xc ") {
        let _ = path;
        console::write_fmt(format_args!("gui xc ist nur im Desktop-Modus verfuegbar. Im Desktop: gui xc <datei.XC>\n"));
    } else if let Some(path) = input.strip_prefix("xc ") {
        run_xc_file(path, &mut shell);
    } else if input.starts_with("krnl ") {
        console::write_fmt(format_args!("{}\n", tr("krnl: vorübergehend deaktiviert.", "krnl: temporarily disabled.")));
    } else if let Some(path) = input.strip_prefix("load ") {
        if !protect::allow_scripts() {
            console::write_fmt(format_args!("{}", tr("load: durch protecthardware ram deaktiviert.\n", "load: disabled by protecthardware RAM setting.\n")));
        } else if is_xc_path(path) {
            run_xc_file(path, &mut shell);
        } else {
            run_script(path, &mut shell);
        }
    } else if input == "gui xc" {
        console::write_fmt(format_args!("Nutzung im Desktop: gui xc <datei.XC>\n"));
    } else if input == "xc" {
        console::write_fmt(format_args!("Nutzung: xc <datei.xc>\n"));
    } else if input == "run" {
        console::write_fmt(format_args!("{}", tr("Nutzung: run <datei.run|datei.xc>\n", "Usage: run <file.run|file.xc>\n")));
    } else if input == "krnl" {
        console::write_fmt(format_args!("{}\n", tr("krnl: vorübergehend deaktiviert.", "krnl: temporarily disabled.")));
    } else if input == "load" {
        console::write_fmt(format_args!("{}", tr("Nutzung: load <datei.run|datei.xc>\n", "Usage: load <file.run|file.xc>\n")));
    } else if let Some(path) = input.strip_prefix("edt ") {
        if !protect::allow_editor() {
            console::write_fmt(format_args!("edt: durch protecthardware ram deaktiviert.\n"));
        } else {
            let opened = editor_open(path, &mut shell);
            shell.len = 0;
            shell.buffer.fill(0);
            if opened {
                drop(shell);
                render_editor();
                return;
            }
        }
    } else if input == "edt" {
        console::write_fmt(format_args!("{}", tr("Nutzung: edt <pfad>\n", "Usage: edt <path>\n")));
    } else if input == "mouse enable" {
        interrupts::set_mouse_enabled(true);
        console::write_fmt(format_args!("{}\n", tr("Maus aktiviert.", "Mouse enabled.")));
    } else if input == "mouse disable" {
        interrupts::set_mouse_enabled(false);
        console::write_fmt(format_args!("{}\n", tr("Maus deaktiviert.", "Mouse disabled.")));
    } else if input == "7" || input == "shellonly" {
        save_start_mode_shell_only(true);
        console::write_fmt(format_args!("{}\n", tr("Startmodus gespeichert: Shell-only. Wechsle sofort.", "Start mode saved: Shell-only. Switching now.")));
        console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
    } else if input == "desktopmode" {
        save_start_mode_shell_only(false);
        console::write_fmt(format_args!("{}\n", tr("Startmodus gespeichert: Desktop. Wechsle sofort.", "Start mode saved: Desktop. Switching now.")));
        enter_desktop_mode(&mut shell);
        drop(shell);
        render_desktop();
        return;
    } else if input == "tetris" {
        shell.mode = ShellMode::Tetris;
        shell.tetris.reset();
        drop(shell);
        render_tetris();
        return;
    } else if input == "desktop" {
        enter_desktop_mode(&mut shell);
        drop(shell);
        render_desktop();
        return;
    } else if input == "logo" {
        console::clear_screen();
        show_kernel_banner_green();
        move_cursor_below_banner();
    } else if let Some(mode) = input.strip_prefix("perms ") {
        perms_cmd(mode, &mut shell);
    } else if input == "perms" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: perms <nom|inf|inf yes>", "Usage: perms <nom|inf|inf yes>")));
    } else if let Some(rest) = input.strip_prefix("enduserprofile ") {
        enduserprofile_cmd(rest, &mut shell);
    } else if input == "enduserprofile" {
        enduserprofile_cmd("", &mut shell);
    } else if let Some(colors) = input.strip_prefix("color ") {
        terminal_color_cmd(colors);
    } else if input == "color" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: color <fg><bg> (z.B. color 0F)", "Usage: color <fg><bg> (e.g. color 0F)")));
    } else if let Some(style) = input.strip_prefix("font ") {
        font_cmd(style);
    } else if input == "font" {
        console::write_fmt(format_args!(
            "Nutzung: font <terminal|classic|bold|extrabold|sans|pixel|binary>\n"
        ));
    } else if let Some(lang) = input.strip_prefix("language ") {
        language_cmd(lang, &mut shell);
    } else if input == "language" {
        console::write_fmt(format_args!(
            "{}\n",
            tr("Nutzung: language <DE|US|TS>", "Usage: language <DE|US|TS>")
        ));
    } else if input == "installdrive" || input == "installdrive list" || input == "laufwerke" || input == "laufwerk" || input == "datenträger" {
        install_drive_cmd("list");
    } else if let Some(rest) = input.strip_prefix("installdrive ") {
        install_drive_cmd(rest);
    } else if let Some(rest) = input.strip_prefix("laufwerk ") {
        install_drive_cmd(rest);
    } else if let Some(rest) = input.strip_prefix("datenträger ") {
        install_drive_cmd(rest);
    } else if let Some(text) = input.strip_prefix("hash ").or_else(|| input.strip_prefix("HASH ")) {
        hash_cmd(text);
    } else if input == "hash" || input == "HASH" {
        console::write_fmt(format_args!("Nutzung: HASH <text>\n"));
    } else if input == "sound" {
        console::write_fmt(format_args!("Sound: PC-Speaker, volume={}%; tones require a physical buzzer\n",crate::snddrv::volume()));
    } else if let Some(v) = input.strip_prefix("volume ") {
        if let Ok(n)=v.trim().parse::<u8>(){crate::snddrv::set_volume(n);crate::snddrv::persist_volume();}
        console::write_fmt(format_args!("Volume {}% (PC-speaker is on/off hardware)\n",crate::snddrv::volume()));
    } else if let Some(s) = input.strip_prefix("sound ") {
        if !crate::snddrv::named(s){console::write_fmt(format_args!("sound: click|dialog|ok|bad|desktop|notify\n"));}
    } else if input == "ntw rescan" {
        let found = crate::ntwdrv::rescan();
        if found && crate::ntwdrv::packet_io_ready(){crate::networkhandle::dhcp_restart();}
        console::write_fmt(format_args!("Ethernet PCI rescan: {}\n", if found { "Controller erkannt" } else { "noch kein Controller gefunden" }));
        crate::ntwdrv::status_report();
    } else if input == "ntw" {
        crate::ntwdrv::status_report();
    } else if input == "network" || input == "net" {
        crate::networkhandle::status_report();
    } else if input == "dhcp" {
        crate::webaccess::reset();
        crate::networkhandle::dhcp_restart();
        console::write_fmt(format_args!("DHCP neu gestartet. Status mit 'network' pruefen.\n"));
    } else if let Some(host) = input.strip_prefix("dns ") {
        let host=host.trim();
        if host.is_empty() {
            console::write_fmt(format_args!("Nutzung: dns <hostname>\n"));
        } else if crate::networkhandle::dns_begin(host) {
            console::write_fmt(format_args!("DNS gestartet: {}\n",host));
        } else {
            console::write_fmt(format_args!("DNS konnte nicht gestartet werden.\n"));
        }
    } else if input == "dns" {
        console::write_fmt(format_args!("Nutzung: dns <hostname>\n"));
    } else if let Some(target) = input.strip_prefix("ping ") {
        let target=target.trim();
        match crate::networkhandle::parse_ipv4_text(target) {
            Some(ip) if crate::networkhandle::ping_start(ip) => console::write_fmt(format_args!("ICMP Echo gesendet an {}\n",target)),
            Some(_) => console::write_fmt(format_args!("Ping konnte nicht gesendet werden (DHCP/ARP noch nicht bereit?).\n")),
            None => console::write_fmt(format_args!("ping erwartet aktuell eine IPv4-Adresse, z.B. ping 1.1.1.1\n")),
        }
    } else if input == "ping" {
        console::write_fmt(format_args!("Nutzung: ping <IPv4>\n"));
    } else if let Some(url) = input.strip_prefix("http ") {
        let url=url.trim();
        if crate::webaccess::start(url) {
            console::write_fmt(format_args!("WebAccess gestartet: {}\nRAW wird bytegenau gespeichert; 'raw' zeigt ihn, 'parse' zerlegt ihn danach.\n",url));
        } else {
            let mut err=[0u8;96];
            let n=crate::webaccess::error_copy(&mut err);
            console::write_fmt(format_args!("WebAccess Start: {}\n",core::str::from_utf8(&err[..n]).unwrap_or("Fehler")));
        }
    } else if let Some(host) = input.strip_prefix("https test ") {
        let host=host.trim();
        if host.is_empty() || host.contains('/') || host.contains(':') {
            console::write_fmt(format_args!("Nutzung: https test <hostname>\nBeispiel: https test example.com\n"));
        } else if crate::webaccess::start_https_host(host) {
            let _=crate::webaccess::parse_now();
            let m=crate::webaccess::meta();
            console::write_fmt(format_args!("HTTPS TEST OK: {} | HTTP={} | raw={} B | body={} B\n",host,m.status_code,crate::webaccess::raw_len(),m.body_len));
        } else {
            let mut err=[0u8;160];let n=crate::webaccess::error_copy(&mut err);
            console::write_fmt(format_args!("HTTPS TEST FEHLER: {}\n",core::str::from_utf8(&err[..n]).unwrap_or("TLS/HTTPS Fehler")));
        }
    } else if input == "https" || input == "https test" {
        console::write_fmt(format_args!("Nutzung: https test <hostname>\nBeispiel: https test example.com\n"));
    } else if input == "http" {
        console::write_fmt(format_args!("Nutzung: http <http:// oder https:// URL>\nBeispiel: http https://example.com/\n"));
    } else if input == "raw" {
        crate::webaccess::print_raw();
    } else if input == "parse" {
        let _=crate::webaccess::parse_now();
        crate::webaccess::print_parsed();
    } else if input == "webstatus" {
        let m=crate::webaccess::meta();
        console::write_fmt(format_args!("Browser HTTP={} redirects={} media HTTP={} media error={}\n",crate::browser::last_http_status(),crate::browser::redirect_count(),crate::https::last_download_http(),crate::media::last_load_error()));
        console::write_fmt(format_args!("WebAccess: {} | raw={} B | parsed={} | HTTP={} | body={} B\n",crate::webaccess::state_text(),crate::webaccess::raw_len(),m.parsed,m.status_code,m.body_len));
    } else if input == "thermal" || input == "temp" {
        thermal_status_report();
    } else if input == "recenv" || input == "recovery" {
        console::write_fmt(format_args!("{}
", tr("RecEnv wurde entfernt.", "RecEnv has been removed.")));
    } else if input == "battery" || input == "akku" {
        let state = crate::batteryhandle::refresh();
        console::write_fmt(format_args!("Batterie-Erkennung: aktiv\n"));
        console::write_fmt(format_args!("Quelle: {}\n", state.source.name()));
        if let Some(percent) = state.percent {
            console::write_fmt(format_args!("Akku: {}%{}\n", percent, if state.charging { " / lädt" } else { "" }));
            if state.low { console::write_fmt(format_args!("Warnung: Akkustand bei/unter 25%\n")); }
            if crate::batteryhandle::critical_shutdown_pending() {
                console::write_fmt(format_args!("!!! KRITISCH: PC wird in einer Minute heruntergefahren, wenn kein Ladegerät angeschlossen wird. !!!\n"));
                console::write_fmt(format_args!("Abschalt-Schutz: {}\n", if crate::batteryhandle::critical_shutdown_enabled() { "aktiv" } else { "deaktiviert" }));
            }
        } else if state.present {
            console::write_fmt(format_args!("Akku: erkannt, Prozentwert wird gesucht\n"));
        } else {
            console::write_fmt(format_args!("Akku: kein echter Prozentwert verfügbar\n"));
        }
        console::write_fmt(format_args!("Stromsparmodus: {}\n", if state.power_save { "aktiv" } else { "aus" }));
        console::write_fmt(format_args!("Warnschwelle: <=25%, kritisch: <=3% ohne Laden\n"));
        console::write_fmt(format_args!("Nutzung: battery | battery set recognize | battery set <xx%> <ticks> | battery shutdown <on|off>\n"));
    } else if input == "battery set recognize" || input == "akku set recognize" {
        crate::batteryhandle::set_recognize_mode();
        console::write_fmt(format_args!("Battery-Modus: recognize/echte Erkennung aktiv.\n"));
        let (_cols, rows) = console::dimensions().unwrap_or((80, 25));
        desktop_mark_dirty_line(desktop_taskbar_y(rows));
    } else if let Some(rest) = input.strip_prefix("battery set ") {
        battery_set_cmd(rest);
    } else if let Some(rest) = input.strip_prefix("akku set ") {
        battery_set_cmd(rest);
    } else if input == "battery shutdown off" || input == "akku shutdown off" {
        crate::batteryhandle::set_critical_shutdown_enabled(false);
        console::write_fmt(format_args!("Kritischer Akku-Shutdown deaktiviert.\n"));
    } else if input == "battery shutdown on" || input == "akku shutdown on" {
        crate::batteryhandle::set_critical_shutdown_enabled(true);
        console::write_fmt(format_args!("Kritischer Akku-Shutdown aktiviert.\n"));
    } else if input == "start multicore" {
        if cpuhandle::start_multicore_now() {
            console::write_fmt(format_args!("{}\n", tr("start multicore: CPU-Kerne gestartet und Aufgaben zugewiesen.", "start multicore: CPU cores started and tasks assigned.")));
        } else {
            console::write_fmt(format_args!("{} {}\n", tr("start multicore: Start nicht möglich:", "start multicore: start not possible:"), cpuhandle::smp_last_error_text()));
        }
        cpu_print_core_info();
    } else if (input == "shutdown multicore" || input.eq_ignore_ascii_case("shutdown PC/multicore")) {
        if cpuhandle::shutdown_multicore_now() {
            console::write_fmt(format_args!("{}\n", tr("shutdown multicore: Multi-Core gestoppt.", "shutdown multicore: multi-core stopped.")));
        } else {
            console::write_fmt(format_args!("{}\n", tr("shutdown multicore: Multi-Core war nicht aktiv.", "shutdown multicore: multi-core was not active.")));
        }
        cpu_print_core_info();
    } else if input == "cores" || input == "cpu cores" {
        cpu_print_core_info();
    } else if input == "installdir" || input == "installdir list" {
        install_dir_cmd(&mut shell, "list");
    } else if let Some(rest) = input.strip_prefix("installdir ") {
        install_dir_cmd(&mut shell, rest);
    } else if let Some(target) = input.strip_prefix("ch ") {
        check_component_cmd(target);
    } else if input == "ch" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: ch <ramdisk|cpu|storage>", "Usage: ch <ramdisk|cpu|storage>")));
    } else if input == "protecthardware settings" {
        print_protect_settings();
    } else if let Some(rest) = input.strip_prefix("protecthardware ") {
        protecthardware_cmd(rest);
    } else if input == "protecthardware" {
        protecthardware_usage();
    } else if let Some(rest) = input.strip_prefix("killprocess ") {
        kill_process(rest, &mut shell);
    } else if input == "killprocess" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>", "Usage: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>")));
    } else if let Some(rest) = input.strip_prefix("fault ") {
        fault_cmd(rest);
    } else if input == "fault" {
        fault_usage();
    } else if input == "crash" || input == "bs" || input == "bluescreen" {
        kernel_fault_bluescreen("MANUAL_TEST_CRASH");
    } else if input == "9" || input == "reboot" {
        reboot();
    } else if input == "futrodiag" || input == "hwdiag" || input == "diskdiag" {
        crate::storage::futro_safe_diagnostic_report();
    } else if input == "shutdown" {
        shutdown();
    } else if let Some(text) = input.strip_prefix("print ") {
        print_with_substitutions(text, &mut shell);
    } else {
        if LANG_US.load(Ordering::SeqCst) {
            console::write_fmt(format_args!("Unknown command: {input}\n"));
        } else {
            console::write_fmt(format_args!("Unbekannter Befehl: {input}\n"));
        }
    }

    shell.len = 0;
    shell.cursor = 0;
    shell.history_nav = None;
    shell.mouse_left_prev = false;
    shell.cursor_visible = true;
    shell.blink_ticks = 0;
    shell.buffer.fill(0);
    if shell.mode == ShellMode::Editor {
        drop(shell);
        render_editor();
        return;
    }
    if shell.mode == ShellMode::Explorer {
        drop(shell);
        render_explorer();
        return;
    }
    if shell.mode == ShellMode::Tetris {
        drop(shell);
        render_tetris();
        return;
    }
    drop(shell);
    prompt();
}

fn fs_ls(path: Option<&str>, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut target_buf = [0u8; PATH_LEN];
    let target = match path {
        Some(p) => match resolve_path(cwd_str(shell), p, &mut target_buf) {
            Ok(path) => path,
            Err(()) => {
                console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
                return;
            }
        },
        None => {
            let cwd = cwd_str(shell).as_bytes();
            target_buf[..cwd.len()].copy_from_slice(cwd);
            match core::str::from_utf8(&target_buf[..cwd.len()]) {
                Ok(path) => path,
                Err(_) => {
                    console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
                    return;
                }
            }
        }
    };

    let mut entries = [NodeMeta {
        name: [0; PATH_LEN],
        len: 0,
        is_dir: false,
    }; 16];

    match storage::list_dir(target, &mut entries) {
        Ok(0) => console::write_fmt(format_args!("(leer)\n")),
        Ok(count) => {
            let mut idx = 0usize;
            while idx < count {
                let name = entry_name(&entries[idx].name);
                if entries[idx].is_dir {
                    console::write_fmt(format_args!("{name}/\n"));
                } else {
                    console::write_fmt(format_args!("{name} ({} B)\n", entries[idx].len));
                }
                idx += 1;
            }
        }
        Err(err) => fs_error(err),
    }
}

fn fs_pwd(shell: &Shell) {
    let cwd = cwd_str(shell);
    console::write_fmt(format_args!("{cwd}\n"));
}

fn storage_left_cmd() {
    let total = storage::CONFIGURED_STORAGE_BYTES;
    match storage::used_bytes() {
        Ok(used) => {
            let left = total.saturating_sub(used);
            console::write_fmt(format_args!(
                "Storage frei: {} B ({} MiB) von {} MiB\n",
                left,
                left / (1024 * 1024),
                total / (1024 * 1024)
            ));
        }
        Err(err) => fs_error(err),
    }
}

fn fs_cd(path: &str, shell: &mut Shell) {
    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };

    match storage::is_dir(target) {
        Ok(true) => set_cwd(shell, target),
        Ok(false) => console::write_fmt(format_args!("Kein Ordner.\n")),
        Err(err) => fs_error(err),
    }
}

fn fs_mkdir(path: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };
    if !shell.perms_inf && is_system_path(target) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }

    match storage::mkdir(target) {
        Ok(()) => console::write_fmt(format_args!("OK\n")),
        Err(err) => fs_error(err),
    }
}

fn fs_cat(path: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };
    if is_read_protected_system_file(target) {
        console::write_fmt(format_args!("Keine Rechte: Datei ist lesegeschützt.\n"));
        return;
    }

    let mut buf = [0u8; 4096];
    match storage::read_file(target, &mut buf) {
        Ok(len) => {
            if len == 0 {
                console::write_fmt(format_args!("(leer)\n"));
                return;
            }
            let mut safe = [0u8; 4096];
            let mut i = 0usize;
            while i < len {
                let b = buf[i];
                safe[i] = if b == b'\n' || b == b'\r' || b == b'\t' || (0x20..=0x7E).contains(&b)
                {
                    b
                } else {
                    b'?'
                };
                i += 1;
            }
            let text = core::str::from_utf8(&safe[..len]).unwrap_or("<binär>");
            console::write_fmt(format_args!("{text}\n"));
        }
        Err(FsError::BufferTooSmall) => {
            console::write_fmt(format_args!("Datei zu groß für fs cat (max 4096B).\n"));
        }
        Err(err) => fs_error(err),
    }
}

fn fs_write(rest: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut parts = rest.splitn(2, ' ');
    let path = parts.next().unwrap_or("");
    let text = parts.next().unwrap_or("");

    if path.is_empty() || text.is_empty() {
        console::write_fmt(format_args!("Nutzung: fs write <pfad> <text>\n"));
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };
    if !shell.perms_inf && is_system_path(target) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }
    if is_read_protected_system_file(target) {
        console::write_fmt(format_args!("Keine Rechte: Datei ist geschützt.\n"));
        return;
    }

    match storage::write_file(target, text.as_bytes()) {
        Ok(()) => console::write_fmt(format_args!("OK\n")),
        Err(err) => fs_error(err),
    }
}

fn parse_two_paths<'a>(
    rest: &'a str,
    shell: &Shell,
    src_buf: &'a mut [u8; PATH_LEN],
    dst_buf: &'a mut [u8; PATH_LEN],
) -> Option<(&'a str, &'a str)> {
    let mut parts = rest.splitn(2, ' ');
    let src_raw = parts.next().unwrap_or("");
    let dst_raw = parts.next().unwrap_or("").trim();
    if src_raw.is_empty() || dst_raw.is_empty() {
        return None;
    }
    let src = resolve_path(cwd_str(shell), src_raw, src_buf).ok()?;
    let dst = resolve_path(cwd_str(shell), dst_raw, dst_buf).ok()?;
    Some((src, dst))
}

fn fs_copy(rest: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut src_buf = [0u8; PATH_LEN];
    let mut dst_buf = [0u8; PATH_LEN];
    let (src, dst) = match parse_two_paths(rest, shell, &mut src_buf, &mut dst_buf) {
        Some(paths) => paths,
        None => {
            console::write_fmt(format_args!("Nutzung: fs copy <src> <dst>\n"));
            return;
        }
    };

    if !shell.perms_inf && is_system_path(dst) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }
    if is_read_protected_system_file(src) || is_read_protected_system_file(dst) {
        console::write_fmt(format_args!("Keine Rechte: geschützte Systemdatei.\n"));
        return;
    }
    if src == dst {
        overwrite_blocked_message();
        return;
    }
    match fs_path_exists(dst) {
        Ok(true) => {
            overwrite_blocked_message();
            return;
        }
        Ok(false) => {}
        Err(err) => {
            fs_error(err);
            return;
        }
    }

    match copy_path_recursive(src, dst) {
        Ok(()) => console::write_fmt(format_args!("OK\n")),
        Err(err) => fs_error(err),
    }
}

fn fs_move(rest: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut src_buf = [0u8; PATH_LEN];
    let mut dst_buf = [0u8; PATH_LEN];
    let (src, dst) = match parse_two_paths(rest, shell, &mut src_buf, &mut dst_buf) {
        Some(paths) => paths,
        None => {
            console::write_fmt(format_args!("Nutzung: fs move <src> <dst>\n"));
            return;
        }
    };

    if !shell.perms_inf && (is_system_path(src) || is_system_path(dst)) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }
    if is_read_protected_system_file(src) || is_read_protected_system_file(dst) {
        console::write_fmt(format_args!("Keine Rechte: geschützte Systemdatei.\n"));
        return;
    }
    if src == dst {
        overwrite_blocked_message();
        return;
    }
    match fs_path_exists(dst) {
        Ok(true) => {
            overwrite_blocked_message();
            return;
        }
        Ok(false) => {}
        Err(err) => {
            fs_error(err);
            return;
        }
    }

    match copy_path_recursive(src, dst) {
        Ok(()) => {
            let remove_result = match storage::is_dir(src) {
                Ok(true) => storage::delete_dir_recursive(src),
                Ok(false) => storage::delete_file(src),
                Err(err) => Err(err),
            };
            match remove_result {
                Ok(()) => console::write_fmt(format_args!("OK\n")),
                Err(err) => fs_error(err),
            }
        }
        Err(err) => fs_error(err),
    }
}

fn copy_path_recursive(src: &str, dst: &str) -> Result<(), FsError> {
    match storage::is_dir(src) {
        Ok(true) => {
            if is_descendant_path(dst, src) {
                return Err(FsError::InvalidName);
            }
            storage::mkdir(dst)?;
            let mut entries = [NodeMeta {
                name: [0; PATH_LEN],
                len: 0,
                is_dir: false,
            }; 16];
            let count = storage::list_dir(src, &mut entries)?;
            let mut i = 0usize;
            while i < count {
                let name = entry_name(&entries[i].name);
                if !name.is_empty() {
                    let mut src_child_buf = [0u8; PATH_LEN];
                    let mut dst_child_buf = [0u8; PATH_LEN];
                    let src_child = join_path(src, name, &mut src_child_buf)?;
                    let dst_child = join_path(dst, name, &mut dst_child_buf)?;
                    copy_path_recursive(src_child, dst_child)?;
                }
                i += 1;
            }
            Ok(())
        }
        Ok(false) => {
            let mut buf = [0u8; FS_COPY_BUF_CAP];
            let len = storage::read_file(src, &mut buf)?;
            storage::write_file(dst, &buf[..len])
        }
        Err(err) => Err(err),
    }
}

fn join_path<'a>(base: &str, leaf: &str, out: &'a mut [u8; PATH_LEN]) -> Result<&'a str, FsError> {
    let leaf_bytes = leaf.as_bytes();
    if leaf_bytes.is_empty() || leaf_bytes.iter().any(|b| *b == b'/' || *b == b' ') {
        return Err(FsError::InvalidName);
    }

    out.fill(0);
    let mut len = 0usize;
    let base_bytes = base.as_bytes();
    if base_bytes.len() > out.len() {
        return Err(FsError::InvalidName);
    }
    out[..base_bytes.len()].copy_from_slice(base_bytes);
    len += base_bytes.len();

    if len > 1 {
        if len >= out.len() {
            return Err(FsError::InvalidName);
        }
        out[len] = b'/';
        len += 1;
    }
    if len + leaf_bytes.len() > out.len() {
        return Err(FsError::InvalidName);
    }
    out[len..len + leaf_bytes.len()].copy_from_slice(leaf_bytes);
    len += leaf_bytes.len();

    core::str::from_utf8(&out[..len]).map_err(|_| FsError::InvalidName)
}

fn is_descendant_path(path: &str, ancestor: &str) -> bool {
    path.starts_with(ancestor)
        && path.len() > ancestor.len()
        && path.as_bytes().get(ancestor.len()).copied() == Some(b'/')
}

fn fs_path_exists(path: &str) -> Result<bool, FsError> {
    match storage::is_dir(path) {
        Ok(_) => return Ok(true),
        Err(FsError::NotFound) => {}
        Err(err) => return Err(err),
    }

    let mut probe = [0u8; 1];
    match storage::read_file(path, &mut probe) {
        Ok(_) | Err(FsError::BufferTooSmall) => Ok(true),
        Err(FsError::NotFound) => Ok(false),
        Err(err) => Err(err),
    }
}

fn overwrite_blocked_message() {
    console::write_fmt(format_args!(
        "Abgebrochen: Ziel existiert bereits. Bitte anderen Namen verwenden.\n"
    ));
}

fn fs_delf(path: &str, shell: &mut Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };
    if !shell.perms_inf && is_system_path(target) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }
    if is_read_protected_system_file(target) {
        console::write_fmt(format_args!("Keine Rechte: Datei ist geschützt.\n"));
        return;
    }

    match crate::fluent_recycle::move_to_trash(target){Ok(())=>console::write_fmt(format_args!("OK\n")),Err(e)=>fs_error(e)}
}

fn fs_delfol(path: &str, shell: &Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };
    if !shell.perms_inf && is_system_path(target) {
        console::write_fmt(format_args!("Keine Rechte: /SYSTEM ist mit perms nom schreibgeschützt.\n"));
        return;
    }

    match storage::delete_dir_recursive(target) {
        Ok(()) => console::write_fmt(format_args!("OK\n")),
        Err(err) => fs_error(err),
    }
}

fn fs_restore(path: &str, shell: &mut Shell) {
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Pfad.", "Invalid path.")));
            return;
        }
    };

    match crate::fluent_recycle::restore_path(target){Ok(())=>console::write_fmt(format_args!("restore: OK\n")),Err(e)=>fs_error(e)}
}

fn u32_to_ascii<'a>(value: u32, out: &'a mut [u8; 16]) -> Option<&'a str> {
    if value == 0 {
        out[0] = b'0';
        return core::str::from_utf8(&out[..1]).ok();
    }
    let mut tmp = [0u8; 16];
    let mut v = value;
    let mut i = 0usize;
    while v > 0 && i < tmp.len() {
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        i += 1;
    }
    if i == 0 || i > out.len() {
        return None;
    }
    let mut j = 0usize;
    while j < i {
        out[j] = tmp[i - 1 - j];
        j += 1;
    }
    core::str::from_utf8(&out[..i]).ok()
}

fn set_cwd(shell: &mut Shell, path: &str) {
    set_cwd_bytes(shell, path.as_bytes());
}

fn set_cwd_bytes(shell: &mut Shell, bytes: &[u8]) {
    shell.cwd.fill(0);
    let take = bytes.len().min(shell.cwd.len());
    shell.cwd[..take].copy_from_slice(&bytes[..take]);
    shell.cwd_len = take;
}

fn cwd_str(shell: &Shell) -> &str {
    core::str::from_utf8(&shell.cwd[..shell.cwd_len]).unwrap_or("/")
}

fn reset_cwd_to_root(shell: &mut Shell) {
    shell.cwd.fill(0);
    shell.cwd[0] = b'/';
    shell.cwd_len = 1;
}

fn resolve_path<'a>(cwd: &str, input: &str, out: &'a mut [u8; PATH_LEN]) -> Result<&'a str, ()> {
    if input.is_empty() {
        return Err(());
    }

    out.fill(0);
    out[0] = b'/';
    let mut len = 1usize;
    let mut starts = [0usize; 16];
    let mut count = 0usize;

    if !input.starts_with('/') {
        push_segments(cwd, false, out, &mut len, &mut starts, &mut count)?;
    }
    push_segments(input, true, out, &mut len, &mut starts, &mut count)?;
    core::str::from_utf8(&out[..len]).map_err(|_| ())
}

fn push_segments(
    path: &str,
    interpret_dots: bool,
    out: &mut [u8; PATH_LEN],
    len: &mut usize,
    starts: &mut [usize; 16],
    count: &mut usize,
) -> Result<(), ()> {
    let bytes = path.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx] == b'/' {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let start = idx;
        while idx < bytes.len() && bytes[idx] != b'/' {
            idx += 1;
        }
        let seg = &bytes[start..idx];
        if seg.is_empty() {
            continue;
        }
        if interpret_dots && seg == b"." {
            continue;
        }
        if interpret_dots && seg == b".." {
            if *count > 0 {
                *count -= 1;
                let pos = starts[*count];
                *len = if pos == 1 { 1 } else { pos - 1 };
            }
            continue;
        }
        if seg.iter().any(|b| *b == b' ' || *b == 0) || *count >= starts.len() {
            return Err(());
        }
        if *len > 1 {
            if *len >= out.len() {
                return Err(());
            }
            out[*len] = b'/';
            *len += 1;
        }
        if *len + seg.len() > out.len() {
            return Err(());
        }
        starts[*count] = *len;
        *count += 1;
        out[*len..*len + seg.len()].copy_from_slice(seg);
        *len += seg.len();
    }

    Ok(())
}

fn terminal_color_cmd(raw: &str) {
    let code = raw.trim();
    let bytes = code.as_bytes();
    if bytes.len() != 2 {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: color <fg><bg> (z.B. color 0F)", "Usage: color <fg><bg> (e.g. color 0F)")));
        return;
    }

    let Some(fg) = hex_nibble(bytes[0]) else {
        console::write_fmt(format_args!("color: ungültige Schriftfarbe.\n"));
        return;
    };
    let Some(bg) = hex_nibble(bytes[1]) else {
        console::write_fmt(format_args!("color: ungültige Hintergrundfarbe.\n"));
        return;
    };

    if fg == bg {
        console::write_fmt(format_args!("color: Schrift- und Hintergrundfarbe dürfen nicht gleich sein.\n"));
        return;
    }

    console::set_text_background_color(fg, bg);
}

fn font_cmd(raw: &str) {
    let style = raw.trim();
    if style.is_empty() {
        console::write_fmt(format_args!(
            "Nutzung: font <terminal|classic|bold|extrabold|sans|pixel|binary>\n"
        ));
        return;
    }
    if console::set_font_style(style) {
        let _ = save_selected_font(style);
        console::write_fmt(format_args!("font: aktiv = {style}\n"));
    } else {
        console::write_fmt(format_args!(
            "font: unbekannt. Nutze terminal|classic|bold|extrabold|sans|pixel|binary.\n"
        ));
    }
}

fn select_ui_language(shell: &mut Shell, lang: u8) {
    let us = lang == 1;
    set_lang_us(us);
    LANG_TS.store(lang == 2, Ordering::SeqCst);
    shell.lang_us = us;
    // Persist the active language immediately, not only when leaving Settings.
    // If storage is unavailable, the UI remains usable for the session.
    let _saved = save_selected_language(us);
    DESKTOP_FULL_REDRAW_REQUESTED.store(true, Ordering::SeqCst);
    desktop_mark_dirty(DESKTOP_DIRTY_FULL);
}

fn language_cmd(raw: &str, shell: &mut Shell) {
    let lang = raw.trim();
    if lang.eq_ignore_ascii_case("DE") {
        select_ui_language(shell, 0);
        console::set_text_background_color_no_redraw(0x0A, 0x00);
        console::write_fmt(format_args!("Sprache gesetzt: DE.\n"));
        console::set_text_background_color_no_redraw(0x0F, 0x00);
    } else if lang.eq_ignore_ascii_case("US") {
        select_ui_language(shell, 1);
        console::set_text_background_color_no_redraw(0x0A, 0x00);
        console::write_fmt(format_args!("Language set: US.\n"));
        console::set_text_background_color_no_redraw(0x0F, 0x00);
    } else if lang.eq_ignore_ascii_case("TS") {
        select_ui_language(shell, 2);
        console::write_fmt(format_args!("TS – KosmOS creative glossary (experimental).\n"));
    } else {
        console::write_fmt(format_args!(
            "{}\n",
            tr("Nutzung: language <DE|US|TS>", "Usage: language <DE|US|TS>")
        ));
    }
}

fn fault_usage() {
    console::write_fmt(format_args!("Nutzung: fault <typ>\n"));
    console::write_fmt(format_args!("  fault ud2          - invalid opcode (#UD)\n"));
    console::write_fmt(format_args!("  fault de           - divide by zero (#DE)\n"));
    console::write_fmt(format_args!("  fault pf           - page fault (#PF)\n"));
    console::write_fmt(format_args!("  fault gp           - general protection fault (#GP, non-canonical)\n"));
    console::write_fmt(format_args!("  fault bp           - breakpoint (#BP, int3)\n"));
}

fn fault_cmd(rest: &str) {
    let kind = rest.trim();
    if kind.is_empty() {
        fault_usage();
        return;
    }

    match kind {
        "ud2" => trigger_ud2(),
        "de" | "div0" => trigger_divide_by_zero(),
        "pf" | "pagefault" => trigger_page_fault(),
        "gp" => trigger_general_protection_fault(),
        "bp" | "int3" => trigger_breakpoint(),
        _ => fault_usage(),
    }
}

fn trigger_ud2() -> ! {
    // Guaranteed invalid opcode.
    unsafe { asm!("ud2", options(nomem, nostack)) };
    loop {
        hlt();
    }
}

fn trigger_breakpoint() -> ! {
    unsafe { asm!("int3", options(nomem, nostack)) };
    loop {
        hlt();
    }
}

fn trigger_divide_by_zero() -> ! {
    unsafe {
        asm!(
            "xor rdx, rdx",
            "mov rax, 1",
            "xor rcx, rcx",
            "div rcx",
            out("rax") _,
            out("rdx") _,
            out("rcx") _,
            options(nomem, nostack),
        );
    }
    loop {
        hlt();
    }
}

fn trigger_page_fault() -> ! {
    // Use a very unlikely mapped canonical address. Read-only so we don't corrupt memory if it *is* mapped.
    let addr = 0x0000_4000_0000_0000usize as *const u64;
    unsafe {
        core::ptr::read_volatile(addr);
    }
    loop {
        hlt();
    }
}

fn trigger_general_protection_fault() -> ! {
    // Non-canonical address access should trigger #GP before any page walk.
    let addr = 0x0000_8000_0000_0000usize as *const u64;
    unsafe {
        core::ptr::read_volatile(addr);
    }
    loop {
        hlt();
    }
}

pub fn keyboard_alive() -> bool {
    KEYBOARD_ALIVE.load(Ordering::SeqCst)
}

pub fn mouse_alive() -> bool {
    MOUSE_ALIVE.load(Ordering::SeqCst)
}

pub fn storage_alive() -> bool {
    STORAGE_ALIVE.load(Ordering::SeqCst)
}

fn alive_text(alive: bool) -> &'static str {
    if alive { "alive" } else { "dead" }
}

fn set_lang_us(us: bool) {
    LANG_US.store(us, Ordering::SeqCst);
    LANG_TS.store(false, Ordering::SeqCst);
}

fn tr<'a>(de: &'a str, us: &'a str) -> &'a str {
    if LANG_TS.load(Ordering::SeqCst) { crate::ts_lang::lookup(us).unwrap_or(us) }
    else if LANG_US.load(Ordering::SeqCst) { us } else { de }
}

fn setup_line(de: &str, us: &str) {
    console::write_fmt(format_args!("{}\n", tr(de, us)));
}

fn ui_msg_saved() -> &'static str { tr("Gespeichert", "Saved") }
fn ui_msg_save_failed() -> &'static str { tr("Speichern fehlgeschlagen", "Save failed") }
fn ui_msg_save_no_path() -> &'static str { tr("Speichern fehlgeschlagen: kein Pfad", "Save failed: no path") }
fn ui_msg_save_protected() -> &'static str { tr("Speichern fehlgeschlagen: /SYSTEM geschützt", "Save failed: /SYSTEM protected") }
fn ui_msg_copy() -> &'static str { tr("Kopiert", "Copied") }
fn ui_msg_paste() -> &'static str { tr("Eingefügt", "Pasted") }
fn ui_msg_full() -> &'static str { tr("Editor voll", "Editor full") }
fn ui_msg_copying() -> &'static str { tr("Kopieren...", "Copying...") }
fn ui_msg_pasting() -> &'static str { tr("Einfügen...", "Pasting...") }
fn ui_msg_saving() -> &'static str { tr("Speichern...", "Saving...") }

fn cpu_logical_count() -> u32 { cpuhandle::logical_core_count() }

fn cpu_print_core_info() {
    let info = cpuhandle::info();
    console::write_fmt(format_args!("{}\n", tr("CPU-Architektur: x86_64", "CPU architecture: x86_64")));
    console::write_fmt(format_args!("{} {} ({})\n", tr("CPU-Hersteller:", "CPU vendor:"), info.vendor.friendly_name(), cpuhandle::vendor_id_str()));
    if info.brand_len > 0 {
        console::write_fmt(format_args!("{} ", tr("CPU-Modell:", "CPU brand:")));
        for &b in &info.brand[..info.brand_len] {
            if b == 0 { break; }
            console::write_fmt(format_args!("{}", (if b.is_ascii_graphic() || b == b' ' { b } else { b'?' }) as char));
        }
        console::write_fmt(format_args!("\n"));
    }
    match info.hypervisor {
        cpuhandle::HypervisorKind::Qemu | cpuhandle::HypervisorKind::Kvm => {
            console::write_fmt(format_args!("{}\n", tr("QEMU CPU erkannt (:", "QEMU CPU detected (:")));
        }
        cpuhandle::HypervisorKind::VirtualBox => {
            console::write_fmt(format_args!("{}\n", tr("VirtualBox CPU erkannt (:", "VirtualBox CPU detected (:")));
        }
        cpuhandle::HypervisorKind::None => {
            console::write_fmt(format_args!("{}\n", tr("Wow, du testest das Betriebssystem auf echter Hardware?!", "Wow, you are testing this operating system on real hardware?!")));
        }
        _ => {
            console::write_fmt(format_args!("{} {}\n", tr("Hypervisor erkannt:", "Hypervisor detected:"), info.hypervisor.friendly_name()));
        }
    }
    if info.hypervisor_vendor_len > 0 {
        console::write_fmt(format_args!("{} ", tr("Hypervisor-ID:", "Hypervisor ID:")));
        for &b in &info.hypervisor_vendor[..info.hypervisor_vendor_len] {
            if b == 0 { break; }
            console::write_fmt(format_args!("{}", (if b.is_ascii_graphic() || b == b' ' { b } else { b'?' }) as char));
        }
        console::write_fmt(format_args!("\n"));
    }
    console::write_fmt(format_args!("{} {}\n", tr("BSP-APIC-ID:", "BSP APIC ID:"), info.bsp_apic_id));
    console::write_fmt(format_args!("{} {}\n", tr("Verfügbare logische Kerne:", "Available logical cores:"), info.logical_cores));
    console::write_fmt(format_args!("{} {}\n", tr("Multi-Core angefordert:", "Multi-core requested:"), if info.smp_requested { tr("ja", "yes") } else { tr("nein", "no") }));
    console::write_fmt(format_args!("{} {}\n", tr("SMP aktiv:", "SMP enabled:"), if info.smp_enabled { tr("ja", "yes") } else { tr("nein", "no") }));
    console::write_fmt(format_args!("{} {}\n", tr("SMP-Idle bereit:", "SMP idle-ready:"), if crate::smp::ap_idle_ready() { tr("ja", "yes") } else { tr("nein", "no") }));
    console::write_fmt(format_args!("{} {}\n", tr("Aktive Kerne:", "Active cores:"), info.active_cores));
    console::write_fmt(format_args!("GDT: {}\n", crate::gdt::status_text()));
    let pg = crate::paging::info();
    console::write_fmt(format_args!("Paging: {}\n", crate::paging::status_text()));
    console::write_fmt(format_args!("CR3: {:#x}\n", pg.cr3));
    if let Some((percent, charging)) = desktop_battery_status_if_laptop() {
        update_power_save_from_battery(percent, charging);
        console::write_fmt(format_args!("Batterie: {}%{}\n", percent, if charging { " (lädt)" } else { "" }));
        console::write_fmt(format_args!("Stromsparmodus: {}\n", if power_save_mode_active() { "aktiv" } else { "aus" }));
        if power_save_mode_active() {
            console::write_fmt(format_args!("Stromspar-Kerne: Idle/AP-Kerne abgeschaltet, XC/Game-Ticks gedrosselt.\n"));
        }
    } else {
        if desktop_should_show_battery_indicator() {
            console::write_fmt(format_args!("Batterie-Erkennung: aktiv (Provider/VM/ACPI-Suche)\n"));
            console::write_fmt(format_args!("Batterie: Akkuwert noch nicht verfügbar\n"));
            console::write_fmt(format_args!("Stromsparmodus: aus (wartet auf Prozentwert, Warnschwelle 25%)\n"));
        } else {
            console::write_fmt(format_args!("Batterie: echter PC ohne Akku / nicht angezeigt\n"));
            console::write_fmt(format_args!("Stromsparmodus: {}\n", if power_save_mode_active() { "aktiv" } else { "aus" }));
        }
    }
    if info.smp_enabled || crate::smp::ap_idle_ready() {
        console::write_fmt(format_args!("{}\n", tr("Core-Aufgaben:", "Core tasks:")));
        crate::smp::print_core_task_map(info.logical_cores);
    }
    if info.fallback_single_core {
        console::write_fmt(format_args!("{}\n", tr("Warnung: AP-Start ist in diesem Build noch nicht sicher; stabiler Single-Core-Fallback wird benutzt.", "Warning: AP startup is not safe in this build; stable single-core fallback is used.")));
    }
}

fn thermal_status_report() {
    let s = crate::thermal::status();
    console::write_fmt(format_args!("THERMAL - CPU temperature monitor\n"));
    console::write_fmt(format_args!("  Sensor: {}\n", crate::thermal::sensor_name()));
    console::write_fmt(format_args!("  CPU family: {:02X}h\n", s.cpu_family));
    if s.sensor_present {
        console::write_fmt(format_args!("  PCI sensor: {:02X}:{:02X}.{}\n", s.bus, s.slot, s.func));
    }
    if let Some(millic) = s.temperature_millic {
        let tenths = ((millic.max(0) as u32).saturating_add(50)) / 100;
        console::write_fmt(format_args!("  Tctl: {}.{} C ({})\n", tenths / 10, tenths % 10, crate::thermal::level_text()));
    } else {
        console::write_fmt(format_args!("  Tctl: nicht verfuegbar\n"));
    }
    console::write_fmt(format_args!("  Warn/Kritisch/Not-Aus: 90/95/100 C; Not-Aus erst nach 3 bestaetigten Samples\n"));
}

fn kill_process(rest: &str, shell: &mut Shell) {
    let name = rest.trim();
    if name.is_empty() {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>", "Usage: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>")));
        return;
    }

    match name {
        "0" | "kernel" => {
            KERNEL_ALIVE.store(false, Ordering::SeqCst);
            critical_process_bluescreen("kernel");
        }
        "1" | "shell" => {
            SHELL_ALIVE.store(false, Ordering::SeqCst);
            critical_process_bluescreen("shell");
        }
        "2" | "idle" => {
            critical_process_bluescreen("idle");
        }
        "3" | "interrupts" => {
            critical_process_bluescreen("interrupts");
        }
        "4" | "keyboard" => {
            KEYBOARD_ALIVE.store(false, Ordering::SeqCst);
            console::write_fmt(format_args!(
                "killprocess: keyboard wirklich beendet. Tastatur-IRQ wird ab jetzt ignoriert.\n"
            ));
        }
        "5" | "storage" => {
            STORAGE_ALIVE.store(false, Ordering::SeqCst);
            console::write_fmt(format_args!(
                "killprocess: storage wirklich beendet. Naechster Storage-Zugriff erzeugt Bluescreen.\n"
            ));
        }
        "6" | "mouse" => {
            MOUSE_ALIVE.store(false, Ordering::SeqCst);
            interrupts::set_mouse_enabled(false);
            shell.mouse_left_prev = false;
            shell.editor.mouse_left_prev = false;
            console::write_fmt(format_args!("killprocess: mouse beendet/deaktiviert.\n"));
        }
        "7" | "editor" => {
            if shell.mode == ShellMode::Editor {
                shell.editor.reset();
                console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
                console::write_fmt(format_args!("killprocess: editor beendet.\n"));
            } else {
                console::write_fmt(format_args!("killprocess: editor laeuft gerade nicht.\n"));
            }
        }
        _ => {
            console::write_fmt(format_args!(
                "killprocess: unbekannter Prozess '{name}'. Nutze killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>.\n"
            ));
        }
    }
}

fn critical_process_bluescreen(process: &str) -> ! {
    x86_64::instructions::interrupts::disable();
    console::blue_screen();
    console::write_fmt(format_args!("KOSMOS BLUE SCREEN\n"));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("Ein kritischer Kernel-Prozess wurde beendet.\n"));
    console::write_fmt(format_args!("Prozess: {process}\n"));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("System-Watcher: CRITICAL_PROCESS_DIED\n"));
    console::write_fmt(format_args!("Das System wurde angehalten. Bitte manuell neu starten.\n"));

    loop {
        hlt();
    }
}

pub fn kernel_fault_bluescreen(reason: &str) -> ! {
    kernel_fault_bluescreen_with_details(reason, format_args!(""))
}

pub fn kernel_fault_bluescreen_with_details(
    reason: &str,
    details: core::fmt::Arguments<'_>,
) -> ! {
    x86_64::instructions::interrupts::disable();
    console::blue_screen();
    console::write_fmt(format_args!("KOSMOS BLUE SCREEN\n"));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("Ein schwerer Kernel-Fehler wurde erkannt.\n"));
    console::write_fmt(format_args!("Fehler: {reason}\n"));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("Details:\n"));
    console::write_fmt(details);
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("\n"));
    console::write_fmt(format_args!("System-Watcher: KERNEL_FAULT\n"));
    console::write_fmt(format_args!("Das System wurde angehalten. Bitte manuell neu starten.\n"));

    loop {
        hlt();
    }
}

