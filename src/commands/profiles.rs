//! `rhd profiles …` — the household's several Robinhood logins, over cli-common's
//! shared command (`ProfilesWithoutAdopt`: list, add, rename, remove, leftovers).
//!
//! See `config.rs` for why a "profile" here is a *login identity* and not a
//! `cli-common` domain profile, and for where a profile's items are kept.

use pk_cli_auth::profile::{remove_vault_leftover, vault_leftovers};
use pk_cli_browser::BrowserError;
use pk_cli_config::profile::command::{update_in, Change, DropEntry, ProfileHost};
use pk_cli_config::profile::leftovers::{Leftover, Leftovers, LeftoversArgs};
use pk_cli_config::profile::{DefaultHelp, Profiles, StoredProfile};
use pk_cli_config::ConfigStore;
use pk_cli_core::CliError;

use crate::config::{self, Config};
use crate::creds::Creds;

/// The profiles of a config file.
pub struct Host<'a> {
    pub store: &'a ConfigStore,
}

impl ProfileHost for Host<'_> {
    type Help = DefaultHelp;

    fn bin(&self) -> &str {
        config::BIN
    }

    fn load(&self) -> Result<Profiles, CliError> {
        Ok(self.store.load::<Config>()?.profiles)
    }

    fn save(&self, profiles: &Profiles) -> Result<(), CliError> {
        self.update(&mut |now| {
            *now = profiles.clone();
            Ok(())
        })
    }

    fn update(&self, change: Change<'_>) -> Result<(), CliError> {
        update_in(self.store, |cfg: &mut Config| &mut cfg.profiles, change)
    }

    /// Every item of the profile (keychain items for one from before 0.7.0, vault
    /// entries for one added since) and its kept browser profile, each attempted
    /// whatever an earlier one did; the config entry last, once the rest is clear.
    fn remove_data(&self, gone: &StoredProfile, drop_entry: DropEntry<'_>) -> Result<(), CliError> {
        let name = gone.name().as_str();
        config::set_storage(name, gone.storage().as_str());
        let creds = Creds::for_binary();
        drop_profile(
            name,
            |key| crate::commands::auth::delete_item(&creds, name, key),
            || pk_cli_browser::forget_named_profile(config::BIN, gone.storage()),
            drop_entry,
        )
        .map(drop)
    }

    fn leftovers(&self, args: &LeftoversArgs, found: &mut Leftovers) -> Result<(), CliError> {
        let creds = Creds::for_binary();
        vault_leftovers(creds.vault_store()?, args, &[], found)?;
        for storage in pk_cli_browser::named_profiles(config::BIN).map_err(CliError::from)? {
            found.browser_profile(storage);
        }
        Ok(())
    }

    fn remove_leftover(&self, left: &Leftover) -> Result<(), CliError> {
        if left.browser_profile {
            pk_cli_browser::forget_named_profile(config::BIN, &left.storage_name)
                .map_err(CliError::from)?;
        }
        remove_vault_leftover(Creds::for_binary().vault_store()?, left)?;
        Ok(())
    }
}

/// A removal's steps, each attempted whatever an earlier one did; `true` when
/// there was a browser profile to remove. The items and the browser profile's
/// removal are passed in, so a test can fail any step and reach neither the keychain
/// nor the owner's real profile.
///
/// The one exception is the config entry. It goes last, and only once everything
/// else is clear, so the retry the error asks for can still find the login.
fn drop_profile(
    name: &str,
    mut delete: impl FnMut(&str) -> Result<(), CliError>,
    forget_browser: impl FnOnce() -> Result<bool, BrowserError>,
    drop_entry: DropEntry<'_>,
) -> Result<bool, CliError> {
    let mut steps = crate::commands::auth::TeardownSteps::default();
    steps.session(delete(&config::token_key(name)));
    if let Err(e) = delete(&config::pending_key(name)) {
        steps.failed("a half-finished login", e);
    }
    // The record of the password's last try goes with it.
    steps.step(
        "the stored password",
        delete(&config::password_key(name)).and_then(|had| {
            delete(&config::guard_key(name))?;
            Ok(had)
        }),
    );
    steps.step("the device token", delete(&config::device_key(name)));
    let browser = steps.browser(forget_browser);
    const ENTRY: &str = "this login's config entry";
    if steps.is_clean() {
        if let Err(e) = drop_entry() {
            steps.failed(ENTRY, e);
        }
    } else {
        steps.remains(ENTRY);
    }
    steps.report(
        &format!("partly removed profile `{name}`"),
        &format!("rhd profiles remove {name} --force"),
    )?;
    Ok(browser)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A config entry's removal, as `profiles remove` passes it: counted.
    fn run(
        delete: impl FnMut(&str) -> Result<(), CliError>,
        forget: impl FnOnce() -> Result<bool, BrowserError>,
    ) -> (Result<bool, CliError>, bool) {
        let gone = Cell::new(false);
        let drop_entry = || {
            gone.set(true);
            Ok(())
        };
        let done = drop_profile("dummy-one", delete, forget, &drop_entry);
        (done, gone.get())
    }

    /// Removing a profile removes its browser profile too. A refusal (its window still
    /// open) leaves it configured, so the retry the message asks for finds it.
    #[test]
    fn removing_a_profile_removes_its_browser_profile_and_can_be_retried() {
        let (in_use, gone) = run(
            |_| Ok(()),
            || {
                Err(BrowserError::ProfileInUse(
                    "dummy: close that window".into(),
                ))
            },
        );
        let in_use = in_use.unwrap_err();
        assert!(!gone, "must stay for the retry");
        assert_eq!(in_use.exit_code(), 1);
        let message = in_use.to_string();
        for needle in [
            "partly removed profile `dummy-one`",
            "the session, the stored password and the device token are cleared",
            "the browser profile and this login's config entry remain",
            "`rhd profiles remove dummy-one --force` again",
        ] {
            assert!(message.contains(needle), "missing {needle:?} in: {message}");
        }

        let dir = tempfile::tempdir().unwrap();
        let one = dir.path().join("piekstra.rhd/browser-profile-dummy-one");
        let two = dir.path().join("piekstra.rhd/browser-profile-dummy-two");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let forget = || {
            pk_cli_browser::forget_named_profile_in(
                dir.path(),
                config::BIN,
                &config::browser_name("dummy-one").unwrap(),
            )
        };
        let (done, gone) = run(|_| Ok(()), forget);
        assert!(done.unwrap() && gone);
        assert!(!one.exists());
        assert!(two.exists());
    }

    /// A refresh lock held past the wait: the session is deleted and a renewal may
    /// store it again. Exit 5, every other step still runs, and the config entry
    /// stays, because the retry needs it.
    #[test]
    fn a_held_refresh_lock_keeps_the_login_for_the_retry() {
        let session = config::token_key("dummy-one");
        let mut tried = 0;
        let (err, gone) = run(
            |key| {
                tried += 1;
                match key == session {
                    true => Err(CliError::Upstream("dummy: lock held".into())),
                    false => Ok(()),
                }
            },
            || Ok(true),
        );
        let err = err.unwrap_err();
        // Session, parked login, password and its record, device token.
        assert_eq!(tried, 5);
        assert!(!gone);
        assert_eq!(err.exit_code(), 5, "{err}");
        let message = err.to_string();
        for needle in [
            "the session, the stored password, the device token and the browser profile are \
             cleared",
            "a renewal that can store the session again and this login's config entry remain",
            "As that says, run `rhd profiles remove dummy-one --force`",
        ] {
            assert!(message.contains(needle), "missing {needle:?} in: {message}");
        }
    }

    /// An item that fails stops nothing: every other item is still tried and the
    /// browser profile still removed, and the exit code is that failure's. The config
    /// entry stays for the retry.
    #[test]
    fn a_failed_keychain_step_stops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("piekstra.rhd/browser-profile-dummy-one");
        std::fs::create_dir_all(&kept).unwrap();
        let password = config::password_key("dummy-one");
        let mut tried = 0;
        let (err, gone) = run(
            |key| {
                tried += 1;
                match key == password {
                    true => Err(CliError::Auth("dummy: could not delete".into())),
                    false => Ok(()),
                }
            },
            || {
                pk_cli_browser::forget_named_profile_in(
                    dir.path(),
                    config::BIN,
                    &config::browser_name("dummy-one").unwrap(),
                )
            },
        );
        let err = err.unwrap_err();
        assert_eq!(tried, 4);
        assert!(!gone);
        assert!(!kept.exists(), "the profile must be removed all the same");
        assert_eq!(err.exit_code(), 3, "{err}");
        let message = err.to_string();
        assert!(message.starts_with("partly removed profile "), "{message}");
        for needle in [
            "the stored password and this login's config entry remain",
            "dummy: could not delete",
            "`rhd profiles remove dummy-one --force` again",
        ] {
            assert!(message.contains(needle), "missing {needle:?} in: {message}");
        }
    }
}
