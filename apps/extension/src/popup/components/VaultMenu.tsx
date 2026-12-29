import { useEffect, useRef, useState } from "react";
import { ChevronDown, Vault } from "lucide-react";
import type { VaultId, VaultName } from "../../background/protocol.ts";
import { shown, vaultName } from "../../lib/display.ts";

/**
 * The vault's name, and a menu of the others. One is open at a time: picking
 * another locks this one and opens the unlock window. Arrows, Home and End
 * move, Enter picks, Escape returns to the button.
 */
export function VaultMenu({
  vaults,
  selected,
  onSelect,
}: {
  vaults: VaultName[];
  /** Null while a new vault is being added in the app. */
  selected: VaultId | null;
  onSelect: (vault: VaultId) => void;
}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const label = vaultName(vaults, selected) ?? "New vault";

  useEffect(() => {
    if (!open) return;
    const rows = list.current!;
    (rows.querySelector<HTMLElement>('[aria-checked="true"]') ?? rows.querySelector("button"))?.focus();
  }, [open]);

  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  return (
    <div
      className="vaults"
      onKeyDown={(e) => {
        if (!open) return;
        const rows = [...list.current!.querySelectorAll("button")];
        const at = rows.indexOf(document.activeElement as HTMLButtonElement);
        const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: rows.length - 1 }[e.key];
        if (to !== undefined) {
          e.preventDefault();
          rows[(to + rows.length) % rows.length].focus();
        } else if (e.key === "Escape") {
          e.preventDefault();
          close();
        } else if (e.key === "Tab") {
          // A menu is left, not walked through: focus moves on from the button.
          close();
        }
      }}
    >
      <button
        ref={trigger}
        type="button"
        className="vaults__button"
        aria-label={`Vault: ${label}`}
        aria-haspopup="menu"
        aria-expanded={open}
        title={label}
        onClick={() => setOpen(!open)}
      >
        <Vault size={16} aria-hidden="true" />
        <span className="ellipsis">{label}</span>
        <ChevronDown size={16} aria-hidden="true" />
      </button>
      {open && (
        <>
          <button type="button" className="backdrop" aria-label="Close" tabIndex={-1} onClick={close} />
          <div ref={list} className="menu menu--vaults" role="menu" aria-label="Vaults">
            {vaults.map((vault) => (
              <button
                key={vault.id}
                type="button"
                role="menuitemradio"
                aria-checked={vault.id === selected}
                tabIndex={-1}
                className="menu__item"
                onClick={() => {
                  close();
                  if (vault.id !== selected) onSelect(vault.id);
                }}
              >
                <span className="ellipsis">{shown(vault.name)}</span>
              </button>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
