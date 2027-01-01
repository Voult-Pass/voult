import assert from "node:assert/strict";
import { test } from "node:test";

import { decide, isToggle, repeats, type Values } from "../src/content/capture.ts";

const form = (more: Partial<Values>): Values => ({ username: "sam", current: null, fresh: [], form: "signup", ...more });
const submitted = (password: string, sure: boolean, username = "sam") => ({
  page: "submitted",
  username,
  password,
  sure,
  form: "signup",
});

test("which password of a form is taken", () => {
  assert.deepEqual(decide(form({ current: "old-pw" }), "", true), submitted("old-pw", true));
  // A change or sign-up saves the new one.
  assert.deepEqual(decide(form({ current: "old-pw", fresh: ["new-pw", "new-pw"] }), "", false), submitted("new-pw", false));
  // A confirmation that does not match is not guessed at; a submit takes the first.
  assert.equal(decide(form({ fresh: ["new-pw", "new-p"] }), "", false), null);
  assert.equal(decide(form({ fresh: ["new-pw", ""] }), "", false), null);
  assert.deepEqual(decide(form({ fresh: ["new-pw", "other"] }), "", true), submitted("new-pw", true));
  // The change form was left empty: the current password is what there is.
  assert.deepEqual(decide(form({ current: "old-pw", fresh: ["", ""] }), "", true), submitted("old-pw", true));
});

test("nothing is taken from a password that is short, empty or too long", () => {
  for (const current of ["", "abc", "x".repeat(10_001)]) assert.equal(decide(form({ current }), "", true), null);
  assert.equal(decide(form({ username: "x".repeat(1_001), current: "pw-1234" }), "", true), null);
});

test("who it was", () => {
  const values = form({ username: "", current: "pw-1234" });
  assert.deepEqual(decide(values, "earlier@a.example", true), submitted("pw-1234", true, "earlier@a.example"));
  assert.deepEqual(decide(values, "", true), submitted("pw-1234", true, ""));
  assert.deepEqual(decide(form({}), "", true), { page: "username", username: "sam" });
  assert.equal(decide(form({ username: "" }), "earlier", true), null);
});

test("the same thing is sent once, and a submit still follows its own click", () => {
  const guess = { key: "k", sure: false };
  const sure = { key: "k", sure: true };
  assert.ok(!repeats(null, guess));
  assert.ok(!repeats(guess, sure));
  assert.ok(repeats(guess, guess));
  assert.ok(repeats(sure, sure));
  assert.ok(repeats(sure, guess), "leaving the page after Not now");
  assert.ok(!repeats(sure, { key: "other", sure: false }));
});

test("show-password buttons are not sign-ins", () => {
  const toggle = (label: string, bare = false, overField = false) => isToggle({ label, bare, overField });
  for (const label of ["Show password", "Hide", "Toggle visibility", "Reveal"]) assert.ok(toggle(label), label);
  assert.ok(toggle("", true, true), "an eye on the field");
  for (const label of ["Log in", "Sign up", "Continue", ""]) assert.ok(!toggle(label), label);
  assert.ok(!toggle("", true, false));
  assert.ok(!toggle("Go", false, true));
});
