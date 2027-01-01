// What the worker remembers per tab. Memory only: a captured password must
// never reach any storage area.

import type { CapturedForm } from "../lib/messages.ts";
import type { ItemId, SsoProvider } from "./protocol.ts";

/**
 * Who is signing in, from a username-only page until the password step: the
 * login picked there (its id, never its password) or the name that was typed.
 */
export interface Chosen {
  /** Where: it says nothing about who signs in on another site. */
  origin: string;
  item?: ItemId;
  username: string;
}

/** The related logins listed for one document: each may be filled there once. */
export interface Offered {
  documentId: string;
  items: ItemId[];
}

/** A captured login not yet saved or refused. Outlives a lock. */
export interface Submitted {
  /** Names it to the card that offers it. */
  id: number;
  origin: string;
  username: string;
  password: string;
  /** A form was submitted; otherwise it only looks as if the user signed in. */
  sure: boolean;
  form: CapturedForm;
  /** The page still asks to sign in, so it may just have refused this. */
  held: boolean;
  /** The user has seen it offered. */
  shown: boolean;
}

/** A "Continue with X" click waiting for the return trip. */
export interface SsoClick {
  id: number;
  origin: string;
  provider: SsoProvider;
}

interface Entries {
  chosen: Chosen;
  submitted: Submitted;
  sso: SsoClick;
  offered: Offered;
}

export const TTL: Record<keyof Entries, number> = {
  chosen: 5 * 60_000,
  submitted: 30 * 60_000,
  // Signing up at a provider, with its mail to confirm, takes a while.
  sso: 30 * 60_000,
  offered: 10 * 60_000,
};

/** What is waiting for an answer from the user. */
const PENDING = ["submitted", "sso"] as const;
export type Pending = (typeof PENDING)[number];

type Entry = { [K in keyof Entries]?: { value: Entries[K]; until: number } };

export class TabMemory {
  private tabs = new Map<number, Entry>();
  private now: () => number;
  private changed: (tab: number) => void;
  private ids = 0;

  /** `changed` hears of every captured login that comes or goes, expiry too. */
  constructor(now: () => number = Date.now, changed: (tab: number) => void = () => undefined) {
    this.now = now;
    this.changed = changed;
  }

  set<K extends keyof Entries>(tab: number, key: K, value: Entries[K]): void {
    this.prune();
    const entry = this.tabs.get(tab) ?? {};
    entry[key] = { value, until: this.now() + TTL[key] } as never;
    this.tabs.set(tab, entry);
    // Expired values must leave memory even if nothing reads them again.
    const timer: unknown = setTimeout(() => this.prune(), TTL[key] + 1_000);
    (timer as { unref?(): void }).unref?.(); // Node only: tests can exit
    if (key === "submitted") this.changed(tab);
  }

  get<K extends keyof Entries>(tab: number, key: K): Entries[K] | undefined {
    this.prune();
    return this.tabs.get(tab)?.[key]?.value as Entries[K] | undefined;
  }

  delete(tab: number, key: keyof Entries): void {
    const entry = this.tabs.get(tab);
    if (!entry?.[key]) return;
    delete entry[key];
    if (key === "submitted") this.changed(tab);
  }

  /**
   * Keeps a captured login. The same one again keeps its id, so the card that
   * is open stays good. A guess never takes the place of a form that was
   * submitted with another password, unless that was a login (it may have been
   * refused, and this the second try) or, for another site, was already offered.
   */
  capture(tab: number, login: Omit<Submitted, "id" | "held" | "shown">): void {
    const old = this.get(tab, "submitted");
    if (old?.sure && old.form !== "login" && !login.sure) {
      if (old.origin !== login.origin ? !old.shown : old.password !== login.password) return;
    }
    const same = old?.origin === login.origin && old.username === login.username && old.password === login.password;
    this.set(tab, "submitted", {
      ...login,
      id: same ? old.id : ++this.ids,
      sure: login.sure || (same && old.sure),
      held: login.form === "login",
      shown: same && old.shown,
    });
  }

  /** Notes what a page showed about the capture in `tab`. */
  note(tab: number, seen: Partial<Pick<Submitted, "held" | "shown">>): void {
    const entry = this.get(tab, "submitted");
    if (!entry) return;
    const { held, shown } = entry;
    Object.assign(entry, seen);
    if (entry.held !== held || entry.shown !== shown) this.changed(tab);
  }

  /** The same click again keeps its id, as above. */
  clicked(tab: number, origin: string, provider: SsoProvider): void {
    const old = this.get(tab, "sso");
    const same = old?.origin === origin && old.provider === provider;
    this.set(tab, "sso", { id: same ? old.id : ++this.ids, origin, provider });
  }

  /** Where the card with this id came from, if it still waits. */
  find(id: number): { tab: number; key: Pending } | undefined {
    this.prune();
    for (const [tab, entry] of this.tabs) {
      for (const key of PENDING) {
        if (entry[key]?.value.id === id) return { tab, key };
      }
    }
    return undefined;
  }

  /** Saved or refused. By id: what was captured since stays. */
  settle(id: number): void {
    const at = this.find(id);
    if (at) this.delete(at.tab, at.key);
  }

  /** Removes everything of a tab and hands back what still waits for an answer. */
  closeTab(tab: number): Entry {
    this.prune();
    const entry = this.tabs.get(tab);
    this.tabs.delete(tab);
    return { submitted: entry?.submitted, sso: entry?.sso };
  }

  /**
   * Gives a closed tab's waiting entries to `tab`, each unless it has its own
   * (a guess gives way to a submitted form). They expire when they would have.
   * True if anything moved.
   */
  adopt(tab: number, closed: Entry): boolean {
    this.prune();
    const entry = this.tabs.get(tab) ?? {};
    let moved = false;
    for (const key of PENDING) {
      const from = closed[key];
      if (!from || from.until <= this.now()) continue;
      const to = entry[key];
      const better = key === "submitted" && closed.submitted!.value.sure && !entry.submitted?.value.sure;
      if (to && !better) continue;
      entry[key] = from as never;
      moved = true;
    }
    if (moved) {
      this.tabs.set(tab, entry);
      this.changed(tab);
    }
    return moved;
  }

  /** Uses up the offer of `item` to this document, if there was one. */
  takeOffer(tab: number, documentId: string, item: ItemId): boolean {
    const offer = this.get(tab, "offered");
    const at = offer?.documentId === documentId ? offer.items.indexOf(item) : -1;
    if (at < 0) return false;
    offer!.items.splice(at, 1);
    return true;
  }

  /** On a lock: what was picked or offered no longer counts. */
  forgetChosen(): void {
    for (const entry of this.tabs.values()) {
      delete entry.chosen;
      delete entry.offered;
    }
  }

  /** Tabs with something to offer once Voult is unlocked. */
  waiting(): number[] {
    this.prune();
    return [...this.tabs].filter(([, e]) => e.submitted || e.sso).map(([tab]) => tab);
  }

  private prune(): void {
    const gone: number[] = [];
    for (const [tab, entry] of this.tabs) {
      for (const key of Object.keys(entry) as (keyof Entries)[]) {
        if (entry[key]!.until > this.now()) continue;
        delete entry[key];
        if (key === "submitted") gone.push(tab);
      }
      if (Object.keys(entry).length === 0) this.tabs.delete(tab);
    }
    // After the walk: the listener reads this memory again.
    for (const tab of gone) this.changed(tab);
  }
}
