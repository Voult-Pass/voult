// The suggestion list under a login field.

import type { Login } from "../background/protocol.ts";
import { eventTarget, isVisible } from "./detect.ts";
import { PROVIDER_LABELS } from "./oauth.ts";
import { el, flatParent, hostOf, layer, tile, type Layer } from "./ui.ts";

export const ROW_STYLE = `
.row {
  display: flex; align-items: center; gap: 8px; width: 100%; min-height: 48px;
  padding: 6px 12px 6px 10px; text-align: left; background: none; border: 0;
  border-left: 2px solid transparent;
}
.row:hover, .row:focus-visible { background: #3f072c; border-left-color: #d89ac6; }
.row:hover .muted { color: #f2f4f7; }
.text { flex: 1; min-width: 0; display: flex; flex-direction: column; }
/* Both addresses of a related login are always readable in full. */
.wrap { white-space: normal; overflow-wrap: anywhere; }
.use {
  flex: none; border: 1px solid #7c2a63; border-radius: 6px; padding: 2px 8px; font-size: 12px;
  background: #3f072c;
}
`;

const STYLE = `
.line { padding: 4px 12px 8px; overflow-wrap: anywhere; }
.surface { width: 320px; max-height: 320px; overflow-y: auto; padding: 4px 0; }
.head { display: flex; justify-content: space-between; gap: 8px; padding: 4px 12px; }
${ROW_STYLE}`;

export interface Row {
  title: string;
  primary: string;
  lines: string[];
  /** A short label for what the click does, when it is more than filling. */
  action?: string;
  pick(): void;
}

let open: { layer: Layer; anchor: HTMLElement; seen: string; frame: number } | null = null;

export function closeDropdown(): void {
  if (!open) return;
  cancelAnimationFrame(open.frame);
  open.layer.remove();
  open = null;
  removeEventListener("pointerdown", onOutside, true);
  removeEventListener("keydown", onKey, true);
  removeEventListener("input", onInput, true);
}

export function dropdownFor(anchor: Element): boolean {
  return open?.anchor === anchor;
}

function onOutside(e: PointerEvent): void {
  if (!e.isTrusted || !open || open.layer.covers(e.clientX, e.clientY)) return;
  if (!open.anchor.contains(eventTarget(e))) closeDropdown();
}

function onKey(e: KeyboardEvent): void {
  if (!e.isTrusted || e.key !== "Escape") return;
  // This Escape was for the list. The site's own dialog around it stays open.
  e.preventDefault();
  e.stopImmediatePropagation();
  closeDropdown();
}

/** Someone typing wants neither the list nor what it covers hidden. */
function onInput(e: Event): void {
  if (e.isTrusted && eventTarget(e) === open?.anchor) closeDropdown();
}

/** The visible box drawn around a field, when it is only a little larger. */
function boxOf(field: HTMLElement): DOMRect | null {
  const inner = field.getBoundingClientRect();
  let parent = flatParent(field);
  for (let i = 0; parent && i < 3; i++, parent = flatParent(parent)) {
    const outer = parent.getBoundingClientRect();
    const around = [inner.left - outer.left, inner.top - outer.top, outer.right - inner.right, outer.bottom - inner.bottom];
    if (outer.height > 90 || around.some((d) => d > 24)) return null;
    if (around.some((d) => d < 0) || parent.querySelectorAll("input:not([type=hidden]), select, textarea").length > 1) {
      continue;
    }
    const style = getComputedStyle(parent);
    const drawn =
      (style.borderBottomStyle !== "none" && parseFloat(style.borderBottomWidth) > 0) ||
      style.backgroundColor !== "rgba(0, 0, 0, 0)" ||
      style.boxShadow !== "none";
    if (drawn) return outer;
  }
  return null;
}

/** Scrolled wholly out of the window, or of something it scrolls in. */
function scrolledAway(anchor: HTMLElement): boolean {
  const rect = anchor.getBoundingClientRect();
  if (rect.bottom <= 0 || rect.right <= 0 || rect.top >= innerHeight || rect.left >= innerWidth) return true;
  let node: Element = anchor;
  for (let i = 0; i < 64; i++) {
    // A fixed box does not move with what scrolls around it.
    if (getComputedStyle(node).position === "fixed") break;
    const parent = flatParent(node);
    if (!parent || parent === document.body || parent === document.documentElement) break;
    node = parent;
    const { overflowX, overflowY } = getComputedStyle(node);
    if (!/auto|scroll/.test(overflowX + overflowY)) continue;
    const view = node.getBoundingClientRect();
    if (rect.bottom <= view.top || rect.top >= view.bottom || rect.right <= view.left || rect.left >= view.right) {
      return true;
    }
  }
  return false;
}

/** Below the field, or above; never over it. */
function place(): void {
  if (!open) return;
  const { layer: ui, anchor } = open;
  const surface = ui.root.lastElementChild as HTMLElement;
  const rect = anchor.getBoundingClientRect();
  const box = boxOf(anchor);
  // Clear the box's border, but stay within 12 px of the field.
  const top = box ? Math.max(box.top, rect.top - 8) : rect.top;
  const bottom = box ? Math.min(box.bottom, rect.bottom + 8) : rect.bottom;
  // What is on screen, which pinch zoom makes smaller than the window.
  const view = visualViewport ?? { offsetLeft: 0, offsetTop: 0, width: innerWidth, height: innerHeight };
  const width = Math.max(220, Math.min(320, view.width - 8));
  // Page zoom around a dialog or on the document scales our own sizes too.
  const zoom = surface.getBoundingClientRect().width / parseFloat(getComputedStyle(surface).width) || 1;
  const size = (height: number) => `.surface { width: ${width / zoom}px; max-height: ${height / zoom}px; }`;
  ui.place(0, 0, size(320 * zoom));

  const natural = surface.getBoundingClientRect().height;
  const below = view.offsetTop + view.height - bottom - 8;
  const above = top - view.offsetTop - 8;
  const down = natural <= below || below >= above;
  const height = Math.max(0, Math.min(natural, down ? below : above));
  const rtl = getComputedStyle(anchor).direction === "rtl";
  const left = rtl ? (box ?? rect).right - width : (box ?? rect).left;
  ui.place(
    down ? bottom + 4 : top - 4 - height,
    Math.max(view.offsetLeft + 4, Math.min(left, view.offsetLeft + view.width - width - 4)),
    size(height),
  );
  ui.settle();
}

/**
 * Follows the field frame by frame: pages move fields without any event. A
 * move restarts the click wait, so a page that moves it gains nothing.
 */
function follow(): void {
  if (!open) return;
  const { layer: ui, anchor } = open;
  if (!ui.host.isConnected || !anchor.isConnected || !isVisible(anchor)) return closeDropdown();
  const { x, y, width, height } = anchor.getBoundingClientRect();
  const seen = [x, y, width, height, innerWidth, innerHeight, visualViewport?.width, visualViewport?.offsetTop].join();
  if (seen !== open.seen) {
    if (scrolledAway(anchor)) return closeDropdown();
    open.seen = seen;
    place();
  } else ui.settle();
  open.frame = requestAnimationFrame(follow);
}

export function rowButton(ui: Layer, row: Row, close: () => void): HTMLButtonElement {
  const button = ui.button("row", () => {
    close();
    row.pick();
  });
  const text = el("span", "text");
  text.append(el("span", "ellipsis", row.primary));
  for (const line of row.lines) text.append(el("span", row.action ? "muted wrap" : "muted ellipsis", line));
  button.append(tile(row.title), text);
  if (row.action) button.append(el("span", "use", row.action));
  return button;
}

export function showDropdown(anchor: HTMLElement, rows: Row[]): void {
  closeDropdown();
  if (!rows.length) return;
  openUnder(anchor, (ui) => rows.map((row) => rowButton(ui, row, closeDropdown)));
}

/** One line in place of the list, with nothing to press. */
export function showLine(anchor: HTMLElement, text: string): void {
  closeDropdown();
  openUnder(anchor, () => [el("div", "line", text)]);
}

function openUnder(anchor: HTMLElement, content: (ui: Layer) => HTMLElement[]): void {
  const ui = layer(STYLE);
  const box = el("div", "surface");
  box.setAttribute("role", "group");
  box.setAttribute("aria-label", "Voult suggestions");
  const head = el("div", "head muted", "Voult");
  if (location.protocol === "http:") head.append(el("span", "", "This page is not encrypted"));
  box.append(head, ...content(ui));
  ui.root.append(box);
  ui.show(anchor);
  open = { layer: ui, anchor, seen: "", frame: 0 };
  follow();
  addEventListener("pointerdown", onOutside, true);
  addEventListener("keydown", onKey, true);
  addEventListener("input", onInput, true);
}

export function loginRow(login: Login, pick: () => void): Row {
  const sso = login.sso.map((s) => PROVIDER_LABELS[s.provider]).join(", ");
  const account = login.username || login.sso.map((s) => s.account).filter(Boolean).join(", ");
  const saved = hostOf(login.address);
  const row: Row = {
    title: login.title,
    primary: account || (sso ? `Sign in with ${sso}` : login.title),
    lines: [sso && account ? `${saved}, ${sso}` : saved],
    pick,
  };
  // Nothing to fill: say what to press, then whose account it is.
  if (sso && !login.has_password) {
    row.primary = `Sign in with ${sso}`;
    row.lines = [account ? `${account}, ${saved}` : saved];
  }
  if (login.rank === "related") {
    row.lines = [`Saved for ${saved}. Use here?`, `This page: ${location.host}`];
    row.action = "Use here";
  }
  return row;
}
