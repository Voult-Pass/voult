# voultd and voult-store design

Fixes what plan sections 5, 9 and 10.1 leave open. Messages: `crates/voult-proto`.

## 1. Files

| Path | Content |
|---|---|
| `$XDG_DATA_HOME/voult/` (default `~/.local/share/voult/`, directories 0700, files 0600) | The data root |
| `vaults/<vault id in hex>/vault.db` | One vault: everything about it |
| `computer.db` | What belongs to the computer: the vault list (id, readable name, time added), the settings, the selected vault and the approved browsers |
| `$XDG_RUNTIME_DIR/voult/daemon.sock` | Socket of Voult's own programs; `daemon.lock` next to it is `flock`ed so only one daemon runs |
| `$XDG_RUNTIME_DIR/voult/agent.sock` | Socket for agents (section 12) |

`VOULT_DATA_DIR` overrides the data directory (tests, development). Logs go to stderr only.

SQLite: WAL, `synchronous=FULL`, `foreign_keys=ON`, `secure_delete=ON`. A reply that says a change is saved is sent only after the commit returned.

| Table | Columns |
|---|---|
| `frames` | `seq INTEGER PRIMARY KEY`, `hash BLOB UNIQUE`, `bytes BLOB` |
| `pending` | `hash BLOB PRIMARY KEY`, `peer TEXT`, `bytes BLOB`. At most 10,000 and 32 MiB per peer, oldest dropped first; the whole mailbox counts as one peer |
| `local` | `key TEXT PRIMARY KEY`, `value BLOB`: the slots and settings below |

`frames` also has the `noted` and `shown` marks of core DESIGN 4.8. The engine writes frames only through `engine/ledger.rs`, which holds the store and hands it out read-only: every write notes what counted and checks `state/standing` for an undone "Take back control".

Those are the tables of `vault.db`. Its `local` keys: `vault_id`, `device_pubs`, `device_keys` (sealed), `password_slot`, `recovery_slot`, `secret/<name>` (sealed: cloud tokens, notices, the list of agents' sign-ins), `state/<name>` (non-secret sync state).

The vault directories are the truth about which vaults there are; `computer.db` only labels them. It is made with the first vault and deleted with the last, so a computer without a vault has nothing on disk. If it is lost or cannot be written, no vault is lost: each is called "Vault" until it is next unlocked, and browsers have to be approved again. The one `vault.db` of an older Voult is moved to its place at start (`voult_store::adopt`), before anything is opened.

Nothing readable about a vault is stored except its name, in `computer.db`, so that a locked vault can be told from another: no titles, addresses, names of computers or folders. Names are never logged. Browser names ("Chrome") and settings are plain.

## 2. Local keys

- Local root `R`: 32 random bytes, only ever in memory while unlocked.
- `device_keys` = `seal(derive(R, "device-keys"), aad = vault id, postcard(DeviceKeys))`. `secret/<name>` = `seal(derive(R, "local-secret"), aad = name, ..)`.
- Password slot: `{salt, params, sealed = seal(password_key, aad = "voult/1/password-slot" ‖ salt ‖ params, R)}`.
- Recovery slot: `hpke_seal(recovery.kem, "voult/1/recovery-slot", aad = device id, R)`. Rewritten when the current recovery key changes. It is only written to a key that the resolved membership says is current.
- Unlock: password → password slot → R → device keys → epoch keys from the log.
- Changing the password, on the computer where it happens: new salt, new R, reseal `device_keys` and every `secret/*`, new password and recovery slots, and the `PasswordSet` frame, all in one transaction.
- A `PasswordSet` from another computer that differs from the slot: re-encrypt the same R under the new key, and show `PasswordChangedElsewhere`.
- `ResetPassword`: the recovery file opens the recovery slot. Then as for changing the password.

## 3. Creating a vault

`PrepareVault` builds everything in memory and returns the PDF. `CommitSetup` creates the database, in the directory named by the new vault's id, under a temporary name, fills it in one transaction, syncs it, then renames it into place. Before that, nothing exists on disk, and quitting or crashing leaves nothing (a leftover temporary file is deleted at start).

## 4. Structure

- One **engine** thread per vault owns that vault's store and handles requests one at a time from a channel. Argon2, SQLite and folding block only this thread. The **draft** is an engine without a vault: the place where one is created, restored or joined. Once written, it is that vault's engine.
- The **hub** (`src/hub/`), one thread of its own, is in front of them and holds no keys. It keeps the list and the selection, the settings and the approved browsers, and passes every other request to the selected engine. It never waits for an engine: what it does with an answer is queued back to itself, and before each request and each answer it takes the reports that wait.
- Engines tell the hub things over one channel, in order: events, effects, `Here` (the vault and its name, sent before the `Unlocked` and the reply that follow), `Gone` (removed from this computer), `Entry` (what the list shows) and `Ended` (the thread is over, also by a panic). Clients get the events of the selected vault only, and `VaultsChanged` when the list changes.
- A Tokio runtime serves sockets, D-Bus and timers, and one sync task per engine. It talks to hub and engines by messages and never holds keys, except the `net` keys and cloud tokens.
- `Engine` state: `NoVault { setup }`, `Locked { graph }`, `Unlocked { vault, root, .. }`, `Removed`. Lock drops everything but the graph.
- A vault that cannot be opened at start, or whose engine fails, is `Damaged`: the hub answers for it, the others work, and `RemoveVaultHere` deletes it.

### Switching

At most one vault is open. An `Unlock` reaches an engine only if it is selected (it names its vault, so a password is never tried on another), and a vault is selected only after the one before has confirmed its lock (`Lock { Switched }`). Meanwhile commands wait in order; only `Lock` and `Quit` pass, and what was waiting before them and would open a vault is refused. A debug assertion counts open vaults after every report.

`SelectVault { vault: None }` selects the draft, up to 8 vaults. The connections that asked for it, or send it a setup request, own it. When the last of them closes and the draft holds no vault and no join is running, the vault before is selected again, still locked. Selecting another vault drops the draft, and with it a setup, join or sign-in. A browser cannot select another while a setup is under way (`Busy`). The draft is never stored as the selection. After a removal the vault before is selected, else the first, else a draft.

- `voultd` uses a global allocator that wipes memory on free and on reallocation, so parsing buffers and temporary strings leave nothing behind. Key-holding pages are locked with `region` where practical.
- A key never moves by value: every key type of `voult_core::crypto` holds its bytes in an allocation of its own, filled in place and wiped on drop.
- Handlers run in stack frames below the engine loop (`#[inline(never)]`), and after everything it runs the loop zeroes the stack under itself (`engine/stack.rs`), which no `Drop` reaches.
- `voultd` takes only `--help` and `--version`; anything else exits before the daemon does anything.
- A daemon whose `daemon.lock` has gone (the runtime directory was deleted) notices within 30 s and quits: no client can reach it, and a second one could start beside it.
- `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0` before anything else. The socket checks `SO_PEERCRED` uid. The browser role can send only `browser::Request` (separate type, separate decoder, 1 MiB limit).
- Restart always starts locked, with the vault selected last; all vaults are opened side by side. `SIGTERM` and `Quit` lock first.

## 5. Locking

Every engine locks, and the lock is confirmed (to the sleep inhibitor too) once all have.

Sources: `logind` `PrepareForSleep(true)` (take a delay inhibitor so locking finishes first), logind session `Lock` and `LockedHint`, `org.gnome.ScreenSaver` `ActiveChanged(true)`, idle, `Lock`, `Quit`.

Idle: `org.gnome.Mutter.IdleMonitor` `AddIdleWatch` on GNOME; `ext-idle-notify-v1` elsewhere; otherwise time since the last request that shows user activity. A missing source is logged once and does not stop the others. A changed setting applies at once.

## 6. Unlock window

`RequestUnlock` starts `voult-app --unlock` (path: `VOULT_APP`, else next to `voultd`), a new process with a new window each time (plan 11.2), and waits for `Unlocked` or for that process to exit. One at a time: further requests wait for the same window. `BrowserRequest` and `JoinRequest` start `voult-app --prompt` the same way when no app is connected. With an app connected they are asked in its window: it answers `PromptSeen` once the question is on screen in a focused window. Without that within one second (behind another window, another workspace), the daemon raises a notification, whose click starts `--prompt` with the activation token; answering the prompt withdraws it. `PromptSeen` is not user activity.

The unlock and join notifications name the selected vault; logs never do.

The daemon starts `voult-tray` (`VOULT_TRAY`, else next to `voultd`) once its socket is open. The tray ends when the daemon does.

## 7. Browsers

Approval is for the computer: one is good for every vault, and an approved browser only ever reaches the open one. Only an approved browser is told the vault list and the selection; `SwitchVault` then selects a vault and waits for its unlock as `RequestUnlock` does.

`Connect { secret }`: the daemon looks up `SHA-256("voult/1/browser" ‖ secret)`. Unknown: raise `BrowserRequest`, answer `NeedsApproval`, and after approval send `BrowserApproved`. One prompt at a time, at most three refusals in 10 minutes. The secret must be at least 32 characters.

The prompt shows what the daemon can check itself beside what is only claimed. The name comes from the extension and is presented as a claim. The program is read from the peer: the parent of `voult-browser-host` (the daemon's own sibling), else the peer's own executable. It does not prove who is asking. Residual risk: a program of the same user can start the real browser with its own profile and extension, or control or inject into it, and the path then truthfully says it is that browser. Approval therefore rests on the user having just set up the extension, which the prompt says.
Approving needs the selected vault to be unlocked, refusing does not. `OpenApp` needs no approval and works without a vault: it is the button of "Set up Voult first" and "This computer was removed", and only shows a window. Every other browser request checks approval again, so removing a browser takes effect at once.

`SameSite { origin, page }` says whether the two are one origin or share a registrable domain (the rules of `matching.rs`), so that a login typed on one host can be offered on another. It needs approval, reads no items and works while locked. `Generate` may name the only symbols a site takes (at most 128 characters; only ASCII punctuation counts). `CheckLogin` with an empty user name (a sign-up in steps, a change of password) offers nothing if a login at the origin has that password, else `Update` if exactly one login there has a password, else `Save`.

### Site icons

Asking a site or an icon service for an icon tells it which logins the user has, so no part of Voult does. The extension reads Chrome's own icon store and offers what it finds: `MissingIcons` names the sites of saved logins without an icon (at most 1,000), `SaveIcons` takes up to 100 icons. The daemon keeps those that pass `voult_core::icon`, are for a site of a login not in the trash, and have none yet. An icon is never replaced: browsers on two computers may hold different ones, which would overwrite each other for ever. `List` and `Login` name only the origin (`icon`); the images are fetched with `Icons`, so that a list read again after each change stays small. None of these requests counts as user activity.

## 8. Clipboard

Plan 11.5. `Copied { text }` keeps only a SHA-256 of the text. After the configured time, and on lock, the daemon reads the clipboard and replaces it with empty text if the hash still matches. A newer `Copied` replaces the timer. On GNOME this goes through the X11 clipboard (`x11rb`, `DISPLAY`), which mutter keeps in step with Wayland's; where the compositor offers `ext_data_control_manager_v1`, that is used first. If neither exists, log it once. The offer must not contain the secret, and must stay up long enough for the compositor's clipboard keeper to pick up the empty text.

## 9. Export and reading it back

`"VOULTEXP" ‖ 0x01 ‖ vault id (32) ‖ u16 LE n ‖ sealed key (n bytes) ‖ body`. A random 32-byte key is sealed to the current recovery key with `hpke_seal(recovery.kem, "voult/1/export-key", aad = the first 41 bytes)`. `body` = `seal(key, aad = everything before it, JSON)`, where the JSON is `{items: [{kind, title, username, password, urls, sso, notes, folder, created_ms, modified_ms}], folders: [[id, name]]}`: current values of items not in the trash. A password with two versions at once is two items, the second ending in `(recovered copy)`. A computer that is not a member exports `Vault::salvage` of its marks, trashed items in a folder `Trash (recovered)`. A file our import would refuse for its size is not written. `.voult` needs a current recovery key (`Code::RecoveryFile` otherwise; CSV still works). The recovery file that was current at export time opens it; replacing the file later does not. The format is written and read in `voult-core/src/import/voult.rs`.

CSV export uses Chrome's columns (`name,url,username,password,note`), several addresses as lines in one field, then `type` (`login` or `note`) and `folder` (its name). Chrome reads columns by name and ignores ones it does not know (`csv_password_sequence.cc`). Sign-in methods are not in the CSV; the app says so. Values are never altered, so a field starting with `=`, `+`, `-` or `@` may be read as a formula by a spreadsheet; the app's warning says so.

Both kinds need the master password and create the file with mode 0600. An existing file is refused (`Code::Exists`) unless the request says the user confirmed replacing it (`overwrite`); then a temporary file beside it takes its place by rename, so a failure leaves the old one whole.

Both are import sources, for this vault or any other. `PreviewImport` of a `.voult` file answers `NeedsRecoveryFile` until the request carries that file's bytes; the errors tell a file that is not a recovery file, one that does not open this export, and a damaged export apart (a damaged vault id or sealed key looks like the wrong file). A file with exactly the seven CSV columns above is read as Voult's. Both go through the rules of every other source: new item ids, folders matched by name or created, the same size limits, web addresses reduced to origins. Other addresses are kept as they were saved (in another product's file they move to the notes), except those that would run code or read a file. Items alike within one of these files are all imported; only those already in the vault count as duplicates. Not carried over: site icons (the browser gives them again), creation and change times, history, the trash and folders without items.

## 10. Taking back control and the recovery file

- `TakeBackControl.history` names removed computers whose saved data counts again; this computer's old identity is always included. It is refused for a file off the root line, which can only remove. `TakeBackChoices` lists both kinds of computer; on a removed one it needs the password.
- Undone: the `Reset` that was the base no longer is and the new base does not follow it, or this computer was a member and is now neither a member nor in `removed`. `Status.take_back_undone` stays, also while locked or removed, until `DismissTakeBackUndone` or a new take back.
- `Notice::RecoveryFileReplaced { device_name, at_ms }` when the current key changes to one that another computer's rotation named.
- A restore with an older file that can only remove is refused when the file is chosen.

## 11. Syncing and joining

`src/sync.rs` runs on the Tokio runtime: the local network carrier, the mailbox loop, sign-ins and both join carriers. Each engine has its own, with its own endpoint and mailbox loop, so a locked vault that is not selected keeps syncing. The engine tells it what may run (`Peers`, and `Wanted`: unlocked, the **Sync on local networks** setting, the connected mailbox, stopped) and sends it commands; it reports back with jobs on the engine thread, which also serves `voult_sync::Log`. Every decision about the vault is the engine's (`engine/{link,join,sync}.rs`).

- The mailbox connection (`secret/mailbox`: provider and refresh token or folder) stays in memory while locked. Made before a vault exists (joining, restoring), it is sealed when the vault is written.
- A removed computer stops everything and drops the connection in memory at once. The sealed copy is deleted at once, also while locked: deleting it needs no key. `StartOver` and `RemoveVaultHere` delete the vault's directory.
- Restoring or joining a vault that is here already is refused (`VaultExists`, `AlreadyHere`), and a join does not ask the vaults in the account that it has (by their tags).
- Joining: the new computer writes nothing before `FinishJoin` has checked the password against the record in the received log; `Store::create` then puts the whole vault in place with one rename. The inviting computer stores `Add` before anything is sent, and over the mailbox uploads the log before `Welcome`.
- A request the inviter does not take on loses its carrier: at once when unlocked, at the unlock otherwise. A carrier that is cut (mailbox disconnected, **Add on this network** ended) withdraws its question. Mailbox writes and the reading of packs during a join are tried four times.
- After **Allow** the transfer goes on through a lock: the frames are public or sealed, so no key is kept for it. Before `Welcome` over the mailbox, rounds are repeated until one leaves nothing out (up to 5 minutes).
- `CancelJoin` closes the carrier, so the other computer drops its question at once.
- Restore from the mailbox: `Vault::recover`, or `take_back_control` keeping only this computer when the file is retired but may still reset.
- Debug builds only: `ConnectMailbox { folder }` followed by `MailboxCode { path }`; `VOULT_LAN=off`; `VOULT_CLOUD_URL` points both providers at `scripts/test-sync/fake_cloud.py`.

## 12. Agents and who may connect

An agent (Claude Code, Codex) can ask for a sign-in, ask how far it is, and lock. The rule: **Voult never puts a password into a page that a program controls.** It signs in in a browser window of its own, and the agent's tab is signed in by the shared cookies. Why, and what was rejected: `plans/agent-access.md`.

**The two sockets** (`server.rs`, `Door`). A role is accepted only at its own socket.

- `daemon.sock` (app, tray, browser host) checks the uid and, in an installed Voult, the group. The package installs `voultd`, `voult-app`, `voult-tray` and `voult-browser-host` set-group-id with the group `voult`, which has no members, so the kernel vouches for them in `SO_PEERCRED`. Required if the `voult-app` beside the daemon belongs to root and has the bit; a build in `target/` checks the uid only, and logs that. A daemon in `/usr` whose app has lost the bit (the moment between unpacking and `postinst`) does not start. The clients hold the group only while they connect (`voult_proto::client::{put_group_away, dial}`), and check the daemon the same way before they send anything. Otherwise whatever a library starts would have it too: a D-Bus address may be `unixexec:path=...`, and other programs can supply one. The browser role also needs a known browser that root installed as the parent of the host (`is_browser`), which keeps out a plain script, not one that makes the real browser do it. Installed programs ignore `VOULT_APP`, `VOULT_TRAY` and `VOULT_DAEMON`.
- `agent.sock` (the program `voult`) takes every program of the user: `voult-proto/src/agent.rs`, with its own decoder, frames up to 8 KiB, at most 8 connections, each closed after 70 idle seconds. Agents get no events and never count as user activity. Off by default (`Settings.agents`); then every request is `Forbidden`.
- The daemon binds both sockets, which records its group for the clients, and then gives the group up: the kernel lets no process look into another one with a group it does not have, and the daemon has to look at the browser behind a request.
- The desktop portal cannot look into the app for the same reason and would refuse it the file chooser and the text size. The app therefore reaches the session bus through a second process of its own without the group (`apps/desktop/src/bus.rs`).

**One sign-in** (`hub/agents.rs`; one at a time per computer):

1. `SignIn { url, reason, name }`: `https`, no user name in it, and not a site on this computer (loopback, `.localhost`, `.test`): the agent could be what answers there. Without an approved, uncontrolled browser it ends at once (`NoBrowser`, `Controlled`). Else the prompt window asks, for two minutes at most. It shows the site, the program (read from the peer, passing over shells) and, as claims, the reason and the name.
2. Logins are looked up once the vault is open: those with a password saved for exactly this origin. The user picks one; `AnswerSignIn` accepts only a login that was offered.
3. The chosen browser's newest connection gets `SignInWaiting` and fetches the task, once. `SignInStep` gives it the user name, and once the password, only for this task, this connection and an origin that matches the login exactly.
4. `SignInReport` says how it goes. Two minutes without news end it; after `PersonNeeded`, five and a half.

A lock, a vault switch, the browser's connection closing and switching agents off end it. The agent's connection closing does not: a call ends after 50 seconds, and the user may still be reading.

**What the agent learns.** Declined, nothing saved, window closed, too late and refused by the site are one answer, `NotSignedIn`, byte for byte. Nor is it told of a yes: it hears `Asking` until the sign-in ends or needs the person. The state is told for 10 minutes, without the site. After a question that ended without a yes, whatever ended it, that site is refused for 60 seconds without a window, and after three in 10 minutes every site is; the answer is the same. (How long an answer takes can still differ.) An agent can lock an open vault three times in 10 minutes. While it is asked about, no browser can ask for approval, as a click could hit the wrong question; while a browser or a computer is asked about, an agent can neither ask nor lock.

**The list** of the last 100 sign-ins names sites, so it is sealed (`secret/agent-log`) and stays on this computer. Nothing is noted for one that ends while the vault is locked.

**A browser that is controlled as a whole** (`controlled.rs`): with a `remote-debugging-` option, or listening on a TCP port, a program can work inside our own extension. It gets its state, unlock, switch and lock, nothing else. Looked up at every request; what cannot be read counts as controlled. Debug builds take `VOULT_ALLOW_CONTROLLED_BROWSER=1`, for tests that steer Chrome. Single controlled tabs are the extension's to notice (its README).

What this does not stop is in the README, "Coding agents".
