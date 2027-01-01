"""What `real_sites.py check` does with one loaded page."""

import contextlib
import os
import re
import time

import test_extension as te
from chrome import CdpError
from inpage import (RECT, blocked_reason, call, centred, click_at, collect, prepare,
                    save, screenshot)

MAX_FIELDS = 12
USER = "sam@example.com"
PROVIDERS = ("google", "github", "apple", "microsoft", "facebook", "x", "linkedin", "gitlab", "bitbucket",
             "discord", "slack", "amazon")
SECRET = te.SECRET
LABELS = {"google": "Google", "github": "GitHub", "apple": "Apple", "microsoft": "Microsoft",
          "facebook": "Facebook", "x": "X", "linkedin": "LinkedIn", "gitlab": "GitLab",
          "bitbucket": "Bitbucket", "discord": "Discord", "slack": "Slack", "amazon": "Amazon",
          "custom": "SSO"}

# Keeps the click check from reaching the site. The extension listens on the
# document, which is passed before the documentElement in the capture phase.
SWALLOW = """(() => {
  const stop = (e) => { e.preventDefault(); e.stopImmediatePropagation(); };
  for (const type of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'touchstart', 'touchend'])
    addEventListener(type, stop, true);
  for (const type of ['click', 'auxclick', 'submit']) document.documentElement.addEventListener(type, stop, true);
  window.open = () => null;
})()"""



def ours(tab):
    """The nodes of our injected UI; sites have closed shadow roots too."""
    nodes, stack = [], [tab.cdp("DOM.getDocument", {"depth": -1, "pierce": True})["root"]]
    while stack:
        node = stack.pop()
        for root in node.get("shadowRoots", ()):
            if root.get("shadowRootType") == "closed":
                inner = list(te.walk(root, True))
                if any({"surface", "ring"} & set(classes(n)) for n in inner):
                    nodes += inner
            stack.append(root)
        stack.extend(node.get("children", ()))
    return nodes


def classes(node):
    attrs = node.get("attributes", [])
    return dict(zip(attrs[::2], attrs[1::2])).get("class", "").split()


def surface(nodes):
    return next((n for n in nodes if "surface" in classes(n)), None)


def ui_text(nodes):
    return " ".join(" ".join(te.text_of(n) for n in nodes if "surface" in classes(n)).split())


def box(tab, node):
    """Border box of a node in the viewport, or None if it is not rendered."""
    try:
        q = tab.cdp("DOM.getBoxModel", {"backendNodeId": node["backendNodeId"]})["model"]["border"]
    except CdpError:
        return None
    return {"x": min(q[::2]), "y": min(q[1::2]), "w": max(q[::2]) - min(q[::2]), "h": max(q[1::2]) - min(q[1::2])}


def placed(tab, field):
    """Why the list is in the wrong place, "" if right, None if not shown."""
    node = surface(ours(tab))
    s = node and box(tab, node)
    if not s:
        return None
    f = call(tab, field, RECT)
    why = []
    gap = s["y"] - (f["y"] + f["h"])
    above = f["y"] - (s["y"] + s["h"])
    if not (0 <= gap <= 12 or (f["y"] + f["h"] + 12 + s["h"] > f["vh"] and 0 <= above <= 12)):
        why.append("gap %d" % round(gap))
    right, fright = s["x"] + s["w"], f["x"] + f["w"]
    # The left edge is the field's, or that of the box drawn around it.
    if not (-24 <= s["x"] - f["x"] <= 4 or abs(right - fright) <= 4 or s["x"] <= 8 or right >= f["vw"] - 8):
        why.append("not aligned %d" % round(s["x"] - f["x"]))
    if s["x"] < 0 or s["y"] < 0 or right > f["vw"] or s["y"] + s["h"] > f["vh"]:
        why.append("outside window")
    if not tab.js("(() => { const e = document.elementFromPoint(%f, %f); return !!e && e.popover === 'manual' })()"
                  % (s["x"] + s["w"] / 2, s["y"] + s["h"] / 2)):
        why.append("covered")
    return ", ".join(why)


def escape(tab):
    """Closes our list if it is open: many sites close their own dialog on Escape."""
    if surface(ours(tab)):
        tab.key("Escape", 27)
        time.sleep(0.15)


class Page:
    """The checks of one loaded page."""

    def __init__(self, args, site, tab, world, result, path):
        self.args, self.site, self.tab, self.world = args, site, tab, world
        self.result, self.path = result, path
        self.truth = site["truth"]
        self.shots = 0

    def note(self, req, key, want, got, outcome, **extra):
        if isinstance(outcome, bool):
            outcome = "pass" if outcome else "fail"
        self.result["checks"].append({"req": req, "key": key, "want": want, "got": got,
                                      "outcome": outcome, **extra})
        save(self.path, self.result)

    def field(self, key):
        return collect(self.tab, "input", key, value=False)

    def open_field(self, key):
        """Clicks the field as the user would; its object id, or None."""
        obj = self.field(key)
        if not obj:
            return None
        self.tab.js("document.activeElement?.blur()")
        escape(self.tab)
        obj = self.field(key)
        if obj:
            click_at(self.tab, centred(self.tab, obj))
        return obj

    def fields(self):
        for key, want in list(self.truth.get("fields", {}).items())[:MAX_FIELDS]:
            obj = self.field(key)
            if not obj:
                self.note("fields", key, want, "no such field", "missing")
                continue
            self.tab.js("document.activeElement?.blur()")
            escape(self.tab)
            rect = centred(self.tab, obj)
            click_at(self.tab, rect)
            clicked, got, ms = time.time(), "nothing", None
            limit = 1.2 if want == "nothing" else 2
            while time.time() - clicked < limit:
                text = ui_text(ours(self.tab))
                if text and ms is None:
                    ms = round((time.time() - clicked) * 1000)
                if USER in text or "Generate a password" in text:
                    got = "logins" if USER in text else "generate"
                    break
                time.sleep(0.03)
            self.note("fields", key, want, got, got == want, ms=ms)
            if surface(ours(self.tab)):
                self.place(key, obj)
                escape(self.tab)

    def place(self, key, obj):
        time.sleep(0.2)
        why = placed(self.tab, obj)
        if why is None:
            return
        self.shots += 1
        screenshot(self.tab, os.path.join(self.args.out, "check", "%s-%d.png" % (self.site["id"], self.shots)))
        self.note("place", key, "by the field", why or "by the field", not why)
        room = self.tab.js("[scrollY, document.documentElement.scrollHeight - innerHeight, innerHeight]")
        if room[1] < 80:
            return
        self.tab.cdp("Input.dispatchMouseEvent", {"type": "mouseWheel", "x": 5, "y": room[2] / 2, "deltaX": 0,
                                                  "deltaY": 80 if room[0] + 80 <= room[1] else -80})
        time.sleep(0.3)
        why = placed(self.tab, obj)
        if why is not None:
            self.note("place", key + " (scrolled)", "by the field", why or "by the field", not why)

    def press(self, *texts):
        """Presses the first of our buttons naming one of `texts`."""
        for text in texts:
            end = time.time() + 1.5
            while time.time() < end:
                for n in ours(self.tab):
                    if n["nodeName"] == "BUTTON" and text in te.text_of(n) and box(self.tab, n):
                        time.sleep(0.45)  # a button counts only once it has been visible
                        click_at(self.tab, box(self.tab, n))
                        return True
                time.sleep(0.05)
            if not surface(ours(self.tab)):
                return False
        return False

    def fill(self):
        wanted = [k for k, v in self.truth.get("fields", {}).items() if v == "logins"]
        shown = [c["key"] for c in self.result["checks"]
                 if c["req"] == "fields" and c["want"] == "logins" and c["got"] == "logins"]
        if self.site["kind"] not in ("login", "step") or not wanted:
            return
        if not shown:
            self.note("fill", wanted[0], "filled", "no list", False)
            return
        before, url = collect(self.tab, "values"), self.tab.js("location.href")
        if not self.open_field(shown[0]) or not self.press(USER):
            self.note("fill", shown[0], "filled", "no row", False)
            return
        with contextlib.suppress(AssertionError):
            te.wait(lambda: set(collect(self.tab, "values").values()) & {USER, SECRET}, 2)
        time.sleep(0.3)
        after = collect(self.tab, "values")
        passwords = [k for k in wanted if k.split("|")[1:2] == ["password"] or self.is_password(k)]
        names = [k for k in wanted if k not in passwords]
        why = []
        if names and not any(after.get(k) == USER for k in names):
            why.append("no user name")
        if passwords and not any(after.get(k) == SECRET for k in passwords):
            why.append("no password")
        if self.tab.js("location.href") != url:
            why.append("address changed")
        stray = [k for k, v in after.items() if k not in wanted and v != before.get(k, "") and v
                 and k not in collect(self.tab, "undrawn")]
        if stray:
            why.append("also wrote " + ", ".join(stray[:3]))
        self.note("fill", shown[0], "filled", "; ".join(why) or "filled", not why)
        collect(self.tab, "clear", [USER, SECRET])

    def is_password(self, key):
        obj = self.field(key)
        return bool(obj) and call(self.tab, obj, "function () { return this.type === 'password' }")

    def generate(self):
        keys = [k for k, v in self.truth.get("fields", {}).items() if v == "generate"]
        if not keys:
            return
        shown = [c["key"] for c in self.result["checks"]
                 if c["req"] == "fields" and c["want"] == "generate" and c["got"] == "generate"]
        if not shown or not self.open_field(shown[0]) or not self.press("Generate a password"):
            self.note("generate", keys[0], "generated", "not offered", False)
            return
        pressed = time.time()
        value = ""
        with contextlib.suppress(AssertionError):
            value = te.wait(lambda: collect(self.tab, "values").get(shown[0]), 3)
        ms = round((time.time() - pressed) * 1000)
        if not value:
            self.note("generate", shown[0], "generated", "nothing written", False)
            return
        time.sleep(0.3)
        values = collect(self.tab, "values")
        why = []
        if any(values.get(k, value) != value for k in keys) or any(k not in values for k in keys):
            why.append("fields differ")
        obj = self.field(shown[0])
        state = call(self.tab, obj, "function () { return [this.validity.valid, this.maxLength] }")
        if not state[0]:
            why.append("invalid for the page")
        if 0 <= state[1] < len(value):
            why.append("longer than maxlength")
        rules = self.truth.get("rules", {})
        symbols = [c for c in value if not (c.isascii() and c.isalnum())]
        for name, broken in (
                ("min", len(value) < (rules.get("min") or 0)),
                ("max", bool(rules.get("max")) and len(value) > rules["max"]),
                ("lower", rules.get("lower") and not re.search("[a-z]", value)),
                ("upper", rules.get("upper") and not re.search("[A-Z]", value)),
                ("digit", rules.get("digit") and not re.search("[0-9]", value)),
                ("symbol", rules.get("symbol") and not symbols),
                ("no_symbols", rules.get("no_symbols") and symbols),
                ("symbols_allowed", rules.get("symbols_allowed") is not None
                 and set(symbols) - set(rules.get("symbols_allowed") or ""))):
            if broken:
                why.append("rule " + name)
        # Only what kind of password it was: never the password itself.
        shape = {"length": len(value), "classes": "".join(
            c for c, re_ in (("a", "[a-z]"), ("A", "[A-Z]"), ("0", "[0-9]"), ("!", "[^a-zA-Z0-9]"))
            if re.search(re_, value))}
        self.note("generate", shown[0], "generated", "; ".join(why) or "generated", not why, ms=ms, **shape)
        collect(self.tab, "clear", [value, USER])

    def offers(self):
        """The page shows by itself, in the corner, the saved providers it has a
        button for. One row is pressed; the others' borders are asked for as the
        toolbar popup does."""
        escape(self.tab)
        self.tab.js("document.activeElement?.blur(); scrollTo(0, 0)")
        key = next(iter(self.truth.get("providers", {}).values()), None)
        button = key and collect(self.tab, "button", key, value=False)
        if button and centred(self.tab, button) and not call(self.tab, button, """function () {
                const r = this.getBoundingClientRect();
                const at = this.getRootNode().elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
                return !at || this.contains(at) || at.contains(this); }"""):
            # Under a dialog that our clicks on the fields opened. Not otherwise:
            # what is at the edge of a page may be an advertisement.
            self.tab.mouse(5, self.tab.js("innerHeight") / 2)
        self.tab.js("scrollTo(0, 0)")
        saved = []
        # "SSO" names nobody, so only where the page is known to have it.
        for provider in PROVIDERS + tuple(set(self.truth.get("providers", {})) - set(PROVIDERS)):
            account = [{"provider": provider, "account": "%s@sso.example" % provider}]
            with contextlib.suppress(AssertionError):
                self.world.save(url=self.result["final_url"], title="Site " + provider, sso=account)
                saved.append(provider)
        # What the worker does after an unlock. To load the page again would
        # check the same and cost the site a second visit.
        self.world.worker("chrome.tabs.query({active: true, lastFocusedWindow: true}).then(([t]) => "
                          "chrome.tabs.sendMessage(t.id, {do: 'card'}))")
        providers = list(self.truth.get("providers", {}))
        with contextlib.suppress(AssertionError):
            te.wait(lambda: "@sso.example" in ui_text(ours(self.tab)), 4 if providers else 2)
        text = ui_text(ours(self.tab))
        listed = [p for p in providers if "%s@sso.example" % p in text]
        extra = [p for p in saved if p not in providers and "%s@sso.example" % p in text]
        expected, got = sorted(providers + self.truth.get("also", [])), sorted(listed + extra)
        self.note("offer", "corner", ",".join(expected) or "nothing", ",".join(got) or "nothing", got == expected)
        if text:
            corner = box(self.tab, surface(ours(self.tab)))
            wide = self.tab.js("document.documentElement.clientWidth")
            right = wide - corner["x"] - corner["w"]
            self.note("offer", "place", "top right", "top %d, right %d" % (corner["y"], right),
                      abs(corner["y"] - 16) < 2 and 0 <= right <= 32)
            self.shots += 1
            screenshot(self.tab, os.path.join(self.args.out, "check", "%s-%d.png" % (self.site["id"], self.shots)))
        pressed = False
        for provider in listed + [p for p in providers if p not in listed]:
            key = self.truth["providers"][provider]
            if provider not in listed:
                self.note("oauth", provider, "row and ring", "no row", False)
                continue
            if not pressed:
                pressed = self.press("%s@sso.example" % provider)
            else:
                escape(self.tab)
                self.world.worker("chrome.tabs.query({active: true, lastFocusedWindow: true}).then(([t]) => "
                                  "chrome.tabs.sendMessage(t.id, {do: 'highlight', provider: '%s'}))" % provider)
            time.sleep(0.7)  # smooth scrolling to the button
            ring = next((box(self.tab, n) for n in ours(self.tab) if "ring" in classes(n)), None)
            obj = collect(self.tab, "button", key, value=False)
            if not obj:
                self.note("oauth", provider, "row and ring", "button gone", "missing")
                continue
            b = call(self.tab, obj, RECT)
            state = call(self.tab, obj, """function () {
                let a = document.activeElement;
                while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;
                const r = this.getBoundingClientRect();
                return { focused: a === this || this.contains(a) || this.getRootNode().activeElement === this,
                         in_view: r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth };
            }""")
            why = "no ring"
            if ring:
                edges = (b["x"] - ring["x"], b["y"] - ring["y"],
                         ring["x"] + ring["w"] - b["x"] - b["w"], ring["y"] + ring["h"] - b["y"] - b["h"])
                why = "" if all(-2 <= e <= 14 for e in edges) else "ring off by %s" % [round(e) for e in edges]
            self.note("oauth", provider, "row and ring", why or "row and ring", not why, **state)

    def clicks(self, chrome):
        providers = self.truth.get("providers", {})
        if not providers:
            return
        escape(self.tab)
        chrome.events.clear()
        self.tab.cdp("Runtime.disable")
        self.tab.cdp("Runtime.enable")
        context = next((p["context"]["id"] for m, p, s in chrome.events
                        if m == "Runtime.executionContextCreated" and s == self.tab.session
                        and p["context"]["auxData"].get("type") == "isolated"
                        and p["context"]["origin"].endswith(te.EXTENSION)), None)

        def inside(expression):
            r = self.tab.cdp("Runtime.evaluate",
                             {"expression": expression, "contextId": context, "returnByValue": True})
            return r["result"].get("value")
        if context is None:
            for provider in providers:
                self.note("click", provider, "noticed", "content script not there", False)
            return
        # Which message and provider only, never what else is in it.
        inside("""globalThis.__sent = [];
            const send = chrome.runtime.sendMessage.bind(chrome.runtime);
            chrome.runtime.sendMessage = (m, ...rest) => {
              __sent.push({ page: m?.page, provider: m?.provider }); return send(m, ...rest); }; 1""")
        self.tab.js(SWALLOW)
        for provider, key in providers.items():
            obj = collect(self.tab, "button", key, value=False)
            if not obj:
                self.note("click", provider, "noticed", "button gone", "missing")
                continue
            pages = {t["targetId"] for t in chrome.cdp("Target.getTargets")["targetInfos"] if t["type"] == "page"}
            rect = centred(self.tab, obj)
            inside("__sent.length = 0")
            click_at(self.tab, rect)
            time.sleep(0.6)
            for t in chrome.cdp("Target.getTargets")["targetInfos"]:
                if t["type"] == "page" and t["targetId"] not in pages:
                    chrome.cdp("Target.closeTarget", {"targetId": t["targetId"]})
                    chrome.cdp("Target.activateTarget", {"targetId": self.tab.target})
            sent = [m.get("provider") for m in inside("__sent") or [] if m.get("page") == "sso_click"]
            self.note("click", provider, "noticed", ",".join(sent) or "nothing", sent == [provider])
            for other in set(sent) - set(providers):
                self.note("false_offer", other, "none", other, False)


def check(args, site, tab, chrome, world, result, started):
    path = os.path.join(args.out, "check", site["id"] + ".json")
    truth = site["truth"]
    result.update(checks=[], want={k: truth.get(k) for k in ("page", "fields", "providers")})
    info = prepare(tab, chrome, site, started)
    result.update(info)
    if "error" in info:
        result["status"] = "error"
        return
    # A field that is expected may come after the DOM first pauses.
    expected = list(truth.get("fields", {}))
    with contextlib.suppress(AssertionError):
        te.wait(lambda: not expected or collect(tab, "input", collect(tab, "alike", expected[0]), value=False), 5)
    truth = dict(truth, fields={collect(tab, "alike", k): v for k, v in truth.get("fields", {}).items()},
                 providers={p: k if k.startswith("iframe ") else collect(tab, "alike", k)
                            for p, k in truth.get("providers", {}).items()})
    site = dict(site, truth=truth)
    seen = collect(tab, "survey")
    result["final_url"] = seen["url"]
    reason = blocked_reason(info["status_code"], seen)
    if reason:
        result.update(status="blocked", reason=reason)
        return
    url = seen["url"]
    world.seed({"username": USER, "password": SECRET, "url": url, "title": "Site"})
    time.sleep(0.2)
    page = Page(args, site, tab, world, result, path)
    for step in (page.fields, page.fill, page.generate, page.offers, lambda: page.clicks(chrome)):
        before = len(result["checks"])
        try:
            try:
                step()
            except CdpError as e:
                if "Cannot find context" not in str(e):
                    raise
                # The page loaded itself again meanwhile.
                del result["checks"][before:]
                time.sleep(3)
                step()
        except (CdpError, AssertionError, KeyError, TypeError) as e:
            result.setdefault("errors", []).append("%s: %s" % (getattr(step, "__name__", "clicks"), str(e)[:200]))
    # Some sites put up their bot check only once the page is in use.
    reason = blocked_reason(200, collect(tab, "survey"))
    if reason:
        result.update(status="blocked", reason=reason + ", later", checks=[])
