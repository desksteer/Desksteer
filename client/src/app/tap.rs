//! Watching the mouse and the keys, and nothing more than that they were used: a listen-only event tap. It cannot
//! change or hold back an event, and nothing of an event is kept: only its kind, its place and the process it came
//! from reach the app, to tell the person's input from the Driver's.
//!
//! The system lets an app watch only with the person's permission (Input Monitoring). Whether it is given is asked
//! without asking for it; without it there is no tap, and the app says that pausing on activity is off.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

use objc2_core_foundation::{kCFRunLoopCommonModes, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType, CGPreflightListenEventAccess, CGRequestListenEventAccess,
};

/// What is told of an event: it was a key, where it happened (points from the top-left of the main display), and the
/// process that made it (0: the hardware).
pub type Seen = fn(key: bool, x: f64, y: f64, source_pid: i64);

static SEEN: OnceLock<Seen> = OnceLock::new();
static PORT: AtomicPtr<CFMachPort> = AtomicPtr::new(std::ptr::null_mut());

/// The tap; it lives as long as this does.
pub struct Tap {
    _port: CFRetained<CFMachPort>,
    _source: CFRetained<CFRunLoopSource>,
}

/// The person lets the app watch the mouse and the keys. Asking this shows nothing and changes nothing.
pub fn allowed() -> bool {
    CGPreflightListenEventAccess()
}

/// Ask the person, through the system's own question, to let the app watch. `true`: it is allowed already. The
/// system asks at most once; this is called only when the person presses the button for it.
pub fn ask() -> bool {
    CGRequestListenEventAccess()
}

unsafe extern "C-unwind" fn on_event(_proxy: CGEventTapProxy, kind: CGEventType, event: NonNull<CGEvent>, _user_info: *mut c_void) -> *mut CGEvent {
    // nothing may unwind into the system's code
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
            // the system switched the tap off: switch it on again
            // SAFETY: the pointer is the tap's port, kept alive by `Tap`, or null
            if let Some(port) = unsafe { PORT.load(Ordering::SeqCst).as_ref() } {
                CGEvent::tap_enable(port, true);
            }
            return;
        }
        // SAFETY: the system hands over a valid event for the time of the call
        let event = unsafe { event.as_ref() };
        let source = CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUnixProcessID);
        let at = CGEvent::location(Some(event));
        let key = kind == CGEventType::KeyDown || kind == CGEventType::FlagsChanged;
        if let Some(seen) = SEEN.get() {
            seen(key, at.x, at.y, source);
        }
    }));
    event.as_ptr()
}

/// Start watching: `seen` is called on the main thread for every move of the mouse, click, turn of the wheel and key.
/// `None`: the app is not allowed to, or the system gave no tap. Call on the main thread, once.
pub fn start(seen: Seen) -> Option<Tap> {
    if !allowed() {
        return None;
    }
    let _ = SEEN.set(seen);
    let kinds = [
        CGEventType::MouseMoved,
        CGEventType::LeftMouseDown,
        CGEventType::RightMouseDown,
        CGEventType::OtherMouseDown,
        CGEventType::LeftMouseDragged,
        CGEventType::RightMouseDragged,
        CGEventType::ScrollWheel,
        CGEventType::KeyDown,
        CGEventType::FlagsChanged,
    ];
    let mask = kinds.iter().fold(0u64, |mask, kind| mask | 1 << kind.0);
    // SAFETY: the callback is a function that lives as long as the program and keeps to the tap's contract: it gives
    // back the event it was given.
    let port = unsafe { CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::TailAppendEventTap, CGEventTapOptions::ListenOnly, mask, Some(on_event), std::ptr::null_mut()) }?;
    let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
    // SAFETY: the mode is a constant of the system
    CFRunLoop::main()?.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    PORT.store(CFRetained::as_ptr(&port).as_ptr(), Ordering::SeqCst);
    CGEvent::tap_enable(&port, true);
    Some(Tap { _port: port, _source: source })
}
