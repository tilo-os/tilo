//! Publisher keys. A machine keeps its key in the secret store, where `tilolang` and the App
//! Publisher app both find it through [`stored`], [`create`] and [`discover`]. Anywhere else (a
//! file a command names, the CI secret in [`KEY_ENV`], a backup) a key is the one key file format,
//! `{"secret_key_hex": "<64 hex digits>"}`.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
pub use ed25519_dalek::SigningKey;
use getrandom::SysRng;
use getrandom::rand_core::UnwrapErr;
use registry_types::key_file;
use tilo_secrets::{ItemSecret, Secret, SecretError, SecretStore};

/// The environment variable CI puts a publisher key in.
pub const KEY_ENV: &str = "TILO_PUBLISHER_KEY";

/// The app whose secrets hold the publisher key: the App Publisher's. Secret stores are scoped per
/// app, and `tilolang` addresses the same app's secret so both see one key.
pub use tilo_app_id::apps::PUBLISHER as SECRETS_APP;

/// The key's purpose and item in [`SECRETS_APP`]'s store: one key per
/// machine.
const PURPOSE: &str = "publisher-key";
const ITEM: &str = "signing";

/// [`SECRETS_APP`]'s secrets in this machine's secret store, for a caller with no host to hand it
/// the App Publisher's store.
#[must_use]
pub fn machine_store() -> SecretStore {
    SecretStore::for_app(SECRETS_APP)
}

fn secret(store: &SecretStore) -> ItemSecret {
    debug_assert_eq!(
        store.app_id(),
        SECRETS_APP,
        "the publisher key lives in the App Publisher's secrets"
    );
    store.item(PURPOSE, ITEM)
}

/// A key from a key file's contents ([`registry_types::key_file`]).
///
/// # Errors
///
/// When `text` is not a key file holding a 32-byte seed.
pub fn parse(text: &str) -> Result<SigningKey> {
    Ok(key_file::parse(text)?)
}

pub use key_file::encode;

/// The key in the file at `path`.
pub fn load(path: &Path) -> Result<SigningKey> {
    key_file::load(path).with_context(|| format!("publisher key {}", path.display()))
}

/// The key `store` holds, or `None` when it holds none.
///
/// # Errors
///
/// When the store cannot be read or holds something that is not a key.
pub fn stored(store: &SecretStore) -> Result<Option<SigningKey>> {
    decode(secret(store).get_blocking())
}

fn decode(read: Result<Option<Secret>, SecretError>) -> Result<Option<SigningKey>> {
    let Some(secret) = read.context("read the publisher key from the secret store")? else {
        return Ok(None);
    };
    let bytes = secret.expose();
    // A store that keeps bytes, as an OS keychain does, may hold the seed itself; the
    // workspace's vault keeps text only, so a key made today is the key file's own words.
    if let Ok(seed) = <[u8; 32]>::try_from(bytes) {
        return Ok(Some(SigningKey::from_bytes(&seed)));
    }
    let text = std::str::from_utf8(bytes)
        .context("the secret store's publisher key is neither a seed nor a key file")?;
    key_file::parse(text)
        .map(Some)
        .context("the secret store's publisher key is not a key file")
}

/// Create a new key in `store`. Never replaces a key already there.
///
/// # Errors
///
/// When `store` already holds a key, or cannot be read or written.
pub fn create(store: &SecretStore) -> Result<SigningKey> {
    if stored(store)?.is_some() {
        bail!("this machine already has a publisher key; a publisher key is never replaced");
    }
    let key = SigningKey::generate(&mut UnwrapErr(SysRng));
    // The key file is how this key is read everywhere else, and it is text: a store that keeps
    // text, as the workspace's vault does, holds it without complaint.
    secret(store)
        .put_blocking(encode(&key).as_bytes())
        .context("store the publisher key in the secret store")?;
    Ok(key)
}

/// The key named by `path`, else the one in [`KEY_ENV`], else the one in `store`.
pub fn resolve(path: Option<&Path>, store: &SecretStore) -> Result<SigningKey> {
    if let Some(path) = path {
        return load(path);
    }
    discover(store)?.ok_or_else(|| {
        anyhow!(
            "no publisher key: pass --key, set ${KEY_ENV}, or create one with `tilolang keys new`"
        )
    })
}

/// The key in [`KEY_ENV`], else the one in `store`, or `None` when neither has one. An empty
/// [`KEY_ENV`] counts as unset, which is what a CI secret missing from a pull request expands to.
pub fn discover(store: &SecretStore) -> Result<Option<SigningKey>> {
    if let Ok(text) = std::env::var(KEY_ENV)
        && !text.trim().is_empty()
    {
        return parse(&text)
            .with_context(|| format!("${KEY_ENV}"))
            .map(Some);
    }
    match secret(store).get_blocking() {
        Err(SecretError::Unavailable(_) | SecretError::Unsupported(_)) => Ok(None),
        read => decode(read),
    }
}

/// The key's public half, as the registry names publishers.
#[must_use]
pub fn public_hex(key: &SigningKey) -> String {
    hex::encode(key.verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn publisher_keys_are_stored_and_resolved;

        phase keys_round_trip_and_are_never_replaced;
        {
            let store = SecretStore::memory(SECRETS_APP);
            assert!(stored(&store).unwrap().is_none());
            let key = create(&store).unwrap();
            assert_eq!(stored(&store).unwrap().unwrap().to_bytes(), key.to_bytes());
            assert!(create(&store).is_err());
            assert_eq!(stored(&store).unwrap().unwrap().to_bytes(), key.to_bytes());
            assert_eq!(parse(&encode(&key)).unwrap().to_bytes(), key.to_bytes());
            assert!(
                parse(&hex::encode(key.to_bytes())).is_err(),
                "bare hex is no key file"
            );
            assert!(parse("not a key").is_err());
        }

        phase a_named_key_file_wins_over_the_store;
        {
            let store = SecretStore::memory(SECRETS_APP);
            create(&store).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("key.json");
            std::fs::write(
                &path,
                format!(r#"{{"secret_key_hex": "{}"}}"#, "07".repeat(32)),
            )
            .unwrap();
            assert_eq!(
                resolve(Some(&path), &store).unwrap().to_bytes(),
                [7; 32],
                "--key names another key"
            );
        }
    }
}
