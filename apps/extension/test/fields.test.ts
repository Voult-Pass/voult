import assert from "node:assert/strict";
import { test } from "node:test";

import { asksForCode, buttonRank, classify, fits, type FieldFacts, type ScopeFacts } from "../src/content/fields.ts";

/** "type:name" plus whatever else the real field says. */
function f(spec: string, more: Partial<FieldFacts> = {}): FieldFacts {
  const [type, name = ""] = spec.split(":");
  const empty = { id: "", autocomplete: "", placeholder: "", ariaLabel: "", label: "", inputmode: "" };
  return { type, name, ...empty, maxLength: -1, ...more };
}
const ac = (autocomplete: string) => ({ autocomplete });
const label = (text: string) => ({ label: text });

type More = Partial<Omit<ScopeFacts, "fields">>;
function scope(fields: FieldFacts[], more: More = {}): ScopeFacts {
  const none = { buttons: [], headings: [], links: [], action: "", formName: "", formId: "", path: "/", title: "", others: 0 };
  return { fields, ...none, ...more };
}

/** kind, then username / current / fresh as field indexes; "-" for none. */
type Want = `${string} ${string} ${string} ${string}` | null;
function read(s: ScopeFacts): string | null {
  const r = classify(s);
  return r && `${r.kind} ${r.username ?? "-"} ${r.current ?? "-"} ${r.fresh.join(",") || "-"}`;
}

const user = f("text:username");
const email = f("email:email");
const pw = f("password:password");

const cases: [string, ScopeFacts, Want][] = [
  // Sign in.
  ["GitHub", scope(
    [f("text:login", { id: "login_field", ...ac("username") }), f("password:password", ac("current-password"))],
    { buttons: ["Sign in"], action: "/session", path: "/login" }), "login 0 1 -"],
  ["Wikipedia", scope(
    [f("text:wpName", ac("username")), f("password:wpPassword", ac("current-password"))],
    { buttons: ["Log in"], path: "/w/index.php" }), "login 0 1 -"],
  ["WordPress wp-login", scope(
    [f("text:log", { id: "user_login" }), f("password:pwd", { id: "user_pass" })],
    { buttons: ["Log In"], formName: "loginform", path: "/wp-login.php" }), "login 0 1 -"],
  ["Hacker News, login half", scope([f("text:acct"), f("password:pw")], { buttons: ["login"] }), "login 0 1 -"],
  ["ASP.NET", scope(
    [f("text:ctl00$Main$UserName"), f("password:ctl00$Main$Password")],
    { buttons: ["Log in"], path: "/Account/Login.aspx" }), "login 0 1 -"],
  ["Auth0", scope([f("text:username", ac("email")), f("password:password", ac("current-password"))],
    { buttons: ["Continue"], headings: ["Welcome"], path: "/u/login" }), "login 0 1 -"],
  ["Keycloak", scope([user, pw], { buttons: ["Sign In"], formName: "kc-form-login" }), "login 0 1 -"],
  ["Okta", scope([f("text:identifier", ac("username")), f("password:credentials.passcode")],
    { buttons: ["Sign in"] }), "login 0 1 -"],
  ["Discourse modal", scope(
    [f("email:login", { id: "login-account-name", ...ac("username") }), f("password:password", { id: "login-account-password" })],
    { buttons: ["Log In"], headings: ["Welcome back"] }), "login 0 1 -"],
  ["Amazon password step", scope([f("password:password", ac("current-password"))],
    { buttons: ["Sign in"], path: "/ap/signin" }), "login - 0 -"],
  ["unmarked password alone", scope([pw], { buttons: ["Unlock"] }), "login - 0 -"],
  ["no words at all", scope([f("text:u"), f("password:p")]), "login 0 1 -"],
  ["new-password on a sign-in form", scope([email, f("password:password", ac("new-password"))],
    { buttons: ["Sign in"], path: "/signin" }), "login 0 1 -"],
  ["password shown as text", scope([email, f("text:password", ac("current-password"))],
    { buttons: ["Log in"] }), "login 0 1 -"],
  ["shown, by name only", scope([email, f("text:user_passwd")], { buttons: ["Log in"] }), "login 0 1 -"],
  ["login with a link to sign up", scope([email, pw], { buttons: ["Log in"], headings: ["Log in"] }), "login 0 1 -"],
  ["sign in or create account", scope([email, pw], { buttons: ["Sign in or create account"] }), "login 0 1 -"],
  ["tabs of both", scope([email, pw], { buttons: ["Log in", "Sign up"] }), "login 0 1 -"],
  ["the nearest text field wins", scope([f("text:company_code"), f("text:x"), pw],
    { buttons: ["Log in"] }), "login 1 2 -"],
  ["email before an unrelated text", scope([email, f("text:domain"), pw], { buttons: ["Log in"] }), "login 0 2 -"],
  ["labelled telephone", scope([f("tel:phone", label("Phone, email or username")), pw],
    { buttons: ["Log in"] }), "login 0 1 -"],
  ["German", scope([f("text:benutzer", label("Benutzername")), f("password:kennwort")],
    { buttons: ["Anmelden"], path: "/anmelden" }), "login 0 1 -"],
  ["Japanese", scope([f("text:id", label("ユーザーID")), f("password:pass")], { buttons: ["ログイン"] }), "login 0 1 -"],
  ["API token login with a name", scope([user, f("password:token")], { buttons: ["Log in"] }), "login 0 1 -"],

  // Sign up.
  ["GitHub join", scope(
    [f("email:user[email]", ac("email")), f("password:user[password]", ac("new-password")), f("text:user[login]", ac("username"))],
    { buttons: ["Create account"], path: "/signup" }), "signup 0 - 1"],
  ["two unmarked", scope([email, pw, f("password:password_confirmation")], { buttons: ["Register"] }), "signup 0 - 1,2"],
  ["two with no words", scope([user, pw, f("password:password2")]), "signup 0 - 1,2"],
  ["one, by button", scope([email, pw], { buttons: ["Sign up"] }), "signup 0 - 1"],
  ["WordPress register has one password", scope([user, pw],
    { buttons: ["Register"], headings: ["Register For This Site"], path: "/wp-login.php" }), "signup 0 - 1"],
  ["one, by heading", scope([email, pw], { buttons: ["Continue"], headings: ["Create your account"] }), "signup 0 - 1"],
  ["one, by action", scope([email, pw], { action: "/users/signUp" }), "signup 0 - 1"],
  ["first and last name", scope([f("text:first_name"), f("text:last_name"), email, f("text:company"), pw],
    { buttons: ["Submit"] }), "signup 2 - 4"],
  ["Shopify register", scope(
    [f("text:customer[first_name]"), f("text:customer[last_name]"), f("email:customer[email]"), f("password:customer[password]")],
    { buttons: ["Create"], action: "/account", formName: "create_customer", headings: ["Create account"] }), "signup 2 - 3"],
  ["Jira invite", scope([f("email:email", ac("username")), f("text:fullName", label("Full name")), f("password:password")],
    { buttons: ["Sign up"], headings: ["You've been invited"] }), "signup 0 - 2"],
  ["French", scope([email, pw], { buttons: ["Créer un compte"] }), "signup 0 - 1"],
  ["Korean", scope([email, pw], { buttons: ["회원가입"] }), "signup 0 - 1"],
  ["signup with Google button beside", scope([email, pw], { buttons: ["Sign up with Google", "Log in"] }), "login 0 1 -"],

  // Change.
  ["settings change password", scope(
    [f("password:old_password"), f("password:new_password"), f("password:confirm_password")],
    { buttons: ["Update password"] }), "change - 0 1,2"],
  ["three unmarked", scope([f("password:a"), f("password:b"), f("password:c")]), "change - 0 1,2"],
  ["current and new", scope([f("password:p1", ac("current-password")), f("password:p2", ac("new-password"))]), "change - 0 1"],
  ["reset", scope([f("password:password", ac("new-password")), f("password:confirmation", ac("new-password"))],
    { headings: ["Reset your password"] }), "change - - 0,1"],
  ["reset, one field", scope([f("password:password", ac("new-password"))], { buttons: ["Reset password"] }), "change - - 0"],

  // Not credentials.
  ["one-time code", scope([f("password:code", ac("one-time-code"))], { buttons: ["Verify"], path: "/login/2fa" }), null],
  ["2FA text", scope([f("text:app_otp", { inputmode: "numeric", maxLength: 6 })], { path: "/sessions/two-factor" }), null],
  ["PIN", scope([f("password:pin", { inputmode: "numeric", maxLength: 4 })], { buttons: ["OK"] }), null],
  ["card code", scope([f("password:cvv", ac("cc-csc"))], { buttons: ["Pay"] }), null],
  ["verification code", scope([f("text:x", label("Verification code"))], { buttons: ["Log in"] }), null],
  ["API key in settings", scope([f("password:api_key")], { buttons: ["Save"], path: "/settings" }), null],
  ["client secret", scope([f("text:client_id"), f("password:client_secret")], { buttons: ["Save"] }), null],
  ["SMTP settings", scope([f("text:smtp_host"), f("text:smtp_user"), f("password:smtp_password")], { buttons: ["Save"] }), null],
  ["search", scope([f("text:q", { placeholder: "Search users" })], { buttons: ["Search"] }), null],
  ["Mailchimp embed", scope([f("email:EMAIL", { id: "mce-EMAIL" })],
    { buttons: ["Subscribe"], formName: "mc-embedded-subscribe-form validate", title: "Log in | Shop" }), null],
  ["Substack", scope([f("email:email", { placeholder: "Type your email..." })],
    { buttons: ["Subscribe"], title: "A letter | Substack" }), null],
  ["newsletter on a login path", scope([email], { headings: ["Join our newsletter"], path: "/login" }), null],
  ["German newsletter", scope([email], { buttons: ["Anmelden"], headings: ["Newsletter"] }), null],
  ["footer email, page says log in elsewhere", scope([email], { buttons: ["Go"], path: "/blog/post" }), null],
  ["type=email alone", scope([email]), null],
  ["autocomplete email alone", scope([f("email:email", ac("email"))], { buttons: ["Continue"] }), null],
  ["blog in path", scope([email], { buttons: ["Go"], path: "/blog/index" }), null],
  ["contact", scope([f("text:name"), email], { buttons: ["Send"], headings: ["Contact us"], others: 1 }), null],
  ["contact without a textarea", scope([email], { buttons: ["Send"], path: "/contact" }), null],
  ["Shopify checkout", scope(
    [f("email:email", ac("shipping email")), f("text:firstName"), f("text:lastName"), f("text:address1")],
    { headings: ["Contact"], links: [], path: "/checkouts/cn/abc", others: 2 }), null],
  ["checkout email only", scope([email], { buttons: ["Continue"], headings: ["Checkout"], title: "Log in" }), null],
  ["waitlist", scope([email], { buttons: ["Join the waitlist"] }), null],
  ["invite", scope([email], { buttons: ["Send invite"], headings: ["Invite your team"] }), null],
  ["forgot password page", scope([f("email:email", ac("username"))],
    { buttons: ["Send reset link"], headings: ["Forgot your password?"], path: "/password_reset" }), null],
  ["profile form", scope([user, f("email:email")], { buttons: ["Save"], path: "/settings/profile", others: 1 }), null],
  ["Japanese newsletter", scope([email], { buttons: ["登録"], headings: ["メルマガ"] }), null],

  // First step of two.
  ["Google identifier", scope(
    [f("email:identifier", { id: "identifierId", ...ac("username webauthn") })],
    { buttons: ["Next"], path: "/v3/signin/identifier", title: "Sign in - Google Accounts" }), "step 0 - -"],
  ["Amazon email step", scope([f("email:email", { id: "ap_email", ...ac("username") })],
    { buttons: ["Continue"], headings: ["Sign in or create account"], path: "/ap/signin" }), "step 0 - -"],
  ["Reddit, in its shadow root", scope([f("text:username", { label: "Email or username" })],
    { buttons: ["Log In"], headings: ["Log In"] }), "step 0 - -"],
  ["login path and Continue", scope([email], { buttons: ["Continue"], path: "/login" }), "step 0 - -"],
  ["login title and Next", scope([f("text:loginfmt")], { buttons: ["Next"], title: "Sign in to your account" }), "step 0 - -"],
  ["forgot link does not veto", scope([user], { buttons: ["Next"], links: ["Forgot password?"], path: "/signin" }), "step 0 - -"],
  ["marked, no other word", scope([f("text:u", ac("username"))]), "step 0 - -"],
  ["Japanese step", scope([f("email:mail")], { buttons: ["次へ"], headings: ["ログイン"] }), "step 0 - -"],
  ["Slack workspace email", scope([email], { buttons: ["Sign In With Email"] }), "step 0 - -"],

  // Email-first signup: nothing to suggest.
  ["signup step", scope([f("email:email", ac("username"))], { buttons: ["Sign up"], path: "/signup" }), "signup 0 - -"],
  ["start free trial", scope([email], { buttons: ["Start free trial"] }), "signup 0 - -"],
  // Seen on live sites in December 2026.
  ["Google, its ways out as buttons", scope([f("text:identifier", ac("username webauthn"))],
    { buttons: ["Forgot email?", "Next", "Create account"], headings: ["Sign in"], path: "/v3/signin/identifier",
      title: "Sign in - Google Accounts" }), "step 0 - -"],
  ["Replit, utility classes that read like words", scope([f("text:username", ac("email"))],
    { buttons: ["Continue", "View more options", "Create account"], headings: ["Log in to Replit"],
      formName: "flex border order-1 send shared", path: "/login", title: "Log In - Replit" }), "step 0 - -"],
  ["Internet Archive, current-password on a sign-up", scope(
    [f("email:username"), f("text:screenname"), f("password:password", ac("current-password"))],
    { buttons: ["Sign up"], path: "/signup", title: "Sign Up at the Internet Archive" }), "signup 0 - 2"],
  ["an order form by its id", scope([email], { buttons: ["Continue"], formId: "order-form", path: "/login" }), null],
  ["sign-up with a way to log in", scope([email, pw],
    { buttons: ["Create account", "Log in"], headings: ["Create your account"], path: "/register" }), "signup 0 - 1"],
];

test(`forms as sites write them (${cases.length})`, async (t) => {
  for (const [name, facts, want] of cases) await t.test(name, () => assert.equal(read(facts), want));
});

test("hostile sizes are cut, not matched", () => {
  const long = "log ".repeat(1_000_000);
  const started = performance.now();
  classify(scope(Array.from({ length: 200 }, () => f("text:a", label(long))), { buttons: [long], title: long, path: long }));
  assert.ok(performance.now() - started < 1000);
});

test("lengths are counted in characters", () => {
  assert.ok(fits("ab", 2));
  assert.ok(fits("\u{1F600}\u{1F600}", 2));
  assert.ok(!fits("abc", 2));
  assert.ok(!fits(1, 2));
});

test("words that leave the sign-in to the user", () => {
  for (const text of [
    "We sent a code to your phone.",
    "We've texted you a 6 digit code",
    "Enter the 6-digit code from your app",
    "A verification code has been sent to s***@a.example",
    "Approve the sign-in request",
    "Check your phone",
    "Verify it’s you",
  ]) {
    assert.ok(asksForCode(text), text);
  }
  for (const text of ["Your books", "Enter a promo code at checkout", "Two-factor authentication: off", "Postal code"]) {
    assert.ok(!asksForCode(text), text);
  }
});

test("which button of a sign-in form is pressed", () => {
  for (const text of ["Sign in", "Log in", "Anmelden", "Sign in or create account"]) assert.equal(buttonRank(text), "login", text);
  for (const text of ["Next", "Continue", "Weiter"]) assert.equal(buttonRank(text), "next", text);
  for (const text of ["", "OK"]) assert.equal(buttonRank(text), "plain", text);
  for (const text of ["Show password", "Forgot password?", "Create account", "Sign up", "Cancel", "Sign in with a passkey"]) {
    assert.equal(buttonRank(text), "other", text);
  }
});
