// Tabs that a program controls: how the worker knows, and that it does nothing
// there. Also the build's guard on the `debugger` permission.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { debuggerProblems } from "../scripts/debugger-use.mjs";
import { from, install, popup, state } from "./fake.ts";

const fake = install();
let now = 1_000_000;
const MINUTE = 60_000;
const OFF = { ok: false, off: true, message: "Voult is off here: a program controls this tab, or developer tools are open." };

const reset = () => {
  fake.attached = new Set();
  fake.tabs.clear();
  delete fake.session.controlled;
};

test("knowing that a program controls a tab", async (t) => {
  t.mock.method(console, "info", () => undefined);
  t.mock.method(console, "warn", () => undefined);
  const { Control } = await import("../src/background/controlled.ts");
  const make = () => new Control(() => now);

  await t.test("attached now, and for ten minutes after it was last seen", async () => {
    reset();
    const control = make();
    assert.equal(await control.controlled(2), false);
    fake.attached = new Set([2]);
    assert.equal(await control.controlled(2), true);
    fake.attached = new Set();
    assert.equal(await control.attached(2), false, "not attached any more");
    now += 9 * MINUTE;
    assert.equal(await control.controlled(2), true);
    assert.equal(await control.controlled(3), false);
    now += MINUTE;
    assert.equal(await control.controlled(2), false);
  });

  await t.test("the rest of its tab group too, also tabs that join later", async () => {
    reset();
    const control = make();
    fake.tabs.set(2, { groupId: 7 });
    fake.attached = new Set([2]);
    // Seen while asking about another tab of the group.
    fake.tabs.set(3, { groupId: 7 });
    assert.equal(await control.controlled(3), true);
    fake.attached = new Set();
    fake.tabs.set(4, { groupId: 7 });
    fake.tabs.set(5, { groupId: 8 });
    assert.equal(await control.controlled(4), true);
    assert.equal(await control.controlled(5), false);
    await control.forget(2);
    fake.tabs.delete(2);
    assert.equal(await control.controlled(4), true, "the group outlasts a closed tab");
    now += 10 * MINUTE;
    assert.equal(await control.controlled(4), false);
  });

  await t.test("a tab grouped after it was seen", async () => {
    reset();
    const control = make();
    fake.attached = new Set([2]);
    await control.attached(2);
    fake.attached = new Set();
    fake.tabs.set(2, { groupId: 9 });
    fake.tabs.set(3, { groupId: 9 });
    assert.equal(await control.controlled(3), true);
  });

  await t.test("outlasts the worker", async () => {
    reset();
    fake.attached = new Set([2]);
    await make().controlled(2);
    fake.attached = new Set();
    assert.equal(await make().controlled(2), true);
    const again = make();
    await again.forget(2);
    assert.equal(await make().controlled(2), false, "a closed tab is forgotten");
  });

  await t.test("takes every tab as controlled when Chrome cannot say", async () => {
    reset();
    fake.attached = null;
    assert.equal(await make().controlled(2), true);
    assert.equal(await make().attached(2), true);
  });
});

test("the worker does nothing in such a tab", async (t) => {
  t.mock.method(console, "info", () => undefined);
  t.mock.method(console, "warn", () => undefined);
  reset();
  let controlled = false;
  const login = { item: "i", username: "sam", rank: "exact", has_password: true, sso: [], folder: null, icon: "x" };
  fake.answers = {
    connect: () => ["done"],
    state: () => state("unlocked", controlled),
    sign_in_task: () => ["sign_in_task", null],
    missing_icons: () => ["origins", []],
    logins_for: () => ["logins", [login]],
    fill: () => ["credentials", { username: "sam", password: "secret-password" }],
    check_login: () => ["save_offer", { offer: "save" }],
    same_site: () => ["same_site", true],
    folders: () => ["folders", { folders: [], default: null }],
    search: () => ["search", { items: [], more: false }],
    generate: () => ["secret", "made-up"],
    request_unlock: () => ["done"],
    reveal: () => ["secret", "secret-password"],
  };
  await import("../src/background/sw.ts");
  fake.daemon({ host: "connected" });
  await fake.flush();

  const PAGE = [
    { page: "suggest" },
    { page: "sso_logins" },
    { page: "unlock" },
    { page: "fill", item: "i", link: false, usernameOnly: false },
    { page: "fill", item: "i", link: true, usernameOnly: true },
    { page: "generate", options: { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, avoid_ambiguous: true }, symbols: null },
    { page: "username", username: "sam" },
    { page: "submitted", username: "sam", password: "typed-password", sure: true, form: "signup" },
    { page: "card", signIn: false, login: false },
    { page: "gave_up" },
    { page: "save", id: 1, folder: null },
    { page: "update", id: 1 },
    { page: "sso_click", provider: "google" },
    { page: "sso_save", id: 1, account: "s", folder: null },
    { page: "never", id: 1 },
    { page: "dismiss", id: 1 },
    { page: "shortcut" },
  ];
  /** Only these are ever asked for, whatever a page sends. */
  const quiet = () => {
    const bad = fake.asked.filter((b) => !["state", "connect", "sign_in_task", "missing_icons"].includes(b.do));
    assert.deepEqual(bad, []);
    assert.deepEqual(fake.toPages.filter((m) => !["choose", "close", "card"].includes(m.message.do)), []);
  };

  await t.test("every page message is refused, whatever the page sends", async () => {
    fake.attached = new Set([1]);
    fake.asked.length = 0;
    fake.toPages.length = 0;
    for (const message of PAGE) {
      const reply = await fake.say(message, from(1));
      if (message.page === "suggest") assert.deepEqual(reply, { state: "controlled" });
      else if (message.page === "sso_logins") assert.deepEqual(reply, []);
      else if (message.page === "card") assert.equal(reply, null);
      else assert.deepEqual(reply, OFF, message.page);
    }
    await fake.flush();
    quiet();
    // The shortcut shows the line that says why.
    assert.ok(fake.toPages.some((m) => m.message.do === "choose"));
  });

  await t.test("the password typed there was dropped", async () => {
    fake.attached = new Set();
    await fake.removeTab(1); // ends the memory of it
    assert.equal(await fake.say({ page: "card", signIn: false, login: false }, from(1)), null);
    assert.equal(await fake.say({ popup: "pending" }, popup), null);
    assert.ok(!fake.asked.some((b) => b.do === "check_login"));
  });

  await t.test("a tool that attaches for a moment is still seen", async () => {
    fake.attached = new Set([31]);
    const reply = fake.say({ page: "suggest" }, from(31));
    // Gone again before the worker asks the daemon anything.
    queueMicrotask(() => queueMicrotask(() => (fake.attached = new Set())));
    assert.deepEqual(await reply, { state: "controlled" });
  });

  await t.test("a program that attaches while the password is fetched gets none", async () => {
    fake.toPages.length = 0;
    fake.answers.fill = () => {
      fake.attached = new Set([41]);
      return ["credentials", { username: "sam", password: "secret-password" }];
    };
    const reply = await fake.say({ page: "fill", item: "i", link: false, usernameOnly: false }, from(41));
    assert.deepEqual(reply, OFF);
    assert.ok(!fake.toPages.some((m) => m.message.do === "fill"));
    fake.answers.generate = () => {
      fake.attached = new Set([42]);
      return ["secret", "made-up"];
    };
    const options = { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, avoid_ambiguous: true };
    assert.deepEqual(await fake.say({ page: "generate", options, symbols: null }, from(42)), OFF);
    assert.ok(!fake.toPages.some((m) => m.message.do === "fill_new"));
    fake.attached = new Set();
    fake.answers.logins_for = () => {
      fake.attached = new Set([43]);
      return ["logins", [login]];
    };
    assert.deepEqual(await fake.say({ page: "suggest" }, from(43)), { state: "controlled" }, "nor the names");
    fake.answers.logins_for = () => ["logins", [login]];
    fake.attached = new Set();
  });

  await t.test("the popup fills and saves nothing there, and still shows and copies", async () => {
    // Tab 1 is the active one. A login captured there before the program came.
    fake.attached = new Set();
    fake.toPages.length = 0;
    await fake.say({ page: "submitted", username: "sam", password: "typed-password", sure: true, form: "signup" }, from(1));
    const card = await fake.say({ popup: "pending" }, popup);
    assert.equal(card?.kind, "save");

    fake.attached = new Set([1]);
    fake.asked.length = 0;
    assert.equal(await fake.say({ popup: "pending" }, popup), null);
    assert.deepEqual(await fake.say({ popup: "pending_save", id: card.id, folder: null }, popup), OFF);
    assert.deepEqual(await fake.say({ popup: "pending_dismiss", id: card.id }, popup), OFF);
    assert.deepEqual(await fake.say({ popup: "fill", item: "i", link: false }, popup), OFF);
    assert.deepEqual(await fake.say({ popup: "highlight", provider: "google" }, popup), OFF);
    assert.ok(!fake.asked.some((b) => ["save", "update", "fill", "link_origin"].includes(b.do)));
    assert.ok(!fake.toPages.some((m) => ["fill", "highlight"].includes(m.message.do)));
    assert.equal((await fake.say({ popup: "list", text: "" }, popup)).controlled, true);
    assert.deepEqual(await fake.say({ popup: "reveal", item: "i" }, popup), { password: "secret-password" });

    fake.attached = new Set();
    await fake.removeTab(1);
    assert.equal((await fake.say({ popup: "list", text: "" }, popup)).controlled, false);
  });

  await t.test("a whole browser that is controlled is said to the popup and the pages", async () => {
    controlled = true;
    fake.asked.length = 0;
    const status = await fake.say({ popup: "status" }, popup);
    assert.equal(status.controlled, true);
    assert.deepEqual(await fake.say({ page: "suggest" }, from(61)), { state: "controlled" });
    fake.event("unlocked");
    await fake.flush();
    assert.ok(!fake.asked.some((b) => b.do === "missing_icons" || b.do === "logins_for"));
    controlled = false;
    assert.equal((await fake.say({ popup: "status" }, popup)).controlled, false);
  });
});

test("the content script and the popup say the same sentence", () => {
  const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
  const said = (text: string) => /OFF_TAB = "([^"]+)"/.exec(text)![1];
  assert.equal(said(read("../src/content/content.ts")), said(read("../src/lib/display.ts")));
});

test("the build refuses any other use of the debugger API", () => {
  const ok = "async function f(){return await chrome.debugger.getTargets()}";
  const problems = (text: string, testBuild = false) => debuggerProblems([["sw.js", text]], testBuild);
  assert.deepEqual(problems(ok), []);
  for (const other of [
    "chrome.debugger.attach({tabId:1},'1.3')",
    "chrome.debugger.sendCommand({},'x')",
    "const d=chrome.debugger;d.attach({})",
    "const{debugger:d}=chrome",
    'chrome["debugger"].attach({})',
    'chrome["debug"+"ger"].attach({})',
    "chrome.debugger.onEvent.addListener(f)",
  ]) {
    assert.notDeepEqual(problems(`${ok};${other}`), [], other);
  }
  assert.notDeepEqual(problems("nothing()"), [], "the check itself must not get lost");
  assert.notDeepEqual(problems(`${ok};"VOULT-TEST-BUILD"`), []);
  assert.deepEqual(problems('"VOULT-TEST-BUILD"', true), []);
  assert.notDeepEqual(problems(ok, true), []);
});
