// The wire format, mirroring `crates/voult-proto` (browser.rs, lib.rs) as serde
// writes it. Change the Rust first; nothing here may invent a field.

export type ItemId = string; // lowercase hex
export type Rank = "exact" | "related";
export type SsoProvider =
  | "google" | "github" | "apple" | "microsoft" | "facebook" | "x" | "linkedin"
  | "gitlab" | "bitbucket" | "discord" | "slack" | "amazon" | "custom";

export interface SsoSignIn {
  provider: SsoProvider;
  account: string;
}

export type VaultId = string; // lowercase hex

export interface VaultName {
  id: VaultId;
  name: string;
}

export interface Login {
  item: ItemId;
  title: string;
  username: string;
  rank: Rank | null;
  address: string;
  has_password: boolean;
  sso: SsoSignIn[];
  /** The origin to ask `icons` for; null when no icon is kept. */
  icon: string | null;
  folder: string | null;
}

export interface FolderRow {
  id: string;
  name: string;
  count: number;
}

/** `voult_core::generator::Options`. */
export interface PasswordOptions {
  length: number;
  lowercase: boolean;
  uppercase: boolean;
  digits: boolean;
  symbols: boolean;
  avoid_ambiguous: boolean;
}

export type Request =
  | { do: "connect"; secret: string; browser: string }
  | { do: "state" }
  | { do: "request_unlock" }
  /** Selects another vault, which locks this one, then asks for its password. */
  | { do: "switch_vault"; vault: VaultId }
  | { do: "logins_for"; origin: string }
  | { do: "fill"; item: ItemId; origin: string }
  | { do: "link_origin"; item: ItemId; origin: string }
  | { do: "search"; text: string; page: number }
  | { do: "reveal"; item: ItemId; field: string }
  | { do: "check_login"; origin: string; username: string; password: string }
  | {
      do: "save";
      origin: string;
      username: string;
      password: string;
      title: string | null;
      folder: string | null;
    }
  | { do: "update"; item: ItemId; origin: string; password: string }
  | { do: "check_sso"; origin: string; provider: SsoProvider }
  | {
      do: "save_sso";
      origin: string;
      provider: SsoProvider;
      account: string;
      folder: string | null;
    }
  | { do: "never"; origin: string }
  | { do: "missing_icons" }
  | { do: "save_icons"; icons: Record<string, string> }
  | { do: "icons"; origins: string[] }
  | { do: "folders" }
  /** `symbols`: the only symbols allowed, null for the usual set. */
  | { do: "generate"; options: PasswordOptions; symbols: string | null }
  /** Whether the page `page` is of the same site as `origin`. */
  | { do: "same_site"; origin: string; page: string }
  | { do: "copied"; text: string }
  | { do: "open_app" }
  | { do: "lock" }
  /** After `sign_in_waiting`: the sign-in this browser was chosen for, once. */
  | { do: "sign_in_task" }
  /**
   * The login the user chose, for the page Voult's own window is on. With
   * `password` the password, which is given once; without, it is empty.
   */
  | { do: "sign_in_step"; id: string; origin: string; password: boolean }
  | { do: "sign_in_report"; id: string; state: SignInState };

export type SignInState = "working" | "person_needed" | "signed_in" | "no_form" | "controlled" | "closed";

export interface SignInTask {
  id: string;
  /** The page with the form. */
  url: string;
}

export type DaemonState = "needs_approval" | "no_vault" | "removed" | "locked" | "unlocked";

export type SaveOffer =
  | { offer: "nothing" }
  | { offer: "save" }
  | { offer: "update"; item: ItemId; title: string };

/** The `with` of each reply, by the request that earns it. */
export interface Replies {
  state: {
    state: DaemonState;
    clear_clipboard_seconds: number;
    /** Empty, like `selected` null, until this browser is approved. */
    vaults: VaultName[];
    /** Null also while a new vault is being added in the app. */
    selected: VaultId | null;
    /**
     * A program controls the whole browser, so it gets nothing but this,
     * `request_unlock`, `switch_vault`, `lock` and `open_app`.
     */
    controlled: boolean;
  };
  logins: Login[];
  credentials: { username: string; password: string };
  search: { items: Login[]; more: boolean };
  secret: string;
  same_site: boolean;
  save_offer: SaveOffer;
  sso_offer: { offer: boolean; accounts: string[] };
  folders: { folders: FolderRow[]; default: string | null };
  id: ItemId;
  origins: string[];
  /** PNGs in base64, by origin. */
  icons: Record<string, string>;
  sign_in_task: SignInTask | null;
}

export type Reply = { is: "done" } | { [K in keyof Replies]: { is: K; with: Replies[K] } }[keyof Replies];

export type ErrorCode =
  | "protocol" | "forbidden" | "no_vault" | "vault_exists" | "locked" | "wrong_password"
  | "not_member" | "not_found" | "invalid" | "needs_approval" | "recovery_file"
  | "sign_in" | "offline" | "busy" | "storage" | "internal";

export type DaemonEvent =
  | "locked" | "unlocked" | "vault_changed" | "vault_selected" | "browser_approved" | "sign_in_waiting";

export type ServerMessage =
  | { reply: { id: number; result: { Ok: Reply } | { Err: { code: ErrorCode; message: string } } } }
  | { event: { event: DaemonEvent } };

/** Messages of the native host itself, not of the daemon. */
export type HostControl = { host: "daemon_down" } | { host: "connected" };
