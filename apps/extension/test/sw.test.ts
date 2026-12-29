// The service worker itself, with a stand-in for Chrome and the daemon: what a
// switch of vault must take away, above all answers that were on their way.

import assert from "node:assert/strict";
import { test } from "node:test";

const sent: { id: number; body: any }[] = [];
let daemon: (message: unknown) => void = () => undefined;
let listener: (message: any, sender: any, respond: (answer: any) => void) => boolean = () => false;
const toPages: any[] = [];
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
    sendMessage: async (_tab: number, message: unknown) => void toPages.push(message),
    onRemoved: { addListener: nothing },
  },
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
  answer(request.id, "state", { state, selected, vaults: VAULTS, clear_clipboard_seconds: 30 });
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

    await say({ page: "submitted", username: "sam", password: "pw-1234" }, page);
    const card = say({ page: "card", midChoice: false }, page);
    await state("unlocked", "a");
    answer((await asked("check_login")).id, "save_offer", { offer: "save" });
    answer((await asked("folders")).id, "folders", { folders: [], default: null });
    assert.equal((await card).vault, "Personal");
    // Unlocking looks for icons; left unanswered it would hold the test open.
    answer((await asked("missing_icons")).id, "origins", []);
  });
});
