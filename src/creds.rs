//! Where a profile's items are kept: one type for both places, chosen by the item's
//! name, so a command reads and writes them alike.
//!
//! An item is `<storage name>/<item>` ([`crate::config::password_key`] and friends). A
//! profile from before 0.7.0 has its own name as its storage name, and its items are
//! OS keychain items (`piekstra.rhd`), as they always were. A profile added since has
//! `<name>.<16 hex digits>`, and its items are entries of the vault, encrypted under a
//! key in the keychain. rhd's own profile names never held a `.`, so a storage name
//! with one is a vault's. An item that names no profile (the `mcp --http` token) is a
//! keychain item.
//!
//! In a build with the feature `test-keys`, `RHD_TEST_KEYS` keeps both in files under
//! the config directory, for the black-box tests; a release has neither.

use std::sync::{Arc, OnceLock};

use pk_cli_auth::vault::{KeyStore, Vault};
use pk_cli_core::CliError;
use pk_cli_secrets::{CredentialStore, Secret};

use crate::config::BIN;

/// A profile's items, and the shared ones, wherever each is kept.
pub struct Creds {
    keychain: Arc<dyn KeyStore>,
    vault: OnceLock<Vault>,
    /// The vault, made on first use: only a profile added since 0.7.0 needs one.
    open_vault: Box<dyn Fn() -> Result<Vault, CliError> + Send + Sync>,
}

/// Whether `item` is kept in the vault: its storage name has a `.`.
pub fn in_vault(item: &str) -> bool {
    item.split_once('/')
        .is_some_and(|(storage, _)| storage.contains('.'))
}

impl Creds {
    /// The keychain of `piekstra.rhd`, and its vault.
    pub fn for_binary() -> Self {
        #[cfg(feature = "test-keys")]
        if let Some(dir) = test_keys::dir() {
            let keys: Arc<dyn KeyStore> = Arc::new(test_keys::Files(dir.clone()));
            let for_vault = Arc::clone(&keys);
            return Creds {
                keychain: keys,
                vault: OnceLock::new(),
                open_vault: Box::new(move || {
                    Ok(Vault::new(
                        ArcKeys(Arc::clone(&for_vault)),
                        dir.join("vault"),
                    ))
                }),
            };
        }
        Creds {
            keychain: Arc::new(CredentialStore::for_binary(BIN)),
            vault: OnceLock::new(),
            open_vault: Box::new(|| Vault::for_binary(BIN)),
        }
    }

    /// Over `keys` and a vault in `dir`: a test's.
    #[cfg(test)]
    pub fn at(keys: Arc<dyn KeyStore>, dir: &std::path::Path) -> Self {
        let for_vault = Arc::clone(&keys);
        let dir = dir.to_path_buf();
        Creds {
            keychain: keys,
            vault: OnceLock::new(),
            open_vault: Box::new(move || {
                Ok(Vault::new(
                    ArcKeys(Arc::clone(&for_vault)),
                    dir.join("vault"),
                ))
            }),
        }
    }

    fn vault(&self) -> Result<&Vault, CliError> {
        if let Some(v) = self.vault.get() {
            return Ok(v);
        }
        let v = (self.open_vault)()?;
        Ok(self.vault.get_or_init(|| v))
    }

    pub fn get(&self, item: &str) -> Result<Option<Secret>, CliError> {
        match in_vault(item) {
            true => self.vault()?.get(item),
            false => self.keychain.get(item),
        }
    }

    pub fn set(&self, item: &str, value: &Secret) -> Result<(), CliError> {
        match in_vault(item) {
            true => self.vault()?.put(item, value),
            false => self.keychain.set(item, value),
        }
    }

    /// `true` when there was one.
    pub fn delete(&self, item: &str) -> Result<bool, CliError> {
        match in_vault(item) {
            true => self.vault()?.delete(item),
            false => self.keychain.delete(item),
        }
    }

    /// The vault, for `profiles` (removal by storage name, leftovers).
    pub fn vault_store(&self) -> Result<&Vault, CliError> {
        self.vault()
    }
}

/// The items as a key store, for code that takes one (the password guard's record).
impl KeyStore for Creds {
    fn get(&self, account: &str) -> Result<Option<Secret>, CliError> {
        Creds::get(self, account)
    }
    fn set(&self, account: &str, value: &Secret) -> Result<(), CliError> {
        Creds::set(self, account, value)
    }
    fn delete(&self, account: &str) -> Result<bool, CliError> {
        Creds::delete(self, account)
    }
}

/// A shared key store, as the vault takes one by value.
#[cfg(any(test, feature = "test-keys"))]
struct ArcKeys(Arc<dyn KeyStore>);

#[cfg(any(test, feature = "test-keys"))]
impl KeyStore for ArcKeys {
    fn get(&self, account: &str) -> Result<Option<Secret>, CliError> {
        self.0.get(account)
    }
    fn set(&self, account: &str, value: &Secret) -> Result<(), CliError> {
        self.0.set(account, value)
    }
    fn delete(&self, account: &str) -> Result<bool, CliError> {
        self.0.delete(account)
    }
}

#[cfg(feature = "test-keys")]
pub mod test_keys {
    //! The tests' keychain, in files: `$XDG_CONFIG_HOME/rhd/test-keys` while
    //! `RHD_TEST_KEYS` is set, one owner-only file per item, `/` written `%2F`.
    use std::path::PathBuf;

    use pk_cli_auth::vault::KeyStore;
    use pk_cli_core::private_file::{self, Replace};
    use pk_cli_core::CliError;
    use pk_cli_secrets::Secret;

    pub fn dir() -> Option<PathBuf> {
        std::env::var_os("RHD_TEST_KEYS")?;
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)?;
        Some(base.join("rhd").join("test-keys"))
    }

    pub struct Files(pub PathBuf);

    impl Files {
        fn path(&self, account: &str) -> PathBuf {
            self.0.join(account.replace('/', "%2F"))
        }
    }

    fn failed(e: std::io::Error) -> CliError {
        CliError::Keychain(format!("the test's key file: {e}"))
    }

    impl KeyStore for Files {
        fn get(&self, account: &str) -> Result<Option<Secret>, CliError> {
            match std::fs::read_to_string(self.path(account)) {
                Ok(v) => Ok(Some(Secret::new(v))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(failed(e)),
            }
        }
        fn set(&self, account: &str, value: &Secret) -> Result<(), CliError> {
            private_file::create_dir_all(&self.0).map_err(failed)?;
            private_file::write(
                &self.path(account),
                value.expose().as_bytes(),
                Replace::Always,
            )
            .map_err(failed)
        }
        fn delete(&self, account: &str) -> Result<bool, CliError> {
            match std::fs::remove_file(self.path(account)) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(failed(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pk_cli_auth::vault::MemoryKeys;

    /// A profile from before 0.7.0 keeps keychain items; one added since keeps vault
    /// entries; an item of no profile is a keychain item.
    #[test]
    fn an_item_goes_where_its_storage_name_says() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(MemoryKeys::new());
        let creds = Creds::at(keys.clone(), dir.path());
        creds
            .set("spouse/password", &Secret::new("dummy-old"))
            .unwrap();
        creds
            .set("work.0123456789abcdef/password", &Secret::new("dummy-new"))
            .unwrap();
        assert_eq!(
            keys.get("spouse/password").unwrap().unwrap().expose(),
            "dummy-old"
        );
        assert!(keys
            .get("work.0123456789abcdef/password")
            .unwrap()
            .is_none());
        assert_eq!(
            creds
                .get("work.0123456789abcdef/password")
                .unwrap()
                .unwrap()
                .expose(),
            "dummy-new"
        );
        assert!(creds.delete("work.0123456789abcdef/password").unwrap());
        assert!(creds
            .get("work.0123456789abcdef/password")
            .unwrap()
            .is_none());
        assert!(!in_vault("mcp-http-token"));
    }
}
