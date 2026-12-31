#!/usr/bin/env python3
"""The real extension on real public sites, in the private GNOME session of
`scripts/test-desktop`, through the real `voult-browser-host` to a throwaway
`voultd` with invented logins. Never the user's Chrome profile or vault.

    cargo build -p voult-browser-host -p voultd -p voult-app && (cd apps/extension && npm run build:test)
    python3 -B scripts/test-sites/real_sites.py survey                  # what is on each page
    python3 -B scripts/test-sites/real_sites.py check --only github-login,medium-login
    python3 -B scripts/test-sites/real_sites.py report target/sites [OTHER_RUN]

`sites.txt`: `id | kind | url | [held] [open=TEXT]`. `check` also needs
`truth.json` (or --truth FILE), what should happen on each page, written from the
survey's screenshots. Sites change: look at the page before believing a failure.
`{id: {"page": "ok|blocked|gone", "fields": {key: "logins|generate|nothing"},
"providers": {"google": button key}, "also": [providers with no key], "rules": {"min", "max", "lower", "upper",
"digit", "symbol", "symbols_allowed", "no_symbols"}}}`.

Options of survey and check: --only id,id  --kind k  --held (only held pages;
otherwise they are left out unless named)  --shard i/n (1-based)  --jobs n
--out DIR  --resume  --build DIR (DIR/dist, DIR/voultd, DIR/voult-browser-host,
DIR/voult-app; default: this tree).

On real sites: public pages only are loaded. No submit, continue or sign-in
button is pressed and Enter is never sent. The one exception is the OAuth click
check, where the click is swallowed before the site sees it. A page that blocks
us is recorded as blocked; nothing is disguised.

`collect.js` reads the page, `inpage.py` drives it, `checks.py` judges it and
`report.py` tabulates.
"""

import argparse
import contextlib
import os
import re
import signal
import subprocess
import sys
import time
import traceback

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path[:0] = [HERE, os.path.join(ROOT, "scripts", "test-desktop")]

import test_extension as te  # noqa: E402
from chrome import Chrome, CdpError  # noqa: E402
from desktop import Desktop  # noqa: E402
from checks import check  # noqa: E402
from inpage import blocked_reason, collect, load, prepare, quiet, save, screenshot  # noqa: E402
from report import report  # noqa: E402

PAGE_LIMIT = 90
PRELOAD = 3
class Hang(BaseException):
    """The hard limit of one page. Not an Exception, so nothing swallows it."""


def on_alarm(*_):
    raise Hang()


def sites():
    found = []
    with open(os.path.join(HERE, "sites.txt")) as f:
        for line in f:
            if line.startswith("#") or "|" not in line:
                continue
            ident, kind, url, *rest = [p.strip() for p in line.split("|")]
            flags, _, opened = " ".join(rest).partition("open=")
            held = bool(re.search(r"\bheld\b", flags)) or opened.endswith(" held")
            found.append({"id": ident, "kind": kind, "url": url, "held": held,
                          "open": re.sub(r"\s+held$", "", opened).strip() or None})
    return found


def chosen(args):
    only = set(args.only.split(",")) if args.only else None
    pages = [s for s in sites()
             if (only is None or s["id"] in only) and (not args.kind or s["kind"] == args.kind)
             and (s["held"] if args.held else only is not None or not s["held"])]
    unknown = (only or set()) - {s["id"] for s in sites()}
    if unknown:
        sys.exit("no such page: " + ", ".join(sorted(unknown)))
    if args.command == "check":
        truth = load(args.truth)
        if truth is None:
            sys.exit("check needs " + args.truth)
        pages = [dict(s, truth=truth[s["id"]]) for s in pages if s["id"] in truth]
    if args.shard:
        i, n = map(int, args.shard.split("/"))
        pages = pages[i - 1::n]
    if args.resume:
        pages = [s for s in pages
                 if not (load(os.path.join(args.out, args.command, s["id"] + ".json")) or {}).get("done")]
    return pages


# -- the session -----------------------------------------------------------

def build_paths(args):
    if args.build:
        at = os.path.abspath(args.build)
        return {name: os.path.join(at, name) for name in ("dist", "voultd", "voult-browser-host", "voult-app")}
    debug = os.path.join(ROOT, "target", "debug")
    return {"dist": os.path.join(ROOT, "apps", "extension", "dist-test"),
            **{name: os.path.join(debug, name) for name in ("voultd", "voult-browser-host", "voult-app")}}


@contextlib.contextmanager
def session(args, extension):
    """A private desktop with Chrome; with `extension`, also a daemon with an
    unlocked vault that this browser may use."""
    paths = build_paths(args)
    for name, path in paths.items() if extension else ():
        if not os.path.exists(path):
            sys.exit("not built: %s" % path)
    te.HOST, te.DAEMON, te.APP = paths["voult-browser-host"], paths["voultd"], paths["voult-app"]
    with Desktop() as d:
        world = None
        chrome = Chrome(d)
        try:
            if extension:
                tap = os.path.join(d.root, "tap")
                d.env.update(TAP_DIR=tap, VOULT_DAEMON=os.path.join(tap, "voultd"),
                             VOULT_APP=os.path.join(tap, "voult-app"), VOULT_TRAY="/nonexistent",
                             VOULT_DATA_DIR=os.path.join(d.root, "data"), VOULT_LOG_LEVEL="log",
                             VOULT_LAN="off", VOULT_ALLOW_CONTROLLED_BROWSER="1")
                # The test tap, pointed at the build under test.
                with open(te.TAP) as f:
                    source = f.read().replace("def main():", "HOST = %r\n\n\ndef main():" % te.HOST, 1)
                script = os.path.join(d.root, "native_tap.py")
                with open(script, "w") as f:
                    f.write(source)
                os.chmod(script, 0o700)
                world = te.World(d, 0)
                chrome.install_native_host("app.voult.host", script, te.EXTENSION)
                world.new_vault()
            chrome.launch()
            if extension:
                assert chrome.load_extension(paths["dist"]) == te.EXTENSION
            d.wait(lambda: d.windows(), 20)
            first = next(t for t in chrome.cdp("Target.getTargets")["targetInfos"] if t["type"] == "page")
            chrome.set_window_state(first["targetId"], "maximized")
            if extension:
                world.attach(chrome)
                world.approve()
            yield chrome, world
        finally:
            if world:
                # A daemon the host started is in a session of its own.
                with contextlib.suppress(Exception, AssertionError):
                    world.kill_hosts()
                world.stop_daemon()
                world.stop_windows()


# -- survey ----------------------------------------------------------------

def settled(tab, site, status):
    """The survey of a page. Some are still blank when the DOM first pauses, so
    one that should have a sign-in and shows none gets a little longer."""
    seen = collect(tab, "survey")
    for _ in range(4):
        if site["kind"] == "none" or status >= 400 or seen["inputs"] or seen["buttons"]:
            break
        time.sleep(1)
        quiet(tab, 800, 3000)
        seen = collect(tab, "survey")
    return seen

def count_in_frames(tab, chrome, frames):
    """How many text fields the frames of other origins hold, where one can ask."""
    ids, stack = {}, [tab.cdp("DOM.getDocument", {"depth": -1, "pierce": True})["root"]]
    while stack:
        node = stack.pop()
        if node["nodeName"] == "IFRAME" and node.get("frameId"):
            attrs = node.get("attributes", [])
            ids[dict(zip(attrs[::2], attrs[1::2])).get("src", "")] = node["frameId"]
        stack.extend(node.get("shadowRoots", ()))
        stack.extend(node.get("children", ()))
    for frame in frames:
        if not (frame["cross_origin"] and frame["visible"]):
            continue
        for src, ident in ids.items():
            if frame["src_origin"] in src and frame["src_path"] in src:
                with contextlib.suppress(CdpError):
                    inner = chrome.cdp("Target.attachToTarget", {"targetId": ident, "flatten": True})["sessionId"]
                    r = chrome.cdp("Runtime.evaluate", {
                        "expression": "document.querySelectorAll('input:not([type=hidden])').length",
                        "returnByValue": True}, inner, timeout=5)
                    frame["inputs"] = r["result"].get("value")
                    chrome.cdp("Target.detachFromTarget", {"sessionId": inner})
                break


def survey(args, site, tab, chrome, world, result, started):
    result.update(prepare(tab, chrome, site, started))
    if "error" in result:
        return
    seen = settled(tab, site, result["status_code"])
    count_in_frames(tab, chrome, seen["frames"])
    reason = blocked_reason(result["status_code"], seen)
    result.update(final_url=seen.pop("url"), blocked=bool(reason), reason=reason,
                  **{k: v for k, v in seen.items() if k != "body"})
    screenshot(tab, os.path.join(args.out, "survey", site["id"] + ".png"))


# -- running pages ---------------------------------------------------------

def line(command, result):
    if result.get("error"):
        state = result["error"]
    elif command == "survey":
        state = "blocked (%s)" % result["reason"] if result.get("blocked") else "ok"
        state += " inputs=%d buttons=%d" % (len(result.get("inputs", ())), len(result.get("buttons", ())))
    else:
        outcomes = [c["outcome"] for c in result.get("checks", ())]
        state = result.get("status", "ok") + "".join(
            " %s=%d" % (o, outcomes.count(o)) for o in ("pass", "fail", "missing"))
        if result.get("errors"):
            state += " errors=%d" % len(result["errors"])
    return "%-24s %-50s %.1fs" % (result["id"], state, result["seconds"])


def run(args, pages):
    """Works through the pages, loading the next few in background tabs."""
    command = args.command
    os.makedirs(os.path.join(args.out, command), exist_ok=True)
    todo = []
    for site in pages:
        gone = command == "check" and site["truth"].get("page", "ok") != "ok"
        if not gone:
            todo.append(site)
            continue
        result = {k: site[k] for k in ("id", "kind", "url", "held")}
        result.update(status=site["truth"]["page"], checks=[], seconds=0, done=True,
                      want={k: site["truth"].get(k) for k in ("page", "fields", "providers")})
        save(os.path.join(args.out, command, site["id"] + ".json"), result)
        print(line(command, result), flush=True)
    action = survey if command == "survey" else check
    signal.signal(signal.SIGALRM, on_alarm)
    failures = 0
    while todo and failures < 3:
        try:
            with session(args, command == "check") as (chrome, world):
                tabs = {}
                while todo:
                    for s in todo[:PRELOAD + 1]:
                        if s["id"] not in tabs:
                            tabs[s["id"]] = (chrome.cdp("Target.createTarget", {
                                "url": s["url"], "background": True})["targetId"], time.time())
                    site = todo[0]
                    target, loading = tabs.pop(site["id"])
                    path = os.path.join(args.out, command, site["id"] + ".json")
                    result = {k: site[k] for k in ("id", "kind", "url", "held")}
                    begun = time.time()
                    signal.alarm(PAGE_LIMIT)
                    try:
                        chrome.cdp("Target.activateTarget", {"targetId": target})
                        time.sleep(0.3)
                        tab = te.Tab(chrome, target)
                        if world:
                            world.tab = tab
                        action(args, site, tab, chrome, world, result, loading)
                    except Hang:
                        result["error"] = "over %ds" % PAGE_LIMIT
                    except Exception as e:  # one page must not end the run
                        result["error"] = ("%s: %s" % (type(e).__name__, e))[:300]
                        print(traceback.format_exc(limit=4), file=sys.stderr)
                    finally:
                        signal.alarm(0)
                    result.update(seconds=round(time.time() - begun, 1), done=True)
                    save(path, result)
                    print(line(command, result), flush=True)
                    todo.pop(0)
                    chrome.events.clear()
                    # Fails when Chrome is gone or stuck: a new session then.
                    chrome.cdp("Target.closeTarget", {"targetId": target})
                    if world and result.get("error"):
                        world.vault_state()
        except (CdpError, AssertionError, TimeoutError, OSError, EOFError) as e:
            failures += 1
            print("session lost, starting another: %s" % str(e)[:200], flush=True)
    if todo:
        sys.exit("gave up with %d pages left" % len(todo))


def main():
    parser = argparse.ArgumentParser(description="The extension on real sites.")
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("survey", "check"):
        p = sub.add_parser(name)
        p.add_argument("--only")
        p.add_argument("--kind")
        p.add_argument("--held", action="store_true")
        p.add_argument("--shard")
        p.add_argument("--jobs", type=int, default=3)
        p.add_argument("--out", default=os.path.join(ROOT, "target", "sites"))
        p.add_argument("--resume", action="store_true")
        p.add_argument("--build")
        if name == "check":
            p.add_argument("--truth")
    sub.add_parser("report").add_argument("runs", nargs="+", metavar="RUN")
    args = parser.parse_args()
    if args.command == "report":
        return report(args.runs)
    args.out = os.path.abspath(args.out)
    if args.command == "check":
        args.truth = os.path.abspath(args.truth or os.path.join(HERE, "truth.json"))
    pages = chosen(args)
    jobs = 1 if args.shard else max(1, min(args.jobs, len(pages)))
    print("%d pages, %d at a time" % (len(pages), jobs), flush=True)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    started = time.time()
    if jobs == 1:
        run(args, pages)
    else:
        # --resume is decided by the children too, so shards stay the same.
        rest = [a for a in sys.argv[1:] if a != "--resume"]
        children = []
        for i in range(jobs):
            argv = [sys.executable, "-B", os.path.abspath(__file__), *rest, "--shard", "%d/%d" % (i + 1, jobs)]
            children.append((argv, subprocess.Popen(argv + ["--resume"] * args.resume)))
        try:
            failed = 0
            for argv, child in children:
                # A crashed shard goes on where it stopped, once.
                if child.wait():
                    failed += subprocess.run(argv + ["--resume"]).returncode != 0
        finally:
            for _, child in children:
                if child.poll() is None:
                    child.terminate()
        if failed:
            sys.exit("%d shards failed" % failed)
    if not args.shard:
        print("done in %.0fs, results in %s" % (time.time() - started, args.out))


if __name__ == "__main__":
    main()
