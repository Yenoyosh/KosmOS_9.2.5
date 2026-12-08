use crate::cpuhandle;
use crate::input::InputEvent;
use crate::interrupts;
use crate::protect;
use crate::storage::{self, FsError, NodeMeta, PATH_LEN};
use crate::sync::Locked;
use crate::xc;

#[cfg(target_arch = "x86_64")]
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use x86_64::instructions::hlt;
use x86_64::instructions::interrupts as cpu_interrupts;
use x86_64::instructions::port::Port;

const EDITOR_CAP: usize = 5 * 1024 * 1024;

// Keep script buffers modest: large stack frames can fault on bare-metal kernels.
const SCRIPT_BUF_CAP: usize = 8 * 1024;
const RUN_RESUME_CAP: usize = 8 * 1024;
const FS_COPY_BUF_CAP: usize = 2048;
const EDITOR_STATUS_CAP: usize = 96;
const EDITOR_MAX_COLS: usize = 160;
const EDITOR_MAX_ROWS: usize = 64;
const EDITOR_TOP_ROWS: usize = 2;
const EXPLORER_MAX_ENTRIES: usize = 64; // GUI page cap; on-disk KosmFS V8 allows 128 entries
const EXPLORER_TOP_ROWS: usize = 4;
const DESKTOP_INPUT_CAP: usize = 128;
const DESKTOP_LINE_CAP: usize = 80;
const DESKTOP_SCROLLBACK: usize = 32;
const DESKTOP_CAPTURE_CAP: usize = 8192;
const DESKTOP_EDITOR_CAP: usize = 2048;
const DESKTOP_TEXT_CLIP_CAP: usize = DESKTOP_EDITOR_CAP;
const DESKTOP_FILE_ROWS: usize = 18;
const DESKTOP_FILE_COL_WIDTH: usize = 26;
const DESKTOP_FILE_HIT_WIDTH: usize = 25;
// The desktop canvas uses the dimensions reported by the framebuffer.
const DESKTOP_CANVAS_MAX_COLS: usize = 86;
const CURSOR_BLINK_TICKS: usize = 18;
const MAX_RUN_DEPTH: usize = 16;
const MAX_LOOP_COUNT: usize = 1000;
const MAX_RAM_VARS: usize = 64;
const RAM_VAR_NAME_MAX: usize = 24;
const RAM_VAR_VALUE_MAX: usize = 256;
const SUBST_OUT_MAX: usize = 512;
const GAMES_DIR_PATH: &str = "/games";
const SNAKE_XC_PATH: &str = "/games/snake.xc";
const SHELL_HISTORY_MAX: usize = 16;
const MAX_SCRIPT_LINES: usize = 256;
const MAX_SCRIPT_LABELS: usize = 256;
const CLIPBOARD_MAX: usize = 1024;
const CLIPBOARD_PATH: &str = "/SYSTEM/cache/clipboard.txt";
const CLIPBOARD_CLEAR_SCRIPT_PATH: &str = "/SYSTEM/tools/clearcacheclipboard.run";
const USERINFO_DIR_PATH: &str = "/SYSTEM/userinfo";
const AUTH_PATH: &str = "/SYSTEM/userinfo/user.auth";
const BACKUP_RESET_CODE_PATH: &str = "/SYSTEM/userinfo/backup-resetcode.txt";
const USER_FONT_PATH: &str = "/SYSTEM/userinfo/font.txt";
const USER_LANG_PATH: &str = "/SYSTEM/userinfo/lang.txt";
const SETUP_MARKER_PATH: &str = "/SYSTEM/setup.done";
const INTRO_MARKER_PATH: &str = "/SYSTEM/intro.done";
const START_MODE_PATH: &str = "/SYSTEM/userinfo/startmode.txt";
const AUTH_MAX_LEN: usize = 12;
const KRNL_MAGIC: &str = "KosmOSv6\\krnl";
const BANNER: [&str; 5] = [
    r" _  __                          ___    ____  ",
    r"| |/ /   ___   ___  _ __ ___   / _ \  / ___| ",
    r"| ' /   / _ \ / __|| '_ ` _ \ | | | | \___ \ ",
    r"| . \  | (_) |\__ \| | | | | || |_| |  ___) |",
    r"|_|\_\  \___/ |___/|_| |_| |_| \___/  |____/ ",
];

pub static KERNEL_ALIVE: AtomicBool = AtomicBool::new(true);
pub static SHELL_ALIVE: AtomicBool = AtomicBool::new(true);
pub static KEYBOARD_ALIVE: AtomicBool = AtomicBool::new(true);
pub static STORAGE_ALIVE: AtomicBool = AtomicBool::new(true);
pub static MOUSE_ALIVE: AtomicBool = AtomicBool::new(true);
static PRIMARY_MOUSE_RIGHT: AtomicBool = AtomicBool::new(false);
// Browser live status is repainted from the normal main loop, never from the timer IRQ.
static BROWSER_LIVE_LAST_TICK: AtomicU64 = AtomicU64::new(u64::MAX);
static RUN_ABORT_REQUESTED: AtomicBool = AtomicBool::new(false);
static EXEC_PENDING: AtomicBool = AtomicBool::new(false);
static EDITOR_SAVE_PENDING: AtomicBool = AtomicBool::new(false);
static EDITOR_COPY_PENDING: AtomicBool = AtomicBool::new(false);
static EDITOR_PASTE_PENDING: AtomicBool = AtomicBool::new(false);
static LANG_US: AtomicBool = AtomicBool::new(false);
static LANG_TS: AtomicBool = AtomicBool::new(false);
static DESKTOP_FONT_INDEX: AtomicUsize = AtomicUsize::new(0);
static DESKTOP_FULL_REDRAW_REQUESTED: AtomicBool = AtomicBool::new(false);
static DESKTOP_FIRST_GUI_LOAD_DRAW_DONE: AtomicBool = AtomicBool::new(false);
static INSTALL_COPY_FAILS: AtomicU8 = AtomicU8::new(0);
static INSTALL_COPY_SKIP_STICK_MODE: AtomicBool = AtomicBool::new(false);
static DESKTOP_DIRTY_FLAGS: AtomicUsize = AtomicUsize::new(DESKTOP_DIRTY_FULL);
static DESKTOP_DIRTY_LINE_ROW: AtomicUsize = AtomicUsize::new(usize::MAX);
const DESKTOP_DIRTY_NONE: usize = 0;
const DESKTOP_DIRTY_FILES: usize = 1 << 0;
const DESKTOP_DIRTY_WINDOWS: usize = 1 << 1;
const DESKTOP_DIRTY_LOGO: usize = 1 << 2;
const DESKTOP_DIRTY_FULL: usize = 1 << 3;
const DESKTOP_DIRTY_LINE: usize = 1 << 4;
const DESKTOP_DIRTY_RECTS: usize = 1 << 5;
const KOSMOS_VERSION_TEXT: &str = crate::version::TEXT;
static DESKTOP_BLACK_GUI: AtomicBool = AtomicBool::new(false);
static DESKTOP_WALLPAPER_ACCENT: AtomicBool = AtomicBool::new(true);
static POWER_SAVE_MODE: AtomicBool = AtomicBool::new(false);
static BATTERY_LOW_WARNED: AtomicBool = AtomicBool::new(false);
static BATTERY_LAST_PERCENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static CRITICAL_SHUTDOWN_TICKS: AtomicUsize = AtomicUsize::new(0);
static DESKTOP_LAST_HOVER_CELL: AtomicUsize = AtomicUsize::new(usize::MAX);
const BATTERY_STATUS_PATH: &str = "/SYSTEM/userinfo/battery.txt";
const BATTERY_RULES_PATH: &str = "/SYSTEM/userinfo/batteryrules.cfg";
const CRITICAL_SHUTDOWN_TICK_LIMIT: usize = 1200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellMode {
    Shell,
    Editor,
    Explorer,
    Tetris,
    Desktop,
    Recovery,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BootPhase {
    LoadSystemFiles,
    LoadProtectSettings,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthState {
    SetupChooseLanguage,
    SetupAskPassword,
    SetupConfirmPassword,
    SetupAskBackupCode,
    SetupAppearance,
    SetupChooseInstallDir,
    SetupRemoveUsbBeforeReboot,
    SetupCopyFailChoice,
    SetupUefiFileInstallConfirm,
    SetupKosmfsEraseChoice,
    SetupChooseStartMode,
    LoginPrompt,
    LoginResetConfirm,
    LoginResetCode,
    LoginResetNewPassword,
    LoginResetConfirmPassword,
    IntroContinue,
    Ready,
}

struct EditorState {
    path: [u8; PATH_LEN],
    path_len: usize,
    content: crate::paged_edt::Document,
    len: usize,
    cursor: usize,
    view_line: usize,
    status: [u8; EDITOR_STATUS_CAP],
    status_len: usize,
    mouse_left_prev: bool,
    cursor_visible: bool,
    blink_ticks: usize,
    last_rows: usize,
    last_cols: usize,
    screen_init: bool,
    screen: [[u8; EDITOR_MAX_COLS]; EDITOR_MAX_ROWS],
    select_anchor: usize,
    select_cursor: usize,
    select_active: bool,
    mouse_dragging: bool,
    edge_repeat_count: u8,
}

struct ExplorerState {
    selected: usize,
    scroll: usize,
    mouse_left_prev: bool,
    list_len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DesktopWindowKind {
    Shell,
    XcGame,
    Tetris,
    Editor,
    FilePicker,
    Settings,
    Info,
    Browser,
}

#[derive(Clone, Copy)]
struct DesktopWindow {
    ui_page: usize,
    ui_scroll: usize,
    ui_selected: usize,
    ui_grid: bool,
    ui_input_all: bool,
    ui_dialog: u8,
    editor_dirty: bool,
    ui_close_after_save: bool,
    open: bool,
    minimized: bool,
    maximized: bool,
    restore_x: usize,
    restore_y: usize,
    restore_w: usize,
    restore_h: usize,
    kind: DesktopWindowKind,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    terminal_id: u8,
    input: [u8; DESKTOP_INPUT_CAP],
    input_len: usize,
    cursor: usize,
    lines: [[u8; DESKTOP_LINE_CAP]; DESKTOP_SCROLLBACK],
    line_lens: [usize; DESKTOP_SCROLLBACK],
    line_count: usize,
    shell_scroll: usize,
    editor_path: [u8; PATH_LEN],
    editor_path_len: usize,
    editor_content: [u8; DESKTOP_EDITOR_CAP],
    editor_len: usize,
    editor_cursor: usize,
    editor_view_line: usize,
    editor_last_caret_visual_row: usize,
    editor_last_view_line: usize,
    editor_edge_repeat_count: u8,
    editor_sel_anchor: usize,
    editor_sel_cursor: usize,
    editor_select_active: bool,
    editor_mouse_dragging: bool,
    editor_status: [u8; 64],
    editor_status_len: usize,
}

impl DesktopWindow {
    const fn empty() -> Self {
        Self {
            ui_page: 0, ui_scroll: 0, ui_selected: usize::MAX, ui_grid: false, ui_input_all: false,
            ui_dialog: 0, editor_dirty: false, ui_close_after_save: false,
            open: false,
            minimized: false,
            maximized: false,
            restore_x: 0,
            restore_y: 0,
            restore_w: 0,
            restore_h: 0,
            kind: DesktopWindowKind::Shell,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            terminal_id: 0,
            input: [0; DESKTOP_INPUT_CAP],
            input_len: 0,
            cursor: 0,
            lines: [[0; DESKTOP_LINE_CAP]; DESKTOP_SCROLLBACK],
            line_lens: [0; DESKTOP_SCROLLBACK],
            line_count: 0,
            shell_scroll: 0,
            editor_path: [0; PATH_LEN],
            editor_path_len: 0,
            editor_content: [0; DESKTOP_EDITOR_CAP],
            editor_len: 0,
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
        }
    }
}

struct DesktopState {
    ui_context_owner: u8,
    context_px: usize,
    context_py: usize,
    ui_start_tasks: bool,
    clipboard_cut: bool,
    ui_last_title: u8,
    ui_last_title_tick: u64,
    ui_last_file: u8,
    ui_last_file_entry: usize,
    ui_last_file_tick: u64,
    ui_resize_edges: u8,
    ui_resize_origin: [usize; 4],
    ui_resize_pointer: [usize; 2],
    ui_drag_target: [usize; 2],
    ui_drag_cached: bool,
    ui_drag_prepare: bool,
    ui_tooltip: crate::fluent_layout::Rect,
    windows: [DesktopWindow; 6],
    active: Option<usize>,
    dragging: Option<usize>,
    resizing: Option<usize>,
    drag_dx: usize,
    drag_dy: usize,
    click_ticks: usize,
    last_click_icon: bool,
    last_click_entry: usize,
    next_terminal_id: u8,
    selected_entry: usize,
    file_list_len: usize,
    dragging_entry: Option<usize>,
    dragging_entry_start_x: usize,
    dragging_entry_start_y: usize,
    dragging_entry_moved: bool,
    file_icon_x: [usize; EXPLORER_MAX_ENTRIES],
    file_icon_y: [usize; EXPLORER_MAX_ENTRIES],
    context_menu: bool,
    context_x: usize,
    context_y: usize,
    context_entry: usize,
    desktop_history_nav: Option<usize>,
    clipboard_path: [u8; PATH_LEN],
    clipboard_path_len: usize,
    text_clipboard: [u8; DESKTOP_TEXT_CLIP_CAP],
    text_clipboard_len: usize,
    rename_active: bool,
    rename_entry: usize,
    rename_buf: [u8; 48],
    rename_len: usize,
    dirty_rect_active: bool,
    start_menu_open: bool,
    start_menu_anim: u8,
    start_menu_closing: bool,
    dirty_x: usize,
    dirty_y: usize,
    dirty_w: usize,
    dirty_h: usize,
    dirty2_active: bool,
    dirty2_x: usize,
    dirty2_y: usize,
    dirty2_w: usize,
    dirty2_h: usize,
    dirty3_active: bool,
    dirty3_x: usize,
    dirty3_y: usize,
    dirty3_w: usize,
    dirty3_h: usize,
    dirty4_active: bool,
    dirty4_x: usize,
    dirty4_y: usize,
    dirty4_w: usize,
    dirty4_h: usize,
}

impl DesktopState {
    const fn new() -> Self {
        Self {
            ui_context_owner: 0, context_px: 0, context_py: 0, ui_start_tasks: false, clipboard_cut: false,
            ui_last_title: 0, ui_last_title_tick: u64::MAX, ui_last_file: 0,
            ui_last_file_entry: usize::MAX, ui_last_file_tick: u64::MAX,
            ui_resize_edges: 0, ui_resize_origin: [0;4], ui_resize_pointer: [0;2],
            ui_drag_target: [0;2], ui_drag_cached: false, ui_drag_prepare: false,
            ui_tooltip: crate::fluent_layout::Rect::EMPTY,
            windows: [
                DesktopWindow::empty(),
                DesktopWindow::empty(),
                DesktopWindow::empty(),
                DesktopWindow::empty(),
                DesktopWindow::empty(),
                DesktopWindow::empty(),
            ],
            active: None,
            dragging: None,
            resizing: None,
            drag_dx: 0,
            drag_dy: 0,
            click_ticks: 255,
            last_click_icon: false,
            last_click_entry: EXPLORER_MAX_ENTRIES,
            next_terminal_id: 1,
            selected_entry: 0,
            file_list_len: 0,
            dragging_entry: None,
            dragging_entry_start_x: 0,
            dragging_entry_start_y: 0,
            dragging_entry_moved: false,
            file_icon_x: [0; EXPLORER_MAX_ENTRIES],
            file_icon_y: [0; EXPLORER_MAX_ENTRIES],
            context_menu: false,
            context_x: 0,
            context_y: 0,
            context_entry: EXPLORER_MAX_ENTRIES,
            desktop_history_nav: None,
            clipboard_path: [0; PATH_LEN],
            clipboard_path_len: 0,
            text_clipboard: [0; DESKTOP_TEXT_CLIP_CAP],
            text_clipboard_len: 0,
            rename_active: false,
            rename_entry: EXPLORER_MAX_ENTRIES,
            rename_buf: [0; 48],
            rename_len: 0,
            dirty_rect_active: false,
            start_menu_open: false,
            start_menu_anim: 0,
            start_menu_closing: false,
            dirty_x: 0,
            dirty_y: 0,
            dirty_w: 0,
            dirty_h: 0,
            dirty2_active: false,
            dirty2_x: 0,
            dirty2_y: 0,
            dirty2_w: 0,
            dirty2_h: 0,
            dirty3_active: false,
            dirty3_x: 0,
            dirty3_y: 0,
            dirty3_w: 0,
            dirty3_h: 0,
            dirty4_active: false,
            dirty4_x: 0,
            dirty4_y: 0,
            dirty4_w: 0,
            dirty4_h: 0,
        }
    }
}

const TETRIS_W: usize = 10;
const TETRIS_H: usize = 20;
const TETRIS_DROP_TICKS: usize = 9;
const TETRIS_PIECES: [[(i32, i32); 4]; 4] = [
    // O
    [(0, 0), (1, 0), (0, 1), (1, 1)],
    // I
    [(-1, 0), (0, 0), (1, 0), (2, 0)],
    // T
    [(-1, 0), (0, 0), (1, 0), (0, 1)],
    // L
    [(-1, 0), (0, 0), (1, 0), (1, 1)],
];

struct Shell {
    setup_ui: SetupUi,
    mode: ShellMode,
    buffer: [u8; 256],
    len: usize,
    cursor: usize,
    prompt_row: usize,
    prompt_col: usize,
    mouse_left_prev: bool,
    mouse_right_prev: bool,
    cursor_visible: bool,
    blink_ticks: usize,
    history: [[u8; 256]; SHELL_HISTORY_MAX],
    history_lens: [usize; SHELL_HISTORY_MAX],
    history_len: usize,
    history_nav: Option<usize>,
    run_depth: usize,
    ram_var_names: [[u8; RAM_VAR_NAME_MAX]; MAX_RAM_VARS],
    ram_var_name_lens: [usize; MAX_RAM_VARS],
    ram_var_values: [[u8; RAM_VAR_VALUE_MAX]; MAX_RAM_VARS],
    ram_var_value_lens: [usize; MAX_RAM_VARS],
    cwd: [u8; PATH_LEN],
    cwd_len: usize,
    perms_inf: bool,
    perms_inf_confirm_pending: bool,
    enduserprofile_confirm_stage: u8,
    awaiting_ramvar_input: bool,
    pending_ramvar_name: [u8; RAM_VAR_NAME_MAX],
    pending_ramvar_name_len: usize,
    install_dir: [u8; PATH_LEN],
    install_dir_len: usize,





    run_resume_active: bool,
    run_resume_data: [u8; RUN_RESUME_CAP],
    run_resume_len: usize,
    run_resume_pc: usize,
    run_goto_pending: bool,
    run_goto_target: usize,
    auth_state: AuthState,
    lang_us: bool,
    auth_password: [u8; crate::hsh::ENCODED_LEN],
    auth_password_len: usize,
    setup_first_password: [u8; AUTH_MAX_LEN],
    setup_first_password_len: usize,
    login_field_active: bool,
    boot_phase: BootPhase,
    editor: EditorState,
    explorer: ExplorerState,
    tetris: TetrisState,
    snake_game: SnakeGameState,
    desktop: DesktopState,
}

static SHELL: Locked<Shell> = Locked::new(Shell {
    mode: ShellMode::Shell,
    buffer: [0; 256],
    len: 0,
    cursor: 0,
    prompt_row: 0,
    prompt_col: 0,
    mouse_left_prev: false,
    mouse_right_prev: false,
    cursor_visible: true,
    blink_ticks: 0,
    history: [[0; 256]; SHELL_HISTORY_MAX],
    history_lens: [0; SHELL_HISTORY_MAX],
    history_len: 0,
    history_nav: None,
    run_depth: 0,
    ram_var_names: [[0; RAM_VAR_NAME_MAX]; MAX_RAM_VARS],
    ram_var_name_lens: [0; MAX_RAM_VARS],
    ram_var_values: [[0; RAM_VAR_VALUE_MAX]; MAX_RAM_VARS],
    ram_var_value_lens: [0; MAX_RAM_VARS],
    cwd: {
        let mut path = [0u8; PATH_LEN];
        path[0] = b'/';
        path
    },
    cwd_len: 1,
    perms_inf: false,
    perms_inf_confirm_pending: false,
    enduserprofile_confirm_stage: 0,
    awaiting_ramvar_input: false,
    pending_ramvar_name: [0; RAM_VAR_NAME_MAX],
    pending_ramvar_name_len: 0,
    install_dir: [0; PATH_LEN],
    install_dir_len: 0,





    run_resume_active: false,
    run_resume_data: [0; RUN_RESUME_CAP],
    run_resume_len: 0,
    run_resume_pc: 0,
    run_goto_pending: false,
    run_goto_target: 0,
    auth_state: AuthState::Ready,
    lang_us: false,
    auth_password: [0; crate::hsh::ENCODED_LEN],
    auth_password_len: 0,
    setup_ui: SetupUi::new(),
    setup_first_password: [0; AUTH_MAX_LEN],
    setup_first_password_len: 0,
    login_field_active: false,
    boot_phase: BootPhase::LoadSystemFiles,
    editor: EditorState::new(),
    explorer: ExplorerState::new(),
    tetris: TetrisState::new(),
    snake_game: SnakeGameState::new(),
    desktop: DesktopState::new(),
});
