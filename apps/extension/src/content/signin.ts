// The page's side of Voult's own sign-in window (`background/signin.ts`): what
// the page holds, filling it, and pressing the form's own button. It runs only
// when the worker asks this very document, and only the worker knows which
// window is Voult's.

import type { SignInFilled, SignInSeen } from "../lib/messages.ts";
import { credentialForms, deepQuery, isVisible, type CredentialForm } from "./detect.ts";
import { asksForCode, buttonRank } from "./fields.ts";
import { setInputValue } from "./fill.ts";
import { findOffers, providerForClick } from "./oauth.ts";

/** The fields filled in this document, to see whether their form is still there. */
let mine: HTMLInputElement[] = [];
/** The one that got the password, which a "show" button may have turned into text. */
let secret: HTMLInputElement | null = null;

const MAX_TEXT = 20_000;
/** How long a button may stay disabled after the fields are filled. */
const ENABLE_WAIT = 1_000;
const CAPTCHA =
  'iframe[src*="recaptcha"], iframe[src*="hcaptcha"], iframe[src*="challenges.cloudflare"], iframe[src*="arkoselabs"], ' +
  'iframe[src*="funcaptcha"], iframe[src*="captcha"], .g-recaptcha, .h-captcha, .cf-turnstile, img[src*="captcha"], input[name*="captcha"]';

/** Drawn at all. Disabled and read-only count: pages do that while they send. */
function drawn(el: Element): boolean {
  if (!el.isConnected) return false;
  const { width, height } = el.getBoundingClientRect();
  return width >= 2 && height >= 2 && el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
}

/** The form to sign in with: one with a password first, else a name-only step. */
function signInForm(forms: CredentialForm[]): CredentialForm | undefined {
  return forms.find((f) => f.kind === "login" && f.current) ?? forms.find((f) => f.kind === "step" && f.username);
}

/** A field for a code sent or generated elsewhere. */
function isCodeField(input: HTMLInputElement): boolean {
  const auto = (input.getAttribute("autocomplete") ?? "").toLowerCase();
  if (auto.includes("one-time-code")) return true;
  if (!["text", "tel", "number", "password"].includes(input.type) || auto.startsWith("cc-")) return false;
  const named = [input.name, input.id, input.getAttribute("aria-label"), input.placeholder, input.labels?.[0]?.textContent]
    .map((t) => (t ?? "").slice(0, 100))
    .join(" ")
    .toLowerCase();
  if (/zip|postal|postcode|plz|cvv|cvc|card|phone|country|area|promo|coupon|discount|gift/.test(named)) return false;
  if (/otp|totp|2fa|mfa|one.?time|(verification|auth\w*|security|confirmation|login|sms).?code|^\W*code\W*$/.test(named)) {
    return true;
  }
  const short = input.maxLength > 0 && input.maxLength <= 8;
  return short && (input.inputMode === "numeric" || input.type === "tel" || input.type === "number");
}

export function look(): SignInSeen {
  const forms = credentialForms();
  const form = signInForm(forms);
  const inputs = deepQuery<HTMLInputElement>("input").filter(isVisible);
  const digits = inputs.filter((i) => i.maxLength === 1).length;
  const headings = [document.title, ...deepQuery<HTMLElement>("h1, h2").slice(0, 5).map((h) => h.textContent ?? "")];
  const text = (document.body?.innerText ?? "").slice(0, MAX_TEXT);
  const captcha =
    deepQuery<HTMLElement>(CAPTCHA).some((el) => {
      // The small badge of a check that asks nothing of the user.
      if (el.closest(".grecaptcha-badge") || el.getAttribute("data-size") === "invisible") return false;
      const { width, height } = el.getBoundingClientRect();
      return width >= 40 && height >= 20 && drawn(el);
    }) || /verify (that )?you('| a)re (a )?human|i['’]?m not a robot/i.test(text);
  return {
    form: form ? (form.current ? "password" : "name") : null,
    still: mine.some(drawn),
    code: inputs.some(isCodeField) || digits >= 4 || asksForCode(text),
    captcha,
    change: !form && forms.some((f) => f.fresh.length > 0),
    other:
      !form &&
      (inputs.some((i) => i.type === "password") ||
        headings.some((h) => buttonRank(h.slice(0, 200)) === "login") ||
        findOffers().length > 0),
  };
}

/** The form's own button for sending it, or null. */
function submitButton(form: CredentialForm, field: HTMLInputElement): HTMLElement | null {
  const owner = field.form;
  const all = deepQuery<HTMLElement>(
    'button, input[type="submit"], input[type="image"], input[type="button"], [role="button"]',
    form.scope,
  );
  // Buttons outside the form's box that name it with `form=`.
  for (const el of owner ? Array.from(owner.elements) : []) {
    if ((el instanceof HTMLButtonElement || el instanceof HTMLInputElement) && el.type === "submit" && !all.includes(el)) {
      all.push(el);
    }
  }
  let best: { el: HTMLElement; score: number } | null = null;
  for (const el of all.slice(0, 200)) {
    if (!drawn(el) || providerForClick(el)) continue;
    const input = el instanceof HTMLInputElement;
    const text = ((input ? el.value || el.alt : el.textContent) || el.getAttribute("aria-label") || "").slice(0, 100);
    const rank = buttonRank(text);
    if (rank === "other") continue;
    const sends = (input || el instanceof HTMLButtonElement) && /^(submit|image)$/.test(el.type) && el.form === owner;
    // Outside a form, only a button that says what it does is pressed.
    const score = (rank === "login" ? 4 : rank === "next" ? 2 : 0) + (owner && sends ? 1 : 0);
    if (score > (best?.score ?? 0)) best = { el, score };
  }
  return best?.el ?? null;
}

const disabled = (el: HTMLElement) => el.matches(":disabled") || el.getAttribute("aria-disabled") === "true";

/**
 * Fills the sign-in form. `press` sends it, and is run once the answer is on its
 * way, since the press usually takes the page with it. The password is not kept.
 */
export async function fillSignIn(
  username: string,
  password: string,
): Promise<SignInFilled & { press?: () => void }> {
  const form = signInForm(credentialForms());
  // Looked up again: the page may have changed since the worker looked.
  if (!form || (password ? !form.current : !!form.current)) return { result: "nothing" };
  mine = [];
  const put = (field: HTMLInputElement | null, value: string) => {
    if (!field || !value) return;
    setInputValue(field, value);
    mine.push(field);
  };
  put(form.username, username);
  put(form.current, password);
  if (password) secret = form.current;
  const field = form.current ?? form.username!;
  if (!mine.length) return { result: "nothing" };
  let button = submitButton(form, field);
  // Many enable it only after they have seen what was typed.
  for (let waited = 0; (!button || disabled(button)) && waited < ENABLE_WAIT; waited += 100) {
    await new Promise((resolve) => setTimeout(resolve, 100));
    button = submitButton(form, field);
  }
  if (button && !disabled(button)) {
    const target = button;
    return { result: "pressed", press: () => target.click() };
  }
  const owner = field.form;
  // Without a button only a POST is sent: a GET would put the password in the address.
  if (!button && owner?.getAttribute("method")?.toLowerCase() === "post") {
    return { result: "pressed", press: () => owner.requestSubmit() };
  }
  return { result: "filled" };
}

/** The site refused the password: it does not stay on the page. */
export function clearSignIn(): void {
  const fields = new Set(deepQuery<HTMLInputElement>('input[type="password"]'));
  // The one filled, and the form's own now: the page may have drawn it anew.
  for (const field of [secret, signInForm(credentialForms())?.current]) if (field) fields.add(field);
  for (const field of fields) if (field.value) setInputValue(field, "");
}
