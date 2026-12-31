# Voult Extension: store listing draft

## Basics

- **Name:** Voult
- **Short description:** Fill and save your logins with the Voult app on this computer.
- **Category:** Productivity
- **Requires:** the Voult desktop app (Linux). Browsers installed as Snap or
  Flatpak packages are not supported.

## Long description (draft)

Voult is a password manager that keeps your logins on your own computers. This
extension connects your browser to the Voult app: it suggests logins when you
click a sign-in field, offers to save or update them after you sign in,
generates passwords for new accounts, and remembers which account you use with
"Continue with Google" and similar buttons. Unlocking the app unlocks the
extension, and you never type your master password in the browser.

If you let coding agents ask Voult to sign in (off by default, switched on in
the app), Voult asks you each time, opens a small window of its own and signs in
there. The agent never gets the password. In tabs that a program controls,
Voult stays off.

The extension keeps no copy of your vault.

## Permission justifications

| Permission | Why |
|---|---|
| `nativeMessaging` | Talk to the Voult app on this computer. |
| `storage` | A random id for this browser profile, so the app can approve it, and the popup's folder filter for the session. |
| `activeTab` | When you open the popup or press the shortcut, see which site the tab is on. |
| `favicon` | Read the icons Chrome already keeps for sites you visited, to show them next to your saved logins. Nothing is downloaded for this. |
| `scripting` | At that moment, identify the tab's current document so a login is filled only there. |
| `debugger` | See which tabs a program (an AI agent's browser tool, a debugger) is attached to, so that no password is filled or saved there. Only `chrome.debugger.getTargets()` is called: the extension never attaches to a tab, reads it or steers it, and the build fails on any other use. Chrome describes the permission as "Access the page debugger backend". |
| Content scripts on `https://*/*` and local `http` addresses | Find sign-in fields, show suggestions and the save card. Top frame only. |

No host permissions, `cookies`, `webRequest`, `tabs` or
`web_accessible_resources`.

## Privacy

- No analytics, telemetry, remote code or network requests.
- Stored in the browser: the random browser id and, for the session, a folder id
  and the ids of tabs a program was seen to control.
- Passwords pass through the extension only to fill a field, show or copy one
  you asked for, or save one you just submitted. They are never written to
  browser storage.
- Data goes only to the Voult app on the same computer.

## Release checklist

1. `npm test`, `npm run build` and `scripts/test-desktop/test_extension.py` pass.
2. The manual checks in `README.md` pass.
3. `manifest.json` version matches the listing.
4. The store's extension id is added to the host's allowed origins
   (`crates/voult-browser-host`), and the `key` is removed from the store upload
   if the store assigns its own.
