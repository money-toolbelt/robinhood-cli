# Changelog

## v0.8.0 — unreleased

- `rhd transactions splits [--since D] [--until D] [--limit N] [--all-accounts]`
  (`split-payment-list/v1`) lists the stock splits paid into an account: date, direction,
  `split_ratio` `{new, old}`, the split's id as `corporate_action_id`, the ticker after (and
  before, when the instrument changed), and the shares before and after. It reads
  `/corp_actions/v2/split_payments/`, live-verified 2026-12-14 (docs/api.md §3.15). Neither
  order feed records a split, so a realized-gains replay needs this read to restate lots.

## v0.7.0

Every command that reads an account names its login with `--profile <NAME>`. There is no
default profile, a lone profile is never picked, and no variable names one.

- Without `--profile` an account command exits 2 and lists the profiles; a name the config
  does not know is the same usage error. `profiles …`, `config …`, `info`, `completions` and
  `self-update` take no `--profile`. `-p` is gone.
- `default_profile` in the config changes nothing and is dropped at the next write. `rhd
  profiles use`, `$RHD_PROFILE` and `$RHD_ACCOUNT` are gone. The brokerage account is `-a`,
  else the profile's `account` setting, which a person sets.
- `rhd mcp` acts for the profile of `rhd mcp --profile <NAME>`, followed through a rename;
  started without one, each tool call is a usage error that says so, and once that profile is
  removed each call is refused (exit 1 kind `other`) until the server is started again. The Claude Desktop extension asks for the profile.
- Profiles come from cli-common: `profiles list|add|rename|remove|leftovers`
  (`profile-list/v1`). `profiles add` takes a name only; `config set <NAME>.username` sets the
  username. A profile added now keeps its sign-in in the vault under its storage name
  (`<name>.<16 hex digits>`); a profile of 0.6 keeps its keychain items under its own name, also
  after a rename.
- A profile name of 0.6 with capitals is renamed to lower case on the first run, keeping its
  sign-in, and the run says so; `config show` reports it without making it. Before the rename
  the config is copied as it was to `config.json.before-0.7` beside it (`0600`), and the run
  names the copy. A copy is never overwritten: a later rename of a 0.6 name no copy holds
  (one added after the first rename) is kept in `config.json.before-0.7.1`, then `.2`, and so
  on. A rename whose names a copy already holds makes none.

### Affected callers

These run `rhd` without `--profile` today, and 0.7.0 refuses them with exit 2. Update them
first, then install rhd 0.7.0:

1. **tax-cli**: install the first release with tax-cli PR 263, which passes `--profile` to
   `rhd dividends list`, `interest list` and `net-worth`. Then name each entity's login:
   `tax entities update <ID> --source-profile <NAME>`. An older tax-cli runs `rhd` with no
   profile, and every Robinhood read of `tax pull` fails.
2. **The robinhood-cli Claude Code plugin** (claude-plugins, `plugins/robinhood-cli`): its
   `.mcp.json` must start the server as `rhd mcp --profile <NAME>`, and its README must drop
   `rhd profiles use`. Its current `rhd mcp` with no profile starts, and then fails every tool
   call with a usage error.

### Rolling back to 0.6.0

With only profiles of 0.6 whose names were lowercase already, install 0.6.0: the config 0.7.0
writes is one 0.6.0 reads, and the keychain items were not moved. Pass `--profile` as before,
or set `default_profile` again.

A profile of 0.6 that 0.7.0 renamed (a name with capitals, now lowercase) keeps its keychain
items under its old name, which 0.6.0 finds only under that name. Before 0.6.0 can use it, give
it its old name back from the newest copy: `config.json.before-0.7` or, if there are numbered
ones, the one with the highest number. Or put that copy back as `config.json`. A copy is the
config as it was before that rename, so a change made under 0.7.0 since then is not in it.

Adding a profile under 0.7.0 marks the config so that 0.6.0 refuses it, and keeps the file as it
was beside it as `config.json.before-storage-names`. Remove such profiles first (`rhd profiles
remove <NAME>`; 0.6.0 cannot read their vault entries), then put that file back as
`config.json` and install 0.6.0.

**Way back to 0.7.0**: install it. It reads the config of 0.6.0 as on the first upgrade.

## v0.6.0 — unreleased

Moves to cli-common v0.57.0, and is the first release under AGPL-3.0-only; v0.5.1 and earlier
were published under MIT OR Apache-2.0. The stored password is not sent again after Robinhood
refused it, and a login without a person starts no device approval and asks for no code.

- Every password `rhd` sends goes through cli-common's `password_guard`, under the refresh lock,
  with what came of the try kept in the keychain item `<profile>/password-guard` beside the
  password.
  - "Unable to log in with provided credentials" is a refusal, and the word "locked" in
    Robinhood's message a lock: neither is sent again until `auth retry` or a new password.
    Robinhood gives the same "Unable to log in" when it takes the client for a bot, so the
    remedy says to check the password on robinhood.com and then `auth retry` at the screen.
  - No answer after the post, or a 500, leaves the outcome unknown: one more `auth login` at a
    terminal after 15 minutes, then none. 400, 403, 404, 429 and 502-504, an HTML page from
    Robinhood's edge, or no connection judge nothing.
- `auth login` without a terminal, or with `--non-interactive`, never sends a password with a
  record. When Robinhood wants a device approval it does not start one, so no push or code goes
  out, and the try is on record as needing a person (`password_needs_person`).
- New: `auth retry` (`auth-retry/v1`) sends the stored password once more after asking; with
  nothing on record it says so and asks nothing. `--channel sms|email` as for `auth login`.
- A parked approval or code is resumed with the wait for the phone outside the refresh lock;
  only the password post is under it, so a renewal in another process is not kept waiting. A
  resume asks the guard first: when it would stop the password, the code is not spent and the
  attempt stays parked.
- `auth status` shows `password_block`, and a record that does not read as `problem`, without
  failing. `auth logout --forget` and `profiles remove` delete the
  record with the password. Storing a password (`--stdin`, `--from-env`, the prompt,
  `auth set-credential`) writes it first and a cleared record after it.
- Profiles, `--profile`, `default_profile` and `$RHD_PROFILE` are unchanged in this release.

### Rolling back to 0.5.1

Run `rhd auth status --profile <NAME>` for each profile first. If one shows a `password_block`,
store the right password (`auth set-credential --stdin --overwrite`): 0.5.1 keeps no record and
sends the stored password on every `auth login`. Then install 0.5.1. It ignores the
`<profile>/password-guard` items; `rhd auth logout --forget` of 0.6.0 removes them.

**Way back to 0.6.0**: install it. A record 0.5.1 left in place is still read.


## v0.5.1 — 2026-11-03

Moves to cli-common v0.27.0.

- `auth logout --forget` removes the connector token `mcp-http-token`, which every login shares,
  and says what that does not end: a running `rhd mcp --http` keeps the token it started with.
- `robinhood_activity` and `robinhood_documents` page by position, so a row that arrives between
  pages repeats nothing and skips nothing. Rows of the same day now run in a fixed order of their
  own. A cursor from an earlier version still works, as the count of rows it holds.
- A password, a code or a refresh token stays on the host it was for. reqwest re-sends a body on a
  307 or 308, so a POST refuses a redirect to another host, and other requests refuse one that
  leaves https.
- An error no longer quotes a URL's query, in reqwest's text or its own. On Windows, a session too
  long for one credential is split and read back as one.

## v0.5.0 — 2026-11-03

A browser sign-in now runs in a profile `rhd` keeps per login, where it used to run
in a scratch profile deleted after every sign-in. Moves to cli-common v0.20.0.

- `rhd auth login` no longer prints the username on stderr, which can end up in a log or an agent's transcript. It still names the profile and the account count.
- `rhd auth login --browser` keeps a Chrome profile on disk for each login profile,
  owner-only (`0700`), at
  `~/Library/Application Support/piekstra.rhd/browser-profile-<NAME>` on macOS and
  under `$XDG_DATA_HOME` (or `~/.local/share`) on Linux, so Robinhood's own cookies
  carry over and a later sign-in often asks for less, and one household account's
  sign-in never opens signed in as another. Other systems still use a scratch
  profile every time.
- The trade: it is a full Chrome profile, so it also holds browsing history with full
  URLs, query strings included, and the HTTP cache. Chrome's cookie encryption does
  not cover those; `0700` is their only protection, and ordinary backups usually include the directory.
  On Linux with no desktop keyring Chrome encrypts the cookies with a fixed, publicly
  known key, so there the session cookie has only `0700` too. SECURITY.md has the
  details.
- `rhd auth login --browser --fresh-profile` runs one sign-in in a scratch profile,
  and leaves the kept one alone.
- `rhd auth logout` and `rhd profiles remove` also remove that login's kept profile,
  and only that one, and now attempt every step even after one fails. If one fails
  they say what is cleared and what remains, and exit with the first failure's code.
  While a sign-in or a Chrome is using the profile, or when the path is a symlink or
  another user's, that is exit 1. The config entry goes last, only once the rest is
  clear, so the retry can find the login. A config file that cannot be parsed stops no
  step when `--profile` or `RHD_PROFILE` names the login; without a name logout asks
  for one. A named login the config does not know now runs every step too and says so,
  where it used to be exit 4, so what a failed first sign-in left can be removed. Reads
  of that name stay refused.
- Every failure once the window has opened now says the kept profile stays and that
  `rhd auth logout` removes it: a timeout, a closed window, Ctrl-C, Robinhood
  throttled or down during the check, a keychain write that fails.
- `rhd auth status` reports whether the active login keeps a profile (`browser_profile`
  with `--json`, a `Browser:` line otherwise), not whether anything is signed in there.
- A login whose name a Chrome profile cannot carry (anything but 1 to 64 ASCII
  letters, digits, `-` or `_`) is refused by `--browser`, exit 2, before Chrome
  starts, and never mapped onto another login's profile. `--browser --fresh-profile`
  still signs it in, and reads and logout work as before. `rhd profiles add` now
  also refuses a name over 64 characters.
- The profile keeps no tokens between runs. Its site storage, where the web app holds
  them in `web:auth_state`, is removed before Chrome starts and again once Chrome has
  stopped; after a crash or a second Ctrl-C, the next launch removes it. Its cookies
  stay, and Chrome now quits over its debug port, so a fresh one reaches the disk.
- The capture now takes a session only once it is short of `rhd`'s renewal point and
  Robinhood has not refused it. That is its one read: the accounts page it got is the
  proof, and the session goes straight to the keychain. A token Robinhood refused with a
  401 or its own JSON is not sent again, and a timeout says what the read answered.
- If that read cannot decide (a bot check's page, a throttle, an outage, a dropped
  connection, an answer that is not the accounts list), the sign-in is kept: the session
  is stored, the exit is 0, `session-import/v1` says `verified: false` (it always carries
  `verified`, a boolean, `true` when a read accepted the session), and a warning says why,
  even under `-q`, that it is unverified, and that if reads keep failing, `rhd auth login
  --browser --overwrite` is the way out.
- After a bot check's page or a 403 with no JSON, that warning says a new sign-in may not
  help, because the block is on the client rather than the session: wait or try another
  network, and only if reads still fail after that, run `rhd auth login --browser
  --overwrite`. A renewal's error says the same, and so do an ordinary read's error,
  still exit 3, and the MCP tools' fix for an HTML 403 or a 403 with no JSON.
- An HTML page on an ordinary read with any other status, such as a 200, names both
  remedies, still exit 3, because a session logged out or revoked elsewhere answers the
  same way: if that happened, sign in now with `rhd auth login --browser --overwrite`;
  otherwise a bot check may clear after waiting. The MCP tools' fix says the same and
  asks for one more call at most.
- A 5xx from the token endpoint is now exit 5 whatever its body, at a renewal and at a
  password login, with no sign-in advice. An HTML 5xx was exit 3 and asked for a sign-in,
  which during an outage could replace a session whose refresh token still worked.
- A failed renewal of a browser session names `--overwrite`, because the session is still
  stored and `--browser` refuses without the flag.
- `rhd auth login --help` no longer offers `--no-verify`, which no login path reads: the
  password login always reads before it stores. It still parses, so a script that passes
  it keeps working.
- `rhd auth login --browser` now refuses before Chrome opens, exit 2, when this login
  already has a stored session and `--overwrite` was not passed. It used to replace the
  stored session with no flag. Messages that send you back to sign in with a session
  stored now name `--overwrite`.
- Before going back to an older release, run `rhd auth logout --profile <NAME>` for each
  login. An older release does not know the kept profiles and its logout leaves them
  behind; otherwise delete
  `~/Library/Application Support/piekstra.rhd/browser-profile-*` (on Linux, under
  `$XDG_DATA_HOME` or `~/.local/share`) by hand afterwards.
- A 429 or a 5xx with an HTML body is now exit 5, like any other 429 or 5xx, and no
  longer reads as a refused session (exit 3) on any command.
