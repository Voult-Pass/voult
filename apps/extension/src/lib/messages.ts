// chrome.runtime messages: page scripts and the popup to the worker, and the
// worker to one document. Types only, so the content script stays import-free.

import type { FolderRow, ItemId, Login, SsoProvider, VaultId, VaultName } from "../background/protocol.ts";

export type Status =
  | "connecting"
  | "host_missing"
  | "daemon_down"
  | "needs_approval"
  | "no_vault"
  | "removed"
  | "locked"
  | "unlocked";

/** From a page. The origin is never part of it: the worker takes Chrome's. */
export type PageMessage =
  | { page: "suggest" }
  | { page: "unlock" }
  /** `usernameOnly` when the page has no password field yet. */
  | { page: "fill"; item: ItemId; link: boolean; usernameOnly: boolean }
  | { page: "generate" }
  /** A username-only step was submitted. */
  | { page: "username"; username: string }
  | { page: "submitted"; username: string; password: string }
  /** Is there a card to show? `midChoice`: still on a sign-in form. */
  | { page: "card"; midChoice: boolean }
  | { page: "save"; folder: string | null }
  | { page: "update" }
  | { page: "sso_click"; provider: SsoProvider }
  | { page: "sso_save"; account: string; folder: string | null }
  | { page: "never" }
  | { page: "dismiss" }
  /** The shortcut was pressed on this page. */
  | { page: "shortcut" };

export type Suggestions =
  | { state: "none" }
  | { state: "locked" }
  | { state: "ready"; logins: Login[] };

export interface Card {
  kind: "save" | "update" | "sso";
  origin: string;
  username: string;
  folders: FolderRow[];
  /** Preselected destination; null is Unfiled. */
  folder: string | null;
  provider?: SsoProvider;
  accounts?: string[];
  /** The vault it would be saved to; only when there is more than one. */
  vault?: string;
}

export interface Done {
  ok: boolean;
  /** What to tell the user when not ok. */
  message?: string;
}

/** Worker to one document, addressed by its `documentId`. */
export type DocumentMessage =
  | { do: "ping" }
  | { do: "fill"; username: string; password: string | null }
  | { do: "fill_new"; password: string }
  | { do: "highlight"; provider: SsoProvider }
  /** Show suggestions on the first login field. */
  | { do: "choose" }
  /** The shortcut was pressed: the page asks for the fill itself. */
  | { do: "shortcut" }
  | { do: "card" }
  /** Voult locked: take its names off the page. */
  | { do: "close" };

export type PopupMessage =
  /** Connects if needed. */
  | { popup: "status" }
  /** What the worker knows now, without talking to the daemon. */
  | { popup: "read" }
  | { popup: "start" }
  | { popup: "retry" }
  | { popup: "unlock" }
  /** From our own pages only, like every popup message. */
  | { popup: "switch"; vault: VaultId }
  | { popup: "open_app" }
  | { popup: "lock" }
  | { popup: "list"; text: string }
  /** The kept icons of these origins. */
  | { popup: "icons"; origins: string[] }
  | { popup: "folder"; folder: string | null }
  | { popup: "reveal"; item: ItemId }
  | { popup: "copied"; text: string }
  | { popup: "fill"; item: ItemId; link: boolean }
  | { popup: "highlight"; provider: SsoProvider };

export interface PopupStatus {
  status: Status;
  clearSeconds: number;
  folder: string | null;
  vaults: VaultName[];
  selected: VaultId | null;
}

export interface PopupList {
  items: Login[];
  folders: FolderRow[];
  /** For the current tab, with ranks. */
  matches: Login[];
  /** The current tab's origin, when Voult can act on it. */
  origin: string | null;
}

/** Worker to the popup. */
export const CHANGED = "voult-changed";
