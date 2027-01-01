import assert from "node:assert/strict";
import { test } from "node:test";

import { TabMemory, TTL } from "../src/background/memory.ts";

const login = (password: string, sure: boolean, origin = "https://a.example") => ({
  origin,
  username: "sam",
  password,
  sure,
  form: "signup" as const,
});

test("tab memory expires and is per tab", () => {
  let now = 0;
  const memory = new TabMemory(() => now);
  memory.set(1, "chosen", { origin: "https://a.example", item: "a", username: "sam" });
  memory.capture(1, login("pw", true));
  memory.clicked(2, "https://b.example", "google");
  assert.equal(memory.get(2, "chosen"), undefined);
  assert.deepEqual(memory.waiting(), [1, 2]);
  memory.forgetChosen();
  assert.equal(memory.get(1, "chosen"), undefined);
  assert.equal(memory.get(1, "submitted")?.password, "pw");
  now = TTL.sso;
  assert.equal(memory.get(2, "sso"), undefined);
  assert.deepEqual(memory.waiting(), []);
  memory.set(3, "chosen", { origin: "https://a.example", username: "x" });
  now += TTL.chosen - 1;
  assert.ok(memory.get(3, "chosen"));
  now += 1;
  assert.equal(memory.get(3, "chosen"), undefined);
});

test("a related login is filled into a page only once, where it was offered", () => {
  const memory = new TabMemory(() => 0);
  memory.set(1, "offered", { documentId: "d1", items: ["a", "b"] });
  assert.ok(!memory.takeOffer(2, "d1", "a"), "another tab");
  assert.ok(!memory.takeOffer(1, "d2", "a"), "another document");
  assert.ok(!memory.takeOffer(1, "d1", "c"), "never offered");
  assert.ok(memory.takeOffer(1, "d1", "a"));
  assert.ok(!memory.takeOffer(1, "d1", "a"), "twice");
  memory.forgetChosen();
  assert.ok(!memory.takeOffer(1, "d1", "b"), "after a lock");
});

test("captured passwords do not stay in memory once expired", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const changed: number[] = [];
  const memory = new TabMemory(Date.now, (tab) => changed.push(tab));
  memory.capture(1, login("pw", true));
  // Nothing reads it again: it must go by itself, and say so.
  t.mock.timers.tick(TTL.submitted + 1000);
  assert.equal(memory["tabs"].size, 0);
  assert.deepEqual(changed, [1, 1]);
});

test("a guess never takes the place of a submitted password", () => {
  const memory = new TabMemory(() => 0);
  const held = () => memory.get(1, "submitted")!;
  memory.capture(1, login("guess", false));
  memory.capture(1, login("guess-2", false));
  assert.equal(held().password, "guess-2");
  memory.capture(1, login("real", true));
  const { id } = held();
  memory.capture(1, login("typo", false));
  memory.capture(1, login("real", false, "https://b.example"));
  assert.deepEqual([held().password, held().origin, held().sure, held().id], ["real", "https://a.example", true, id]);
  // The same again is the same capture, and stays certain.
  memory.capture(1, login("real", false));
  assert.deepEqual([held().sure, held().id], [true, id]);
  // Once offered, it gives way to what is typed into another site.
  memory.note(1, { shown: true });
  memory.capture(1, login("typo", false));
  assert.equal(held().password, "real");
  memory.capture(1, login("elsewhere", false, "https://b.example"));
  assert.deepEqual([held().password, held().shown], ["elsewhere", false]);
  memory.capture(1, login("newer", true));
  assert.notEqual(held().id, id);
});

test("a closed tab's captures move to its opener", () => {
  let now = 0;
  const memory = new TabMemory(() => now);
  memory.capture(1, login("own", false));
  memory.capture(2, login("window", true));
  memory.clicked(2, "https://a.example", "github");
  assert.ok(memory.adopt(1, memory.closeTab(2)), "a submitted form beats a guess");
  assert.equal(memory.get(1, "submitted")?.password, "window");
  assert.equal(memory.get(1, "sso")?.provider, "github");
  memory.capture(3, login("late", true));
  assert.ok(!memory.adopt(1, memory.closeTab(3)), "the opener has its own");
  memory.capture(4, login("pw", true));
  const closed = memory.closeTab(4);
  now = TTL.submitted;
  assert.ok(!memory.adopt(5, closed), "no longer than it would have");
});
