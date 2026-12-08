#![allow(unused_assignments, unused_mut, unreachable_code, dead_code, unused_parens, unused_variables)]
use crate::console;
#[path = "fluent_shell.rs"]
mod fluent_shell;
use fluent_shell::*;
#[path = "desktop_terminal.rs"]
mod desktop_terminal;
use desktop_terminal::{desktop_window_insert_char, desktop_window_backspace, desktop_window_push_line, desktop_window_push_u64};
/// Desktop queue overflow counter, displayed by `futrodiag`.
pub fn desktop_key_overflow_count() -> usize { fluent_shell::fluent_keyboard_overflows() }
pub fn ui_translate(de:&'static str,en:&'static str)->&'static str{tr(de,en)}
// Keep shared shell state and the established command/window call paths.
include!("shell_state.rs");
include!("shell_core.rs");
include!("shell_commands.rs");
include!("script_engine.rs");
include!("desktop_events.rs");
include!("desktop_paint.rs");
include!("desktop_windows.rs");
include!("edt.rs");
include!("games_runtime.rs");
include!("login_flow.rs");
include!("setup_flow.rs");

include!("setup_ui.rs");

/// Repaint only the update settings rows while the streaming downloader owns TCP.
pub fn update_progress_paint(){{let s=SHELL.lock();fluent_shell::fluent_update_invalidate(&s);}fluent_shell::fluent_render_dirty();}


/// Re-present the current desktop or text console after a display recovery.
pub fn screen_recovery_redraw(){
    if crate::usb_hid::native_mouse_ready(){console::mouse_set_enabled(true);}
    let desktop={SHELL.lock().mode==ShellMode::Desktop};
    if desktop{fluent_shell::fluent_render_full();}else{console::recover_framebuffer();}
}
/// Fast media presentation is deliberately outside the 20-Hz UI tick.
pub fn media_ui_poll(){fluent_shell::fluent_media_poll_fast();}
pub fn energy_saver_active()->bool{crate::scrndrv::energy_saver_active()}
pub fn enter_energy_saver(){crate::scrndrv::enter_energy_saver();}

/// Keep keyboard/mouse responsive during a synchronous TLS wait that was
/// started outside a Shell critical section (media/image background service).
/// If the caller entered TLS from a desktop event while SHELL is locked, this
/// deliberately does nothing rather than recursively deadlocking the UI.
pub fn network_input_pump(){
    let Some(probe)=SHELL.try_lock() else{return;};drop(probe);
    crate::interrupts::poll_legacy_input();
    crate::interrupts::dispatch_queued_keyboard(12);
    crate::interrupts::dispatch_queued_mouse(12);
    crate::usb_hid::poll();
}

/// Cooperative browser/media yield used by synchronous TLS and image decode
/// work that runs outside a desktop critical section. Input is serviced on
/// every call; dirty FluentWave regions are presented at most once per PIT
/// tick so network traffic cannot turn into a redraw storm.
pub fn network_ui_yield(){
    // During fast navigation only poll low-level input at a bounded cadence;
    // avoid recursively dispatching clicks that could start a second request.
    static LAST:core::sync::atomic::AtomicU64=core::sync::atomic::AtomicU64::new(u64::MAX);
    let now=crate::networkhandle::clock_ticks();
    if LAST.swap(now,core::sync::atomic::Ordering::Relaxed)==now{return;}
    if crate::browser::fast_load_active(){crate::interrupts::poll_legacy_input();return;}
    network_input_pump();
    let Some(probe)=SHELL.try_lock() else{return;};
    let desktop=probe.mode==ShellMode::Desktop;drop(probe);
    if desktop{fluent_shell::fluent_render_dirty();}
}

/// Browser image/media content changed outside a desktop event. Dirty only the
/// browser windows instead of invalidating a synthetic 4096x2160 desktop area.
pub fn browser_content_updated(){
    let mut shell=SHELL.lock();if shell.mode!=ShellMode::Desktop{return;}
    let n=shell.desktop.windows.len();for i in 0..n{if shell.desktop.windows[i].open&&!shell.desktop.windows[i].minimized&&shell.desktop.windows[i].kind==DesktopWindowKind::Browser{desktop_mark_window_dirty(&mut shell,i);}}
}

/// Run bounded game work outside the shell critical section.
pub fn connect_four_poll(){
 let visible={let s=SHELL.lock();s.mode==ShellMode::Desktop&&s.desktop.windows.iter().any(|w|w.open&&!w.minimized&&w.kind==DesktopWindowKind::Info&&w.ui_page==14)};
 if visible&&crate::connect_four::poll(){let s=SHELL.lock();for w in &s.desktop.windows{if w.open&&!w.minimized&&w.kind==DesktopWindowKind::Info&&w.ui_page==14{crate::fluent::invalidate(crate::fluent::Rect::new(w.x*8,w.y*16,w.w*8,w.h*16));}}}
}
