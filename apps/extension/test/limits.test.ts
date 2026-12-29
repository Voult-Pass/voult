import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import * as icons from "../src/background/icons.ts";
import * as content from "../src/content/fields.ts";
import * as worker from "../src/lib/limits.ts";

const rust = (file: string, name: string) => {
  const source = readFileSync(new URL(`../../../crates/${file}`, import.meta.url), "utf8");
  return Number(source.match(new RegExp(`const ${name}: usize = ([\\d_ *]+);`))![1].replaceAll("_", "").split("*").reduce((a, b) => a * Number(b), 1));
};

test("the content script and the worker hold the daemon's limits", () => {
  for (const limits of [content, worker]) {
    assert.equal(limits.MAX_USERNAME, rust("voultd/src/engine/items.rs", "MAX_LINE"));
    assert.equal(limits.MAX_PASSWORD, rust("voultd/src/engine/items.rs", "MAX_PASSWORD"));
    // Counted in characters, as the daemon counts, not in UTF-16 units.
    assert.ok(limits.fits("\u{1F511}".repeat(10), 10));
    assert.ok(!limits.fits("\u{1F511}".repeat(11), 10));
    assert.ok(!limits.fits("a".repeat(11), 10));
    assert.ok(!limits.fits(undefined, 10));
  }
  assert.equal(icons.MAX_ICON, rust("voult-core/src/icon.rs", "MAX_ICON"));
  assert.equal(worker.MAX_ACCOUNT, rust("voult-core/src/items.rs", "MAX_ACCOUNT"));
});

test("the largest login a page can send fits in one host message", () => {
  // A control character is the longest thing JSON makes of one character.
  const body = {
    do: "save",
    origin: "\u0001".repeat(worker.MAX_ORIGIN),
    username: "\u0001".repeat(worker.MAX_USERNAME),
    password: "\u0001".repeat(worker.MAX_PASSWORD),
  };
  assert.ok(Buffer.byteLength(JSON.stringify(body)) < rust("voult-proto/src/frame.rs", "MAX_BROWSER"));
});

test("a full batch of the largest icons fits in one host message", () => {
  const icon = "A".repeat(Math.ceil(icons.MAX_ICON / 3) * 4);
  const page = rust("voult-proto/src/browser.rs", "PAGE");
  // Real origins are far shorter than this; it leaves room all the same.
  const batch = Object.fromEntries(Array.from({ length: page }, (_, i) => [`https://${i}${"a".repeat(253)}`, icon]));
  const body = JSON.stringify({ do: "save_icons", icons: batch });
  assert.ok(Buffer.byteLength(body) < rust("voult-proto/src/frame.rs", "MAX_BROWSER"));
});

test("only a dark, see-through icon gets a light plate", () => {
  const icon = (pixel: number[], filled: number) =>
    Array.from({ length: 1024 }, (_, i) => (i < filled ? pixel : [0, 0, 0, 0])).flat();
  assert.ok(icons.needsPlate(icon([20, 20, 25, 255], 400)));
  assert.ok(!icons.needsPlate(icon([20, 20, 25, 255], 1024))); // has its own ground
  assert.ok(!icons.needsPlate(icon([255, 255, 255, 255], 400)));
  assert.ok(!icons.needsPlate(icon([230, 60, 40, 255], 400)));
  assert.ok(!icons.needsPlate(icon([0, 0, 0, 0], 0)));
});
