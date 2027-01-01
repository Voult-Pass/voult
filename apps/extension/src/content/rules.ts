// What a site asks of a new password, and the generator options that meet it.
// Everything read here is the page's and untrusted: sizes are bounded and no
// expression nests quantifiers. The top part is pure; the DOM is only touched
// by `passwordPlan`, at the bottom.

import { formOf, isVisible } from "./detect.ts";

export interface GenerateOptions {
  length: number;
  lowercase: boolean;
  uppercase: boolean;
  digits: boolean;
  symbols: boolean;
  avoid_ambiguous: boolean;
  symbol_set: string | null;
}

export interface PasswordPlan {
  options: GenerateOptions[];
  accepts(password: string): boolean;
  note: string | null;
}

export interface Facts {
  minlength: number | null;
  maxlength: number | null;
  pattern: string | null;
  passwordrules: string | null;
  texts: string[];
}

export interface Rules {
  min: number; // 0 = not said
  max: number | null;
  /** The password needs at least one character of each of these sets. */
  required: string[];
  lowercase: boolean; // false = not allowed
  uppercase: boolean;
  digits: boolean;
  /** The only symbols allowed: null = any, "" = none. */
  symbols: string | null;
  banned: string;
  maxRepeat: number | null;
  /** "3 of the following 4". */
  minClasses: number;
  startLetter: boolean;
}

const LOWER = "abcdefghijklmnopqrstuvwxyz";
const UPPER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS = "0123456789";
// The generator's own set (voult-core `generator.rs`).
const SYMBOLS = "!@#$%^&*()-_=+[]{};:,.?|";
const PUNCTUATION = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";
const AMBIGUOUS = "O0l1I|";
/** For a site that wants a symbol and does not say which: the ones hardly any site refuses. */
const COMMON = "!@#$%^&*-_=+?.";

const DEFAULT_LENGTH = 20;
const SHORTEST = 8; // the generator's limits
const LONGEST = 128;
const MIN_BITS = 45;
const MAX_TEXT = 4_000;

function blank(): Rules {
  return {
    min: 0,
    max: null,
    required: [],
    lowercase: true,
    uppercase: true,
    digits: true,
    symbols: null,
    banned: "",
    maxRepeat: null,
    minClasses: 0,
    startLetter: false,
  };
}

const unique = (s: string): string => [...new Set(s)].join("");
const punctuationOf = (s: string): string => unique([...s].filter((c) => PUNCTUATION.includes(c)).join(""));

function need(rules: Rules, set: string): void {
  if (!rules.required.includes(set)) rules.required.push(set);
}

// --- passwordrules (Apple's syntax) ------------------------------------------

/** Splits at `separator`, but not inside a `[...]` custom class. */
function split(text: string, separator: string): string[] {
  const parts: string[] = [];
  let part = "";
  let inside = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (!inside && c === separator) {
      parts.push(part);
      part = "";
      continue;
    }
    if (c === "[") inside = true;
    // "]" is itself a member when written last: "[-]]".
    else if (c === "]" && text[i + 1] !== "]") inside = false;
    part += c;
  }
  parts.push(part);
  return parts.map((p) => p.trim()).filter(Boolean);
}

function classSet(name: string): string | null {
  if (name.startsWith("[") && name.endsWith("]")) return name.slice(1, -1);
  switch (name.toLowerCase()) {
    case "lower":
      return LOWER;
    case "upper":
      return UPPER;
    case "digit":
      return DIGITS;
    case "special":
      return PUNCTUATION + " ";
    case "ascii-printable":
    case "unicode":
      return LOWER + UPPER + DIGITS + PUNCTUATION + " ";
    default:
      return null;
  }
}

/** Null when the attribute says nothing we understand. */
function parsePasswordRules(attribute: string): Rules | null {
  const rules = blank();
  let permitted = "";
  let understood = false;
  for (const property of split(attribute.slice(0, 1_000), ";")) {
    const colon = property.indexOf(":");
    if (colon < 0) continue;
    const name = property.slice(0, colon).trim().toLowerCase();
    const value = property.slice(colon + 1).trim();
    const number = /^\d{1,6}$/.test(value) ? Number(value) : null;
    if (name === "minlength" && number !== null) rules.min = Math.max(rules.min, number);
    else if (name === "maxlength" && number !== null) rules.max = Math.min(rules.max ?? number, number);
    else if (name === "max-consecutive" && number !== null && number > 0) rules.maxRepeat = number;
    else if (name === "required" || name === "allowed") {
      // A comma means "any of these".
      const set = unique(split(value, ",").map((v) => classSet(v) ?? "").join(""));
      if (!set) continue;
      permitted += set;
      if (name === "required") need(rules, set);
    } else continue;
    understood = true;
  }
  if (permitted) {
    const has = (set: string): boolean => [...set].some((c) => permitted.includes(c));
    rules.lowercase = has(LOWER);
    rules.uppercase = has(UPPER);
    rules.digits = has(DIGITS);
    rules.symbols = punctuationOf(permitted);
  }
  return understood ? rules : null;
}

// --- Text --------------------------------------------------------------------

const PASSWORD_WORD =
  /pass ?(?:word|phrase|code)|passwort|kennwort|mot de passe|contraseñ|\bclave\b|\bsenha|palavra-passe|wachtwoord|hasł|hasl|lösenord|パスワード|密码|密碼|비밀번호|암호|парол/i;
/** At the head of a sentence: it is about who signs in, not the password. */
const OTHER_FIELD =
  /^.{0,30}?(?:user ?-?(?:name|id)|nick ?name|display name|screen name|\bhandle\b|e-?mail|benutzername|nom d['’]utilisateur|identifiant|usuario|usuário|nome utente|gebruikersnaam|użytkownika|användarnamn|ユーザー|用户名|帳號|账号|아이디|логин|имя пользователя)/i;

const NUMBER_WORDS: Record<string, number> = {
  two: 2, three: 3, four: 4, five: 5, six: 6, seven: 7, eight: 8, nine: 9, ten: 10, eleven: 11,
  twelve: 12, thirteen: 13, fourteen: 14, fifteen: 15, sixteen: 16, twenty: 20,
};
const NUMBER_WORD = new RegExp(`\\b(?:${Object.keys(NUMBER_WORDS).join("|")})\\b`, "g");

const UNIT =
  "(?:characters?|chars?\\b|letters (?:and|or) (?:numbers|digits)|numbers (?:and|or) letters|letters|bytes|zeichen|stellen|caract[eè]res?|car[aá]cter(?:es)?|caratter[ei]|tekens|karakters|znak(?:ów|i)?|tecken|символ(?:ов|а)?|знак(?:ов|а)|文字|桁|个字符|個字元|字符|字元|位|글자|자리|자(?!\\p{L}{2}))";
/** Words between a number and its unit ("8 or more", "8 alphanumeric"). */
const FILLER = "((?:[\\p{L}'’-]{1,20} ){0,3}?)";
/** A count of one kind of character, not a length. */
const COUNTS_A_CLASS =
  /upper|lower|capital|special|numeric|digit|number|symbol|punct|alphabetic|unique|different|distinct|identical|repeat|consecutive|same|spécia|especia|special|majusc|minusc/;

const RANGE = new RegExp(
  `(\\d{1,4}) ?(?:${UNIT} )?(?:-|to|and|bis|und|à|et|y|e|a|tot|en|do|till|och|~|至|到|до|и) ?(\\d{1,4}) ?${FILLER}${UNIT}`,
  "gu",
);
const WORDED_RANGE =
  /(?:between|zwischen|entre|tra|tussen|mellan|length(?: of| is| must be|:)?) (\d{1,4}) ?(?:-|to|and|und|et|y|e|en|och) ?(\d{1,4})/g;
const SINGLE = new RegExp(`(\\d{1,4}) ?(\\+)? ?${FILLER}${UNIT}`, "gu");
/** A limit with no unit: only where the number ends the phrase. */
const BARE =
  /(at least|no (?:fewer|less) than|minimum(?: password)?(?: length)?(?: of| is|:)?|min\.?|mindestens|mínimo(?: de)?|no more than|at most|up to|maximum(?: password)?(?: length)?(?: of| is|:)?|max\.?) (\d{1,4})(?=$|[,;:.)]| and | but | or )/g;

const MAX_BEFORE =
  /no more than|not more than|not (?:be )?(?:longer|greater) than|maximum|\bmax\b|max\.|up to|at most|(?<!no |not |not be )(?:fewer|less) than|not exceed|limit(?:ed)? (?:of|to)|höchstens|maximal|bis zu|au plus|máximo|como mucho|no más de|no máximo|al massimo|massimo|maximaal|hoogstens|maksymalnie|najwyżej|högst|最大|最多|不超过|不超過|最长|최대|не более|максимум|не длиннее/g;
const MIN_BEFORE =
  /at least|no (?:fewer|less) than|not (?:be )?(?:fewer|less|shorter) than|minimum|\bmin\b|min\.|more than|longer than|mindestens|au moins|al menos|mínimo|pelo menos|almeno|minimo|minimaal|minstens|ten minste|najmniej|minst|至少|最少|不少于|最短|최소|не менее|минимум|\bот /g;
const MAX_AFTER = /^ ?(?:long )?(?:or (?:less|fewer|shorter)|max|maximum|at most|oder weniger|au maximum|como máximo|以下|以内|まで|이하|이내|以內)/;
const EXACT =
  /exact|genau|exactement|exactamente|exatamente|esattamente|precies|dokładnie|exakt|ровно|ちょうど|정확히|必须(?:为|是)\s?$/;

const CLASSES = {
  lower: /lower[ -]?case|small letter|kleinbuchstabe|minuscule|minúscul|minuscol|kleine letter|mał[aąe]j? liter|\bgemen|liten bokstav|小文字|小写|小寫|소문자|строчн/,
  upper: /upper[ -]?case|capital|gro(?:ß|ss)buchstabe|gro(?:ß|ss)- und klein|upper (?:and|&|\/) ?lower|majuscule|mayúscul|maiúscul|maiuscol|hoofdletter|wielk[\p{L}]{0,3} liter|versal|stor bokstav|大文字|大写|大寫|대문자|заглавн|прописн/u,
  digit: /numbers?\b|numerals?|numeric|digits?\b|zahl|ziffer|chiffre|número|dígito|numeros?\b|cifr[ae]|cijfer|cyfr|siffr|数字|數字|숫자|цифр/,
  symbol: /special(?:ty)? char|symbols?\b|punctuation|non[- ]?alpha|sonderzeichen|spécia[lu]|símbolo|simbolo|car[aá]cter(?:es)? especia|caratter[ei] special|speciaal teken|speciale tekens|leesteken|specjaln|specialtecken|記号|特殊字符|特殊符号|符号|특수 ?문자|спецсимвол|специальн/,
  letter: /letters?\b|buchstabe|lettres?\b|\bletras?\b|lettera|lettere|\bliter[aęy]|bokstav|bokstäv|英字|字母|영문|букв/,
};
const SETS = { lower: LOWER, upper: UPPER, digit: DIGITS, symbol: PUNCTUATION };
const WORD_SYMBOLS: [RegExp, string][] = [
  [/underscore/, "_"],
  [/hyphen|\bdash/, "-"],
  [/\bperiods?\b|\bdots?\b/, "."],
];

// Not `\b`: to it "may" is a word of its own in "mayúscula".
const NEGATED =
  /(?<!\p{L})(?:no|not|cannot|can't|can’t|don't|don’t|without|never|avoid|nicht|keine?|pas|sans|sin|sem|senza|non|geen|bez|inte|не)(?!\p{L})|n't(?!\p{L})|不能|不可|不得|できません|없|нельзя/u;
const OPTIONAL =
  /(?<!\p{L})(?:may|can|could|optional(?:ly)?|recommend\p{L}{0,3}|consider|allow(?:ed|s)?|permitted|stronger|tip|kann|peut|puede|pode|può|mag|można|får|можно)(?!\p{L})|可以|できます/u;
const ONLY = /\bonly\b|\bnur\b|uniquement|seulement|\bsolo\b|sólo|somente|apenas|\balleen\b|tylko|endast|только|のみ|仅|僅|只能/;
const FORBIDS =
  /\b(?:cannot|can't|can’t|must not|may not|should not|do not|don't) (?:\w{1,12} )?(?:contain|include|use|have)|\b(?:no|without) |\bnot (?:be )?(?:allowed|permitted|supported|accepted|valid)|forbidden|disallowed|nicht (?:erlaubt|zulässig|enthalten)|\bkeine\b|pas autorisé|ne (?:doit|peut) pas|no (?:puede|debe)|não (?:pode|deve)|non (?:può|deve)|使用できません|不能包含|不支持|사용할 수 없|не должен|нельзя/;
const EXCEPTION = /other than|except|apart from|besides|außer|sauf|excepto|salvo/;
/** Negates the class named right after it. */
const NO_CLASS = (kind: string): RegExp =>
  new RegExp(
    `(?:\\bno|\\bwithout|not contain|not include|not use|cannot contain|can't contain|can’t contain|\\bkeine?|pas de|sans|\\bsin|\\bsem|senza|\\bgeen|\\bbez|\\binga) (?:any )?(?:${kind})` +
      `|(?:${kind})(?:s|es|n)?(?: characters?)? (?:(?:are|is) )?(?:not (?:allowed|permitted|supported|accepted)|nicht (?:erlaubt|zulässig))`,
    "u",
  );
const NO_SYMBOL = NO_CLASS("special char\\w{0,6}|symbols?|punctuation|sonderzeichen|caractères? spécia\\w{0,3}|caracteres especia\\w{0,3}|símbolos?|speciale tekens|znaków specjalnych|specialtecken|non-alphanumeric\\w{0,12}");
const NO_SYMBOL_CJK = /(?:記号|特殊字符|특수 ?문자|спецсимвол\w{0,3}).{0,8}?(?:使用できません|不能|不可|不支持|없|нельзя|не допуск)/;
const NO_DIGIT = NO_CLASS("numbers?(?! of)|digits?");

/** One sentence each, lower-cased, digits and widths made plain. */
function sentences(texts: string[]): string[][] {
  let budget = MAX_TEXT;
  const blocks: string[][] = [];
  for (const text of texts) {
    if (budget <= 0) break;
    const plain = text
      .slice(0, budget)
      .normalize("NFKC")
      .toLowerCase()
      .replace(/[‐-―−〜～]/g, "-")
      .replace(/\b(e\.g\.|i\.e\.)/g, "eg")
      .replace(/\b(min|max)\./g, "$1")
      .replace(/(\d)[,.](?=000\b)/g, "$1");
    budget -= plain.length;
    const block = plain
      // A full stop ends a sentence after a word, not inside a list of symbols.
      .split(/[\r\n•。；]+|(?<=[\p{L}\d)\]][.!?;]) +|,? (?:and|but) (?=cannot|can't|must not|may not|should not)/u)
      .map((s) => s.replace(/\s+/g, " ").trim().replace(NUMBER_WORD, (word) => String(NUMBER_WORDS[word])))
      .filter((s) => s && !(OTHER_FIELD.test(s) && !PASSWORD_WORD.test(s)));
    blocks.push(block);
  }
  return blocks;
}

interface Limits {
  min: number;
  max: number | null;
}

function lastIndex(text: string, pattern: RegExp): number {
  let at = -1;
  for (const match of text.matchAll(pattern)) at = match.index + match[0].length;
  return at;
}

function lengthsIn(sentence: string, limits: Limits): void {
  // Numbers below 4 count characters of a kind, they are no password length.
  const atLeast = (n: number): void => {
    if (n >= 4 && n <= 1_000) limits.min = Math.max(limits.min, n);
  };
  const atMost = (n: number): void => {
    if (n >= 4 && n <= 1_000) limits.max = Math.min(limits.max ?? n, n);
  };
  const range = (low: number, high: number): void => {
    if (low <= high) {
      atLeast(low);
      atMost(high);
    }
  };
  let rest = sentence;
  const blankOut = (match: string): string => " ".repeat(match.length);
  rest = rest.replace(RANGE, (match, low, high, filler) => {
    if (COUNTS_A_CLASS.test(filler ?? "")) return match;
    // "15 characters or at least 8" is not a range.
    range(Number(low), Number(high));
    return blankOut(match);
  });
  rest = rest.replace(WORDED_RANGE, (match, low, high) => {
    range(Number(low), Number(high));
    return blankOut(match);
  });
  // "15 characters OR at least 8 ...": either will do, so the smaller binds.
  const alternatives: number[] = [];
  const either = / or | oder | ou |または|或|또는| или /.test(rest);
  for (const match of rest.matchAll(SINGLE)) {
    const [whole, digits, plus, filler = ""] = match;
    if (COUNTS_A_CLASS.test(filler)) continue;
    let n = Number(digits);
    const before = rest.slice(Math.max(0, match.index - 40), match.index);
    const after = rest.slice(match.index + whole.length, match.index + whole.length + 24);
    const max = lastIndex(before, MAX_BEFORE);
    const min = lastIndex(before, MIN_BEFORE);
    if (EXACT.test(before)) range(n, n);
    else if (plus || /or (?:more|longer|greater)|以上|이상/.test(filler) || /^ ?(?:long )?(?:or (?:more|longer)|以上|이상)/.test(after)) {
      alternatives.push(n);
    } else if (MAX_AFTER.test(after) || /or (?:less|fewer)/.test(filler)) atMost(n);
    else if (max >= 0 && max >= min) {
      if (/(?:fewer|less) than $/.test(before)) n -= 1;
      atMost(n);
    } else {
      if (/(?<!no |not )(?:more|longer) than $/.test(before)) n += 1;
      alternatives.push(n);
    }
  }
  const lengths = alternatives.filter((n) => n >= 4);
  if (lengths.length) atLeast(either ? Math.min(...lengths) : Math.max(...lengths));
  for (const [, marker, digits] of rest.matchAll(BARE)) {
    if (/^(?:at least|no (?:fewer|less)|min|mindestens|mínimo)/.test(marker)) atLeast(Number(digits));
    else atMost(Number(digits));
  }
}

/** Symbols written out in a sentence: "(!@#$)", "< > &", "!, @, #". */
function listed(sentence: string, forbidding: boolean): string {
  let found = "";
  const tokens = sentence.split(" ");
  let open = false;
  tokens.forEach((raw, i) => {
    // Brackets around the list are not part of it: "(!@#)", "(like !@#)".
    let token = raw.startsWith("(") ? raw.slice(1) : raw;
    if (raw.startsWith("(") || open) token = token.replace(/\)[.,:]?$/, "");
    open = raw.startsWith("(") ? token === raw.slice(1) : open && token === raw;
    if (token.length === 2 && token.endsWith(",")) token = token[0];
    // A closing full stop may be punctuation of the sentence: an allowed list
    // loses nothing by leaving it out.
    if (!forbidding && i === tokens.length - 1 && token.length > 1) token = token.replace(/\.$/, "");
    if (token && [...token].every((c) => PUNCTUATION.includes(c))) found += token;
  });
  return unique(found);
}

const REPEATS =
  /(?:no|not) (?:\w{1,10} )?more than (\d) (?:\w{1,12} )?(?:identical|repeat\w{0,3}|same|consecutive|sequential)[^,.;]{0,40}|(?:no|not|avoid|cannot|can't|without)\b[^,.;]{0,30}?\b(\d) (?:or more )?(?:\w{1,12} )?(?:identical|repeat\w{0,3}|same|consecutive)[^,.;]{0,40}/;

function classesIn(sentence: string, rules: Rules, choosing: boolean): void {
  const forbidding = FORBIDS.test(sentence) && !EXCEPTION.test(sentence);
  const symbols = listed(sentence, forbidding);
  const has = (kind: keyof typeof CLASSES): boolean => CLASSES[kind].test(sentence);
  const words = WORD_SYMBOLS.filter(([word]) => word.test(sentence)).map(([, c]) => c).join("");

  if (/(?:start|begin)s? with (?:a|an) letter|first character (?:must be|is) a letter|mit einem buchstaben beginnen|commencer par une lettre/.test(sentence)) {
    rules.startLetter = true;
    return;
  }

  // "Only letters and numbers": everything not named is out.
  if (ONLY.test(sentence) && !/(?:not|cannot|can't|nicht)\b.{0,20}(?:only|just|nur)\b/.test(sentence)) {
    const alnum = /(?<!non[- ]?)alpha-?numeric|英数字|영문.{0,4}숫자/.test(sentence);
    const letters = alnum || has("letter") || has("lower") || has("upper");
    const digits = alnum || has("digit");
    if (letters || digits) {
      if (!digits) rules.digits = false;
      if (!letters) rules.lowercase = rules.uppercase = false;
      if (has("lower") && !has("upper")) rules.uppercase = false;
      if (has("upper") && !has("lower")) rules.lowercase = false;
      if (symbols + words) rules.symbols = unique(symbols + words);
      else if (!has("symbol")) rules.symbols = "";
      return;
    }
  }

  if (NO_SYMBOL.test(sentence) || NO_SYMBOL_CJK.test(sentence)) {
    if (!EXCEPTION.test(sentence)) rules.symbols = "";
    else if (symbols + words) rules.symbols = unique(symbols + words);
  }
  if (NO_DIGIT.test(sentence)) rules.digits = false;

  if (forbidding) {
    if (symbols && rules.symbols !== "") rules.banned = unique(rules.banned + symbols);
    return;
  }
  const oneOf = /one of|following|any of/.test(sentence);
  if (symbols && (has("symbol") || oneOf || /allowed|permitted|accepted/.test(sentence)) && (symbols.length > 1 || oneOf)) {
    rules.symbols = unique((rules.symbols ?? "") + symbols + words);
  } else if (words && has("symbol") && /allowed|permitted|such as|\(/.test(sentence)) {
    rules.symbols = unique((rules.symbols ?? "") + words);
  }

  // "No less than 8, with a number" negates nothing.
  const plain = sentence.replace(/(?:no|not) (?:less|fewer|more) than|не (?:менее|более)/g, " ");
  if (NEGATED.test(plain) || OPTIONAL.test(sentence) || choosing) return;
  if (/phone|card number|account number|telephone|\bzip\b/.test(sentence)) return;
  // "A number or a symbol" is one requirement that either meets.
  const joined = (Object.keys(SETS) as (keyof typeof SETS)[]).filter(has);
  const either = joined.length === 2 && /(?:number|digit|symbol|character|letter)s?,? or (?:a |an |1 |one )?(?:special|symbol|number|digit|punct|upper|capital)/.test(sentence);
  if (either) need(rules, joined.map((k) => SETS[k]).join(""));
  else for (const kind of joined) need(rules, SETS[kind]);
  if (!joined.includes("lower") && !joined.includes("upper") && has("letter")) need(rules, LOWER + UPPER);
}

const CHOICE =
  /(\d) (?:of|out of|from|von|des|de(?: los| las| as| os)?) (?:the |these |den |these )?(?:following|these|folgenden|suivants|siguientes|[345]\b)|(\d) (?:of the )?(?:different )?(?:character )?(?:types|classes|categories|kinds|groups)\b/;

function parseText(texts: string[]): Rules {
  const rules = blank();
  const limits: Limits = { min: 0, max: null };
  const all = sentences(texts).flat();
  for (const sentence of all) {
    const choice = CHOICE.exec(sentence);
    const n = Number(choice?.[1] ?? choice?.[2] ?? 0);
    if (n >= 2 && n <= 4) rules.minClasses = Math.max(rules.minClasses, n);
  }
  for (let sentence of all) {
    const repeat = REPEATS.exec(sentence);
    if (repeat) {
      // "no more than 2" allows two; "no 3 in a row" allows two as well.
      const n = repeat[1] ? Number(repeat[1]) : Number(repeat[2]) - 1;
      if (n >= 1) rules.maxRepeat = Math.min(rules.maxRepeat ?? n, n);
      sentence = sentence.replace(repeat[0], " ");
    }
    lengthsIn(sentence, limits);
    classesIn(sentence, rules, rules.minClasses > 0);
  }
  // A text that contradicts itself is misread somewhere: keep the minimum.
  rules.min = limits.min;
  rules.max = limits.max !== null && limits.max < limits.min ? null : limits.max;
  return rules;
}

// --- Putting it together -----------------------------------------------------

/**
 * The lengths a `pattern` ends in (".{8,16}", "[a-z0-9]{8,}"). Read off the
 * source, never run here: whether a password matches is the browser's answer.
 */
function patternLengths(pattern: string): Limits {
  const end = /[.\]]\{(\d{1,3})(,(\d{0,4}))?\}\)?\$?$/.exec(pattern.slice(-24));
  if (!end) return { min: 0, max: null };
  const min = Number(end[1]);
  return { min, max: end[2] === undefined ? min : end[3] ? Number(end[3]) : null };
}

export function parseRules(facts: Facts): Rules {
  const said = facts.passwordrules ? parsePasswordRules(facts.passwordrules) : null;
  // `passwordrules` is written for generators, so prose is not consulted.
  const rules = said ?? parseText(facts.texts);
  const pattern = !said && facts.pattern ? patternLengths(facts.pattern) : { min: 0, max: null };
  const minlength = facts.minlength !== null && facts.minlength > 0 ? facts.minlength : 0;
  const maxlength = facts.maxlength !== null && facts.maxlength > 0 ? facts.maxlength : null;

  // The field and its pattern are enforced; text that disagrees with them is wrong.
  const caps = [maxlength, pattern.max].filter((n): n is number => n !== null);
  const hard = caps.length ? Math.min(...caps) : null;
  const floor = Math.max(minlength, pattern.min);
  let max = rules.max;
  if (max !== null && max < floor) max = null;
  if (hard !== null) max = Math.min(max ?? hard, hard);
  let min = Math.max(rules.min, floor);
  if (max !== null && min > max) min = max;
  return { ...rules, min, max: max !== null && max >= LONGEST ? null : max };
}

export function satisfies(password: string, rules: Rules): boolean {
  const chars = [...password];
  if (chars.length < rules.min || (rules.max !== null && chars.length > rules.max)) return false;
  let run = 0;
  for (let i = 0; i < chars.length; i++) {
    const c = chars[i];
    if (LOWER.includes(c)) {
      if (!rules.lowercase) return false;
    } else if (UPPER.includes(c)) {
      if (!rules.uppercase) return false;
    } else if (DIGITS.includes(c)) {
      if (!rules.digits) return false;
    } else if (rules.banned.includes(c) || (rules.symbols !== null && !rules.symbols.includes(c))) return false;
    run = c === chars[i - 1] ? run + 1 : 1;
    if (rules.maxRepeat !== null && run > rules.maxRepeat) return false;
  }
  if (rules.startLetter && !/^[a-z]/i.test(password)) return false;
  if (rules.required.some((set) => !chars.some((c) => set.includes(c)))) return false;
  const classes = [LOWER, UPPER, DIGITS].filter((set) => chars.some((c) => set.includes(c))).length;
  const symbol = chars.some((c) => !(LOWER + UPPER + DIGITS).includes(c));
  return classes + Number(symbol) >= rules.minClasses;
}

function bits(o: GenerateOptions): number {
  const size = (set: string): number => [...set].filter((c) => !(o.avoid_ambiguous && AMBIGUOUS.includes(c))).length;
  const alphabet =
    (o.lowercase ? size(LOWER) : 0) +
    (o.uppercase ? size(UPPER) : 0) +
    (o.digits ? size(DIGITS) : 0) +
    (o.symbols ? size(o.symbol_set ?? SYMBOLS) : 0);
  return alphabet ? o.length * Math.log2(alphabet) : 0;
}

/** Options to ask the generator for, best first. Empty: do not offer to generate. */
export function planFor(rules: Rules): GenerateOptions[] {
  // The generator makes no fewer than 8, so a shorter limit cannot be met.
  if ((rules.max !== null && rules.max < SHORTEST) || rules.min > LONGEST) return [];
  const length = Math.min(rules.max ?? LONGEST, Math.max(rules.min, DEFAULT_LENGTH));
  const needs = (set: string): boolean => rules.required.some((r) => [...r].every((c) => set.includes(c)));
  const symbolNeeded = needs(PUNCTUATION + " ");

  const usable = (set: string): string =>
    [...set].filter((c) => (rules.symbols === null || rules.symbols.includes(c)) && !rules.banned.includes(c)).join("");
  // With a list from the site that list is the best set; unasked, the generator's own.
  let first: string | null = null;
  if (rules.symbols !== null) first = usable(rules.symbols);
  else if (symbolNeeded) first = usable(COMMON);
  else if (rules.banned) first = usable(SYMBOLS);

  const rung = (symbols: string | null, uppercase = true, lowercase = true): GenerateOptions | null => {
    const set = symbols === null ? null : punctuationOf(symbols);
    const on = set === null || set !== "";
    // "|" looks like l and 1: left in only if the site allows nothing else.
    const avoid = !(on && set !== null && [...set].every((c) => AMBIGUOUS.includes(c)));
    const options: GenerateOptions = {
      length,
      lowercase: lowercase && rules.lowercase,
      uppercase: uppercase && rules.uppercase,
      digits: rules.digits,
      symbols: on,
      avoid_ambiguous: avoid,
      symbol_set: on ? set : null,
    };
    // A rung that lacks what the site requires can never pass.
    const alphabet =
      (options.lowercase ? LOWER : "") +
      (options.uppercase ? UPPER : "") +
      (options.digits ? DIGITS : "") +
      (on ? (set ?? SYMBOLS) : "");
    if (rules.required.some((r) => ![...r].some((c) => alphabet.includes(c)))) return null;
    const classes = [options.lowercase, options.uppercase, options.digits, on].filter(Boolean).length;
    if (classes < rules.minClasses) return null;
    return bits(options) >= MIN_BITS ? options : null;
  };

  const ladder = [
    rung(first),
    rung(usable("!@#$")),
    rung(usable("-_")),
    rung(""),
    // For a `pattern` that takes less than the text let on.
    rung("", false),
    rung("", false, false),
  ];
  const seen = new Set<string>();
  return ladder.filter((o): o is GenerateOptions => {
    if (!o || seen.has(JSON.stringify(o))) return false;
    seen.add(JSON.stringify(o));
    return true;
  });
}

// --- The page ----------------------------------------------------------------

const RULE_LIST = /pass\w{0,6}[-_]?\w{0,12}?(?:rule|require|hint|strength|polic|criteria|help)|(?:rule|require|hint|strength|polic)\w{0,6}[-_]?pass/i;
const INLINE = new Set(["A", "ABBR", "B", "CODE", "EM", "FONT", "I", "KBD", "MARK", "SMALL", "SPAN", "STRONG", "SUB", "SUP", "U"]);
const NOT_PROSE = new Set(["BUTTON", "NOSCRIPT", "OPTION", "SCRIPT", "SELECT", "STYLE", "TEMPLATE", "TEXTAREA"]);
const MAX_NODES = 3_000;

/** `textContent`, but stops reading once there is enough. */
function textOf(root: Node, limit = 600): string {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let text = "";
  for (let i = 0; i < 200 && text.length < limit && walker.nextNode(); i++) {
    // List items become sentences of their own.
    text += `${walker.currentNode.textContent}\n`;
  }
  return text.slice(0, limit);
}

/**
 * Visible text near the fields, nearest first. Text after a field belongs to
 * that field, so what follows a user name box counts only if it names the
 * password.
 */
function nearby(scope: ParentNode, fields: HTMLInputElement[]): string[] {
  const walker = document.createTreeWalker(scope as Node, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
    acceptNode: (node) =>
      node instanceof Element && NOT_PROSE.has(node.tagName) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
  });
  interface Chunk {
    at: number;
    text: string;
    block: Element | null;
    after: "start" | "password" | "other";
  }
  const chunks: Chunk[] = [];
  let after: Chunk["after"] = "start";
  let fieldAt = 0;
  for (let at = 0; at < MAX_NODES && walker.nextNode(); at++) {
    const node = walker.currentNode;
    if (node instanceof HTMLInputElement) {
      if (node === fields[0]) fieldAt = at;
      if (node.type === "password" || fields.includes(node)) after = "password";
      else if (!["hidden", "checkbox", "radio", "submit", "button"].includes(node.type)) after = "other";
    } else if (node instanceof HTMLLabelElement && node.control && fields.includes(node.control as HTMLInputElement)) {
      after = "password";
    } else if (node.nodeType === Node.TEXT_NODE && node.textContent?.trim()) {
      let block = node.parentElement;
      while (block && INLINE.has(block.tagName)) block = block.parentElement;
      const last = chunks.at(-1);
      const text = node.textContent.slice(0, 600);
      if (last && last.block === block && last.after === after) {
        if (last.text.length < 600) last.text += ` ${text}`;
      } else chunks.push({ at, text, block, after });
    }
  }
  let budget = MAX_TEXT;
  const texts: string[] = [];
  for (const chunk of chunks.sort((a, b) => Math.abs(a.at - fieldAt) - Math.abs(b.at - fieldAt))) {
    if (budget <= 0) break;
    const own = chunk.after === "password" || PASSWORD_WORD.test(chunk.text);
    // Text above the first field is the form's heading or the field's hint.
    if (!own && !(chunk.after === "start" && chunk.at < fieldAt)) continue;
    if (!chunk.block || !isVisible(chunk.block as HTMLElement)) continue;
    const text = chunk.text.slice(0, budget);
    budget -= text.length;
    texts.push(text);
  }
  return texts;
}

function gather(field: HTMLInputElement): Facts {
  const form = formOf(field);
  const fields = [field, ...(form?.fresh ?? []).filter((f) => f !== field)];
  const root = field.getRootNode() as Document | ShadowRoot;
  const facts: Facts = { minlength: null, maxlength: null, pattern: null, passwordrules: null, texts: [] };
  const low = (n: number): void => void (n > 0 && (facts.minlength = Math.max(facts.minlength ?? 0, n)));
  const high = (n: number): void => void (n > 0 && (facts.maxlength = Math.min(facts.maxlength ?? n, n)));
  // What is tied to the field comes first, hidden or not.
  const texts: (string | null | undefined)[] = [];
  let scope: ParentNode | null = form?.scope ?? field.form;
  if (!scope) {
    let up: HTMLElement | null = field.parentElement;
    for (let i = 0; i < 4 && up?.parentElement && up.parentElement !== document.body; i++) up = up.parentElement;
    scope = up;
  }

  for (const f of fields) {
    low(f.minLength);
    high(f.maxLength);
    facts.pattern ??= f.getAttribute("pattern")?.slice(0, 1_000) || null;
    facts.passwordrules ??= f.getAttribute("passwordrules");
    const ids = `${f.getAttribute("aria-describedby") ?? ""} ${f.getAttribute("aria-errormessage") ?? ""}`;
    for (const id of ids.split(/\s+/).filter(Boolean).slice(0, 8)) {
      const described = root.getElementById(id);
      if (described) texts.push(textOf(described));
    }
    for (const name of ["title", "placeholder", "aria-label"]) texts.push(f.getAttribute(name)?.slice(0, 600));
    for (const label of [...(f.labels ?? [])].slice(0, 3)) texts.push(textOf(label));
    for (const { name, value } of [...f.attributes].slice(0, 60)) {
      if (!name.startsWith("data-")) continue;
      // Validation libraries keep the limits here (data-val-length-max, data-minlength).
      if (/min-?length$|length-min$/.test(name)) low(Number(value) || 0);
      else if (/max-?length$|length-max$/.test(name)) high(Number(value) || 0);
      else if (/rule|hint|valid|error|require|msg|message|title|pass/.test(name)) texts.push(value.slice(0, 600));
    }
  }
  if (scope) {
    const tied = scope.querySelectorAll('[id*="pass" i], [class*="pass" i]');
    for (let i = 0, taken = 0; i < tied.length && i < 200 && taken < 4; i++) {
      const el = tied[i];
      if (!RULE_LIST.test(`${el.id} ${el.getAttribute("class") ?? ""}`)) continue;
      texts.push(textOf(el));
      taken++;
    }
    texts.push(...nearby(scope, fields));
  }
  // The same hint is often found twice.
  facts.texts = [...new Set(texts.filter((t): t is string => !!t?.trim()))];
  return facts;
}

/** Null: do not offer to generate, nothing strong enough would be taken. */
export function passwordPlan(field: HTMLInputElement): PasswordPlan | null {
  const facts = gather(field);
  const rules = parseRules(facts);
  const options = planFor(rules);
  if (!options.length) return null;

  // Asked of an input of our own, so the page's field and events stay untouched.
  const probe = document.createElement("input");
  if (facts.pattern) probe.pattern = facts.pattern;
  const length = options[0].length;
  return {
    options,
    accepts: (password) => {
      if (!satisfies(password, rules)) return false;
      probe.value = password;
      return !probe.validity.patternMismatch;
    },
    note: length === DEFAULT_LENGTH ? null : `${length} characters, as this site asks`,
  };
}
