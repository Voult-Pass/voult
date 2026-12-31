// Service worker: a thin client of the Voult daemon. It keeps no vault, no
// keys and no logins; it asks each time. Page origins come from Chrome's
// sender data, never from a page, and a password is only ever delivered to the
// document (`documentId`) that was there when the user clicked. In a tab that a
// program controls (`controlled.ts`) no page is served and nothing is filled.

import { Control } from "./controlled.ts";
import { Host, HostError, type PortLike } from "./host.ts";
import { cachedIcons, type Site } from "./icons.ts";
import { TabMemory, type Submitted } from "./memory.ts";
import { SignInRunner } from "./signin.ts";
import type {
  DaemonEvent,
  HostControl,
  ItemId,
  Login,
  PasswordOptions,
  SaveOffer,
  SsoProvider,
  VaultId,
  VaultName,
} from "./protocol.ts";
import { browserName, inFolder, OFF_TAB, vaultName } from "../lib/display.ts";
import { fits, MAX_ACCOUNT, MAX_FOLDER_ID, MAX_ORIGIN, MAX_PASSWORD, MAX_USERNAME } from "../lib/limits.ts";
import {
  CHANGED,
  type Card,
  type Done,
  type DocumentMessage,
  type PageMessage,
  type PopupList,
  type PopupMessage,
  type PopupStatus,
  type Status,
  type Suggestions,
  type Waiting,
} from "../lib/messages.ts";

const HOST = "app.voult.host";
const START_WAIT = 8_000;
/** 100 000 logins: only there so a faulty `more` cannot loop for ever. */
const MAX_PAGES = 1_000;
/** Origins or icons in one message; the daemon takes 100. */
const ICONS = 100;
const BADGE = "#7c2a63";
/** Symbols a site may allow, as the daemon is told them. */
const MAX_SYMBOLS = 128;
/** Page messages whose answer is put on the page. */
const SHOWS = new Set<PageMessage["page"]>(["suggest", "sso_logins", "card"]);
const OFF: Done = { ok: false, off: true, message: OFF_TAB };

let status: Status = "connecting";
/** The daemon was greeted before it had a vault, so it could not ask to allow us. */
let askedTooEarly = false;
let clearSeconds = 30;
/** The daemon finds the whole browser controlled, and gives it next to nothing. */
let browserControlled = false;
/** As the daemon last listed them; empty until this browser is approved. */
let vaults: VaultName[] = [];
/** Null until read, and while a new vault is being added. */
let selected: VaultId | null = null;
/**
 * Goes up whenever the vault closes: a lock, a switch, a lost daemon. What was
 * asked for before that belongs to the vault of then, and is not passed on.
 */
let epoch = 0;
/** Sites already looked for among Chrome's icons. Forgotten on lock. */
const tried = new Set<string>();
const tabs = new TabMemory(Date.now, (tab) => {
  badge(tab);
  changed();
});
/** `captured origin\npage origin` to whether the daemon calls them one site. */
const sites = new Map<string, boolean>();
const control = new Control();
const signIn = new SignInRunner({
  request: (body, expect) => host.request(body, expect),
  attached: (tab) => control.attached(tab),
  sameSite,
  unsaved: async (tab) => {
    const submitted = tabs.get(tab, "submitted");
    if (!submitted) return false;
    // In doubt the window stays, so that nothing typed is lost.
    return checkLogin(submitted).then(
      (offer) => offer.offer !== "nothing",
      () => true,
    );
  },
  handedOver: (tab, documentId) =>
    void chrome.tabs.sendMessage(tab, { do: "card" } satisfies DocumentMessage, { documentId }).catch(() => undefined),
  note,
});
/** Which tab opened which, for windows that close themselves. */
const openers = new Map<number, number>();
/** Settles once the current port's daemon connection has been greeted. */
let greeting: Promise<void> = Promise.resolve();
let greeted: () => void = () => undefined;
let started: (() => void) | null = null;

const host = new Host(() => chrome.runtime.connectNative(HOST) as unknown as PortLike, {
  opened() {
    status = "connecting";
    // The host speaks first: `connected` or `daemon_down`.
    greeting = new Promise((resolve) => {
      greeted = resolve;
      setTimeout(resolve, START_WAIT);
    });
  },
  closed(installed) {
    // lastError must be read, or Chrome reports it as unchecked.
    const reason = chrome.runtime.lastError?.message;
    console.warn(`[voult] native port closed: ${reason ?? "no reason"}`);
    signIn.abort();
    setStatus(installed ? "connecting" : "host_missing");
    greeted();
    started?.();
  },
  control: onControl,
  event: onEvent,
});

/** Everything taken from the open vault leaves the worker and every page. */
function forget(): void {
  epoch++;
  tried.clear();
  sites.clear();
  tabs.forgetChosen();
  signIn.abort();
  closeAll();
  void chrome.storage.session.remove("folder");
}

/** Throws if the vault was closed since `asked`, so an old answer goes nowhere. */
function sameVault(asked: number): void {
  // "disconnected" says nothing about the daemon's state, so `note` leaves it.
  if (asked !== epoch) throw new HostError("disconnected", "The vault was closed.");
}

function setStatus(next: Status): void {
  if (status === next) return;
  status = next;
  console.info(`[voult] ${next}`);
  if (next === "unlocked" && !browserControlled) void findIcons();
  else tried.clear();
  changed();
}

/** Tells an open popup to read again. */
function changed(): void {
  chrome.runtime.sendMessage(CHANGED).catch(() => undefined);
}

let secretPromise: Promise<string> | null = null;

/** Identifies this browser profile to the daemon, which stores only a hash. */
function browserSecret(): Promise<string> {
  return (secretPromise ??= (async () => {
    const { browserSecret } = await chrome.storage.local.get("browserSecret");
    if (typeof browserSecret === "string") return browserSecret;
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    const secret = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    await chrome.storage.local.set({ browserSecret: secret });
    return secret;
  })());
}

/** `connect` must be the first request on every connection to the daemon. */
async function greet(): Promise<void> {
  const brands = (navigator as { userAgentData?: { brands: { brand: string }[] } }).userAgentData?.brands;
  try {
    const secret = await browserSecret();
    await host.request({ do: "connect", secret, browser: browserName(brands ?? []) }, "state").catch((e) => {
      // Either answer is fine here; `state` below says which.
      if (!(e instanceof HostError && (e.code === "needs_approval" || e.code === "protocol"))) throw e;
    });
    await readState();
    askedTooEarly = status === "no_vault";
    // One may have been waiting since before this connection. Not awaited: the
    // greeting holds up every page.
    if (!browserControlled && (status === "locked" || status === "unlocked")) void signIn.ask();
  } catch (e) {
    note(e);
  }
}

async function readState(): Promise<void> {
  try {
    const reply = await host.request({ do: "state" }, "state");
    clearSeconds = reply.clear_clipboard_seconds;
    if (browserControlled !== reply.controlled) {
      browserControlled = reply.controlled;
      if (browserControlled) console.warn("[voult] a program controls the whole browser");
      changed();
    }
    // A switch whose event never arrived, as over a restart of the daemon.
    if (selected !== null && reply.selected !== selected) forget();
    // A worker that was stopped during a switch still holds the other vault's
    // folder. A lock clears it anyway.
    else if (reply.state === "locked") void chrome.storage.session.remove("folder");
    vaults = reply.vaults;
    selected = reply.selected;
    setStatus(reply.state);
  } catch (e) {
    note(e);
  }
}

/** Keeps `status` in step with what an error says about the daemon. */
function note(error: unknown): void {
  if (!(error instanceof HostError)) return;
  if (error.code === "locked") setStatus("locked");
  else if (error.code === "offline") setStatus("daemon_down");
  else if (error.code === "needs_approval") setStatus("needs_approval");
  else if (error.code === "no_vault") setStatus("no_vault");
  else if (error.code === "not_member") setStatus("removed");
  else if (error.code !== "disconnected") console.warn(`[voult] request failed: ${error.code}`);
}

/**
 * Connects if needed and waits for the greeting: the daemon refuses anything
 * sent before \`connect\`, as it would right after Chrome restarted the worker.
 */
async function ready(): Promise<void> {
  host.open();
  await greeting;
}

/** Connects if needed and returns a status that is current. */
async function current(): Promise<Status> {
  await ready();
  // A greeting that failed (the daemon errs or hangs) is tried again.
  if (status === "connecting") await (greeting = greet());
  // Without a greeting the daemon would only say "needs approval".
  if (status !== "daemon_down" && status !== "host_missing" && status !== "connecting") await readState();
  return status;
}

/** The host watches the daemon and says when it goes and comes back. */
function onControl(message: HostControl["host"]): void {
  if (message === "daemon_down") {
    setStatus("daemon_down");
    epoch++;
    tabs.forgetChosen();
    signIn.abort();
    closeAll();
    greeted();
    started?.();
    return;
  }
  // Every `connected` is a new daemon connection, which wants `connect` first.
  const done = greet().then(() => {
    greeted();
    started?.();
    offerWaiting();
  });
  greeting = done;
}

function onEvent(event: DaemonEvent): void {
  if (event === "locked") {
    setStatus("locked");
    forget();
    // Removal from the vault arrives as a lock too: ask which this was.
    void readState();
  } else if (event === "vault_selected") {
    // As on a lock. The one now selected is closed until the daemon says more.
    setStatus("locked");
    forget();
    // Not named until read, so that `readState` does not forget twice.
    selected = null;
    void readState().then(changed);
  } else if (event === "unlocked" && askedTooEarly) {
    // The vault has just been made: greeting again is what raises the question.
    greeting = greet();
  } else if (event === "unlocked") {
    setStatus("unlocked");
    offerWaiting();
  } else if (event === "sign_in_waiting") {
    void signIn.ask();
  } else if (event === "browser_approved") {
    void readState().then(offerWaiting);
  } else if (event === "vault_changed" && status === "unlocked" && !browserControlled) {
    // Logins may have been added by hand, by an import or by another computer.
    void findIcons();
  }
  changed();
}

/** Gives the daemon the icons Chrome already has for `sites`. Never worth an error. */
async function keepIcons(sites: Site[], asked = epoch): Promise<void> {
  try {
    for (let i = 0; i < sites.length; i += ICONS) {
      const icons = await cachedIcons(sites.slice(i, i + ICONS));
      // The sites of one vault must not be written into another.
      if (status !== "unlocked" || asked !== epoch) return;
      if (Object.keys(icons).length) await host.request({ do: "save_icons", icons }, "done");
    }
  } catch (e) {
    note(e);
  }
}

/**
 * Looks once for every saved site without an icon. Only the address of the site
 * is known here, so this finds those whose front or `/login` page Chrome
 * remembers; the others get theirs from `learnIcon` when they are next used.
 */
async function findIcons(): Promise<void> {
  const asked = epoch;
  try {
    const missing = (await host.request({ do: "missing_icons" }, "origins")).filter((o) => !tried.has(o));
    sameVault(asked);
    // Before the first wait: every icon kept brings another `vault_changed`.
    for (const origin of missing) tried.add(origin);
    await keepIcons(
      missing.map((origin) => ({ origin, pages: [`${origin}/`, `${origin}/login`] })),
      asked,
    );
  } catch (e) {
    note(e);
  }
}

/** The icon of the page the user is on. `sender.url` is Chrome's, not the page's. */
function learnIcon({ origin }: Target, sender: chrome.runtime.MessageSender): void {
  // A login is saved under where it was typed, which may not be this page.
  const here = sender.url && sender.origin === origin ? [sender.url] : [];
  void keepIcons([{ origin, pages: [...here, `${origin}/`] }]);
}

/** Takes suggestions and cards, with their usernames, off every page. */
function closeAll(): void {
  void chrome.tabs.query({}).then((all) => {
    for (const { id } of all) {
      if (id !== undefined) {
        chrome.tabs.sendMessage(id, { do: "close" } satisfies DocumentMessage, { frameId: 0 }).catch(() => undefined);
      }
    }
  });
}

/**
 * Logins submitted while locked are offered now, and saved sign-ins on the pages
 * in front. Other pages ask when they come to the front.
 */
function offerWaiting(): void {
  const ask = (tab: number) =>
    chrome.tabs.sendMessage(tab, { do: "card" } satisfies DocumentMessage, { frameId: 0 }).catch(() => undefined);
  const waiting = tabs.waiting();
  waiting.forEach(ask);
  void chrome.tabs.query({ active: true }).then((front) => {
    for (const { id } of front) if (id !== undefined && !waiting.includes(id)) void ask(id);
  });
}

async function unlock(): Promise<boolean> {
  try {
    await host.request({ do: "request_unlock" }, "done");
  } catch (e) {
    note(e);
  }
  await readState();
  return status === "unlocked";
}

/** Why a switch did not happen, as opposed to the unlock window being dismissed. */
const REFUSED = ["busy", "not_found", "storage"];

async function switchVault(vault: VaultId): Promise<void> {
  if (vault === selected) return;
  let refused: HostError | undefined;
  try {
    // Answers once the user has unlocked it, or dismissed the window.
    await host.request({ do: "switch_vault", vault }, "done");
  } catch (e) {
    if (e instanceof HostError && REFUSED.includes(e.code)) refused = e;
    else note(e);
  }
  await readState();
  if (!refused) return;
  // The list may be out of date, as after "not found".
  changed();
  // The popup shows the daemon's message.
  throw refused;
}

async function folderFilter(): Promise<string | null> {
  const { folder } = await chrome.storage.session.get("folder");
  return typeof folder === "string" ? folder : null;
}

async function loginsFor(origin: string): Promise<Login[]> {
  return inFolder(await host.request({ do: "logins_for", origin }, "logins"), await folderFilter());
}

/** One document of one tab, fixed at the moment of the user's click. */
interface Target {
  tab: number;
  documentId: string;
  origin: string;
}

function send(target: Target, message: DocumentMessage): Promise<unknown> {
  return chrome.tabs.sendMessage(target.tab, message, { documentId: target.documentId });
}

function isWeb(origin: string): boolean {
  return /^https?:/.test(origin) && fits(origin, MAX_ORIGIN);
}

/** The current tab's top document. Needs `activeTab`, which the popup has. */
async function activeTarget(): Promise<Target | null> {
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab?.id === undefined) return null;
    const [result] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => window.origin,
    });
    const origin = result?.result;
    if (!result?.documentId || !origin || !isWeb(origin)) return null;
    return { tab: tab.id, documentId: result.documentId, origin };
  } catch {
    // A browser page, the web store, or no access.
    return null;
  }
}

/** Whether nothing may be done in `tab`. Asked right before doing it. */
async function off(tab: number): Promise<boolean> {
  return (await control.controlled(tab)) || browserControlled;
}

/**
 * Puts one login into `target`. `link` records a "Use here?" answer first, and
 * is honoured only for a login the daemon itself ranks as related.
 */
async function fill(target: Target, item: ItemId, link: boolean, usernameOnly: boolean): Promise<Done> {
  if (await off(target.tab)) return OFF;
  const asked = epoch;
  const login = (await host.request({ do: "logins_for", origin: target.origin }, "logins")).find(
    (l) => l.item === item,
  );
  if (!login || (login.rank === "related" && !link)) {
    return { ok: false, message: "This login is not saved for this site." };
  }
  try {
    await send(target, { do: "ping" });
  } catch {
    return { ok: false, message: "The page changed. Nothing was filled." };
  }
  sameVault(asked);
  if (login.rank === "related") {
    if (await off(target.tab)) return OFF;
    await host.request({ do: "link_origin", item, origin: target.origin }, "done");
  }
  if (usernameOnly) {
    // The password is not requested until the page asks for it.
    if (await off(target.tab)) return OFF;
    sameVault(asked);
    tabs.set(target.tab, "chosen", { origin: target.origin, item, username: login.username });
    await send(target, { do: "fill", username: login.username, password: null });
  } else {
    const creds = await host.request({ do: "fill", item, origin: target.origin }, "credentials");
    // Again, right before the password leaves: the request took a while.
    if (await off(target.tab)) return OFF;
    sameVault(asked);
    // Addressed to the document: if it is gone, Chrome delivers to nothing.
    await send(target, { do: "fill", username: creds.username, password: creds.password });
    tabs.delete(target.tab, "chosen");
  }
  return { ok: true };
}

async function suggest(target: Target): Promise<Suggestions> {
  const now = await current();
  if (now === "locked") return { state: "locked" };
  if (now !== "unlocked") return { state: "none" };
  const asked = epoch;
  const logins = await loginsFor(target.origin);
  sameVault(asked);
  const chosen = tabs.get(target.tab, "chosen")?.item;
  logins.sort((a, b) => Number(b.item === chosen) - Number(a.item === chosen));
  const items = logins.filter((l) => l.rank === "related").map((l) => l.item);
  tabs.set(target.tab, "offered", { documentId: target.documentId, items });
  return { state: "ready", logins };
}

/**
 * "Use here?" from a page. Honoured only for a login offered to this very
 * document, once, while the user has that tab in front. A page process that was
 * taken over can still ask for the offer and take it with no click (plan 12);
 * it could as well be the saved site, which Chrome keeps in the same process.
 */
async function mayLink(target: Target, item: ItemId): Promise<boolean> {
  const tab = await chrome.tabs.get(target.tab).catch(() => null);
  return !!tab?.active && tabs.takeOffer(target.tab, target.documentId, item);
}

async function destinations(): Promise<Pick<Card, "folders" | "folder">> {
  const reply = await host.request({ do: "folders" }, "folders");
  const filter = await folderFilter();
  const wanted = filter === "unfiled" ? null : (filter ?? reply.default);
  return { folders: reply.folders, folder: reply.folders.some((f) => f.id === wanted) ? wanted : null };
}

/**
 * The toolbar says that a submitted login waits, for the pages that cannot: on
 * another site, without our script, or taking the card away. Only for a form
 * that was submitted: a guess may be of a password that was refused.
 */
/** For the badge and the popup: a guess only once the page has offered it too. */
function offerable(submitted: Submitted | undefined): submitted is Submitted {
  return !!submitted && (submitted.sure || submitted.shown) && !submitted.held;
}

function badge(tab: number): void {
  const text = offerable(tabs.get(tab, "submitted")) ? "1" : "";
  // The tab may be gone.
  chrome.action.setBadgeText({ tabId: tab, text }).catch(() => undefined);
  if (text) chrome.action.setBadgeBackgroundColor({ tabId: tab, color: BADGE }).catch(() => undefined);
}

/** A sign-in often ends on another host of the site; only the daemon knows where a site ends. */
async function sameSite(origin: string, page: string): Promise<boolean> {
  if (origin === page) return true;
  const key = `${origin}\n${page}`;
  let same = sites.get(key);
  if (same === undefined) {
    same = await host.request({ do: "same_site", origin, page }, "same_site");
    sites.set(key, same);
  }
  return same;
}

/** Named on a card when there is a choice of where it could have gone. */
function cardVault(): string | undefined {
  return vaults.length > 1 ? (vaultName(vaults, selected) ?? undefined) : undefined;
}

async function checkLogin({ origin, username, password, form }: Submitted): Promise<SaveOffer> {
  const offer = await host.request({ do: "check_login", origin, username, password }, "save_offer");
  // With no name the daemon takes the site's only login. A sign-up is another one.
  return offer.offer === "update" && !username && form === "signup" ? { offer: "save" } : offer;
}

/** To the daemon a folder of `null` is the default one and "" is Unfiled. */
async function save({ origin, username, password }: Submitted, folder: string | null): Promise<void> {
  await host.request({ do: "save", origin, username, password, title: null, folder: folder ?? "" }, "id");
}

/** The card for a captured login, or null when the vault already has it. */
async function loginCard(submitted: Submitted): Promise<Card | null> {
  const asked = epoch;
  const vault = cardVault();
  const { id, origin } = submitted;
  const offer = await checkLogin(submitted);
  // "Nothing to save" in one vault must not drop it for the next.
  sameVault(asked);
  if (offer.offer === "nothing") {
    tabs.settle(id);
    return null;
  }
  const where = await destinations();
  let { username } = submitted;
  if (offer.offer === "update") {
    // An update never moves the login, so only its own folder is shown.
    const login = (await host.request({ do: "logins_for", origin }, "logins")).find((l) => l.item === offer.item);
    where.folder = login?.folder ?? null;
    // A form that only asks for passwords: the match says whose they are.
    username ||= login?.username ?? "";
  }
  // Folders and the offer must be of the vault the card names.
  sameVault(asked);
  return { id, kind: offer.offer, origin, username, vault, ...where };
}

/**
 * What this document should offer to save, if anything. The card is of the
 * origin that was captured, and a page of another site learns nothing.
 */
async function card(target: Target, signIn: boolean, login: boolean): Promise<Card | Waiting | null> {
  const submitted = tabs.get(target.tab, "submitted");
  const click = tabs.get(target.tab, "sso");
  // A login, a guess, or a click on a provider, waits until the page stops
  // asking who the user is: it may just have refused them. A submitted sign-up
  // does not: many of those end on the sign-in page.
  const held = submitted && ((submitted.form === "login" && login) || (!submitted.sure && signIn));
  const newer = submitted && !submitted.sure && click && click.id > submitted.id;
  if (submitted && !newer) {
    const here = await sameSite(submitted.origin, target.origin);
    // Another site: the sign-in went on, so our own popup may offer it.
    tabs.note(target.tab, { held: here && held === true });
    if (here && held) return { waiting: true };
    if (here) {
      const card = await loginCard(submitted);
      if (card) tabs.note(target.tab, { shown: true });
      return card;
    }
  }
  if (!click || !(await sameSite(click.origin, target.origin))) return null;
  if (signIn) return { waiting: true };
  const asked = epoch;
  const vault = cardVault();
  const { id, origin, provider } = click;
  const offer = await host.request({ do: "check_sso", origin, provider }, "sso_offer");
  sameVault(asked);
  if (!offer.offer) {
    tabs.settle(id);
    return null;
  }
  const where = await destinations();
  sameVault(asked);
  return { id, kind: "sso", origin, username: "", provider, accounts: offer.accounts.slice(0, 8), vault, ...where };
}

/** What the popup shows for the tab in front, whatever page it is on. */
async function pending(): Promise<Card | null> {
  if (status !== "unlocked") return null;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const submitted = tab?.id === undefined ? undefined : tabs.get(tab.id, "submitted");
  if (!offerable(submitted) || (await off(tab!.id!))) return null;
  return loginCard(submitted);
}

const NOTHING: Done = { ok: false, message: "There is nothing to save any more." };

/** The popup's Save: the card there says which of the two it will be. */
async function savePending(id: number, folder: string | null): Promise<Done> {
  const at = tabs.find(id);
  const submitted = at?.key === "submitted" ? tabs.get(at.tab, "submitted") : undefined;
  if (!at || !submitted) return NOTHING;
  if (await off(at.tab)) return OFF;
  const offer = await checkLogin(submitted);
  if (offer.offer === "save") await save(submitted, folder);
  else if (offer.offer === "update") {
    const { origin, password } = submitted;
    await host.request({ do: "update", item: offer.item, origin, password }, "id");
  }
  settlePending(id, at.tab);
  return { ok: true };
}

/** Answered in the popup, so the page's card goes too. */
function settlePending(id: number, tab: number): void {
  tabs.settle(id);
  chrome.tabs.sendMessage(tab, { do: "close" } satisfies DocumentMessage, { frameId: 0 }).catch(() => undefined);
}

const PROVIDERS: SsoProvider[] = [
  "google", "github", "apple", "microsoft", "facebook", "x", "linkedin",
  "gitlab", "bitbucket", "discord", "slack", "amazon", "custom",
];

/** Only the known fields, with a length the daemon takes; null if misshapen. */
function passwordOptions(o: PasswordOptions): PasswordOptions | null {
  if (typeof o !== "object" || !o || !Number.isInteger(o.length)) return null;
  const { lowercase, uppercase, digits, symbols, avoid_ambiguous } = o;
  if ([lowercase, uppercase, digits, symbols, avoid_ambiguous].some((b) => typeof b !== "boolean")) return null;
  const length = Math.min(128, Math.max(8, o.length));
  return { length, lowercase, uppercase, digits, symbols, avoid_ambiguous };
}

/**
 * The content script caps what it sends, but a page process that was taken over
 * can send anything: nothing oversized or unknown is kept or reaches the host.
 */
function acceptable(msg: PageMessage): boolean {
  const folder = (f: unknown) => f === null || fits(f, MAX_FOLDER_ID);
  switch (msg.page) {
    case "username":
      return fits(msg.username, MAX_USERNAME);
    case "submitted":
      return fits(msg.username, MAX_USERNAME) && fits(msg.password, MAX_PASSWORD) && typeof msg.sure === "boolean" && ["login", "signup", "change"].includes(msg.form);
    case "generate":
      return msg.symbols === null || fits(msg.symbols, MAX_SYMBOLS);
    case "save":
      return folder(msg.folder);
    case "sso_click":
      return PROVIDERS.includes(msg.provider);
    case "sso_save":
      return fits(msg.account, MAX_ACCOUNT) && folder(msg.folder);
    default:
      return true;
  }
}

/**
 * The login or click behind the card `id`, only for a page of its own site in
 * its own tab: ids are small numbers, and a page could name any.
 */
async function answered(target: Target, id: number) {
  const at = tabs.find(id);
  if (at?.tab !== target.tab) return {};
  const submitted = at.key === "submitted" ? tabs.get(at.tab, "submitted") : undefined;
  const click = at.key === "sso" ? tabs.get(at.tab, "sso") : undefined;
  const { origin } = (submitted ?? click)!;
  return (await sameSite(origin, target.origin)) ? { submitted, click, origin } : {};
}

async function answerPage(msg: PageMessage, target: Target, sender: chrome.runtime.MessageSender): Promise<unknown> {
  const { tab, origin } = target;
  if (!acceptable(msg)) return { ok: false, message: "That is too long to save." } satisfies Done;
  switch (msg.page) {
    case "suggest": {
      const found = await suggest(target);
      if (found.state === "ready" && found.logins.some((l) => l.rank === "exact" && !l.icon)) learnIcon(target, sender);
      return found;
    }
    case "sso_logins": {
      if ((await current()) !== "unlocked") return [];
      const asked = epoch;
      const logins = await loginsFor(target.origin);
      sameVault(asked);
      // Nobody asked for it, so the page's process gets no other names.
      return logins.filter((l) => !l.has_password && l.sso.length);
    }
    case "unlock":
      return { ok: await unlock() } satisfies Done;
    case "fill":
      if (msg.link && !(await mayLink(target, msg.item))) {
        return { ok: false, message: "This login is not saved for this site." } satisfies Done;
      }
      return fill(target, msg.item, msg.link, msg.usernameOnly);
    case "generate": {
      const options = passwordOptions(msg.options);
      if (!options) return { ok: false, message: "Could not make a password." } satisfies Done;
      const password = await host.request({ do: "generate", options, symbols: msg.symbols }, "secret");
      if (await off(tab)) return OFF;
      await send(target, { do: "fill_new", password });
      return { ok: true } satisfies Done;
    }
    case "username": {
      const chosen = tabs.get(tab, "chosen");
      // The same name keeps the picked login first on the next step.
      tabs.set(tab, "chosen", chosen?.username === msg.username ? chosen : { origin, username: msg.username });
      return { ok: true } satisfies Done;
    }
    case "submitted": {
      // A username from an earlier step names the account.
      const chosen = msg.username ? undefined : tabs.get(tab, "chosen");
      const username = chosen && (await sameSite(chosen.origin, origin)) ? chosen.username : msg.username;
      // The user chose a password here, so a pending click is stale. Not one on
      // another site: this may be the provider asking for its own password.
      const click = tabs.get(tab, "sso");
      if (click && (await sameSite(click.origin, origin))) tabs.delete(tab, "sso");
      const { password, sure, form } = msg;
      tabs.capture(tab, { origin, username, password, sure, form });
      return { ok: true } satisfies Done;
    }
    case "gave_up": {
      const refused = tabs.get(tab, "submitted");
      if (refused?.form === "login" && refused.held && refused.origin === origin) tabs.settle(refused.id);
      return { ok: true } satisfies Done;
    }
    case "card":
      return (await current()) === "unlocked" ? card(target, msg.signIn, msg.login) : null;
    case "save": {
      const { submitted } = await answered(target, msg.id);
      if (!submitted) break;
      await save(submitted, msg.folder);
      learnIcon({ ...target, origin: submitted.origin }, sender);
      tabs.settle(msg.id);
      return { ok: true } satisfies Done;
    }
    case "update": {
      const { submitted } = await answered(target, msg.id);
      if (!submitted) break;
      // Asked again: the item id never comes from the page.
      const offer = await checkLogin(submitted);
      if (offer.offer !== "update") break;
      const { password } = submitted;
      await host.request({ do: "update", item: offer.item, origin: submitted.origin, password }, "id");
      tabs.settle(msg.id);
      return { ok: true } satisfies Done;
    }
    case "sso_click":
      tabs.clicked(tab, origin, msg.provider);
      return { ok: true } satisfies Done;
    case "sso_save": {
      const { click } = await answered(target, msg.id);
      if (!click) break;
      await host.request(
        {
          do: "save_sso",
          origin: click.origin,
          provider: click.provider,
          account: msg.account,
          folder: msg.folder ?? "",
        },
        "id",
      );
      learnIcon({ ...target, origin: click.origin }, sender);
      tabs.settle(msg.id);
      return { ok: true } satisfies Done;
    }
    case "never": {
      // The captured login may be gone (a restarted worker, 30 minutes), and the
      // answer still counts: then for the page it was given on.
      const found = { origin, ...(await answered(target, msg.id)) };
      await host.request({ do: "never", origin: found.origin }, "done");
      for (const key of ["submitted", "sso"] as const) {
        if (tabs.get(tab, key)?.origin === found.origin) tabs.delete(tab, key);
      }
      return { ok: true } satisfies Done;
    }
    case "dismiss": {
      if (!(await answered(target, msg.id)).origin) break;
      tabs.settle(msg.id);
      return { ok: true } satisfies Done;
    }
    case "shortcut":
      await fillBest(target);
      return { ok: true } satisfies Done;
  }
  return NOTHING;
}

/** What a page is told where it is not served. `controlled`: and why. */
function refusal(msg: PageMessage, controlled: boolean): unknown {
  switch (msg.page) {
    case "suggest":
      return { state: controlled ? "controlled" : "none" } satisfies Suggestions;
    case "sso_logins":
      return [];
    case "card":
      return null;
    default:
      return controlled ? OFF : ({ ok: false } satisfies Done);
  }
}

/**
 * One page message, unless the tab is Voult's own sign-in window or a program
 * controls it. `seen` was asked when the message came, since some tools are
 * attached only for a moment.
 */
async function serve(
  msg: PageMessage,
  target: Target,
  sender: chrome.runtime.MessageSender,
  seen: Promise<boolean>,
): Promise<unknown> {
  await signIn.opened();
  // What Voult fills there itself is not offered for saving.
  if (signIn.driving(target.tab)) return refusal(msg, false);
  if ((await seen) || (await off(target.tab))) {
    // The page asks for suggestions, and gets the line that says why not.
    if (msg.page === "shortcut") await send(target, { do: "choose" });
    return refusal(msg, true);
  }
  const reply = await answerPage(msg, target, sender);
  // Putting it on the page is the action, and getting here took a while.
  return SHOWS.has(msg.page) && (await off(target.tab)) ? refusal(msg, true) : reply;
}

/** The shortcut: fills the best match into the page the keys were pressed on. */
async function fillBest(target: Target): Promise<void> {
  const now = await current();
  if (now !== "unlocked" && !(now === "locked" && (await unlock()))) return;
  const asked = epoch;
  const logins = await loginsFor(target.origin);
  sameVault(asked);
  const chosen = tabs.get(target.tab, "chosen")?.item;
  const exact = logins.filter((l) => l.rank === "exact" && l.has_password);
  // Only an unambiguous exact match fills by itself.
  const pick = exact.find((l) => l.item === chosen) ?? (exact.length === 1 ? exact[0] : undefined);
  if (pick) await fill(target, pick.item, false, false);
  else if (logins.length) await send(target, { do: "choose" });
}

async function popupStatus(): Promise<PopupStatus> {
  const folder = await folderFilter();
  return { status, clearSeconds, folder, vaults, selected, controlled: browserControlled };
}

async function search(text: string): Promise<Login[]> {
  const items: Login[] = [];
  for (let page = 0; page < MAX_PAGES; page++) {
    const reply = await host.request({ do: "search", text, page }, "search");
    items.push(...reply.items);
    if (!reply.more) break;
  }
  return items;
}

async function answerPopup(msg: PopupMessage): Promise<unknown> {
  switch (msg.popup) {
    case "status":
      await current();
      break;
    case "read":
      break;
    case "start": {
      const done = new Promise<void>((resolve) => {
        started = resolve;
        setTimeout(resolve, START_WAIT);
      });
      host.start();
      await done;
      started = null;
      break;
    }
    case "retry":
      // The sign-in belongs to the connection that is dropped.
      signIn.abort();
      host.reopen();
      await greeting;
      break;
    case "unlock":
      await unlock();
      break;
    case "switch":
      await switchVault(msg.vault);
      break;
    case "open_app":
      await host.request({ do: "open_app" }, "done");
      break;
    case "lock":
      await host.request({ do: "lock" }, "done");
      await readState();
      break;
    case "folder":
      if (msg.folder === null) await chrome.storage.session.remove("folder");
      else await chrome.storage.session.set({ folder: msg.folder });
      break;
    case "list": {
      const asked = epoch;
      const target = await activeTarget();
      const [items, folders, matches] = await Promise.all([
        search(msg.text),
        host.request({ do: "folders" }, "folders"),
        target ? host.request({ do: "logins_for", origin: target.origin }, "logins") : [],
      ]);
      const controlled = target ? await off(target.tab) : false;
      sameVault(asked);
      return { items, folders: folders.folders, matches, origin: target?.origin ?? null, controlled } satisfies PopupList;
    }
    case "icons": {
      const asked = epoch;
      const icons: Record<string, string> = {};
      for (let i = 0; i < msg.origins.length; i += ICONS) {
        const origins = msg.origins.slice(i, i + ICONS);
        Object.assign(icons, await host.request({ do: "icons", origins }, "icons"));
      }
      sameVault(asked);
      return icons;
    }
    case "reveal": {
      const asked = epoch;
      const password = await host.request({ do: "reveal", item: msg.item, field: "password" }, "secret");
      sameVault(asked);
      return { password };
    }
    case "copied":
      await host.request({ do: "copied", text: msg.text }, "done");
      return { ok: true } satisfies Done;
    case "fill": {
      const target = await activeTarget();
      return target
        ? fill(target, msg.item, msg.link, false)
        : ({ ok: false, message: "Voult cannot fill this page." } satisfies Done);
    }
    case "pending":
      return pending();
    case "pending_save":
      return savePending(msg.id, msg.folder);
    case "pending_dismiss": {
      const at = tabs.find(msg.id);
      if (!at) return NOTHING;
      if (await off(at.tab)) return OFF;
      settlePending(msg.id, at.tab);
      return { ok: true } satisfies Done;
    }
    case "highlight": {
      const target = await activeTarget();
      if (target && (await off(target.tab))) return OFF;
      if (target) await send(target, { do: "highlight", provider: msg.provider });
      return { ok: true } satisfies Done;
    }
  }
  return popupStatus();
}

chrome.runtime.onMessage.addListener((msg: PageMessage | PopupMessage, sender, respond) => {
  if (sender.id !== chrome.runtime.id || typeof msg !== "object") return false;
  let answer: Promise<unknown>;
  if ("popup" in msg) {
    // Listing, revealing and searching are for our own pages only.
    if (!sender.url?.startsWith(chrome.runtime.getURL(""))) return false;
    // These report on the connection, or repair it.
    const own = msg.popup === "status" || msg.popup === "read" || msg.popup === "start" || msg.popup === "retry";
    answer = own ? answerPopup(msg) : ready().then(() => answerPopup(msg));
  } else {
    // Top documents only, with the origin Chrome reports ("null" when sandboxed).
    const tab = sender.tab?.id;
    if (tab === undefined || sender.frameId !== 0 || !sender.documentId) return false;
    if (!sender.origin || !isWeb(sender.origin)) return false;
    const target = { tab, documentId: sender.documentId, origin: sender.origin };
    if (msg.page === "signin") {
      answer = signIn.document(tab, target.documentId, target.origin).then(() => true);
    } else {
      // Asked at once, while a tool that attached for this action still is.
      const seen = control.controlled(tab);
      answer = ready().then(() => serve(msg, target, sender, seen));
    }
  }
  answer.then(respond, (e: unknown) => {
    note(e);
    respond(
      "page" in msg && msg.page === "suggest"
        ? ({ state: "none" } satisfies Suggestions)
        : "page" in msg && (msg.page === "card" || msg.page === "sso_logins")
          ? null
          : { ok: false, message: e instanceof HostError ? e.message : "Something went wrong. Try again." },
    );
  });
  return true;
});

// The page answers with a message of its own, so the document and origin come
// from Chrome's sender data. Asking for them with `scripting` here can fail: the
// page may not yet know of the `activeTab` grant this key press gave.
chrome.commands.onCommand.addListener((command, tab) => {
  if (command !== "fill-best-match" || tab?.id === undefined) return;
  chrome.tabs
    .sendMessage(tab.id, { do: "shortcut" } satisfies DocumentMessage, { frameId: 0 })
    // A page Voult does not run on.
    .catch(() => undefined);
});

chrome.tabs.onCreated.addListener(({ id, openerTabId }) => {
  if (id !== undefined && openerTabId !== undefined) openers.set(id, openerTabId);
});

// Chrome drops a tab's badge when it navigates.
chrome.tabs.onUpdated.addListener((tab) => {
  if (offerable(tabs.get(tab, "submitted"))) badge(tab);
});

// A sign-up in a window that closes itself is offered in the one that opened it.
chrome.tabs.onRemoved.addListener(async (tab) => {
  signIn.tabRemoved(tab);
  void control.forget(tab);
  const closed = tabs.closeTab(tab);
  const opener = openers.get(tab);
  openers.delete(tab);
  if (opener === undefined || (!closed.submitted && !closed.sso)) return;
  if (!(await chrome.tabs.get(opener).catch(() => null))) return;
  if (tabs.adopt(opener, closed)) {
    chrome.tabs.sendMessage(opener, { do: "card" } satisfies DocumentMessage, { frameId: 0 }).catch(() => undefined);
  }
});

host.open();
