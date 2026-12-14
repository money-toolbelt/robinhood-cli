//! Non-secret settings, and the multi-login *profile* model that makes this
//! CLI different from its siblings.
//!
//! # Two levels of "multiple accounts"
//!
//! Robinhood stacks two of them, and conflating the two is the mistake this
//! module exists to prevent:
//!
//! 1. **Profiles** — separate *logins*. A household has several Robinhood
//!    accounts belonging to different people; each is its own username,
//!    password, device token, and OAuth session. Selected with
//!    `--profile <NAME>`, which every command that reads an account requires:
//!    no default, no variable, and a lone profile is never picked.
//! 2. **Accounts** — the brokerage accounts *inside* one login. A single
//!    Robinhood login can hold an individual account, a joint account, an IRA,
//!    and so on, each with its own account number. Selected with the family's
//!    standard `-a/--account <ID>`, else the profile's `account` setting, which a
//!    person sets (`rhd profiles` and `config`); no variable chooses one.
//!
//! So `rhd --profile home -a 1234567890 positions list` means "the login named
//! `home`, and within it the brokerage account ending 7890".
//!
//! # Naming collision, deliberately accepted
//!
//! `cli-common`'s `PROFILES.md` uses "profile" for a *domain vocabulary*
//! (`documents/v1`), and `info --json` reports those under a `profiles` key.
//! This module's profiles are *login identities* and are reported by `rhd
//! profiles list --json` under the schema `login-profile-list/v1`. The two
//! never appear in the same DTO, and the schema tags tell them apart, but the
//! word is overloaded — hence this note.
//!
//! # What lives where
//!
//! Only non-secret preferences land on disk. Everything that authenticates —
//! password, OAuth access/refresh token, device token, and any parked
//! mid-challenge login state — is kept under the profile's *storage name*
//! (see [`password_key`] and friends), which a rename does not change. A profile
//! from before 0.7.0 is stored under its own name, in the OS keychain
//! (`piekstra.rhd`); one added since under `<name>.<16 hex digits>`, in the
//! vault ([`crate::creds`]).

use std::sync::OnceLock;

use pk_cli_config::profile::{ProfileName, Profiles, NEWER_KEY, STORAGE_KEY};
use pk_cli_config::ConfigStore;
use pk_cli_core::CliError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Binary name: keychain service (`piekstra.rhd`), config dir, env prefix.
pub const BIN: &str = "rhd";
/// Repo, for `info` and `self-update`.
pub const REPO: &str = "money-toolbelt/robinhood-cli";
/// The community-documented private API root. See `docs/api.md`.
pub const API_BASE: &str = "https://api.robinhood.com";
/// The provider's second API host, which serves the ACATS listing
/// (docs/api.md §3.13). Same bearer token, its own origin.
pub const BONFIRE_BASE: &str = "https://bonfire.robinhood.com";

/// The storage name of the profile this process runs for, by profile name: what its
/// keychain items or vault entries are kept under. Set once, when the profile is
/// resolved ([`set_storage`]); a name it does not know is its own storage name, as a
/// profile from before storage names is.
static STORAGE: OnceLock<(String, String)> = OnceLock::new();

/// Record that `profile` keeps what it stores under `storage`.
pub fn set_storage(profile: &str, storage: &str) {
    let _ = STORAGE.set((profile.to_string(), storage.to_string()));
}

/// The storage name `profile`'s items are kept under.
pub fn storage(profile: &str) -> String {
    match STORAGE.get() {
        Some((name, storage)) if name == profile => storage.clone(),
        _ => profile.to_string(),
    }
}

/// Whether `name` can be a login profile: 1 to 64 ASCII letters, digits, `-` or
/// `_`. It becomes part of a keychain entry name and names the Chrome profile
/// a browser sign-in keeps for it, whose rule this is
/// (`pk_cli_browser::Launch::profile_name`, which checks a name and never
/// rewrites it).
pub fn profile_name_ok(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The name of the Chrome profile `rhd auth login --browser` keeps for `profile`: its
/// storage name, so a rename moves nothing.
pub fn browser_name(profile: &str) -> Result<pk_cli_core::StorageName, CliError> {
    pk_cli_core::StorageName::parse(&storage(profile))
}

/// Item for what came of the last try of `profile`'s password (`pk_cli_auth::password_guard`), as
/// JSON beside the password item.
pub fn guard_key(profile: &str) -> String {
    format!("{}/password-guard", storage(profile))
}

/// Item for a profile's password.
pub fn password_key(profile: &str) -> String {
    format!("{}/password", storage(profile))
}

/// Keychain account for a profile's OAuth token bundle (JSON: access token,
/// refresh token, expiry).
pub fn token_key(profile: &str) -> String {
    format!("{}/token", storage(profile))
}

/// Keychain account for a profile's `device_token`.
///
/// This is the value that buys device trust: Robinhood ties an approved device
/// to it, so reusing the *same* token on later logins is what stops every run
/// from raising a fresh device-approval challenge. It is generated once
/// (a v4 UUID) and then never rotated — regenerating it is indistinguishable,
/// from the provider's side, from logging in on a brand-new device.
pub fn device_key(profile: &str) -> String {
    format!("{}/device", storage(profile))
}

/// Keychain account for an in-flight login parked mid-challenge.
///
/// A challenge/verification workflow is bound to the login attempt that
/// started it, so `rhd auth login --code <CODE>` has to resume *that* attempt.
/// Starting a fresh login and presenting the code against it would offer the
/// code to a workflow that never issued one. Single-use: deleted on the next
/// attempt whether it succeeds or fails, so a stale parked workflow can only
/// ever be replayed once and the provider's own rejection is the expiry
/// signal.
pub fn pending_key(profile: &str) -> String {
    format!("{}/pending", storage(profile))
}

/// On-disk, non-secret settings.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Config {
    /// The login profiles, one per household Robinhood login; every account command
    /// names one. A `default_profile` of 0.6 and earlier is not read, and goes at the
    /// next write.
    #[serde(default, skip_serializing_if = "Profiles::is_empty")]
    pub profiles: Profiles,
}

/// One login's settings: whose it is, and which brokerage account to act on when no
/// `-a` names one. No secrets.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The Robinhood username (an email address). Stored so `auth status` can
    /// report who a profile is for without a network call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Default brokerage account number within this login, which a person sets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

impl Config {
    /// Comma-separated profile names, for error messages.
    pub fn profile_names(&self) -> String {
        if self.profiles.is_empty() {
            return "none configured".into();
        }
        self.profiles
            .names()
            .map(|n| n.as_str().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The settings of `name`, when it is a profile; none otherwise.
    pub fn profile(&self, name: &str) -> Option<Profile> {
        let name = ProfileName::parse(name).ok()?;
        if !self.profiles.contains(&name) {
            return None;
        }
        self.profiles.settings(&name).ok()
    }

    /// Change the settings of `name`, which must be a profile.
    pub fn update_profile(
        &mut self,
        name: &str,
        change: impl FnOnce(&mut Profile),
    ) -> Result<(), CliError> {
        let name = ProfileName::parse(name)?;
        let mut settings: Profile = self.profiles.settings(&name)?;
        change(&mut settings);
        self.profiles.set_settings(&name, &settings)
    }

    /// Add `name` with no settings: a test's config.
    #[cfg(test)]
    pub fn add_profile(&mut self, name: &str) {
        self.profiles.add(ProfileName::parse(name).unwrap());
    }

    /// Whether `name` is a configured profile.
    #[cfg(test)]
    pub fn has_profile(&self, name: &str) -> bool {
        ProfileName::parse(name).is_ok_and(|n| self.profiles.contains(&n))
    }

    /// The brokerage account number: the flag, else the profile's `account` setting,
    /// else `None` (whatever the provider lists).
    pub fn resolve_account(&self, profile: &str, flag: Option<&str>) -> Option<String> {
        if let Some(a) = flag {
            return Some(a.to_string());
        }
        self.profile(profile).and_then(|p| p.account)
    }
}

/// Beside the config, the file a rename of an old name keeps it in as it was
/// ([`rename_old_names`]): what rhd 0.6.0 needs back to use a renamed profile.
pub const BEFORE_RENAME: &str = "before-0.7";

/// What [`rename_old_names`] did: `(old, new)` for each name, and the copy of the config
/// it made first, if it made one.
#[derive(Debug, Default)]
pub struct Renamed {
    pub names: Vec<(String, String)>,
    pub copy: Option<std::path::PathBuf>,
}

/// rhd 0.6 took profile names cli-common does not (capitals). A config with one would
/// not read at all, so each is renamed, in one locked write, to its name in lower case,
/// keeping its storage name: its keychain items and browser profile stay where they
/// are. A name whose new form is taken is an error.
///
/// Before such a write the file is copied, byte for byte, unless a copy already holds
/// every name about to be renamed ([`keep_before_rename`]): rhd 0.6.0 reads a renamed
/// profile's items under its old name only.
pub fn rename_old_names(store: &ConfigStore) -> Result<Renamed, CliError> {
    if old_names(store)?.is_empty() {
        return Ok(Renamed::default());
    }
    let path = store.path()?;
    let mut renamed = Vec::new();
    let mut copy = None;
    store.update(|v: &mut Value| {
        renamed.clear();
        copy = None;
        let Some(map) = v.get_mut("profiles").and_then(Value::as_object_mut) else {
            return Ok(());
        };
        let olds: Vec<String> = map
            .keys()
            .filter(|k| *k != NEWER_KEY && ProfileName::parse(k).is_err())
            .cloned()
            .collect();
        if !olds.is_empty() {
            copy = keep_before_rename(&path, &olds)?;
        }
        let names: Vec<String> = map.keys().cloned().collect();
        for old in names {
            if old == NEWER_KEY || ProfileName::parse(&old).is_ok() {
                continue;
            }
            let new = alias_of(&old);
            if ProfileName::parse(&new).is_err() || map.contains_key(&new) {
                return Err(CliError::Usage(format!(
                    "login profile `{old}` of rhd 0.6 has a name rhd no longer takes, and `{new}` \
                     is taken or no name either: rename it in {} to 1 to 32 lowercase letters, \
                     digits, `-` or `_`, with `\"{STORAGE_KEY}\": \"{old}\"` to keep its sign-in",
                    path.display()
                )));
            }
            let mut entry = map.remove(&old).unwrap_or_default();
            if !entry.is_object() {
                entry = Value::Object(Default::default());
            }
            if entry.get(STORAGE_KEY).is_none() {
                entry[STORAGE_KEY] = Value::String(old.clone());
            }
            map.insert(new.clone(), entry);
            renamed.push((old, new));
        }
        Ok(())
    })?;
    Ok(Renamed {
        names: renamed,
        copy,
    })
}

/// Keep the config at `path` (read through a link), as it is now, before `olds` are
/// renamed: in `<path>.before-0.7`, or when that exists, in `<path>.before-0.7.<n>`, `n`
/// the next free number from 1. A copy is never replaced, so each holds the config as it
/// was before one rename. None is made when an existing copy already has a profile under
/// every name in `olds`: that copy is the one a rollback of them needs. Each create is
/// exclusive and owner-only, and runs under the config's lock, so the bytes are those
/// the rename reads. A copy that cannot be made stops the rename, which then writes
/// nothing. Returns the copy made.
fn keep_before_rename(
    path: &std::path::Path,
    olds: &[String],
) -> Result<Option<std::path::PathBuf>, CliError> {
    use pk_cli_core::private_file::{self, Replace};
    // Beside the config's own path, as cli-common keeps `config.json.before-storage-names`.
    let named = |n: usize| {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{BEFORE_RENAME}"));
        if n > 0 {
            name.push(format!(".{n}"));
        }
        path.with_file_name(name)
    };
    let failed = |copy: &std::path::Path, e: std::io::Error| {
        CliError::Other(format!(
            "keeping {} before renaming its old profile names, in {}: {e}; nothing was renamed",
            path.display(),
            copy.display()
        ))
    };
    let holds_all = |copy: &std::path::Path| {
        std::fs::read(copy)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("profiles").and_then(Value::as_object).cloned())
            .is_some_and(|m| olds.iter().all(|o| m.contains_key(o)))
    };
    let bytes = std::fs::read(path).map_err(|e| failed(&named(0), e))?;
    let mut n = 0;
    loop {
        let copy = named(n);
        match private_file::write(&copy, &bytes, Replace::Never) {
            Ok(()) => return Ok(Some(copy)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if holds_all(&copy) {
                    return Ok(None);
                }
                n += 1;
            }
            Err(e) => return Err(failed(&copy, e)),
        }
    }
}

/// What [`rename_old_names`] would rename, without writing.
pub fn old_names(store: &ConfigStore) -> Result<Vec<(String, String)>, CliError> {
    // A file that does not read at all is the command's to report, which may go on
    // without it (`auth logout`).
    let Ok(raw) = store.load::<Value>() else {
        return Ok(Vec::new());
    };
    Ok(raw
        .get("profiles")
        .and_then(Value::as_object)
        .map(|m| {
            m.keys()
                .filter(|k| *k != NEWER_KEY && ProfileName::parse(k).is_err())
                .map(|k| (k.clone(), alias_of(k)))
                .collect()
        })
        .unwrap_or_default())
}

/// `name` in lower case, every character but a letter, digit, `-` or `_` a `-`.
fn alias_of(name: &str) -> String {
    name.chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '-' | '_') => c,
            _ => '-',
        })
        .take(32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items are namespaced per profile, so two household logins never share one.
    #[test]
    fn keychain_keys_are_profile_scoped() {
        assert_eq!(password_key("spouse"), "spouse/password");
        assert_eq!(token_key("spouse"), "spouse/token");
        assert_eq!(device_key("spouse"), "spouse/device");
        assert_eq!(pending_key("spouse"), "spouse/pending");
        assert_ne!(password_key("a"), password_key("b"));
    }

    /// A `default_profile` of 0.6 is not read, and a write drops it.
    #[test]
    fn a_default_profile_of_0_6_changes_nothing_and_goes() {
        let c: Config = serde_json::from_str(
            r#"{"default_profile":"spouse","profiles":{"spouse":{"username":"owner@example.com"}}}"#,
        )
        .unwrap();
        assert_eq!(
            c.profile("spouse").unwrap().username.as_deref(),
            Some("owner@example.com")
        );
        assert!(!serde_json::to_string(&c)
            .unwrap()
            .contains("default_profile"));
    }

    #[test]
    fn the_account_is_the_flag_else_the_setting() {
        let c: Config =
            serde_json::from_str(r#"{"profiles":{"spouse":{"account":"5551234"}}}"#).unwrap();
        assert_eq!(
            c.resolve_account("spouse", None).as_deref(),
            Some("5551234")
        );
        assert_eq!(
            c.resolve_account("spouse", Some("777")).as_deref(),
            Some("777")
        );
        assert_eq!(c.resolve_account("other", None), None);
    }

    #[test]
    fn an_old_name_becomes_lowercase() {
        assert_eq!(alias_of("Household"), "household");
        assert_eq!(alias_of("Mom_2"), "mom_2");
    }
}
