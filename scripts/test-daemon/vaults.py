#!/usr/bin/env python3
"""Several vaults on one computer (plan `multiple-vaults`, phase M1): one is open
at a time, switching locks the one before, and a new vault writes nothing until
it is committed.

    cargo build --release -p voultd
    scripts/test-daemon/vaults.py [BINARIES] [--rounds 20]

Every vault costs real Argon2id runs, so use a release build. `--rounds 1000` is
the full check of "a switch sent while an unlock is running".
"""

import argparse
import random
import shutil
import sys
import time
from pathlib import Path

from daemon import ROOT, WORK, Client, Refused, environment, isolate, start, stop, text

PASSWORDS = {"Personal": "personal-master-Kq83-walrus", "Work": "work-master-Vn51-ibex"}
MAX_VAULTS = 8


class World:
    def __init__(self, binaries):
        self.binaries = binaries
        self.base = WORK / "vaults"
        shutil.rmtree(self.base, ignore_errors=True)
        self.env = environment(self.base)
        self.data = self.base / "data"
        self.log = self.base / "voultd.log"
        self.process = None
        self.start()

    def start(self):
        self.process = start(self.binaries, self.env, self.log)
        self.app = Client(self.env, process=self.process)

    def stop(self):
        self.app.close()
        stop(self.process)

    def restart(self):
        self.stop()
        self.start()

    def ask(self, do, **body):
        return self.app.ask(do, **body)

    def refused(self, code, do, **body):
        try:
            self.ask(do, **body)
        except Refused as error:
            assert error.code == code, f"{do}: {error}"
        else:
            raise AssertionError(f"{do} was not refused")

    def status(self):
        return self.ask("status")

    def selected(self):
        return self.status()["vault_id"]

    def states(self):
        """{name: state}, with at most one of them open."""
        status = self.status()
        states = {v["name"]: v["state"] for v in status["vaults"]}
        assert list(states.values()).count("unlocked") <= 1, states
        return states

    def files(self):
        """Every file of the data directory with its size and time, to show that
        nothing was written."""
        return {str(p.relative_to(self.data)): (p.stat().st_size, p.stat().st_mtime_ns)
                for p in self.data.rglob("*") if p.is_file()}

    def add_vault(self, name, password):
        self.ask("select_vault", vault=None)
        self.ask("prepare_vault", name=name, device_name="Desk", password=password)
        self.ask("commit_setup")
        return self.selected()

    def add_item(self, title):
        self.ask("save", item=None,
                 fields={"title": text(title), "password": text(f"pw-{title}")})

    def titles(self):
        return sorted(row["title"] for row in self.ask("list")["items"])


def two_vaults(world):
    assert world.status()["vaults"] == [] and not world.files()

    personal = world.add_vault("Personal", PASSWORDS["Personal"])
    world.add_item("only-in-personal")
    assert world.states() == {"Personal": "unlocked"}

    print("a new vault locks the one before")
    before = world.files()
    world.ask("select_vault", vault=None)
    status = world.status()
    assert status["vault_id"] is None and status["state"] == "none"
    assert world.states() == {"Personal": "locked"}
    world.refused("no_vault", "list")

    print("leaving a draft writes nothing")
    world.ask("prepare_vault", name="Never", device_name="Desk", password="never-committed-1234")
    world.ask("select_vault", vault=personal)
    assert world.selected() == personal and world.states() == {"Personal": "locked"}
    world.ask("select_vault", vault=None)
    world.ask("select_vault", vault=personal)
    # A draft whose connection closes is given up, and the vault before is back.
    other = Client(world.env)
    other.ask("select_vault", vault=None)
    other.close()
    deadline = time.monotonic() + 10
    while world.selected() != personal:
        assert time.monotonic() < deadline, "the draft stayed"
        time.sleep(0.05)
    assert [p for p in world.files() if p.startswith("vaults/")] == \
        [p for p in before if p.startswith("vaults/")], world.files()

    work = world.add_vault("Work", PASSWORDS["Work"])
    world.add_item("only-in-work")
    assert world.states() == {"Personal": "locked", "Work": "unlocked"}

    print("switching")
    world.ask("select_vault", vault=personal)
    assert world.selected() == personal
    assert world.states() == {"Personal": "locked", "Work": "locked"}
    world.refused("locked", "list")
    # A password is tried only on the vault it was typed for.
    world.refused("not_found", "unlock", vault=work, password=PASSWORDS["Work"])
    world.refused("wrong_password", "unlock", password=PASSWORDS["Work"])
    world.ask("unlock", password=PASSWORDS["Personal"])
    assert world.titles() == ["only-in-personal"]
    world.ask("select_vault", vault=work)
    assert world.status()["locked_by"] == "switched"
    world.ask("unlock", password=PASSWORDS["Work"])
    assert world.titles() == ["only-in-work"]
    # Selecting the selected one changes nothing.
    world.ask("select_vault", vault=work)
    assert world.states()["Work"] == "unlocked"

    print("after a restart the last one is selected, and all are locked")
    world.restart()
    assert world.selected() == work
    assert world.states() == {"Personal": "locked", "Work": "locked"}
    assert [v["name"] for v in world.status()["vaults"]] == ["Personal", "Work"]
    return personal, work


def switch_during_unlock(world, personal, work, rounds):
    """An unlock and a switch sent at once, from two connections. Whichever the
    daemon takes first, once the switch is answered nothing of the vault before
    can be had."""
    print(f"a switch during an unlock, {rounds} rounds")
    names = {personal: "Personal", work: "Work"}
    other = Client(world.env)
    current = world.selected()
    for _ in range(rounds):
        target = personal if current == work else work
        world.app.next += 1
        unlock = world.app.next
        world.app._send({"id": unlock, "body": {
            "do": "unlock", "vault": current, "password": PASSWORDS[names[current]]}})
        time.sleep(random.choice((0, random.uniform(0, 0.02), random.uniform(0, 0.4))))
        other.ask("select_vault", vault=target)
        for do, body in (("list", {}), ("icons", {}), ("devices", {})):
            try:
                reply = other.ask(do, **body)
            except Refused as error:
                assert error.code == "locked", f"{do}: {error}"
            else:
                raise AssertionError(f"{do} answered after the switch: {reply}")
        # The unlock's own answer: done, or refused as no longer selected.
        while True:
            reply = world.app._receive().get("reply")
            if reply and reply["id"] == unlock:
                break
        refused = reply["result"].get("Err", {}).get("code")
        assert refused in (None, "not_found", "locked"), reply
        states = world.states()
        assert set(states.values()) == {"locked"}, states
        assert world.selected() == target
        current = target
    other.close()


def damaged(world, personal, work):
    print("a damaged vault does not stop the others, and can be removed")
    world.ask("select_vault", vault=work)
    world.stop()
    junk = world.data / "vaults" / work / "vault.db"
    for side in ("-wal", "-shm"):
        junk.with_name(junk.name + side).unlink(missing_ok=True)
    junk.write_bytes(b"not a database, but long enough to be read as one" * 100)
    world.start()
    assert world.states() == {"Personal": "locked", "Work": "damaged"}
    [entry] = [v for v in world.status()["vaults"] if v["id"] == work]
    assert entry["attention"], entry
    world.ask("select_vault", vault=personal)
    world.ask("unlock", password=PASSWORDS["Personal"])
    assert world.titles() == ["only-in-personal"]
    world.ask("select_vault", vault=work)
    assert world.status()["state"] == "damaged"
    world.ask("remove_vault_here", vault=work)
    assert world.states() == {"Personal": "locked"}
    assert world.selected() == personal
    assert not (world.data / "vaults" / work).exists()


def limit(world, personal):
    print("a ninth vault is refused")
    for n in range(2, MAX_VAULTS + 1):
        world.add_vault(f"Vault{n}", f"master-number-{n}-Zr47")
        world.states()
    assert len(world.status()["vaults"]) == MAX_VAULTS
    selected = world.selected()
    world.refused("invalid", "select_vault", vault=None)
    assert world.selected() == selected and world.states()[f"Vault{MAX_VAULTS}"] == "unlocked"

    print("removing every vault leaves no trace")
    for vault in [v["id"] for v in world.status()["vaults"]]:
        world.ask("select_vault", vault=vault)
        world.ask("remove_vault_here", vault=vault)
    assert world.status()["vaults"] == [] and world.status()["state"] == "none"
    assert not world.files(), world.files()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binaries", nargs="?", default=ROOT / "target/release")
    parser.add_argument("--rounds", type=int, default=20)
    args = parser.parse_args()
    isolate()
    WORK.mkdir(parents=True, exist_ok=True)
    world = World(Path(args.binaries))
    try:
        personal, work = two_vaults(world)
        switch_during_unlock(world, personal, work, args.rounds)
        damaged(world, personal, work)
        limit(world, personal)
    finally:
        world.stop()
    log = world.log.read_text()
    named = [name for name in ["Personal", "Work", "Never", "Vault2", *PASSWORDS.values()]
             if name in log]
    assert not named, f"in the daemon's log: {named}"
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
