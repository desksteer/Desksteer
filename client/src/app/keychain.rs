//! The system's keychain as the place the app keeps the keys that are entered in its set-up page: one generic
//! password per endpoint, under the service [`SERVICE`] in the person's default keychain.
//!
//! These are the system's own C functions, declared by hand (see DEPENDENCIES.md). The system decides who may read
//! an entry: the program that made it may, and for any other it asks the person. A key passes through here on its
//! way in or out and is kept nowhere; what is said when something fails is the system's error number or a few
//! plain words, never a key.

use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};

use desksteer::keys::{KeyStore, SERVICE};
use desksteer::panel::words;

/// The system's error numbers that are told apart here.
const NOT_FOUND: i32 = -25300;
const USER_CANCELED: i32 = -128;
const AUTH_FAILED: i32 = -25293;
const INTERACTION_NOT_ALLOWED: i32 = -25308;
const NO_DEFAULT_KEYCHAIN: i32 = -25307;
const NO_SUCH_KEYCHAIN: i32 = -25294;
const NOT_AVAILABLE: i32 = -25291;

#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SecKeychainAddGenericPassword(
        keychain: *const c_void,
        service_len: u32,
        service: *const c_char,
        account_len: u32,
        account: *const c_char,
        password_len: u32,
        password: *const c_void,
        item: *mut *const c_void,
    ) -> i32;
    fn SecKeychainFindGenericPassword(
        keychain_or_array: *const c_void,
        service_len: u32,
        service: *const c_char,
        account_len: u32,
        account: *const c_char,
        password_len: *mut u32,
        password: *mut *mut c_void,
        item: *mut *const c_void,
    ) -> i32;
    fn SecKeychainItemModifyAttributesAndData(item: *const c_void, attributes: *const c_void, len: u32, data: *const c_void) -> i32;
    fn SecKeychainItemFreeContent(attributes: *mut c_void, data: *mut c_void) -> i32;
    fn SecKeychainItemDelete(item: *const c_void) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(object: *const c_void);
}

/// Why the keychain did not do it, in words that follow a colon.
fn why(status: i32) -> String {
    match status {
        USER_CANCELED | AUTH_FAILED | INTERACTION_NOT_ALLOWED => words::KEYCHAIN_REFUSED.to_string(),
        NO_DEFAULT_KEYCHAIN | NO_SUCH_KEYCHAIN | NOT_AVAILABLE => words::KEYCHAIN_UNAVAILABLE.to_string(),
        other => words::keychain_error(other),
    }
}

/// A length as the keychain counts it. Nothing that is kept here is anywhere near as long as that can say.
fn len(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.len()).unwrap_or(u32::MAX)
}

/// An entry of the keychain; it is given back to the system when this goes.
struct Item(*const c_void);

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: the pointer came from the keychain with a reference that is this one's to give back, and is not null
        unsafe { CFRelease(self.0) };
    }
}

/// The entry for the account (`None`: there is none). Looking for it reads no key, and the system asks nothing.
fn find(account: &str) -> Result<Option<Item>, i32> {
    let mut item: *const c_void = null();
    // SAFETY: the two names are given with their lengths; the key is not asked for (two null pointers); `item` is a
    // place for one pointer
    let status = unsafe {
        SecKeychainFindGenericPassword(null(), len(SERVICE.as_bytes()), SERVICE.as_ptr().cast(), len(account.as_bytes()), account.as_ptr().cast(), null_mut(), null_mut(), &mut item)
    };
    match status {
        0 if !item.is_null() => Ok(Some(Item(item))),
        0 | NOT_FOUND => Ok(None),
        other => Err(other),
    }
}

/// The person's default keychain.
pub struct Keychain;

impl KeyStore for Keychain {
    fn has(&self, account: &str) -> bool {
        matches!(find(account), Ok(Some(_)))
    }

    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let (mut length, mut data): (u32, *mut c_void) = (0, null_mut());
        // SAFETY: as in `find`; `length` and `data` are places for the key's length and for a pointer to a copy of it
        let status = unsafe {
            SecKeychainFindGenericPassword(null(), len(SERVICE.as_bytes()), SERVICE.as_ptr().cast(), len(account.as_bytes()), account.as_ptr().cast(), &mut length, &mut data, null_mut())
        };
        match status {
            0 if !data.is_null() => {
                // SAFETY: the keychain says that `data` points at `length` bytes, which stay until they are freed below
                let key = String::from_utf8(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length as usize) }.to_vec());
                // SAFETY: the copy the keychain made is given back to it, once
                unsafe { SecKeychainItemFreeContent(null_mut(), data) };
                key.map(Some).map_err(|_| words::KEY_NOT_TEXT.to_string())
            }
            0 | NOT_FOUND => Ok(None),
            other => Err(why(other)),
        }
    }

    fn set(&self, account: &str, key: &str) -> Result<(), String> {
        let status = match find(account).map_err(why)? {
            // SAFETY: the entry is one the keychain just gave; no attribute is changed (a null list), and the key is
            // given with its length
            Some(item) => unsafe { SecKeychainItemModifyAttributesAndData(item.0, null(), len(key.as_bytes()), key.as_ptr().cast()) },
            // SAFETY: the two names and the key are given with their lengths; the new entry is not asked for
            None => unsafe {
                SecKeychainAddGenericPassword(
                    null(),
                    len(SERVICE.as_bytes()),
                    SERVICE.as_ptr().cast(),
                    len(account.as_bytes()),
                    account.as_ptr().cast(),
                    len(key.as_bytes()),
                    key.as_ptr().cast(),
                    null_mut(),
                )
            },
        };
        if status == 0 { Ok(()) } else { Err(why(status)) }
    }

    fn forget(&self, account: &str) -> Result<(), String> {
        let Some(item) = find(account).map_err(why)? else { return Ok(()) };
        // SAFETY: the entry is one the keychain just gave
        match unsafe { SecKeychainItemDelete(item.0) } {
            0 | NOT_FOUND => Ok(()),
            other => Err(why(other)),
        }
    }
}
