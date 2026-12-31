# Voult Chrome extension (MV3)

A thin client of the Voult app (plan section 10). It stores no vault, does no
cryptography and talks to no server: everything is asked of the daemon through
the native host `voult-browser-host`.

```
page script <-> service worker <-> voult-browser-host <-> voultd
popup       <->
```

| Path | What |
|---|---|
| `src/background/protocol.ts` | The wire types, mirroring `crates/voult-proto` |
| `src/background/host.ts` | The native port: ids, timeouts, reconnect |
| `src/background/icons.ts` | Site icons from Chrome's own store |
| `src/background/memory.ts` | What is remembered per tab, in memory only |
| `src/background/controlled.ts` | Which tabs a program controls |
| `src/background/signin.ts` | Signing in for an agent, in Voult's own window |
| `src/background/sw.ts` | The service worker: routing, filling, saving |
| `src/content/fields.ts`, `detect.ts` | Which fields are for signing in, up or changing a password |
| `src/content/oauth.ts`, `highlight.ts` | "Sign in with ..." buttons, and the border around one |
| `src/content/rules.ts` | What the site asks of a new password |
| `src/content/capture.ts` | What was typed, for the save card |
| `src/content/signin.ts` | In the sign-in window: what the page holds, filling it, pressing its button |
| `src/content/` (the rest) | Suggestions and the save card in closed shadow roots |
| `src/popup/` | The React popup |

## Build and load

```sh
npm install && npm run build      # typecheck, bundle to dist/, check content.js and the debugger use
cargo build -p voult-browser-host -p voultd -p voult-app
voult-browser-host --install      # writes app.voult.host.json for installed browsers
```

Then `chrome://extensions`, Developer mode, **Load unpacked**, `apps/extension/dist`.
The `key` in `src/manifest.json` fixes the development id
`bcbfnfgpmicbchfpnaidaefpncbpcjjj`, which the host allows. Its private half was
discarded; nothing is signed with it. Browsers installed as Snap or Flatpak
packages cannot start the host.

The shortcut Ctrl+Shift+L is assigned on installation. For an unpacked build,
set it at `chrome://extensions/shortcuts`.

`npm run build:test` builds the same extension into `dist-test/`, without the
check for controlled tabs. It is only for tests that steer Chrome by remote
debugging, to which every tab is controlled; never install it for use. The
daemon needs `VOULT_ALLOW_CONTROLLED_BROWSER=1` (debug builds) to go with it.
`npm run build` fails if `dist/` has that switch.

## Tests

```sh
npm test                                              # pure parts, node --test
python3 -B ../../scripts/test-desktop/test_extension.py   # real Chrome, private session
python3 -B ../../scripts/test-desktop/test_patterns.py    # the same, on pages that copy real sites' habits
python3 -B ../../scripts/test-desktop/test_host.py        # the host on pipes
```

The second needs `dist/` and `target/debug/{voultd,voult-app,voult-browser-host}`.
It runs the real host and daemon in a private GNOME session, with `voult-app` for
the unlock and approval windows. Only "This computer was removed" and
`popup_vaults` use `fake_browser_daemon.py`: the first takes a second computer,
the second checks the menu without a daemon.

`scripts/test-sites/real_sites.py` checks the extension on some 150 public pages
(`sites.txt`), with invented logins in a throwaway vault. It loads pages and types;
it never submits, signs in or gets round a bot check. It needs the network, and
`truth.json` (what should happen on each page) goes out of date as sites change, so
it is for use by hand and not for CI. To find
the cause of something on a site, look for the general habit behind it and add that
to `test_patterns.py`; there are no rules for single sites.

## How it decides

- **Where logins are suggested.** The fields that belong together are read as one
  form: sign in, first step, sign up or change password. Saved logins show on the
  first two only, not on sign-up, recovery, newsletter, search, card or code
  fields. The words on the main button and heading count most, `autocomplete` is
  believed unless they contradict it.
- **Where the list is.** Under the field's drawn box (its border may belong to a
  parent), above it if there is no room, following it as the page moves.
- **Sign in with X.** A click on a provider's button is remembered and offered for
  saving once the user is back on the site. A page that has the button of a saved
  one shows it by itself, in the corner under the toolbar, where the save card
  shows too. Choosing it draws a border round the button and scrolls to it if it
  is out of sight. We never click it. It stays until it is chosen or closed (then
  not again on that page), the button is gone, or Voult locks. It is also in the
  list under the sign-in fields when the corner does not show it.
- **Saving.** A submitted form is certain; a click, Enter or leaving the page with
  the fields filled in is a guess. A login is held while the site still asks to
  sign in, because it may have been refused, and dropped if the user leaves such a
  form by a link. A guess is also held while the page asks who you are. A
  generated password is a guess from the moment it is filled in. The card stays
  until it is answered or the tab has nothing to save; it survives the page
  replacing its body, client-side navigation, redirects within the site and a
  sign-in window closing.
- **Generated passwords.** `rules.ts` reads `minlength`, `maxlength`, `pattern`,
  `passwordrules` and the rules written near the field, all with size limits. It
  makes up to six sets of options, from all the rules to only the hard ones, and
  tries the next when the page's own `pattern` refuses a password. What the page
  says can never bring one below about 45 bits: nothing is offered then.

## Tabs that a program controls

An agent's browser tool can press a button inside a page with a click that looks
real, and read what is filled in. So the extension asks Chrome which tabs a
program is attached to (`chrome.debugger.getTargets`), and does nothing in them.

- That is what the `debugger` permission is for, and all it is used for. The
  install screen calls it "Access the page debugger backend". The build fails on
  any other use (`scripts/check-debugger-use.mjs`).
- Some tools attach only for moments, so the question is asked when something
  happens in a tab. A tab once seen controlled stays so for 10 minutes after it
  was last seen, and so do the other tabs of its tab group. The tab and group
  ids are kept in `storage.session`. If Chrome cannot say, the tab counts as
  controlled.
- There, no page message is served: no suggestions, filling, generating, save or
  update card, unlocking or linking, and typed passwords are not captured. The
  list's place holds one line that cannot be pressed: "Voult is off here: a
  program controls this tab, or developer tools are open." In the popup Fill is
  off with that sentence; showing and copying stay, since agents cannot reach
  the popup.
- A password is checked for twice: before asking the daemon, and again right
  before it is sent to the page.
- A browser that is controlled as a whole (remote debugging) is found by the
  daemon, which then gives it only its state, unlock and lock. The popup says so.
- Developer tools open on a tab count as control too.

## Signing in for an agent

An agent asks `voult` for a sign-in and the user allows it in Voult's own window
(plan `agent-access`). The daemon then tells the chosen browser
(`sign_in_waiting`), which takes the task once (`sign_in_task`) and opens the
page in a small window of its own, one at a time. The agent's tab is never
filled: it gets the session by reloading.

- In that window the worker looks at the page twice a second, and asks on every
  document whether a program is attached to it; if so it closes the window and
  reports `controlled`.
- The login comes from `sign_in_step`, only for the exact origin of the chosen
  login, and the password once. The content script fills the form and presses
  the form's own button. This is the one place where Voult submits anything.
  Without a button it can tell, the form is left filled for the user; if a
  program attaches while the password stands there, the field is emptied and the
  window closed.
- Name and password may be on two pages. The password goes out once
  in all and the name once to a document, so nothing is tried again.
- Signed in: the form is gone for a moment and nothing asks for a code. Refused
  (the form still there after 5 s, or back after the page changed): the password
  field is emptied and the window closed.
- A code, a puzzle, "Continue with ...", another address, or a form Voult does
  not understand: the window stays and is the user's, with the usual
  suggestions, and is watched for 5 minutes.
- No sign-in form within 8 s: `no_form`, and the window closes.
- A lock, another vault or a lost daemon ends it. The task is kept in worker
  memory only, the password nowhere: the open native port keeps the worker
  running. If Chrome stops it all the same, the window is left to the user.
- While Voult works the window, nothing typed there is offered for saving.

## Rules that must hold

- A page's origin is Chrome's `sender.origin`, never something the page said.
  Only top documents are served.
- A password is sent with `tabs.sendMessage(.., { documentId })`, to the
  document that was there at the click. A `ping` to that document precedes the
  request to the daemon. No `webNavigation` permission is needed for either.
- Nothing is filled on load and nothing is submitted, except in Voult's own
  sign-in window, for a sign-in the user has just allowed.
- Nothing is filled, offered or saved in a tab that a program controls.
- Our buttons act only on a trusted click (a pointer click must have hit them)
  while `IntersectionObserver` v2 reported them visible and uncovered, and where we
  put them, unmoved for 300 ms. Positions are set inside the shadow root.
- Suggestions and capture need a real click or key press
  (`navigator.userActivation`): a page's own `focus()` and `requestSubmit()`
  fire trusted events too, and would turn our UI into a way to test whether a
  login or a password is saved. So an autofocused field shows suggestions on the
  first click or key, not on load.
- The one exception is a saved "Sign in with X" (`offerSignIns` in `content.ts`),
  which shows on load. The worker answers that question with logins that have no
  password, and none others. The names are in our closed shadow root, but the
  page's own scripts can tell that something is shown, and so that a provider
  sign-in is saved for this site. That is the price of not waiting for a click.
- Locking takes suggestions and save cards off every page.
- A computer can hold several vaults; the daemon says which is selected. The
  popup's header switches (`switch_vault`, from our own pages only, which locks
  one vault and opens the other's unlock window). On `vault_selected` the worker
  does what it does on a lock, and answers asked for before it are dropped, so
  nothing of one vault is shown or saved under another. A captured login waits
  for the vault opened next, and the save card names that vault when there is
  more than one. Vault names are never logged or stored by the extension.
- Storage holds `browserSecret` (local), and for the session the folder
  filter's id and which tab and group ids a program was seen to control.
  Nothing else: no titles, usernames, addresses or folder names.
- Captured passwords live in worker memory: dropped after 30 minutes, gone with
  the tab (or moved to the tab that opened it), offered after unlock if Voult was
  locked. If Chrome stops the worker they are lost, as they are never written to
  disk. The open native port keeps the worker running, so this takes a crash, an
  update or a stop by hand. A card already on screen then says there is nothing
  to save any more.
- Site icons are read from `_favicon/` only, which answers from Chrome's store and
  never asks the network (`icons` in `test_extension.py` watches the server).
  Chrome files icons by exact page address and answers a blank globe for a page
  it does not know, which is told apart by comparing with the answer for an
  address that cannot exist. So a site's icon is found when its front or `/login`
  page was visited in this profile, or when a saved login is next used there.
- `content.js` is one file with no imports (`scripts/check-content-iife.mjs`).
- A username, password or account longer than the daemon takes (1000, 10,000
  and 320 characters) is not sent, never cut. The content script and the worker
  both check, so no page fills the host's 1 MiB message. No title comes from a
  page.
- The popup searches the logins itself: title, username and address first, then
  SSO provider and account.

## Known limits

- **Sign-in forms in a frame of another site** are not served: only top documents
  are. The same goes for Google's One Tap prompt.
- **`www.example.com` and `example.com`** are related, not the same, so the other
  one's login needs "Use here?" once.
- **Rules a site shows only after it refuses a password** cannot be known before.
- **A page process that has been taken over** (a browser bug, not an ordinary
  hostile page, which cannot reach the content script) can send the messages a
  click would send. For "Use here?" that means: after asking for suggestions
  itself, it can fill a login saved for a related site (same registrable domain)
  and have the address recorded, without a click. It can also save or change
  logins for its own site. None of this can be prevented inside the page. The
  worker narrows "Use here?": only a login it listed as related to that same
  document in the last 10 minutes, once, and only while the tab is the active
  one. It never reaches logins of unrelated sites. The same process can of
  course read whatever Voult fills into its own page.

## Manual checks

With `dist/` (not the test build) and a real agent tool, which only a person can
do: while Claude in Chrome or Playwright's extension works in a tab, a click on
the login field there shows the line, also between two actions; the sign-in
window Voult opens is not reported as controlled; and with developer tools open
on a tab the line shows too.

`test_extension.py` covers these in Chrome: every state with its action, unlock
from a field, fill without submit, save (also after a redirect), update, "Never
for this site", "Continue with Google", lookalike, `github.io` and "Use here?"
addresses, and the clipboard clearing.

It has not been run in Chromium or Brave. With package installs of those, go
through: Quit Voult and use **Open Voult**; allow the new browser; unlock from a
username field; save a login and fill it again.
