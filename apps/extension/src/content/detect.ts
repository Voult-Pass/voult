// Login-form discovery: gathers plain facts from the page, `classify` in
// `fields.ts` decides. Only visible, enabled fields count: hidden inputs are a
// credential-harvesting pattern and are never filled.

import { classify, type FieldFacts, type FormKind, type ScopeFacts } from "./fields.ts";

export type { FormKind };

export interface CredentialForm {
  kind: FormKind;
  username: HTMLInputElement | null;
  current: HTMLInputElement | null;
  fresh: HTMLInputElement[];
  scope: ParentNode;
}

// A page is untrusted: every walk and list is bounded.
const MAX_ELEMENTS = 50_000;
const MAX_DEPTH = 32;
const MAX_FIELDS = 200;
const MAX_BUTTONS = 500;
const MAX_TEXT = 200;
/** How far a field without a form looks for the button that goes with it. */
const MAX_CLIMB = 10;

/** Open roots for any element; closed ones only for custom elements, through Chrome. */
function shadowOf(el: Element): ShadowRoot | null {
  if (el.shadowRoot) return el.shadowRoot;
  if (!el.localName.includes("-") || !(el instanceof HTMLElement)) return null;
  try {
    return (typeof chrome !== "undefined" && chrome.dom?.openOrClosedShadowRoot(el)) || null;
  } catch {
    return null;
  }
}

/** Every element under `root` in tree order, shadow trees included. */
function walk(root: ParentNode, visit: (el: Element) => void): void {
  let left = MAX_ELEMENTS;
  const into = (node: ParentNode, depth: number): void => {
    for (const el of node.querySelectorAll("*")) {
      if (--left < 0) return;
      visit(el);
      const shadow = depth < MAX_DEPTH ? shadowOf(el) : null;
      if (shadow) into(shadow, depth + 1);
    }
  };
  const own = root instanceof Element ? shadowOf(root) : null;
  if (own) into(own, 1);
  into(root, 0);
}

export function deepQuery<T extends Element>(selector: string, root: ParentNode = document): T[] {
  const found: T[] = [];
  walk(root, (el) => {
    if (el.matches(selector)) found.push(el as T);
  });
  return found;
}

export function deepActive(): Element | null {
  let active = document.activeElement;
  for (let depth = 0; active && depth < MAX_DEPTH; depth++) {
    const inner: Element | null | undefined = shadowOf(active)?.activeElement;
    if (!inner) break;
    active = inner;
  }
  return active;
}

/**
 * The innermost element an event is about. `composedPath` stops at a closed
 * root, so below that the pointer position or the focus tells.
 */
export function eventTarget(e: Event): Element | null {
  let target = e.composedPath()[0];
  if (!(target instanceof Element)) return null;
  for (let depth = 0; depth < MAX_DEPTH; depth++) {
    const shadow: ShadowRoot | null = shadowOf(target as Element);
    if (!shadow) break;
    // `detail` is 0 for a click made with the keyboard, which has no position.
    const inner: Element | null =
      e instanceof MouseEvent && e.detail > 0 ? shadow.elementFromPoint(e.clientX, e.clientY) : shadow.activeElement;
    if (!inner || inner === target || inner.getRootNode() !== shadow) break;
    target = inner;
  }
  return target as Element;
}

/**
 * Whether boxes around it cut all of it off: the password step of many sign-ins
 * waits in a box of no height. One that scrolls does not count, since the user
 * can bring the field up.
 */
function clippedAway(el: Element, rect: DOMRect): boolean {
  let { left, top, right, bottom } = rect;
  const fixed = (at: Element) => getComputedStyle(at).position === "fixed";
  let at: Element | null = fixed(el) ? null : parentOf(el);
  for (let depth = 0; at && at !== document.body && depth < 40; at = parentOf(at), depth++) {
    const { overflowX, overflowY } = getComputedStyle(at);
    const cuts = (overflow: string) => overflow === "hidden" || overflow === "clip";
    if (cuts(overflowX) || cuts(overflowY)) {
      const box = at.getBoundingClientRect();
      if (cuts(overflowX)) [left, right] = [Math.max(left, box.left), Math.min(right, box.right)];
      if (cuts(overflowY)) [top, bottom] = [Math.max(top, box.top), Math.min(bottom, box.bottom)];
      if (right - left < 2 || bottom - top < 2) return true;
    }
    if (fixed(at)) break;
  }
  return false;
}

export function isVisible(el: HTMLElement): boolean {
  const input = el instanceof HTMLInputElement;
  if (input && (el.disabled || el.readOnly)) return false;
  const rect = el.getBoundingClientRect();
  if (rect.width < 2 || rect.height < 2) return false;
  if (rect.right + window.scrollX <= 0 || rect.bottom + window.scrollY <= 0) return false;
  // A honeypot: kept from people and screen readers, but there for scripts.
  // (aria-hidden alone is not enough: dialogs put it on everything behind them.)
  if (input) {
    const own = el.getAttribute("aria-hidden") === "true";
    if (own && (rect.width < 10 || rect.height < 10)) return false;
    // Out of reach of the keyboard and of screen readers.
    if (el.tabIndex < 0 && (own || el.closest('[aria-hidden="true"]'))) return false;
  }
  if (!el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
  return !input || !clippedAway(el, rect);
}

/** The parent, stepping out of shadow roots to their host. */
function parentOf(node: Node): Element | null {
  if (node.parentElement) return node.parentElement;
  const root = node.parentNode;
  return root instanceof ShadowRoot ? root.host : null;
}

/** The element and everything around it, nearest first. */
function chain(el: Element): Element[] {
  const all = [el];
  for (let up = parentOf(el); up && all.length < 100; up = parentOf(up)) all.push(up);
  return all;
}

const clip = (text: string | null | undefined): string => (text ?? "").slice(0, MAX_TEXT).trim();

function labelOf(el: HTMLInputElement): string {
  const own = el.labels?.[0]?.textContent;
  if (own) return clip(own);
  const root = el.getRootNode() as Document | ShadowRoot;
  const ids = clip(el.getAttribute("aria-labelledby")).split(/\s+/).slice(0, 3);
  return clip(ids.map((id) => (id && root.getElementById?.(id)?.textContent) || "").join(" "));
}

function factsOf(el: HTMLInputElement): FieldFacts {
  const attr = (name: string) => clip(el.getAttribute(name));
  return {
    type: el.type,
    name: attr("name"),
    id: clip(el.id),
    autocomplete: attr("autocomplete"),
    placeholder: attr("placeholder"),
    ariaLabel: attr("aria-label"),
    label: labelOf(el),
    inputmode: attr("inputmode"),
    maxLength: el.maxLength,
  };
}

interface Item<T extends Element> {
  el: T;
  around: Set<Element>;
  /** The last heading before it in the page. */
  heading: Element | null;
}

const TEXT_TYPES = new Set(["text", "email", "tel", "password"]);
const OTHER_TYPES = new Set(["url", "number", "date", "month", "file"]);
/** Buttons that do not send the form: password eyes, clear crosses. */
const TOGGLE = /^(show|hide|clear|toggle|reveal|copy|close|×|✕)\b|password visibility/i;
const FORGOT = /forgot|vergessen|oublié|olvid|dimentic|esquec|vergeten|zapomn|nie pamiętam|glömt|unuttum|забыли|忘|잊/i;

function submitText(el: Element): string | null {
  const text =
    el instanceof HTMLInputElement ? el.value || el.alt : el.textContent || el.getAttribute("aria-label") || "";
  const clipped = clip(text).replace(/\s+/g, " ");
  return TOGGLE.test(clipped || (el.getAttribute("aria-label") ?? "")) ? null : clipped;
}

export function credentialForms(): CredentialForm[] {
  const inputs: Item<HTMLInputElement>[] = [];
  const others: Item<Element>[] = [];
  const buttons: (Item<Element> & { submit: boolean; text: string })[] = [];
  const headings: Item<Element>[] = [];
  const links: Item<Element>[] = [];
  let heading: Element | null = null;
  const item = <T extends Element>(el: T): Item<T> => ({ el, around: new Set(chain(el)), heading });

  walk(document, (el) => {
    const tag = el.localName;
    if (tag === "input") {
      const input = el as HTMLInputElement;
      const type = input.type;
      if (TEXT_TYPES.has(type)) {
        if (inputs.length < MAX_FIELDS && isVisible(input)) inputs.push(item(input));
      } else if (type === "submit" || type === "image" || type === "button") {
        const text = submitText(input);
        if (text !== null && buttons.length < MAX_BUTTONS) {
          buttons.push({ ...item(el), submit: type !== "button", text });
        }
      } else if (OTHER_TYPES.has(type) && others.length < MAX_FIELDS && isVisible(input)) {
        others.push(item(el));
      }
    } else if (tag === "select" || tag === "textarea") {
      if (others.length < MAX_FIELDS && isVisible(el as HTMLElement)) others.push(item(el));
    } else if (tag === "button" || el.getAttribute("role") === "button") {
      const text = submitText(el);
      if (text !== null && buttons.length < MAX_BUTTONS) {
        buttons.push({ ...item(el), submit: el instanceof HTMLButtonElement && el.type === "submit", text });
      }
    } else if (/^(h[1-6]|legend)$/.test(tag) || el.getAttribute("role") === "heading") {
      heading = el;
      if (headings.length < MAX_BUTTONS) headings.push(item(el));
    } else if (tag === "a" && links.length < 50 && FORGOT.test(clip(el.textContent))) {
      links.push(item(el));
    }
  });
  if (!inputs.length) return [];

  const buttonAround = new Set<Element>();
  for (const b of buttons) for (const up of b.around) if (up !== b.el) buttonAround.add(up);

  /** The smallest ancestor with a button, not going past `limit`. */
  const container = (field: Item<HTMLInputElement>, limit: Element | null): Element => {
    const up = [...field.around].slice(1, MAX_CLIMB + 1);
    const end = limit ? up.indexOf(limit) : -1;
    const within = end < 0 ? up : up.slice(0, end + 1);
    let at = within.findIndex((el) => buttonAround.has(el));
    if (at < 0) return limit ?? within.at(-1) ?? field.el;
    // A "Forgot?" button beside the password is not the whole login: take in
    // the name field if it is only a few levels further out.
    const alone = (el: Element) => !inputs.some((i) => i.el.type !== "password" && i.around.has(el));
    if (field.el.type === "password" && alone(within[at])) {
      const wider = within.slice(at + 1, at + 4).find((el) => !alone(el));
      if (wider) return wider;
    }
    return within[at];
  };

  /** Some frameworks wrap the whole page in one form, which then says nothing. */
  const pageWide = (form: HTMLFormElement): boolean =>
    form.querySelector('nav, header, footer, main, input[name="__VIEWSTATE"]') !== null;

  const scopes = new Map<Element, Item<HTMLInputElement>[]>();
  const loose: Item<HTMLInputElement>[] = [];
  for (const field of inputs) {
    const form = field.el.form;
    if (form && !pageWide(form)) scopes.set(form, [...(scopes.get(form) ?? []), field]);
    else loose.push(field);
  }
  // Passwords first: a name field joins the scope of the password it is beside.
  const found: Element[] = [];
  loose.sort((a, b) => Number(b.el.type === "password") - Number(a.el.type === "password"));
  for (const field of loose) {
    const near = container(field, field.el.form);
    const scope = found.find((s) => field.around.has(s) && (s === near || field.around.has(near))) ?? near;
    if (!found.includes(scope)) found.push(scope);
    scopes.set(scope, [...(scopes.get(scope) ?? []), field]);
  }

  // Back in page order after the sort above: the first form is the first on the page.
  const place = (i: Item<HTMLInputElement>) => inputs.indexOf(i);
  for (const members of scopes.values()) members.sort((a, b) => place(a) - place(b));
  const ordered = [...scopes].sort(([, a], [, b]) => place(a[0]) - place(b[0]));

  const forms: (CredentialForm & { explicit?: boolean })[] = [];
  for (const [scope, members] of ordered) {
    const inside = <T extends Item<Element>>(list: T[]) => list.filter((i) => i.around.has(scope));
    const own = inside(buttons).filter((b) => isVisible(b.el as HTMLElement));
    const submits = own.filter((b) => b.submit);
    const before = members[0].heading;
    const form = scope instanceof HTMLFormElement ? scope : null;
    const facts: ScopeFacts = {
      fields: members.map((m) => factsOf(m.el)),
      buttons: (submits.length ? submits : own).slice(0, 10).map((b) => b.text),
      headings: [before, ...inside(headings).slice(0, 5).map((h) => h.el)].flatMap((h) =>
        h ? [clip(h.textContent)] : [],
      ),
      links: inside(links).map((l) => clip(l.el.textContent)),
      // Not `form.action` or `form.id`: a field of that name hides the property.
      action: clip(form?.getAttribute("action")),
      formName: clip(["id", "class", "name"].map((a) => scope.getAttribute(a) ?? "").join(" ")),
      formId: clip(["id", "name"].map((a) => form?.getAttribute(a) ?? "").join(" ")),
      path: clip(location.pathname + location.hash),
      title: clip(document.title),
      others: inside(others).length,
    };
    const result = classify(facts);
    if (!result) continue;
    const at = (i: number | null) => (i === null ? null : members[i].el);
    forms.push({
      kind: result.kind,
      username: at(result.username),
      current: at(result.current),
      fresh: result.fresh.map((i) => members[i].el),
      scope,
      explicit: result.explicit,
    });
  }
  // Beside a password form, a lone field only the page calls sign-in is something else.
  const hasPassword = forms.some((f) => f.current || f.fresh.length);
  return forms
    .filter((f) => !hasPassword || f.current || f.fresh.length || f.explicit)
    .map(({ explicit: _, ...f }) => f);
}

export function formOf(field: HTMLInputElement): CredentialForm | null {
  return (
    credentialForms().find((f) => f.username === field || f.current === field || f.fresh.includes(field)) ?? null
  );
}
