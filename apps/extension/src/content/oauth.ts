// "Sign in with X" buttons on any site: which a page offers, and which one was
// clicked. `scoreButton` judges plain facts; the DOM code below gathers them.
// Only the provider's name ever leaves.

import type { SsoProvider } from "../background/protocol.ts";
import { deepQuery, isVisible } from "./detect.ts";

export const PROVIDER_LABELS: Record<SsoProvider, string> = {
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
};

export interface OAuthOffer {
  provider: SsoProvider;
  /** What the user would see as the button. */
  element: HTMLElement;
}

/** What is known about one button. Everything is page text: untrusted. */
export interface ButtonFacts {
  text: string;
  aria: string;
  title: string;
  /** Image alts and file names, svg titles and `use` targets. */
  alts: string[];
  /** Classes, ids, and `name=value` for data-*, name and value attributes. */
  attrs: string[];
  href: string;
  /** The form's action, when this is that form's submit button. */
  action: string;
  inForm: boolean;
  inFooter: boolean;
  /** Buttons naming another provider in the same small group. */
  siblings: number;
  signInPage: boolean;
  /** Just before it stands "Or sign up with". */
  led?: boolean;
  /** The page's own address. */
  page: string;
}

type Named = Exclude<SsoProvider, "custom">;

/** Names as written on buttons. */
const NAMES: Record<Named, string> = {
  google: "google",
  github: "github",
  apple: "apple",
  microsoft: "microsoft|office ?365|azure(?: ad)?|entra(?: id)?",
  facebook: "facebook",
  x: "x|twitter",
  linkedin: "linked ?in",
  gitlab: "gitlab",
  bitbucket: "bitbucket",
  discord: "discord",
  slack: "slack",
  amazon: "amazon",
};
const PROVIDERS = Object.keys(NAMES) as Named[];
const ANY = Object.values(NAMES).join("|");

/** A provider's product is not a way to sign in: "Google Calendar", "Apple Pay". */
const PRODUCT = "(?! ?(?:pay|calendar|drive|sheets|docs|ads|analytics|maps|play|photos|meet|music)(?![a-z]))";

function providerNamed(name: string): Named {
  return PROVIDERS.find((p) => new RegExp(`^(?:${NAMES[p]})$`).test(name)) ?? "x";
}

// --- Addresses ----------------------------------------------------------------

/** The providers' real authorisation addresses, as host then path. */
const AUTHORISE: [Named, RegExp, RegExp][] = [
  ["google", /^accounts\.google\.com$/, /^\/(o\/oauth2|signin|gsi|v3\/signin|servicelogin|accountchooser)/],
  ["github", /^github\.com$/, /^\/login\/oauth/],
  ["apple", /^appleid\.apple\.com$/, /^\/auth\/authorize/],
  ["microsoft", /^login\.(microsoftonline|live)\.com$/, /oauth2/],
  ["facebook", /^([a-z-]+\.)?facebook\.com$/, /^\/(v[\d.]+\/)?dialog\/oauth/],
  ["x", /^(api\.)?(twitter|x)\.com$/, /^\/(i\/|\d\/)?oauth/],
  ["linkedin", /^(www\.)?linkedin\.com$/, /^\/oauth/],
  ["gitlab", /^gitlab\.com$/, /^\/oauth/],
  ["bitbucket", /^bitbucket\.org$/, /^\/site\/oauth2/],
  ["discord", /^(www\.)?discord(app)?\.com$/, /^\/(api\/)?(v\d+\/)?oauth2/],
  ["slack", /^([a-z0-9-]+\.)?slack\.com$/, /^\/(oauth|openid)/],
  ["amazon", /^(www\.)?amazon\.[a-z.]+$/, /^\/ap\/oa/],
];

/** Hosts a provider runs: a page there never offers that provider. */
const OWN: Record<Named, RegExp> = {
  google: /(^|\.)(google\.[a-z.]+|youtube\.com)$/,
  github: /(^|\.)github\.com$/,
  apple: /(^|\.)(apple|icloud)\.com$/,
  microsoft: /(^|\.)(microsoft|microsoftonline|live|office)\.com$/,
  facebook: /(^|\.)(facebook|fb)\.com$/,
  x: /(^|\.)(twitter|x)\.com$/,
  linkedin: /(^|\.)linkedin\.com$/,
  gitlab: /(^|\.)gitlab\.com$/,
  bitbucket: /(^|\.)bitbucket\.org$/,
  discord: /(^|\.)(discord(app)?\.com|discord\.gg)$/,
  slack: /(^|\.)slack\.com$/,
  amazon: /(^|\.)amazon\.[a-z.]{2,6}$/,
};
const OTHER_SOCIAL = /(^|\.)(instagram|youtube|tiktok|reddit)\.com$/;

/** Path segments that name a provider, as auth libraries spell them. */
const SEGMENTS: [SsoProvider, RegExp][] = [
  ["google", /^google([-_]?oauth2?)?$/],
  ["github", /^github$/],
  ["apple", /^apple(id)?$/],
  ["microsoft", /^(microsoft([-_]?(online|graph|oauth2))?|azure([-_]?(ad|ad[-_]oauth2|activedirectory))?|entra(id)?|windowslive)$/],
  ["facebook", /^facebook$/],
  ["x", /^(x|twitter2?)$/],
  ["linkedin", /^linkedin([-_](openid|oidc|oauth2))?$/],
  ["gitlab", /^gitlab$/],
  ["bitbucket", /^bitbucket$/],
  ["discord", /^discord$/],
  ["slack", /^slack([-_](oidc|openid))?$/],
  ["amazon", /^amazon$/],
  ["custom", /^(saml2?|okta|oidc|sso)$/],
];
const AUTH_SEGMENT = /^(auth|oauth2?|sso|log[-_]?in|sign[-_]?(in|up)|social|connect|callback|idp|broker|authorize|authorization|openid)$/;
const AUTH_HOST = /^(auth|login|sso|id|accounts?|idp)\.|\.(auth0\.com|okta\.com|amazoncognito\.com|supabase\.co|clerk\.accounts\.dev)$/;

function url(address: string, base: string): URL | null {
  if (!address || address.length > 4_000 || address.startsWith("#")) return null;
  try {
    const parsed = new URL(address, base);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed : null;
  } catch {
    return null;
  }
}

/** Close enough to the registrable domain without the public suffix list. */
function site(host: string): string {
  const labels = host.split(".");
  const short = labels.length > 2 && labels.at(-2)!.length <= 3 && labels.at(-1)!.length === 2;
  return labels.slice(short ? -3 : -2).join(".");
}

function authorises(u: URL): Named | null {
  const path = u.pathname.toLowerCase();
  return AUTHORISE.find(([, host, p]) => host.test(u.hostname) && p.test(path))?.[0] ?? null;
}

/** `/auth/google`, `/login/github`, `?connection=google-oauth2`. */
function fromPath(u: URL, page: URL): SsoProvider | null {
  if (site(u.hostname) !== site(page.hostname) && !AUTH_HOST.test(u.hostname)) return null;
  const parts = u.pathname.toLowerCase().split("/").filter(Boolean).slice(0, 12);
  // Pages about an integration are not the integration.
  if (parts.some((p) => /^(docs?|help|blog|support|integrations?|guides?)$/.test(p))) return null;
  const named = (value: string) => SEGMENTS.find(([, re]) => re.test(value))?.[0] ?? null;
  for (let i = 0; i < parts.length; i++) {
    const provider = named(parts[i]);
    // `sso` next to `auth` names nobody in particular, but a real name may follow.
    if (!provider || provider === "custom") continue;
    if (AUTH_SEGMENT.test(parts[i - 1] ?? "") || AUTH_SEGMENT.test(parts[i + 1] ?? "")) return provider;
  }
  if (parts.some((p) => AUTH_SEGMENT.test(p))) {
    for (const key of ["provider", "connection", "identity_provider", "strategy", "idp"]) {
      const provider = named((u.searchParams.get(key) ?? "").toLowerCase().replace(/^oauth_/, ""));
      if (provider) return provider;
    }
    if (parts.some((p, i) => /^(saml2?|okta|oidc|sso)$/.test(p) && AUTH_SEGMENT.test(parts[i - 1] ?? ""))) return "custom";
  }
  return null;
}

// --- Words --------------------------------------------------------------------

/** "X (Twitter)", "X (formerly Twitter)", "X / Twitter", "Twitter/X". */
const BOTH_NAMES = /(?<![a-z])(?:x ?[(/] ?(?:formerly )?twitter ?\)?|twitter ?[(/] ?x(?![a-z]) ?\)?)/;

/** Buttons that name a provider and do something else. */
const NOT_SIGN_IN =
  /^(share|tweet|follow|star|fork|view|find us|like|watch|sponsor|visit|download|get it|available|add to|add the|install|invite|pay|buy|checkout|check out|order|donate|import|export|sync|save to|open in|subscribe)(?![a-z])|follow us|share (on|to|via)|on the app store|on google play|(pay|buy|checkout|check out|order|donate) (with|using)/;

const WHOSE = "(?:(?:your|a|an|the|my) )?";
const VERB = "(?:sign[- ]?(?:in|up|on)|log[- ]?(?:in|on)|continue|register|join|authenticate)";
const PREPOSITION = "(?:with|using|via|through)";
const END = "(?![a-z0-9])";
/** "Sign in with Google", with up to two words in between ("Sign up free with …"). */
const PHRASE = new RegExp(`${VERB}(?: [a-z]+){0,2}? ${PREPOSITION} ${WHOSE}(${ANY})${PRODUCT}${END}`);
const CONNECT = new RegExp(`(?<![a-z])connect ${PREPOSITION} ${WHOSE}(${ANY})${PRODUCT}${END}`);
const SHORT_PHRASE = new RegExp(`^(?:(?:with|using) ${WHOSE}(${ANY})(?: account)?|(${ANY}) (?:log[- ]?in|sign[- ]?(?:in|up)))$`);

// Elsewhere the order of verb and name varies, so it is enough that both are
// in a short label.
const FOREIGN =
  /(?<!\p{L})(anmelden|anmeldung|fortfahren|weiter mit|registrieren|einloggen|se connecter|connexion|continuer|s['’]inscrire|iniciar sesi[oó]n|inicia sesi[oó]n|continuar|acceder|accede|reg[ií]strate|registrarse|registrar-se|entrar|fazer login|iniciar sess[aã]o|cadastr\p{L}*|continua|accedi|registrati|iscriviti|doorgaan|inloggen|aanmelden|registreren|kontynuuj|zaloguj|zarejestruj|forts[äa]tt|logga in|registrera|devam|giri[şs]|kaydol|войти|продолжить|зарегистрироваться|вход)(?!\p{L})|ログイン|続行|続ける|登録|サインイン|サインアップ|登录|登入|继续|繼續|注册|註冊|로그인|계속|가입/u;
const FOREIGN_NAME = new RegExp(`(?<![a-z])(${ANY})${PRODUCT}(?![a-z])`);

const ENTERPRISE = /(?<![a-z])(sso|saml|single sign[- ]?on)(?![a-z])/;
const COMPANY = new RegExp(
  `${VERB} ${PREPOSITION} ${WHOSE}(?:work|company|school|organi[sz]ation|enterprise|corporate)(?: account| sso| id| credentials)?$`,
);
const ENTERPRISE_PHRASE = new RegExp(
  `(?:${VERB}|use)(?: [a-z]+){0,2}? (?:${PREPOSITION} )?${WHOSE}(?:sso|saml|single sign)|(?:sso|saml|single sign[- ]?on) (?:log[- ]?in|sign[- ]?in)`,
);

const clean = (s: string) => s.slice(0, 400).replace(/\s+/g, " ").trim().toLowerCase();
/** Over 60 characters it is prose, not a label. */
const label = (s: string) => {
  const t = clean(s).replace(BOTH_NAMES, "twitter");
  return t.length > 60 ? "" : t;
};

function fromPhrase(text: string, signInPage: boolean): SsoProvider | null {
  const english = PHRASE.exec(text) ?? (signInPage ? CONNECT.exec(text) : null);
  if (english) return providerNamed(english[1]);
  if (COMPANY.test(text) || ENTERPRISE_PHRASE.test(text)) return "custom";
  if (signInPage && ENTERPRISE.test(text)) return "custom";
  const foreign = FOREIGN.test(text) ? FOREIGN_NAME.exec(text) : null;
  return foreign ? providerNamed(foreign[1]) : null;
}

/** The provider when the label is nothing but its name. */
function bareName(text: string): Named | null {
  const name = new RegExp(`^(${ANY})(?: account| id)?$`).exec(text)?.[1];
  // A lone "x" closes things.
  return name && name !== "x" ? providerNamed(name) : null;
}

const AUTH_ATTR = /continue[-_]?with|auth|social|idp|provider|strategy|sso|log[-_]?in|sign[-_]?(in|up)|connection/i;

/** A provider named by an icon's description or by the markup. */
function fromMarkup(facts: ButtonFacts): Named | null {
  const values = [...facts.alts, ...facts.attrs].slice(0, 40).map((v) => v.slice(0, 200));
  for (const value of values) {
    const spellings = `${value} ${value.replace(/([a-z])([A-Z])/g, "$1 $2")}`.toLowerCase();
    const found = PROVIDERS.find((p) =>
      new RegExp(`(?<![a-z])(?:${p === "x" ? "twitter" : NAMES[p]})${PRODUCT}(?![a-z])`).test(spellings),
    );
    if (found) return found;
  }
  // "x" alone counts only where the markup says it is a provider.
  const x = /^data-(provider|strategy|connection)=(oauth_)?x$|social\w*__x$/i;
  return values.some((v) => x.test(v)) ? "x" : null;
}

/** Whether a button names a provider at all, however weakly. */
export function namedProvider(facts: ButtonFacts): SsoProvider | null {
  const page = url(facts.page, facts.page);
  const href = url(facts.href, facts.page);
  if (page && href && !authorises(href) && foreignProvider(href, page)) return null;
  const labels = [facts.text, facts.aria, facts.title].map(label);
  for (const text of labels) {
    const found = fromPhrase(text, true) ?? bareName(text);
    if (found) return found;
  }
  return fromMarkup(facts);
}

/** A link to some provider's site that is not this one: a profile or a repository. */
function foreignProvider(href: URL, page: URL): boolean {
  if (site(href.hostname) === site(page.hostname)) return false;
  return OTHER_SOCIAL.test(href.hostname) || PROVIDERS.some((p) => OWN[p].test(href.hostname));
}

/** The provider this button signs in with, or null. */
export function scoreButton(facts: ButtonFacts): SsoProvider | null {
  const provider = judge(facts);
  const page = url(facts.page, facts.page);
  return provider && provider !== "custom" && page && OWN[provider].test(page.hostname) ? null : provider;
}

function judge(facts: ButtonFacts): SsoProvider | null {
  const page = url(facts.page, facts.page);
  if (!page) return null;
  const all = [facts.text, facts.aria, facts.title].map(clean);
  if (all.some((t) => NOT_SIGN_IN.test(t))) return null;
  // Linking an account from a settings page is not signing in.
  if (!facts.signInPage && all.some((t) => /^(re)?(connect|link)(?![a-z])/.test(t))) return null;

  const addresses = [url(facts.href, facts.page), url(facts.action, facts.page)].filter((u) => u !== null);
  for (const u of addresses) {
    const found = authorises(u);
    if (found) return found;
  }
  for (const u of addresses) {
    if (foreignProvider(u, page)) return null;
    const found = fromPath(u, page);
    if (found) return found;
  }

  const labels = all.map(label);
  for (const text of labels) {
    const found = fromPhrase(text, facts.signInPage);
    if (found) return found;
  }

  if (!facts.signInPage) return null;
  const text = labels[0];
  const short = SHORT_PHRASE.exec(text);
  if (short) return providerNamed(short[1] ?? short[2]);
  let name = bareName(text);
  // Icon only: any text left has to be the name itself.
  if (!name && !clean(facts.text)) name = bareName(labels[1]) ?? bareName(labels[2]) ?? fromMarkup(facts);
  if (!name) return null;
  if (name === "x" && !/twitter/i.test([...all, ...facts.alts, ...facts.attrs].join(" ")) && fromMarkup(facts) !== "x") {
    return null;
  }
  const marked = facts.attrs.some((a) => AUTH_ATTR.test(a));
  // Social links in a footer come in rows too.
  return marked || facts.led || (facts.siblings > 0 && !facts.inFooter) ? name : null;
}

// --- The page -----------------------------------------------------------------

const CLICKABLE =
  'a, button, [role="button"], [role="link"], input[type="submit"], input[type="button"], input[type="image"], ' +
  '[tabindex]:not([tabindex="-1"]), [data-provider], [onclick]';
const MAX_CANDIDATES = 3_000;

/** The parent, stepping out of shadow roots. */
function up(el: Element): Element | null {
  if (el.parentElement) return el.parentElement;
  const root = el.getRootNode();
  return root instanceof ShadowRoot ? root.host : null;
}

/** The text a user reads: no styles or icon titles, slots and shadow included. */
function textOf(node: Node): string {
  let out = "";
  let budget = 80;
  const walk = (n: Node): void => {
    if (--budget < 0 || out.length > 200) return;
    if (n.nodeType === Node.TEXT_NODE) {
      out += n.nodeValue!.slice(0, 200);
      return;
    }
    if (n instanceof Element && /^(style|script|svg|noscript|template|title)$/i.test(n.localName)) return;
    const slotted = n instanceof HTMLSlotElement ? n.assignedNodes() : [];
    const root = n instanceof Element ? n.shadowRoot : null;
    const children = slotted.length ? slotted : (root ?? n).childNodes;
    for (const child of children) walk(child);
    // Block boundaries are not in the text nodes.
    out += " ";
  };
  walk(node);
  return out.replace(/\s+/g, " ").trim();
}

function facts(el: Element, signInPage: boolean): ButtonFacts {
  const alts: string[] = [];
  const attrs: string[] = [];
  const read = (node: Element) => {
    const classes = node.getAttribute("class");
    if (classes) attrs.push(classes.slice(0, 200));
    // Not `node.id`: a form with a field of that name answers with the field.
    const id = node.getAttribute("id");
    if (id) attrs.push(id.slice(0, 200));
    for (const a of [...node.attributes].slice(0, 20)) {
      if (a.name.startsWith("data-") || a.name === "name" || (a.name === "value" && node === el)) {
        attrs.push(`${a.name}=${a.value.slice(0, 200)}`);
      }
    }
  };
  read(el);
  const inner = el.querySelectorAll("*");
  for (let i = 0; i < inner.length && i < 16; i++) {
    const node = inner[i];
    read(node);
    if (node.localName === "img" || el === node) {
      alts.push(node.getAttribute("alt") ?? "");
      const src = node.getAttribute("src") ?? "";
      if (!src.startsWith("data:")) alts.push(src.split("?")[0].split("/").at(-1) ?? "");
    } else if (node.localName === "title") {
      alts.push(node.textContent?.slice(0, 100) ?? "");
    } else if (node.localName === "use") {
      alts.push(node.getAttribute("href") ?? node.getAttribute("xlink:href") ?? "");
    } else if (node.localName === "svg") {
      alts.push(node.getAttribute("aria-label") ?? "");
    }
  }
  const input = el instanceof HTMLInputElement ? el : null;
  const form = el instanceof HTMLButtonElement || input ? (el as HTMLButtonElement).form : el.closest("form");
  const submits =
    (el instanceof HTMLButtonElement && el.type === "submit") || input?.type === "submit" || input?.type === "image";
  if (input?.type === "image") alts.push(input.alt);
  return {
    text: textOf(el) || (input && input.type !== "image" ? input.value : ""),
    aria: el.getAttribute("aria-label") ?? "",
    title: el.getAttribute("title") ?? "",
    alts: alts.filter(Boolean),
    attrs,
    href: el.getAttribute("href") ?? "",
    action: submits && form ? (el.getAttribute("formaction") ?? form.getAttribute("action") ?? "") : "",
    inForm: !!form,
    inFooter: !!el.closest('footer, [role="contentinfo"]'),
    siblings: 0,
    signInPage,
    page: location.href,
  };
}

const SIGN_IN_PATH = /log[-_]?in|sign[-_]?(in|up)|register|auth|join|sso|session|account\/new/i;
const SIGN_IN_WORDS =
  /log ?in|sign ?in|sign ?up|create (an |your )?account|welcome back|register|anmelden|connexion|iniciar sesión|entrar|accedi|inloggen|zaloguj|войти|ログイン|登录|登入|로그인/i;

function onSignInPage(): boolean {
  if (SIGN_IN_PATH.test(location.pathname) || SIGN_IN_WORDS.test(document.title.slice(0, 200))) return true;
  const headings = deepQuery<HTMLElement>('h1, h2, h3, [role="heading"]').slice(0, 20);
  if (headings.some((h) => SIGN_IN_WORDS.test((h.textContent ?? "").slice(0, 120)) && isVisible(h))) return true;
  return deepQuery<HTMLInputElement>('input[type="password"]').slice(0, 10).some(isVisible);
}

/** How many buttons near `el` name some other provider. */
function neighbours(el: Element, own: SsoProvider): number {
  let box = up(el);
  for (let level = 0; box && level < 4; level++, box = up(box)) {
    let count = 0;
    const near = box.querySelectorAll(CLICKABLE);
    for (let i = 0; i < near.length && i < 30; i++) {
      if (near[i] === el || near[i].contains(el) || el.contains(near[i])) continue;
      const other = namedProvider(facts(near[i], true));
      if (other && other !== own) count++;
    }
    if (count) return count;
  }
  return 0;
}

/** Whether the text before a button ends in "with": "Or continue with" [Google]. */
function ledInto(el: Element): boolean {
  let at: Element | null = el;
  for (let level = 0; at && level < 5; level++, at = up(at)) {
    const before = at.previousElementSibling;
    const text = before && textOf(before).toLowerCase();
    if (text) return text.length <= 60 && /(sign|log|continue|register|join|anmelden|connecter|sesión).*(with|using|via|mit|avec|con)$/.test(text);
  }
  return false;
}

/** One element's provider; finding and clicking both go through here. */
function providerOf(el: Element, signInPage: () => boolean): SsoProvider | null {
  // A box around several buttons is not a button.
  if (el === document.body || el.querySelectorAll('a[href], button, [role="button"]').length > 1) return null;
  // Cheap first: most elements name no provider anywhere.
  const gathered = facts(el, false);
  const hint = `${gathered.text.slice(0, 200)} ${gathered.aria} ${gathered.title} ${gathered.href} ${gathered.action} ${gathered.alts.join(" ")} ${gathered.attrs.join(" ")}`;
  if (!MENTION.test(hint.slice(0, 4_000))) return null;
  gathered.signInPage = signInPage();
  const found = scoreButton(gathered);
  if (found || !gathered.signInPage) return found;
  const named = namedProvider(gathered);
  if (!named) return null;
  gathered.siblings = neighbours(el, named);
  gathered.led = ledInto(el);
  return scoreButton(gathered);
}

const MENTION = new RegExp(
  `${ANY.replace("x|", "(?<![a-z])x(?![a-z])|")}|sso|saml|single sign|oauth|company|organi[sz]ation|enterprise|corporate|work|school|provider=|connection=`,
  "i",
);

/** A provider's own button, drawn in its iframe. */
export function providerForFrame(el: Element | null): SsoProvider | null {
  if (el?.localName !== "iframe") return null;
  const u = url(el.getAttribute("src") ?? "", location.href);
  if (!u) return null;
  if (u.hostname === "accounts.google.com" && u.pathname.startsWith("/gsi/button")) return "google";
  if (OWN.facebook.test(u.hostname) && /\/plugins\/login_button/.test(u.pathname)) return "facebook";
  return u.hostname === "appleid.apple.com" ? "apple" : null;
}

/** The box the user sees, for a frame that is invisible or laid over a drawn button. */
function frameBox(frame: HTMLElement): HTMLElement | null {
  let box: HTMLElement = frame;
  for (let i = 0; i < 3; i++) {
    const parent = up(box);
    if (!(parent instanceof HTMLElement) || parent === document.body) break;
    const drawn = [...parent.children].some((c) => c !== box && c instanceof HTMLElement && textOf(c) && isVisible(c));
    if (!drawn && isVisible(box)) break;
    box = parent;
    if (drawn) break;
  }
  return isVisible(box) ? box : null;
}

/** 2 beside a credential field or another offer, else 0. */
function placed(el: HTMLElement, others: OAuthOffer[]): number {
  let box = up(el);
  for (let level = 0; box && box !== document.body && level < 4; level++, box = up(box)) {
    if (box.querySelector('input[type="password"], input[type="email"]')) return 2;
    if (others.some((o) => o.element !== el && box!.contains(o.element))) return 1;
  }
  return 0;
}

const area = (el: HTMLElement) => {
  const r = el.getBoundingClientRect();
  return r.width * r.height;
};

/** The providers this page offers, one button each. */
export function findOffers(): OAuthOffer[] {
  let signIn: boolean | undefined;
  const signInPage = () => (signIn ??= onSignInPage());
  const all: OAuthOffer[] = [];
  for (const element of deepQuery<HTMLElement>(CLICKABLE).slice(0, MAX_CANDIDATES)) {
    // The outermost match stands for what is inside it.
    if (all.some((o) => o.element.contains(element))) continue;
    const provider = providerOf(element, signInPage);
    if (provider && isVisible(element)) all.push({ provider, element });
    if (all.length >= 40) break;
  }
  for (const frame of deepQuery<HTMLElement>("iframe[src]").slice(0, 100)) {
    const provider = providerForFrame(frame);
    const element = provider && frameBox(frame);
    if (provider && element) all.push({ provider, element });
  }
  const best = new Map<SsoProvider, OAuthOffer>();
  for (const offer of all) {
    const held = best.get(offer.provider);
    if (!held) {
      best.set(offer.provider, offer);
      continue;
    }
    const by = placed(offer.element, all) - placed(held.element, all) || area(offer.element) - area(held.element);
    if (by > 0) best.set(offer.provider, offer);
  }
  return [...best.values()];
}

/** The provider of the button around a click's innermost target. */
export function providerForClick(target: Element | null): SsoProvider | null {
  let signIn: boolean | undefined;
  const signInPage = () => (signIn ??= onSignInPage());
  let found: SsoProvider | null = null;
  for (let el = target, level = 0; el && level < 12; el = up(el), level++) {
    if (el.localName === "iframe") found = providerForFrame(el) ?? found;
    else if (el.matches(CLICKABLE)) found = providerOf(el, signInPage) ?? found;
  }
  return found;
}
