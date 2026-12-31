// Whether a program controls a tab: an agent's browser tool, a debugging
// client, or the developer tools. In such a tab a program can read what is
// filled in and can press our buttons with clicks that look real, so the worker
// does nothing there (plan `agent-access` 5.4).
//
// `chrome.debugger.getTargets` is the only use of that API, and the build check
// (scripts/check-debugger-use.mjs) holds it to that.
//
// Some tools attach only for moments (Claude in Chrome: around each action,
// detaching about a second later). So the question is asked when something
// happens in a tab, and a tab once seen controlled stays so for a while, with
// the rest of its tab group: an agent keeps its tabs in one group.

/** Set only by `npm run build:test`: the end-to-end tests steer Chrome by remote debugging. */
declare const __VOULT_NO_CONTROL_CHECK__: boolean | undefined;
const UNCHECKED = typeof __VOULT_NO_CONTROL_CHECK__ !== "undefined" && __VOULT_NO_CONTROL_CHECK__;
// The build check looks for this text: in `dist-test/` it must be there, in `dist/` not.
if (UNCHECKED) console.warn("[voult] VOULT-TEST-BUILD: tabs that a program controls are not refused");

/** How long after it was last seen. */
export const REMEMBERED = 10 * 60_000;
const KEY = "controlled";

/** When each tab and tab group was last seen controlled, by id. */
interface Seen {
  tabs: Record<string, number>;
  groups: Record<string, number>;
}

/** -1 for no group, and for a tab that is gone. */
async function groupOf(tab: number): Promise<number> {
  try {
    // `groupId` needs no "tabs" permission.
    return (await chrome.tabs.get(tab)).groupId ?? -1;
  } catch {
    return -1;
  }
}

export class Control {
  private seen: Seen = { tabs: {}, groups: {} };
  private loaded: Promise<void> | undefined;
  private now: () => number;

  constructor(now: () => number = Date.now) {
    this.now = now;
  }

  /**
   * Whether a program is attached to `tab` right now. Every tab found attached
   * on the way is remembered. True when Chrome cannot say.
   */
  async attached(tab: number): Promise<boolean> {
    if (UNCHECKED) return false;
    let targets: chrome.debugger.TargetInfo[];
    try {
      // Asked first of all: a momentary attachment may be over after any wait.
      targets = await chrome.debugger.getTargets();
    } catch {
      console.warn("[voult] Chrome does not say which tabs are controlled; treating this one as controlled");
      return true;
    }
    await this.load();
    let found = false;
    let changed = false;
    for (const { attached, tabId } of targets) {
      if (!attached || tabId === undefined) continue;
      found ||= tabId === tab;
      if (!this.seen.tabs[tabId]) console.info("[voult] a program controls a tab");
      this.seen.tabs[tabId] = this.now();
      const group = await groupOf(tabId);
      if (group >= 0) this.seen.groups[group] = this.now();
      changed = true;
    }
    if (changed) this.save();
    return found;
  }

  /** Attached now, or remembered: the tab itself, or the group it is in. */
  async controlled(tab: number): Promise<boolean> {
    if (UNCHECKED) return false;
    if (await this.attached(tab)) return true;
    await this.load();
    this.prune();
    if (this.seen.tabs[tab]) return true;
    const group = await groupOf(tab);
    if (group < 0) return false;
    if (this.seen.groups[group]) return true;
    // A tab seen before it was put into this group.
    for (const [other, at] of Object.entries(this.seen.tabs)) {
      if ((await groupOf(Number(other))) !== group) continue;
      this.seen.groups[group] = at;
      this.save();
      return true;
    }
    return false;
  }

  /** A closed tab. Its group stays remembered for the other tabs in it. */
  async forget(tab: number): Promise<void> {
    await this.load();
    if (!(tab in this.seen.tabs)) return;
    delete this.seen.tabs[tab];
    this.save();
  }

  /** Chrome may stop the worker; `storage.session` outlasts that, not a restart of Chrome. */
  private load(): Promise<void> {
    return (this.loaded ??= chrome.storage.session.get(KEY).then(
      (stored) => {
        const old = stored?.[KEY] as Seen | undefined;
        if (old) this.seen = { tabs: { ...old.tabs }, groups: { ...old.groups } };
      },
      () => undefined,
    ));
  }

  private save(): void {
    this.prune();
    void chrome.storage.session.set({ [KEY]: this.seen }).catch(() => {
      console.warn("[voult] could not remember which tabs a program controls");
    });
  }

  private prune(): void {
    for (const list of [this.seen.tabs, this.seen.groups]) {
      for (const [id, at] of Object.entries(list)) if (this.now() - at >= REMEMBERED) delete list[id];
    }
  }
}
