fn run_krnl(path: &str, shell: &mut Shell) {
    if !path.ends_with(".krnl") {
        console::write_fmt(format_args!("{}\n", tr("Nur .krnl Dateien erlaubt.", "Only .krnl files are allowed.")));
        return;
    }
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

    let mut data = [0u8; SCRIPT_BUF_CAP];
    let len = match storage::read_file(target, &mut data) {
        Ok(v) => v,
        Err(err) => {
            fs_error(err);
            return;
        }
    };

    let text = match core::str::from_utf8(&data[..len]) {
        Ok(t) => t,
        Err(_) => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Header", "Invalid header")));
            return;
        }
    };

    let mut tokens = [""; 256];
    let mut count = 0usize;
    for raw in text.split("//") {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        if count >= tokens.len() {
            console::write_fmt(format_args!("KRNL: zu viele Tokens.\n"));
            return;
        }
        tokens[count] = t;
        count += 1;
    }

    if count < 4 {
        console::write_fmt(format_args!("{}\n", tr("Ungültiger Header", "Invalid header")));
        return;
    }
    if tokens[0] != KRNL_MAGIC {
        console::write_fmt(format_args!("{}\n", tr("Ungültiger Header", "Invalid header")));
        return;
    }
    let rng = match parse_krnl_rng(tokens[1]) {
        Some(v) => v,
        None => {
            console::write_fmt(format_args!("{}\n", tr("Ungültiger Header", "Invalid header")));
            return;
        }
    };
    let mode = tokens[2];
    if mode != "DEF" && mode != "CPU" {
        console::write_fmt(format_args!("{}\n", tr("Ungültiger Header", "Invalid header")));
        return;
    }

    if mode == "CPU" && rng == 3 {
        console::write_fmt(format_args!("KRNL: CPU-Block mit Rng<3> nicht erlaubt.\n"));
        return;
    }

    let old_perms_inf = shell.perms_inf;
    if rng_allows_system_override(rng) {
        shell.perms_inf = true;
    }
    let mut i = 3usize;
    while i < count {
        if mode == "DEF" {
            if !krnl_def_allowed(rng, tokens[i]) {
                console::write_fmt(format_args!("KRNL: Befehl durch Rng blockiert.\n"));
                break;
            }
            match run_krnl_def_token(tokens[i], shell) {
                Ok(stop) => {
                    if stop {
                        break;
                    }
                }
                Err(msg) => {
                    console::write_fmt(format_args!("{msg}\n"));
                    break;
                }
            }
        } else if let Err(msg) = run_cpu_token(tokens[i], rng) {
            console::write_fmt(format_args!("{msg}\n"));
            break;
        }
        i += 1;
    }
    shell.perms_inf = old_perms_inf;
}

fn parse_krnl_rng(token: &str) -> Option<u8> {
    if !(token.starts_with("Rng<") && token.ends_with('>')) {
        return None;
    }
    let inner = &token[4..token.len() - 1];
    match inner {
        "0" => Some(0),
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        "\\" => Some(255),
        _ => None,
    }
}

fn run_cpu_token(cmd: &str, rng: u8) -> Result<(), &'static str> {
    if !krnl_cpu_allowed(rng, cmd) {
        return Err("CPU: Befehl durch Rng blockiert");
    }
    match cmd {
        "NOP" => unsafe { asm!("nop", options(nostack, nomem, preserves_flags)) },
        "HLT" => unsafe { asm!("hlt", options(nostack, nomem)) },
        "STI" => unsafe { asm!("sti", options(nostack, nomem)) },
        "CLI" => unsafe { asm!("cli", options(nostack, nomem)) },
        "INT3" => unsafe { asm!("int3", options(nostack, nomem)) },
        "UD2" => unsafe { asm!("ud2", options(noreturn)) },
        _ => return Err("CPU: unbekannter Befehl"),
    }
    Ok(())
}

fn rng_allows_system_override(rng: u8) -> bool {
    rng == 0 || rng == 1 || rng == 255
}

fn krnl_def_allowed(rng: u8, cmd: &str) -> bool {
    let c = cmd.trim();
    match rng {
        // user level: safe only
        3 => {
            !(c == "reboot"
                || c == "shutdown"
                || c == "crash"
                || c == "bs"
                || c == "bluescreen"
                || c.starts_with("fault ")
                || c.starts_with("killprocess ")
                || c.starts_with("perms ")
                || c == "perms"
                || c.starts_with("enduserprofile")
                || c.starts_with("protecthardware "))
        }
        // dev level: no hard-kill commands
        2 => {
            !(c == "crash"
                || c == "bs"
                || c == "bluescreen"
                || c.starts_with("fault ")
                || c.starts_with("killprocess ")
                || c.starts_with("enduserprofile"))
        }
        // system/kernel/full: DEF unrestricted
        1 | 0 | 255 => true,
        _ => false,
    }
}

fn krnl_cpu_allowed(rng: u8, cmd: &str) -> bool {
    match rng {
        // user: CPU block already denied
        3 => false,
        // dev: harmless only
        2 => matches!(cmd, "NOP" | "HLT"),
        // system: control interrupts but no trap/fault opcodes
        1 => matches!(cmd, "NOP" | "HLT" | "STI" | "CLI"),
        // kernel: debug trap allowed, no guaranteed-fault opcode
        0 => matches!(cmd, "NOP" | "HLT" | "STI" | "CLI" | "INT3"),
        // unrestricted
        255 => matches!(cmd, "NOP" | "HLT" | "STI" | "CLI" | "INT3" | "UD2"),
        _ => false,
    }
}

fn run_krnl_def_token(cmd: &str, shell: &mut Shell) -> Result<bool, &'static str> {
    let line = cmd.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(false);
    }

    if let Some(text) = line.strip_prefix("PRINT ") {
        print_with_substitutions(text, shell);
        return Ok(false);
    }
    if let Some(rest) = line.strip_prefix("SET ") {
        let mut parts = rest.splitn(2, ' ');
        let name = parts.next().unwrap_or("").trim();
        let value = parts.next().unwrap_or("").trim();
        if name.is_empty() || value.is_empty() {
            return Err("KRNL DEF: Nutzung SET <name> <wert>");
        }
        if !is_valid_var_name(name) {
            return Err("KRNL DEF: ungültiger Variablenname");
        }
        if value.len() > RAM_VAR_VALUE_MAX {
            return Err("KRNL DEF: Wert zu lang");
        }
        if set_ram_var_value(shell, name, value) {
            return Ok(false);
        }
        return Err("KRNL DEF: konnte Variable nicht setzen");
    }
    if let Some(rest) = line.strip_prefix("ADD ") {
        return krnl_def_math_assign(shell, rest, true).map(|_| false);
    }
    if let Some(rest) = line.strip_prefix("SUB ") {
        return krnl_def_math_assign(shell, rest, false).map(|_| false);
    }
    if let Some(name) = line.strip_prefix("PRNVAR ") {
        let key = name.trim();
        if key.is_empty() {
            return Err("KRNL DEF: Nutzung PRNVAR <name>");
        }
        if let Some(value) = get_ram_var(shell, key) {
            console::write_fmt(format_args!("{value}\n"));
            return Ok(false);
        }
        return Err("KRNL DEF: Variable nicht gefunden");
    }
    if line == "EXIT" {
        return Ok(true);
    }
    if let Some(code) = line.strip_prefix("EXIT ") {
        if code.trim().parse::<i32>().is_err() {
            return Err("KRNL DEF: EXIT-Code ungültig");
        }
        return Ok(true);
    }

    if run_script_command(line, shell) {
        return Ok(true);
    }
    Ok(false)
}

fn krnl_def_math_assign(shell: &mut Shell, rest: &str, add: bool) -> Result<(), &'static str> {
    let mut parts = rest.splitn(2, ' ');
    let name = parts.next().unwrap_or("").trim();
    let rhs_token = parts.next().unwrap_or("").trim();
    if name.is_empty() || rhs_token.is_empty() {
        return Err("KRNL DEF: Nutzung ADD/SUB <name> <wert|var>");
    }
    if !is_valid_var_name(name) {
        return Err("KRNL DEF: ungültiger Variablenname");
    }

    let left_s = get_ram_var(shell, name).ok_or("KRNL DEF: Zielvariable nicht gefunden")?;
    let left = parse_decimal(left_s).map_err(|_| "KRNL DEF: Zielvariable ist keine Zahl")?;
    let right_s = get_ram_var(shell, rhs_token).unwrap_or(rhs_token);
    let right = parse_decimal(right_s).map_err(|_| "KRNL DEF: rechter Wert ist keine Zahl")?;

    let result = if add { left + right } else { left - right };
    let mut out = [0u8; 64];
    let number = number_to_ascii(result, &mut out).ok_or("KRNL DEF: Ergebnisfehler")?;
    if !set_ram_var_value(shell, name, number) {
        return Err("KRNL DEF: konnte Ergebnis nicht setzen");
    }
    Ok(())
}

fn store_run_resume(shell: &mut Shell, script: &str, next_pc: usize) {
    let bytes = script.as_bytes();
    let take = bytes.len().min(RUN_RESUME_CAP);
    shell.run_resume_data.fill(0);
    shell.run_resume_data[..take].copy_from_slice(&bytes[..take]);
    shell.run_resume_len = take;
    shell.run_resume_pc = next_pc;
    shell.run_resume_active = true;
}

fn clear_run_resume(shell: &mut Shell) {
    shell.run_resume_active = false;
    shell.run_resume_len = 0;
    shell.run_resume_pc = 0;
    shell.run_resume_data.fill(0);
    shell.run_goto_pending = false;
    shell.run_goto_target = 0;
}

fn resume_run_script(shell: &mut Shell) {
    if !shell.run_resume_active || shell.run_resume_len == 0 {
        clear_run_resume(shell);
        return;
    }

    let saved_len = shell.run_resume_len.min(RUN_RESUME_CAP);
    let saved_pc = shell.run_resume_pc;
    let mut saved_script = [0u8; RUN_RESUME_CAP];
    saved_script[..saved_len].copy_from_slice(&shell.run_resume_data[..saved_len]);
    clear_run_resume(shell);

    let script = match core::str::from_utf8(&saved_script[..saved_len]) {
        Ok(s) => s,
        Err(_) => {
            console::write_fmt(format_args!("run: Resume-Daten ungültig.\n"));
            return;
        }
    };

    let mut line_starts = [0usize; MAX_SCRIPT_LINES];
    let mut line_ends = [0usize; MAX_SCRIPT_LINES];
    let mut line_count = 0usize;
    collect_script_lines(script, &mut line_starts, &mut line_ends, &mut line_count);

    let mut label_ids = [0usize; MAX_SCRIPT_LABELS];
    let mut label_line_idx = [0usize; MAX_SCRIPT_LABELS];
    let mut label_count = 0usize;
    collect_script_labels(
        script,
        &line_starts,
        &line_ends,
        line_count,
        &mut label_ids,
        &mut label_line_idx,
        &mut label_count,
    );

    let mut pc = saved_pc.min(line_count);

    while pc < line_count {
        if run_abort_requested() {
            console::write_fmt(format_args!("run: abgebrochen (Ctrl+C).\n"));
            clear_run_abort_request();
            break;
        }

        let line = script_line_trimmed(script, line_starts[pc], line_ends[pc]);
        if line.is_empty() || line.starts_with('#') {
            pc += 1;
            continue;
        }

        let (_, cmd) = split_script_label(line);
        if cmd.is_empty() || cmd.starts_with('#') {
            pc += 1;
            continue;
        }

        if cmd == "goto" {
            console::write_fmt(format_args!("run: Nutzung: goto <NUM>\n"));
            break;
        }
        if let Some(target_raw) = cmd.strip_prefix("goto ") {
            let target = match parse_label_id(target_raw.trim()) {
                Some(v) => v,
                None => {
                    console::write_fmt(format_args!("run: goto braucht eine gültige Zahl.\n"));
                    break;
                }
            };
            if let Some(target_idx) = find_script_label(target, &label_ids, &label_line_idx, label_count)
            {
                pc = target_idx;
                continue;
            }
            console::write_fmt(format_args!("run: Label {target} nicht gefunden.\n"));
            break;
        }
        if cmd == "end" {
            break;
        }

        if run_script_command(cmd, shell) {
            break;
        }
        if let Some(target) = take_run_goto(shell) {
            if let Some(target_idx) = find_script_label(target, &label_ids, &label_line_idx, label_count)
            {
                pc = target_idx;
                continue;
            }
            console::write_fmt(format_args!("run: Label {target} nicht gefunden.\n"));
            break;
        }
        if shell.awaiting_ramvar_input {
            store_run_resume(shell, script, pc.saturating_add(1));
            break;
        }
        pc += 1;
    }
}

fn collect_script_lines(
    script: &str,
    starts: &mut [usize; MAX_SCRIPT_LINES],
    ends: &mut [usize; MAX_SCRIPT_LINES],
    count: &mut usize,
) {
    let bytes = script.as_bytes();
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        let is_end = i == bytes.len() || bytes[i] == b'\n';
        if is_end {
            if *count < MAX_SCRIPT_LINES {
                starts[*count] = line_start;
                ends[*count] = i;
                *count += 1;
            }
            line_start = i.saturating_add(1);
        }
        i += 1;
    }
}

fn collect_script_labels(
    script: &str,
    starts: &[usize; MAX_SCRIPT_LINES],
    ends: &[usize; MAX_SCRIPT_LINES],
    line_count: usize,
    label_ids: &mut [usize; MAX_SCRIPT_LABELS],
    label_line_idx: &mut [usize; MAX_SCRIPT_LABELS],
    label_count: &mut usize,
) {
    let mut i = 0usize;
    while i < line_count {
        let line = script_line_trimmed(script, starts[i], ends[i]);
        if !line.is_empty() && !line.starts_with('#') {
            if let (Some(label), _) = split_script_label(line) {
                if *label_count < MAX_SCRIPT_LABELS {
                    label_ids[*label_count] = label;
                    label_line_idx[*label_count] = i;
                    *label_count += 1;
                }
            }
        }
        i += 1;
    }
}

fn script_line_trimmed(script: &str, start: usize, end: usize) -> &str {
    script[start..end].trim_end_matches('\r').trim()
}

fn split_script_label(line: &str) -> (Option<usize>, &str) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    if i == 0 {
        return (None, line);
    }
    if i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return (None, line);
    }

    let label = parse_label_id(&line[..i]);
    let cmd = line[i..].trim_start();
    (label, cmd)
}

fn parse_label_id(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.as_bytes().iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<usize>().ok()
}

fn find_script_label(
    target: usize,
    label_ids: &[usize; MAX_SCRIPT_LABELS],
    label_line_idx: &[usize; MAX_SCRIPT_LABELS],
    label_count: usize,
) -> Option<usize> {
    let mut i = 0usize;
    while i < label_count {
        if label_ids[i] == target {
            return Some(label_line_idx[i]);
        }
        i += 1;
    }
    None
}

fn run_script_command(input: &str, shell: &mut Shell) -> bool {
    if input == "tetris" || input.starts_with("edt ") || input == "edt" {
        console::write_fmt(format_args!(
            "run: interaktive Befehle (tetris/edt) sind in .run deaktiviert.\n"
        ));
        return false;
    }
    if input.starts_with("killprocess ") {
        console::write_fmt(format_args!(
            "run: killprocess ist in .run deaktiviert.\n"
        ));
        return false;
    }
    if input == "enduserprofile" || input.starts_with("enduserprofile ") {
        console::write_fmt(format_args!(
            "run: enduserprofile ist in .run deaktiviert.\n"
        ));
        return false;
    }

    if input == "end" {
        return true;
    }
    if input == "goto" {
        console::write_fmt(format_args!("run: Nutzung: goto <NUM>\n"));
        return false;
    }
    if let Some(target_raw) = input.strip_prefix("goto ") {
        let target = match parse_label_id(target_raw.trim()) {
            Some(v) => v,
            None => {
                console::write_fmt(format_args!("run: goto braucht eine gültige Zahl.\n"));
                return false;
            }
        };
        shell.run_goto_pending = true;
        shell.run_goto_target = target;
        return false;
    }
    if input == "timeout" {
        console::write_fmt(format_args!("run: Nutzung: timeout <ms>\n"));
        return false;
    }
    if let Some(ms_raw) = input.strip_prefix("timeout ") {
        let ms = match ms_raw.trim().parse::<u32>() {
            Ok(v) => v,
            Err(_) => {
                console::write_fmt(format_args!("run: timeout braucht eine Zahl in ms.\n"));
                return false;
            }
        };
        timeout_ms(ms);
        return false;
    }

    if input == "help" {
        console::write_fmt(format_args!("Verfügbare Befehle:\n"));
        console::write_fmt(format_args!("  help               - zeigt diese Hilfe\n"));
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
        console::write_fmt(format_args!("  battery             - echten Akku-/Stromstatus anzeigen\n  thermal / temp      - CPU-Tctl/Sensorstatus anzeigen\n  ntw / ntw status / pci - Ethernet-/PCI-Diagnose anzeigen\n  ntw rescan          - PCI-Ethernet-Suche sofort neu starten\n  network / net       - KosmOS-Protokollkernstatus anzeigen\n  dhcp                - DHCP-Konfiguration neu starten\n  dns <host>          - IPv4-Adresse per DNS aufloesen\n  ping <IPv4>         - ICMP-Echo senden\n  http <url>          - HTTP/HTTPS als RAW laden\n  https test <host>   - TLS 1.3 + Zertifikat + HTTPS GET testen\n  raw / parse         - Rohantwort / danach Parser-Ausgabe\n  webstatus           - Zustand der HTTP-Pipeline\n"));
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
        return false;
    }

    if input == "start multicore" {
        if cpuhandle::start_multicore_now() {
            console::write_fmt(format_args!("{}\n", tr("start multicore: CPU-Kerne gestartet und Aufgaben zugewiesen.", "start multicore: CPU cores started and tasks assigned.")));
        } else {
            console::write_fmt(format_args!("{} {}\n", tr("start multicore: Start nicht möglich:", "start multicore: start not possible:"), cpuhandle::smp_last_error_text()));
        }
        cpu_print_core_info();
        return false;
    }
    if (input == "shutdown multicore" || input.eq_ignore_ascii_case("shutdown PC/multicore")) {
        if cpuhandle::shutdown_multicore_now() {
            console::write_fmt(format_args!("{}\n", tr("shutdown multicore: Multi-Core gestoppt.", "shutdown multicore: multi-core stopped.")));
        } else {
            console::write_fmt(format_args!("{}\n", tr("shutdown multicore: Multi-Core war nicht aktiv.", "shutdown multicore: multi-core was not active.")));
        }
        cpu_print_core_info();
        return false;
    }
    if input == "cores" || input == "cpu cores" {
        cpu_print_core_info();
        return false;
    }
    if input == "installdir" || input == "installdir list" {
        install_dir_cmd(shell, "list");
        return false;
    }
    if let Some(rest) = input.strip_prefix("installdir ") {
        install_dir_cmd(shell, rest);
        return false;
    }
    if input == "about" {
        console::write_fmt(format_args!("KosmOS v7\n"));
        console::write_fmt(format_args!("------------------------------\n"));
        console::write_fmt(format_args!(
            "KosmOS v7 ist ein experimentelles Hobby-Betriebssystem, komplett in Rust gebaut.\n"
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
        return false;
    }
    if input == "intro" {
        print_intro_text();
        return false;
    }
    if input == "clear cache" {
        clear_cache_cmd();
        return false;
    }
    if input == "clear" || input == "clear console" {
        console::clear_screen();
        return false;
    }
    if input == "explorer" {
        console::write_fmt(format_args!("Explorer (safe mode):\n"));
        fs_ls(None, shell);
        return false;
    }
    if input == "fs ls" {
        fs_ls(None, shell);
        return false;
    }
    if let Some(path) = input.strip_prefix("fs ls ") {
        fs_ls(Some(path), shell);
        return false;
    }
    if input == "fs pwd" {
        fs_pwd(shell);
        return false;
    }
    if input == "storage left" || input == "fs free" || input == "disk free" {
        storage_left_cmd();
        return false;
    }
    if input == "storage left" {
        storage_left_cmd();
        return false;
    }
    if let Some(path) = input.strip_prefix("fs cd ") {
        fs_cd(path, shell);
        return false;
    }
    if let Some(path) = input.strip_prefix("fs mkdir ") {
        fs_mkdir(path, shell);
        return false;
    }
    if let Some(rest) = input.strip_prefix("fs write ") {
        fs_write(rest, shell);
        return false;
    }
    if let Some(rest) = input.strip_prefix("fs copy ") {
        fs_copy(rest, shell);
        return false;
    }
    if let Some(rest) = input.strip_prefix("fs move ") {
        fs_move(rest, shell);
        return false;
    }
    if let Some(rest) = input.strip_prefix("fs rename ") {
        fs_move(rest, shell);
        return false;
    }
    if let Some(path) = input.strip_prefix("fs delf ") {
        fs_delf(path, shell);
        return false;
    }
    if let Some(path) = input.strip_prefix("fs delfol ") {
        fs_delfol(path, shell);
        return false;
    }
    if let Some(path) = input.strip_prefix("restore ") {
        fs_restore(path, shell);
        return false;
    }
    if input == "restore" {
        console::write_fmt(format_args!("{}", tr("Nutzung: restore <pfad>\n", "Usage: restore <path>\n")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("setramvar ") {
        set_ram_var(shell, rest);
        return false;
    }
    if input == "setramvar" {
        console::write_fmt(format_args!("{}", tr("Nutzung: setramvar <name> <wert>\n", "Usage: setramvar <name> <value>\n")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("if ") {
        run_if(rest, shell);
        return shell.mode == ShellMode::Editor;
    }
    if input == "if" {
        console::write_fmt(format_args!("{}", tr("Nutzung: if [not] <name> = <wert> <befehl> [else <befehl>]\n", "Usage: if [not] <name> = <value> <command> [else <command>]\n")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("loop ") {
        run_loop(rest, shell);
        return shell.mode == ShellMode::Editor;
    }
    if input == "loop" {
        console::write_fmt(format_args!("{}", tr("Nutzung: loop <count> <befehl>\n", "Usage: loop <count> <command>\n")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("maths ") {
        maths_cmd(shell, rest);
        return false;
    }
    if input == "maths" {
        console::write_fmt(format_args!("{}", tr("Nutzung: maths <zahl> <op> <zahl>\n", "Usage: maths <num> <op> <num>\n")));
        return false;
    }
    if let Some(path) = input.strip_prefix("run ") {
        if !protect::allow_scripts() {
            console::write_fmt(format_args!("{}", tr("run: durch protecthardware ram deaktiviert.\n", "run: disabled by protecthardware RAM setting.\n")));
        } else if is_xc_path(path) {
            run_xc_file(path, shell);
        } else {
            run_script(path, shell);
        }
        return false;
    }
    if let Some(path) = input.strip_prefix("gui xc ") {
        let _ = path;
        console::write_fmt(format_args!("gui xc ist nur im Desktop-Modus verfuegbar.\n"));
        return false;
    }
    if let Some(path) = input.strip_prefix("xc ") {
        run_xc_file(path, shell);
        return false;
    }
    if input.starts_with("krnl ") {
        console::write_fmt(format_args!("{}\n", tr("krnl: vorübergehend deaktiviert.", "krnl: temporarily disabled.")));
        return false;
    }
    if let Some(path) = input.strip_prefix("load ") {
        if !protect::allow_scripts() {
            console::write_fmt(format_args!("{}", tr("load: durch protecthardware ram deaktiviert.\n", "load: disabled by protecthardware RAM setting.\n")));
        } else if is_xc_path(path) {
            run_xc_file(path, shell);
        } else {
            run_script(path, shell);
        }
        return false;
    }
    if input == "xc" {
        console::write_fmt(format_args!("Nutzung: xc <datei.xc>\n"));
        return false;
    }
    if input == "run" {
        console::write_fmt(format_args!("{}", tr("Nutzung: run <datei.run|datei.xc>\n", "Usage: run <file.run|file.xc>\n")));
        return false;
    }
    if input == "krnl" {
        console::write_fmt(format_args!("{}\n", tr("krnl: vorübergehend deaktiviert.", "krnl: temporarily disabled.")));
        return false;
    }
    if input == "load" {
        console::write_fmt(format_args!("{}", tr("Nutzung: load <datei.run|datei.xc>\n", "Usage: load <file.run|file.xc>\n")));
        return false;
    }
    if let Some(path) = input.strip_prefix("edt ") {
        if !protect::allow_editor() {
            console::write_fmt(format_args!("edt: durch protecthardware ram deaktiviert.\n"));
            return false;
        }
        if editor_open(path, shell) {
            shell.mode = ShellMode::Editor;
            shell.len = 0;
            shell.buffer.fill(0);
            return true;
        }
        return false;
    }
    if input == "edt" {
        console::write_fmt(format_args!("{}", tr("Nutzung: edt <pfad>\n", "Usage: edt <path>\n")));
        return false;
    }
    if input == "mouse enable" {
        interrupts::set_mouse_enabled(true);
        console::write_fmt(format_args!("{}\n", tr("Maus aktiviert.", "Mouse enabled.")));
        return false;
    }
    if input == "mouse disable" {
        interrupts::set_mouse_enabled(false);
        console::write_fmt(format_args!("{}\n", tr("Maus deaktiviert.", "Mouse disabled.")));
        return false;
    }
    if input == "shellonly" {
        save_start_mode_shell_only(true);
        console::write_fmt(format_args!("{}\n", tr("Startmodus gespeichert: Shell-only. Wechsle sofort.", "Start mode saved: Shell-only. Switching now.")));
        console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
        return false;
    }
    if input == "desktopmode" {
        save_start_mode_shell_only(false);
        console::write_fmt(format_args!("{}\n", tr("Startmodus gespeichert: Desktop. Wechsle sofort.", "Start mode saved: Desktop. Switching now.")));
        shell.mode = ShellMode::Desktop;
        return true;
    }
    if input == "tetris" {
        shell.mode = ShellMode::Tetris;
        shell.tetris.reset();
        return true;
    }
    if let Some(mode) = input.strip_prefix("perms ") {
        perms_cmd(mode, shell);
        return false;
    }
    if input == "perms" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: perms <nom|inf|inf yes>", "Usage: perms <nom|inf|inf yes>")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("enduserprofile ") {
        enduserprofile_cmd(rest, shell);
        return false;
    }
    if input == "enduserprofile" {
        enduserprofile_cmd("", shell);
        return false;
    }
    if let Some(colors) = input.strip_prefix("color ") {
        terminal_color_cmd(colors);
        return false;
    }
    if input == "color" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: color <fg><bg> (z.B. color 0F)", "Usage: color <fg><bg> (e.g. color 0F)")));
        return false;
    }
    if let Some(style) = input.strip_prefix("font ") {
        font_cmd(style);
        return false;
    }
    if input == "font" {
        console::write_fmt(format_args!(
            "Nutzung: font <terminal|classic|bold|extrabold|sans|pixel|binary>\n"
        ));
        return false;
    }
    if let Some(text) = input.strip_prefix("hash ").or_else(|| input.strip_prefix("HASH ")) {
        hash_cmd(text);
        return false;
    }
    if input == "hash" || input == "HASH" {
        console::write_fmt(format_args!("Nutzung: HASH <text>\n"));
        return false;
    }
    if input == "sound" {
        console::write_fmt(format_args!("Sound: PC-Speaker, volume={}%, requires attached buzzer\n",crate::snddrv::volume()));return false;
    }
    if let Some(v)=input.strip_prefix("volume ") {
        if let Ok(n)=v.trim().parse::<u8>(){crate::snddrv::set_volume(n);crate::snddrv::persist_volume();}return false;
    }
    if let Some(s)=input.strip_prefix("sound ") {let _=crate::snddrv::named(s);return false;}
    if input == "ntw rescan" {
        let found = crate::ntwdrv::rescan();
        if found && crate::ntwdrv::packet_io_ready(){crate::networkhandle::dhcp_restart();}
        console::write_fmt(format_args!("Ethernet PCI rescan: {}\n", if found { "Controller erkannt" } else { "noch kein Controller gefunden" }));
        crate::ntwdrv::status_report();
        return false;
    }
    if input == "ntw" || input == "ntw status" || input == "pci" || input == "pci status" {
        crate::ntwdrv::status_report();
        return false;
    }
    if input == "network" || input == "net" {
        crate::networkhandle::status_report();
        return false;
    }
    if input == "dhcp" {
        crate::webaccess::reset();
        crate::networkhandle::dhcp_restart();
        console::write_fmt(format_args!("DHCP neu gestartet. Status mit 'network' pruefen.\n"));
        return false;
    }
    if let Some(host) = input.strip_prefix("dns ") {
        let host = host.trim();
        if host.is_empty() {
            console::write_fmt(format_args!("Nutzung: dns <hostname>\n"));
        } else if crate::networkhandle::dns_begin(host) {
            console::write_fmt(format_args!("DNS gestartet: {}\n", host));
        } else {
            console::write_fmt(format_args!("DNS konnte nicht gestartet werden.\n"));
        }
        return false;
    }
    if input == "dns" {
        console::write_fmt(format_args!("Nutzung: dns <hostname>\n"));
        return false;
    }
    if let Some(target) = input.strip_prefix("ping ") {
        let target = target.trim();
        match crate::networkhandle::parse_ipv4_text(target) {
            Some(ip) if crate::networkhandle::ping_start(ip) => console::write_fmt(format_args!("ICMP Echo gesendet an {}\n", target)),
            Some(_) => console::write_fmt(format_args!("Ping konnte nicht gesendet werden (DHCP/ARP noch nicht bereit?).\n")),
            None => console::write_fmt(format_args!("ping erwartet aktuell eine IPv4-Adresse, z.B. ping 1.1.1.1\n")),
        }
        return false;
    }
    if input == "ping" {
        console::write_fmt(format_args!("Nutzung: ping <IPv4>\n"));
        return false;
    }
    if let Some(url) = input.strip_prefix("http ") {
        let url = url.trim();
        if crate::webaccess::start(url) {
            console::write_fmt(format_args!("WebAccess gestartet: {}\nRAW bleibt unveraendert; danach 'raw' bzw. 'parse'.\n", url));
        } else {
            let mut err = [0u8; 96];
            let n = crate::webaccess::error_copy(&mut err);
            console::write_fmt(format_args!("WebAccess Start: {}\n", core::str::from_utf8(&err[..n]).unwrap_or("Fehler")));
        }
        return false;
    }
    if let Some(host) = input.strip_prefix("https test ") {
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
        return false;
    }
    if input == "https" || input == "https test" {
        console::write_fmt(format_args!("Nutzung: https test <hostname>\nBeispiel: https test example.com\n"));
        return false;
    }
    if input == "http" {
        console::write_fmt(format_args!("Nutzung: http <http:// oder https:// URL>\nBeispiel: http https://example.com/\n"));
        return false;
    }
    if input == "raw" {
        crate::webaccess::print_raw();
        return false;
    }
    if input == "parse" {
        let _ = crate::webaccess::parse_now();
        crate::webaccess::print_parsed();
        return false;
    }
    if input == "webstatus" {
        let m = crate::webaccess::meta();
        let e=crate::browser_engine::stats();
        console::write_fmt(format_args!("WebAccess: {} | raw={} B | parsed={} | HTTP={} | body={} B\n", crate::webaccess::state_text(), crate::webaccess::raw_len(), m.parsed, m.status_code, m.body_len));
        console::write_fmt(format_args!("BrowserEngine: DOM nodes={} attrs={} CSS rules={} decls={} scripts={} KosmJS={} cookies={}{}\n",e.nodes,e.attrs,e.css_rules,e.css_decls,e.scripts,e.js_executed,crate::cookies::count(),if e.truncated{" TRUNCATED"}else{""}));
        return false;
    }
    if input == "thermal" || input == "temp" {
        thermal_status_report();
        return false;
    }
    if input == "logo" {
        console::clear_screen();
        show_kernel_banner_green();
        move_cursor_below_banner();
        return false;
    }
    if let Some(lang) = input.strip_prefix("language ") {
        language_cmd(lang, shell);
        return false;
    }
    if input == "language" {
        console::write_fmt(format_args!(
            "{}\n",
            tr("Nutzung: language <DE|US|TS>", "Usage: language <DE|US|TS>")
        ));
        return false;
    }
    if let Some(target) = input.strip_prefix("ch ") {
        check_component_cmd(target);
        return false;
    }
    if input == "ch" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: ch <ramdisk|cpu|storage>", "Usage: ch <ramdisk|cpu|storage>")));
        return false;
    }
    if input == "protecthardware settings" {
        print_protect_settings();
        return false;
    }
    if let Some(rest) = input.strip_prefix("protecthardware ") {
        protecthardware_cmd(rest);
        return false;
    }
    if input == "protecthardware" {
        protecthardware_usage();
        return false;
    }
    if let Some(rest) = input.strip_prefix("killprocess ") {
        kill_process(rest, shell);
        return false;
    }
    if input == "killprocess" {
        console::write_fmt(format_args!("{}\n", tr("Nutzung: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>", "Usage: killprocess <kernel|shell|editor|mouse|keyboard|storage|interrupts|idle>")));
        return false;
    }
    if let Some(rest) = input.strip_prefix("fault ") {
        fault_cmd(rest);
        return false;
    }
    if input == "fault" {
        fault_usage();
        return false;
    }
    if input == "crash" || input == "bs" || input == "bluescreen" {
        kernel_fault_bluescreen("MANUAL_TEST_CRASH");
    }
    if let Some(text) = input.strip_prefix("print ") {
        print_with_substitutions(text, shell);
        return false;
    }
    if input == "reboot" {
        reboot();
    }
    if input == "futrodiag" || input == "hwdiag" || input == "diskdiag" {
        crate::storage::futro_safe_diagnostic_report();
        return true;
    }
    if input == "shutdown" {
        shutdown();
    }

    if LANG_US.load(Ordering::SeqCst) {
        console::write_fmt(format_args!("Unknown command: {input}\n"));
    } else {
        console::write_fmt(format_args!("Unbekannter Befehl: {input}\n"));
    }
    false
}

fn set_ram_var(shell: &mut Shell, value: &str) {
    let mut parts = value.trim().splitn(2, ' ');
    let name = parts.next().unwrap_or("").trim();
    let raw_value = parts.next().unwrap_or("").trim();
    if name.is_empty() || raw_value.is_empty() {
        console::write_fmt(format_args!("Nutzung: setramvar <name> <wert>\n"));
        return;
    }
    if !is_valid_var_name(name) {
        console::write_fmt(format_args!("setramvar: ungültiger Name.\n"));
        return;
    }
    if raw_value == "%input%" {
        shell.awaiting_ramvar_input = true;
        shell.pending_ramvar_name.fill(0);
        let name_bytes = name.as_bytes();
        shell.pending_ramvar_name[..name_bytes.len()].copy_from_slice(name_bytes);
        shell.pending_ramvar_name_len = name_bytes.len();
        console::write_fmt(format_args!(
            "setramvar: Eingabe für {name} erwartet. Bitte Wert eingeben und Enter druecken.\n"
        ));
        return;
    }

    let mut expanded = [0u8; SUBST_OUT_MAX];
    let expanded_value = match expand_substitutions(shell, raw_value, &mut expanded) {
        Some(v) => v,
        None => return,
    };
    if expanded_value.len() > RAM_VAR_VALUE_MAX {
        console::write_fmt(format_args!(
            "setramvar: Wert zu lang (max {} Zeichen).\n",
            RAM_VAR_VALUE_MAX
        ));
        return;
    }

    if set_ram_var_value(shell, name, expanded_value) {
        console::write_fmt(format_args!("RAM-Variable gesetzt: {name}={expanded_value}\n"));
    }
}

fn apply_pending_ramvar_input(shell: &mut Shell, value: &str) {
    if !shell.awaiting_ramvar_input || shell.pending_ramvar_name_len == 0 {
        shell.awaiting_ramvar_input = false;
        shell.pending_ramvar_name_len = 0;
        shell.pending_ramvar_name.fill(0);
        return;
    }

    let mut name_buf = [0u8; RAM_VAR_NAME_MAX];
    let name_len = shell.pending_ramvar_name_len.min(RAM_VAR_NAME_MAX);
    name_buf[..name_len].copy_from_slice(&shell.pending_ramvar_name[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len]).unwrap_or("");
    let trimmed_value = value.trim();
    if trimmed_value.len() > RAM_VAR_VALUE_MAX {
        console::write_fmt(format_args!(
            "setramvar: Wert zu lang (max {} Zeichen).\n",
            RAM_VAR_VALUE_MAX
        ));
    } else if set_ram_var_value(shell, name, trimmed_value) {
        console::write_fmt(format_args!("RAM-Variable gesetzt: {name}={trimmed_value}\n"));
    }

    shell.awaiting_ramvar_input = false;
    shell.pending_ramvar_name_len = 0;
    shell.pending_ramvar_name.fill(0);
}

fn set_ram_var_value(shell: &mut Shell, name: &str, value: &str) -> bool {
    let idx = match find_ram_var(shell, name).or_else(|| first_free_ram_var(shell)) {
        Some(i) => i,
        None => {
            console::write_fmt(format_args!("setramvar: keine freien RAM-Variablen mehr.\n"));
            return false;
        }
    };

    let name_bytes = name.as_bytes();
    shell.ram_var_names[idx].fill(0);
    shell.ram_var_names[idx][..name_bytes.len()].copy_from_slice(name_bytes);
    shell.ram_var_name_lens[idx] = name_bytes.len();

    let val_bytes = value.as_bytes();
    shell.ram_var_values[idx].fill(0);
    shell.ram_var_values[idx][..val_bytes.len()].copy_from_slice(val_bytes);
    shell.ram_var_value_lens[idx] = val_bytes.len();
    true
}

fn run_if(rest: &str, shell: &mut Shell) {
    let trimmed = rest.trim();
    let (negated, expr) = if let Some(rem) = trimmed.strip_prefix("not ") {
        (true, rem.trim())
    } else {
        (false, trimmed)
    };

    let mut parts = expr.splitn(4, ' ');
    let left = parts.next().unwrap_or("").trim();
    let op = parts.next().unwrap_or("").trim();
    let right = parts.next().unwrap_or("").trim();
    let cmd_all = parts.next().unwrap_or("").trim();
    if left.is_empty() || op.is_empty() || right.is_empty() || cmd_all.is_empty() {
        console::write_fmt(format_args!("Nutzung: if [not] <name> = <wert> <befehl> [else <befehl>]\n"));
        return;
    }
    if op != "=" {
        console::write_fmt(format_args!("if: nur '=' wird unterstuetzt.\n"));
        return;
    }

    let mut left_buf = [0u8; RAM_VAR_VALUE_MAX];
    let left_value = {
        let resolved = resolve_if_token(shell, left);
        let bytes = resolved.as_bytes();
        let take = bytes.len().min(left_buf.len());
        left_buf[..take].copy_from_slice(&bytes[..take]);
        core::str::from_utf8(&left_buf[..take]).unwrap_or("")
    };
    let mut right_buf = [0u8; SUBST_OUT_MAX];
    let right_expanded = match expand_substitutions(shell, right, &mut right_buf) {
        Some(v) => v,
        None => return,
    };
    let right_value = resolve_if_token(shell, right_expanded);

    let (then_cmd, else_cmd) = if let Some((a, b)) = split_once_cmd_all(cmd_all, " else ") {
        (a.trim(), Some(b.trim()))
    } else {
        (cmd_all, None)
    };

    if then_cmd.is_empty() {
        console::write_fmt(format_args!("if: Befehl vor 'else' fehlt.\n"));
        return;
    }
    if let Some(else_part) = else_cmd {
        if else_part.is_empty() {
            console::write_fmt(format_args!("if: Befehl nach 'else' fehlt.\n"));
            return;
        }
    }

    let cond = left_value == right_value;
    if cond ^ negated {
        let _ = run_script_command(then_cmd, shell);
    } else if let Some(else_part) = else_cmd {
        let _ = run_script_command(else_part, shell);
    }
}

fn split_once_cmd_all<'a>(input: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    input.find(needle).map(|idx| (&input[..idx], &input[idx + needle.len()..]))
}

fn run_loop(rest: &str, shell: &mut Shell) {
    let mut parts = rest.trim().splitn(2, ' ');
    let count_raw = parts.next().unwrap_or("");
    let cmd = parts.next().unwrap_or("").trim();
    if count_raw.is_empty() || cmd.is_empty() {
        console::write_fmt(format_args!("Nutzung: loop <count> <befehl>\n"));
        return;
    }

    let count = match count_raw.parse::<usize>() {
        Ok(n) => n,
        Err(_) => {
            console::write_fmt(format_args!("loop: ungültige Zahl.\n"));
            return;
        }
    };
    let max_count = MAX_LOOP_COUNT;
    if count > max_count {
        console::write_fmt(format_args!("loop: max {} erlaubt.\n", max_count));
        return;
    }

    let mut i = 0usize;
    while i < count {
        if run_abort_requested() {
            break;
        }
        if run_script_command(cmd, shell) {
            break;
        }
        if shell.run_goto_pending {
            break;
        }
        if shell.awaiting_ramvar_input {
            break;
        }
        i += 1;
    }
}

fn request_run_abort() {
    RUN_ABORT_REQUESTED.store(true, Ordering::SeqCst);
}

fn clear_run_abort_request() {
    RUN_ABORT_REQUESTED.store(false, Ordering::SeqCst);
}

fn run_abort_requested() -> bool {
    RUN_ABORT_REQUESTED.load(Ordering::SeqCst)
}

fn timeout_ms(ms: u32) {
    // Coarse delay for .run scripts on bare metal.
    let mut i = 0u32;
    while i < ms {
        let mut inner = 0u32;
        while inner < 30_000 {
            core::hint::spin_loop();
            inner += 1;
        }
        if run_abort_requested() {
            break;
        }
        i += 1;
    }
}

fn take_run_goto(shell: &mut Shell) -> Option<usize> {
    if !shell.run_goto_pending {
        return None;
    }
    shell.run_goto_pending = false;
    Some(shell.run_goto_target)
}

fn maths_cmd(shell: &Shell, rest: &str) {
    match maths_eval(shell, rest) {
        Ok(value) => console::write_fmt(format_args!("{value}\n")),
        Err(msg) => console::write_fmt(format_args!("{msg}\n")),
    }
}

fn maths_eval(shell: &Shell, rest: &str) -> Result<f64, &'static str> {
    let mut parts = rest.split_whitespace();
    let left_raw = parts.next().unwrap_or("");
    let op = parts.next().unwrap_or("");
    let right_raw = parts.next().unwrap_or("");
    if left_raw.is_empty() || op.is_empty() || right_raw.is_empty() || parts.next().is_some() {
        return Err("Nutzung: maths <zahl> <op> <zahl>");
    }

    let left = parse_value_token(shell, left_raw).map_err(|_| "maths: erster Operand ungültig.")?;
    let right = parse_value_token(shell, right_raw).map_err(|_| "maths: zweiter Operand ungültig.")?;

    let result: f64 = match op {
        "+" => left + right,
        "-" => left - right,
        "*" => left * right,
        "/" => {
            if right == 0.0 {
                return Err("maths: Division durch 0.");
            }
            left / right
        }
        "**" => {
            let right_i = right as i64;
            if right != right_i as f64 {
                return Err("maths: bei ** muss der Exponent ganzzahlig sein.");
            }
            pow_by_integer_exponent(left, right_i)?
        }
        "//" => {
            if left <= 0.0 || right <= 1.0 {
                return Err("maths: für // gilt links>0, rechts>1.");
            }
            int_log_base_float(left, right) as f64
        }
        _ => return Err("maths: unbekannter Operator."),
    };

    if !result.is_finite() {
        return Err("maths: Ergebnis ist nicht endlich.");
    }
    Ok(result)
}

fn print_with_substitutions(text: &str, shell: &mut Shell) {
    let mut out = [0u8; SUBST_OUT_MAX];
    if let Some(expanded) = expand_substitutions(shell, text, &mut out) {
        console::write_fmt(format_args!("{expanded}\n"));
    }
}

fn expand_substitutions<'a>(shell: &mut Shell, input: &str, out: &'a mut [u8; SUBST_OUT_MAX]) -> Option<&'a str> {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut o = 0usize;

    while i < bytes.len() {
        if i + 7 <= bytes.len() && &bytes[i..i + 7] == b"$maths(" {
            i += 7;
            let start = i;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'(' {
                    depth += 1;
                } else if bytes[i] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            if i >= bytes.len() || depth != 0 {
                console::write_fmt(format_args!("subst: fehlende schließende ')'.\n"));
                return None;
            }

            let inner = match core::str::from_utf8(&bytes[start..i]) {
                Ok(s) => s.trim(),
                Err(_) => {
                    console::write_fmt(format_args!("subst: ungültiger UTF-8 Inhalt.\n"));
                    return None;
                }
            };

            let mut inline_cmd = [0u8; SUBST_OUT_MAX];
            let prefix = b"maths ";
            let inner_bytes = inner.as_bytes();
            if prefix.len() + inner_bytes.len() > inline_cmd.len() {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            inline_cmd[..prefix.len()].copy_from_slice(prefix);
            inline_cmd[prefix.len()..prefix.len() + inner_bytes.len()].copy_from_slice(inner_bytes);
            let inline = match core::str::from_utf8(&inline_cmd[..prefix.len() + inner_bytes.len()]) {
                Ok(s) => s,
                Err(_) => {
                    console::write_fmt(format_args!("subst: ungültiger UTF-8 Inhalt.\n"));
                    return None;
                }
            };

            let mut tmp = [0u8; SUBST_OUT_MAX];
            let subst = match eval_inline_command(shell, inline, &mut tmp) {
                Some(s) => s,
                None => return None,
            };
            if !append_bytes(out, &mut o, subst.as_bytes()) {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            i += 1;
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'(' {
            i += 2;
            let start = i;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'(' {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            if i >= bytes.len() || depth != 0 {
                console::write_fmt(format_args!("subst: fehlende schließende ')'.\n"));
                return None;
            }

            let inner = match core::str::from_utf8(&bytes[start..i]) {
                Ok(s) => s.trim(),
                Err(_) => {
                    console::write_fmt(format_args!("subst: ungültiger UTF-8 Inhalt.\n"));
                    return None;
                }
            };

            let mut tmp = [0u8; SUBST_OUT_MAX];
            let subst = match eval_inline_command(shell, inner, &mut tmp) {
                Some(s) => s,
                None => return None,
            };
            if o + subst.len() > out.len() {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            if !append_bytes(out, &mut o, subst.as_bytes()) {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            i += 1;
            continue;
        }

        if o >= out.len() {
            console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
            return None;
        }
        out[o] = bytes[i];
        o += 1;
        i += 1;
    }

    core::str::from_utf8(&out[..o]).ok()
}

fn eval_inline_command<'a>(shell: &mut Shell, cmd: &str, out: &'a mut [u8; SUBST_OUT_MAX]) -> Option<&'a str> {
    if let Some(rest) = cmd.strip_prefix("maths ") {
        match maths_eval(shell, rest) {
            Ok(v) => {
                let s = number_to_ascii(v, out)?;
                return Some(s);
            }
            Err(msg) => {
                console::write_fmt(format_args!("{msg}\n"));
                return None;
            }
        }
    }
    if let Some(name) = cmd.strip_prefix("ramvar ") {
        if let Some(value) = get_ram_var(shell, name.trim()) {
            let bytes = value.as_bytes();
            if bytes.len() > out.len() {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            out[..bytes.len()].copy_from_slice(bytes);
            return core::str::from_utf8(&out[..bytes.len()]).ok();
        }
        console::write_fmt(format_args!("subst: RAM-Variable nicht gefunden.\n"));
        return None;
    }

    if let Some(text) = cmd.strip_prefix("print ") {
        let mut tmp = [0u8; SUBST_OUT_MAX];
        let expanded = expand_substitutions(shell, text, &mut tmp)?;
        let bytes = expanded.as_bytes();
        if bytes.len() > out.len() {
            console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
            return None;
        }
        out[..bytes.len()].copy_from_slice(bytes);
        return core::str::from_utf8(&out[..bytes.len()]).ok();
    }

    if let Some(rest) = cmd.strip_prefix("loop ") {
        let mut parts = rest.trim().splitn(2, ' ');
        let count_raw = parts.next().unwrap_or("");
        let nested = parts.next().unwrap_or("").trim();
        if count_raw.is_empty() || nested.is_empty() {
            console::write_fmt(format_args!("subst: Nutzung loop <count> <befehl>.\n"));
            return None;
        }
        let count = match count_raw.parse::<usize>() {
            Ok(v) => v,
            Err(_) => {
                console::write_fmt(format_args!("subst: loop count ungültig.\n"));
                return None;
            }
        };
        let max_count = MAX_LOOP_COUNT;
        if count > max_count {
            console::write_fmt(format_args!("subst: loop count zu gross.\n"));
            return None;
        }

        let mut o = 0usize;
        let mut i = 0usize;
        while i < count {
            let mut part = [0u8; SUBST_OUT_MAX];
            let piece = eval_inline_command(shell, nested, &mut part)?;
            if i > 0 && !append_bytes(out, &mut o, b" ") {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            if !append_bytes(out, &mut o, piece.as_bytes()) {
                console::write_fmt(format_args!("subst: Ergebnis zu lang.\n"));
                return None;
            }
            i += 1;
        }
        return core::str::from_utf8(&out[..o]).ok();
    }

    console::write_fmt(format_args!("subst: unbekannter Befehl in $().\n"));
    None
}

fn append_bytes(buf: &mut [u8], len: &mut usize, bytes: &[u8]) -> bool {
    if *len + bytes.len() > buf.len() {
        return false;
    }
    buf[*len..*len + bytes.len()].copy_from_slice(bytes);
    *len += bytes.len();
    true
}

fn pow_by_integer_exponent(base: f64, exp: i64) -> Result<f64, &'static str> {
    if exp == 0 {
        return Ok(1.0);
    }

    let negative = exp < 0;
    let mut e: u64 = if negative {
        exp.unsigned_abs()
    } else {
        exp as u64
    };

    let mut result = 1.0f64;
    while e > 0 {
        result *= base;
        if !result.is_finite() {
            return Err("maths: Overflow im Ergebnis.");
        }
        e -= 1;
    }

    if negative {
        if result == 0.0 {
            return Err("maths: Division durch 0.");
        }
        Ok(1.0 / result)
    } else {
        Ok(result)
    }
}

fn int_log_base_float(mut value: f64, base: f64) -> i64 {
    let mut out = 0i64;
    while value >= base {
        value /= base;
        out += 1;
    }
    out
}

fn parse_value_token(shell: &Shell, token: &str) -> Result<f64, ()> {
    let source = get_ram_var(shell, token).unwrap_or(token);
    parse_decimal(source)
}

fn parse_decimal(source: &str) -> Result<f64, ()> {
    if let Ok(v) = source.parse::<f64>() {
        return Ok(v);
    }

    if !source.as_bytes().contains(&b',') {
        return Err(());
    }

    if source.len() > RAM_VAR_VALUE_MAX {
        return Err(());
    }

    let mut tmp = [0u8; RAM_VAR_VALUE_MAX];
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        tmp[i] = if bytes[i] == b',' { b'.' } else { bytes[i] };
        i += 1;
    }
    let normalized = core::str::from_utf8(&tmp[..bytes.len()]).map_err(|_| ())?;
    normalized.parse::<f64>().map_err(|_| ())
}

fn is_valid_var_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > RAM_VAR_NAME_MAX {
        return false;
    }
    for b in bytes {
        let ok = (*b >= b'a' && *b <= b'z')
            || (*b >= b'A' && *b <= b'Z')
            || (*b >= b'0' && *b <= b'9')
            || *b == b'_';
        if !ok {
            return false;
        }
    }
    true
}

fn find_ram_var(shell: &Shell, name: &str) -> Option<usize> {
    let mut i = 0usize;
    while i < MAX_RAM_VARS {
        let len = shell.ram_var_name_lens[i];
        if len != 0
            && core::str::from_utf8(&shell.ram_var_names[i][..len]).ok() == Some(name)
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn first_free_ram_var(shell: &Shell) -> Option<usize> {
    let mut i = 0usize;
    while i < MAX_RAM_VARS {
        if shell.ram_var_name_lens[i] == 0 {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn get_ram_var<'a>(shell: &'a Shell, name: &str) -> Option<&'a str> {
    let idx = find_ram_var(shell, name)?;
    let len = shell.ram_var_value_lens[idx];
    core::str::from_utf8(&shell.ram_var_values[idx][..len]).ok()
}

fn resolve_if_token<'a>(shell: &'a Shell, token: &'a str) -> &'a str {
    get_ram_var(shell, token).unwrap_or(token)
}

fn number_to_ascii<'a>(value: f64, out: &'a mut [u8]) -> Option<&'a str> {
    struct Buf<'a> {
        bytes: &'a mut [u8],
        len: usize,
    }

    impl core::fmt::Write for Buf<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let bytes = s.as_bytes();
            if self.len + bytes.len() > self.bytes.len() {
                return Err(core::fmt::Error);
            }
            self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
            Ok(())
        }
    }

    let mut b = Buf { bytes: out, len: 0 };
    let maybe_int = value as i64;
    if (value - maybe_int as f64).abs() < 1e-12 {
        core::fmt::write(&mut b, format_args!("{maybe_int}")).ok()?;
    } else {
        core::fmt::write(&mut b, format_args!("{value}")).ok()?;
    }
    core::str::from_utf8(&b.bytes[..b.len]).ok()
}

fn run_script(path: &str, shell: &mut Shell) {
    if !path.ends_with(".run") {
        console::write_fmt(format_args!("{}\n", tr("Nur .run Dateien erlaubt.", "Only .run files are allowed.")));
        return;
    }
    let depth_cap = MAX_RUN_DEPTH;
    if shell.run_depth >= depth_cap {
        console::write_fmt(format_args!("run: maximale Verschachtelung erreicht (max {depth_cap}).\n"));
        return;
    }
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

    let mut data = [0u8; SCRIPT_BUF_CAP];
    let len = match storage::read_file(target, &mut data) {
        Ok(len) => len,
        Err(err) => {
            fs_error(err);
            return;
        }
    };

    let script = match core::str::from_utf8(&data[..len]) {
        Ok(text) => text,
        Err(_) => {
            console::write_fmt(format_args!("{}\n", tr("run: Datei ist kein gültiger UTF-8 Text.", "run: file is not valid UTF-8 text.")));
            return;
        }
    };

    let mut line_starts = [0usize; MAX_SCRIPT_LINES];
    let mut line_ends = [0usize; MAX_SCRIPT_LINES];
    let mut line_count = 0usize;
    collect_script_lines(script, &mut line_starts, &mut line_ends, &mut line_count);

    let mut label_ids = [0usize; MAX_SCRIPT_LABELS];
    let mut label_line_idx = [0usize; MAX_SCRIPT_LABELS];
    let mut label_count = 0usize;
    collect_script_labels(
        script,
        &line_starts,
        &line_ends,
        line_count,
        &mut label_ids,
        &mut label_line_idx,
        &mut label_count,
    );

    if shell.run_depth == 0 {
        clear_run_abort_request();
    }
    shell.run_depth += 1;
    let mut pc = 0usize;
    while pc < line_count {
        if run_abort_requested() {
            console::write_fmt(format_args!("run: abgebrochen (Ctrl+C).\n"));
            clear_run_abort_request();
            break;
        }
        let line = script_line_trimmed(script, line_starts[pc], line_ends[pc]);
        if line.is_empty() || line.starts_with('#') {
            pc += 1;
            continue;
        }

        let (_, cmd) = split_script_label(line);
        if cmd.is_empty() || cmd.starts_with('#') {
            pc += 1;
            continue;
        }

        if cmd == "goto" {
            console::write_fmt(format_args!("run: Nutzung: goto <NUM>\n"));
            break;
        }
        if let Some(target_raw) = cmd.strip_prefix("goto ") {
            let target = match parse_label_id(target_raw.trim()) {
                Some(v) => v,
                None => {
                    console::write_fmt(format_args!("run: goto braucht eine gültige Zahl.\n"));
                    break;
                }
            };

            if let Some(target_idx) = find_script_label(target, &label_ids, &label_line_idx, label_count)
            {
                pc = target_idx;
                continue;
            }

            console::write_fmt(format_args!("run: Label {target} nicht gefunden.\n"));
            break;
        }
        if cmd == "end" {
            break;
        }

        if run_script_command(cmd, shell) {
            break;
        }
        if let Some(target) = take_run_goto(shell) {
            if let Some(target_idx) = find_script_label(target, &label_ids, &label_line_idx, label_count)
            {
                pc = target_idx;
                continue;
            }
            console::write_fmt(format_args!("run: Label {target} nicht gefunden.\n"));
            break;
        }
        if shell.awaiting_ramvar_input {
            store_run_resume(shell, script, pc.saturating_add(1));
            break;
        }
        pc += 1;
    }
    shell.run_depth = shell.run_depth.saturating_sub(1);
}


fn is_xc_path(path: &str) -> bool {
    path.ends_with(".xc") || path.ends_with(".XC")
}

fn run_xc_file(path: &str, shell: &mut Shell) {
    run_xc_file_common(path, shell, false);
}

fn run_xc_file_desktop(path: &str, shell: &mut Shell) {
    run_xc_file_common(path, shell, true);
}

fn run_xc_file_common(path: &str, shell: &mut Shell, allow_gui: bool) {
    if !is_xc_path(path) {
        console::write_fmt(format_args!("Nur .xc/.XC Dateien erlaubt.\n"));
        return;
    }
    if !ensure_fs_ready() {
        return;
    }

    let mut resolved = [0u8; PATH_LEN];
    let target = match resolve_path(cwd_str(shell), path, &mut resolved) {
        Ok(path) => path,
        Err(()) => {
            console::write_fmt(format_args!("Ungültiger Pfad.\n"));
            return;
        }
    };

    let mut data = [0u8; SCRIPT_BUF_CAP];
    let len = match storage::read_file(target, &mut data) {
        Ok(v) => v,
        Err(err) => {
            fs_error(err);
            return;
        }
    };

    let text = match core::str::from_utf8(&data[..len]) {
        Ok(t) => t,
        Err(_) => {
            console::write_fmt(format_args!("XC: ungültige Textdaten.\n"));
            return;
        }
    };

    run_xc_text_common(text, target, shell, allow_gui);
}

fn run_xc_text(text: &str, title: &str, shell: &mut Shell) {
    run_xc_text_common(text, title, shell, false);
}

fn run_xc_token_needs_gui(token: &str) -> bool {
    let t = token.trim();
    if xc::is_event_token(t) {
        return true;
    }
    let Some((name, _)) = xc::function_name_and_args(t) else {
        return false;
    };
    matches!(name.trim(),
        "window" | "WINDOW" |
        "size" | "SIZE" |
        "bg" | "BG" |
        "color" | "COLOR" |
        "rect" | "RECT" |
        "text" | "TEXT" |
        "clear" | "CLEAR" |
        "loop" | "LOOP" |
        "ifram" | "IFRAM" |
        "button" | "BUTTON" |
        "textbox" | "TEXTBOX" |
        "line" | "LINE" |
        "label" | "LABEL" |
        "editor_draw" | "EDITOR_DRAW" |
        "editor_key" | "EDITOR_KEY" |
        "editor_save" | "EDITOR_SAVE" |
        "editor_autosave" | "EDITOR_AUTOSAVE" |
        "snake_draw_body" | "SNAKE_DRAW_BODY" |
        "snake_step" | "SNAKE_STEP" |
        "snake_dir" | "SNAKE_DIR" |
        "snake_reset" | "SNAKE_RESET"
    )
}

fn run_xc_text_common(text: &str, title: &str, shell: &mut Shell, allow_gui: bool) {
    let mut tokens = [""; 256];
    let mut count = 0usize;
    for raw in text.split("//") {
        let t = raw.trim();
        if t.is_empty() { continue; }
        if count >= tokens.len() {
            console::write_fmt(format_args!("XC: zu viele Tokens.\n"));
            return;
        }
        tokens[count] = t;
        count += 1;
    }
    if count < 3 || tokens[0] != xc::MAGIC {
        console::write_fmt(format_args!("XC: ungültiger Header. Erwartet: KosmOS\\XC // Rng(n) // DF|CR\n"));
        return;
    }
    let rng = match xc::parse_rng(tokens[1]) {
        Some(v) => v,
        None => {
            console::write_fmt(format_args!("XC: ungültiger Rng-Header.\n"));
            return;
        }
    };
    let mode = match xc::parse_mode(tokens[2]) {
        Some(v) => v,
        None => {
            console::write_fmt(format_args!("XC: ungültiger Modus. Nutze DF/FEF oder CR.\n"));
            return;
        }
    };

    if !allow_gui {
        let mut j = 3usize;
        while j < count {
            if run_xc_token_needs_gui(tokens[j]) {
                console::write_fmt(format_args!("XC: GUI-Datei erkannt. Shell-only unterstützt keine GUI-XC.\n"));
                console::write_fmt(format_args!("XC: Starte diese Datei im Desktop-Modus oder mit: gui xc {}\n", title));
                return;
            }
            j += 1;
        }
    }

    console::write_fmt(format_args!("XC Window: {}\n", title));
    console::write_fmt(format_args!("XC Rng: {} ({})\n", tokens[1], xc::rng_name(rng)));
    crate::smp::request_xc_boost();
    if crate::smp::xc_boost_requests() > 0 {
        console::write_fmt(format_args!("XC Boost: Idle-Kern angefragt.\n"));
    }

    let old_perms_inf = shell.perms_inf;
    if rng == xc::RNG_FULL || rng == 0 || rng == 1 {
        shell.perms_inf = true;
    }

    let mut i = 3usize;
    while i < count {
        let token = tokens[i].trim();
        if token.is_empty() || token.starts_with('#') { i += 1; continue; }

        match mode {
            xc::XcMode::Df => {
                if xc::is_event_token(token) {
                    console::write_fmt(format_args!("XC Event registriert: {}\n", token));
                } else if let Some((name, args)) = xc::function_name_and_args(token) {
                    if run_xc_function(name, args, rng, shell) { break; }
                } else {
                    if !xc::df_allowed(rng, token) {
                        console::write_fmt(format_args!("XC DF: Befehl durch Rng blockiert: {}\n", token));
                        break;
                    }
                    if run_script_command(token, shell) { break; }
                }
            }
            xc::XcMode::Cr => {
                if !xc::cr_allowed(rng, token) {
                    console::write_fmt(format_args!("XC CR: CPU-Befehl durch Rng blockiert: {}\n", token));
                    break;
                }
                if let Err(msg) = run_cpu_token(token, rng) {
                    console::write_fmt(format_args!("XC CR: {}\n", msg));
                    break;
                }
            }
        }
        i += 1;
    }
    shell.perms_inf = old_perms_inf;
}

fn run_xc_function(name: &str, args: &str, rng: u8, shell: &mut Shell) -> bool {
    let n = name.trim();
    match n {
        "sound" | "SOUND" => {let _=crate::snddrv::named(args);false}
        "tone" | "TONE" => {let mut parts=args.split(',');if let (Some(hz),Some(ms))=(parts.next().and_then(|x|x.trim().parse::<u16>().ok()),parts.next().and_then(|x|x.trim().parse::<u16>().ok())){crate::snddrv::tone(hz,ms.min(3000));}false}
        "print" | "PRINT" | "text" | "TEXT" => {
            print_with_substitutions(args, shell);
            console::write_fmt(format_args!("\n"));
            false
        }
        "ramvar" | "setramvar" | "SET" => {
            let mut parts = args.splitn(2, ',');
            let key = parts.next().unwrap_or("").trim();
            let value = parts.next().unwrap_or("").trim();
            if key.is_empty() || value.is_empty() {
                console::write_fmt(format_args!("XC: .ramvar(name,value) erwartet.\n"));
                return false;
            }
            if key.len() > RAM_VAR_NAME_MAX || value.len() > RAM_VAR_VALUE_MAX {
                console::write_fmt(format_args!("XC: RAMVAR zu lang.\n"));
                return false;
            }
            if !xc::df_allowed(rng, "setramvar") {
                console::write_fmt(format_args!("XC: setramvar durch Rng blockiert.\n"));
                return false;
            }
            let _ = set_ram_var_value(shell, key, value);
            false
        }
        "addram" | "subram" | "mulram" | "divram" => {
            let mut parts = args.splitn(2, ',');
            let key = parts.next().unwrap_or("").trim();
            let rhs = parts.next().unwrap_or("").trim();
            let left = parse_value_token(shell, key).unwrap_or(0.0);
            let right = parse_value_token(shell, rhs).unwrap_or(0.0);
            let value = if n == "subram" { left - right } else if n == "mulram" { left * right } else if n == "divram" { if right == 0.0 { left } else { left / right } } else { left + right };
            let mut buf = [0u8; 64];
            if let Some(txt) = number_to_ascii(value, &mut buf) {
                let _ = set_ram_var_value(shell, key, txt);
            }
            false
        }
        "rndm" | "random" | "KOSMRANDOM" => {
            let mut parts = args.splitn(3, ',');
            let var = parts.next().unwrap_or("").trim();
            let min = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
            let max = parts.next().unwrap_or("100").trim().parse::<i64>().unwrap_or(100);
            if var.is_empty() || var.len() > RAM_VAR_NAME_MAX {
                console::write_fmt(format_args!("XC: .rndm(var,min,max) erwartet.\n"));
                return false;
            }
            let value = crate::rndm::range_i64(min, max);
            let mut buf = [0u8; 64];
            if let Some(txt) = number_to_ascii(value as f64, &mut buf) {
                let _ = set_ram_var_value(shell, var, txt);
                console::write_fmt(format_args!("XC KosmRandom: {}={}\n", var, txt));
            }
            false
        }
        "storageleft" | "diskfree" | "fsfree" => {
            let var = args.trim();
            let total = storage::CONFIGURED_STORAGE_BYTES;
            match storage::used_bytes() {
                Ok(used) => {
                    let left = total.saturating_sub(used);
                    if !var.is_empty() && var.len() <= RAM_VAR_NAME_MAX {
                        let mut buf = [0u8; 32];
                        struct B<'a>{b:&'a mut [u8],l:usize}
                        impl core::fmt::Write for B<'_>{fn write_str(&mut self,s:&str)->core::fmt::Result{if self.l+s.len()>self.b.len(){return Err(core::fmt::Error)} self.b[self.l..self.l+s.len()].copy_from_slice(s.as_bytes()); self.l+=s.len(); Ok(())}}
                        let mut b = B{b:&mut buf,l:0};
                        let _ = core::fmt::write(&mut b, format_args!("{}", left));
                        if let Ok(txt) = core::str::from_utf8(&b.b[..b.l]) { let _ = set_ram_var_value(shell, var, txt); }
                    }
                    console::write_fmt(format_args!("XC Storage frei: {} B\n", left));
                }
                Err(err) => fs_error(err),
            }
            false
        }
        "fsread" => {
            let mut parts = args.splitn(2, ',');
            let path = parts.next().unwrap_or("").trim();
            let var = parts.next().unwrap_or("").trim();
            if path.is_empty() || var.is_empty() || var.len() > RAM_VAR_NAME_MAX { console::write_fmt(format_args!("XC: .fsread(path,var) erwartet.\n")); return false; }
            let mut data = [0u8; RAM_VAR_VALUE_MAX];
            match storage::read_file(path, &mut data) {
                Ok(len) => {
                    if let Ok(txt) = core::str::from_utf8(&data[..len.min(RAM_VAR_VALUE_MAX)]) { let _ = set_ram_var_value(shell, var, txt.trim()); }
                }
                Err(_) => { let _ = set_ram_var_value(shell, var, "0"); }
            }
            false
        }
        "fswrite" => {
            if rng > 3 && rng != xc::RNG_FULL { console::write_fmt(format_args!("XC: fswrite braucht mindestens Rng(3).\n")); return false; }
            let mut parts = args.splitn(2, ',');
            let path = parts.next().unwrap_or("").trim();
            let value_src = parts.next().unwrap_or("").trim();
            let value = get_ram_var(shell, value_src).unwrap_or(value_src);
            if path.is_empty() { console::write_fmt(format_args!("XC: .fswrite(path,text) erwartet.\n")); return false; }
            match storage::write_file(path, value.as_bytes()) { Ok(()) => {}, Err(err) => fs_error(err) }
            false
        }
        "fsappend" => {
            if rng > 3 && rng != xc::RNG_FULL { console::write_fmt(format_args!("XC: fsappend braucht mindestens Rng(3).\n")); return false; }
            let mut parts = args.splitn(2, ',');
            let path = parts.next().unwrap_or("").trim();
            let value_src = parts.next().unwrap_or("").trim();
            let value = get_ram_var(shell, value_src).unwrap_or(value_src);
            if path.is_empty() { console::write_fmt(format_args!("XC: .fsappend(path,text) erwartet.\n")); return false; }
            let mut old = [0u8; RAM_VAR_VALUE_MAX];
            let old_len = storage::read_file(path, &mut old).unwrap_or(0).min(RAM_VAR_VALUE_MAX);
            let mut out = [0u8; RAM_VAR_VALUE_MAX];
            let mut out_len = 0usize;
            while out_len < old_len && out_len < out.len() { out[out_len] = old[out_len]; out_len += 1; }
            for b in value.bytes() { if out_len < out.len() { out[out_len] = b; out_len += 1; } }
            match storage::write_file(path, &out[..out_len]) { Ok(()) => {}, Err(err) => fs_error(err) }
            false
        }
        "exists" => {
            let mut parts = args.splitn(2, ',');
            let path = parts.next().unwrap_or("").trim();
            let var = parts.next().unwrap_or("exists").trim();
            let ok = storage::file_meta(path).is_ok() || storage::is_dir(path).unwrap_or(false);
            if !var.is_empty() && var.len() <= RAM_VAR_NAME_MAX { let _ = set_ram_var_value(shell, var, if ok { "1" } else { "0" }); }
            false
        }
        "mkdir" => { if !args.trim().is_empty() { let _ = storage::mkdir(args.trim()); } false }
        "highscore" => {
            let mut parts = args.splitn(3, ',');
            let path = parts.next().unwrap_or("/games/snake.high").trim();
            let score_var = parts.next().unwrap_or("score").trim();
            let high_var = parts.next().unwrap_or("high").trim();
            update_xc_highscore(shell, path, score_var, high_var);
            false
        }
        "snake_wrap" => {
            let mut parts = args.splitn(2, ',');
            let w = parts.next().unwrap_or("20").trim().parse::<i64>().unwrap_or(20).max(1);
            let h = parts.next().unwrap_or("20").trim().parse::<i64>().unwrap_or(20).max(1);
            let mut x = get_ram_var(shell, "snake_x").unwrap_or("0").parse::<i64>().unwrap_or(0);
            let mut y = get_ram_var(shell, "snake_y").unwrap_or("0").parse::<i64>().unwrap_or(0);
            while x < 0 { x += w; }
            while y < 0 { y += h; }
            x %= w; y %= h;
            let mut bx=[0u8;32]; let mut by=[0u8;32];
            if let Some(tx)=number_to_ascii(x as f64,&mut bx){ let _=set_ram_var_value(shell,"snake_x",tx); }
            if let Some(ty)=number_to_ascii(y as f64,&mut by){ let _=set_ram_var_value(shell,"snake_y",ty); }
            false
        }
        "snake_foodcheck" => {
            let path = if args.trim().is_empty() { "/games/snake.high" } else { args.trim() };
            let x = get_ram_var(shell,"snake_x").unwrap_or("0");
            let y = get_ram_var(shell,"snake_y").unwrap_or("0");
            let fx = get_ram_var(shell,"food_x").unwrap_or("5");
            let fy = get_ram_var(shell,"food_y").unwrap_or("5");
            if x == fx && y == fy {
                let score = get_ram_var(shell,"score").unwrap_or("0").parse::<i64>().unwrap_or(0).saturating_add(1);
                let mut bs=[0u8;32]; if let Some(ts)=number_to_ascii(score as f64,&mut bs){ let _=set_ram_var_value(shell,"score",ts); }
                let nx = ((score * 7 + 3) % 20) as f64;
                let ny = ((score * 5 + 11) % 20) as f64;
                let mut bx=[0u8;32]; let mut by=[0u8;32];
                if let Some(tx)=number_to_ascii(nx,&mut bx){ let _=set_ram_var_value(shell,"food_x",tx); }
                if let Some(ty)=number_to_ascii(ny,&mut by){ let _=set_ram_var_value(shell,"food_y",ty); }
                update_xc_highscore(shell, path, "score", "high");
                console::write_fmt(format_args!("XC Snake: Food! Score {}\n", score));
            }
            false
        }
        "snake_dir" | "SNAKE_DIR" => {
            let mut parts = args.splitn(2, ',');
            let dx = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
            let dy = parts.next().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
            desktop_xc_snake_set_dir(shell, dx, dy);
            false
        }
        "snake_reset" | "SNAKE_RESET" => {
            desktop_xc_snake_reset(shell);
            false
        }
        "snake_step" | "SNAKE_STEP" => {
            let bw = get_ram_var(shell, "board_w").unwrap_or("20").trim().parse::<i64>().unwrap_or(20);
            let bh = get_ram_var(shell, "board_h").unwrap_or("20").trim().parse::<i64>().unwrap_or(20);
            shell.snake_game.ensure_started(bw, bh);
            shell.snake_game.step();
            let mut score_buf = [0u8; 32];
            if let Some(txt) = number_to_ascii(shell.snake_game.score as f64, &mut score_buf) { let _ = set_ram_var_value(shell, "score", txt); }
            let mut x_buf = [0u8; 32];
            let mut y_buf = [0u8; 32];
            if let Some(txt) = number_to_ascii(shell.snake_game.xs[0] as f64, &mut x_buf) { let _ = set_ram_var_value(shell, "snake_x", txt); }
            if let Some(txt) = number_to_ascii(shell.snake_game.ys[0] as f64, &mut y_buf) { let _ = set_ram_var_value(shell, "snake_y", txt); }
            update_xc_highscore(shell, "/games/snake.high", "score", "high");
            false
        }
        "snake_draw_body" | "SNAKE_DRAW_BODY" => {
            print_xc_snake_board(shell);
            false
        }
        "snake_selfcheck" | "snake_body_push" | "rect" | "line" | "button" | "textbox" | "label" | "dirty" | "redraw" | "editor_draw" | "editor_key" | "editor_save" | "editor_autosave" | "color" | "bg" | "size" | "title" | "loop" | "ifram" => {
            // Phase-1 GUI/game opcodes: accepted so .XC games can be authored before the renderer is fully native.
            false
        }
        "clear" => { console::clear_screen(); false }
        "boost" | "BOOST" => {
            crate::smp::request_xc_boost();
            console::write_fmt(format_args!("XC Boost: Idle-Kern angefragt.\n"));
            false
        }
        "window" | "WINDOW" => {
            console::write_fmt(format_args!("XC Window-Name: {}\n", args.trim()));
            false
        }
        "exit" | "EXIT" => true,
        _ => {
            console::write_fmt(format_args!("XC: unbekannte Funktion .{}()\n", name));
            false
        }
    }
}
