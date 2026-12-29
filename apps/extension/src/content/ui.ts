// Our own UI inside a hostile page. It lives in a closed shadow root in the
// top layer, and a button acts only on a real click that landed on it while it
// was actually visible. The page can still remove or move it; it cannot press
// it, or get a press out of a click meant for something else.

import { deepActive, deepQuery } from "./detect.ts";

const BASE = `
:host {
  all: initial !important; display: block !important; position: fixed !important;
  top: auto !important; left: auto !important; right: auto !important; bottom: auto !important; margin: 0 !important; padding: 0 !important; border: 0 !important;
  width: max-content !important; height: max-content !important; overflow: visible !important;
  background: transparent !important; opacity: 1 !important; visibility: visible !important;
  filter: none !important; transform: none !important; translate: none !important;
  scale: none !important; rotate: none !important; clip-path: none !important; mask: none !important;
  mix-blend-mode: normal !important; zoom: 1 !important; pointer-events: auto !important;
  content-visibility: visible !important; z-index: 2147483647 !important;
}
* { box-sizing: border-box; }
.surface {
  background: #160d1b; color: #f2f4f7; border: 1px solid #7c2a63; border-radius: 10px;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45); overflow: hidden;
  font: 13px/1.45 Inter, system-ui, sans-serif; text-align: left; letter-spacing: normal;
  color-scheme: dark; scrollbar-width: thin;
}
button { font: inherit; color: inherit; cursor: pointer; margin: 0; }
button:focus { outline: none; }
button:focus-visible { outline: 2px solid #d89ac6; outline-offset: -2px; }
.ellipsis { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.muted { color: #7e8590; font-size: 12px; }
.tile {
  flex: none; display: inline-flex; align-items: center; justify-content: center;
  width: 24px; height: 24px; border-radius: 6px; font-size: 12px; font-weight: 600;
}
`;

/** Shown, and unmoved, this long before a click counts, so nothing can jump under it. */
const SETTLE_MS = 300;

export interface Layer {
  host: HTMLElement;
  root: ShadowRoot;
  /** A guarded button: `act` runs only for a genuine press. */
  button(className: string, act: () => void): HTMLButtonElement;
  /**
   * Shows it, in the modal dialog around \`near\` (or the open one) when there
   * is one: everything outside such a dialog is inert, the top layer too.
   * Position it in the same task, then call \`settle\`.
   */
  show(near?: Element): void;
  /** Puts it back whenever the page drops, closes or buries it, until \`remove\`. */
  keep(): void;
  /**
   * Puts the top left corner here. The rule lives inside the closed root: the
   * page cannot reach it, unlike anything set on the host element. \`css\` is
   * further rules for what is inside.
   */
  place(top: number, left: number, css?: string): void;
  /** Whether the point is on our box: the page cannot always tell us by target. */
  covers(x: number, y: number): boolean;
  /** Remembers where we are. Clicks count only there, and only after a moment. */
  settle(): void;
  remove(): void;
}

/** Under the toolbar buttons, where Voult's own is. */
export const CORNER =
  ":host { top: 16px !important; right: 16px !important; left: auto !important; bottom: auto !important; }";

/** The parent as drawn: through slots and shadow hosts. */
export function flatParent(el: Element): Element | null {
  if (el.assignedSlot) return el.assignedSlot;
  if (el.parentElement) return el.parentElement;
  const root = el.getRootNode();
  return root instanceof ShadowRoot ? root.host : null;
}

function modalAround(el: Element | null): HTMLDialogElement | null {
  for (; el; el = flatParent(el)) if (el instanceof HTMLDialogElement && el.matches(":modal")) return el;
  return null;
}

let lookedAt = -Infinity;

function homeFor(near: Element | undefined): Element {
  if (near) return modalAround(near) ?? document.documentElement;
  // The top layer's order cannot be asked; the focus is in the topmost dialog.
  const focused = modalAround(deepActive());
  if (focused) return focused;
  // Looking through shadow roots is slow and this runs often; the page's own first.
  const own = [...document.querySelectorAll("dialog:modal")].at(-1);
  if (own || performance.now() - lookedAt < 3_000) return own ?? document.documentElement;
  lookedAt = performance.now();
  return deepQuery<HTMLDialogElement>("dialog:modal").at(-1) ?? document.documentElement;
}

/** \`passive\`: decoration only, clicks pass through it. */
export function layer(style: string, { passive = false } = {}): Layer {
  const host = document.createElement("div");
  host.popover = "manual";
  const root = host.attachShadow({ mode: "closed" });
  const sheet = document.createElement("style");
  sheet.textContent = BASE + style + (passive ? ":host, * { pointer-events: none !important; }" : "");
  const position = document.createElement("style");
  root.append(sheet, position);

  // Where we put ourselves, and since when.
  let at = { x: 0, y: 0 };
  let movedAt = 0;
  const settle = () => {
    const { x, y } = host.getBoundingClientRect();
    if (x !== at.x || y !== at.y) movedAt = performance.now();
    at = { x, y };
  };

  let near: Element | undefined;
  /** A dialog that gave us no box; we stay on the document instead. */
  let unfit: Element | null = null;
  let timer = 0;
  let frame = 0;
  const wanted = () => {
    const home = homeFor(near?.isConnected ? near : undefined);
    return home === unfit ? document.documentElement : home;
  };
  const attach = () => {
    const insert = (home: Element) => {
      host.remove();
      home.append(host);
      try {
        host.popover = "manual"; // the page can take the attribute off
        host.showPopover();
      } catch {
        // Refused by the page's state; \`keep\` tries again.
      }
    };
    const home = wanted();
    insert(home);
    if (home !== document.documentElement && !root.lastElementChild?.getClientRects().length) {
      unfit = home;
      insert(document.documentElement);
    }
  };

  // IntersectionObserver v2 reports covering, opacity, filters and transforms,
  // including overlays that let hit testing pass through them.
  const visibleSince = new Map<Element, number>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries as (IntersectionObserverEntry & { isVisible?: boolean })[]) {
        if (!entry.isVisible) visibleSince.delete(entry.target);
        else if (!visibleSince.has(entry.target)) visibleSince.set(entry.target, performance.now());
      }
    },
    { threshold: [0, 0.5, 1], trackVisibility: true, delay: 100 } as IntersectionObserverInit,
  );

  return {
    host,
    root,
    button(className, act) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = className;
      // Keep the focus in the page's field.
      button.addEventListener("mousedown", (e) => e.preventDefault());
      button.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        const since = visibleSince.get(button);
        if (!e.isTrusted || since === undefined || performance.now() - since < SETTLE_MS) return;
        // Something other than us moved it (zoom, a changed containing block),
        // or it moved so recently that the click was meant for what was there.
        const { x, y } = host.getBoundingClientRect();
        if (x !== at.x || y !== at.y || performance.now() - movedAt < SETTLE_MS) return;
        // A keyboard press has no position to check.
        if (e.detail > 0) {
          // Asked where we are: the document only sees the outer host when a
          // dialog inside a shadow root holds us.
          const tree = host.getRootNode() as Document | ShadowRoot;
          if (tree.elementFromPoint(e.clientX, e.clientY) !== host) return;
          if (!button.contains(root.elementFromPoint(e.clientX, e.clientY))) return;
        }
        act();
      });
      observer.observe(button);
      return button;
    },
    show(target) {
      near = target;
      attach();
    },
    keep() {
      clearInterval(timer);
      timer = window.setInterval(() => {
        if (host.isConnected && host.matches(":popover-open") && host.parentNode === wanted()) return;
        attach();
        movedAt = performance.now(); // back again: the click wait starts over
      }, 500);
      // Every frame: a window resize moves us, and clicks then wait again.
      const watch = () => {
        settle();
        frame = requestAnimationFrame(watch);
      };
      cancelAnimationFrame(frame);
      watch();
    },
    place(top, left, css = "") {
      const set = (t: number, l: number) => {
        position.textContent = `:host { top: ${t}px !important; left: ${l}px !important; } ${css}`;
      };
      set(top, left);
      // Zoom on an ancestor scales what we ask for: measure, correct once.
      const { x, y, width } = host.getBoundingClientRect();
      if (width && (Math.abs(x - left) > 0.5 || Math.abs(y - top) > 0.5)) {
        set(y ? (top * top) / y : top, x ? (left * left) / x : left);
      }
    },
    covers(x, y) {
      const rect = root.lastElementChild?.getBoundingClientRect();
      return !!rect && x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
    },
    settle,
    remove() {
      clearInterval(timer);
      cancelAnimationFrame(frame);
      observer.disconnect();
      host.remove();
    },
  };
}

/** Without the bidi controls: the content scripts' copy of `lib/display.ts`. */
export function shown(text: string): string {
  return text.replace(/[\u202A-\u202E\u2066-\u2069\u200E\u200F\u061C]/g, "");
}

export function el(tag: string, className = "", text?: string): HTMLElement {
  const node = document.createElement(tag);
  node.className = className;
  // Titles, usernames and folder names: values stay as they are, shown ones do not reorder.
  if (text !== undefined) node.textContent = shown(text);
  return node;
}

/** A letter tile in a muted colour from the title. No images, no requests. */
export function tile(title: string): HTMLElement {
  let hash = 0;
  for (const c of title) hash = (hash * 31 + c.codePointAt(0)!) >>> 0;
  const node = el("span", "tile", (title.trim()[0] ?? "?").toUpperCase());
  node.setAttribute("aria-hidden", "true");
  node.style.background = `hsl(${hash % 360} 30% 28%)`;
  return node;
}

export function hostOf(address: string): string {
  try {
    return new URL(address).host.replace(/^www\./, "");
  } catch {
    return shown(address);
  }
}
