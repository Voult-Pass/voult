import assert from "node:assert/strict";
import { test } from "node:test";

import { PROVIDER_LABELS, scoreButton, type ButtonFacts } from "../src/content/oauth.ts";

const LOGIN = "https://app.example.com/login";
const HOME = "https://app.example.com/";

function facts(given: Partial<ButtonFacts>): ButtonFacts {
  return {
    text: "", aria: "", title: "", alts: [], attrs: [], href: "", action: "",
    inForm: false, inFooter: false, siblings: 0, signInPage: true, page: LOGIN,
    ...given,
  };
}

type Case = [string, Partial<ButtonFacts>, ReturnType<typeof scoreButton>];
const home = { signInPage: false, page: HOME };

const cases: Case[] = [
  // Authorisation addresses.
  ["google authorise", { href: "https://accounts.google.com/o/oauth2/v2/auth?client_id=1" }, "google"],
  ["github authorise", { ...home, href: "https://github.com/login/oauth/authorize?client_id=1" }, "github"],
  ["apple authorise", { href: "https://appleid.apple.com/auth/authorize?x=1" }, "apple"],
  ["microsoft authorise", { href: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize" }, "microsoft"],
  ["live authorise", { href: "https://login.live.com/oauth20_authorize.srf" }, "microsoft"],
  ["facebook dialog", { href: "https://www.facebook.com/v19.0/dialog/oauth?app_id=1" }, "facebook"],
  ["twitter authorise", { href: "https://api.twitter.com/oauth/authenticate" }, "x"],
  ["x authorise", { href: "https://x.com/i/oauth2/authorize" }, "x"],
  ["linkedin authorise", { href: "https://www.linkedin.com/oauth/v2/authorization" }, "linkedin"],
  ["gitlab authorise", { href: "https://gitlab.com/oauth/authorize" }, "gitlab"],
  ["bitbucket authorise", { href: "https://bitbucket.org/site/oauth2/authorize" }, "bitbucket"],
  ["discord authorise", { href: "https://discord.com/api/oauth2/authorize" }, "discord"],
  ["slack openid", { href: "https://slack.com/openid/connect/authorize" }, "slack"],
  ["amazon authorise", { href: "https://www.amazon.com/ap/oa?client_id=1" }, "amazon"],
  ["form action", { inForm: true, action: "https://github.com/login/oauth/authorize" }, "github"],

  // Same-site and auth-host paths.
  ["devise button_to", { ...home, text: "Sign in", action: "/users/auth/github", inForm: true }, "github"],
  ["gitlab form", { text: "Google", action: "/users/auth/google_oauth2", attrs: ["data-testid=google-button"] }, "google"],
  ["nextauth", { ...home, href: "/api/auth/signin/github" }, "github"],
  ["django allauth", { href: "/accounts/google/login/" }, "google"],
  ["login path", { href: "/login/google" }, "google"],
  ["spring", { href: "/oauth2/authorization/google" }, "google"],
  ["keycloak", { text: "Google", href: "/realms/a/broker/google/login?c=1", attrs: ["social-google"] }, "google"],
  ["auth0 connection", { href: "https://acme.auth0.com/authorize?connection=google-oauth2" }, "google"],
  ["supabase", { href: "https://abc.supabase.co/auth/v1/authorize?provider=discord" }, "discord"],
  ["provider query", { href: "/auth/start?provider=github" }, "github"],
  ["saml path", { href: "/auth/saml", text: "Company login" }, "custom"],
  ["auth subdomain", { href: "https://auth.example.com/oauth/apple" }, "apple"],
  ["docs about login", { ...home, href: "/docs/login/google", text: "Google" }, null],
  ["other site's path", { ...home, href: "https://other.test/auth/google", text: "Read more" }, null],
  ["plain query", { ...home, href: "/search?provider=google" }, null],

  // Phrases.
  ["google", { ...home, text: "Sign in with Google" }, "google"],
  ["sign up", { text: "Sign up with GitHub" }, "github"],
  ["continue using", { text: "Continue using Google" }, "google"],
  ["log in via", { text: "Log in via GitLab" }, "gitlab"],
  ["register through", { text: "Register through LinkedIn" }, "linkedin"],
  ["sign up free", { text: "Sign up for free with Google" }, "google"],
  ["apple id", { text: "Sign in with your Apple ID" }, "apple"],
  ["microsoft account", { text: "Sign in with your Microsoft account" }, "microsoft"],
  ["x formerly", { text: "Sign in with X (formerly Twitter)" }, "x"],
  ["x phrase", { text: "Continue with X" }, "x"],
  ["aria only", { aria: "Sign in with Slack" }, "slack"],
  ["title only", { title: "Log in with Bitbucket" }, "bitbucket"],
  ["stack overflow", { text: "Log in with Google", attrs: ["data-provider=google"] }, "google"],
  ["connect on sign-in", { text: "Connect with Facebook" }, "facebook"],
  ["discourse", { text: "with Google", attrs: ["btn btn-social google_oauth2"] }, "google"],
  ["name login", { text: "GitHub login" }, "github"],
  ["de", { text: "Mit Google anmelden" }, "google"],
  ["de weiter", { text: "Weiter mit Apple" }, "apple"],
  ["fr", { text: "Continuer avec Google" }, "google"],
  ["es", { text: "Iniciar sesión con Google" }, "google"],
  ["pt", { text: "Fazer login com o Google" }, "google"],
  ["it", { text: "Accedi con Google" }, "google"],
  ["nl", { text: "Doorgaan met Google" }, "google"],
  ["pl", { text: "Zaloguj się przez Google" }, "google"],
  ["sv", { text: "Fortsätt med Google" }, "google"],
  ["tr", { text: "Google ile devam et" }, "google"],
  ["ru", { text: "Войти через Google" }, "google"],
  ["ja", { text: "Googleで続行" }, "google"],
  ["zh", { text: "使用 Google 账号登录" }, "google"],
  ["ko", { text: "Google로 계속하기" }, "google"],

  // Company sign-in.
  ["sso", { ...home, text: "Continue with SSO" }, "custom"],
  ["single sign-on", { text: "Single sign-on (SSO)" }, "custom"],
  ["saml", { text: "Log in with SAML" }, "custom"],
  ["use sso", { text: "Use single sign-on" }, "custom"],
  ["work account", { text: "Sign in with your work account" }, "custom"],
  ["sso feature link", { ...home, text: "SSO and SAML", href: "/features/sso" }, null],

  // Names and icons alone.
  ["name with sibling", { text: "Google", siblings: 2 }, "google"],
  ["name with auth markup", { text: "GitHub", attrs: ["data-provider=github"] }, "github"],
  ["name alone", { text: "Google" }, null],
  ["name off sign-in", { ...home, text: "Google", siblings: 2 }, null],
  ["clerk icon", { attrs: ["cl-socialButtonsIconButton cl-socialButtonsIconButton__google"] }, "google"],
  ["clerk x", { attrs: ["cl-socialButtonsIconButton__x"] }, "x"],
  ["firebase", { text: "Sign in with Google", attrs: ["firebaseui-idp-button firebaseui-idp-google"] }, "google"],
  ["auth0 provider", { attrs: ["data-provider=google-oauth2"] }, "google"],
  ["img alt", { alts: ["GitHub"], siblings: 1 }, "github"],
  ["svg use", { alts: ["#icon-apple"], siblings: 1 }, "apple"],
  ["image file", { alts: ["google.svg"], attrs: ["social-btn"] }, "google"],
  ["icon aria", { aria: "Facebook", siblings: 1 }, "facebook"],
  ["x (twitter)", { text: "X (Twitter)", attrs: ["social-button -twitter"], siblings: 3 }, "x"],
  ["twitter / x", { text: "Twitter / X", attrs: ["social-button -twitter"], siblings: 3 }, "x"],
  ["with x/twitter", { text: "Log in with X/Twitter" }, "x"],
  ["with twitter (x)", { text: "Continue with Twitter (X)" }, "x"],
  ["twitter icon", { attrs: ["social-login twitter"] }, "x"],
  ["analytics class", { text: "Submit", attrs: ["google-analytics-auth"] }, null],
  ["close x", { text: "X", siblings: 3 }, null],
  ["close x aria", { aria: "x", attrs: ["login-modal-close"] }, null],
  ["footer icons", { aria: "LinkedIn", siblings: 2, inFooter: true }, null],

  // Not sign-ins.
  ["share", { text: "Share on Facebook", siblings: 2 }, null],
  ["follow", { text: "Follow us on X" }, null],
  ["app store", { text: "Download on the App Store" }, null],
  ["google play", { alts: ["Get it on Google Play"], aria: "Get it on Google Play", siblings: 1 }, null],
  ["star", { text: "Star on GitHub" }, null],
  ["view", { text: "View on GitHub" }, null],
  ["add to slack", { text: "Add to Slack", href: "https://slack.com/oauth/v2/authorize?scope=a" }, null],
  ["pay with google", { text: "Pay with Google" }, null],
  ["apple pay", { text: "Continue with Apple Pay" }, null],
  ["calendar", { text: "Connect with Google Calendar" }, null],
  ["calendar bare", { ...home, text: "Google Calendar" }, null],
  ["email", { text: "Sign in with email", siblings: 2 }, null],
  ["phone", { text: "Continue with phone", siblings: 2 }, null],
  ["passkey", { text: "Sign in with a passkey", siblings: 2 }, null],
  ["other account", { text: "Sign in with a different account" }, null],
  ["repo link", { ...home, text: "GitHub", href: "https://github.com/acme/app", siblings: 2 }, null],
  ["repo link on login", { aria: "GitHub", href: "https://github.com/acme", siblings: 2 }, null],
  ["twitter profile", { aria: "Twitter", href: "https://twitter.com/acme", siblings: 2 }, null],
  ["google policy", { text: "Google", href: "https://policies.google.com/privacy", siblings: 1 }, null],
  ["settings connect", { ...home, text: "Connect GitHub", href: "/auth/github" }, null],
  ["long prose", { text: "Read how our customers log in with Google to reach their dashboards faster every day" }, null],
  ["own host", { text: "Sign in with GitHub", page: "https://github.com/login" }, null],
  ["own host google", { text: "Google", siblings: 2, page: "https://accounts.google.com/signin" }, null],
  ["other on own host", { text: "Continue with Google", page: "https://github.com/login" }, "google"],
  ["plain button", { text: "Sign in" }, null],
  ["bad address", { href: "http://[", text: "Next" }, null],
];

test("scoreButton", () => {
  for (const [name, given, expected] of cases) assert.equal(scoreButton(facts(given)), expected, name);
});

test("every provider has a label", () => {
  assert.equal(Object.keys(PROVIDER_LABELS).length, 13);
  assert.equal(PROVIDER_LABELS.custom, "SSO");
});

test("hostile sizes stay quick", () => {
  const huge = "sign in with ".repeat(100_000);
  const started = performance.now();
  scoreButton(facts({ text: huge, aria: huge, attrs: Array(10_000).fill(huge), href: `/${huge}` }));
  assert.ok(performance.now() - started < 500);
});
