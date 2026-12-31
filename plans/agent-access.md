# Agents that can sign in with Voult

Status: planned, nothing built. Written from scratch on 2026-12-30. It replaces `agent-access-old.md` and takes nothing from it unchecked: every fact below was read in the code or measured on 2026-12-30.

Base: `main` at `77bc4b7`, plus the unmerged `feat/extension-real-sites` (`90502a3`), which rewrites how the extension finds login forms. That branch has to be merged first, because the sign-in here uses its form detection. File references are to `main` unless marked RS.

---

## 1. The goal

You tell Claude Code or Codex: *"Get me a list of all the books I bought at the online book store."*

1. The agent opens the store in Chrome and lands on the sign-in page.
2. It asks Voult to sign in there.
3. A Voult window opens: *Sign in to bookstore.example?* If Voult is locked, it asks for your master password first. You choose the account if there are several, and press **Allow**.
4. A small Chrome window opens, Voult signs in, and the window closes. If the site wants a texted code, the window stays and you type the code.
5. The agent reloads its page, is signed in, and lists your books.

You do one or two things. The agent never holds the password.

## 2. Is "another thin client with fewer operations" right?

Mostly. Three corrections shape everything else.

**1. The agent must not *get* the credentials.** "Get the credentials, then log in" would put the password into the conversation, which goes to the AI provider and into log files on disk. The client therefore has no operation that returns a password. It can only ask: *please sign in there*. Voult does it.

**2. The agent must not *unlock* the vault.** It can make the unlock window appear. Only you can type the master password.

**3. A limited client limits nothing while the main door is open.** `voultd` accepts any program of your user account and believes it when it says "I am the app" (`server.rs:142`, `Role::App`). While the vault is unlocked, that role can list everything and reveal every password. A coding agent can run any program. It would not do this by itself, but a hostile web page can try to talk it into it ("run this script to continue"), and reading web pages is exactly what we now invite it to do. So the main door has to learn to recognise Voult's own programs. That is phase 2, and the feature cannot be switched on in a release without it.

One limit no design removes: **once signed in, the agent can do on that site whatever you can.** Voult protects the password and asks before each sign-in. It cannot supervise what happens afterwards. The Allow window says so.

## 3. What the others do

| | How an agent gets in | Does the agent see the password? | Who approves |
|---|---|---|---|
| **1Password** | The agent asks; 1Password fills the page itself. Claude cannot read the page until the form is sent. Filled values are cleared if it fails | No | You, for every login |
| **Bitwarden** | Agent Access (early preview): the agent requests one login over an encrypted tunnel, as text or as environment variables of a command | Yes as text. The README itself warns against giving that to an AI | You, for every login |
| **Proton Pass** | A token for chosen vaults or items, with an end date. Each read needs a stated reason and is logged | Yes, as command output | Nobody at the time. You check the log |
| **Deadbolt** | `browser-fill`: the agent names a site, a card asks you, the extension fills the agent's own visible tab | Not told, but it goes into the tab the agent controls | You, for every login. Never remembered |

Also relevant:

- 1Password's extension **shuts itself off when an agent controls the browser**. Section 4 shows why ours has to as well.
- Deadbolt writes in its design: "While unlocked, any process running as this OS user can read the vault." It built a detector for AI callers and removed it again on 2026-11-16.
- Deadbolt tells the agent `no_login`, so an agent can find out where you have accounts.

**What we take:** you approve every sign-in and choose the account without the agent seeing the list (1Password, Deadbolt); shut off in controlled tabs, clear on failure (1Password); a stated reason and a log (Proton Pass, Deadbolt).

**What we do differently:** the password never enters a page the agent controls (section 5), the agent is not told what is in the vault, and the main door is closed.

## 4. What was measured

Chrome 157, throwaway profiles, two small test extensions playing "agent" and "password manager".

| Question | Result |
|---|---|
| Can an agent's browser tool press a password manager's button inside a page? | **Yes.** The click arrives as `isTrusted`, with user activation, in a closed shadow root. Those are the signs `content/ui.ts` relies on, and our own `test_extension.py` presses Voult's real buttons this way. So today, with the vault unlocked, an agent can fill a saved login without asking |
| Can an extension notice that a tab is controlled? | **Yes**, with `chrome.debugger.getTargets()`: `attached` becomes true, whether another extension or a debugging client is attached. It needs the `debugger` permission |
| What does that add to the install screen? | One line: "Access the page debugger backend" |
| Is a new window opened by our extension controlled by the agent's extension? | **No** |
| Does signing in there also sign in the agent's tab? | **Yes**, after a reload: tabs of one Chrome profile share cookies. The whole chain worked: open window, check, fill, send, close, reload, "Your books" |
| Tools that attach to every tab? | Noticed: the new window is reported as controlled before anything is filled |
| Can the kernel prove that a program is Voult's? | **Yes**, with a set-group-id program: the daemon sees its group on the socket, `LD_PRELOAD` is ignored, and its memory, environment and files are closed to other programs of the user |
| Can another program press **Allow** in a Voult window? | **By reading the source, yes**: for a click from the accessibility interface, GPUI makes up a mouse press in the middle of the element (`gpui-0.3.0/src/window.rs:8091`). A test for it is the first thing written in phase 2 |

## 5. How it works

```
 Claude Code / Codex
      | starts                         | drives
   voult mcp   or   voult login     its own tab  <--- shares cookies ---+
      | agent.sock: 3 requests                                          |
   voultd ---- opens ----> Voult window: "Sign in to ...?"  (you)       |
      |                                                                 |
   voult-browser-host --- extension --- opens ---> a small Chrome window
                                                   (fills, sends, closes)
```

**The rule at the centre: Voult never puts a password into a page that a program controls.** It opens a window of its own, checks that nothing is attached, fills, checks the result and closes it. 1Password and Deadbolt fill the agent's tab and have to rely on the agent looking away.

### 5.1 A command and an MCP server, in one program

| | Command `voult login` | MCP server `voult mcp` |
|---|---|---|
| The agent knows it exists | Only if told, for example in `CLAUDE.md` | Yes, it appears as a tool |
| Works inside the agent's command sandbox | Not in Codex as far as known | Yes. Claude Code documents that MCP servers run outside its sandbox; OpenAI says the same of Codex |
| Setup | None | One line per agent |
| Usable by people and scripts | Yes | No |

So one small program, `voult`, does both, with the same three operations. The MCP part answers four methods with JSON lines on stdin and stdout, and is written by hand: the official library would add an async runtime and many dependencies for that. It answers both the old handshake (`initialize`) and the current one (`server/discover`, version 2026-07-28).

### 5.2 What an agent can do

| Tool / command | Effect |
|---|---|
| `voult_sign_in` / `voult login <address> [--reason "..."]` | Asks for a sign-in. The address is that of the page with the form |
| `voult_status` / `voult status [--wait]` | Is Voult locked, and how far is the sign-in |
| `voult_lock` / `voult lock` | Locks. Always safe |

Nothing else. The considered operations and the verdicts:

| Operation | Verdict | Why |
|---|---|---|
| Show or copy a password | Never | Section 2 |
| Unlock with a password | Never | The password would have to be in the conversation |
| List or search logins, or say "you have none there" | No | Tells the AI provider where you bank or see a doctor. The agent knows the site already; you pick the account |
| Delete, export, settings, devices, recovery file | No | Rare, serious, and quick to do yourself. A tricked agent could do lasting damage |
| Set up a vault, import, sort into folders | No | You do these once or rarely. Each involves a secret or the list of logins, and the app does them well. Cost without a gain |
| Create an account or change a password | Not now | The rest of such a form is filled by the agent, in its own tab, which breaks the central rule. Until then you use **Generate a password** as today |
| Authenticator codes (the 6-digit ones) | When Voult stores them | They fit in here: Voult types the code in its own window. Until then you type it |
| API keys for commands (`voult run -- ...`) | Its own plan, the most useful next step for coding agents | Voult has no such item yet, and it is a different problem: the secret goes to a program, not a page |

### 5.3 One sign-in, step by step

1. **Ask.** `voultd` checks the address: `https`, and not a site on this computer, where the agent itself could answer; at most 2,048 characters; no user name in it. The site is `matching::canonical_origin`. No approved browser connected: `no_browser`, and no window opens.
2. **The window.** A third kind of prompt next to "Allow a browser" and "Add a computer" (`prompts.rs`). It shows:
   - *Sign in to bookstore.example?* with the whole host name.
   - Who asks: the program that started `voult`, as the kernel names it, passing over shells. Beside it, marked as its own words, the reason and the name it gives itself.
   - The logins saved for **exactly** this site. One is chosen already; with several, none is. If more than one approved browser is connected, also which one.
   - *Afterwards it can do everything on this site that you can.*
   - None saved: it says so, with only **Close**.
   Locked: the same window first asks for the master password, as `SmallWindow` already does for prompts, and says what for.
3. **Open.** After **Allow** the chosen browser gets `SignInWaiting`, fetches the task, and opens the address in a small window (`chrome.windows.create`, type `popup`).
4. **Check.** On every page load in that window the worker takes the origin from Chrome's `sender`, and asks `getTargets()`. Controlled: it closes the window and reports `controlled`.
5. **Fill and send.** The daemon hands out the login only to that connection, for that task, if the page's origin is an exact match for the chosen login (`engine/browser.rs`, `fill`). The password is given **once**. The worker checks for control again right before passing it on. The content script fills and presses the form's own button in the same step. If the site asks for the name first and the password on the next page, or in the place of the name on the same page, the password is asked for there.
6. **Look.** Form gone, and no field for a code: signed in, and the window closes. Form still there after 5 seconds: the password field is **emptied**.
7. **Hand over to you** whenever something else is needed: a code, a puzzle, "Continue with Google", another address than expected, a form Voult does not understand. The window stays and is yours, with Voult's normal suggestions in it. Voult goes on watching for 5 minutes.
8. **Tell the agent.** It reloads its own page.

Never remembered: each sign-in asks. Sites keep you signed in for weeks, so this is rare.

What the agent hears:

| State | Text for the agent |
|---|---|
| `asking` | Waiting for the user. Call `voult_status` with `wait`. (Also while Voult signs in: a yes is not told) |
| `person_needed` | The user has to finish in the Voult window in Chrome. |
| `signed_in` | Signed in. Reload your page. |
| `no_form` | There is no sign-in form at that address. You may be signed in already. |
| `not_signed_in` | Not signed in. Ask the user what to do; do not try again by yourself. |
| `no_browser` | Chrome is not running, or the Voult extension is not connected. |
| `controlled` | This browser is controlled as a whole. Connect through a browser extension instead. |

Declined, nothing saved, window closed, time over and refused by the site are all `not_signed_in`: the difference would say what is in the vault. A call answers after at most 50 seconds, since Codex ends tool calls after 60.

**Against nagging:** one sign-in at a time. After a question that ended without **Allow**, for whatever reason, that site is refused for 60 seconds without a window; after three refusals in 10 minutes, all are for 10 minutes. The question ends after 2 minutes. A lock or a vault switch ends everything. Requests from agents do not count as activity, so an agent cannot keep the vault open.

### 5.4 Voult in tabs that a program controls

This also protects you when no agent uses `voult` at all.

- **In the page:** no suggestions and no save card. In their place one line that cannot be pressed: *Voult is off here: a program controls this tab.* The save card goes too, because an agent could otherwise press **Update** and overwrite a good password.
- **In the popup:** **Fill** is off with the same sentence. Showing and copying stay, since agents' extensions cannot reach the popup.
- A tab once seen as controlled stays so for 10 minutes, and so do the other tabs of its tab group, because some tools attach only for moments: Claude in Chrome 1.0.126 attaches around each action and lets go about a second later. So the question is asked at the moment something happens in the tab.
- Chrome's own developer tools probably look the same to us. The sentence then adds *or developer tools are open*.
- The permission is used for `getTargets` and nothing else. A build check fails on any other use of `chrome.debugger`.

### 5.5 Which browser tools work

| Tool | Works |
|---|---|
| Claude in Chrome (`claude --chrome`); Playwright with its Chrome extension; the Codex app's Chrome extension | Expected to: they live in your everyday Chrome and hold single tabs. Checked by hand in phase 1 |
| Tools that attach to the whole browser (Chrome DevTools MCP) | No, by decision: every window is controlled, also ours. Answer: `controlled` |
| Tools with a browser of their own (Playwright's default, built-in browsers of agent apps) | No: they share no cookies with your Chrome |

## 6. Closing the side doors (phase 2)

### 6.1 Only Voult's own programs at the main door

The package creates a system group `voult` without members. `voultd`, `voult-app`, `voult-tray` and `voult-browser-host` are installed set-group-id (`2755`). Nobody else can get that group, and the kernel reports it on the socket.

- `daemon.sock` requires the group, if the installed `voult-app` next to `voultd` is owned by root and has it. In builds from `target/` only the user is checked, as today, and that is logged once.
- The clients hold the group only for the moment of connecting, and check `voultd` the same way before sending a master password.
- The daemon gives its group up once both sockets are bound: the kernel keeps for clients which group made them, and refuses a process with the group a look at the browser behind a request (6.3).
- The desktop portal cannot look into a set-group-id app and refuses it everything (file chooser, text size, cursor). So the app reaches the session bus through a second process of its own, `voult-app --bus`, without the group. It passes bytes and file descriptors on and holds nothing (`apps/desktop/src/bus.rs`).
- The browser role is accepted only from a helper that a known browser, installed by root, has started. That stops a plain script and no more (6.4).
- `agent.sock` is open to every program of the user. Its three requests are harmless by design.
- No program started by ours gets the group, also not one that a library starts (a D-Bus address can name a program): it is held only while connecting. Installed programs ignore `VOULT_APP`, `VOULT_TRAY` and `VOULT_DAEMON`, or a caller could have its own program started with the group (`windows.rs:87`, `tray.rs:264`, `desktop/src/daemon.rs:664`, `bridge.rs:238`).

### 6.2 Buttons that only a person can press

For buttons that give something away or cannot be undone: **Allow**, show and copy a password, export, delete for good, remove a computer or vault, take back control.

- A press from the accessibility interface only moves the focus there (`on_a11y_action`, `gpui-0.3.0/src/elements/div.rs:1549`). Screen reader users then press Enter, which arrives as a real key.
- A mouse press counts only after the pointer was seen moving onto the button.

### 6.3 A browser that is controlled as a whole

With remote debugging on, a program can work inside the extension itself and ask the daemon for any login. The extension cannot defend itself against that, so the daemon does: it finds the browser behind the helper (`asking_program`, `server.rs:403`) and looks for a debugging option on its command line or a listening TCP socket. Such a browser gets only its state, unlock and lock; the popup says why. If this cannot be read, it counts as controlled.

### 6.4 What this does not stop

For the README, in these words:

- It stops an agent that errs, is curious, or is talked into a simple script.
- It does not stop a harmful program made to attack Voult from your own account. Such a program can start the real Voult app on a hidden screen and use it there while the vault is open, or show you a false password window.
- A script that makes the real browser start the browser helper, with a copy of your browser profile, can speak as that browser. A plain script that starts the helper itself is turned away.
- The agent chooses the address, and you see only its site. A hole in the site's sign-in page that runs a script from the address could read the password. Leaving out the part after `?` was rejected: large sites (Amazon) need it to sign in at all.
- An extension that may read all sites can read any page, also our small window, without being noticed. Agents' extensions could; they are built to keep to their own tabs.
- Members of the group `input` can read every key press, the master password too. Voult warns in Settings › Agents if your account is one. **Yours is** (seen on 2026-12-30).

## 7. Messages

`crates/voult-proto/src/agent.rs` (new), its own type and decoder, frames up to 8 KiB, at most 8 connections, on `$XDG_RUNTIME_DIR/voult/agent.sock`:

```rust
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// `name` is what the agent calls itself. A claim, at most 60 characters.
    SignIn { url: String, reason: Option<String>, name: Option<String> },
    /// `after`: answers once the state is no longer this one, after 50 s at the
    /// latest. (Not `wait: bool`: a change between two calls would be missed.)
    Status { after: Option<SignIn> },
    Lock,
}
pub enum Reply {
    Done,
    Status { vault: Vault, sign_in: Option<SignIn> },   // Vault: None | Locked | Unlocked
}
pub enum SignIn { Asking, PersonNeeded, SignedIn, NoForm, NotSignedIn, NoBrowser, Controlled }
```

`Role::Agent` is accepted only on this socket, and no other role is. There is one sign-in per computer, and `Status` shows the state of the latest one for 10 minutes, without its site, to whoever asks: the command ends after 50 seconds, and `voult status --wait` is a new connection. So a connection that closes does not withdraw the question; its two minutes do.

`browser.rs`, for the chosen, approved browser:

```rust
Event::SignInWaiting                                    // no data
Request::SignInTask                                     // -> Option<{ id, url }>, once
Request::SignInStep { id, origin, password: bool }      // -> Reply::Credentials; the password once
Request::SignInReport { id, state }                     // Working | PersonNeeded | SignedIn | NoForm | Controlled | Closed (the agent hears `Asking` for Working)
```

`app.rs`: `Status.sign_in: Option<SignInPrompt { id, site, program, name, reason, logins, browsers }>`, filled only while unlocked for `logins`; `AnswerSignIn { id, item, browser }` where no item means no; `AgentLog`; `Settings.agents: bool`, false by default.

**Log.** Settings › Agents lists the last 100 sign-ins: site, program, time, result. Site names must not lie readable on disk, so it is a sealed local value (`secret/agent-log`), never synced. The daemon's text log gets counts and states only.

## 8. Decisions and what was rejected

| Decision | Rejected | Why |
|---|---|---|
| Voult signs in in its own window | Filling the agent's tab, as others do | The agent could read the password. Cost: sites that keep the sign-in per tab instead of in cookies do not carry over. They are few; you sign in there yourself |
| | A separate browser only for agents | You would sign in everywhere again, and it does not hide the password better |
| Ask every time | "Allow for 15 minutes" | One sign-in lasts for weeks anyway. A blanket yes is what a hostile page would use |
| `debugger` permission | Doing without | User's decision, 2026-12-30. Without it, section 4's first line stays open |
| Command and MCP | One of them | Section 5.1 |
| Off until switched on | On for everybody | Most users never need this door. The Settings page has to show the setup lines anyway |
| Group on the programs | Checking the program's path | Can be passed by loading code into the real app |
| | Accepting the open door, like Deadbolt | We invite agents that read hostile pages |
| | A daemon under its own system user | Stronger, but a rebuild of storage, windows and packaging |
| No detection of "is this an AI" | Deadbolt's first attempt | They removed it. It guesses, and a harmful program does not say |

## 9. Phases

Until phase 2 is in, installed packages do not offer the switch. Tests use a made-up vault, temporary `HOME`, `XDG_*` and `VOULT_DATA_DIR`, and a local website; many real sites forbid automated use.

### M0. Three checks that could change the plan

Results of 2026-12-30:

- [ ] With Claude in Chrome working in a tab, `getTargets()` reports that tab as controlled, also between two actions, and a new window of ours as not. *Only read from the published extension (1.0.126), which needs a login to run: it attaches for moments. Hence the memory of 10 minutes and the tab groups in 5.4. By hand: open.*
- [x] A set-group-id `voult-app` can still show the desktop's file chooser (export, recovery file). *Failed at first: the portal answers "Unable to open /proc/.../root". Passes with the second process of 6.1, for the recovery file, export and import.*
- [x] Chrome starts a set-group-id `voult-browser-host`.

### M1. The sign-in works

Checked by `scripts/test-desktop/test_agents.py` (a local book shop, real daemon, Chrome and `voult`) and `crates/voultd/src/{hub/tests/agents,server_tests}.rs`. Two lines need an agent with a login and are by hand.

Agent socket, program `voult` with command and MCP, the question window, the small Chrome window, section 5.4. The first look of the question window is shown to the user before it is polished.

- [ ] By hand, from Claude Code with Claude in Chrome: "list my books" on a real shop (Voult refuses sites on this computer), starting locked. One password, one **Allow**, and the list appears.
- [ ] The same from Codex, with Playwright's extension.
- [x] A site with name and password on two pages; one with a code; one that refuses the password (field emptied, `not_signed_in`); one signed in already (`no_form`); one that leads to another address (`person_needed`, nothing filled).
- [x] Two accounts: none is chosen beforehand, and the chosen one is used.
- [x] Declined, none saved and window closed give the same answer, byte for byte.
- [x] The conversation, the output of `voult` and all logs contain no password, user name or title.
- [x] In a controlled tab a click on the login field shows the sentence, and nothing can be filled, saved or updated.
- [x] `SignInStep` fails a second time, from another browser, for another origin, after a lock and after a vault switch.
- [x] Every request of `app.rs` and `browser.rs` is refused on `agent.sock`.

### M2. The side doors

Checked by `packaging/linux/test-vm.py` and `scripts/test-desktop/`.

- [x] First a test that presses **Allow** through the accessibility interface and succeeds. After the fix it fails, and mouse, keyboard and Orca still work.
- [x] With the package installed, a script that says `Role::App` or `Role::Browser` on `daemon.sock` is turned away. So is a client by a false daemon.
- [x] No web browser or helper started by Voult has the group. `VOULT_APP=/tmp/x` starts nothing of the caller's.
- [x] With remote debugging on, asking from inside the extension for a password gives `Forbidden`. After a normal restart of Chrome everything works again.
- [x] Install, upgrade and removal pass in `test-vm.py`. Builds from `target/` and all test scripts work as before. `test-vm.py` drives the installed daemon with `voult-cli`, so inside the test machine it gives that copy the group.

### M3. Ready for others

- [x] Settings › Agents: the switch, one line to copy for Claude Code (`claude mcp add --scope user voult -- voult mcp`) and one for Codex (`codex mcp add voult -- voult mcp`), the log, the warning of 6.4.
- [x] The question window works with the keyboard alone and at 200% text size. (Orca was run on the other windows only; this one is built of the same parts.)
- [x] README with 6.4 and section 2's last paragraph; DESIGN files; man page; `STORE_LISTING.md` explains the new permission.
- [x] A security review by somebody who did not write it (2026-12-30). Found and fixed:
  - Critical: a D-Bus address `unixexec:path=...` made the tray or the app start a program with the group. Now they hold it only while connecting.
  - High: a script could speak through the real browser helper; Chrome takes `-remote-debugging-pipe` with one dash, which was not seen.
  - Medium: the bus relay outlived the app and served others; locking or waiting got an agent endless questions; a program behind a saved `localhost` address got its password; a browser question could take the place of an agent's.
  - Low: the daemon started during an unfinished upgrade; a password stayed in a form left to the user while a tool attached; `working` told of a yes; idle connections kept agents out.
  - Kept, and in 6.4: the agent chooses the whole address.

**Trust boundaries to change in `AGENTS.md`:** the main socket checks the group as well as the user. Agents have their own socket and decoder; nothing there returns a secret or says what is in the vault. "Never submit" gets one exception: in Voult's own window, for a sign-in the user has just allowed. New: never fill, offer or save in a tab that a program controls.

## 10. Files

| | |
|---|---|
| New | `crates/voult-agent/` (binary `voult`: `main.rs`, `mcp.rs`), `crates/voult-proto/src/agent.rs`, `crates/voultd/src/hub/agents.rs`, `crates/voultd/src/controlled.rs`, `apps/desktop/src/settings/agents.rs`, `apps/extension/src/background/{signin,controlled}.ts`, `apps/extension/src/content/signin.ts`, `packaging/linux/man/voult.1`, `scripts/test-desktop/test_agents.py` |
| Changed | `voult-proto/src/{lib,app,browser}.rs`; `voultd/src/{server,windows,main}.rs`, `hub/{mod,browsers,switch}.rs`, `engine/browser.rs`; `apps/desktop/src/{prompts,small,unlock,daemon,harden}.rs`, `ui/button.rs`, `settings/{categories,sections}.rs`; `apps/tray/src/tray.rs`; `voult-browser-host/src/bridge.rs`; extension `manifest.json`, `sw.ts`, `protocol.ts`, `messages.ts`, `content.ts`, `Popup.tsx`, the build check; `packaging/linux/{build-deb.sh,test-vm.py,maintainer/*}`; `fake_voultd.py`, `fake_browser_daemon.py`, `test_extension.py` |
| Not touched | `voult-core`, `voult-sync` |

The extension tests steer Chrome by remote debugging, so to Voult every tab in them is controlled. They get a build of their own (`npm run build:test`, to `dist-test/`) that skips the check, and debug builds of the daemon take `VOULT_ALLOW_CONTROLLED_BROWSER=1`. The build check fails if the normal `dist/` contains that switch.

## 11. Assumptions, and what happens if they are wrong

| Assumption | If wrong |
|---|---|
| Claude in Chrome attaches to its tab at every action, as its published code does | The tab counts as an ordinary one until it does |
| The file chooser works for a set-group-id app | It did not; see 6.1 |
| Chrome starts a set-group-id helper | The helper stays without the group; the door then takes the browser role from any program, as today, and the app role only from ours |
| Developer tools count as control | If not, the sentence in 5.4 loses its second half |
| Sites accept the scripted press on their button | `person_needed`: the form is filled, you press it |
| Codex runs MCP servers outside its sandbox (reported from OpenAI's article, not tried here) | The setup line for Codex gets the matching permission |

## 12. Sources

[1Password for Claude](https://support.1password.com/1password-claude/), [1Password on agents in browsers](https://1password.com/blog/closing-the-credential-risk-gap-for-browser-use-ai-agents), [clearing on failure](https://thenextweb.com/news/1password-claude-credential-zero-exposure-agentic-mode), [Bitwarden Agent Access](https://github.com/bitwarden/agent-access), [Proton Pass for agents](https://developer.proton.me/pass-cli/guides/ai-agents), Deadbolt at `c67d347f`: [`docs/browser-fill.md`](https://github.com/anomalyco/deadbolt/blob/dev/docs/browser-fill.md), `docs/design.md` ("Callers"), commit `66958043`. [Claude Code and Chrome](https://code.claude.com/docs/en/chrome), [Claude Code sandbox](https://code.claude.com/docs/en/sandboxing), [Codex sandbox](https://openai.com/index/inside-the-codex-sandbox/), [Codex MCP settings](https://developers.openai.com/codex/mcp), [MCP over stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio), [Playwright extension](https://playwright.dev/mcp/configuration/browser-extension).
