// Small pure helpers for the popup and the worker. Content scripts keep their
// own copy of what they need, because they must stay one import-free file.

import type { Login, SsoProvider, VaultId, VaultName } from "../background/protocol.ts";

export const UNFILED = "unfiled";

/** Said wherever Voult refuses a tab. `content/content.ts` has its own copy. */
export const OFF_TAB = "Voult is off here: a program controls this tab, or developer tools are open.";
/** Said in the popup when the daemon finds the whole browser controlled. */
export const OFF_BROWSER = "A program controls this whole browser, so Voult stays closed here. Restart Chrome normally.";

/**
 * Text from a vault or a page as it may be put on screen: without the bidi
 * controls, which reorder what follows (`...\u202Egpj.exe` reads as `...exe.jpg`).
 * Right-to-left letters need none of them. What is copied or filled is untouched.
 */
export function shown(text: string): string {
  return text.replace(/[\u202A-\u202E\u2066-\u2069\u200E\u200F\u061C]/g, "");
}

/** The selected vault's name, or null while there is none to name. */
export function vaultName(vaults: VaultName[], selected: VaultId | null): string | null {
  const name = vaults.find((v) => v.id === selected)?.name;
  return name === undefined ? null : shown(name);
}

export function providerLabel(provider: SsoProvider): string {
  return {
    google: "Google",
    github: "GitHub",
    apple: "Apple",
    microsoft: "Microsoft",
    facebook: "Facebook",
    x: "X",
    linkedin: "LinkedIn",
    gitlab: "GitLab",
    bitbucket: "Bitbucket",
    discord: "Discord",
    slack: "Slack",
    amazon: "Amazon",
    custom: "SSO",
  }[provider];
}

/** `https://www.github.com/login` -> `github.com`. */
export function hostOf(address: string): string {
  try {
    return new URL(address).host.replace(/^www\./, "");
  } catch {
    return shown(address);
  }
}

/** What identifies a row: the account, never blank. */
export function accountOf(login: Pick<Login, "username" | "sso">): string {
  if (login.username) return shown(login.username);
  const accounts = login.sso.map((s) => s.account).filter(Boolean);
  if (accounts.length) return shown(accounts.join(", "));
  if (login.sso.length) return `Sign in with ${login.sso.map((s) => providerLabel(s.provider)).join(", ")}`;
  return "No username";
}

/** `null` is all folders; `UNFILED` the logins in none. */
export function inFolder<T extends Pick<Login, "folder">>(logins: T[], folder: string | null): T[] {
  if (folder === null) return logins;
  return logins.filter((l) => (folder === UNFILED ? !l.folder : l.folder === folder));
}

/** A muted hue for the letter tile, derived from the title. */
export function hueOf(title: string): number {
  let hash = 0;
  for (const c of title) hash = (hash * 31 + c.codePointAt(0)!) >>> 0;
  return hash % 360;
}

export function copiedMessage(seconds: number): string {
  return seconds > 0 ? `Copied. Clears in ${seconds} s` : "Copied.";
}

export function browserName(brands: { brand: string }[]): string {
  const has = (name: string) => brands.some((b) => b.brand === name);
  if (has("Google Chrome")) return "Chrome";
  if (has("Brave")) return "Brave";
  if (has("Microsoft Edge")) return "Edge";
  if (has("Vivaldi")) return "Vivaldi";
  return "Chromium";
}
