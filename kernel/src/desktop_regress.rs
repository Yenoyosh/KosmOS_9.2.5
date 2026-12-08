//! Non-destructive FluentWave desktop integration tests.
//!
//! REGRESS uses the same app launchers, file dialogs, editor and Explorer
//! copy/paste handlers as interactive desktop operations. A new, uniquely
//! named directory holds test data and is removed after the test.
use super::*;

// No heap allocations and no large directory arrays in this call frame.
fn line(shell: &mut Shell, caller_id: u8, message: &str) {
    if let Some(i) = window_index(shell, caller_id) {
        desktop_window_push_line(&mut shell.desktop.windows[i], message);
        desktop_mark_window_dirty(shell, i);
    }
}

fn check(shell: &mut Shell, caller_id: u8, label: &'static str, ok: bool, counts: &mut (usize,usize)) {
    if ok { counts.0 += 1; } else { counts.1 += 1; }
    let mut msg = TextBuf::<DESKTOP_LINE_CAP>::new();
    let _ = write!(msg, "{} {}", if ok {"PASS"}else{"FAIL"}, label);
    line(shell, caller_id, msg.as_str());
}

// Window slots may be reordered as windows are raised. Task IDs are stable.
fn opened_new_window(shell: &Shell, before: &[u8; 6], kind: DesktopWindowKind) -> Option<u8> {
    shell.desktop.windows.iter().find(|w| w.open && w.kind == kind && !before.contains(&w.terminal_id)).map(|w| w.terminal_id)
}
fn task_ids(shell: &Shell) -> [u8; 6] {
    let mut ids = [0; 6];
    for (i, w) in shell.desktop.windows.iter().enumerate() {
        if w.open { ids[i] = w.terminal_id; }
    }
    ids
}
fn app_roundtrip(shell: &mut Shell, app: App, kind: DesktopWindowKind) -> bool {
    let before = task_ids(shell);
    open_app(shell, app);
    let Some(id) = opened_new_window(shell, &before, kind) else { return false; };
    let Some(i) = window_index(shell, id) else { return false; };
    fluent_request_close(shell, i);
    window_index(shell, id).is_none()
}
fn terminal_roundtrip(shell: &mut Shell) -> bool {
    let before = task_ids(shell);
    open_app(shell, App::Terminal);
    let Some(id) = opened_new_window(shell, &before, DesktopWindowKind::Shell) else { return false; };
    let Some(i) = window_index(shell, id) else { return false; };
    let old_lines = shell.desktop.windows[i].line_count;
    desktop_window_insert_char(&mut shell.desktop.windows[i], 'A');
    desktop_window_insert_char(&mut shell.desktop.windows[i], 'B');
    desktop_window_backspace(&mut shell.desktop.windows[i]);
    let input_ok = shell.desktop.windows[i].input_len==1 && shell.desktop.windows[i].input[0]==b'A';
    desktop_window_push_line(&mut shell.desktop.windows[i], "REGRESS terminal line");
    desktop_window_push_u64(&mut shell.desktop.windows[i], "Value ", 42, " ok");
    let output_ok = shell.desktop.windows[i].line_count >= old_lines+2;
    // REGRESS itself already entered through the normal desktop command dispatcher.
    if let Some(i)=window_index(shell,id){fluent_request_close(shell,i);}
    input_ok && output_ok && window_index(shell,id).is_none()
}

fn set_dialog_text(shell: &mut Shell, id: u8, text: &str) -> bool {
    let Some(i) = window_index(shell, id) else { return false; };
    if text.len() >= DESKTOP_INPUT_CAP { return false; }
    let w = &mut shell.desktop.windows[i];
    w.input.fill(0);
    w.input[..text.len()].copy_from_slice(text.as_bytes());
    w.input_len = text.len();
    w.cursor = text.len();
    true
}
fn gui_create(shell: &mut Shell, id: u8, kind: u8, name: &str) -> bool {
    let Some(i) = window_index(shell, id) else { return false; };
    begin_dialog(shell, i, kind);
    if !set_dialog_text(shell, id, name) { return false; }
    let Some(i) = window_index(shell, id) else { return false; };
    dialog_action(shell, i, 0);
    shell.desktop.windows[i].ui_dialog == 0
}
fn select_leaf(shell: &mut Shell, explorer_id: u8, name: &str) -> bool {
    let Some(i) = window_index(shell, explorer_id) else { return false; };
    let selected = {
        let w = &shell.desktop.windows[i];
        let l = listing(w);
        (0..l.count).find(|&n| entry_name(&l.entries[n].name) == name)
    };
    if let Some(n) = selected { shell.desktop.windows[i].ui_selected = n; true } else { false }
}
fn join_owned<'a>(dir: &str, leaf: &str, buf: &'a mut [u8; PATH_LEN]) -> Result<&'a str, FsError> {
    join_path(dir, leaf, buf)
}

// The outer caller always performs cleanup, including when a test fails.
fn file_roundtrip(shell: &mut Shell, caller_id: u8, dir: &str, counts: &mut (usize,usize)) -> Result<(), &'static str> {
    let Some(explorer_slot) = open_explorer_at(shell, dir) else { return Err("Explorer start/navigation"); };
    let explorer_id = shell.desktop.windows[explorer_slot].terminal_id;
    check(shell, caller_id, "Explorer: open/navigate", true, counts);

    let created = gui_create(shell, explorer_id, 3, "source.txt");
    let mut src_buf = [0; PATH_LEN];
    let src = join_owned(dir, "source.txt", &mut src_buf).map_err(|_| "source path")?;
    if !created || storage::file_meta(src).is_err() { return Err("Explorer: new file"); }
    check(shell, caller_id, "Explorer: create file", true, counts);

    if !desktop_open_editor_window(shell, src) { return Err("EDT: open existing file"); }
    let editor_id = shell.desktop.active.and_then(|i| shell.desktop.windows.get(i)).filter(|w|w.open&&w.kind==DesktopWindowKind::Editor).map(|w|w.terminal_id).ok_or("EDT: window type")?;
    let editor_idx = window_index(shell, editor_id).ok_or("EDT: lost window")?;
    for ch in "regress".chars() { desktop_editor_insert_char(&mut shell.desktop.windows[editor_idx],ch); }
    desktop_save_editor_window(shell, editor_idx);
    let mut buf = [0u8; 32];
    let valid = matches!(storage::read_file(src, &mut buf), Ok(7)) && &buf[..7]==b"regress";
    if !valid { return Err("EDT: write/read"); }
    check(shell, caller_id, "EDT: edit/save/read", true, counts);
    let Some(editor_idx) = window_index(shell, editor_id) else { return Err("EDT: lost after save"); };
    fluent_request_close(shell, editor_idx);
    if window_index(shell, editor_id).is_some() { return Err("EDT: close after save"); }
    check(shell, caller_id, "EDT: close", true, counts);

    let Some(ei) = window_index(shell, explorer_id) else { return Err("Explorer lost"); };
    if !select_leaf(shell, explorer_id, "source.txt") { return Err("Explorer: source not listed"); }
    copy_selection(shell, ei, false);
    if shell.desktop.clipboard_path_len == 0 || shell.desktop.clipboard_cut { return Err("Explorer: copy selection"); }
    check(shell, caller_id, "Explorer: select/copy", true, counts);
    if !gui_create(shell, explorer_id, 2, "target") { return Err("Explorer: create folder"); }
    let mut dst_dir_buf = [0; PATH_LEN];
    let dst_dir = join_owned(dir, "target", &mut dst_dir_buf).map_err(|_| "target path")?;
    if storage::is_dir(dst_dir) != Ok(true) { return Err("Explorer: target folder"); }
    check(shell, caller_id, "Explorer: create folder", true, counts);
    let Some(ei) = window_index(shell, explorer_id) else { return Err("Explorer lost before paste"); };
    navigate(shell, ei, dst_dir);
    if directory(&shell.desktop.windows[ei]) != dst_dir { return Err("Explorer: navigate target"); }
    paste_selection(shell, ei);
    let mut dst_buf = [0; PATH_LEN];
    let dst = join_owned(dst_dir, "source.txt", &mut dst_buf).map_err(|_| "copied path")?;
    let mut copied = [0; 32];
    if storage::read_file(dst, &mut copied).ok() != Some(7) || &copied[..7] != b"regress" { return Err("Explorer: copy/paste"); }
    check(shell, caller_id, "Explorer: paste/verify", true, counts);

    if !select_leaf(shell, explorer_id, "source.txt") { return Err("Explorer: copied entry missing"); }
    if !gui_create(shell, explorer_id, 1, "renamed.txt") { return Err("Explorer: rename dialog"); }
    let mut renamed_buf = [0; PATH_LEN];
    let renamed = join_owned(dst_dir, "renamed.txt", &mut renamed_buf).map_err(|_| "renamed path")?;
    if storage::file_meta(renamed).is_err() || !matches!(storage::file_meta(dst), Err(FsError::NotFound)) { return Err("Explorer: rename verify"); }
    check(shell, caller_id, "Explorer: rename", true, counts);
    Ok(())
}

pub(super) fn run(shell: &mut Shell, caller: usize) {
    if caller >= shell.desktop.windows.len() || !shell.desktop.windows[caller].open || shell.desktop.windows[caller].kind != DesktopWindowKind::Shell { return; }
    let caller_id = shell.desktop.windows[caller].terminal_id;
    let initial_ids = task_ids(shell);
    let saved_active_id = shell.desktop.active.and_then(|i|shell.desktop.windows.get(i)).filter(|w|w.open).map(|w|w.terminal_id);
    let original_clipboard = shell.desktop.clipboard_path;
    let original_clipboard_len = shell.desktop.clipboard_path_len;
    let original_cut = shell.desktop.clipboard_cut;
    let original_selected = shell.desktop.selected_entry;
    let mut result = (0usize, 0usize);
    let mut skipped = 0usize;
    line(shell, caller_id, "REGRESS: Desktop-Selbsttest startet");
    if shell.desktop.windows.iter().filter(|w|!w.open).count()<2 {
        line(shell, caller_id, "SKIP: Mindestens 2 freie Fenster erforderlich.");
        return;
    }
    if !protect::allow_editor() {
        line(shell, caller_id, "SKIP: EDT ist durch ProtectHardware gesperrt.");
        return;
    }
    for (app, kind, label) in [
        (App::Editor,DesktopWindowKind::Editor,"EDT launcher/open/close"),
        (App::Settings,DesktopWindowKind::Settings,"Settings launcher/close"),
        (App::Browser,DesktopWindowKind::Browser,"Browser launcher/close"),
        (App::Info,DesktopWindowKind::Info,"Info launcher/close"),
    ] {
        let ok = app_roundtrip(shell, app, kind);
        check(shell, caller_id, label, ok, &mut result);
    }

    let terminal_ok = terminal_roundtrip(shell);
    check(shell, caller_id, "Desktop terminal input/output", terminal_ok, &mut result);

    // A missing desktop directory or a full filesystem must not trigger erase,
    // overwrite, or deletion of data that was present before REGRESS.
    let mut scratch = [0u8; PATH_LEN];
    let mut scratch_len = 0usize;
    if storage::is_dir(DESKTOP_PATH)==Ok(true) {
        for n in 1..=99usize {
            let mut leaf = *b"RGTEST00";
            leaf[6] = b'0' + (n/10) as u8;
            leaf[7] = b'0' + (n%10) as u8;
            let name = core::str::from_utf8(&leaf).unwrap_or("RGTEST00");
            if let Ok(path) = join_owned(DESKTOP_PATH, name, &mut scratch) {
                if storage::is_dir(path)==Err(FsError::NotFound) && matches!(storage::file_meta(path), Err(FsError::NotFound)) {
                    scratch_len = path.len();
                    break;
                }
            }
        }
    }
    let mut owned_dir = false;
    if scratch_len==0 {
        skipped += 1;
        line(shell,caller_id,"SKIP: Kein sicherer Testordner frei.");
    } else {
        let path = core::str::from_utf8(&scratch[..scratch_len]).unwrap_or("");
        // Creation goes through the same Explorer dialog as a user action.
        if let Some(ei)=open_explorer_at(shell, DESKTOP_PATH) {
            let explorer_id = shell.desktop.windows[ei].terminal_id;
            let leaf = path.rsplit('/').next().unwrap_or("");
            let created = gui_create(shell, explorer_id, 2, leaf);
            owned_dir = created && storage::is_dir(path)==Ok(true);
            check(shell,caller_id,"Explorer: isolated test directory",owned_dir,&mut result);
            // Reuse the two available free slots for the Explorer + EDT test.
            if let Some(i) = window_index(shell, explorer_id) { fluent_request_close(shell, i); }
            if owned_dir {
                if let Err(problem) = file_roundtrip(shell, caller_id, path, &mut result) {
                    check(shell,caller_id,problem,false,&mut result);
                }
            }
        } else {
            check(shell,caller_id,"Explorer: open for filesystem",false,&mut result);
        }
    }
    // Close only the task IDs created by this run; never close an existing window.
    let mut new_ids = [0u8; 6];
    let mut new_count = 0usize;
    for w in &shell.desktop.windows {
        if w.open && !initial_ids.contains(&w.terminal_id) && new_count < new_ids.len() {
            new_ids[new_count]=w.terminal_id;new_count+=1;
        }
    }
    for id in new_ids[..new_count].iter().copied() {
        if let Some(i)=window_index(shell,id) {
            // REGRESS-created editors can be discarded safely without a save dialog.
            if shell.desktop.windows[i].kind==DesktopWindowKind::Editor { shell.desktop.windows[i].editor_dirty=false; }
            fluent_request_close(shell,i);
        }
    }
    let all_closed = new_ids[..new_count].iter().all(|&id| window_index(shell,id).is_none());
    check(shell,caller_id,"Close all test windows",all_closed,&mut result);
    let cleaned = if owned_dir {
        let path=core::str::from_utf8(&scratch[..scratch_len]).unwrap_or("");
        storage::delete_dir_recursive(path).is_ok() && storage::is_dir(path)==Err(FsError::NotFound)
    } else { true };
    check(shell,caller_id,"Remove test files and directory",cleaned,&mut result);
    shell.desktop.clipboard_path = original_clipboard;
    shell.desktop.clipboard_path_len = original_clipboard_len;
    shell.desktop.clipboard_cut = original_cut;
    shell.desktop.selected_entry = original_selected;
    invalidate_listings();
    let restored_active = saved_active_id.and_then(|id| window_index(shell,id)).or_else(||window_index(shell,caller_id));
    shell.desktop.active = restored_active;
    let mut summary=TextBuf::<DESKTOP_LINE_CAP>::new();
    let _ = write!(summary,"REGRESS: {} PASS, {} FAIL, {} SKIP",result.0,result.1,skipped);
    line(shell,caller_id,summary.as_str());
    fw::invalidate(screen());fluent_invalidate_taskbar();
}
