#!/usr/bin/env python3
"""Several vaults on one computer: the app against the real daemon, with real
keys and pointer events in the private GNOME session.

    cargo build -p voult-app -p voultd
    python3 -B scripts/test-desktop/test_vaults.py                # all
    python3 -B scripts/test-desktop/test_vaults.py switch         # some

Walkthroughs 1 to 3 of `plans/multiple-vaults.md`. Screenshots are for people.
"""

import os
import sys
import time

sys.dont_write_bytecode = True

import test_app as app  # noqa: E402
import test_settings as screens  # noqa: E402

OTHER_PASSWORD = "another horse entirely"
OUT = app.OUT
# What a screen reader hears for the one item of the second vault.
ITEM = "Only in Work, No username"


def status(daemon):
    return daemon.request({"do": "status"})


def names(daemon):
    return [v["name"] for v in status(daemon)["vaults"]]


def selected(daemon):
    """(name, state) of the vault every client sees."""
    now = status(daemon)
    return now["vault_name"], now["state"]


def add_by_request(daemon, name):
    """A second vault, made without the window. It is left selected and locked."""
    with app.Connection(daemon.direct) as c:  # setup belongs to one connection
        c.request({"do": "select_vault", "vault": None})
        c.request({"do": "prepare_vault", "name": name, "device_name": "Laptop", "password": OTHER_PASSWORD})
        c.request({"do": "commit_setup"})
        c.request({"do": "save", "item": None, "fields": {"title": {"text": "Only in " + name}}})
        c.request({"do": "lock"})


def select(daemon, name):
    vault = next(v["id"] for v in status(daemon)["vaults"] if v["name"] == name)
    daemon.request({"do": "select_vault", "vault": vault})


def start_again(d, daemon):
    """A new daemon on the data and runtime directories of the one that ended."""
    root = os.path.dirname(daemon.data)
    daemon.proc = d.spawn(
        [os.path.join(app.TARGET, "voultd")], stdout=daemon.out, stderr=daemon.out,
        env={"XDG_RUNTIME_DIR": root, "VOULT_DATA_DIR": daemon.data, "VOULT_TRAY": "/bin/true",
             "VOULT_APP": os.path.join(root, "window"),
             "WAYLAND_DISPLAY": os.path.join(d.env["XDG_RUNTIME_DIR"], "vd-0")})
    d.wait(lambda: os.path.exists(daemon.direct) and daemon.connectable(daemon.direct), 10)


def test_add(d, run):
    """Walkthrough 1: from the open vault through the menu to a new, open one."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    window = daemon.app()
    app.click(d, "Vault: " + first)
    app.click(d, "Add a vault…")
    app.wait_node(d, "Add a vault")
    app.wait_node(d, "%s is locked while you do this." % first)
    # Nothing of the vault before is left on screen, and it is locked.
    assert "All items" not in app.names(d)
    now = status(daemon)
    assert (now["state"], now["vault_id"]) == ("none", None), now
    assert [v["state"] for v in now["vaults"]] == ["locked"]

    # Back returns to it, still locked, and leaves nothing on disk.
    app.click(d, "Back")
    app.wait_node(d, "Unlock " + first)
    assert selected(daemon) == (first, "locked")
    assert len(os.listdir(os.path.join(daemon.data, "vaults"))) == 1

    # With one vault the lock screen has no switcher, so it is unlocked first.
    d.type(app.PASSWORD)
    d.key("Return")
    app.click(d, "Vault: " + first)
    app.click(d, "Add a vault…")
    app.click(d, "Create a new vault")
    app.wait_node(d, "Choose a master password")
    d.type(OTHER_PASSWORD)
    d.key("Return")
    d.type(OTHER_PASSWORD)  # again, to be sure of it
    app.click(d, "Vault name")
    d.type("Work")
    app.click(d, "Continue")
    app.wait_node(d, "Save your recovery file", timeout=30)
    app.click(d, "Save recovery file…")
    screens.choose_save(d, os.path.join(d.env["HOME"], "recovery-of-work.pdf"))
    screens.said(d, "Saved and checked:")
    app.click(d, "Continue")
    app.wait_node(d, "Your vault is ready", timeout=30)
    app.click(d, "Open Voult")
    app.wait_node(d, "Vault: Work")
    d.screenshot(OUT + "/vaults-added.png")
    assert selected(daemon) == ("Work", "unlocked")
    assert names(daemon) == [first, "Work"]
    assert window.poll() is None


def test_switch(d, run):
    """Walkthrough 2, by keyboard alone: two steps."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    daemon.app()
    app.wait_node(d, "Unlock Work")
    d.type(OTHER_PASSWORD)
    d.key("Return")
    app.wait_node(d, ITEM)

    d.key("ctrl+1")
    app.wait_node(d, "Unlock " + first)
    assert ITEM not in app.names(d)
    assert selected(daemon) == (first, "locked")
    assert all(v["state"] == "locked" for v in status(daemon)["vaults"])
    d.type(app.PASSWORD)
    d.key("Return")
    app.wait_node(d, "Lock", "button")
    assert selected(daemon) == (first, "unlocked")
    assert ITEM not in app.names(d)
    d.screenshot(OUT + "/vaults-switched.png")


def test_typed_password_is_gone(d, run):
    """What was typed for one vault does not wait in the field of another."""
    daemon = run("locked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    select(daemon, first)
    daemon.app()
    app.wait_node(d, "Unlock " + first)
    d.type(app.PASSWORD)
    d.key("ctrl+2")
    app.wait_node(d, "Unlock Work")
    # Enter on an empty field does nothing; the text of before would be refused.
    d.key("Return")
    time.sleep(1.5)
    assert not any("Wrong password" in n for n in app.names(d))
    d.type(OTHER_PASSWORD)
    d.key("Return")
    app.wait_node(d, ITEM)


def test_unsaved_edit(d, run):
    """Switching over typed text asks first; keeping it changes nothing."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    select(daemon, first)
    daemon.unlock()
    daemon.app()
    app.click(d, "New item")
    app.wait_node(d, "Save", "button")
    d.type("half typed")
    d.key("ctrl+2")
    app.wait_node(d, "Discard your changes?")
    app.click(d, "Keep editing")
    app.gone(d, "Discard your changes?")
    assert selected(daemon) == (first, "unlocked")
    d.key("ctrl+2")
    app.click(d, "Discard and switch")
    app.wait_node(d, "Unlock Work")
    assert selected(daemon) == ("Work", "locked")


def test_restart(d, run):
    """Walkthrough 3: the lock screen names the vault used last."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    window = daemon.app()
    app.wait_node(d, "Unlock Work")
    window.terminate()
    window.wait(10)
    d.wait(lambda: not d.windows(), 10)
    # The same data directory under a new daemon.
    daemon.proc.terminate()
    daemon.proc.wait(20)
    start_again(d, daemon)
    daemon.app()
    app.wait_node(d, "Unlock Work")
    now = status(daemon)
    assert names(daemon) == [first, "Work"]
    assert {v["state"] for v in now["vaults"]} == {"locked"}


def test_switched_elsewhere(d, run):
    """Another client switches while this window shows items."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    select(daemon, first)
    daemon.unlock()
    daemon.app()
    app.wait_node(d, "All items")
    select(daemon, "Work")
    app.wait_node(d, "Unlock Work")
    assert "All items" not in app.names(d)


def test_damaged(d, run):
    """A vault that cannot be read: the other opens, this one can be removed."""
    daemon = run("unlocked")
    first = names(daemon)[0]
    add_by_request(daemon, "Work")
    vault = status(daemon)["vault_id"]
    daemon.proc.terminate()
    daemon.proc.wait(20)
    file = os.path.join(daemon.data, "vaults", vault, "vault.db")
    # SQLite would put good pages back from the write-ahead log.
    for side in ("-wal", "-shm"):
        if os.path.exists(file + side):
            os.remove(file + side)
    with open(file, "r+b") as f:
        f.write(os.urandom(8192))
    start_again(d, daemon)
    daemon.app()
    app.wait_node(d, "This vault cannot be read")
    app.click(d, "Remove from this computer…")
    d.screenshot(OUT + "/vaults-damaged-remove.png")
    app.click(d, "I understand this cannot be undone")
    app.click(d, "Remove from this computer")
    app.wait_node(d, "Unlock " + first)
    assert names(daemon) == [first]
    assert not os.path.exists(os.path.join(daemon.data, "vaults", vault))


if __name__ == "__main__":
    app.TESTS = {name[5:]: f for name, f in globals().items() if name.startswith("test_") and callable(f)}
    sys.argv[1:1] = ["--daemon", "real"]
    app.main()
