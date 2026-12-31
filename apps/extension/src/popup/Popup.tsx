import { useCallback, useEffect, useRef, useState } from "react";
import { Lock, Menu, Search } from "lucide-react";
import { copiedMessage, inFolder, OFF_TAB, UNFILED, vaultName } from "../lib/display.ts";
import { CHANGED, type Card, type PopupList, type PopupMessage, type PopupStatus } from "../lib/messages.ts";
import { call } from "./api.ts";
import { FolderSelect } from "./components/FolderSelect.tsx";
import { ItemDetails } from "./components/ItemDetails.tsx";
import { ItemList } from "./components/ItemList.tsx";
import { PendingSave } from "./components/PendingSave.tsx";
import { ControlledScreen, StatusScreen } from "./components/StatusScreen.tsx";
import { VaultMenu } from "./components/VaultMenu.tsx";

export function Popup() {
  const [state, setState] = useState<PopupStatus | null>(null);
  const [list, setList] = useState<PopupList | null>(null);
  const [pending, setPending] = useState<Card | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [menu, setMenu] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState("");
  const [revision, setRevision] = useState(0);
  const toastTimer = useRef<number>(undefined);

  const fail = useCallback((e: unknown) => setError(e instanceof Error ? e.message : "Something went wrong."), []);

  const run = useCallback(
    (message: PopupMessage) => {
      setBusy(true);
      setError(null);
      setMenu(false);
      call<PopupStatus>(message)
        .then((next) => next?.status && setState(next), fail)
        .finally(() => setBusy(false));
    },
    [fail],
  );

  useEffect(() => run({ popup: "status" }), [run]);

  // The worker says when something changed; the status is read again without
  // reconnecting, so this cannot loop.
  useEffect(() => {
    const listener = (message: unknown) => {
      if (message !== CHANGED) return;
      setRevision((r) => r + 1);
      call<PopupStatus>({ popup: "read" }).then(setState, fail);
    };
    chrome.runtime.onMessage.addListener(listener);
    return () => chrome.runtime.onMessage.removeListener(listener);
  }, [fail]);

  // With the whole browser controlled, the daemon gives out nothing.
  const unlocked = state?.status === "unlocked" && !state.controlled;
  const vault = state?.selected ?? null;
  // Another vault: nothing of the one before may be drawn, not even once, so
  // this happens while rendering rather than in an effect.
  const [listed, setListed] = useState(vault);
  if (vault !== listed) {
    setListed(vault);
    setList(null);
    setPending(null);
    setIcons({});
    setQuery("");
    setSelected(null);
    setToast("");
  }
  // An error about one state says nothing about the next.
  useEffect(() => setError(null), [state?.status, vault]);

  useEffect(() => {
    // Nothing from the vault stays on screen once it is locked.
    if (!unlocked) {
      setList(null);
      setIcons({});
      return;
    }
    let stale = false;
    const timer = window.setTimeout(() => {
      // A list asked for just before a lock fails: that is not news.
      call<PopupList>({ popup: "list", text: query }).then(
        (next) => !stale && setList(next),
        (e) => !stale && fail(e),
      );
    }, query ? 150 : 0);
    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [unlocked, vault, query, revision, fail]);

  // What waits to be saved. A failure says nothing: the capture stays, and is
  // asked for again the next time.
  useEffect(() => {
    if (!unlocked) {
      setPending(null);
      return;
    }
    let stale = false;
    call<Card | null>({ popup: "pending" }).then(
      (next) => !stale && setPending(next),
      () => undefined,
    );
    return () => {
      stale = true;
    };
  }, [unlocked, vault, revision]);

  const answerPending = (message: PopupMessage) => {
    setBusy(true);
    setError(null);
    call(message)
      .then(() => {
        setPending(null);
        setRevision((r) => r + 1);
      }, fail)
      .finally(() => setBusy(false));
  };

  // Asked for apart from the list, which is read again at every key typed.
  useEffect(() => {
    const named = new Set([...(list?.items ?? []), ...(list?.matches ?? [])].flatMap((l) => l.icon ?? []));
    const origins = [...named].filter((origin) => !(origin in icons));
    if (!origins.length) return;
    let stale = false;
    call<Record<string, string>>({ popup: "icons", origins }).then(
      (more) => !stale && setIcons((have) => ({ ...have, ...more })),
      // The letter tiles stay.
      () => undefined,
    );
    return () => {
      stale = true;
    };
    // Not on `icons`: one the daemon did not send would be asked for for ever.
  }, [list]);

  const copy = (value: () => Promise<string>) => {
    setError(null);
    value()
      .then(async (text) => {
        await navigator.clipboard.writeText(text);
        // The daemon clears it later; this popup may be long gone by then.
        await call({ popup: "copied", text }).catch(async (e: unknown) => {
          // Nothing would clear it later, so it does not stay.
          await navigator.clipboard.writeText("");
          throw e;
        });
        setToast(copiedMessage(state!.clearSeconds));
        window.clearTimeout(toastTimer.current);
        toastTimer.current = window.setTimeout(() => setToast(""), 4000);
      })
      .catch(fail);
  };

  if (!state) return <div className="shell" />;
  if (state.controlled && !["connecting", "host_missing", "daemon_down"].includes(state.status)) {
    return (
      <div className="shell">
        <ControlledScreen status={state.status} busy={busy} error={error} run={run} />
      </div>
    );
  }
  // The daemon lists none until this browser is approved. Without an answer
  // from it, the list is an old one.
  const vaultMenu = state.vaults.length > 0 &&
    ["locked", "unlocked", "no_vault", "removed"].includes(state.status) && (
      <VaultMenu vaults={state.vaults} selected={state.selected} onSelect={(id) => run({ popup: "switch", vault: id })} />
    );
  if (!unlocked) {
    return (
      <div className="shell">
        {vaultMenu && <header className="topbar">{vaultMenu}</header>}
        <StatusScreen
          status={state.status as Exclude<PopupStatus["status"], "unlocked">}
          vault={vaultName(state.vaults, state.selected)}
          busy={busy}
          error={error}
          run={run}
        />
      </div>
    );
  }

  const folder = state.folder;
  const items = inFolder(list?.items ?? [], folder);
  const shown = new Set(items.map((i) => i.item));
  const matches = (list?.matches ?? []).filter((m) => shown.has(m.item));
  const matched = new Set(matches.map((m) => m.item));
  const others = items.filter((i) => !matched.has(i.item));
  const current = items.find((i) => i.item === selected) ?? items.find((i) => i.item === matches[0]?.item) ?? others[0];
  const folderName = (id: string | null) => list?.folders.find((f) => f.id === id)?.name ?? "Unfiled";

  return (
    <div className="shell">
      <header className="topbar">
        <button type="button" className="icon" aria-label="Menu" aria-haspopup="menu" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          <Menu size={16} />
        </button>
        {vaultMenu}
        <label className="search">
          <Search size={16} aria-hidden="true" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search logins"
            aria-label="Search logins"
            autoComplete="off"
            spellCheck={false}
            autoFocus
          />
        </label>
        <FolderSelect
          folders={list?.folders ?? []}
          selected={folder}
          onSelect={(value) => {
            setState({ ...state, folder: value });
            run({ popup: "folder", folder: value });
          }}
        />
        <button type="button" className="icon" aria-label="Lock Voult" title="Lock" onClick={() => run({ popup: "lock" })}>
          <Lock size={16} />
        </button>
      </header>

      {menu && (
        <>
          <button type="button" className="backdrop" aria-label="Close menu" tabIndex={-1} onClick={() => setMenu(false)} />
          <div className="menu menu--main" role="menu">
            <button type="button" role="menuitem" className="menu__item" onClick={() => run({ popup: "open_app" })}>
              Open Voult
            </button>
            <button type="button" role="menuitem" className="menu__item" onClick={() => run({ popup: "lock" })}>
              Lock
            </button>
          </div>
        </>
      )}

      {list?.controlled && <p className="warning">{OFF_TAB}</p>}
      {list?.origin?.startsWith("http:") && <p className="warning">This page is not encrypted. Fill only if you trust it.</p>}
      {error && (
        <p className="error error--strip" role="alert">
          {error}
        </p>
      )}

      {pending && (
        <PendingSave
          // A new capture starts with its own folder.
          key={pending.id}
          card={pending}
          busy={busy}
          onSave={(folder) => answerPending({ popup: "pending_save", id: pending.id, folder })}
          onDismiss={() => answerPending({ popup: "pending_dismiss", id: pending.id })}
        />
      )}

      <div className="panes">
        <ItemList
          matches={matches}
          others={others}
          icons={icons}
          selected={current?.item ?? null}
          onSelect={setSelected}
          empty={
            !list
              ? "Loading"
              : query || (folder && folder !== UNFILED) || list.items.length
                ? "No logins match."
                : "No logins yet. Sign in to a site and Voult offers to save it."
          }
        />
        {current ? (
          <ItemDetails
            // A new login starts masked, from its very first frame.
            key={current.item}
            login={current}
            icon={current.icon ? icons[current.icon] : undefined}
            match={matches.find((m) => m.item === current.item)}
            origin={list?.origin ?? null}
            folder={folderName(current.folder)}
            off={list?.controlled ?? false}
            onCopy={copy}
            onError={fail}
          />
        ) : (
          <section className="details" />
        )}
      </div>
      <p className="toast" role="status" aria-live="polite">
        {toast}
      </p>
    </div>
  );
}
