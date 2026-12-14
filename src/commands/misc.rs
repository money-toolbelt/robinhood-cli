//! `info` and `config` — the parts of the standard surface that need neither
//! the provider nor a credential.

use pk_cli_config::ConfigStore;
use pk_cli_core::info::{AuthInfo, CliInfo};
use pk_cli_core::{output, CliError, CommonArgs};

use crate::config::{Config, BIN, REPO};

/// `rhd info` — machine discovery (`cli-info/v1`).
pub fn info(json_mode: bool) -> Result<(), CliError> {
    let info = CliInfo::new(
        BIN,
        env!("CARGO_PKG_VERSION"),
        &format!("https://github.com/{REPO}"),
        AuthInfo {
            required: true,
            method: "browser-session".into(),
            login_hint: Some(login_hint()),
        },
        &[
            "profiles",
            "accounts",
            "positions",
            "options",
            "transactions",
            "transfers",
            "dividends",
            "interest",
            "net-worth",
            "documents",
            "api",
            "mcp",
        ],
    )
    .with_profiles(&[pk_cli_documents::PROFILE]);
    let v = serde_json::to_value(&info).unwrap_or_default();
    if json_mode {
        output::json(&v);
    } else {
        output::render(&v);
    }
    Ok(())
}

/// The browser sign-in first, then its fallback for a machine without
/// Chrome. The password login is left out: its device approval never reaches
/// the owner's phone (docs/api.md §2.8).
fn login_hint() -> String {
    format!(
        "{BIN} auth login --browser, or without Chrome: pbpaste | {BIN} auth login --session-stdin"
    )
}

/// The `config` subcommand, expressed without clap so this module does not
/// depend on the command tree.
pub enum ConfigOp<'a> {
    Path,
    Show,
    Set(&'a str, &'a str),
    Unset(&'a str),
}

pub fn config(
    common: &CommonArgs,
    store: &ConfigStore,
    cfg: Config,
    op: ConfigOp<'_>,
) -> Result<(), CliError> {
    match op {
        ConfigOp::Path => {
            println!("{}", store.path()?.display());
            Ok(())
        }
        ConfigOp::Show => {
            let v = serde_json::to_value(&cfg).unwrap_or_default();
            if common.json {
                output::json(&v);
            } else {
                output::render(&v);
            }
            Ok(())
        }
        ConfigOp::Set(key, value) => {
            let key = parse_key(key)?;
            store.update(|cfg: &mut Config| match key {
                Key::Username(p) => cfg.update_profile(p, |e| e.username = Some(value.to_string())),
                Key::Account(p) => cfg.update_profile(p, |e| e.account = Some(value.to_string())),
            })
        }
        ConfigOp::Unset(key) => {
            let key = parse_key(key)?;
            store.update(|cfg: &mut Config| match key {
                Key::Username(p) => cfg.update_profile(p, |e| e.username = None),
                Key::Account(p) => cfg.update_profile(p, |e| e.account = None),
            })
        }
    }
}

/// A settable config key. Profile-scoped keys are dotted so one flat key space
/// can address several logins: `spouse.account`.
#[derive(Debug)]
enum Key<'a> {
    Username(&'a str),
    Account(&'a str),
}

fn parse_key(key: &str) -> Result<Key<'_>, CliError> {
    if key == "default_profile" {
        return Err(CliError::Usage(
            "there is no default profile: every command that reads an account names one with \
             `--profile <NAME>`"
                .into(),
        ));
    }
    if let Some((profile, field)) = key.split_once('.') {
        if profile.is_empty() {
            return Err(CliError::Usage(
                "config key is missing a profile name before the `.`".into(),
            ));
        }
        return match field {
            "username" => Ok(Key::Username(profile)),
            "account" => Ok(Key::Account(profile)),
            other => Err(CliError::Usage(format!(
                "unknown config key `{profile}.{other}` (known: <profile>.username, \
                 <profile>.account)"
            ))),
        };
    }
    Err(CliError::Usage(format!(
        "unknown config key `{key}` (known: <profile>.username, <profile>.account)"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotted_keys_address_a_named_login() {
        // There is no default profile any more.
        assert_eq!(parse_key("default_profile").unwrap_err().exit_code(), 2);
        assert!(matches!(
            parse_key("spouse.account"),
            Ok(Key::Account("spouse"))
        ));
        assert!(matches!(
            parse_key("primary.username"),
            Ok(Key::Username("primary"))
        ));
    }

    #[test]
    fn unknown_keys_are_usage_errors_that_name_the_alternatives() {
        let err = parse_key("nope").unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("<profile>.account"));

        let err = parse_key("spouse.password").unwrap_err();
        assert_eq!(err.exit_code(), 2);
        // Passwords are keychain-only; the config must never accept one.
        assert!(err.to_string().contains("unknown config key"));

        assert_eq!(parse_key(".username").unwrap_err().exit_code(), 2);
    }

    /// `config set` changes a profile that was added, and makes none: `profiles add`
    /// is the one way to add a login.
    #[test]
    fn setting_a_profile_key_needs_the_profile() {
        let mut cfg = Config::default();
        let e = cfg
            .update_profile("spouse", |p| p.account = Some("123".into()))
            .unwrap_err();
        assert_eq!(e.exit_code(), 2, "{e}");
        cfg.add_profile("spouse");
        cfg.update_profile("spouse", |p| p.account = Some("123".into()))
            .unwrap();
        assert_eq!(
            cfg.profile("spouse").unwrap().account.as_deref(),
            Some("123")
        );
    }

    #[test]
    fn info_declares_the_documents_profile_and_the_spec() {
        let info = CliInfo::new(
            BIN,
            "0.1.0",
            "https://github.com/money-toolbelt/robinhood-cli",
            AuthInfo {
                required: true,
                method: "password".into(),
                login_hint: None,
            },
            &["accounts"],
        )
        .with_profiles(&[pk_cli_documents::PROFILE]);
        let v = serde_json::to_value(&info).unwrap();
        assert_eq!(v["schema"], "cli-info/v1");
        assert_eq!(v["spec"], "piekstra-cli/1");
        assert_eq!(v["name"], "rhd");
        assert_eq!(v["profiles"][0], "documents/v1");
    }
}
