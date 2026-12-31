// chrome.runtime messages: page scripts and the popup to the worker, and the
// worker to one document. Types only, so the content script stays import-free.

import type { FolderRow, ItemId, Login, PasswordOptions, SsoProvider, VaultId, VaultName } from "../background/protocol.ts";

export type Status =
  | "connecting"
  | "host_missing"
  | "daemon_down"
  | "needs_approval"
  | "no_vault"
  | "removed"
  | "locked"
  | "unlocked";

export type CapturedForm = "login" | "signup" | "change";

/** From a page. The origin is never part of it: the worker takes Chrome's. */
export type PageMessage =
  | { page: "suggest" }
  /**
   * The saved provider sign-ins, asked by a page with such buttons without the
   * user doing anything: `Login[]`, never with one that has a password.
   */
  | { page: "sso_logins" }
  | { page: "unlock" }
  /** `usernameOnly` when the page has no password field yet. */
  | { page: "fill"; item: ItemId; link: boolean; usernameOnly: boolean }
  | { page: "generate"; options: PasswordOptions; symbols: string | null }
  /** A username-only step was submitted. */
  | { page: "username"; username: string }
  /**
   * `sure`: a form was submitted. Otherwise a guess: a button or Enter with a
   * password typed, or the page leaving. `form`: what it was typed into.
   */
  | { page: "submitted"; username: string; password: string; sure: boolean; form: CapturedForm }
  /**
   * Is there a card to show? `signIn`: the page still offers to sign in or up;
   * `login`: with a sign-in form of its own, or for a forgotten password.
   */
  | { page: "card"; signIn: boolean; login: boolean }
  /** The user left a sign-in form that did not let them in. */
  | { page: "gave_up" }
  /** `id` is the card's: an answer to an older card does nothing. */
  | { page: "save"; id: number; folder: string | null }
  | { page: "update"; id: number }
  | { page: "sso_click"; provider: SsoProvider }
  | { page: "sso_save"; id: number; account: string; folder: string | null }
  | { page: "never"; id: number }
  | { page: "dismiss"; id: number }
  /** The shortcut was pressed on this page. */
  | { page: "shortcut" }
  /**
   * This document has loaded. It matters only in Voult's own sign-in window,
   * which the worker tells apart by the tab; then it asks with `signin_look`.
   */
  | { page: "signin" };

export type Suggestions =
  /** A program controls this tab: the page shows one line, which cannot be pressed. */
  | { state: "controlled" }
  | { state: "none" }
  | { state: "locked" }
  | { state: "ready"; logins: Login[] };

export interface Card {
  /** Of what was captured; sent back with the answer. */
  id: number;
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

/** Something is held until the page stops asking who the user is. */
export interface Waiting {
  waiting: true;
}

export interface Done {
  ok: boolean;
  /** What to tell the user when not ok. */
  message?: string;
  /** Refused because a program controls the tab. */
  off?: boolean;
}

/** What a page in Voult's sign-in window holds, as the worker asks. */
export interface SignInSeen {
  /** A sign-in form that can be filled: with a password field, or only a name. */
  form: "password" | "name" | null;
  /** What was filled is still drawn, disabled or not. */
  still: boolean;
  /** A field for a code, or words that ask the user to confirm elsewhere. */
  code: boolean;
  captcha: boolean;
  /** A form that sets a new password. */
  change: boolean;
  /** It looks like a sign-in Voult does not fill: provider buttons and the like. */
  other: boolean;
}

/** `filled`: the values are in, but there was no button to press. */
export interface SignInFilled {
  result: "pressed" | "filled" | "nothing";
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
  | { do: "close" }
  /** The three of Voult's sign-in window. Answered with `SignInSeen`. */
  | { do: "signin_look" }
  /** Fill and press the form's button; `password` is empty on a name-only step. Answered with `SignInFilled`. */
  | { do: "signin_fill"; username: string; password: string }
  /** The site refused: empty the password field. */
  | { do: "signin_clear" };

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
  | { popup: "highlight"; provider: SsoProvider }
  /** The login waiting to be saved from the active tab: `Card | null`. */
  | { popup: "pending" }
  | { popup: "pending_save"; id: number; folder: string | null }
  | { popup: "pending_dismiss"; id: number };

export interface PopupStatus {
  status: Status;
  clearSeconds: number;
  folder: string | null;
  vaults: VaultName[];
  selected: VaultId | null;
  /** A program controls the whole browser: only unlock and lock are offered. */
  controlled: boolean;
}

export interface PopupList {
  items: Login[];
  folders: FolderRow[];
  /** For the current tab, with ranks. */
  matches: Login[];
  /** The current tab's origin, when Voult can act on it. */
  origin: string | null;
  /** A program controls the current tab: nothing is filled there. */
  controlled: boolean;
}

/** Worker to the popup. */
export const CHANGED = "voult-changed";
