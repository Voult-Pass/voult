// Signing in for an agent, in a window of Voult's own (plan `agent-access` 5.3).
// The daemon gives the task once; the worker opens the page, checks that nothing
// is attached to it, has the content script fill and press the form's button,
// and looks what came of it. The agent never sees any of it.
//
// The worker asks the page (`signin_look`) rather than the page telling: its own
// timers are not slowed in a window that is behind another one, and the clocks
// must outlast the page, which navigates.
//
// The task lives in this memory only, never the password. The open native port
// keeps the worker running while there is a task; if Chrome stops it anyway (a
// crash, an update), the window is simply the user's, and the daemon sees the
// connection go.

import { HostError } from "./host.ts";
import type { Replies, Request, SignInState, SignInTask } from "./protocol.ts";
import type { DocumentMessage, SignInFilled, SignInSeen } from "../lib/messages.ts";

/** How often the page is looked at. */
const TICK = 500;
/** A page that draws its form itself gets this long before it is filled. */
const DRAWN = 500;
/** How long a page may take to show a sign-in form. */
const FIND_WITHIN = 8_000;
/** A form still there this long after the press was refused. */
const REFUSED_AFTER = 5_000;
/** How long the form must stay away: a spinner or a redirect is not yet signed in. */
const SETTLE = 2_500;
/** A slow server, or a page that never answers: no longer waited for than this. */
const PATIENCE = 30_000;
/** What the user gets once the window is theirs. */
const PERSON_WAIT = 5 * 60_000;

interface Page {
  documentId: string;
  /** Chrome's `sender.origin`. */
  origin: string;
  since: number;
}

interface Task {
  id: string;
  /** Of the address the daemon gave. */
  origin: string;
  window: number;
  tab: number;
  /** `person`: the window is the user's, and only watched. */
  phase: "looking" | "filling" | "pressed" | "person";
  page: Page | null;
  opened: number;
  /** When the page last answered. */
  heard: number;
  /** Documents that were filled. */
  filled: Set<string>;
  /** The password is asked for once, whatever comes of it. */
  passwordAsked: boolean;
  pressed: { at: number; documentId: string } | null;
  /** Since when nothing on the page has asked who the user is. */
  clear: number | null;
  /** When the watching of the user's window ends. */
  until: number;
  /** A look is under way. Per task: a page that hangs must not stall the next one. */
  busy: boolean;
}

export interface SignInDeps {
  request<K extends "credentials" | "sign_in_task" | "done">(
    body: Request,
    expect: K,
  ): Promise<K extends keyof Replies ? Replies[K] : undefined>;
  /** Whether a program is attached to the tab now. */
  attached(tab: number): Promise<boolean>;
  sameSite(origin: string, page: string): Promise<boolean>;
  /** Whether the tab holds a login typed by the user that the vault does not have. */
  unsaved(tab: number): Promise<boolean>;
  /** The window is the user's now: the page may show its suggestions again. */
  handedOver(tab: number, documentId: string): void;
  note(error: unknown): void;
}

export class SignInRunner {
  private deps: SignInDeps;
  private task: Task | null = null;
  private opening: Promise<void> = Promise.resolve();
  private timer: ReturnType<typeof setInterval> | undefined;
  /** Goes up on a lock, a switch or a lost daemon: what was on its way is void. */
  private generation = 0;

  constructor(deps: SignInDeps) {
    this.deps = deps;
  }

  /** Asks for a waiting sign-in and starts it. */
  async ask(): Promise<void> {
    const generation = this.generation;
    let task: SignInTask | null;
    try {
      task = await this.deps.request({ do: "sign_in_task" }, "sign_in_task");
    } catch (e) {
      this.deps.note(e);
      return;
    }
    if (!task) return;
    const found = task;
    await (this.opening = this.opening.then(() => this.open(found, generation)).catch((e) => this.deps.note(e)));
  }

  /** Resolves once a window that is being opened is known. */
  opened(): Promise<void> {
    return this.opening;
  }

  /** Voult works this tab itself: page messages from it are not served. */
  driving(tab: number): boolean {
    return this.task?.tab === tab && this.task.phase !== "person";
  }

  /** A document of some tab has loaded. */
  async document(tab: number, documentId: string, origin: string): Promise<void> {
    await this.opening;
    const task = this.task;
    if (task?.tab !== tab) return;
    if (task.page?.documentId !== documentId) {
      task.page = { documentId, origin, since: Date.now() };
      task.clear = null;
    }
    if ((await this.deps.attached(tab)) && this.task === task) this.end("controlled", true);
  }

  tabRemoved(tab: number): void {
    if (this.task?.tab === tab) this.end("closed", false);
  }

  /** Voult locked, another vault was selected, or the daemon went away. */
  abort(): void {
    this.generation++;
    if (this.task) this.end("closed", this.task.phase !== "person");
  }

  private report(id: string, state: SignInState): void {
    console.info(`[voult] sign-in: ${state}`);
    void this.deps.request({ do: "sign_in_report", id, state }, "done").catch((e) => this.deps.note(e));
  }

  private async open({ id, url }: SignInTask, generation: number): Promise<void> {
    let address: URL;
    try {
      address = new URL(url);
    } catch {
      return this.report(id, "closed");
    }
    // The daemon checks this. Nothing but a web page is ever opened all the same.
    if (address.protocol !== "https:" && address.protocol !== "http:") return this.report(id, "closed");
    if (generation !== this.generation) return this.report(id, "closed");
    // One at a time.
    if (this.task) this.end("closed", this.task.phase !== "person");
    let window: chrome.windows.Window | undefined;
    try {
      window = await chrome.windows.create({ url: address.href, type: "popup", width: 480, height: 720, focused: true });
    } catch {
      console.warn("[voult] the sign-in window could not be opened");
    }
    const tab = window?.tabs?.[0]?.id;
    if (window?.id === undefined || tab === undefined || generation !== this.generation) {
      if (window?.id !== undefined) void chrome.windows.remove(window.id).catch(() => undefined);
      return this.report(id, "closed");
    }
    const now = Date.now();
    this.task = {
      id,
      origin: address.origin,
      window: window.id,
      tab,
      phase: "looking",
      page: null,
      opened: now,
      heard: now,
      filled: new Set(),
      passwordAsked: false,
      pressed: null,
      clear: null,
      until: 0,
      busy: false,
    };
    this.report(id, "working");
    this.timer = setInterval(() => void this.tick(), TICK);
    // Some tools attach to every new tab at once. Only "now" counts here: what
    // is remembered of other tabs and groups says nothing of a fresh window.
    const task = this.task;
    if ((await this.deps.attached(tab)) && this.task === task) this.end("controlled", true);
  }

  private end(state: SignInState, close: boolean): void {
    const task = this.task;
    if (!task) return;
    this.task = null;
    clearInterval(this.timer);
    this.report(task.id, state);
    if (close) void chrome.windows.remove(task.window).catch(() => undefined);
  }

  private async tick(): Promise<void> {
    const task = this.task;
    if (!task) return;
    if (task.phase === "person" && Date.now() >= task.until) return this.end("closed", false);
    if (task.busy) return;
    task.busy = true;
    try {
      await this.look(task);
    } catch (e) {
      this.deps.note(e);
    } finally {
      task.busy = false;
    }
  }

  private send(task: Task, documentId: string, message: DocumentMessage): Promise<unknown> {
    return chrome.tabs.sendMessage(task.tab, message, { documentId });
  }

  private async loading(task: Task): Promise<boolean> {
    return (await chrome.tabs.get(task.tab).catch(() => null))?.status === "loading";
  }

  private async look(task: Task): Promise<void> {
    if (task.phase === "filling") return;
    const page = task.page;
    const seen = page
      ? ((await this.send(task, page.documentId, { do: "signin_look" }).catch(() => null)) as SignInSeen | null)
      : null;
    // Ended, or the page changed while it was asked.
    if (this.task !== task || task.page !== page) return;
    const now = Date.now();
    if (!page || !seen) {
      // Navigating, or a page without our script.
      task.clear = null;
      if (task.phase !== "person" && now - task.heard >= PATIENCE) this.handOver(task);
      return;
    }
    task.heard = now;
    // The password may still stand in its field: also of a window that is the
    // user's by now.
    if (task.passwordAsked && seen.still && (await this.deps.attached(task.tab))) {
      await this.send(task, page.documentId, { do: "signin_clear" }).catch(() => undefined);
      if (this.task === task) this.end("controlled", true);
      return;
    }
    if (this.task !== task || task.page !== page) return;
    if (task.phase === "looking") await this.first(task, page, seen);
    else if (task.phase === "pressed") await this.after(task, page, seen);
    else await this.watch(task, page, seen);
  }

  /** Nothing was filled yet. */
  private async first(task: Task, page: Page, seen: SignInSeen): Promise<void> {
    const age = Date.now() - page.since;
    if (seen.form) {
      if (age >= DRAWN) await this.fill(task, page, seen.form);
      return;
    }
    // Redirect after redirect would start this wait anew for ever.
    if (age < FIND_WITHIN && Date.now() - task.opened < PATIENCE) return;
    if (seen.other || seen.code || seen.captcha || seen.change) this.handOver(task);
    else this.end("no_form", true);
  }

  /** The button was pressed: what came of it? */
  private async after(task: Task, page: Page, seen: SignInSeen): Promise<void> {
    const pressed = task.pressed!;
    const age = Date.now() - pressed.at;
    const shownFor = Date.now() - page.since;
    // A form posted to a slow server stays on screen while the tab loads.
    const loading = age < PATIENCE && (await this.loading(task));
    if (this.task !== task || task.page !== page) return;
    if (seen.form) {
      task.clear = null;
      if (seen.form === "password" && !task.passwordAsked) {
        // The second step, on its own page or drawn in the place of the first.
        if (Math.min(age, shownFor) >= DRAWN) await this.fill(task, page, "password");
      } else if (!task.filled.has(page.documentId)) {
        // Shown again after the page changed.
        if (shownFor >= SETTLE) await this.refused(task, page, seen);
      } else if (age >= REFUSED_AFTER && !loading) {
        await this.refused(task, page, seen);
      }
      return;
    }
    if (seen.code || seen.captcha || seen.change) return this.handOver(task);
    if (seen.still) {
      // Disabled while it sends, perhaps.
      task.clear = null;
      if (age >= PATIENCE) await this.refused(task, page, seen);
      return;
    }
    if (loading) {
      task.clear = null;
      return;
    }
    if (!task.passwordAsked) {
      // Only the name was given: nobody is signed in by that. A link by mail?
      if (age >= FIND_WITHIN) this.handOver(task);
      return;
    }
    task.clear ??= Date.now();
    if (Date.now() - task.clear >= SETTLE) this.end("signed_in", true);
  }

  /** The user's window: only waiting for it to be signed in. */
  private async watch(task: Task, page: Page, seen: SignInSeen): Promise<void> {
    const asks = seen.form || seen.still || seen.code || seen.captcha || seen.change || seen.other;
    if (asks || (await this.loading(task)) || !(await this.deps.sameSite(task.origin, page.origin))) {
      task.clear = null;
      return;
    }
    if (this.task !== task || task.page !== page) return;
    task.clear ??= Date.now();
    if (Date.now() - task.clear < SETTLE) return;
    // If they typed another password than the saved one, its card is still to come.
    const keep = await this.deps.unsaved(task.tab);
    if (this.task === task) this.end("signed_in", !keep);
  }

  private async fill(task: Task, page: Page, form: "password" | "name"): Promise<void> {
    const password = form === "password";
    // The password goes out once in all, the name once to a document.
    if (password ? task.passwordAsked : task.filled.has(page.documentId)) return;
    task.phase = "filling";
    if (password) task.passwordAsked = true;
    let credentials: Replies["credentials"];
    try {
      credentials = await this.deps.request(
        { do: "sign_in_step", id: task.id, origin: page.origin, password },
        "credentials",
      );
    } catch (e) {
      this.deps.note(e);
      if (this.task !== task) return;
      // Voult closed: nothing to hand over. Anything else (another address than
      // the login's, a second password) is for the user, with nothing filled.
      const gone = e instanceof HostError && ["locked", "disconnected", "offline"].includes(e.code);
      if (gone) this.end("closed", true);
      else this.handOver(task);
      return;
    }
    if (this.task !== task) return;
    // Again, right before the password goes to the page.
    if (await this.deps.attached(task.tab)) {
      if (this.task === task) this.end("controlled", true);
      return;
    }
    if (this.task !== task) return;
    task.filled.add(page.documentId);
    // By `documentId`: if that page is gone, Chrome delivers to nothing.
    const reply = (await this.send(task, page.documentId, {
      do: "signin_fill",
      username: credentials.username,
      password: credentials.password,
    }).catch(() => null)) as SignInFilled | null;
    if (this.task !== task) return;
    if (reply?.result !== "pressed") {
      console.warn("[voult] sign-in: the form could not be sent");
      return this.handOver(task);
    }
    task.phase = "pressed";
    task.pressed = { at: Date.now(), documentId: page.documentId };
    task.clear = null;
  }

  private async refused(task: Task, page: Page, seen: SignInSeen): Promise<void> {
    await this.send(task, page.documentId, { do: "signin_clear" }).catch(() => undefined);
    if (this.task !== task) return;
    // A puzzle or a code may be all that was missing.
    if (seen.captcha || seen.code) this.handOver(task);
    else this.end("closed", true);
  }

  private handOver(task: Task): void {
    task.phase = "person";
    task.until = Date.now() + PERSON_WAIT;
    task.clear = null;
    this.report(task.id, "person_needed");
    if (task.page) this.deps.handedOver(task.tab, task.page.documentId);
  }
}
