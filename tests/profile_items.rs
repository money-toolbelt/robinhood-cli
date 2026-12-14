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
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rhd"))
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join(".config"))
        .env("RHD_TEST_KEYS", "1")
        .args(["--config", home.app().join("config.json").to_str().unwrap()])
        .args(["--profile", "p", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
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
    let _ = child.kill();
    let _ = child.wait();
}
