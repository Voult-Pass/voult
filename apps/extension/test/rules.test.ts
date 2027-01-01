import assert from "node:assert/strict";
import { test } from "node:test";

import { type Facts, type GenerateOptions, parseRules, planFor, type Rules, satisfies } from "../src/content/rules.ts";

const LOWER = "abcdefghijklmnopqrstuvwxyz";
const UPPER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS = "0123456789";
const SYMBOLS = "!@#$%^&*()-_=+[]{};:,.?|";
const PUNCTUATION = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

const facts = (given: Partial<Facts>): Facts => ({
  minlength: null,
  maxlength: null,
  pattern: null,
  passwordrules: null,
  texts: [],
  ...given,
});

/** What matters of the rules, in short: "a A 1 #" are the required classes. */
interface Expected {
  min?: number;
  max?: number | null;
  need?: string;
  symbols?: string | null;
  banned?: string;
  repeat?: number;
  classes?: number;
  off?: string;
  start?: boolean;
}

function brief(rules: Rules): Required<Expected> {
  const kind = (set: string): string =>
    [
      [LOWER, "a"],
      [UPPER, "A"],
      [DIGITS, "1"],
      [PUNCTUATION, "#"],
    ]
      .filter(([s]) => [...s].some((c) => set.includes(c)))
      .map(([, c]) => c)
      .join("|");
  const sorted = (s: string): string => [...s].sort().join("");
  return {
    min: rules.min,
    max: rules.max,
    need: rules.required.map(kind).sort().join(" "),
    symbols: rules.symbols === null ? null : sorted(rules.symbols),
    banned: sorted(rules.banned),
    repeat: rules.maxRepeat ?? 0,
    classes: rules.minClasses,
    off: `${rules.lowercase ? "" : "a"}${rules.uppercase ? "" : "A"}${rules.digits ? "" : "1"}`,
    start: rules.startLetter,
  };
}

function check(given: string | string[] | Partial<Facts>, expected: Expected): void {
  const input =
    typeof given === "string" ? facts({ texts: [given] }) : Array.isArray(given) ? facts({ texts: given }) : facts(given);
  const got = brief(parseRules(input));
  const sorted = (s: string): string => [...s].sort().join("");
  const want: Required<Expected> = {
    min: 0, max: null, need: "", symbols: null, banned: "", repeat: 0, classes: 0, off: "", start: false,
    ...expected,
  };
  if (want.symbols !== null) want.symbols = sorted(want.symbols);
  want.banned = sorted(want.banned);
  want.need = want.need.split(" ").sort().join(" ");
  assert.deepEqual(got, want, JSON.stringify(given));
}

const CASES: [string, string | string[] | Partial<Facts>, Expected][] = [
  // lengths
  ["at least", "Password must be at least 8 characters.", { min: 8 }],
  ["plus", "Use 8+ characters", { min: 8 }],
  ["minimum bare", "Password: minimum 12", { min: 12 }],
  ["range", "8-16 characters", { min: 8, max: 16 }],
  ["en dash", "Must be 8–64 characters long", { min: 8, max: 64 }],
  ["to", "Your password must be 8 to 20 characters.", { min: 8, max: 20 }],
  ["between", "Password must be between 8 and 64 characters", { min: 8, max: 64 }],
  ["no more than", "No more than 20 characters", { max: 20 }],
  ["bytes", "Maximum of 72 bytes", { max: 72 }],
  ["exactly", "Password must be exactly 16 characters", { min: 16, max: 16 }],
  ["both", "Use at least 8 characters and no more than 20 characters", { min: 8, max: 20 }],
  ["both, first bare", "At least 8 and no more than 20 characters", { min: 8, max: 20 }],
  ["or more", "Enter 10 or more characters", { min: 10 }],
  ["or fewer", "32 characters or fewer", { max: 32 }],
  ["fewer than", "Must be fewer than 65 characters", { max: 64 }],
  ["more than", "Must be more than 7 characters", { min: 8 }],
  ["up to", "Up to 128 characters allowed", {}],
  ["word number", "Use eight or more characters", { min: 8 }],
  ["length label", "Password length: 6-18", { min: 6, max: 18 }],
  ["minimum length", "Minimum length is 14", { min: 14 }],
  ["contradiction", "At least 12 characters. Max 8 characters.", { min: 12 }],

  // sites
  [
    "github",
    "Make sure it's at least 15 characters OR at least 8 characters including a number and a lowercase letter.",
    { min: 8, need: "a 1" },
  ],
  ["google", "Use 8 or more characters with a mix of letters, numbers & symbols", { min: 8, need: "a|A 1 #" }],
  [
    "apple",
    "Your password must be at least 8 characters, include a number, an uppercase letter and a lowercase letter.",
    { min: 8, need: "a A 1" },
  ],
  [
    "microsoft",
    "Passwords must have at least 8 characters and contain at least two of the following: uppercase letters, lowercase letters, numbers, and symbols.",
    { min: 8, classes: 2 },
  ],
  ["wikipedia", "It must be at least 8 characters.", { min: 8 }],
  [
    "pypi",
    "Choose a strong password that contains letters (uppercase and lowercase), numbers and special characters. It must be at least 8 characters.",
    { min: 8, need: "a A 1 #" },
  ],
  ["npm", "Password must be at least 10 characters and must not contain your username.", { min: 10 }],
  [
    "steam",
    ["At least 8 characters in length", "Is not a common password"],
    { min: 8 },
  ],
  [
    "paypal",
    "Use 8-20 characters. Include at least 1 number or symbol (like !@#$%^). No spaces.",
    { min: 8, max: 20, need: "1|#", symbols: "!@#$%^" },
  ],
  ["bank, no symbols", "Password must be 8-12 characters. Do not use special characters.", { min: 8, max: 12, symbols: "" }],
  ["bank, only", "8 to 12 characters, letters and numbers only", { min: 8, max: 12, symbols: "" }],
  ["bank, alnum", "Only letters and numbers are allowed", { symbols: "" }],
  [
    "bank, classes",
    "Must contain at least one letter and one number. No special characters.",
    { need: "1 a|A", symbols: "" },
  ],
  [
    "okta",
    ["At least 8 characters", "A lowercase letter", "An uppercase letter", "A number", "No parts of your username"],
    { min: 8, need: "a A 1" },
  ],
  [
    "auth0",
    [
      "Your password must contain:",
      "At least 8 characters",
      "At least 3 of the following:\nLower case letters (a-z)\nUpper case letters (A-Z)\nNumbers (0-9)\nSpecial characters (e.g. !@#$%^&*)",
    ],
    { min: 8, classes: 3, symbols: "!@#$%^&*" },
  ],
  [
    "keycloak",
    "Invalid password: minimum length 12. Invalid password: must contain at least 1 upper case characters.",
    { min: 12, need: "A" },
  ],
  ["keycloak special", "Invalid password: must contain at least 1 special characters.", { need: "#" }],
  ["aws", "Minimum 8 characters, including 1 uppercase, 1 lowercase, 1 number and 1 symbol", { min: 8, need: "a A 1 #" }],
  ["twitter", "Your password needs to be at least 8 characters. Include multiple words and phrases to make it more secure.", { min: 8 }],
  ["linkedin", "Password (6+ characters)", { min: 6 }],

  // classes and symbols
  ["listed", "Must contain a special character (!@#$%)", { need: "#", symbols: "!@#$%" }],
  ["one of", "Include one of !@#$", { symbols: "!@#$" }],
  ["following", "Include one of the following: !@#$%^&*.", { symbols: "!@#$%^&*" }],
  ["commas", "Allowed special characters: !, @, #", { symbols: "!@#" }],
  ["forbidden list", "Password may not contain spaces or < > & '", { banned: "<>&'" }],
  ["cannot use", "You cannot use the following characters: \\ / \" %", { banned: '\\/"%' }],
  ["uppercase", "Must contain an uppercase letter", { need: "A" }],
  ["number", "Must contain a number", { need: "1" }],
  ["upper and lower", "Use upper and lower case letters", { need: "a A" }],
  ["either", "At least one number or special character", { need: "1|#" }],
  ["optional", "You may use symbols and numbers", {}],
  ["not all digits", "Password cannot be only numbers", {}],
  ["no symbols", "Special characters are not allowed", { symbols: "" }],
  ["underscore", "Only letters, numbers and underscores", { symbols: "_" }],
  ["digits only", "Numbers only, 14 to 20 characters", { min: 14, max: 20, off: "aA", symbols: "" }],
  ["negated name", "Password cannot contain your name or email address", {}],
  ["start letter", "Password must start with a letter", { start: true }],

  // repeats
  ["no more than repeated", "No more than 2 repeated characters", { repeat: 2 }],
  ["or more identical", "Must not contain 3 or more identical characters in a row", { repeat: 2 }],
  ["no 3", "No 3 consecutive identical characters", { repeat: 2 }],
  ["not more than same", "Do not use more than 3 of the same character", {}],

  // other fields and other numbers
  ["username", "Username must be 3-20 characters", {}],
  ["username then password", ["Username must be 3-20 characters", "Password must be at least 8 characters"], { min: 8 }],
  ["phone", "Enter your 10 digit phone number", {}],
  ["phone apart", "We will text a code to +1 555 0100", {}],
  ["hours", "The link expires in 24 hours", {}],
  ["years", "You must be at least 18 years old", {}],
  ["two step", "Turn on 2-step verification", {}],
  ["history", "Cannot reuse your last 5 passwords", {}],
  ["counts", "At least 2 letters", { need: "a|A" }],

  // languages
  ["german", "Das Passwort muss mindestens 8 Zeichen lang sein.", { min: 8 }],
  ["german classes", "8 bis 20 Zeichen, mit Groß- und Kleinbuchstaben, einer Zahl und einem Sonderzeichen", { min: 8, max: 20, need: "a A 1 #" }],
  ["german none", "Keine Sonderzeichen. Höchstens 16 Zeichen.", { max: 16, symbols: "" }],
  ["french", "Au moins 12 caractères, dont une majuscule et un chiffre", { min: 12, need: "A 1" }],
  ["french max", "Maximum 30 caractères", { max: 30 }],
  ["spanish", "La contraseña debe tener entre 8 y 16 caracteres, una mayúscula y un número.", { min: 8, max: 16, need: "A 1" }],
  ["portuguese", "A senha deve ter no mínimo 8 caracteres", { min: 8 }],
  ["italian", "La password deve contenere almeno 8 caratteri", { min: 8 }],
  ["dutch", "Minimaal 10 tekens, waarvan 1 hoofdletter en 1 cijfer", { min: 10, need: "A 1" }],
  ["polish", "Hasło musi mieć co najmniej 8 znaków", { min: 8 }],
  ["swedish", "Lösenordet måste vara minst 8 tecken", { min: 8 }],
  ["japanese", "パスワードは8文字以上20文字以下で、半角の数字を含めてください。", { min: 8, max: 20, need: "1" }],
  ["japanese range", "８〜１６文字の英数字", { min: 8, max: 16, need: "1" }],
  ["chinese", "密码长度至少8个字符，不超过20个字符", { min: 8, max: 20 }],
  ["chinese range", "请输入8-20位密码，必须包含数字和大写字母", { min: 8, max: 20, need: "A 1" }],
  ["korean", "비밀번호는 8~16자의 영문, 숫자를 사용하세요", { min: 8, max: 16, need: "a|A 1" }],
  ["korean min", "비밀번호는 8자 이상이어야 합니다", { min: 8 }],
  ["russian", "Пароль должен содержать не менее 8 символов и хотя бы одну цифру", { min: 8, need: "1" }],
  ["russian range", "От 8 до 32 символов", { min: 8, max: 32 }],

  // attributes
  [
    "passwordrules",
    { passwordrules: "minlength: 8; maxlength: 16; required: lower; required: upper; required: digit; max-consecutive: 2;" },
    { min: 8, max: 16, need: "a A 1", repeat: 2, symbols: "" },
  ],
  [
    "passwordrules custom",
    { passwordrules: "required: digit, [-().&@?'#,/\"+]; allowed: lower, upper; required: [;!]" },
    { need: "1|# #", symbols: "-().@?'#,/&\";+!" },
  ],
  [
    "passwordrules bracket",
    { passwordrules: "allowed: lower, [-]]; minlength: 10", texts: ["At least 30 characters"] },
    { min: 10, off: "A1", symbols: "-]" },
  ],
  ["passwordrules nonsense", { passwordrules: "please", texts: ["At least 9 characters"] }, { min: 9 }],
  ["minlength", { minlength: 6, maxlength: 64 }, { min: 6, max: 64 }],
  ["maxlength large", { maxlength: 4096 }, {}],
  ["maxlength beats text", { maxlength: 16, texts: ["At least 20 characters"] }, { min: 16, max: 16 }],
  ["text narrows", { maxlength: 100, texts: ["Maximum 32 characters"] }, { max: 32 }],
  ["text max below minlength", { minlength: 12, texts: ["Maximum 8 characters"] }, { min: 12 }],
  ["pattern lengths", { pattern: "^(?=.*[a-z])(?=.*\\d).{8,16}$" }, { min: 8, max: 16 }],
  ["pattern open", { pattern: "[A-Za-z0-9]{12,}" }, { min: 12 }],
];

test(`${CASES.length} rule texts and attributes`, () => {
  assert.ok(CASES.length >= 60);
  const failures: string[] = [];
  for (const [name, given, expected] of CASES) {
    try {
      check(given, expected);
    } catch (error) {
      const { actual, expected: wanted } = error as { actual: object; expected: object };
      const differs = Object.entries(actual).filter(([k, v]) => v !== (wanted as Record<string, unknown>)[k]);
      failures.push(`${name}: got ${differs.map(([k, v]) => `${k}=${JSON.stringify(v)}`).join(" ")}`);
    }
  }
  assert.deepEqual(failures, []);
});

const plan = (given: Partial<Facts>): GenerateOptions[] => planFor(parseRules(facts(given)));

test("the default is long and takes every class", () => {
  assert.deepEqual(plan({})[0], {
    length: 20, lowercase: true, uppercase: true, digits: true, symbols: true,
    avoid_ambiguous: true, symbol_set: null,
  });
  assert.ok(plan({}).length <= 6);
});

test("length follows the site", () => {
  assert.equal(plan({ maxlength: 16 })[0].length, 16);
  assert.equal(plan({ minlength: 32 })[0].length, 32);
  assert.equal(plan({ minlength: 200 }).length, 0);
  assert.equal(plan({ texts: ["Password must be exactly 16 characters"] })[0].length, 16);
  assert.equal(plan({ maxlength: 128 })[0].length, 20);
});

test("nothing weak is offered", () => {
  assert.deepEqual(plan({ maxlength: 6 }), []);
  assert.deepEqual(plan({ texts: ["Numbers only, 8 to 12 characters"] }), []);
  // 8 letters and digits are about 46 bits.
  assert.ok(plan({ maxlength: 8 }).length > 0);
  for (const o of plan({ maxlength: 8 })) assert.ok(o.uppercase && o.lowercase && o.digits);
});

test("symbols follow the site", () => {
  const sets = (text: string): (string | null)[] => plan({ texts: [text] }).map((o) => (o.symbols ? o.symbol_set : ""));
  assert.equal(sets("Must contain a special character")[0], "!@#$%^&*-_=+?.");
  assert.ok(!sets("Must contain a special character").includes(""));
  assert.equal(sets("Include one of !@#$")[0], "!@#$");
  assert.deepEqual(new Set(sets("Do not use special characters")), new Set([""]));
  assert.ok(!sets("Password may not contain < > & '")[0]!.match(/[<>&']/));
  assert.deepEqual(sets("Allowed special characters: _ -").slice(0, 2), ["_-", ""]);
});

test("satisfies", () => {
  const rules = parseRules(facts({ texts: ["8-12 characters, a number. No more than 2 repeated characters."] }));
  assert.ok(satisfies("abcdefg1", rules));
  assert.ok(!satisfies("abcdefgh", rules));
  assert.ok(!satisfies("abc1", rules));
  assert.ok(!satisfies("abcdefgh12345", rules));
  assert.ok(!satisfies("aaabcde1", rules));
});

test("random rules: what the first rung makes passes", () => {
  let seed = 7;
  const random = (n: number): number => {
    seed = (seed * 48_271) % 2_147_483_647;
    return seed % n;
  };
  const some = <T>(values: T[]): T => values[random(values.length)];
  /** As the daemon does it: every chosen class at least once. */
  const sample = (o: GenerateOptions): string => {
    const classes = [
      o.lowercase ? LOWER : "",
      o.uppercase ? UPPER : "",
      o.digits ? DIGITS : "",
      o.symbols ? (o.symbol_set ?? SYMBOLS) : "",
    ]
      .map((set) => [...set].filter((c) => !(o.avoid_ambiguous && "O0l1I|".includes(c))).join(""))
      .filter(Boolean);
    const all = classes.join("");
    for (;;) {
      const password = Array.from({ length: o.length }, () => all[random(all.length)]).join("");
      if (classes.every((set) => [...set].some((c) => password.includes(c)))) return password;
    }
  };
  let feasible = 0;
  for (let i = 0; i < 3_000; i++) {
    const min = some([0, 6, 8, 10, 16, 24]);
    const texts = [
      min ? `At least ${min} characters.` : "",
      random(2) ? `No more than ${min + some([4, 8, 40, 200])} characters.` : "",
      random(2) ? "Must contain an uppercase letter." : "",
      random(2) ? "Must contain a number." : "",
      some(["", "Must contain a special character.", "Include one of !@#$", "No special characters.", "Cannot use < > & % $"]),
    ];
    const rules = parseRules(facts({ texts, maxlength: some([null, 12, 20, 64]) }));
    const options = planFor(rules);
    if (!options.length) continue;
    feasible++;
    const password = sample(options[0]);
    assert.ok(satisfies(password, rules), `${password} for ${texts.join(" ")} ${JSON.stringify(rules)}`);
  }
  assert.ok(feasible > 2_000);
});

test("4,000 hostile characters are read quickly", () => {
  const hostile = [
    "8 ".repeat(2_000),
    "at least ".repeat(500),
    "1-".repeat(2_000),
    "a ".repeat(2_000),
    "password must contain a number, 8-16 characters. ".repeat(100),
    "no 3 ".repeat(800),
    "(".repeat(4_000),
    "a".repeat(4_000),
  ];
  parseRules(facts({ texts: ["warm up"] }));
  for (const text of hostile) {
    const start = performance.now();
    parseRules(facts({ texts: [text], passwordrules: null }));
    const took = performance.now() - start;
    assert.ok(took < 50, `${text.slice(0, 20)}: ${took.toFixed(1)} ms`);
  }
});
