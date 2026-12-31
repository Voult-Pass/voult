import { Lock } from "lucide-react";
import { OFF_BROWSER } from "../../lib/display.ts";
import type { PopupMessage, Status } from "../../lib/messages.ts";
import { openTab } from "../api.ts";

const DOWNLOAD = "https://github.com/lucytang1/voult#readme";

interface Screen {
  title: string;
  text: string;
  action?: { label: string; message: PopupMessage | "download" };
}

const SCREENS: Record<Exclude<Status, "unlocked">, Screen> = {
  connecting: {
    title: "Connecting to Voult",
    text: "One moment.",
    action: { label: "Try again", message: { popup: "retry" } },
  },
  host_missing: {
    title: "Voult isn't connected to this browser",
    text: "Install the Voult app, then open this again. A browser installed as a Snap or Flatpak package cannot connect to it.",
    action: { label: "Get Voult", message: "download" },
  },
  daemon_down: {
    title: "Voult isn't running",
    text: "Start it to use your logins.",
    action: { label: "Open Voult", message: { popup: "start" } },
  },
  needs_approval: {
    title: "Approve this browser in Voult",
    text: "Unlock Voult and click Allow. If you don't see the request, ask again.",
    action: { label: "Ask again", message: { popup: "retry" } },
  },
  no_vault: {
    // True for the first vault and for another one being added.
    title: "Finish setting up",
    text: "Choose a master password in the Voult app.",
    action: { label: "Open Voult", message: { popup: "open_app" } },
  },
  removed: {
    title: "This computer was removed",
    text: "Another computer removed it from your vault. Voult shows what you can still do.",
    action: { label: "Open Voult", message: { popup: "open_app" } },
  },
  locked: {
    title: "Voult is locked",
    text: "You type your master password in Voult, never here.",
    action: { label: "Unlock", message: { popup: "unlock" } },
  },
};

export function StatusScreen({
  status,
  vault,
  busy,
  error,
  run,
}: {
  status: Exclude<Status, "unlocked">;
  /** The selected vault's name, when known. */
  vault: string | null;
  busy: boolean;
  error: string | null;
  run: (message: PopupMessage) => void;
}) {
  const { title, text, action } = SCREENS[status];
  return (
    <main className="status">
      <Lock size={24} aria-hidden="true" />
      <h1>{status === "locked" && vault !== null ? `${vault} is locked` : title}</h1>
      <p>{text}</p>
      {action && (
        <button
          type="button"
          className="button button--primary"
          disabled={busy}
          autoFocus
          onClick={() => (action.message === "download" ? openTab(DOWNLOAD) : run(action.message))}
        >
          {action.label}
        </button>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </main>
  );
}

/** The daemon finds the whole browser controlled: only unlocking and locking are left. */
export function ControlledScreen({
  status,
  busy,
  error,
  run,
}: {
  status: Status;
  busy: boolean;
  error: string | null;
  run: (message: PopupMessage) => void;
}) {
  const action =
    status === "locked"
      ? { label: "Unlock", message: { popup: "unlock" } as const }
      : status === "unlocked"
        ? { label: "Lock", message: { popup: "lock" } as const }
        : null;
  return (
    <main className="status">
      <Lock size={24} aria-hidden="true" />
      <h1>Voult is off in this browser</h1>
      <p>{OFF_BROWSER}</p>
      {action && (
        <button type="button" className="button button--primary" disabled={busy} autoFocus onClick={() => run(action.message)}>
          {action.label}
        </button>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </main>
  );
}
