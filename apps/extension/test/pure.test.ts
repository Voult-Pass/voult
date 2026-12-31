import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { accountOf, browserName, copiedMessage, hostOf, inFolder, shown, UNFILED, vaultName } from "../src/lib/display.ts";

test("text that reorders what follows is shown without doing so", () => {
  assert.equal(shown("a\u202Egpj.exe"), "agpj.exe");
  assert.equal(shown("\u202A\u202B\u202C\u202D\u202E\u2066\u2067\u2068\u2069\u200E\u200F\u061C"), "");
  // Right-to-left letters, a zero-width non-joiner and a joiner stay.
  const kept = "\u05E9\u05DC\u05D5\u05DD \u0645\u06CC\u200C\u062E \u{1F468}\u200D\u{1F469}";
  assert.equal(shown(kept), kept);
  assert.equal(accountOf({ username: "\u202Etxt", sso: [] }), "txt");
});

test("display helpers", () => {
  assert.equal(hostOf("https://www.github.com/login"), "github.com");
  assert.equal(accountOf({ username: "", sso: [{ provider: "github", account: "" }] }), "Sign in with GitHub");
  assert.equal(accountOf({ username: "", sso: [{ provider: "google", account: "a@b.c" }] }), "a@b.c");
  const logins = [{ folder: "f" }, { folder: null }];
  assert.equal(inFolder(logins, null).length, 2);
  assert.deepEqual(inFolder(logins, "f"), [logins[0]]);
  assert.deepEqual(inFolder(logins, UNFILED), [logins[1]]);
  assert.equal(copiedMessage(30), "Copied. Clears in 30 s");
  assert.equal(copiedMessage(0), "Copied.");
  assert.equal(browserName([{ brand: "Chromium" }, { brand: "Google Chrome" }]), "Chrome");
  assert.equal(browserName([]), "Chromium");
});

test("the selected vault is named, and only it", () => {
  const vaults = [{ id: "a", name: "Personal" }, { id: "b", name: "Wo\u202Erk" }];
  assert.equal(vaultName(vaults, "b"), "Work");
  assert.equal(vaultName(vaults, null), null);
  assert.equal(vaultName(vaults, "c"), null);
});

test("the manifest asks for no more than it needs", () => {
  const manifest = JSON.parse(readFileSync(new URL("../src/manifest.json", import.meta.url), "utf8"));
  // `debugger` only to see which tabs a program controls; the build check holds it to that.
  assert.deepEqual(manifest.permissions, ["nativeMessaging", "storage", "activeTab", "favicon", "scripting", "debugger"]);
  assert.equal(manifest.host_permissions, undefined);
  assert.equal(manifest.web_accessible_resources, undefined);
  assert.equal(manifest.externally_connectable, undefined);
  assert.ok(Buffer.from(manifest.key, "base64").length > 250);
  assert.equal(manifest.content_scripts[0].all_frames, false);
});
