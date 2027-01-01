// A ring around the site's own control, for "press this one". It is our layer
// over the page: the site's element and styles are never touched.

import { isVisible } from "./detect.ts";
import { layer, type Layer } from "./ui.ts";

const STYLE = `
.ring { border: 3px solid #d89ac6; outline: 1px solid #160d1b; }
@media (prefers-reduced-motion: no-preference) {
  .ring { animation: pulse 0.8s ease-in-out 2; }
}
@keyframes pulse { 50% { box-shadow: 0 0 0 6px rgba(216, 154, 198, 0.55); } }
`;

/** How far the ring stands off the element. */
const GAP = 4;

let open: { layer: Layer; frame: number } | null = null;

export function clearHighlight(): void {
  if (!open) return;
  cancelAnimationFrame(open.frame);
  open.layer.remove();
  open = null;
  removeEventListener("pointerdown", onPointer, true);
  removeEventListener("keydown", onKey, true);
  removeEventListener("blur", onBlur);
}

function onPointer(e: Event): void {
  if (e.isTrusted) clearHighlight();
}

/** The user pressed a button that lives in a frame, or went elsewhere. */
function onBlur(e: Event): void {
  if (e.isTrusted) setTimeout(() => document.activeElement instanceof HTMLIFrameElement && clearHighlight());
}

function onKey(e: KeyboardEvent): void {
  if (e.isTrusted && e.key === "Escape") clearHighlight();
}

export function highlight(target: HTMLElement): void {
  clearHighlight();
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  try {
    // Only when it is out of sight; "nearest" still brings it out of a box that scrolls.
    const { top, bottom } = target.getBoundingClientRect();
    const block = top >= 0 && bottom <= innerHeight ? "nearest" : "center";
    target.scrollIntoView({ block, inline: "nearest", behavior: calm ? "auto" : "smooth" });
    // Never a provider's frame: a click into it shows only as the frame taking
    // the focus, which it would then have already.
    if (!(target instanceof HTMLIFrameElement)) target.focus({ preventScroll: true });
  } catch {
    // Best effort: not everything can be focused.
  }
  const ui = layer(STYLE, { passive: true });
  const ring = document.createElement("div");
  ring.className = "ring";
  ui.root.append(ring);
  ui.show(target);
  const mine = { layer: ui, frame: 0 };
  open = mine;
  let seen = "";
  const follow = () => {
    if (!ui.host.isConnected || !target.isConnected || !isVisible(target)) return clearHighlight();
    const { x, y, width, height } = target.getBoundingClientRect();
    const corner = getComputedStyle(target).borderTopLeftRadius;
    const radius = corner.endsWith("%") ? corner : `${(parseFloat(corner) || 0) + GAP}px`;
    const next = [x, y, width, height, radius].join();
    if (next !== seen) {
      seen = next;
      const zoom = ring.getBoundingClientRect().width / parseFloat(getComputedStyle(ring).width) || 1;
      const w = (width + 2 * GAP) / zoom;
      const h = (height + 2 * GAP) / zoom;
      ui.place(y - GAP, x - GAP, `.ring { width: ${w}px; height: ${h}px; border-radius: ${radius}; }`);
    }
    mine.frame = requestAnimationFrame(follow);
  };
  follow();
  addEventListener("pointerdown", onPointer, true);
  addEventListener("keydown", onKey, true);
  addEventListener("blur", onBlur);
}
