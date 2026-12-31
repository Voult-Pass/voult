// The rules of check-debugger-use.mjs, apart so that a test can try them.

export const TEST_MARKER = "VOULT-TEST-BUILD";
const ALLOWED = /chrome\.debugger\.getTargets\(/g;

/** `files`: `[name, text]` of every script in the built extension. */
export function debuggerProblems(files, testBuild) {
  const problems = [];
  let switched = false;
  let asks = false;
  for (const [name, text] of files) {
    asks ||= text.match(ALLOWED) !== null;
    const rest = text.replace(ALLOWED, "(");
    // Every other way to the API spells the word, apart from computed names on
    // `chrome`, which we do not use at all.
    if (/\bdebugger\b/.test(rest)) problems.push(`${name}: uses "debugger" other than chrome.debugger.getTargets()`);
    if (/\bchrome\s*(\?\.)?\[/.test(rest)) problems.push(`${name}: reaches into chrome by a computed name`);
    if (text.includes(TEST_MARKER)) {
      switched = true;
      if (!testBuild) problems.push(`${name}: has the switch of the test build`);
    }
  }
  if (testBuild && !switched) problems.push("sw.js: the test build has lost its switch");
  if (!testBuild && !asks) problems.push("sw.js: no longer asks which tabs are controlled");
  return problems;
}
