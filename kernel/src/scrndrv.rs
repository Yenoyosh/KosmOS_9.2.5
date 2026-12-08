//! ScrnDrv: framebuffer health tracking, activity-triggered re-presentation,
//! and a low-work black-screen energy saver. Hardware-specific EDID/mode-set
//! support remains a later driver step; this layer never pretends to program
//! the AMD display engine when it cannot.
use core::sync::atomic::{AtomicBool,AtomicU64,Ordering};
use crate::spinlock::SpinLock;
use crate::console::FramebufferSnapshot;

static READY:AtomicBool=AtomicBool::new(false);
static ENERGY_SAVER:AtomicBool=AtomicBool::new(false);
static WAKE_ARMED:AtomicBool=AtomicBool::new(false);
static RECOVERY_PENDING:AtomicBool=AtomicBool::new(false);
static LAST_ACTIVITY:AtomicU64=AtomicU64::new(0);
static LAST_POLL:AtomicU64=AtomicU64::new(0);
static WAKE_ARM_AT:AtomicU64=AtomicU64::new(0);
static SNAPSHOT:SpinLock<Option<FramebufferSnapshot>>=SpinLock::new(None);
const PROBE_INTERVAL:u64=20; // about one second on the current PIT clock
const IDLE_RECOVERY_TICKS:u64=40;
const WAKE_DEBOUNCE_TICKS:u64=6; // discard queued HID reports for about 300 ms

pub fn init(){
    let now=crate::networkhandle::clock_ticks();
    let snap=crate::console::framebuffer_snapshot();
    *SNAPSHOT.lock()=snap;
    READY.store(snap.is_some(),Ordering::Release);
    let _=crate::futro_gpu::compat_display_unblank();
    LAST_ACTIVITY.store(now,Ordering::Relaxed);
    LAST_POLL.store(now,Ordering::Relaxed);
}

fn sample_descriptor()->Option<FramebufferSnapshot>{crate::console::framebuffer_snapshot()}

/// Called from the main loop. A changed framebuffer descriptor requests a full
/// repaint. A stable boot framebuffer cannot prove that a VGA/HDMI cable is
/// physically connected, so true AMD hot-plug/mode-set remains hardware work.
pub fn poll(){
    let now=crate::networkhandle::clock_ticks();
    if ENERGY_SAVER.load(Ordering::Acquire)&&!WAKE_ARMED.load(Ordering::Acquire)&&now>=WAKE_ARM_AT.load(Ordering::Relaxed){
        WAKE_ARMED.store(true,Ordering::Release);
    }
    let last=LAST_POLL.load(Ordering::Relaxed);
    if now.saturating_sub(last)<PROBE_INTERVAL{return;}
    LAST_POLL.store(now,Ordering::Relaxed);
    // The boot framebuffer descriptor itself does not change when a cable is
    // removed/reinserted. On the known FUTRO HD 6250 path, reassert only the
    // standard VGA display-enable latch at this low polling rate. No timings,
    // clocks or AMD MMIO registers are touched.
    if !ENERGY_SAVER.load(Ordering::Acquire){let _=crate::futro_gpu::compat_display_unblank();}
    let current=sample_descriptor();
    let mut old=SNAPSHOT.lock();
    if current!=*old{
        *old=current;
        READY.store(current.is_some(),Ordering::Release);
        if current.is_some(){RECOVERY_PENDING.store(true,Ordering::Release);}
    }
}

/// 0 = ordinary input, 1 = idle framebuffer recovery, 2 = wake input consumed,
/// 3 = stale/queued input consumed while power-save wake is still debouncing.
pub fn on_input()->u8{
    let now=crate::networkhandle::clock_ticks();
    if ENERGY_SAVER.load(Ordering::Acquire){
        if !WAKE_ARMED.load(Ordering::Acquire){return 3;}
        ENERGY_SAVER.store(false,Ordering::Release);
        WAKE_ARMED.store(false,Ordering::Release);
        LAST_ACTIVITY.store(now,Ordering::Relaxed);
        RECOVERY_PENDING.store(false,Ordering::Release);
        return 2;
    }
    let previous=LAST_ACTIVITY.swap(now,Ordering::Relaxed);
    if previous!=0&&now.saturating_sub(previous)>=IDLE_RECOVERY_TICKS{
        let _=crate::futro_gpu::compat_display_unblank();
        RECOVERY_PENDING.store(true,Ordering::Release);
        return 1;
    }
    0
}

pub fn enter_energy_saver(){
    let now=crate::networkhandle::clock_ticks();
    LAST_ACTIVITY.store(now,Ordering::Relaxed);
    WAKE_ARMED.store(false,Ordering::Release);
    WAKE_ARM_AT.store(now.saturating_add(WAKE_DEBOUNCE_TICKS),Ordering::Relaxed);
    if !ENERGY_SAVER.swap(true,Ordering::AcqRel){crate::console::blank_framebuffer();}
}
pub fn energy_saver_active()->bool{ENERGY_SAVER.load(Ordering::Acquire)}
pub fn request_recovery(){RECOVERY_PENDING.store(true,Ordering::Release);}
pub fn take_recovery_request()->bool{RECOVERY_PENDING.swap(false,Ordering::AcqRel)}
pub fn framebuffer_snapshot()->Option<FramebufferSnapshot>{sample_descriptor()}
pub fn ready()->bool{READY.load(Ordering::Acquire)}

/// Re-sample the descriptor immediately. This is diagnostic only; it never
/// claims a physical cable transition that the boot framebuffer cannot expose.
pub fn probe_now()->bool{
    let _=crate::futro_gpu::compat_display_unblank();
    let current=sample_descriptor();
    let changed={let mut old=SNAPSHOT.lock();let changed=*old!=current;*old=current;changed};
    READY.store(current.is_some(),Ordering::Release);
    if changed&&current.is_some(){RECOVERY_PENDING.store(true,Ordering::Release);}
    changed
}
/// Safe display recovery: refresh the descriptor snapshot and force a complete
/// re-presentation. Hardware-specific EDID/PLL programming is intentionally not
/// faked here.
pub fn reset_display()->bool{
    let hw_unblank=crate::futro_gpu::compat_display_unblank();
    let _=probe_now();
    let ok=READY.load(Ordering::Acquire);
    if ok{RECOVERY_PENDING.store(true,Ordering::Release);}
    ok||hw_unblank
}
pub fn status()->&'static str{
    if energy_saver_active(){if WAKE_ARMED.load(Ordering::Acquire){"Energy Saver active; waiting for new keyboard or mouse input"}else{"Energy Saver active; flushing queued input before wake"}}
    else if ready()&&crate::futro_gpu::target_hd6250_ready(){"Framebuffer available; FUTRO VGA unblank + full re-presentation ready"}
    else if ready(){"Framebuffer available; software recovery/re-presentation ready"}
    else{"Framebuffer unavailable or invalid"}
}
