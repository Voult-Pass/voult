// Notices what the user signs in or up with, so that it is not lost before it
// can be saved. A submitted form is certain. Many pages have none, so a button
// or Enter with a password typed, or leaving with one, counts as a guess, which
// the worker offers only once the page has stopped asking.

import type { CapturedForm, PageMessage } from "../lib/messages.ts";
import { credentialForms, eventTarget, formOf, type CredentialForm } from "./detect.ts";
import { fits, MAX_PASSWORD, MAX_USERNAME, recovers, signsIn } from "./fields.ts";
import { findOffers, providerForClick } from "./oauth.ts";

/** What a credential form holds at one moment. */
export interface Values {
  username: string;
  /** Null without such a field. */
  current: string | null;
  fresh: string[];
  form: CapturedForm;
}

export type Capture =
  | { page: "username"; username: string }
  | { page: "submitted"; username: string; password: string; sure: boolean; form: CapturedForm };

/** What to tell the worker about a form, if anything. */
export function decide(form: Values, remembered: string, sure: boolean): Capture | null {
  const typed = form.username;
  // Too long for the daemon: not offered at all, and never cut.
  if (typed && !fits(typed, MAX_USERNAME)) return null;
  if (form.current === null && !form.fresh.length) return typed ? { page: "username", username: typed } : null;
  // A guess must not pick one of two passwords that differ: it is half typed.
  if (!sure && new Set(form.fresh).size > 1) return null;
  const password = form.fresh.find(Boolean) ?? form.current ?? "";
  if (password.length < 4 || !fits(password, MAX_PASSWORD)) return null;
  return { page: "submitted", username: typed || remembered, password, sure, form: form.form };
}

export interface Sent {
  key: string;
  sure: boolean;
}

/**
 * Whether a capture adds nothing to the last one: the same again, or a guess at
 * what was already submitted, which would bring back a card the user closed.
 */
export function repeats(last: Sent | null, next: Sent): boolean {
  return last !== null && last.key === next.key && (last.sure === next.sure || !next.sure);
}

/** A button that shows the password, which signs nobody in. */
export function isToggle(button: { label: string; bare: boolean; overField: boolean }): boolean {
  // Icon buttons drawn on the field are eyes, in any language.
  return /\b(show|hide|toggle|reveal)\b/i.test(button.label) || (button.bare && button.overField);
}

const BUTTONS = 'button, [role="button"], a, input[type="submit"], input[type="button"], input[type="image"]';

/** The element or a shadow host above it. */
function up(el: Element): Element | null {
  const root = el.parentNode;
  return el.parentElement ?? (root instanceof ShadowRoot ? root.host : null);
}

function buttonAround(el: Element | null): HTMLElement | null {
  for (let level = 0; el && level < 8; el = up(el), level++) {
    if (el.matches(BUTTONS)) return el as HTMLElement;
  }
  return null;
}

function within(scope: ParentNode, el: Element): boolean {
  for (let at: Element | null = el; at; at = up(at)) if (at === scope) return true;
  return false;
}

const fieldsOf = (form: CredentialForm) =>
  [form.username, form.current, ...form.fresh].filter((f): f is HTMLInputElement => f !== null);

const passwordOf = (form: CredentialForm) => form.fresh.find((f) => f.value) ?? form.current;

function valuesOf(form: CredentialForm): Values {
  return {
    username: form.username?.value ?? "",
    current: form.current?.value ?? null,
    fresh: form.fresh.map((f) => f.value),
    form: form.kind === "signup" || form.kind === "change" ? form.kind : "login",
  };
}

function toggles(button: HTMLElement, forms: CredentialForm[]): boolean {
  const text = (button.textContent ?? "").slice(0, 100).trim();
  const label = [button.getAttribute("aria-label"), button.title, text.length <= 20 ? text : ""].join(" ");
  const rect = button.getBoundingClientRect();
  const [x, y] = [rect.left + rect.width / 2, rect.top + rect.height / 2];
  const overField = forms.some((form) =>
    [form.current, ...form.fresh].some((field) => {
      const box = field?.getBoundingClientRect();
      // Eyes sit in the field, or just past its end.
      return !!box && x >= box.left && x <= box.right + 48 && y >= box.top && y <= box.bottom;
    }),
  );
  const bare = !text && !(button instanceof HTMLInputElement && button.type !== "button" && button.value);
  return isToggle({ label, bare, overField });
}

/** Removed or no longer drawn. Disabled is not: pages do that while they send. */
function gone(field: HTMLElement): boolean {
  if (!field.isConnected) return true;
  const rect = field.getBoundingClientRect();
  return rect.width < 2 || rect.height < 2 || !field.checkVisibility({ opacityProperty: true, visibilityProperty: true });
}

interface Deps {
  send(message: PageMessage): Promise<unknown>;
  refreshCard(): Promise<void>;
  userActed(): boolean;
}

/** A link that only leads elsewhere: a form's own actions say so or go nowhere. */
function leadsAway(button: HTMLElement): boolean {
  const text = `${(button.textContent ?? "").slice(0, 100)} ${button.getAttribute("aria-label") ?? ""}`;
  if (recovers(text)) return true;
  const href = button.localName === "a" ? (button.getAttribute("href") ?? "") : "";
  return href !== "" && !/^(#|javascript:)/i.test(href) && !signsIn(text);
}

let deps: Deps | null = null;
/** Sends what a form holds now, as a guess. Set once capturing has started. */
let captureNow: (form: CredentialForm) => void = () => undefined;

/** A generated password is known nowhere else: it is kept from the moment it is filled in. */
export function keepGenerated(form: CredentialForm): void {
  captureNow(form);
}

let timer: ReturnType<typeof setInterval> | undefined;

/**
 * Asks for the card once `done`, looking every `every` ms for at most `limit`.
 * One watcher at a time: the latest thing the user did decides.
 */
function watch(done: () => boolean, every: number, limit: number, askAtLimit: boolean): void {
  clearInterval(timer);
  let waited = 0;
  timer = setInterval(() => {
    waited += every;
    const over = waited >= limit;
    const ready = done();
    if (!ready && !over) return;
    clearInterval(timer);
    timer = undefined;
    if (ready || askAtLimit) void deps?.refreshCard();
  }, every);
}

/**
 * The card waits until the page stops offering to sign in. After a provider
 * button; or, with `idle`, unless something the user did here is watched already.
 */
export function watchSignIn(idle = false): void {
  if (idle && timer !== undefined) return;
  const asks = () => credentialForms().some((f) => f.kind !== "change") || findOffers().length > 0;
  watch(() => !asks(), 500, 120_000, false);
}

export function startCapture(given: Deps): void {
  deps = given;
  /** A name typed in an earlier step of this document. Memory only. */
  let remembered = "";
  let last: Sent | null = null;
  let acted = false;
  /** The last click was on a link to somewhere else, so leaving signs nobody in. */
  let away = false;

  const remember = (name: string) => {
    if (name && fits(name, MAX_USERNAME)) remembered = name;
  };

  /** Sends the first of these forms that has something, a password before a name. */
  function capture(forms: CredentialForm[], sure: boolean): void {
    let found: { capture: Capture; form: CredentialForm } | undefined;
    for (const form of forms) {
      remember(form.username?.value ?? "");
      const next = decide(valuesOf(form), remembered, sure);
      if (!next || (found && next.page === "username")) continue;
      found = { capture: next, form };
      if (next.page === "submitted") break;
    }
    if (!found) return;
    if (found.capture.page === "username") {
      void given.send(found.capture);
      return;
    }
    const sent = { key: `${found.capture.username}\n${found.capture.password}`, sure };
    if (repeats(last, sent)) return;
    last = sent;
    void given.send(found.capture);
    const field = passwordOf(found.form);
    if (!field) return;
    // Not at once: a card drawn now is torn down by the navigation that usually
    // follows, and the next page asks for it anyway.
    // A login that stays on the page was probably refused: it waits like a guess.
    if (sure && found.capture.form !== "login") watch(() => !field.value || gone(field), 100, 2_500, true);
    else if (sure) watch(() => gone(field), 100, 120_000, false);
    else watch(() => gone(field), 500, 120_000, false);
  }

  captureNow = (form) => capture([form], false);

  const submitted = (e: Event) => {
    const form = e.target;
    if (!e.isTrusted || !given.userActed() || !(form instanceof HTMLFormElement)) return;
    capture(credentialForms().filter((f) => fieldsOf(f).some((field) => field.form === form)), true);
  };
  addEventListener("submit", submitted, true);
  // `submit` does not leave a shadow root, so each with a field in use is listened to.
  const roots = new WeakSet<Node>();
  addEventListener(
    "focusin",
    (e) => {
      const root = eventTarget(e)?.getRootNode();
      if (!(root instanceof ShadowRoot) || roots.has(root)) return;
      roots.add(root);
      root.addEventListener("submit", submitted, true);
    },
    true,
  );

  // The values are read in the capture phase, before the page can clear them.
  addEventListener(
    "click",
    (e) => {
      if (!e.isTrusted) return;
      acted = true;
      const target = eventTarget(e);
      const button = buttonAround(target);
      away = button !== null && leadsAway(button);
      if (!button || providerForClick(target)) return;
      if (away) {
        // Leaving a sign-in form that is still there: it did not let them in.
        if (credentialForms().some((f) => f.kind === "login")) void given.send({ page: "gave_up" });
        return;
      }
      const forms = credentialForms().filter(
        (f) => within(f.scope, button) || fieldsOf(f).some((field) => field.form && field.form === (button as HTMLButtonElement).form),
      );
      if (!toggles(button, forms)) capture(forms, false);
    },
    true,
  );

  addEventListener(
    "keydown",
    (e) => {
      if (!e.isTrusted) return;
      acted = true;
      away = false;
      if (e.key !== "Enter" || e.isComposing) return;
      const field = eventTarget(e);
      const form = field instanceof HTMLInputElement ? formOf(field) : null;
      if (form) capture([form], false);
    },
    true,
  );

  // `focusout` crosses shadow roots; `change` does not.
  addEventListener(
    "focusout",
    (e) => {
      const field = eventTarget(e);
      if (!e.isTrusted || !acted || !(field instanceof HTMLInputElement) || !field.value) return;
      const form = formOf(field);
      if (form && (field === form.username || (form.kind === "signup" && field.type === "email"))) remember(field.value);
    },
    true,
  );

  // Sign-ins that leave the page without a submit event or a button we know.
  const leaving = (e: Event) => {
    if (e.isTrusted && acted && !away) capture(credentialForms(), false);
  };
  addEventListener("beforeunload", leaving);
  addEventListener("pagehide", leaving);
}
