// Content script: top frame only, isolated world. It shows suggestions when a
// login field gets the focus, notices submitted logins, and writes what the
// worker sends to this very document. Nothing is filled on load, nothing is
// submitted, and only trusted events count.

import type { Login, SsoProvider } from "../background/protocol.ts";
import type { Card, DocumentMessage, Done, PageMessage, Suggestions, Waiting } from "../lib/messages.ts";
import { keepGenerated, startCapture, watchSignIn } from "./capture.ts";
import { cardOpen, closeCard, showCard } from "./card.ts";
import { credentialForms, deepActive, eventTarget, formOf, isVisible, type CredentialForm } from "./detect.ts";
import { closeDropdown, dropdownFor, dropdownOpen, loginRow, showDropdown, type Row } from "./dropdown.ts";
import { setInputValue } from "./fill.ts";
import { recovers } from "./fields.ts";
import { clearHighlight, highlight } from "./highlight.ts";
import { findOffers, PROVIDER_LABELS, providerForClick, providerForFrame, type OAuthOffer } from "./oauth.ts";
import { passwordPlan, type PasswordPlan } from "./rules.ts";

/** An orphaned script (extension reloaded) goes quiet instead of throwing. */
async function send<T>(message: PageMessage): Promise<T | undefined> {
  try {
    return await chrome.runtime.sendMessage<PageMessage, T>(message);
  } catch {
    return undefined;
  }
}

/**
 * Whether the user has just clicked or typed here. A script can focus a field
 * or submit a form with a "trusted" event of its own, and would learn from what
 * appears whether a login (or a guessed password) is saved.
 */
function userActed(): boolean {
  return navigator.userActivation.isActive;
}

/** The field the user picked from, until the worker's fill arrives. */
let picked: HTMLInputElement | null = null;

/** The field a list is being fetched for, so one click does not build it twice. */
let asking: HTMLElement | null = null;

// --- Suggestions -------------------------------------------------------------

/** What belongs under a field: saved logins, a new password, or nothing. */
function wanted(field: HTMLInputElement, form: CredentialForm | null): "logins" | "generate" | null {
  if (!form) return null;
  if (form.fresh.includes(field)) return "generate";
  if (field === form.current) return "logins";
  // The name on a sign-up form is a new one: nothing saved belongs there.
  return field === form.username && (form.kind === "login" || form.kind === "step") ? "logins" : null;
}

const note = (primary: string, line: string, pick: () => void = () => undefined): Row => ({
  title: "Voult",
  primary,
  lines: [line],
  pick,
});

async function suggest(field: HTMLInputElement): Promise<void> {
  const form = formOf(field);
  const want = wanted(field, form);
  if (!form || !want) return;
  // A site whose rules allow only a weak password gets none from us.
  const plan = want === "generate" ? passwordPlan(field) : null;
  if (asking === field || (want === "generate" && !plan)) return;
  const before = field.value;
  asking = field;
  const result = await send<Suggestions>({ page: "suggest" });
  asking = null;
  // Too late: the user has moved on, or is typing it themselves.
  if (!result || deepActive() !== field || field.value !== before) return;

  if (result.state === "locked") {
    const pick = () => void unlockThenSuggest(field);
    showDropdown(field, [note("Unlock Voult", plan ? "Then generate a password here" : "Then pick a login here", pick)]);
    return;
  }
  if (result.state !== "ready") return;
  if (plan) {
    const line = plan.note ?? "You can save it when you sign up";
    showDropdown(field, [note("Generate a password", line, () => generate(field, plan))]);
    return;
  }
  showDropdown(field, result.logins.map((login) => loginRow(login, () => use(login, field, form.kind === "step"))));
}

async function unlockThenSuggest(field: HTMLInputElement): Promise<void> {
  const result = await send<Done>({ page: "unlock" });
  if (!result?.ok || !field.isConnected) return;
  field.focus();
  await suggest(field);
}

/** The row was picked. `anchor` is where it was shown. */
function use(login: Login, anchor: HTMLElement, usernameOnly: boolean): void {
  // A login with no password points at the site's own button instead.
  if (!login.has_password && login.sso.length) {
    if (login.sso.some(({ provider }) => point(provider))) return;
    const names = login.sso.map(({ provider }) => PROVIDER_LABELS[provider]).join(" or ");
    showDropdown(anchor, [note(`You sign in with ${names} here`, "Voult does not see that button on this page")]);
    return;
  }
  picked = anchor instanceof HTMLInputElement ? anchor : null;
  void send<Done>({ page: "fill", item: login.item, link: login.rank === "related", usernameOnly });
}

/**
 * Draws a border around the site's own button for a provider. The user presses
 * it: Voult never does. False when the page has no such button.
 */
function point(provider: SsoProvider): boolean {
  const offers = findOffers();
  // "SSO" names nobody, so any button is a better answer than none.
  const offer = offers.find((o) => o.provider === provider) ?? (provider === "custom" ? offers[0] : undefined);
  if (offer) highlight(offer.element);
  return !!offer;
}

/** Offered once per page: whoever closed it knows. */
let offered = "";

/**
 * Many sign-in pages are only buttons, with no field to click into. There the
 * saved "Sign in with X" shows under its button at the first click or key
 * anywhere, never by itself: a page can see our element, and would learn on load
 * that a login is saved.
 */
async function offerButtons(): Promise<void> {
  const here = location.origin + location.pathname;
  if (offered === here || asking || dropdownOpen() || deepActive() instanceof HTMLInputElement) return;
  const offers = findOffers();
  const inView = ({ element }: OAuthOffer) => {
    const { top, bottom } = element.getBoundingClientRect();
    return element.isConnected && top >= 0 && bottom <= innerHeight;
  };
  // Below the fold there is nothing to show it under yet.
  if (!offers.some(inView)) return;
  asking = offers[0].element;
  const result = await send<Suggestions>({ page: "suggest" });
  asking = null;
  if (result?.state !== "ready" || deepActive() instanceof HTMLInputElement) return;
  offered = here;
  const rows: Row[] = [];
  let anchor: OAuthOffer | undefined;
  for (const login of result.logins) {
    if (login.has_password) continue;
    const offer = offers.find((o) => login.sso.some((s) => s.provider === o.provider));
    if (!offer) continue;
    if (inView(offer)) anchor ??= offer;
    rows.push(loginRow(login, () => use(login, offer.element, false)));
  }
  anchor ??= offers.find(inView);
  if (anchor && rows.length) showDropdown(anchor.element, rows);
}

/** Sign-in forms first: the others are not for a saved login. */
function firstForm(): CredentialForm | undefined {
  const forms = credentialForms();
  return forms.find((f) => f.kind === "login") ?? forms.find((f) => f.kind !== "signup");
}

/** The first login field, for the shortcut. */
function firstField(): HTMLInputElement | null {
  const form = firstForm();
  return (form?.kind === "change" ? form.current : (form?.username ?? form?.current)) ?? null;
}

// --- Filling -----------------------------------------------------------------

function fill(username: string, password: string | null): void {
  // Fields are looked up again: the page may have changed them since the click.
  const form = (picked && formOf(picked)) ?? firstForm();
  const nameField = form ? form.username : picked && isVisible(picked) ? picked : null;
  picked = null;
  if (nameField && username) setInputValue(nameField, username);
  if (password !== null && form?.current) setInputValue(form.current, password);
}

/** What is being generated, which of the plan's options was asked for last, and how often. */
let making: { field: HTMLInputElement; plan: PasswordPlan; step: number; tries: number } | null = null;

/** Some rules ("starts with a letter") are met by chance, so one refusal says little. */
const TRIES = 5;

function generate(field: HTMLInputElement, plan: PasswordPlan, step = 0, tries = 1): void {
  making = { field, plan, step, tries };
  const { symbol_set: symbols, ...options } = plan.options[step];
  void send<Done>({ page: "generate", options, symbols });
}

function fillNew(password: string): void {
  if (!making) return;
  const { field, plan, step, tries } = making;
  making = null;
  // The site's own check says no: ask again, and then for something plainer.
  if (!plan.accepts(password)) {
    if (tries < TRIES) return generate(field, plan, step, tries + 1);
    if (step + 1 < plan.options.length) return generate(field, plan, step + 1);
  }
  const form = formOf(field);
  for (const input of form?.fresh ?? []) setInputValue(input, password);
  if (form) keepGenerated(form);
}

// --- Saving ------------------------------------------------------------------


async function refreshCard(): Promise<void> {
  // Whether the page still asks who the user is, so a sign-in has not worked yet.
  const forms = credentialForms();
  const login =
    forms.some((f) => f.kind === "login" || f.kind === "step") || recovers(location.pathname, document.title);
  const signIn = forms.some((f) => f.kind !== "change") || findOffers().length > 0;
  const card = await send<Card | Waiting | null>({ page: "card", signIn, login });
  if (card && "waiting" in card) watchSignIn(true);
  if (!card || !("kind" in card)) return;
  showCard(card, {
    confirm: async (id, folder, account) => {
      const message: PageMessage =
        card.kind === "sso"
          ? { page: "sso_save", id, account, folder }
          : card.kind === "update"
            ? { page: "update", id }
            : { page: "save", id, folder };
      return (await send<Done>(message)) ?? { ok: false };
    },
    never: (id) => void send({ page: "never", id }),
    dismiss: (id) => void send({ page: "dismiss", id }),
  });
}

startCapture({ send, refreshCard, userActed });

function clickedProvider(provider: SsoProvider): void {
  void send({ page: "sso_click", provider });
  // Many sign in through a second window, and this page never navigates.
  watchSignIn();
}

// --- Page events -------------------------------------------------------------

document.addEventListener("focusin", (e) => {
  const field = eventTarget(e);
  if (!e.isTrusted || !field || dropdownFor(field)) return;
  if (!(field instanceof HTMLInputElement)) return;
  closeDropdown();
  if (userActed() && isVisible(field)) void suggest(field);
});

document.addEventListener(
  "click",
  (e) => {
    if (!e.isTrusted) return;
    const target = eventTarget(e);
    const provider = providerForClick(target);
    if (provider) {
      clickedProvider(provider);
      return;
    }
    // A field that was focused without the user (autofocus) fires nothing more.
    if (target instanceof HTMLInputElement) {
      if (target === deepActive() && !dropdownFor(target) && isVisible(target)) void suggest(target);
    } else if (cardOpen() === null) {
      void offerButtons();
    }
  },
  true,
);

// A provider's own button lives in its frame, whose clicks never reach us: all
// there is to see is that the frame took the focus after a real click.
addEventListener("blur", (e) => {
  if (!e.isTrusted) return;
  setTimeout(() => {
    const provider = userActed() ? providerForFrame(deepActive()) : null;
    if (provider) clickedProvider(provider);
  });
});

chrome.runtime.onMessage.addListener((message: DocumentMessage, sender, respond) => {
  if (sender.id !== chrome.runtime.id) return false;
  switch (message.do) {
    case "ping":
      break;
    case "fill":
      fill(message.username, message.password);
      break;
    case "fill_new":
      fillNew(message.password);
      break;
    case "highlight":
      point(message.provider);
      break;
    case "choose": {
      const field = firstField();
      if (!field) break;
      closeDropdown();
      field.focus();
      // The keys were pressed in Chrome, not in the page: no page activation.
      if (!dropdownFor(field)) void suggest(field);
      break;
    }
    case "shortcut":
      void send({ page: "shortcut" });
      break;
    case "card":
      void refreshCard();
      break;
    case "close":
      closeDropdown();
      closeCard();
      clearHighlight();
      break;
  }
  respond(true);
  return false;
});

// A sign-in that returns by way of the history API. An open card stays: pages
// rewrite their address at any time, and only the user or a lock takes it away.
let settling: ReturnType<typeof setTimeout> | undefined;
(window as { navigation?: EventTarget }).navigation?.addEventListener("currententrychange", () => {
  // Some rewrite it on every scroll.
  settling ??= setTimeout(() => {
    settling = undefined;
    void refreshCard();
  }, 300);
});
// Back to a page Chrome kept whole, which runs no script again.
addEventListener("pagehide", () => {
  // A lock would not reach a page that Chrome keeps for Back.
  closeDropdown();
  closeCard();
  clearHighlight();
});
addEventListener("pageshow", (e) => {
  if (e.persisted) void refreshCard();
});

void refreshCard();
// Pages that draw themselves late may show a sign-in form, or a part of one, first.
for (const ms of [1_500, 5_000]) setTimeout(() => void refreshCard(), ms);
// The user may have clicked into a field before this script ran.
{
  const field = deepActive();
  if (userActed() && field instanceof HTMLInputElement) void suggest(field);
}
