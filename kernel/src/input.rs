#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Printable(char),
    Enter,
    Backspace,
    CtrlS,
    CtrlH,
    CtrlC,
    CtrlV,
    CtrlK,
    CtrlE,
    Left,
    Right,
    Up,
    Down,
}


use core::sync::atomic::{AtomicBool, Ordering};

// Native USB repeat events mark this for the duration of shell dispatch.  The
// editor uses it to distinguish an initial key press from a held-key repeat.
static REPEAT_DISPATCH: AtomicBool = AtomicBool::new(false);

pub fn set_repeat_dispatch(repeat: bool) {
    REPEAT_DISPATCH.store(repeat, Ordering::SeqCst);
}

pub fn repeat_dispatch() -> bool {
    REPEAT_DISPATCH.load(Ordering::SeqCst)
}

pub fn repeatable(event: InputEvent) -> bool {
    matches!(event,
        InputEvent::Printable(_) |
        InputEvent::Enter |
        InputEvent::Backspace |
        InputEvent::Left |
        InputEvent::Right |
        InputEvent::Up |
        InputEvent::Down
    )
}

/// Non-text shortcuts use a separate channel so the established terminal event
/// enum and all of its exhaustive command matches remain compatible.
#[repr(u8)]
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum UiShortcut { Rename=0,Cut=1,Escape=2,SelectAll=3,NextWindow=4,CloseWindow=5,StartMenu=6,Yoshu=7,Screenshot=8 }
static UI_SHORTCUTS:core::sync::atomic::AtomicUsize=core::sync::atomic::AtomicUsize::new(0);
pub fn request_shortcut(s:UiShortcut){UI_SHORTCUTS.fetch_or(1usize<<(s as u8),Ordering::Relaxed);}
pub fn take_shortcuts()->usize{UI_SHORTCUTS.swap(0,Ordering::Relaxed)}
