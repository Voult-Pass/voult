// "You sign in with Google here": the saved provider sign-ins of this site, in
// the corner under Voult's toolbar button, where the save card also shows.
// It comes by itself, so it takes no focus and stays out of the page's way.

import { ROW_STYLE, rowButton, type Row } from "./dropdown.ts";
import { CORNER, el, layer, type Layer } from "./ui.ts";

const STYLE = `
${CORNER}
${ROW_STYLE}
.surface { width: 320px; max-width: calc(100vw - 32px); max-height: min(420px, calc(100vh - 32px)); overflow-y: auto; padding-bottom: 4px; }
.head { display: flex; align-items: center; padding: 4px 4px 4px 12px; }
.head span { flex: 1; }
.icon { width: 28px; height: 28px; border: 0; border-radius: 6px; background: none; font-size: 16px; }
.icon:hover { background: #3f072c; }
`;

let open: { layer: Layer; key: string } | null = null;

export function offerOpen(): boolean {
  return open !== null;
}

export function closeOffer(): void {
  open?.layer.remove();
  open = null;
}

/** `dismissed`: the user closed it. */
export function showOffer(rows: Row[], dismissed: () => void): void {
  // The page only drew itself anew: a click on its way must not be lost.
  const key = JSON.stringify(rows.map((r) => [r.primary, r.lines]));
  if (open?.key === key) return;
  closeOffer();
  const ui = layer(STYLE);
  const box = el("div", "surface");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-label", "Voult: saved sign-ins");
  const head = el("div", "head muted");
  const close = ui.button("icon", () => {
    closeOffer();
    dismissed();
  });
  close.textContent = "\u00d7";
  close.setAttribute("aria-label", "Close");
  head.append(el("span", "", "Voult"), close);
  box.append(head, ...rows.map((row) => rowButton(ui, row, closeOffer)));
  ui.root.append(box);
  ui.show();
  ui.keep();
  open = { layer: ui, key };
}
