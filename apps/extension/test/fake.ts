// A stand-in for Chrome and the daemon that answers by itself, to drive the
// service worker. Import `sw.ts` only after `install()`.

export interface Fake {
  /** Every request the worker sent to the daemon. */
  asked: any[];
  /** How the daemon answers: `[is, with]`, or an error code, or a promise of either. */
  answers: Record<string, (body: any) => unknown>;
  /** Every message the worker sent to a page. */
  toPages: { tab: number; documentId?: string; message: any }[];
  /** What a page answers; throwing means there is no such document. */
  page: (tab: number, message: any, documentId?: string) => unknown;
  /** Tabs Chrome reports a program attached to; null makes `getTargets` fail. */
  attached: Set<number> | null;
  tabs: Map<number, { groupId?: number; status?: string }>;
  windows: { opened: any[]; removed: number[] };
  session: Record<string, any>;
  local: Record<string, unknown>;
  /** A message from the daemon or the host. */
  daemon(message: unknown): void;
  event(event: string): void;
  /** A `chrome.runtime` message to the worker. */
  say(message: unknown, sender: object): Promise<any>;
  removeTab(id: number): Promise<void>;
  /** Lets everything that is waiting run. */
  flush(): Promise<void>;
}

export function install(): Fake {
  let listener: (message: any, sender: any, respond: (answer: any) => void) => boolean = () => false;
  let daemon: (message: unknown) => void = () => undefined;
  let removed: (tab: number) => unknown = () => undefined;
  const nothing = () => undefined;
  const event = { addListener: nothing };
  let windowIds = 0;

  const fake: Fake = {
    asked: [],
    answers: {},
    toPages: [],
    page: () => true,
    attached: new Set(),
    tabs: new Map(),
    windows: { opened: [], removed: [] },
    session: {},
    local: {},
    daemon: (message) => daemon(message),
    event: (name) => daemon({ event: { event: name } }),
    say: (message, sender) =>
      new Promise((resolve) => {
        if (!listener(message, sender, resolve)) resolve("ignored");
      }),
    removeTab: async (id) => {
      fake.tabs.delete(id);
      await removed(id);
    },
    flush: async () => {
      for (let i = 0; i < 30; i++) await new Promise((r) => setImmediate(r));
    },
  };

  async function reply({ id, body }: { id: number; body: any }): Promise<void> {
    const answer = fake.answers[body.do];
    if (!answer) return;
    const value = await answer(body);
    const result =
      typeof value === "string"
        ? { Err: { code: value, message: `refused: ${value}` } }
        : { Ok: { is: (value as unknown[])[0], with: (value as unknown[])[1] } };
    daemon({ reply: { id, result } });
  }

  (globalThis as any).chrome = {
    runtime: {
      id: "ext",
      getURL: (path: string) => `chrome-extension://ext/${path}`,
      sendMessage: async () => undefined,
      onMessage: { addListener: (f: typeof listener) => (listener = f) },
      connectNative: () => ({
        postMessage: (m: any) => {
          if (!m.body) return;
          fake.asked.push(m.body);
          queueMicrotask(() => void reply(m));
        },
        disconnect: nothing,
        onMessage: { addListener: (f: typeof daemon) => (daemon = f) },
        onDisconnect: { addListener: nothing },
      }),
    },
    storage: {
      local: { get: async () => ({ ...fake.local }), set: async (v: object) => void Object.assign(fake.local, v) },
      session: {
        get: async () => structuredClone(fake.session),
        set: async (v: object) => void Object.assign(fake.session, structuredClone(v)),
        remove: async (k: string) => void delete fake.session[k],
      },
    },
    debugger: {
      getTargets: async () => {
        if (!fake.attached) throw new Error("unavailable");
        return [...fake.attached].map((tabId) => ({ type: "page", tabId, attached: true }));
      },
    },
    tabs: {
      query: async () => [{ id: 1 }],
      get: async (id: number) => ({ id, active: true, groupId: -1, status: "complete", ...fake.tabs.get(id) }),
      sendMessage: async (tab: number, message: any, to?: { documentId?: string }) => {
        fake.toPages.push({ tab, documentId: to?.documentId, message });
        return fake.page(tab, message, to?.documentId);
      },
      onRemoved: { addListener: (f: typeof removed) => (removed = f) },
      onCreated: event,
      onUpdated: event,
    },
    windows: {
      create: async (options: any) => {
        const n = ++windowIds;
        fake.windows.opened.push(options);
        return { id: 100 + n, tabs: [{ id: 500 + n }] };
      },
      remove: async (id: number) => void fake.windows.removed.push(id),
    },
    action: { setBadgeText: async () => undefined, setBadgeBackgroundColor: async () => undefined },
    commands: { onCommand: event },
    scripting: {
      executeScript: async () => [{ documentId: "d1", result: "https://a.example" }],
    },
  };
  return fake;
}

export const state = (name = "unlocked", controlled = false) => [
  "state",
  { state: name, selected: "a", vaults: [{ id: "a", name: "Personal" }], clear_clipboard_seconds: 30, controlled },
];

/** The sender Chrome reports for a top document. */
export const from = (tab: number, documentId = "d1", origin = "https://a.example") => ({
  id: "ext",
  url: `${origin}/`,
  origin,
  tab: { id: tab },
  frameId: 0,
  documentId,
});

export const popup = { id: "ext", url: "chrome-extension://ext/popup.html" };
