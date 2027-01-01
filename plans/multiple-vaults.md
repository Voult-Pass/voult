# Several vaults on one computer

Status: built (section 13 says what differs and what is still open). Decisions were settled with the user on 2026-12-29.

Base: a new branch `feat/multiple-vaults` on top of `feat/desktop-ui-stormglass` (PR 21). The daemon, protocol, tray and extension are identical on both branches today; only `apps/desktop` and `packaging/linux` differ. Line numbers below are for `f4bda30`, and for app files `5cb567f` (marked SG).

---

## 1. What we are building

Today one computer holds one vault, sorted into folders. After this, a computer can hold several separate vaults, for example Personal, Work and Family.

- **One vault is open at a time.** Switching from A to B locks A, then asks for B's password.
- One vault is *selected* for the whole computer. App, tray and browser extension all follow it.
- Each vault has its own master password, recovery file, computers, folders, trash, Drive or Dropbox connection, and log.
- A vault can be added by creating it, from another computer, or from a recovery file.

### 1.1 Acceptance walkthroughs

1. **Add.** With Personal open, choose the vault name at the foot of the sidebar, then **Add a vault…**. Personal locks. Create Work, save its recovery file. Work is open.
2. **Switch.** Press `Ctrl+1`. Work locks, "Unlock Personal" appears with the cursor in the password field. Type, Enter: Personal is open. Two steps, no mouse.
3. **Restart.** The lock screen names the vault used last and lists the others.
4. **Browser.** With Personal selected, a site saved only in Work offers nothing. Choose Work in the popup: the unlock window for Work opens, and after the password the login is offered.
5. **Second computer.** A computer that has Personal also joins Work, through the same Drive account.

### 1.2 Not in this plan

Moving or copying items between vaults (postponed by the user on 2026-12-29; until then, export and import), a combined list or search across vaults, several vaults open at once, per-person permissions, reordering or colouring vaults, reusing one vault's cloud sign-in for another. None is made harder by this design.

---

## 2. Decisions

| # | Decision | Reason |
|---|---|---|
| V1 | One open vault at a time; switching locks the one before | User decision. Also the smallest exposure: one set of keys in memory |
| V2 | One selection for the whole computer, held by the daemon and kept across restarts | User decision that the browser follows the selected vault. A selection per client would need two open vaults |
| V3 | Vault names are stored readable on this computer | User decision. All vaults are locked when you choose one, so an encrypted name could not be shown. **Exception to a trust boundary**, see section 7 |
| V4 | The existing `vault.db` is moved to its new place on the first start | User decision, and an exception to the no-migration rule. Removed before the public release (M5) |
| V5 | One engine per vault, with a small coordinator ("hub") in front | Section 3 |
| V6 | Locked vaults keep syncing, selected or not | Rule D11 of the main plan. Without it, a vault you rarely select would never receive changes while its other computer is on |
| V7 | Approved browsers and the settings (lock timer, clipboard, local network) belong to the computer, not to a vault | They describe the computer. Approving Chrome once per vault adds clicks and no safety: an approved browser only ever reaches the open vault |
| V8 | At most 8 vaults per computer | Each holds its log and a network endpoint in memory. It also bounds the join requests a new computer writes (section 6) and fits `Ctrl+1` to `Ctrl+8` |
| V9 | Lock, idle, sleep, screen lock and Quit act on every vault | Only one can be open, but this holds even if a switch is under way |
| V10 | Core formats do not change | Frames, packs and recovery files already carry the vault id. `voult-core` only gets a new recovery file name |

### 2.1 Alternatives rejected

| Option | Why not |
|---|---|
| All vaults with the same password open together | Proposed; the user chose one at a time |
| Folders with their own password | Still one log, one member list and one recovery file, so no real separation. Would change core formats |
| One daemon per vault | Several sockets, trays, idle timers and browser hosts, and nothing left to guarantee V1 |
| One engine that swaps its data directory | Smallest change, but only the selected vault would sync (breaks V6) |
| One engine holding a list of vaults | `Engine` uses `self.disk` and `self.net` throughout about 5,400 lines. Every method would need a vault argument, and one mistake mixes two vaults |
| Trying the typed password on every vault | Each wrong try costs one 256 MiB Argon2id run per vault, and which vault opens would depend on the password |
| Encrypted names, "Vault 1" with a colour while locked | Offered; the user chose names |
| A vault id in every message envelope | Not needed with one open vault: anything for another vault meets a locked one. `Unlock` alone names its vault (section 5) |

---

## 3. Daemon

```
app, tray, browser host
        |
   server.rs            (as today)
        |
     hub.rs             selected vault, browser approval, settings, vault list
   /    |    \
engine engine engine    one per vault: today's Engine, own thread
  |      |      |
 sync   sync   sync     one runtime per engine: own endpoint, own mailbox loop
```

### 3.1 The engine stays what it is

`Engine` already treats "no vault" as a normal state: `disk: Option<Disk>` (`engine/mod.rs:354`). Create, join and restore all run in that state. An engine with no vault is therefore exactly what "Add a vault" needs. This plan calls it the **draft** engine. Once its vault is written, it is that vault's engine.

Changes inside `crates/voultd/src/engine/`:

- **Where it writes.** `dir` (`mod.rs:352`) becomes the data root. The vault directory is `vaults/<vault id in hex>`, known when `commit_setup` (`recovery.rs:171`) or `finish_join` (`join.rs:346`) calls `Store::create`. `Store` itself needs no change for this: it already creates and syncs missing parents.
- **What it reports.** `events` and `effects` become one ordered channel, `mpsc<Report>`:
  ```rust
  enum Report {
      Event(Event),
      Effect(Effect),
      /// The vault now here and its name; sent on create, join, unlock and rename.
      Here { vault: VaultId, name: String },
      /// Its files were deleted.
      Gone,
  }
  ```
  One channel, because the hub must see `Here` before the `Unlocked` that follows it.
- **Settings** come from a `watch::Receiver<Settings>` owned by the hub; `Engine::settings` (`mod.rs:538`) reads it. `set_settings` moves to the hub.
- **Browser approval** moves out: `Client`, `Prompt`, `approved`, `is_approved`, `connect`, `answer_browser`, `browser_list`, `refusals`, `programs`, `unlocking` and the prompt timer go to `hub/browsers.rs`. Everything about logins stays in `engine/browser.rs`.
- **New reason** `LockReason::Switched`, shown as `LockedBy::Switched`: "Locked when you switched to another vault."
- `remove_vault` (`remove.rs:79`) also removes the empty directory and syncs its parent.

### 3.2 The hub

New `crates/voultd/src/hub/{mod,browsers,switch}.rs`. It runs on its own thread with a current-thread Tokio runtime, like the engine, because it writes to SQLite. It has the same `Handle` as the engine today, so `server.rs`, `signals.rs` and `fake_engine.rs` keep talking to one thing. It holds no keys. Passwords and secrets pass through it as `Text`, which is wiped on drop, as they pass through `server.rs` now.

State: the slots (engine handle, vault id, name, last known `VaultState`), `selected: Slot`, `previous: Option<VaultId>`, the draft if there is one, the open `computer.db`, browser connections, and `switching: Option<Switch>`.

**Routing**

| Command | Goes to |
|---|---|
| `Status` | Selected engine; the hub adds `vaults`, `selected`, `browser` and the name |
| `SelectVault`, `Settings`, `SetSettings`, `Browsers`, `AnswerBrowser`, `RemoveBrowser` | The hub. All but `SelectVault` need the selected vault to be open; refusing a browser does not |
| Every other app request | Selected engine |
| Browser `Connect`, `State`, `RequestUnlock`, `SwitchVault`, `OpenApp` | The hub |
| Every other browser request | The hub checks approval, then the selected engine |
| `Lock` from signals, the app or the browser | Every engine. `done` is answered when **all** have confirmed, so the sleep inhibitor stays correct |
| `Closed(conn)` | Every engine and the hub |

Before each command the hub first takes all waiting reports, bounded like `MAX_REPORTS_FIRST` in the engine. An engine sends `Here` before it answers `CommitSetup`, so the client's next request already finds the new vault.

**Events.** Only the selected engine's events reach clients. From the others the hub uses `Here`, `Gone`, and the parts of `SyncStatus` and `Locked` that change their entry in the list. If an entry changes, clients get `Event::VaultsChanged`. Of their effects, `IdleLimit`, `OpenWindow`, `JoinWaiting` and `JoinGone` are dropped.

**Starting.** All vault directories are opened in parallel, because each reads and verifies its log. One that cannot be opened does not stop the daemon, as it does today (`main.rs:111`): it gets the state `Damaged`, and the others work.

### 3.3 Switching

`SelectVault { vault }`, in `hub/switch.rs`:

1. Already selected: answer `Done`.
2. Unknown id: `Code::NotFound`.
3. Send `Lock { reason: Switched }` to the engine being left and wait for `done`. Until then other commands wait in order; only `Lock` and `Quit` pass.
4. If the draft is being left, drop its engine. That ends a setup, a join and an unfinished sign-in, and leaves nothing on disk.
5. Set `selected`, store it, send `Event::VaultSelected`. Clients read `Status` again.

The invariant: **an `Unlock` reaches an engine only if it is selected, and it becomes selected only after the one before has confirmed its lock.** A debug assertion counts open vaults after every report.

An `Unlock` still running Argon2id when a switch comes is not a special case: an engine handles one command at a time, so its lock follows its unlock, and step 3 waits for both.

`SelectVault { vault: None }` selects the draft, creating it if needed, up to V8 (`Code::Invalid`, "This computer can hold 8 vaults."). The hub remembers the vault before. If the connection that asked for the draft closes while no vault was written and no join is running, the vault before is selected again, still locked. The draft is never stored as the selection.

After a vault is removed, the hub selects the one before, else the first, else a new draft. With no vault left, `computer.db` is deleted too, so that removing the last vault still leaves no trace.

---

## 4. Storage

| Path | Content |
|---|---|
| `<data>/computer.db` | New: what belongs to this computer |
| `<data>/vaults/<vault id>/vault.db` | One vault: today's file without `browsers` and `state/settings` |

`computer.db`, in new `crates/voult-store/src/computer.rs`, has the same modes, WAL and `synchronous=FULL` as `vault.db`:

```sql
CREATE TABLE vaults (
    id BLOB NOT NULL PRIMARY KEY,
    name TEXT NOT NULL,          -- V3: readable, this computer only
    added_ms INTEGER NOT NULL    -- the order of the list
);
CREATE TABLE local (key TEXT NOT NULL PRIMARY KEY, value BLOB NOT NULL); -- settings, selected
CREATE TABLE browsers (...);     -- moved from vault.db unchanged
```

- **The directories are the truth, `computer.db` is a list of labels.** At start a directory with a `vault.db` but no row gets the name "Vault" until its next unlock; a row without a directory is deleted; a directory without a `vault.db` is an interrupted creation or removal and is deleted.
- It is created together with the first vault, never before, so the rule "nothing on disk until the recovery file is saved" holds.
- If it cannot be read, it is set aside, an error is logged, and a new one is made. The cost is new browser approvals, default settings and names until the next unlock. No vault is affected.
- The name is written on `Here`. A rename made on another computer therefore appears after the next unlock.

### 4.1 Adopting the existing vault (temporary)

*2026-12-31: deleted. `voult-store/src/adopt.rs` and its call in the hub are gone: the post-quantum formats start fresh (`plans/post-quantum.md` 2.4), so there is no old vault to adopt.*

`voult_store::adopt`, run by the hub at start while `daemon.lock` is held, if `<data>/vault.db` exists:

1. Open it and read its vault id. Copy its browsers and settings to `computer.db`. Repeating this does no harm.
2. Close it, which moves the write-ahead log into the file. If a non-empty `-wal` file is left, stop and log an error; the vault stays where it is.
3. Create `vaults/<id>/`, rename `vault.db` into it, sync both directories. If the target already exists, change nothing and log an error.

A crash at any point leaves the file in exactly one of the two places. An older `voultd` started afterwards finds no vault and offers setup, but deletes nothing.

---

## 5. Messages (`crates/voult-proto`)

Changed in place; `PROTOCOL` stays 1, since nothing has been released.

```rust
// app.rs, Request
SelectVault { vault: Option<VaultId> },              // None: add a vault
Unlock { vault: VaultId, password: Text },           // was: password only

// app.rs, Status: added. `state`, `vault_id`, … describe the selected vault.
vaults: Vec<VaultEntry>,                             // in the order of the list
// `vault_name` is now also set while locked.

pub struct VaultEntry {
    pub id: VaultId,
    pub name: String,
    pub added_ms: u64,
    pub state: VaultState,
    /// Something needs the user: signed out of the mailbox, removed, damaged.
    pub attention: bool,
}
// VaultState gets `Damaged`; LockedBy gets `Switched`; JoinPrompt gets `vault_name`;
// JoinFailure gets `AlreadyHere`.

// lib.rs, Event
VaultSelected,      // to every client
VaultsChanged,      // to apps

// browser.rs
Request::SwitchVault { vault: VaultId },             // opens the unlock window; answers like RequestUnlock
Reply::State { .., vaults: Vec<VaultName>, selected: Option<VaultId> }  // both empty until approved
pub struct VaultName { pub id: VaultId, pub name: String }
```

`Unlock` names its vault so that a password typed for one is never tried on another, if the popup switched in between. A mismatch is `Code::NotFound`.

`voult-cli` gets `vaults` and `select ID`; `create`, `restore-vault` and `join start` take `--new` to add one; `unlock` uses the selected vault.

---

## 6. Sync and joining

**Sync** needs no new rules. Each engine has its own runtime. Mailbox file names start with the vault's tag and others are skipped (`mailbox/plan.rs:120`), so vaults can share one Drive account. On the local network each vault has its own `net` key and endpoint; two of our endpoints on one machine already work (sync DESIGN 3).

As today, a vault syncs only after its first unlock since the daemon started. The app does not hide this: a vault not opened since then says "Syncs after you unlock it".

**Joining when the other computer has several vaults.** A new computer writes one request for every vault it finds in the account (`mailbox/join.rs:185`).

- Only the open vault answers, which on the other computer is the selected one. Requests to locked vaults already wait for an unlock for up to 10 minutes. So the user chooses the vault by opening it there.
- The new computer says so before it starts: "On your other computer, open the vault you want to add."
- The prompt on the other computer names the vault: "Add **Laptop** to **Work**?" Refusing a wrong one ends the session, as today.
- A request to a vault that is not selected raises no notification, or one join would raise several.
- `mailbox::join::start` gets the tags of the vaults already here and leaves them out. `MAX_VAULTS` goes from 3 to 8 (V8), counted after that. If nothing remains, the answer is `NoVaultFound`.
- **Add on this network** works for the open vault and ends with its lock, as today.
- If the vault that arrives is already here, `joining_welcomed` ends with `JoinFailure::AlreadyHere` before asking for a password. The hub gives the draft the ids at `StartJoin`. `Store::create` refusing an existing file stays as the last guard. Creating the same id through restore is refused as `Code::VaultExists`: "This vault is already on this computer."

---

## 7. Trust boundaries

**One boundary changes.** `AGENTS.md` says nothing readable about the vault goes to disk. New wording:

> Nothing readable from inside a vault goes to disk: no titles, addresses, folder or computer names. The one exception is the vault's name, in `computer.db` on this computer, so that the lock screen can say which vault it opens. It never goes to the mailbox readable and is never logged.

Setup and rename say it: "This name can be seen on this computer while the vault is locked."

**What must stay true**

- Only `voultd` holds keys. Locking still drops everything that 5.3 of the main plan lists. At most one vault is open.
- The browser role gets vault names, the selection and `SwitchVault`, and nothing else new. It gets no `SelectVault { None }`, no states of other vaults.
- Frames, items and keys never pass from one vault to another.
- An unapproved browser learns neither how many vaults there are nor their names.

**New attack surface**

| Risk | Answer |
|---|---|
| A disk copy shows the vault names | Accepted (V3), and written into the threat model |
| A compromised extension switches vaults again and again | It locks the open vault and shows an unlock window. It can already do both with `Lock` and `RequestUnlock`. It never sees or types a password |
| The user types A's password into B's lock screen | The lock screen names the vault, `Unlock` carries its id, and the password field is new for each vault. The password stays in the daemon either way |
| A program of the same user swaps the names in `computer.db` | It could make the user type a password for the other vault, into our own daemon. Nothing is gained by it |
| A login captured while Personal was open is saved into Work | The save card names the vault it would save to |

---

## 8. App (`apps/desktop`, on Stormglass)

**Switcher** (new `apps/desktop/src/vaults.rs`; used by the sidebar, the lock screen and the small unlock window). At the foot of the sidebar, with Settings as an icon button to its right (`items/sidebar.rs` SG; moved from the top on 2026-12-29 at the user's request): the vault's name with a chevron, height of a normal row. The menu opens upwards. It opens a menu:

```
  Personal          Ctrl+1   ✓
  Work              Ctrl+2   •      • = needs attention
  Family            Ctrl+3
  ─────────────────
  Add a vault…
```

- `Ctrl+1` to `Ctrl+8` (`ui/keys.rs`) work in the shell and on the lock screen, not inside dialogs.
- It is shown with one vault too: that is where a second one is added.
- Two vaults with the same name also show when each was added.
- With typed text that is not saved, switching asks "Discard your changes?" first, reusing the dialog in `shell.rs`. Its title and button take what happens next: close or switch.
- For screen readers the button is "Vault: Personal", the menu entries say their position and what needs attention.

**Lock screen** (`unlock.rs` SG). "Unlock Work" instead of "Unlock Voult", with the switcher under the title when there are several vaults. Focus goes to the password field after every switch. "Forgot password?" and "Remove from this computer" name the vault. A recovery file of another vault here is recognised: "This recovery file is for Personal." with a button to switch.

**Views follow the vault, not only the state.** `MainWindow::sync` keeps its content while the state is the same (`shell.rs:142` SG). Going from locked A to locked B would keep A's form, with whatever was typed. It must compare `(vault_id, state)`. In `daemon.rs` (SG) a switch first clears the session as `lock` does (`:171`, `:228`), then sends `SelectVault`, so that no title of A is drawn once B is named.

**Setup** (`setup/`). With other vaults present it gets **Back** to the vault before, and its first page reads "Add a vault". The choice explains itself: "Personal is locked while you do this." The name starts empty, instead of "Personal". The password step says "Each vault has its own master password." The join page has the sentence from section 6.

**Settings.** Two groups in the category list, with small headings: **This computer** (Locking, Startup, Browsers) and the vault's name (Password, Sync, Devices, Vault).

**A damaged vault** says: "This vault cannot be read. Another computer or your recovery file may still have it." with **Remove from this computer**, which asks for confirmation as today. The hub deletes the directory, since no engine has it open.

**Recovery file names.** `voult-recovery-kit.pdf` becomes `voult-recovery-<name>.pdf`: with the same name for every vault, the second file would replace the first in the same folder. Path separators, control characters and leading dots are replaced.

---

## 9. Extension and tray

**Popup.** The vault's name is a button in the header, with a menu like the app's. The locked screen says "Work is locked" and has the same menu. Choosing another vault sends `switch_vault`. For `no_vault` the text becomes "Finish setting up in the Voult app", which is true for the first vault and for another.

**Service worker** (`sw.ts`). On `vault_selected` it does what it does on `locked`, then reads the state. Suggestions and cards leave every page, the folder filter is cleared, and `tried` is emptied. A captured login waits, as today, and is offered to the vault opened next.

**Save card.** A line "Vault: Work" above the folder. There is no choice there, because only the open vault can be written to.

Browser storage gets nothing new.

**Tray.** Its state and sync line are those of the selected vault, and it shows no names, since desktop shells and extensions can read tray menus. If any other vault needs attention, the icon shows it as today, and the line reads "Another vault needs attention". `Lock`, `Unlock…` and `Quit` stay.

---

## 10. Files

**New**

| File | What |
|---|---|
| `crates/voultd/src/hub/{mod,browsers,switch}.rs`, `hub/tests.rs` | Section 3 |
| `crates/voult-store/src/{computer,adopt}.rs`, `tests/computer.rs` | Section 4 |
| `apps/desktop/src/vaults.rs` | Switcher |
| `apps/extension/src/popup/components/VaultMenu.tsx` | Popup menu |
| `scripts/test-daemon/vaults.py`, `scripts/test-desktop/test_vaults.py` | End-to-end tests |

**Edit**

| File | Change |
|---|---|
| `crates/voultd/src/main.rs` | Start the hub instead of `engine::start` and `sync::run` (`:111`) |
| `crates/voultd/src/engine/{mod,app,browser,join,recovery,remove,link}.rs` | 3.1, section 6 |
| `crates/voultd/src/{server,windows,fake_engine}.rs` | Events for each role, activity list, names in notifications |
| `crates/voult-store/src/{lib,db,browsers}.rs` | `browsers` moves to `computer.db` |
| `crates/voult-proto/src/{app,browser,lib}.rs` | Section 5 |
| `crates/voult-sync/src/mailbox/join.rs` | `skip`, `MAX_VAULTS` |
| `crates/voult-core/src/recovery/mod.rs` | The file name |
| `crates/voult-cli/src/main.rs`, `crates/voult-store/examples/m2_tool.rs` | New commands; new path |
| `apps/desktop/src/{daemon,shell,unlock,small,prompts,removed}.rs`, `shell/view.rs`, `items/sidebar.rs`, `settings/{categories,sections,remove}.rs`, `setup/*`, `ui/keys.rs` | Section 8 |
| `apps/tray/src/tray.rs` | Section 9 |
| `apps/extension/src/{background/{protocol,sw}.ts, lib/messages.ts, content/card.ts, popup/*}` | Section 9 |
| `scripts/test-*/*.py`, `packaging/linux/test-vm.py` | One helper for the path of `vault.db`; `Unlock` with its vault |
| `AGENTS.md`, the DESIGN files of `voultd`, `voult-sync` and the app, `apps/extension/README.md`, `plans/local-first-redesign.md` (D10, sections 12 and 13) | The new rules |

**Do not touch:** `voult-core` crypto, frames, graph, membership, fold; `voult-sync/src/{exchange,lan}`; `voult-browser-host`; `clipboard/`, `signals/`, `harden.rs`, `alloc.rs`.

No new dependencies.

---

## 11. Phases

Each phase leaves everything working. Before running a new build on this computer, copy `~/.local/share/voult` somewhere safe. All development and tests use temporary `HOME`, `XDG_*` and `VOULT_DATA_DIR`.

### M0. Foundations: one vault, new structure

`computer.db`, `vaults/<id>/`, the `Report` channel, the hub with a single slot, browser approval and settings moved out of the engine, adoption. Nothing changes for the user.

- [ ] All existing Rust tests pass; engine tests about approval now run against the hub.
- [ ] `test_two_daemons.py`, `test_mailbox.py`, `disk.py`, `test_host.py` and `test_daemon.py` pass with the new path.
- [ ] A copy of an old data directory opens with its items, browsers and settings. Killing the daemon before and after each step of the adoption leaves a vault that opens.
- [ ] Before the first vault is committed, the data directory is empty or absent.

### M1. Several vaults in the daemon

Draft, switching, `Status.vaults`, damaged vaults, `voult-cli` commands, `Unlock` with its vault.

- [ ] `vaults.py`: create A and B, switch between them, restart. The last one is selected and both are locked.
- [ ] After `SelectVault` answers, no request returns anything from the vault before. Checked with switches sent while an unlock is running, 1,000 times.
- [ ] A memory dump (`memory.py`) after switching from A to B holds no test password and no epoch key of A.
- [ ] With B's `vault.db` overwritten by junk, the daemon starts, A opens, and B is `Damaged` and can be removed.
- [ ] Changes to A from another computer arrive while B is open.
- [ ] A ninth vault is refused. Leaving a draft writes nothing.

### M2. App

Switcher, shortcuts, lock screen, setup as "Add a vault", grouped settings, recovery file names. Show it to the user here, before finishing the details.

- [ ] Walkthroughs 1, 2 and 3 by hand, also with the keyboard alone.
- [ ] Text typed into A's password field is gone after switching to B.
- [ ] Switching with an unsaved edit asks first; "Keep editing" changes nothing.
- [ ] Nothing is cut off at 640x480 and at 200% text size, with 8 vaults and 48-character names.

### M3. Vaults on other computers

`skip`, `AlreadyHere`, the vault's name in the join prompt, texts.

- [ ] Walkthrough 5 through the fake cloud (`test_mailbox.py`) and on the local network (`test_two_daemons.py`).
- [ ] With A and B in one account and B open on the old computer, the new one gets B, with one prompt and no extra notification.
- [ ] Two vaults in one Drive account both reach `Synced`, and each can be restored from its own recovery file.
- [ ] Joining or restoring a vault that is already here is refused and changes nothing.

### M4. Extension and tray

- [ ] Walkthrough 4 in real Chrome (`test_extension.py`).
- [ ] Switching takes open suggestions and save cards off every page.
- [ ] A browser that is not approved gets no vault names and no count.
- [ ] Chrome is approved once and works with both vaults. Removing it stops both.
- [ ] No vault name in the tray menu or tooltip.

### M5. Hardening and documents

- [ ] Full CI commands, all scripts in the table of `AGENTS.md`, and `packaging/linux/test-vm.py` with an upgrade from the package now installed.
- [ ] Logs of the whole test run contain no vault name.
- [ ] Memory of the daemon with 8 locked vaults of 1,000 items each is measured and written into the daemon's DESIGN.
- [ ] `AGENTS.md`, DESIGN files, README and the main plan say what the code does.
- [x] Delete `crates/voult-store/src/adopt.rs`, its call in the hub and its tests. Done 2026-12-31 with the post-quantum formats, which no older vault can be read in.

---

## 12. Assumptions and fallbacks

| Assumption | If it is wrong |
|---|---|
| Up to 8 iroh endpoints and mDNS sockets in one process are fine. Two are known to work | Run the local network only for the open vault and the two opened last. The others sync through the mailbox, or when opened. Decided by the measurement in M5 |
| Several refresh tokens of one Google or Dropbox account stay valid side by side | A vault that loses its sign-in already shows "Sign in again"; the others go on |
| Eight mailbox loops stay within the providers' rate limits: every 60 s for the open vault, every 5 min for the others | `RateLimited` already waits as told. If it happens in practice, raise the pace of locked vaults to 15 min |
| Stormglass is merged as it is now | Only section 8 is affected. M0, M1 and M3 do not depend on it |

---

## 13. What differs from the plan

- **Adoption is in `voult-store`**, since it needs the old tables. If the old vault cannot be moved and there is no other, the daemon does not start: the app would otherwise offer setup over it. An adopted `vault.db` keeps its old `browsers` table and settings, which nothing reads.
- **`VaultEntry.opened`** says whether a vault was unlocked since the daemon started, for "Syncs after you unlock it".
- **A draft belongs to the connections that take part in the setup**, not only to the one that asked for it. A browser cannot switch away from it (`Code::Busy`). A join goes on without its window; if it then fails, the vault before is selected.
- **The engine reports two more things**: `Entry` (its state in the list) and `Ended` (its thread stopped, also by a panic). A vault whose engine stopped is `Damaged` until the next start.
- **The lock screen has no switcher while there is one vault.** A second one is added from the sidebar.

### Still open

- `packaging/linux/test-vm.py` with an upgrade from the installed package, and `kill.py` at its full 1,000 kills (66 were run).
- Memory of the daemon with 8 locked vaults of 1,000 items each, and 8 network endpoints at once (sections 11 M5 and 12).
- Two vaults in one real Drive or Dropbox account. Checked only against `fake_cloud.py`.
- `test_extension.py` `states` and `stuck` on a computer without the Voult package. Both end the browser helper. Here `states` fails, with a blank popup, also on `876dba6`, before this change; the installed package provides a second helper, which may be the whole reason. `stuck` was left out of the last run.
