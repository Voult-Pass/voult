// The service worker itself, with a stand-in for Chrome and the daemon: what a
// switch of vault must take away, above all answers that were on their way.

import assert from "node:assert/strict";
import { test } from "node:test";

const sent: { id: number; body: any }[] = [];
let daemon: (message: unknown) => void = () => undefined;
let listener: (message: any, sender: any, respond: (answer: any) => void) => boolean = () => false;
const toPages: any[] = [];
const badges = new Map<number, string>();
const on: Record<string, (arg: any) => unknown> = {};
const event = (name: string) => ({ addListener: (f: (arg: any) => unknown) => (on[name] = f) });
const session: Record<string, unknown> = {};
const local: Record<string, unknown> = {};
const nothing = () => undefined;

(globalThis as any).chrome = {
  runtime: {
    id: "ext",
    getURL: (path: string) => `chrome-extension://ext/${path}`,
    sendMessage: async () => undefined,
    onMessage: { addListener: (f: typeof listener) => (listener = f) },
    connectNative: () => ({
      postMessage: (m: any) => void sent.push(m),
      disconnect: nothing,
      onMessage: { addListener: (f: typeof daemon) => (daemon = f) },
      onDisconnect: { addListener: nothing },
    }),
  },
  storage: {
    local: { get: async () => ({ ...local }), set: async (v: object) => void Object.assign(local, v) },
    session: {
      get: async () => ({ ...session }),
      set: async (v: object) => void Object.assign(session, v),
      remove: async (k: string) => void delete session[k],
    },
  },
  tabs: {
    query: async () => [{ id: 1 }],
    get: async (id: number) => ({ id }),
    sendMessage: async (tab: number, message: object) => void toPages.push({ tab, ...message }),
    onRemoved: event("removed"),
    onCreated: event("created"),
    onUpdated: event("updated"),
  },
  action: {
    setBadgeText: async ({ tabId, text }: { tabId: number; text: string }) => void badges.set(tabId, text),
    setBadgeBackgroundColor: async () => undefined,
  },
  debugger: { getTargets: async () => [] },
  commands: { onCommand: { addListener: nothing } },
  scripting: { executeScript: async () => [] },
};

const tick = () => new Promise((r) => setTimeout(r, 5));
const VAULTS = [
  { id: "a", name: "Personal" },
  { id: "b", name: "Work" },
];

/** Waits for the next request of this kind and returns it, once. */
async function asked(what: string): Promise<{ id: number; body: any }> {
  for (let i = 0; i < 200; i++) {
    const at = sent.findIndex((m) => m.body.do === what);
    if (at >= 0) return sent.splice(at, 1)[0];
    await tick();
  }
  throw new Error(`never asked for ${what}`);
}

const answer = (id: number, is: string, value?: unknown) =>
  daemon({ reply: { id, result: { Ok: { is, with: value } } } });

async function state(state: string, selected: string) {
  const request = await asked("state");
  answer(request.id, "state", { state, selected, vaults: VAULTS, clear_clipboard_seconds: 30, controlled: false });
  await tick();
}

const popup = { id: "ext", url: "chrome-extension://ext/popup.html" };
const page = { id: "ext", url: "https://a.example/", origin: "https://a.example", tab: { id: 1 }, frameId: 0, documentId: "d" };

function say(message: unknown, sender: object): Promise<any> {
  return new Promise((resolve) => {
    if (!listener(message, sender, resolve)) resolve("ignored");
  });
}

test("a switch of vault", async (t) => {
  t.mock.method(console, "info", nothing);
  await import("../src/background/sw.ts");
  daemon({ host: "connected" });
  const connect = await asked("connect");
  answer(connect.id, "state");
  await state("unlocked", "a");
  answer((await asked("missing_icons")).id, "origins", []);
  answer((await asked("sign_in_task")).id, "sign_in_task", null);

  await t.test("is not for pages to ask", async () => {
    assert.equal(await say({ popup: "switch", vault: "b" }, page), "ignored");
    await tick();
    assert.ok(!sent.some((m) => m.body.do === "switch_vault"));
  });

  await t.test("drops answers that were on their way", async () => {
    session.folder = "f";
    const suggestions = say({ page: "suggest" }, page);
    await state("unlocked", "a");
    const logins = await asked("logins_for");
    const revealed = say({ popup: "reveal", item: "1" }, popup);
    const reveal = await asked("reveal");
    daemon({ event: { event: "vault_selected" } });
    await state("locked", "b");
    // The old vault's answers arrive now.
    answer(logins.id, "logins", [{ item: "1", title: "Secret of A", username: "sam", folder: "f", rank: "exact" }]);
    answer(reveal.id, "secret", "password of A");
    assert.deepEqual(await suggestions, { state: "none" });
    assert.equal((await revealed).ok, false);
    assert.ok(toPages.some((m) => m.do === "close"), "pages were not cleared");
    assert.equal(session.folder, undefined);
    const now = await say({ popup: "read" }, popup);
    assert.equal(now.status, "locked");
    assert.equal(now.selected, "b");
  });

  await t.test("shows why a switch was refused, but not a dismissed window", async () => {
    const tried = async (code: string) => {
      const answered = say({ popup: "switch", vault: "a" }, popup);
      const request = await asked("switch_vault");
      daemon({ reply: { id: request.id, result: { Err: { code, message: `refused: ${code}` } } } });
      await state("locked", "b");
      return answered;
    };
    t.mock.method(console, "warn", nothing);
    for (const code of ["busy", "not_found", "storage"]) {
      assert.deepEqual(await tried(code), { ok: false, message: `refused: ${code}` });
    }
    assert.equal((await tried("locked")).status, "locked");
  });

  await t.test("from the popup asks the daemon, and the card names the vault", async () => {
    const switched = say({ popup: "switch", vault: "a" }, popup);
    const request = await asked("switch_vault");
    assert.equal(request.body.vault, "a");
    daemon({ event: { event: "vault_selected" } });
    await state("locked", "a");
    daemon({ event: { event: "unlocked" } });
    answer(request.id, "done");
    await state("unlocked", "a");
    assert.equal((await switched).selected, "a");

    await say({ page: "submitted", username: "sam", password: "pw-1234", sure: true, form: "signup" }, page);
    const card = say({ page: "card", signIn: false }, page);
    await state("unlocked", "a");
    answer((await asked("check_login")).id, "save_offer", { offer: "save" });
    answer((await asked("folders")).id, "folders", { folders: [], default: null });
    assert.equal((await card).vault, "Personal");
    // Unlocking looks for icons; left unanswered it would hold the test open.
    answer((await asked("missing_icons")).id, "origins", []);
  });

  // The vault is open and tab 1 still holds the login submitted above.
  const at = (tab: number, origin: string) => ({ ...page, origin, url: `${origin}/`, tab: { id: tab } });
  const submit = (from: object, password: string, sure = true, username = "sam", form = "signup") =>
    say({ page: "submitted", username, password, sure, form }, from);

  /** Asks for the card and answers what the worker asks, in any order. */
  async function ask(from: object, offer = "save", { signIn = false, same = true, login = false } = {}): Promise<any> {
    let card: any;
    let done = false;
    void say({ page: "card", signIn, login }, from).then((c) => ((card = c), (done = true)));
    const replies: Record<string, [string, unknown?]> = {
      state: ["state", { state: "unlocked", selected: "a", vaults: VAULTS, clear_clipboard_seconds: 30, controlled: false }],
      same_site: ["same_site", same],
      check_login: ["save_offer", offer === "update" ? { offer, item: "i", title: "A" } : { offer }],
      folders: ["folders", { folders: [], default: null }],
      logins_for: ["logins", [{ item: "i", username: "matched", folder: null }]],
      missing_icons: ["origins", []],
    };
    for (let i = 0; i < 200 && !done; i++) {
      await tick();
      for (const { id, body } of sent.splice(0)) answer(id, ...replies[body.do]);
    }
    assert.ok(done, "no card answer");
    return card;
  }

  await t.test("offers on another page of the site, and nowhere else", async () => {
    const here = await ask(at(1, "https://app.a.example"));
    assert.equal(here.origin, "https://a.example");
    assert.equal(here.username, "sam");
    assert.equal(await ask(at(1, "https://other.example"), "save", { same: false }), null);
    assert.equal(badges.get(1), "1");
    assert.equal((await ask(page)).id, here.id, "asking elsewhere dropped it");
  });

  await t.test("a stale or foreign answer does nothing", async () => {
    const { id } = await ask(page);
    const stale = { ok: false, message: "There is nothing to save any more." };
    assert.deepEqual(await say({ page: "dismiss", id: id + 100 }, page), stale);
    assert.deepEqual(await say({ page: "save", id, folder: null }, at(2, "https://a.example")), stale);
    const foreign = say({ page: "dismiss", id }, at(1, "https://evil.example"));
    answer((await asked("same_site")).id, "same_site", false);
    assert.deepEqual(await foreign, stale);
    assert.equal((await ask(page)).id, id);
  });

  await t.test("tells a page that asks by itself of provider sign-ins only", async () => {
    const google = { item: "g", has_password: false, sso: [{ provider: "google", account: "s@a.example" }] };
    const both = { ...google, item: "b", has_password: true };
    const answered = say({ page: "sso_logins" }, page);
    await state("unlocked", "a");
    answer((await asked("logins_for")).id, "logins", [google, both, { ...both, item: "p", sso: [] }]);
    assert.deepEqual(await answered, [google]);
    const locked = say({ page: "sso_logins" }, page);
    await state("locked", "a");
    assert.deepEqual(await locked, []);
    await say({ popup: "read" }, popup);
    daemon({ event: { event: "unlocked" } });
    await tick();
  });

  await t.test("keeps the capture when saving fails", async (t) => {
    t.mock.method(console, "warn", nothing);
    const { id } = await ask(page);
    const saved = say({ page: "save", id, folder: null }, page);
    const request = await asked("save");
    assert.deepEqual(Object.keys(request.body).sort(), ["do", "folder", "origin", "password", "title", "username"]);
    daemon({ reply: { id: request.id, result: { Err: { code: "busy", message: "Busy." } } } });
    assert.deepEqual(await saved, { ok: false, message: "Busy." });
    assert.equal((await ask(page)).id, id);
  });

  await t.test("the popup saves it, and the badge goes", async () => {
    const card = await ask(page);
    const saved = say({ popup: "pending_save", id: card.id, folder: null }, popup);
    answer((await asked("check_login")).id, "save_offer", { offer: "save" });
    const request = await asked("save");
    assert.equal(request.body.folder, "");
    answer(request.id, "id", "i");
    assert.deepEqual(await saved, { ok: true });
    assert.equal(badges.get(1), "");
    assert.equal(await say({ popup: "pending" }, popup), null);
  });

  await t.test("holds a guess while the page still asks who you are", async () => {
    await submit(page, "guess-1", false, "", "change");
    assert.equal(badges.get(1), "");
    assert.deepEqual(await ask(page, "update", { signIn: true }), { waiting: true });
    const card = await ask(page, "update");
    assert.equal(card.kind, "update");
    assert.equal(card.username, "matched", "the match names the account");
    assert.equal(await ask(page, "nothing"), null);
    assert.equal(await ask(page), null, "a guess the vault has is dropped");
  });

  await t.test("holds a login that the page seems to have refused, not a sign-up", async () => {
    await submit(page, "wrong-1", true, "sam", "login");
    const again = { signIn: true, login: true };
    assert.deepEqual(await ask(page, "save", again), { waiting: true });
    assert.equal(badges.get(1), "", "nor on the badge");
    assert.equal(await say({ popup: "pending" }, popup), null);
    assert.equal(await ask(at(1, "https://other.example"), "save", { ...again, same: false }), null, "says nothing elsewhere");
    // The second try may be only a guess; it still replaces the refused one.
    await submit(page, "right-22", false, "sam", "login");
    assert.equal((await ask(page)).kind, "save");
    // "Account created. Please log in."
    await submit(page, "brand-new", true, "sam");
    assert.equal((await ask(page, "save", again)).kind, "save");
    assert.equal(await ask(page, "nothing"), null);
  });

  await t.test("forgets a refused login when the user goes for a new password", async () => {
    const again = { signIn: true, login: true };
    await submit(page, "wrong-1", true, "sam", "login");
    await ask(page, "save", again);
    await say({ page: "gave_up" }, at(1, "https://other.example"));
    assert.deepEqual(await ask(page, "save", again), { waiting: true }, "not for another site to say");
    await say({ page: "gave_up" }, page);
    assert.equal(await ask(page), null);
    // One that got in, or a sign-up, is not refused.
    await submit(page, "right-22", true, "sam", "login");
    assert.equal((await ask(page)).kind, "save");
    assert.equal(badges.get(1), "1");
    await say({ page: "gave_up" }, page);
    assert.equal((await ask(page)).kind, "save");
    assert.equal(await ask(page, "nothing"), null);
  });

  await t.test("a sign-up with no name never replaces the site's only login", async () => {
    await submit(page, "brand-new", true, "");
    assert.equal((await ask(page, "update")).kind, "save");
    assert.equal(await ask(page, "nothing"), null);
    await submit(page, "changed-1", true, "", "change");
    assert.equal((await ask(page, "update")).kind, "update");
    assert.equal(await ask(page, "nothing"), null);
  });

  await t.test("moves a closed window's login to its opener", async () => {
    on.created({ id: 9, openerTabId: 7 });
    await submit(at(9, "https://a.example"), "pw-9999");
    toPages.length = 0;
    await on.removed(9);
    await tick();
    assert.ok(toPages.some((m) => m.tab === 7 && m.do === "card"));
    assert.equal(badges.get(7), "1");
    assert.equal((await ask(at(7, "https://a.example"))).kind, "save");
  });
});
