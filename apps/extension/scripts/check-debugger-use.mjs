// Build guard for the `debugger` permission, which lets an extension read and
// steer any tab. Voult asks for it to do one thing: list the targets, to see
// which tabs a program is attached to (src/background/controlled.ts). Any other
// use in the built extension fails the build, and so does the switch of the
// test build in a normal one.
//
//   node scripts/check-debugger-use.mjs dist
//   node scripts/check-debugger-use.mjs dist-test --test   (the switch must be there)
import { readdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { debuggerProblems } from "./debugger-use.mjs";

const [out = "dist", flag] = process.argv.slice(2);
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", out);
const files = readdirSync(root, { recursive: true })
  .filter((name) => /\.(m?js|html)$/.test(name))
  .map((name) => [name, readFileSync(resolve(root, name), "utf8")]);

const problems = debuggerProblems(files, flag === "--test");
for (const problem of problems) console.error(`FAIL: ${out}/${problem}`);
if (problems.length) process.exit(1);
console.log(`OK: ${out} uses chrome.debugger for getTargets only${flag === "--test" ? " (test build)" : ""}.`);
