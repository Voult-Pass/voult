import { useState } from "react";
import { hostOf, shown } from "../../lib/display.ts";
import type { Card } from "../../lib/messages.ts";
import { FolderSelect } from "./FolderSelect.tsx";

/**
 * The login waiting to be saved from the tab in front, for when the page cannot
 * show the card itself. Holds no password.
 */
export function PendingSave({
  card,
  busy,
  onSave,
  onDismiss,
}: {
  card: Card;
  busy: boolean;
  onSave: (folder: string | null) => void;
  onDismiss: () => void;
}) {
  const [folder, setFolder] = useState(card.folder);
  const update = card.kind === "update";
  const heading = update ? "Update the password?" : "Save this login?";

  return (
    <section className="pending" aria-label={heading}>
      <div className="pending__text">
        <h2>{heading}</h2>
        <p className="muted ellipsis">
          {[hostOf(card.origin), shown(card.username) || "No username", card.vault].filter(Boolean).join(" \u00b7 ")}
        </p>
      </div>
      {/* An update never moves the login. */}
      {update ? (
        <span className="muted ellipsis">{shown(card.folders.find((f) => f.id === card.folder)?.name ?? "Unfiled")}</span>
      ) : (
        <FolderSelect destination folders={card.folders} selected={folder} onSelect={setFolder} />
      )}
      <button type="button" className="button" disabled={busy} onClick={onDismiss}>
        Not now
      </button>
      <button type="button" className="button button--primary" disabled={busy} onClick={() => onSave(folder)}>
        {update ? "Update" : "Save"}
      </button>
    </section>
  );
}
