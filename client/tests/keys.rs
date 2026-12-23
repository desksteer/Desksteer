//! Which key a request is sent with (`desksteer::keys`), against a stand-in for the keychain that keeps its keys in
//! memory. The system's keychain is never touched here.

mod common;

use std::sync::atomic::Ordering;

use common::{Keys, REFUSED};
use desksteer::keys::{account_of, kept_key, key_for, key_from, KeyFrom, KeyStore, NoKey, NoKeys, SERVICE};
use desksteer::panel::words;
use desksteer::settings::parse;

const ENDPOINT: &str = "https://models.example.test/v1";

/// A folder of this test's own.
fn folder(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("desksteer-test-keys-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One entry per endpoint: the address without the space around it and without a slash at its end.
#[test]
fn the_name_of_an_endpoints_key() {
    assert_eq!(SERVICE, "com.desksteer.app");
    for written in [ENDPOINT, " https://models.example.test/v1 ", "https://models.example.test/v1/", "https://models.example.test/v1//\n"] {
        assert_eq!(account_of(written), ENDPOINT, "{written:?}");
    }
    assert_ne!(account_of("https://models.example.test/v2"), account_of(ENDPOINT));
    assert_ne!(account_of("http://models.example.test/v1"), account_of(ENDPOINT));
}

/// The order: the file the settings name, the variable they name, `DESKSTEER_API_KEY`, the keychain.
#[test]
fn the_order_in_which_a_key_is_looked_for() {
    let dir = folder("order");
    let keys = Keys::default();
    keys.set(&account_of(ENDPOINT), "key-from-the-keychain").unwrap();
    let environment = Some("key-from-the-environment");
    let key_file = dir.join("key");
    std::fs::write(&key_file, " key-from-the-file\n").unwrap();

    // the file the settings name wins over everything, and the keychain is not asked
    let file = parse(&format!(r#"{{"model": "m", "api_key_file": "{}"}}"#, key_file.display())).unwrap();
    assert_eq!(key_for(&file, environment, ENDPOINT, &keys), Ok(Some("key-from-the-file".to_string())));
    assert_eq!(key_from(&file, true), KeyFrom::File(key_file.display().to_string()));
    // the variable the settings name: PATH is set in every test run, and this test changes no environment
    let variable = parse(r#"{"model": "m", "api_key_env": "PATH"}"#).unwrap();
    assert_eq!(key_for(&variable, environment, ENDPOINT, &keys), Ok(std::env::var("PATH").ok()));
    assert_eq!(key_from(&variable, true), KeyFrom::Variable("PATH".to_string()));
    assert_eq!(keys.read.load(Ordering::SeqCst), 0, "the settings said where the key is: the keychain was not read");
    // what the settings name is missing: said, and nothing else is tried in its place
    std::fs::remove_file(&key_file).unwrap();
    assert_eq!(key_for(&file, environment, ENDPOINT, &keys), Err(NoKey::Settings(words::NO_KEY_FILE)));
    let unset = parse(r#"{"model": "m", "api_key_env": "DESKSTEER_TEST_A_VARIABLE_NOBODY_SETS"}"#).unwrap();
    assert_eq!(key_for(&unset, environment, ENDPOINT, &keys), Err(NoKey::Settings(words::NO_KEY_VARIABLE)));
    assert_eq!(keys.read.load(Ordering::SeqCst), 0);

    // the settings name nothing: DESKSTEER_API_KEY, then the keychain's entry for this endpoint
    let plain = parse(r#"{"model": "m"}"#).unwrap();
    assert_eq!(key_for(&plain, environment, ENDPOINT, &keys), Ok(Some("key-from-the-environment".to_string())));
    assert_eq!((key_from(&plain, true), keys.read.load(Ordering::SeqCst)), (KeyFrom::Environment, 0));
    for not_set in [None, Some("")] {
        assert_eq!(key_for(&plain, not_set, ENDPOINT, &keys), Ok(Some("key-from-the-keychain".to_string())), "{not_set:?}");
        assert_eq!(kept_key(not_set, "https://models.example.test/v1/", &keys), Ok(Some("key-from-the-keychain".to_string())));
    }
    assert_eq!(key_from(&plain, false), KeyFrom::Keychain);
    // another endpoint has another key, or none
    assert_eq!(key_for(&plain, None, "https://other.example.test/v1", &keys), Ok(None));
    assert_eq!(kept_key(environment, "https://other.example.test/v1", &keys), Ok(Some("key-from-the-environment".to_string())));

    // a keychain that does not give the key: its reason, and no key in it
    keys.refuses.store(true, Ordering::SeqCst);
    assert_eq!(key_for(&plain, None, ENDPOINT, &keys), Err(NoKey::Keychain(REFUSED.to_string())));
    assert_eq!(key_for(&plain, environment, ENDPOINT, &keys), Ok(Some("key-from-the-environment".to_string())), "it is not asked when the environment has the key");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The stand-in keeps one key per account, as a keychain does; the command-line program has none.
#[test]
fn a_place_for_keys() {
    let keys = Keys::default();
    let account = account_of(ENDPOINT);
    assert_eq!((keys.has(&account), keys.get(&account)), (false, Ok(None)));
    keys.set(&account, "invented-key").unwrap();
    keys.set(&account, "another-invented-key").unwrap();
    assert_eq!(keys.kept(), [(account.clone(), "another-invented-key".to_string())], "a new key takes the place of the old one");
    assert!(keys.has(&account) && keys.read.load(Ordering::SeqCst) == 1, "asking whether a key is kept reads none");
    assert_eq!((keys.forget(&account), keys.forget(&account), keys.has(&account)), (Ok(()), Ok(()), false));

    assert_eq!((NoKeys.has(&account), NoKeys.get(&account), NoKeys.forget(&account)), (false, Ok(None), Ok(())));
    assert_eq!(NoKeys.set(&account, "invented-key"), Err(words::NO_KEYCHAIN.to_string()));
    let plain = parse(r#"{"model": "m"}"#).unwrap();
    assert_eq!(key_for(&plain, None, ENDPOINT, &NoKeys), Ok(None));
}
