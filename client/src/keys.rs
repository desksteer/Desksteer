//! Where the app keeps a key it was given in the set-up page, and which key a request is sent with.
//!
//! A key that is entered in the set-up page is kept by the system's keychain and in no file: one entry per endpoint,
//! under the service [`SERVICE`], with the endpoint's address as the account ([`account_of`]). The keychain itself
//! is the window's (`src/app/keychain.rs`); here it is a [`KeyStore`], so that everything that decides is tested
//! with a stand-in that keeps its keys in memory. The command-line program has no keychain: [`NoKeys`].
//!
//! The order in which a key is looked for ([`key_for`]): the file the settings name, then the environment variable
//! they name, then `DESKSTEER_API_KEY`, then the keychain's entry for the endpoint. A key is read when it is needed
//! and kept nowhere; no message made here carries one.

use crate::panel::words;
use crate::settings::Settings;

/// The name the keychain files the app's keys under.
pub const SERVICE: &str = "com.desksteer.app";

/// The name of an endpoint's key in the keychain: its address without the space around it and without a slash at
/// its end, so that every endpoint has its own key.
pub fn account_of(endpoint: &str) -> String {
    endpoint.trim().trim_end_matches('/').to_string()
}

/// A place that keeps one key per account. An `Err` says why not, in a few words that follow a colon; it never
/// carries a key.
pub trait KeyStore: Send + Sync {
    /// A key is kept for the account. Asking this reads no key.
    fn has(&self, account: &str) -> bool;
    /// The key that is kept for the account (`None`: there is none).
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    /// Keep this key for the account, in place of the one that was kept.
    fn set(&self, account: &str, key: &str) -> Result<(), String>;
    /// Keep no key for the account any more. Nothing was kept: that is no error.
    fn forget(&self, account: &str) -> Result<(), String>;
}

/// No keychain: nothing is kept, and nothing can be.
pub struct NoKeys;

impl KeyStore for NoKeys {
    fn has(&self, _account: &str) -> bool {
        false
    }

    fn get(&self, _account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _account: &str, _key: &str) -> Result<(), String> {
        Err(words::NO_KEYCHAIN.to_string())
    }

    fn forget(&self, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Where the key of a request comes from, as the settings and the environment have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyFrom {
    /// the file the settings name (`api_key_file`), as they name it
    File(String),
    /// the environment variable the settings name (`api_key_env`)
    Variable(String),
    /// `DESKSTEER_API_KEY`, which is set
    Environment,
    /// the keychain's entry for the endpoint, if there is one
    Keychain,
}

/// Where the key comes from. `environment`: `DESKSTEER_API_KEY` is set and not empty.
pub fn key_from(settings: &Settings, environment: bool) -> KeyFrom {
    match (&settings.api_key_file, &settings.api_key_env) {
        (Some(file), _) => KeyFrom::File(file.clone()),
        (_, Some(name)) => KeyFrom::Variable(name.clone()),
        _ if environment => KeyFrom::Environment,
        _ => KeyFrom::Keychain,
    }
}

/// Why there is no telling which key to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoKey {
    /// what is wrong with the file or the variable the settings name: words that follow "the settings file cannot
    /// be used:"
    Settings(&'static str),
    /// why the keychain did not give the key
    Keychain(String),
}

/// The key a request to `endpoint` is sent with when the settings name none (`None`: none is set anywhere):
/// `environment`, the value of `DESKSTEER_API_KEY` when it is set and not empty, else the keychain's entry for the
/// endpoint.
pub fn kept_key(environment: Option<&str>, endpoint: &str, keys: &dyn KeyStore) -> Result<Option<String>, NoKey> {
    match environment.filter(|key| !key.is_empty()) {
        Some(key) => Ok(Some(key.to_string())),
        None => keys.get(&account_of(endpoint)).map_err(NoKey::Keychain),
    }
}

/// The key a request to `endpoint` is sent with (`None`: none is set anywhere), looked for in the order of
/// [`key_from`]: the file the settings name, the variable they name, then as [`kept_key`] has it.
pub fn key_for(settings: &Settings, environment: Option<&str>, endpoint: &str, keys: &dyn KeyStore) -> Result<Option<String>, NoKey> {
    if settings.api_key_file.is_some() || settings.api_key_env.is_some() {
        return settings.api_key().map_err(NoKey::Settings);
    }
    kept_key(environment, endpoint, keys)
}
