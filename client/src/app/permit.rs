//! What the system lets this app itself do on the desktop: operate other apps' windows (Accessibility) and take
//! their picture (Screen Recording).
//!
//! The two matter when the Driver is the one inside the app: it runs for the app, and the system counts both
//! permissions as the app's. Whether they are given is asked without asking for them ([`state`]): that shows
//! nothing and changes nothing. The system's own question is put to the person only when they press the button for
//! it ([`ask_accessibility`], [`ask_screen_recording`]), never at the start.
//!
//! These are the system's own C functions, declared by hand (see DEPENDENCIES.md).

use std::ffi::c_void;
use std::ptr::null;

/// The table of functions a dictionary keeps its keys or its values with: only its address is used.
#[repr(C)]
struct CallBacks {
    _opaque: [u8; 0],
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: CallBacks;
    static kCFTypeDictionaryValueCallBacks: CallBacks;
    fn CFDictionaryCreate(allocator: *const c_void, keys: *const *const c_void, values: *const *const c_void, count: isize, key_call_backs: *const CallBacks, value_call_backs: *const CallBacks) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

/// Accessibility and Screen Recording, as the system has them for this app right now. The system answers the second
/// as it was when the app started: a change shows after the app was opened again.
pub fn state() -> (Option<bool>, Option<bool>) {
    // SAFETY: two questions to the system without arguments; neither shows anything
    unsafe { (Some(AXIsProcessTrusted() != 0), Some(CGPreflightScreenCaptureAccess())) }
}

/// Let the system ask the person to allow Accessibility: its own window, which leads to System Settings. `true`:
/// it is allowed already, and nothing was shown. Called only when the person presses the button for it.
pub fn ask_accessibility() -> bool {
    // SAFETY: a dictionary of one entry, "prompt: true", made of two constants of the system with the system's own
    // tables for such keys and values; it is given back after the call, if it was made at all (the call takes none
    // as well, and then only answers)
    unsafe {
        let (keys, values) = ([kAXTrustedCheckOptionPrompt], [kCFBooleanTrue]);
        let options = CFDictionaryCreate(null(), keys.as_ptr(), values.as_ptr(), 1, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks);
        let allowed = AXIsProcessTrustedWithOptions(options) != 0;
        if !options.is_null() {
            CFRelease(options);
        }
        allowed
    }
}

/// Let the system ask the person to allow Screen Recording. `true`: it is allowed already. The system asks at most
/// once; after that the person changes it in System Settings. Called only when the person presses the button for it.
pub fn ask_screen_recording() -> bool {
    // SAFETY: a request to the system without arguments
    unsafe { CGRequestScreenCaptureAccess() }
}
