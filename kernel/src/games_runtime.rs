fn rotate_cells_cw(cells: &[(i32, i32); 4]) -> [(i32, i32); 4] {
    let mut out = [(0i32, 0i32); 4];
    let mut i = 0usize;
    while i < cells.len() {
        let (x, y) = cells[i];
        out[i] = (y, -x);
        i += 1;
    }
    out
}

struct TetrisState {
    board: [[u8; TETRIS_W]; TETRIS_H],
    last_frame: [[u8; TETRIS_W]; TETRIS_H],
    px: i32,
    py: i32,
    piece: usize,
    rot: u8,
    running: bool,
    game_over: bool,
    frame_valid: bool,
    ui_drawn: bool,
    last_score: u32,
    last_running: bool,
    last_game_over: bool,
    score: u32,
    tick_acc: usize,
    spawn_seed: u32,
}

impl TetrisState {
    const fn new() -> Self {
        Self {
            board: [[0; TETRIS_W]; TETRIS_H],
            last_frame: [[0; TETRIS_W]; TETRIS_H],
            px: (TETRIS_W / 2) as i32,
            py: 0,
            piece: 0,
            rot: 0,
            running: false,
            game_over: false,
            frame_valid: false,
            ui_drawn: false,
            last_score: 0,
            last_running: false,
            last_game_over: false,
            score: 0,
            tick_acc: 0,
            spawn_seed: 1,
        }
    }

    fn reset(&mut self) {
        self.board = [[0; TETRIS_W]; TETRIS_H];
        self.px = (TETRIS_W / 2) as i32;
        self.py = 0;
        self.piece = 0;
        self.rot = 0;
        self.running = true;
        self.game_over = false;
        self.frame_valid = false;
        self.ui_drawn = false;
        self.last_score = 0;
        self.last_running = false;
        self.last_game_over = false;
        self.score = 0;
        self.tick_acc = 0;
        self.spawn_seed = self.spawn_seed.wrapping_mul(1664525).wrapping_add(1013904223);
        tetris_spawn_piece(self);
    }
}


const XC_SNAKE_MAX: usize = 256;
const XC_SNAKE_MAX_W: i64 = 60;
const XC_SNAKE_MAX_H: i64 = 34;
const XC_SNAKE_ROW_CAP: usize = 64;

struct SnakeGameState {
    xs: [i64; XC_SNAKE_MAX],
    ys: [i64; XC_SNAKE_MAX],
    len: usize,
    dx: i64,
    dy: i64,
    food_x: i64,
    food_y: i64,
    score: i64,
    dead: bool,
    tick_acc: usize,
    seed: i64,
    board_w: i64,
    board_h: i64,
    dirty: bool,
    game_over_drawn: bool,
}

impl SnakeGameState {
    const fn new() -> Self {
        Self {
            xs: [0; XC_SNAKE_MAX],
            ys: [0; XC_SNAKE_MAX],
            len: 0,
            dx: 1,
            dy: 0,
            food_x: 5,
            food_y: 5,
            score: 0,
            dead: false,
            tick_acc: 0,
            seed: 1,
            board_w: 20,
            board_h: 20,
            dirty: true,
            game_over_drawn: false,
        }
    }

    fn reset(&mut self, bw: i64, bh: i64) {
        self.board_w = bw.max(8).min(XC_SNAKE_MAX_W);
        self.board_h = bh.max(8).min(XC_SNAKE_MAX_H);
        self.len = 3;
        let sx = self.board_w / 2;
        let sy = self.board_h / 2;
        self.xs[0] = sx;
        self.ys[0] = sy;
        self.xs[1] = sx.saturating_sub(1);
        self.ys[1] = sy;
        self.xs[2] = sx.saturating_sub(2);
        self.ys[2] = sy;
        self.dx = 1;
        self.dy = 0;
        self.score = 0;
        self.dead = false;
        self.dirty = true;
        self.game_over_drawn = false;
        self.tick_acc = 0;
        self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
        self.place_food();
    }

    fn ensure_started(&mut self, bw: i64, bh: i64) {
        if self.len == 0 || self.board_w != bw || self.board_h != bh {
            self.reset(bw, bh);
        }
    }

    fn contains(&self, x: i64, y: i64, skip_head: bool) -> bool {
        let mut i = if skip_head { 1 } else { 0 };
        while i < self.len && i < XC_SNAKE_MAX {
            if self.xs[i] == x && self.ys[i] == y { return true; }
            i += 1;
        }
        false
    }

    fn place_food(&mut self) {
        let bw = self.board_w.max(8).min(XC_SNAKE_MAX_W);
        let bh = self.board_h.max(8).min(XC_SNAKE_MAX_H);
        let mut n = 0usize;
        while n < 64 {
            self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
            let x = (self.seed.abs() % bw) as i64;
            self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
            let y = (self.seed.abs() % bh) as i64;
            if !self.contains(x, y, false) {
                self.food_x = x;
                self.food_y = y;
                return;
            }
            n += 1;
        }
        self.food_x = 1;
        self.food_y = 1;
    }

    fn set_dir(&mut self, dx: i64, dy: i64) {
        // Game-over bleibt Game-over. Nur R/Reset startet neu.
        if self.dead { return; }
        // Keine direkte 180-Grad-Wende in den eigenen Körper.
        if self.len > 1 && self.dx == -dx && self.dy == -dy { return; }
        self.dx = dx;
        self.dy = dy;
        self.dirty = true;
    }

    fn body_hits_next(&self, nx: i64, ny: i64, ate: bool) -> bool {
        // Wenn kein Futter gegessen wird, wandert das letzte Segment weg.
        // Deshalb darf der Kopf in das alte Tail-Feld laufen.
        let limit = if ate { self.len } else { self.len.saturating_sub(1) };
        let mut i = 1usize;
        while i < limit && i < XC_SNAKE_MAX {
            if self.xs[i] == nx && self.ys[i] == ny { return true; }
            i += 1;
        }
        false
    }

    fn step(&mut self) {
        if self.dead || self.len == 0 { return; }
        let nx = self.xs[0] + self.dx;
        let ny = self.ys[0] + self.dy;
        let ate = nx == self.food_x && ny == self.food_y;
        if nx < 0 || ny < 0 || nx >= self.board_w || ny >= self.board_h || self.body_hits_next(nx, ny, ate) {
            self.dead = true;
            self.dirty = true;
            return;
        }
        let mut new_len = self.len;
        if ate && new_len < XC_SNAKE_MAX { new_len += 1; }
        let mut i = new_len.saturating_sub(1);
        while i > 0 {
            self.xs[i] = self.xs[i - 1];
            self.ys[i] = self.ys[i - 1];
            i -= 1;
        }
        self.xs[0] = nx;
        self.ys[0] = ny;
        self.len = new_len;
        if ate {
            self.score = self.score.saturating_add(1);
            self.place_food();
        }
        self.dirty = true;
    }
}

fn print_xc_snake_board(shell: &Shell) {
    let sx = get_ram_var(shell, "snake_x").unwrap_or("10").trim().parse::<i64>().unwrap_or(10);
    let sy = get_ram_var(shell, "snake_y").unwrap_or("10").trim().parse::<i64>().unwrap_or(10);
    let fx = get_ram_var(shell, "food_x").unwrap_or("5").trim().parse::<i64>().unwrap_or(5);
    let fy = get_ram_var(shell, "food_y").unwrap_or("5").trim().parse::<i64>().unwrap_or(5);
    let score = get_ram_var(shell, "score").unwrap_or("0");
    let high = get_ram_var(shell, "high").unwrap_or("0");
    let mut out = [0u8; 768];
    let mut len = 0usize;
    fn push(out: &mut [u8; 768], len: &mut usize, bytes: &[u8]) {
        let mut i = 0usize;
        while i < bytes.len() && *len < out.len() {
            out[*len] = bytes[i];
            *len += 1;
            i += 1;
        }
    }
    push(&mut out, &mut len, b"+--------------------+\n");
    let mut yy = 0i64;
    while yy < 20 {
        let mut row = [b' '; 23];
        row[0] = b'|';
        row[21] = b'|';
        row[22] = b'\n';
        let mut xx = 0i64;
        while xx < 20 {
            row[(xx as usize) + 1] = if xx == sx && yy == sy { b'O' } else if xx == fx && yy == fy { b'*' } else { b'.' };
            xx += 1;
        }
        push(&mut out, &mut len, &row);
        yy += 1;
    }
    push(&mut out, &mut len, b"+--------------------+\nSnake: O  Food: *  Score: ");
    push(&mut out, &mut len, score.as_bytes());
    push(&mut out, &mut len, b"  High: ");
    push(&mut out, &mut len, high.as_bytes());
    push(&mut out, &mut len, b"\n");
    if let Ok(text) = core::str::from_utf8(&out[..len]) {
        console::write_fmt(format_args!("{}", text));
    }
}

fn update_xc_highscore(shell: &mut Shell, path: &str, score_var: &str, high_var: &str) {
    let score = get_ram_var(shell, score_var).unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
    let mut data = [0u8; 64];
    let old = match storage::read_file(path, &mut data) {
        Ok(len) => core::str::from_utf8(&data[..len]).unwrap_or("0").trim().parse::<i64>().unwrap_or(0),
        Err(_) => 0,
    };
    let high = if score > old { score } else { old };
    let mut buf = [0u8; 32];
    if let Some(txt) = number_to_ascii(high as f64, &mut buf) {
        let _ = set_ram_var_value(shell, high_var, txt);
        let _ = storage::write_file(path, txt.as_bytes());
    }
}

fn desktop_line_contains(win: &DesktopWindow, needle: &[u8]) -> bool {
    if needle.is_empty() { return true; }
    let mut li = 0usize;
    while li < win.line_count {
        let line = &win.lines[li][..win.line_lens[li].min(DESKTOP_LINE_CAP)];
        if line.len() >= needle.len() {
            let mut i = 0usize;
            while i + needle.len() <= line.len() {
                let mut ok = true;
                let mut j = 0usize;
                while j < needle.len() {
                    if line[i + j] != needle[j] { ok = false; break; }
                    j += 1;
                }
                if ok { return true; }
                i += 1;
            }
        }
        li += 1;
    }
    false
}

fn desktop_window_is_xc_snake(win: &DesktopWindow) -> bool {
    win.open && (win.kind == DesktopWindowKind::Shell || win.kind == DesktopWindowKind::XcGame) && (
        desktop_line_contains(win, b"snake.XC") ||
        desktop_line_contains(win, b"Snake XC") ||
        desktop_line_contains(win, b"Schlange")
    )
}

fn desktop_xc_snake_board_size(win: &DesktopWindow) -> (i64, i64) {
    let bw = if win.w > 8 { (win.w as i64).saturating_sub(4) } else { 20 };
    let bh = if win.h > 10 { (win.h as i64).saturating_sub(8) } else { 20 };
    (bw.max(8).min(XC_SNAKE_MAX_W), bh.max(8).min(XC_SNAKE_MAX_H))
}

fn desktop_xc_snake_set_dir(shell: &mut Shell, dx: i64, dy: i64) {
    shell.snake_game.set_dir(dx, dy);
    let mut bx = [0u8; 32];
    let mut by = [0u8; 32];
    if let Some(tx) = number_to_ascii(dx as f64, &mut bx) { let _ = set_ram_var_value(shell, "dx", tx); }
    if let Some(ty) = number_to_ascii(dy as f64, &mut by) { let _ = set_ram_var_value(shell, "dy", ty); }
}

fn desktop_xc_snake_reset(shell: &mut Shell) {
    let mut bw = 20i64;
    let mut bh = 20i64;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
            let size = desktop_xc_snake_board_size(&shell.desktop.windows[i]);
            bw = size.0;
            bh = size.1;
            break;
        }
        i += 1;
    }
    shell.snake_game.reset(bw, bh);
    let _ = set_ram_var_value(shell, "score", "0");
    let _ = set_ram_var_value(shell, "snake_x", "10");
    let _ = set_ram_var_value(shell, "snake_y", "10");
    let _ = set_ram_var_value(shell, "dx", "1");
    let _ = set_ram_var_value(shell, "dy", "0");
    update_xc_highscore(shell, "/games/snake.high", "score", "high");
}

fn desktop_xc_snake_handle_char(shell: &mut Shell, ch: char) -> bool {
    match ch {
        'w' | 'W' => { desktop_xc_snake_set_dir(shell, 0, -1); true }
        's' | 'S' => { desktop_xc_snake_set_dir(shell, 0, 1); true }
        'a' | 'A' => { desktop_xc_snake_set_dir(shell, -1, 0); true }
        'd' | 'D' => { desktop_xc_snake_set_dir(shell, 1, 0); true }
        'r' | 'R' => { desktop_xc_snake_reset(shell); true }
        _ => false,
    }
}

fn desktop_window_push_snake_board(win: &mut DesktopWindow, game: &SnakeGameState, high: &str, free: u64) {
    win.line_count = 0;
    win.line_lens.fill(0);
    win.lines.fill([0; DESKTOP_LINE_CAP]);
    desktop_window_push_line(win, "Snake XC - laufendes Spiel");
    if game.dead {
        desktop_window_push_line(win, "==============================");
        desktop_window_push_line(win, "        VERLOREN / GAME OVER");
        desktop_window_push_line(win, "        R = Neustart");
        desktop_window_push_line(win, "==============================");
    } else {
        desktop_window_push_line(win, "W A S D / Pfeiltasten, R = Neustart");
    }
    desktop_window_push_u64(win, "Freier Speicher: ", free, " B");

    let bw = game.board_w.max(8).min(XC_SNAKE_MAX_W) as usize;
    let bh = game.board_h.max(8).min(XC_SNAKE_MAX_H) as usize;
    let mut border = [b'-'; XC_SNAKE_ROW_CAP];
    border[0] = b'+';
    border[bw + 1] = b'+';
    if let Ok(line) = core::str::from_utf8(&border[..bw + 2]) { desktop_window_push_line(win, line); }

    let mut yy = 0usize;
    while yy < bh {
        let mut row = [b'.'; XC_SNAKE_ROW_CAP];
        row[0] = b'|';
        row[bw + 1] = b'|';
        let mut i = 0usize;
        while i < game.len && i < XC_SNAKE_MAX {
            let x = game.xs[i];
            let y = game.ys[i];
            if x >= 0 && y >= 0 && (x as usize) < bw && (y as usize) == yy {
                row[(x as usize) + 1] = if i == 0 { b'O' } else { b'o' };
            }
            i += 1;
        }
        if game.food_y >= 0 && (game.food_y as usize) == yy && game.food_x >= 0 && (game.food_x as usize) < bw {
            row[(game.food_x as usize) + 1] = b'*';
        }
        if let Ok(line) = core::str::from_utf8(&row[..bw + 2]) { desktop_window_push_line(win, line); }
        yy += 1;
    }
    if let Ok(line) = core::str::from_utf8(&border[..bw + 2]) { desktop_window_push_line(win, line); }

    let mut score_buf = [0u8; 32];
    let score_txt = number_to_ascii(game.score as f64, &mut score_buf).unwrap_or("0");
    let mut line = [0u8; DESKTOP_LINE_CAP];
    let mut len = 0usize;
    fn push_bytes(line: &mut [u8; DESKTOP_LINE_CAP], len: &mut usize, bytes: &[u8]) {
        let mut i = 0usize;
        while i < bytes.len() && *len < DESKTOP_LINE_CAP {
            line[*len] = bytes[i];
            *len += 1;
            i += 1;
        }
    }
    push_bytes(&mut line, &mut len, b"Snake: O/o  Food: *  Score: ");
    push_bytes(&mut line, &mut len, score_txt.as_bytes());
    push_bytes(&mut line, &mut len, b"  High: ");
    push_bytes(&mut line, &mut len, high.as_bytes());
    if let Ok(text) = core::str::from_utf8(&line[..len]) { desktop_window_push_line(win, text); }
}

fn desktop_xc_snake_tick(shell: &mut Shell) -> Option<usize> {
    let mut win_idx: Option<usize> = None;
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if desktop_window_is_xc_snake(&shell.desktop.windows[i]) {
            win_idx = Some(i);
            break;
        }
        i += 1;
    }
    let idx = match win_idx { Some(v) => v, None => return None };
    let (bw, bh) = desktop_xc_snake_board_size(&shell.desktop.windows[idx]);
    shell.snake_game.ensure_started(bw, bh);

    // XC games tick locally. Do not mark the whole Desktop dirty; otherwise the entire GUI slows down.
    // If the snake is already dead and the Game-Over screen was drawn once, do nothing until R/reset.
    if shell.snake_game.dead && shell.snake_game.game_over_drawn && !shell.snake_game.dirty {
        return None;
    }
    shell.snake_game.tick_acc = shell.snake_game.tick_acc.saturating_add(1);
    let should_move = shell.snake_game.tick_acc >= 4; // Redraw the game only after its state advances.
    if should_move && !shell.snake_game.dead {
        shell.snake_game.tick_acc = 0;
        shell.snake_game.step();
    } else if !shell.snake_game.dirty {
        return None;
    }

    let mut score_buf = [0u8; 32];
    if let Some(txt) = number_to_ascii(shell.snake_game.score as f64, &mut score_buf) {
        let _ = set_ram_var_value(shell, "score", txt);
    }
    let mut x_buf = [0u8; 32];
    let mut y_buf = [0u8; 32];
    if let Some(txt) = number_to_ascii(shell.snake_game.xs[0] as f64, &mut x_buf) { let _ = set_ram_var_value(shell, "snake_x", txt); }
    if let Some(txt) = number_to_ascii(shell.snake_game.ys[0] as f64, &mut y_buf) { let _ = set_ram_var_value(shell, "snake_y", txt); }
    update_xc_highscore(shell, "/games/snake.high", "score", "high");

    let mut high_copy = [0u8; 32];
    let high_src = get_ram_var(shell, "high").unwrap_or("0").as_bytes();
    let high_len = high_src.len().min(high_copy.len());
    high_copy[..high_len].copy_from_slice(&high_src[..high_len]);
    let high_txt = core::str::from_utf8(&high_copy[..high_len]).unwrap_or("0");
    let free = storage::used_bytes().map(|used| storage::CONFIGURED_STORAGE_BYTES.saturating_sub(used)).unwrap_or(0);
    let game_copy = SnakeGameState {
        xs: shell.snake_game.xs,
        ys: shell.snake_game.ys,
        len: shell.snake_game.len,
        dx: shell.snake_game.dx,
        dy: shell.snake_game.dy,
        food_x: shell.snake_game.food_x,
        food_y: shell.snake_game.food_y,
        score: shell.snake_game.score,
        dead: shell.snake_game.dead,
        tick_acc: shell.snake_game.tick_acc,
        seed: shell.snake_game.seed,
        board_w: shell.snake_game.board_w,
        board_h: shell.snake_game.board_h,
        dirty: shell.snake_game.dirty,
        game_over_drawn: shell.snake_game.game_over_drawn,
    };
    desktop_window_push_snake_board(&mut shell.desktop.windows[idx], &game_copy, high_txt, free);
    shell.snake_game.dirty = false;
    if shell.snake_game.dead { shell.snake_game.game_over_drawn = true; }
    Some(idx)
}

fn desktop_fs_error(err: FsError) -> &'static str {
    match err {
        FsError::NoDisk => "Fehler: kein Datenträger.",
        FsError::Io => "Fehler: IO.",
        FsError::InvalidName => "Fehler: ungültiger Name.",
        FsError::NotFound => "Fehler: nicht gefunden.",
        FsError::NoSpace => "Fehler: kein Speicherplatz.",
        FsError::BufferTooSmall => "Fehler: Puffer zu klein.",
        FsError::AlreadyExists => "Fehler: existiert schon.",
        FsError::NotDirectory => "Fehler: kein Ordner.",
        FsError::IsDirectory => "Fehler: ist ein Ordner.",
    }
}


fn render_window_tetris(
    _win: &DesktopWindow,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
    t: &TetrisState,
) {
    if right <= left || bottom <= top {
        return;
    }
    gui_clear_text_rect(left, top, right.saturating_sub(left).saturating_add(1), bottom.saturating_sub(top).saturating_add(1));

    draw_text_limited(left, top, right, tr("Pfeile bewegen | Enter Neustart | X schliesst", "Arrows move | Enter restart | X closes"));
    let mut frame = [[0u8; TETRIS_W]; TETRIS_H];
    tetris_compose_frame(t, &mut frame);
    let board_top = top + 2;
    let board_left = left + 2;
    let max_board_bottom = bottom.saturating_sub(2);
    let mut y = 0usize;
    while y < TETRIS_H && board_top + y <= max_board_bottom {
        let mut x = 0usize;
        while x < TETRIS_W && board_left + x <= right.saturating_sub(1) {
            let ch = if frame[y][x] != 0 { '#' } else { ' ' };
            console::set_cell(board_left + x, board_top + y, Some(ch));
            x += 1;
        }
        y += 1;
    }
    let score_row = bottom;
    let mut score_line = [0u8; 40];
    let mut off = 0usize;
    let _ = append_bytes(&mut score_line, &mut off, b"Score: ");
    let mut tmp = [0u8; 16];
    if let Some(s) = u32_to_ascii(t.score, &mut tmp) {
        let _ = append_bytes(&mut score_line, &mut off, s.as_bytes());
    }
    if !t.running {
        let _ = append_bytes(&mut score_line, &mut off, b"  Game Over");
    }
    let text = core::str::from_utf8(&score_line[..off]).unwrap_or("Score");
    draw_text_limited(left, score_row, right, text);
}

fn desktop_has_open_tetris(shell: &Shell) -> bool {
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
            return true;
        }
        i += 1;
    }
    false
}

fn desktop_push_to_tetris_window(shell: &mut Shell, score: u32) {
    let mut i = 0usize;
    while i < shell.desktop.windows.len() {
        if shell.desktop.windows[i].open && shell.desktop.windows[i].kind == DesktopWindowKind::Tetris {
            desktop_window_push_u64(&mut shell.desktop.windows[i], "Game Over. Score: ", score as u64, "");
            return;
        }
        i += 1;
    }
}

fn desktop_open_tetris(shell: &mut Shell) {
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
        if let Some(active) = shell.desktop.active {
            if active < shell.desktop.windows.len() && shell.desktop.windows[active].open {
                desktop_window_push_line(&mut shell.desktop.windows[active], "Kein freies Fenster mehr.");
            }
        }
        return;
    };
    let offset = i * 2;
    let (cols, rows) = console::dimensions().unwrap_or((80, 25));
    let desired_w = 44usize;
    let desired_h = 28usize;
    let win_w = desired_w.min(cols.saturating_sub(4)).max(28);
    let win_h = desired_h.min(rows.saturating_sub(3)).max(16);
    let start_x = 20usize.saturating_add(offset).min(cols.saturating_sub(win_w).saturating_sub(1));
    let start_y = 3usize.saturating_add(offset).min(rows.saturating_sub(win_h).saturating_sub(1));
    let term = desktop_alloc_task_id(shell);
    shell.desktop.windows[i] = DesktopWindow {
        open: true,
        kind: DesktopWindowKind::Tetris,
        x: start_x,
        y: start_y,
        w: win_w,
        h: win_h,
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
    shell.tetris.reset();
    shell.desktop.active = Some(i);
    desktop_mark_window_opened(shell, i);
}

fn render_tetris() {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Tetris {
        return;
    }
    let t = &mut shell.tetris;

    if !t.ui_drawn {
        console::clear_screen();
        tetris_draw_line(0, "KOSMOS TETRIS");
        tetris_draw_line(1, "Pfeile: links/rechts/unten/oben | Enter: neu | Ctrl+H: zurück");
        tetris_draw_line(2, "Score: 0");
        tetris_draw_line(3, "+----------+");
        let mut y = 0usize;
        while y < TETRIS_H {
            let row = 4 + y;
            console::set_cell(0, row, Some('|'));
            console::set_cell(11, row, Some('|'));
            y += 1;
        }
        tetris_draw_line(4 + TETRIS_H, "+----------+");
        tetris_draw_line(5 + TETRIS_H, "");
        t.ui_drawn = true;
        t.frame_valid = false;
    }

    let mut current = [[0u8; TETRIS_W]; TETRIS_H];
    tetris_compose_frame(t, &mut current);

    let mut y = 0usize;
    while y < TETRIS_H {
        if !t.frame_valid || current[y] != t.last_frame[y] {
            let mut x = 0usize;
            while x < TETRIS_W {
                let ch = if current[y][x] != 0 { '#' } else { ' ' };
                console::set_cell(1 + x, 4 + y, Some(ch));
                x += 1;
            }
            t.last_frame[y] = current[y];
        }
        y += 1;
    }
    t.frame_valid = true;

    if t.last_score != t.score {
        let mut score_line = [0u8; 32];
        let mut off = 0usize;
        let _ = append_bytes(&mut score_line, &mut off, b"Score: ");
        let mut tmp = [0u8; 16];
        if let Some(s) = u32_to_ascii(t.score, &mut tmp) {
            let _ = append_bytes(&mut score_line, &mut off, s.as_bytes());
        }
        let text = core::str::from_utf8(&score_line[..off]).unwrap_or("Score: ?");
        tetris_draw_line(2, text);
        t.last_score = t.score;
    }

    if t.last_running != t.running || t.last_game_over != t.game_over {
        if !t.running {
            tetris_draw_line(5 + TETRIS_H, "Enter zum Starten.");
        } else if t.game_over {
            tetris_draw_line(5 + TETRIS_H, "Game Over. Enter für neues Spiel.");
        } else {
            tetris_draw_line(5 + TETRIS_H, "");
        }
        t.last_running = t.running;
        t.last_game_over = t.game_over;
    }
}

fn tetris_draw_line(row: usize, text: &str) {
    let cols = console::dimensions().map(|(c, _)| c).unwrap_or(80);
    let mut col = 0usize;
    for ch in text.chars() {
        if col >= cols {
            break;
        }
        console::set_cell(col, row, Some(ch));
        col += 1;
    }
    while col < cols {
        console::set_cell(col, row, Some(' '));
        col += 1;
    }
}

fn tetris_compose_frame(t: &TetrisState, out: &mut [[u8; TETRIS_W]; TETRIS_H]) {
    let mut y = 0usize;
    while y < TETRIS_H {
        let mut x = 0usize;
        while x < TETRIS_W {
            out[y][x] = if t.board[y][x] != 0 { 1 } else { 0 };
            x += 1;
        }
        y += 1;
    }

    if t.running && !t.game_over {
        let cells = tetris_piece_cells(t);
        let mut i = 0usize;
        while i < cells.len() {
            let (cx, cy) = cells[i];
            if cx >= 0 && cy >= 0 && (cx as usize) < TETRIS_W && (cy as usize) < TETRIS_H {
                out[cy as usize][cx as usize] = 1;
            }
            i += 1;
        }
    }
}

fn tetris_tick_inner(shell: &mut Shell) -> (bool, Option<u32>) {
    let t = &mut shell.tetris;
    if !t.running || t.game_over {
        return (false, None);
    }
    t.tick_acc = t.tick_acc.saturating_add(1);
    if t.tick_acc < TETRIS_DROP_TICKS {
        return (false, None);
    }
    t.tick_acc = 0;
    match tetris_step_down_with(shell) {
        Some(score) => {
            if shell.mode != ShellMode::Desktop {
                console::set_text_transparent(false);
        shell.mode = ShellMode::Shell;
            }
            (false, Some(score))
        }
        None => (true, None),
    }
}

fn tetris_step_down() -> Option<u32> {
    let mut shell = SHELL.lock();
    if shell.mode != ShellMode::Tetris {
        return None;
    }
    tetris_step_down_with(&mut shell)
}

fn tetris_step_down_with(shell: &mut Shell) -> Option<u32> {
    let t = &mut shell.tetris;
    if !t.running || t.game_over {
        return None;
    }
    if tetris_try_move(t, 0, 1) {
        return None;
    }
    tetris_lock_piece(t);
    if tetris_column_full(t) {
        let score = t.score;
        t.running = false;
        t.game_over = true;
        return Some(score);
    }
    tetris_clear_lines(t);
    tetris_spawn_piece(t);
    None
}

fn tetris_spawn_piece(t: &mut TetrisState) {
    t.spawn_seed = t.spawn_seed.wrapping_mul(1664525).wrapping_add(1013904223);
    t.piece = (t.spawn_seed as usize) % TETRIS_PIECES.len();
    t.rot = 0;
    t.px = (TETRIS_W / 2) as i32;
    t.py = 0;
    if !tetris_can_place(t, t.px, t.py) {
        t.game_over = true;
        t.running = false;
    }
}

fn tetris_piece_cells(t: &TetrisState) -> [(i32, i32); 4] {
    let mut out = [(0i32, 0i32); 4];
    let mut shape = TETRIS_PIECES[t.piece % TETRIS_PIECES.len()];
    let mut r = 0u8;
    while r < t.rot {
        shape = rotate_cells_cw(&shape);
        r += 1;
    }
    let mut i = 0usize;
    while i < shape.len() {
        out[i] = (t.px + shape[i].0, t.py + shape[i].1);
        i += 1;
    }
    out
}

fn tetris_can_place(t: &TetrisState, nx: i32, ny: i32) -> bool {
    let mut shape = TETRIS_PIECES[t.piece % TETRIS_PIECES.len()];
    let mut r = 0u8;
    while r < t.rot {
        shape = rotate_cells_cw(&shape);
        r += 1;
    }
    let mut i = 0usize;
    while i < shape.len() {
        let x = nx + shape[i].0;
        let y = ny + shape[i].1;
        if x < 0 || y < 0 || x >= TETRIS_W as i32 || y >= TETRIS_H as i32 {
            return false;
        }
        if t.board[y as usize][x as usize] != 0 {
            return false;
        }
        i += 1;
    }
    true
}

fn tetris_try_move(t: &mut TetrisState, dx: i32, dy: i32) -> bool {
    let nx = t.px + dx;
    let ny = t.py + dy;
    if tetris_can_place(t, nx, ny) {
        t.px = nx;
        t.py = ny;
        true
    } else {
        false
    }
}

fn tetris_try_rotate(t: &mut TetrisState) {
    let old_rot = t.rot;
    t.rot = (t.rot + 1) % 4;
    if tetris_can_place(t, t.px, t.py) {
        return;
    }
    if tetris_can_place(t, t.px - 1, t.py) {
        t.px -= 1;
        return;
    }
    if tetris_can_place(t, t.px + 1, t.py) {
        t.px += 1;
        return;
    }
    t.rot = old_rot;
}

fn tetris_lock_piece(t: &mut TetrisState) {
    let cells = tetris_piece_cells(t);
    let mut i = 0usize;
    while i < cells.len() {
        let (x, y) = cells[i];
        if x >= 0 && y >= 0 && x < TETRIS_W as i32 && y < TETRIS_H as i32 {
            t.board[y as usize][x as usize] = 1;
        }
        i += 1;
    }
    t.score = t.score.saturating_add(4);
}

fn tetris_column_full(t: &TetrisState) -> bool {
    let mut x = 0usize;
    while x < TETRIS_W {
        let mut full = true;
        let mut y = 0usize;
        while y < TETRIS_H {
            if t.board[y][x] == 0 {
                full = false;
                break;
            }
            y += 1;
        }
        if full {
            return true;
        }
        x += 1;
    }
    false
}

fn tetris_clear_lines(t: &mut TetrisState) {
    let mut y = TETRIS_H;
    while y > 0 {
        y -= 1;
        let mut full = true;
        let mut x = 0usize;
        while x < TETRIS_W {
            if t.board[y][x] == 0 {
                full = false;
                break;
            }
            x += 1;
        }
        if !full {
            continue;
        }
        let mut yy = y;
        while yy > 0 {
            t.board[yy] = t.board[yy - 1];
            yy -= 1;
        }
        t.board[0] = [0; TETRIS_W];
        t.score = t.score.saturating_add(100);
        y += 1;
    }
}
