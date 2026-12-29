"""`real_sites.py report`: one or two runs of `check` in a table."""

import os
import statistics

from inpage import load


def rows_of(directory):
    """{(id, requirement, key): (outcome, want, got)} and the latencies."""
    found, times = {}, []
    directory = os.path.join(directory, "check")
    for name in sorted(os.listdir(directory)):
        r = name.endswith(".json") and load(os.path.join(directory, name))
        if not r:
            continue
        want = r.get("want") or {}
        status = "error" if r.get("error") else r.get("status", "ok")
        if status != "ok":
            for key, value in (want.get("fields") or {}).items():
                found[r["id"], field_row(r["kind"], value), key] = ("blocked", value, status)
            for key in want.get("providers") or {}:
                for row in ("oauth offer+highlight", "oauth click"):
                    found[r["id"], row, key] = ("blocked", "offer", status)
            found[r["id"], "page", r["id"]] = ("blocked", "loads", r.get("reason") or r.get("error") or status)
        for c in r.get("checks", ()):
            row = {"oauth": "oauth offer+highlight", "click": "oauth click", "false_offer": "false offers",
                   "generate": "generate + rules"}.get(c["req"], c["req"])
            if c["req"] == "fields":
                row = field_row(r["kind"], c["want"])
                if c.get("ms") is not None and c["got"] != "nothing":
                    times.append(c["ms"])
            found[r["id"], row, c["key"]] = (c["outcome"], c["want"], c["got"])
        for i, error in enumerate(r.get("errors", ())):
            found[r["id"], "errors", str(i)] = ("fail", "runs", error)
    return found, times


def field_row(kind, want):
    return "fields %s: %s" % (kind, "quiet where unwanted" if want == "nothing" else "shown where wanted")


def report(runs):
    loaded = [rows_of(r) for r in runs]
    outcomes = ("pass", "fail", "missing", "blocked")
    names = sorted({k[1] for rows, _ in loaded for k in rows})
    print("%-44s %s" % ("requirement", "   |   ".join("pass fail miss blkd" for _ in runs)))
    for name in names:
        cells = []
        for rows, _ in loaded:
            mine = [v[0] for k, v in rows.items() if k[1] == name]
            cells.append(" ".join("%4d" % mine.count(o) for o in outcomes))
        print("%-44s %s" % (name, "   |   ".join(cells)))
    for run_dir, (_, times) in zip(runs, loaded):
        if times:
            p95 = sorted(times)[min(len(times) - 1, int(len(times) * 0.95))]
            print("latency %s: median %d ms, p95 %d ms, n=%d"
                  % (run_dir, statistics.median(times), p95, len(times)))
    for run_dir, (rows, _) in zip(runs, loaded):
        print("\nfailures in %s (id key wanted got)" % run_dir)
        for (ident, row, key), (outcome, want, got) in sorted(rows.items()):
            if outcome in ("fail", "missing"):
                print("  %-22s [%s] %s: wanted %s, got %s" % (ident, row, key, want, got))
    if len(runs) == 2:
        a, b = loaded[0][0], loaded[1][0]
        print("\nchanged, %s -> %s" % tuple(runs))
        for key in sorted(a.keys() | b.keys()):
            was, now = a.get(key, ("-",))[0], b.get(key, ("-",))[0]
            if was != now:
                print("  %-22s [%s] %s: %s -> %s" % (key[0], key[1], key[2], was, now))
