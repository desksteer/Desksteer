//! The shortcut that shows and hides the window from anywhere: a system hot key (Carbon's `RegisterEventHotKey`).
//! It needs no permission; the system hands the key to the app and to nobody else.
//!
//! No approved crate covers these calls, so they are declared here: four functions of the Carbon framework.

use std::ffi::c_void;
use std::sync::OnceLock;

type OSStatus = i32;

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

/// 'keyb'
const EVENT_CLASS_KEYBOARD: u32 = 0x6B65_7962;
const EVENT_HOT_KEY_PRESSED: u32 = 5;
/// 'DSKS'
const SIGNATURE: u32 = 0x4453_4B53;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> OSStatus,
        count: usize,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        handler_out: *mut *mut c_void,
    ) -> OSStatus;
    fn RegisterEventHotKey(key_code: u32, modifiers: u32, id: EventHotKeyID, target: *mut c_void, options: u32, hot_key_out: *mut *mut c_void) -> OSStatus;
}

static PRESSED: OnceLock<fn()> = OnceLock::new();

extern "C" fn on_hot_key(_next: *mut c_void, _event: *mut c_void, _user_data: *mut c_void) -> OSStatus {
    if let Some(pressed) = PRESSED.get() {
        // nothing may unwind into the system's code
        let _ = std::panic::catch_unwind(pressed);
    }
    0
}

/// Take `key_code` with `modifiers` (the system's counting of both) as the app's hot key; `pressed` is called on the
/// main thread each time it is pressed. `false`: the system did not give the key (something else has it). Call once,
/// on the main thread.
pub fn register(key_code: u32, modifiers: u32, pressed: fn()) -> bool {
    if PRESSED.set(pressed).is_err() {
        return false;
    }
    let spec = EventTypeSpec { class: EVENT_CLASS_KEYBOARD, kind: EVENT_HOT_KEY_PRESSED };
    let mut hot_key: *mut c_void = std::ptr::null_mut();
    // SAFETY: the four functions are declared as the system's headers declare them; the event type list lives for the
    // call, which copies it; the handler is a function that lives as long as the program.
    unsafe {
        let target = GetApplicationEventTarget();
        if InstallEventHandler(target, on_hot_key, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
            return false;
        }
        RegisterEventHotKey(key_code, modifiers, EventHotKeyID { signature: SIGNATURE, id: 1 }, target, 0, &mut hot_key) == 0
    }
}
