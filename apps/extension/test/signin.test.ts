// Signing in for an agent, through the worker: Voult's own window, what it
// fills there, and what it reports. The page is a stand-in that answers the
// worker's looks; the clock is moved by hand.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { SignInSeen } from "../src/lib/messages.ts";
import { from, install, state } from "./fake.ts";

const fake = install();

const NOTHING: SignInSeen = { form: null, still: false, code: false, captcha: false, change: false, other: false };
const PASSWORD_FORM: SignInSeen = { ...NOTHING, form: "password" };
const NAME_FORM: SignInSeen = { ...NOTHING, form: "name" };
const SECRET = "pw-that-must-not-stay";

test("signing in", async (t) => {
  const logged: unknown[] = [];
  for (const level of ["debug", "log", "info", "warn", "error"] as const) {
    t.mock.method(console, level, (...words: unknown[]) => logged.push(...words));
  }
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout", "Date"] });
  /** Lets `ms` pass, the worker looking as it goes. */
  const wait = async (ms: number) => {
    for (let left = ms; left > 0; left -= 500) {
      t.mock.timers.tick(Math.min(500, left));
      await fake.flush();
    }
  };

  let task: { id: string; url: string } | null = null;
  let tasks = 0;
  let step: (body: any) => unknown;
  let seen: SignInSeen = NOTHING;
  let filled: "pressed" | "filled" | "nothing" = "pressed";
  /** The document that is in the window now. */
  let here = "";
  const normal = (body: any) => ["credentials", { username: "sam", password: body.password ? SECRET : "" }];

  fake.answers = {
    connect: () => ["done"],
    state: () => state(),
    missing_icons: () => ["origins", []],
    sign_in_task: () => {
      const given = task;
      task = null;
      return ["sign_in_task", given];
    },
    sign_in_step: (body) => step(body),
    sign_in_report: () => ["done"],
    same_site: (body) => ["same_site", new URL(body.page).host.endsWith("a.example")],
    logins_for: () => ["logins", []],
    check_login: () => ["save_offer", { offer: "nothing" }],
  };
  fake.page = (_tab, message, documentId) => {
    if (documentId !== undefined && documentId !== here) throw new Error("No document");
    if (message.do === "signin_look") return seen;
    if (message.do === "signin_fill") return { result: filled };
    return true;
  };

  await import("../src/background/sw.ts");
  fake.daemon({ host: "connected" });
  await fake.flush();

  t.test("asks once after connecting", () => {
    assert.equal(fake.asked.filter((b) => b.do === "sign_in_task").length, 1);
    assert.equal(fake.windows.opened.length, 0);
  });

  const reports = () => fake.asked.filter((b) => b.do === "sign_in_report").map((b) => b.state);
  const steps = () => fake.asked.filter((b) => b.do === "sign_in_step");
  const sent = (what: string) => fake.toPages.filter((m) => m.message.do === what);
  let tab = 500;
  let window = 100;

  /** A new document in the window: the content script says it loaded. */
  const load = async (documentId: string, page: SignInSeen, origin = "https://a.example") => {
    here = documentId;
    seen = page;
    await fake.say({ page: "signin" }, from(tab, documentId, origin));
    await fake.flush();
  };

  /** The daemon has a task: the window opens. */
  const start = async (id = `s${tasks + 1}`, url = "https://a.example/login") => {
    // Whatever the test before left open ends here.
    fake.event("locked");
    await fake.flush();
    fake.event("unlocked");
    await fake.flush();
    fake.asked.length = 0;
    fake.toPages.length = 0;
    fake.windows.removed.length = 0;
    fake.windows.opened.length = 0;
    fake.attached = new Set();
    fake.tabs.clear();
    step = normal;
    filled = "pressed";
    tasks++;
    tab++;
    window++;
    task = { id, url };
    fake.event("sign_in_waiting");
    await fake.flush();
  };

  /** Loads the form and presses. */
  const press = async () => {
    await load("d1", PASSWORD_FORM);
    await wait(1_000);
    assert.equal(sent("signin_fill").length, 1);
  };

  await t.test("opens its own window, fills the form once and closes", async () => {
    await start("one");
    assert.deepEqual(fake.windows.opened, [
      { url: "https://a.example/login", type: "popup", width: 480, height: 720, focused: true },
    ]);
    assert.deepEqual(reports(), ["working"]);
    await load("d1", PASSWORD_FORM);
    assert.equal(sent("signin_fill").length, 0, "a page is given a moment to draw");
    await wait(1_000);
    assert.deepEqual(steps(), [{ do: "sign_in_step", id: "one", origin: "https://a.example", password: true }]);
    const [fill] = sent("signin_fill");
    assert.deepEqual([fill.tab, fill.documentId], [tab, "d1"]);
    assert.deepEqual(fill.message, { do: "signin_fill", username: "sam", password: SECRET });
    await load("d2", NOTHING);
    await wait(1_000);
    assert.deepEqual(reports(), ["working"], "gone for a moment is not yet signed in");
    await wait(2_000);
    assert.deepEqual(reports(), ["working", "signed_in"]);
    assert.deepEqual(fake.windows.removed, [window]);
    assert.ok(!JSON.stringify([fake.session, fake.local, logged]).includes(SECRET));
  });

  await t.test("a name on one page and the password on the next", async () => {
    await start("two");
    await load("d1", NAME_FORM);
    await wait(1_000);
    assert.deepEqual(sent("signin_fill")[0].message, { do: "signin_fill", username: "sam", password: "" });
    await load("d2", PASSWORD_FORM);
    await wait(1_000);
    assert.deepEqual(steps().map((s) => s.password), [false, true]);
    assert.equal(sent("signin_fill")[1].documentId, "d2");
    await load("d3", NOTHING);
    await wait(3_000);
    assert.deepEqual(reports(), ["working", "signed_in"]);
  });

  await t.test("a password field that takes the place of the name on the same page", async () => {
    await start();
    await load("d1", NAME_FORM);
    await wait(1_000);
    seen = PASSWORD_FORM;
    await wait(1_000);
    assert.deepEqual(steps().map((s) => s.password), [false, true]);
    assert.deepEqual(sent("signin_fill").map((m) => m.message.password), ["", SECRET]);
    // Still there: refused. Neither is given a second time.
    await wait(10_000);
    assert.equal(sent("signin_fill").length, 2);
    assert.equal(steps().length, 2);
    assert.equal(sent("signin_clear").length, 1);
    assert.deepEqual(reports(), ["working", "closed"]);
  });

  await t.test("a tool that attaches while the password stands in its field", async () => {
    await start();
    filled = "filled"; // no button to press: the window is the user's
    await load("d1", PASSWORD_FORM);
    await wait(1_000);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    seen = { ...PASSWORD_FORM, still: true };
    fake.attached = new Set([tab]);
    await wait(1_000);
    assert.equal(sent("signin_clear").length, 1);
    assert.deepEqual(reports(), ["working", "person_needed", "controlled"]);
    assert.deepEqual(fake.windows.removed, [window]);
  });

  await t.test("a code page is the user's, and then it is signed in", async () => {
    await start();
    await press();
    await load("d2", { ...NOTHING, code: true });
    await wait(500);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    assert.ok(sent("card").some((m) => m.documentId === "d2"), "suggestions come back");
    await wait(20_000);
    assert.deepEqual(fake.windows.removed, []);
    // On another site, as at the code sender's: not signed in yet.
    await load("d3", NOTHING, "https://codes.example");
    await wait(10_000);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    await load("d4", NOTHING, "https://app.a.example");
    await wait(3_000);
    assert.deepEqual(reports(), ["working", "person_needed", "signed_in"]);
    assert.deepEqual(fake.windows.removed, [window]);
  });

  await t.test("watches the user's window for five minutes", async () => {
    await start();
    await press();
    await load("d2", { ...NOTHING, code: true });
    await wait(5 * 60_000 + 1_000);
    assert.deepEqual(reports(), ["working", "person_needed", "closed"]);
    assert.deepEqual(fake.windows.removed, [], "the window is theirs");
  });

  await t.test("a refused password is emptied and never tried again", async () => {
    await start();
    await press();
    await wait(4_000);
    assert.deepEqual(reports(), ["working"]);
    await wait(2_000);
    assert.equal(sent("signin_clear").length, 1);
    assert.deepEqual(reports(), ["working", "closed"]);
    assert.deepEqual(fake.windows.removed, [window]);
    assert.equal(sent("signin_fill").length, 1);
  });

  await t.test("a form shown again after the page changed is a refusal", async () => {
    await start();
    await press();
    await load("d2", PASSWORD_FORM);
    await wait(3_000);
    assert.deepEqual(reports(), ["working", "closed"]);
    assert.equal(steps().filter((s) => s.password).length, 1, "a second password is never asked for");
    assert.equal(sent("signin_fill").length, 1);
  });

  await t.test("a refusal with a puzzle is handed over", async () => {
    await start();
    await press();
    seen = { ...PASSWORD_FORM, captcha: true };
    await wait(6_000);
    assert.equal(sent("signin_clear").length, 1);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    assert.deepEqual(fake.windows.removed, []);
  });

  await t.test("waits for a slow server", async () => {
    await start();
    await press();
    fake.tabs.set(tab, { status: "loading" });
    await wait(12_000);
    assert.deepEqual(reports(), ["working"]);
    fake.tabs.clear();
    await load("d2", NOTHING);
    await wait(3_000);
    assert.deepEqual(reports(), ["working", "signed_in"]);
  });

  await t.test("a disabled form while it sends is not gone", async () => {
    await start();
    await press();
    seen = { ...NOTHING, still: true };
    await wait(8_000);
    assert.deepEqual(reports(), ["working"]);
    seen = NOTHING;
    await wait(3_000);
    assert.deepEqual(reports(), ["working", "signed_in"]);
  });

  await t.test("no sign-in form: said so, and the window closes", async () => {
    await start();
    await load("d1", NOTHING);
    await wait(7_000);
    assert.deepEqual(reports(), ["working"]);
    await wait(2_000);
    assert.deepEqual(reports(), ["working", "no_form"]);
    assert.deepEqual(fake.windows.removed, [window]);
    assert.equal(steps().length, 0);
  });

  await t.test("a sign-in it does not understand is the user's", async () => {
    await start();
    await load("d1", { ...NOTHING, other: true });
    await wait(9_000);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    assert.deepEqual(fake.windows.removed, []);
  });

  await t.test("a page that never answers is the user's", async () => {
    await start();
    await wait(31_000);
    assert.deepEqual(reports(), ["working", "person_needed"]);
  });

  await t.test("another address than the login's: nothing is filled", async () => {
    await start();
    step = () => "forbidden";
    await load("d1", PASSWORD_FORM, "https://login.other.example");
    await wait(2_000);
    assert.equal(steps()[0].origin, "https://login.other.example", "Chrome's origin, not the task's");
    assert.equal(sent("signin_fill").length, 0);
    assert.deepEqual(reports(), ["working", "person_needed"]);
    assert.equal(steps().length, 1);
  });

  await t.test("no button to press: the form is filled and theirs", async () => {
    await start();
    filled = "filled";
    await press();
    assert.deepEqual(reports(), ["working", "person_needed"]);
  });

  await t.test("a controlled window is closed before anything is asked for", async () => {
    await start();
    fake.attached = new Set([tab]);
    await load("d1", PASSWORD_FORM);
    await wait(2_000);
    assert.equal(steps().length, 0);
    assert.equal(sent("signin_fill").length, 0);
    assert.deepEqual(reports(), ["working", "controlled"]);
    assert.deepEqual(fake.windows.removed, [window]);
  });

  await t.test("controlled between the daemon's answer and the page: nothing is sent", async () => {
    await start();
    step = (body) => {
      fake.attached = new Set([tab]);
      return normal(body);
    };
    await load("d1", PASSWORD_FORM);
    await wait(2_000);
    assert.equal(sent("signin_fill").length, 0);
    assert.deepEqual(reports(), ["working", "controlled"]);
  });

  await t.test("tabs seen controlled before do not make its window look so", async () => {
    await start();
    // Even a window that were put into a remembered group: only "now" counts.
    fake.tabs.set(9, { groupId: 5 });
    fake.tabs.set(tab, { groupId: 5 });
    fake.attached = new Set([9]);
    await fake.say({ page: "suggest" }, from(9));
    fake.attached = new Set();
    await press();
    assert.deepEqual(reports(), ["working"]);
  });

  await t.test("a lock while it is under way ends it", async () => {
    await start("locked-one");
    let answer: (value: unknown) => void = () => undefined;
    step = () => new Promise((r) => (answer = r));
    await load("d1", PASSWORD_FORM);
    await wait(1_000);
    fake.event("locked");
    await fake.flush();
    answer(normal({ password: true }));
    await wait(2_000);
    assert.equal(sent("signin_fill").length, 0);
    assert.deepEqual(reports(), ["working", "closed"]);
    assert.deepEqual(fake.windows.removed, [window]);
  });

  await t.test("a lock leaves the user's window, a lost daemon too", async () => {
    for (const gone of [() => fake.event("vault_selected"), () => fake.daemon({ host: "daemon_down" })]) {
      await start();
      await press();
      await load("d2", { ...NOTHING, code: true });
      await wait(500);
      gone();
      await fake.flush();
      assert.deepEqual(reports(), ["working", "person_needed", "closed"]);
      assert.deepEqual(fake.windows.removed, []);
      fake.daemon({ host: "connected" });
      await fake.flush();
    }
  });

  await t.test("the user closing the window ends it", async () => {
    await start();
    await load("d1", PASSWORD_FORM);
    await fake.removeTab(tab);
    await wait(2_000);
    assert.equal(sent("signin_fill").length, 0);
    assert.deepEqual(reports(), ["working", "closed"]);
  });

  await t.test("other tabs cannot speak for its window", async () => {
    await start("mine");
    here = "x1";
    seen = PASSWORD_FORM;
    await fake.say({ page: "signin", id: "mine" }, from(7, "x1"));
    await wait(3_000);
    assert.equal(sent("signin_look").length, 0);
    assert.equal(steps().length, 0);
    assert.deepEqual(reports(), ["working"]);
    // Nor one of its frames.
    assert.equal(await fake.say({ page: "signin" }, { ...from(tab, "f1"), frameId: 3 }), "ignored");
  });

  await t.test("what Voult fills there is not offered for saving", async () => {
    await start();
    await press();
    const own = from(tab, "d1");
    const typed = { page: "submitted", username: "sam", password: SECRET, sure: true, form: "login" };
    assert.deepEqual(await fake.say(typed, own), { ok: false });
    assert.equal(await fake.say({ page: "card", signIn: false, login: false }, own), null);
    assert.deepEqual(await fake.say({ page: "suggest" }, own), { state: "none" });
    assert.ok(!fake.asked.some((b) => ["check_login", "logins_for"].includes(b.do)));
    // Handed over, the window is served as any other.
    await load("d2", { ...NOTHING, code: true });
    await wait(500);
    assert.deepEqual(await fake.say({ page: "suggest" }, from(tab, "d2")), { state: "ready", logins: [] });
  });

  await t.test("a new task replaces one the daemon has given up", async () => {
    await start("old");
    const first = window;
    task = { id: "new", url: "https://a.example/login" };
    fake.event("sign_in_waiting");
    await fake.flush();
    assert.deepEqual(
      fake.asked.filter((b) => b.do === "sign_in_report").map((b) => `${b.id} ${b.state}`),
      ["old working", "old closed", "new working"],
    );
    assert.deepEqual(fake.windows.removed, [first]);
  });

  await t.test("opens nothing but a web page", async () => {
    await start("odd", "file:///etc/passwd");
    assert.equal(fake.windows.opened.length, 0);
    assert.deepEqual(reports(), ["closed"]);
  });
});
