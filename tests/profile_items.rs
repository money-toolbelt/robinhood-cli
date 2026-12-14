//! Where a profile's items are kept, through the binary, with the tests' keychain in
//! files (`RHD_TEST_KEYS`, feature `test-keys`): a profile from before 0.7.0 keeps its
//! keychain items under its own name, also after a rename; one added since keeps vault
//! entries under its storage name. Nothing here reaches the network.

use std::path::{Path, PathBuf};

use assert_cmd::Command;

struct Home(tempfile::TempDir);

impl Home {
    fn new(config: &str) -> Self {
        let home = Home(tempfile::tempdir().unwrap());
        std::fs::create_dir_all(home.app()).unwrap();
        std::fs::write(home.app().join("config.json"), config).unwrap();
        home
    }

    fn app(&self) -> PathBuf {
        self.0.path().join(".config/rhd")
    }

    fn keys(&self) -> PathBuf {
        self.app().join("test-keys")
    }

    fn item(&self, name: &str) -> PathBuf {
        self.keys().join(name.replace('/', "%2F"))
    }

    fn rhd(&self, args: &[&str], stdin: &str) -> assert_cmd::assert::Assert {
        let dir: &Path = self.0.path();
        Command::cargo_bin("rhd")
            .unwrap()
            .env("HOME", dir)
            .env("XDG_CONFIG_HOME", dir.join(".config"))
            .env("XDG_DATA_HOME", dir.join(".local/share"))
            .env("RHD_TEST_KEYS", "1")
            .env("RHD_CHROME", "/nonexistent/rhd-test-chrome")
            .env_remove("RHD_PROFILE")
            .env_remove("RHD_ACCOUNT")
            .args(["--config", self.app().join("config.json").to_str().unwrap()])
            .args(args)
            .write_stdin(stdin)
            .assert()
    }
}

/// A profile of 0.6 keeps its keychain items where they are, also after a rename, and a
/// logout with `--forget` of the renamed profile removes them.
#[test]
fn a_profile_from_before_keeps_its_keychain_items_through_a_rename() {
    let home = Home::new(r#"{"profiles":{"spouse":{}}}"#);
    std::fs::create_dir_all(home.keys()).unwrap();
    std::fs::write(home.item("spouse/password"), "dummy-old").unwrap();
    home.rhd(&["profiles", "rename", "spouse", "partner"], "")
        .success();
    assert!(home.item("spouse/password").exists());
    home.rhd(
        &[
            "--profile",
            "partner",
            "auth",
            "set-credential",
            "--stdin",
            "--overwrite",
        ],
        "dummy-new\n",
    )
    .success();
    assert_eq!(
        std::fs::read_to_string(home.item("spouse/password")).unwrap(),
        "dummy-new"
    );
    assert!(!home.item("partner/password").exists());
    home.rhd(&["--profile", "partner", "auth", "logout", "--forget"], "")
        .success();
    assert!(!home.item("spouse/password").exists());
}

/// A profile added now keeps its password in the vault, under its storage name, and
/// `profiles remove` takes it out.
#[test]
fn a_profile_added_now_keeps_vault_entries() {
    let home = Home::new("{}");
    home.rhd(&["profiles", "add", "work"], "").success();
    home.rhd(
        &["--profile", "work", "auth", "set-credential", "--stdin"],
        "dummy-one\n",
    )
    .success();
    let names: Vec<String> = std::fs::read_dir(home.keys())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        !names.iter().any(|n| n.ends_with("%2Fpassword")),
        "no keychain item for a new profile: {names:?}"
    );
    let vault = home.keys().join("vault");
    let entries = || {
        std::fs::read_dir(&vault).map_or(0, |d| {
            d.flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".pkv"))
                .count()
        })
    };
    assert!(entries() > 0, "the password is a vault entry");
    home.rhd(&["profiles", "remove", "work", "--force"], "")
        .success();
    assert_eq!(entries(), 0, "the removal takes the vault entries");
}

/// `rhd mcp --profile p` stays with that login: through a rename its calls go on, and
/// name the new name in the sign-in remedy; once it is removed, calls are refused, also
/// when another profile takes its name.
#[test]
fn the_server_follows_its_profile_through_a_rename_and_stops_at_its_removal() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let home = Home::new(r#"{"profiles":{"p":{}}}"#);
    let dir = home.0.path();
    let mut child = Killed(
        std::process::Command::new(env!("CARGO_BIN_EXE_rhd"))
            .env("HOME", dir)
            .env("XDG_CONFIG_HOME", dir.join(".config"))
            .env("RHD_TEST_KEYS", "1")
            .args(["--config", home.app().join("config.json").to_str().unwrap()])
            .args(["--profile", "p", "mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut stdin = child.0.stdin.take().unwrap();
    let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
    let mut ask = |id: u64, method: &str, params: serde_json::Value| -> serde_json::Value {
        let msg =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        loop {
            let v: serde_json::Value =
                serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            if v["id"] == serde_json::json!(id) {
                return v;
            }
        }
    };
    ask(
        1,
        "initialize",
        serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {},
                           "clientInfo": {"name": "test", "version": "0"}}),
    );
    let mut call = |id: u64| -> String {
        let r = ask(
            id,
            "tools/call",
            serde_json::json!({"name": "robinhood_portfolio", "arguments": {}}),
        );
        assert_eq!(r["result"]["isError"], true, "{r}");
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };

    let first = call(2);
    assert!(first.contains("--profile p"), "{first}");
    home.rhd(&["profiles", "rename", "p", "r"], "").success();
    let renamed = call(3);
    assert!(renamed.starts_with("auth:"), "{renamed}");
    assert!(renamed.contains("--profile r"), "{renamed}");
    home.rhd(&["profiles", "remove", "r", "--force"], "")
        .success();
    home.rhd(&["profiles", "add", "p"], "").success();
    let removed = call(4);
    assert!(
        removed.contains("was removed after this server started"),
        "{removed}"
    );
}

/// A child process killed and reaped when this goes out of scope, on every path out of
/// a test, a failed assertion's included.
struct Killed(std::process::Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A password login with no username known names both ways to give one: the flag, or
/// the profile's setting through `config set`, since `profiles add` takes a name only.
/// It stops before any item is read or the network reached.
#[test]
fn a_login_without_a_username_says_how_to_set_one() {
    let home = Home::new(r#"{"profiles":{"home":{}}}"#);
    let out = home
        .rhd(
            &["--profile", "home", "auth", "login", "--non-interactive"],
            "",
        )
        .code(2);
    let err = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(err.contains("--username <EMAIL>"), "{err}");
    assert!(err.contains("rhd profiles add home"), "{err}");
    assert!(
        err.contains("rhd config set home.username <EMAIL>"),
        "{err}"
    );
    assert!(!err.contains("add home --username"), "{err}");
    assert!(!home.keys().exists(), "nothing was stored");
    home.rhd(
        &["config", "set", "home.username", "owner1@example.com"],
        "",
    )
    .success();
    home.rhd(&["config", "show", "--json"], "")
        .success()
        .stdout(predicates::str::contains("owner1@example.com"));
}

/// The first run that renames a 0.6 name keeps the config as it was in
/// `config.json.before-0.7`, byte for byte and owner-only, for a rollback to 0.6.0, and
/// says where. A copy is never replaced: a 0.6 name added later, which that copy does not
/// hold, is kept in `config.json.before-0.7.1` before its rename. A rename whose names a
/// copy holds already (the first copy put back) makes none, and neither does a run that
/// renames nothing.
#[test]
fn a_rename_of_an_old_name_keeps_the_config_as_it_was_once() {
    let plain = Home::new(r#"{"profiles":{"home":{}}}"#);
    plain.rhd(&["profiles", "list", "--json"], "").success();
    assert!(!plain.app().join("config.json.before-0.7").exists());

    let first = "{\"profiles\":{\"Home\":{\"username\":\"owner1@example.com\"}}}\n";
    let home = Home::new(first);
    let config = home.app().join("config.json");
    let copy = home.app().join("config.json.before-0.7");
    let second_copy = home.app().join("config.json.before-0.7.1");
    let out = home.rhd(&["profiles", "list", "--json"], "").success();
    let err = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(err.contains("`Home` is now `home`"), "{err}");
    assert!(err.contains(&copy.display().to_string()), "{err}");
    assert_eq!(std::fs::read(&copy).unwrap(), first.as_bytes());
    assert_mode_600(&copy);
    let now = std::fs::read_to_string(&config).unwrap();
    assert!(now.contains("\"home\""), "{now}");

    // A second cycle: a 0.6 name added after the first copy, then renamed.
    let mut v: serde_json::Value = serde_json::from_str(&now).unwrap();
    v["profiles"]["Work"] = serde_json::json!({});
    let second = serde_json::to_vec_pretty(&v).unwrap();
    std::fs::write(&config, &second).unwrap();
    let out = home.rhd(&["profiles", "list", "--json"], "").success();
    let err = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(err.contains("`Work` is now `work`"), "{err}");
    assert!(err.contains(&second_copy.display().to_string()), "{err}");
    assert_eq!(std::fs::read(&copy).unwrap(), first.as_bytes());
    assert_eq!(std::fs::read(&second_copy).unwrap(), second);
    assert_mode_600(&second_copy);

    // Nothing to rename: no copy.
    home.rhd(&["profiles", "list", "--json"], "").success();
    // The first copy put back: its names are in a copy already, so none is made.
    std::fs::write(&config, first).unwrap();
    let out = home.rhd(&["profiles", "list", "--json"], "").success();
    let err = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(err.contains("`Home` is now `home`"), "{err}");
    assert!(!err.contains("is kept in"), "{err}");
    assert!(!home.app().join("config.json.before-0.7.2").exists());
    assert_eq!(std::fs::read(&copy).unwrap(), first.as_bytes());
    assert_eq!(std::fs::read(&second_copy).unwrap(), second);
}

fn assert_mode_600(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{}: {mode:o}", path.display());
    }
    #[cfg(not(unix))]
    let _ = path;
}
