// Pure rules about which field is which, from facts `detect.ts` gathers.
// The page wrote all of it: strings are cut before any pattern sees them, and
// no pattern here backtracks more than linearly.

// The daemon's limits; see `lib/limits.ts`, the worker's copy.
export const MAX_USERNAME = 1_000;
export const MAX_PASSWORD = 10_000;

/** A string of at most `max` characters, counted as the daemon counts them. */
export function fits(text: unknown, max: number): text is string {
  if (typeof text !== "string") return false;
  return text.length <= max || (text.length <= 2 * max && [...text].length <= max);
}

export type FormKind = "login" | "step" | "signup" | "change";

export interface FieldFacts {
  type: string;
  name: string;
  id: string;
  autocomplete: string;
  placeholder: string;
  ariaLabel: string;
  label: string;
  inputmode: string;
  /** -1 when there is none. */
  maxLength: number;
}

export interface ScopeFacts {
  /** Visible text, email, tel and password inputs, in page order. */
  fields: FieldFacts[];
  /** Texts of the buttons that send the form. */
  buttons: string[];
  /** The nearest heading before the fields, then those inside. */
  headings: string[];
  /** Texts of "forgot password" links inside. */
  links: string[];
  action: string;
  /** The form's (or container's) id, class and name. */
  formName: string;
  /** Its id and name only: utility classes such as `order-1` or `send` say nothing. */
  formId: string;
  path: string;
  title: string;
  /** Visible selects, textareas and other typed inputs beside the fields. */
  others: number;
}

/** Indexes into `ScopeFacts.fields`. */
export interface Classified {
  kind: FormKind;
  username: number | null;
  current: number | null;
  fresh: number[];
  /** A button or the field itself says sign in, not only the page around it. */
  explicit?: boolean;
}

/** Lower case words: `signIn`, `sign_in` and `/sign-in` all read "sign in". */
function words(text: string): string {
  return text
    .slice(0, 200)
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .toLowerCase()
    .replace(/[\s_\-./#?&=+:*()[\]]+/g, " ")
    .trim();
}

// en, de, fr, es, pt, it, nl, pl, sv, tr, ru, ja, zh, ko. `words` has already
// turned separators into one space. The look-behind keeps "blog in" and
// "design inspiration" out.
const LOGIN =
  /(?<![a-z])(log ?in|log ?on|sign ?in)|anmeld|einloggen|connexion|connecter|connectez|iniciar sesi|inicia sesi|acceder|accedi|accesso|entrar|inloggen|aanmelden|zaloguj|logowanie|logga in|giriş|oturum aç|войти|вход|авториз|ログイン|サインイン|登录|登錄|登入|로그인/;
const SIGNUP =
  /(?<![a-z])(sign ?up|join$|join (now|us|free|for)|get started|free trial)|reg[ií]st|create (an |a |your |my )?(new |free )?(account|profile)|account create|konto erstellen|neues konto|inscri|créer (un |mon |votre )?compte|crear (una |tu )?cuenta|iscriviti|crea (un |il tuo )?account|cadastr|criar (uma |sua )?conta|account aanmaken|zarejestruj|rejestrac|utwórz konto|załóż konto|skapa (ett )?konto|kayıt|üye ol|hesap oluştur|зарегистр|регистрац|создать (аккаунт|учетную|учётную)|新規登録|会員登録|アカウント(を)?作成|注册|註冊|创建账|創建帳|회원 ?가입|계정 만들기|가입하기/;
/** "Sign in or create account": one step for both, which counts as login. */
const COMBINED = /(log ?in|sign ?in|anmelden|connexion) (or|oder|ou|o) /;
const NEWSLETTER =
  /news ?letter|subscri|wait(ing)? ?list|mailing list|notify me|early access|abonn|suscri|bolet[ií]n|inscreva|assine|nieuwsbrief|subskry|newslett|zapisz się|prenumer|nyhetsbrev|bülten|abone|подпис|рассылк|ニュースレター|メルマガ|購読|订阅|訂閱|뉴스레터|구독/;
/** Things an address is asked for that are not signing in. */
const ELSEWHERE =
  /(?<![a-z])(contact|kontakt|contatt|contato|check ?out|billing|shipping|delivery|payment|orders?(?![a-z])|donat|kasse|paiement|caisse|pago|pagamento|afrekenen|płatno|kassan|ödeme|search|suche|recherche|buscar|búsqueda|cerca|pesquis|zoeken|szukaj|sök|arama|invit|einladen|comment|feedback|support|message|profile|settings|preferences|refer a friend|share|send(?![a-z])|download|demo|quote|book(?![a-z])|rsvp)|обратн|связ|оплат|заказ|поиск|приглас|комментар|お問い?合わせ|検索|招待|コメント|購入|支払|联系|聯繫|搜索|邀请|评论|结账|支付|문의|검색|초대|댓글|결제/;
const RECOVER =
  /forgot|reset|recover|vergessen|zurücksetzen|oublié|réinitialis|olvid|restablec|recuper|dimentic|reimposta|esquec|redefinir|vergeten|herstel|zapomn|nie pamiętam|glömt|återställ|unuttum|sıfırla|забыли|восстанов|сброс|忘|再設定|重置|잊|재설정/;
const CHANGE =
  /(change|update|set|choose) (your |my |a )?(new )?password|new password|ändern|neues passwort|changer|modifier|nouveau mot de passe|cambiar|nueva contraseña|alterar|cambia password|nuova password|wijzig|zmie[nń]|byt lösen|değiştir|сменить|изменить|новый пароль|変更|修改|更改|새 비밀번호|변경/;

const USERISH =
  /user|e ?mail|log ?in|ident|account|member|(?<![a-z])(uid|userid)|benutzer|nutzer|utilisateur|courriel|usuario|correo|utente|posta|usuário|gebruiker|użytkownik|användar|e post|kullanıcı|eposta|логин|почт|пользоват|ユーザ|メール|会員|用户|用戶|账号|帐号|帳號|邮箱|郵箱|아이디|이메일|사용자/;
const PERSON =
  /(first|last|full|given|family|sur|middle) ?name|^(f|l)name|^name$|vorname|nachname|prénom|^nom$|nombre|apellido|cognome|sobrenome|voornaam|achternaam|nazwisko|imię|förnamn|efternamn|фамилия|^имя$|お名前|氏名|姓名|이름|company|address|city|zip|postal|country/;
const ONE_TIME =
  /(?<![a-z])(otp|totp|2fa|mfa|pin|cvc|cvv|cvn|csc|sms)(?![a-z])|one ?time|(verification|security|auth|authentication|confirmation|access) ?code|two ?factor|card ?(number|num)|captcha|code de vérification|код|認証コード|確認コード|验证码|驗證碼|인증/;
const SECRET = /api ?key|token|secret|access ?key|private ?key|licen[cs]e|webhook|passphrase/;
const PASSWORD =
  /passw(or)?d|(?<![a-z])(pass|pwd|passwd)(?![a-z])|contraseña|mot de passe|kennwort|passwort|senha|wachtwoord|hasło|lösenord|parola|şifre|пароль|パスワード|密码|密碼|비밀번호/;
/** Server settings, not somewhere to sign in. */
const SERVER = /(?<![a-z])(smtp|imap|ssid|proxy|hostname|host|port)(?![a-z])/;

/** A link or page for someone who does not know their password. */
export function recovers(...texts: string[]): boolean {
  return texts.some((t) => RECOVER.test(words(t)));
}

/** Whether a button or link says it signs in or up. */
export function signsIn(text: string): boolean {
  return LOGIN.test(words(text)) || SIGNUP.test(words(text));
}

/** Asking for a code, or to confirm on another device: something only the user can do. */
const CONFIRM =
  /(sent|texted|emailed) (you )?(an? |the |your )?([a-z0-9]+ ){0,3}code|code (was|has been) sent|enter (the |your |a )?([0-9]+ )?(digit )?(verification |security |authentication |confirmation )?code|check your (e ?mail|phone|messages|texts) for (a |the |your )?code|approve (the |this |your )?(sign ?in|log ?in|request|notification)|check your (phone|device)|open your authenticator|verify (it s|it is|that it s|that it is) you|verify (it'?s|it’?s) you|verify your identity|code (wurde )?(gesendet|geschickt)|code (vous )?a été envoyé|(hemos enviado|enviamos) (un|el) código/;

export function asksForCode(text: string): boolean {
  // Not `words`, which cuts its input short.
  return CONFIRM.test(text.toLowerCase().replace(/[\s\-]+/g, " "));
}

const NEXT = /(?<![a-z])(next|continue|proceed|submit|verder|weiter|suivant|continuer|siguiente|continuar|avanti|continua|dalej|devam|далее|продолжить)(?![a-z])|次へ|下一步|다음/;
/** Buttons beside the one that sends: eyes, ways back and ways out. */
const ASIDE = /(?<![a-z])(show|hide|toggle|reveal|clear|cancel|back|close|help|passkey|security key|sso|magic link)(?![a-z])/;

/** What a sign-in button's words make of it: the one to press, a likely one, or not it. */
export function buttonRank(text: string): "login" | "next" | "plain" | "other" {
  const said = words(text);
  if (ASIDE.test(said) || RECOVER.test(said) || (SIGNUP.test(said) && !LOGIN.test(said))) return "other";
  if (LOGIN.test(said)) return "login";
  return NEXT.test(said) ? "next" : "plain";
}

interface Field {
  index: number;
  facts: FieldFacts;
  auto: string[];
  hint: string;
}

const has = (f: Field, token: string) => f.auto.includes(token);
const marked = (f: Field) => has(f, "username") || has(f, "webauthn");

function isOneTime(f: Field): boolean {
  if (has(f, "one-time-code") || f.auto.some((t) => t.startsWith("cc-"))) return true;
  if (marked(f) || has(f, "current-password") || has(f, "new-password")) return false;
  const { inputmode, maxLength } = f.facts;
  return ONE_TIME.test(f.hint) || (inputmode === "numeric" && maxLength > 0 && maxLength <= 8);
}

/** Also a password shown as text by a "show password" toggle. */
function isPassword(f: Field): boolean {
  if (f.facts.type === "password") return true;
  if (f.facts.type !== "text") return false;
  if (has(f, "current-password") || has(f, "new-password")) return true;
  const name = words(`${f.facts.name} ${f.facts.id}`);
  return PASSWORD.test(name) && !/hint|question|reminder/.test(name);
}

/** Whether a field can say who is signing in at all. */
function mayName(f: Field): boolean {
  if (f.facts.type === "password" || isOneTime(f)) return false;
  if (marked(f)) return true;
  if (/search|(?<![a-z])(q|query)(?![a-z])/.test(f.hint) || PERSON.test(words(f.facts.name))) return false;
  if (PERSON.test(words(f.facts.label)) && !USERISH.test(words(f.facts.label))) return false;
  if (f.auto.some((t) => /^(name|given-name|family-name|organization|street-address|postal-code)$/.test(t))) {
    return false;
  }
  // A telephone number only where the field says it signs in.
  return f.facts.type !== "tel" || USERISH.test(f.hint);
}

/** 0 = not a name by itself; only its place before the password speaks for it. */
function nameRank(f: Field): number {
  if (marked(f)) return 4;
  if (has(f, "email")) return 3;
  if (f.facts.type === "email") return 2;
  return USERISH.test(f.hint) ? 1 : 0;
}

/** The best name before the password, the nearest of equals; after it only if none. */
function pickName(candidates: Field[], password: number): number | null {
  const before = candidates.filter((f) => f.index < password);
  const pool = before.length ? before : candidates.filter((f) => nameRank(f) > 0);
  let best: Field | null = null;
  for (const f of pool) {
    const better = !best || nameRank(f) > nameRank(best) || (before.length > 0 && nameRank(f) === nameRank(best));
    if (better) best = f;
  }
  return best?.index ?? null;
}

export function classify(scope: ScopeFacts): Classified | null {
  const fields: Field[] = scope.fields.slice(0, 200).map((facts, index) => ({
    index,
    facts,
    auto: facts.autocomplete.slice(0, 200).toLowerCase().split(/\s+/),
    hint: words(
      [facts.name, facts.id, facts.placeholder, facts.ariaLabel, facts.label].map((s) => s.slice(0, 60)).join(" "),
    ),
  }));
  if (fields.some((f) => SERVER.test(words(`${f.facts.name} ${f.facts.id}`)))) return null;

  const buttons = scope.buttons
    .map(words)
    // "Sign up with Google" is about Google's button, not this form.
    .filter((b) => !/google|apple|git ?hub|facebook|microsoft|twitter|linked ?in|sso|passkey/.test(b));
  const headings = scope.headings.map(words);
  const where = [words(scope.action), words(scope.path)];
  const formName = words(scope.formName);
  // The one that sends the form comes first; "Create account" or "Forgot email?"
  // beside it are ways out, and say little about the form itself.
  const [main = "", ...rest] = [...buttons.filter((b) => !RECOVER.test(b))];
  const title = words(scope.title);
  const own = [...buttons, ...headings, ...where, formName];
  const said = (pattern: RegExp, texts: string[]) => texts.some((t) => pattern.test(t));

  // How strongly the scope says each: its button counts most, the title least.
  let login = 0;
  let signup = 0;
  const weigh = (texts: string[], weight: number) => {
    if (said(LOGIN, texts)) login += weight;
    if (texts.some((t) => SIGNUP.test(t) && !COMBINED.test(t))) signup += weight;
  };
  weigh([main], 4);
  weigh(rest, 1);
  weigh(headings, 2);
  weigh([...where, formName], 2);
  weigh([title], 1);

  const usable = fields.filter(mayName);
  const passwords = fields.filter((f) => isPassword(f) && !isOneTime(f));
  const real = passwords.filter((f) => {
    if (has(f, "current-password") || has(f, "new-password") || !SECRET.test(f.hint)) return true;
    // A key or token box in settings, unless it plainly signs in.
    return login > 0 || usable.some((u) => nameRank(u) > 0);
  });
  if (passwords.length && !real.length) return null;

  if (real.length) {
    const isCurrent = (f: Field) =>
      has(f, "current-password") ||
      (!has(f, "new-password") && /(?<![a-z])(old|current)|aktuell|actuel|actual|текущ|現在|当前|현재/.test(f.hint));
    const changing = said(CHANGE, own) || said(RECOVER, [buttons[0] ?? "", ...headings, ...where]);
    const username = pickName(usable, real[0].index);
    const all = real.map((f) => f.index);
    const known = real.find(isCurrent)?.index ?? null;

    if (real.length === 1) {
      const [f] = real;
      const login_ = (): Classified => ({ kind: "login", username, current: f.index, fresh: [] });
      // `current-password` on a sign-up form is a common mistake too.
      if (isCurrent(f) && !(signup >= 3 && login === 0)) return login_();
      // `new-password` on a sign-in form is a common mistake.
      const signsIn = said(LOGIN, [...buttons, ...where]) && signup === 0;
      if (has(f, "new-password") || /(?<![a-z])new|confirm/.test(f.hint)) {
        if (signsIn) return login_();
        return { kind: changing ? "change" : "signup", username, current: null, fresh: all };
      }
      // A form asking for a person's details makes an account.
      const details = fields.filter((u) => PERSON.test(u.hint)).length + scope.others;
      if (isCurrent(f) || signup > login || (login === 0 && details >= 3)) {
        return { kind: "signup", username, current: null, fresh: all };
      }
      return login_();
    }
    if (known !== null) {
      return { kind: "change", username, current: known, fresh: all.filter((i) => i !== known).slice(0, 2) };
    }
    if (real.length === 2) {
      return { kind: changing ? "change" : "signup", username, current: null, fresh: all };
    }
    if (real.every((f) => has(f, "new-password"))) {
      return { kind: "change", username, current: null, fresh: all.slice(0, 3) };
    }
    return { kind: "change", username, current: all[0], fresh: all.slice(1, 3) };
  }

  // No password: the first step of a sign-in, or nothing to do with one.
  const names = usable.filter((f) => nameRank(f) > 0);
  if (!names.length || scope.others > 0 || usable.length > 2) return null;
  const name = names.reduce((best, f) => (nameRank(f) > nameRank(best) ? f : best));
  const about = [...own, name.hint];
  if (said(NEWSLETTER, about) || said(RECOVER, [buttons[0] ?? "", ...headings, ...where].slice(login > 0 ? 1 : 0))) {
    return null;
  }
  // "Contact" or "checkout" loses only to a button or field that says sign in.
  const explicit = marked(name) || said(LOGIN, buttons);
  if (!explicit && said(ELSEWHERE, [...buttons, ...headings, ...where, words(scope.formId)])) return null;
  const step = (kind: FormKind): Classified => ({ kind, username: name.index, current: null, fresh: [], explicit });
  if (signup > login) return step("signup");
  return marked(name) || login > 0 ? step("step") : null;
}
