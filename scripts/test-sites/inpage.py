"""Looking into a loaded page over CDP, for `real_sites.py`."""

import base64
import contextlib
import json
import os
import re
import time

import test_extension as te
from chrome import CdpError

# The comments of the file are stripped: a function declaration has to start it.
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "collect.js")) as f:
    COLLECT = re.sub(r"\A(//.*\n)+", "", f.read()).strip()

# Resolves once the DOM has stopped growing.
QUIET = """new Promise((done) => {
  let t; const end = () => { o.disconnect(); done(true); };
  const o = new MutationObserver(() => { clearTimeout(t); t = setTimeout(end, %d); });
  o.observe(document.documentElement, { childList: true, subtree: true });
  t = setTimeout(end, %d); setTimeout(end, %d);
})"""


def save(path, data):
    with open(path + ".new", "w") as f:
        json.dump(data, f, indent=1, sort_keys=True)
    os.replace(path + ".new", path)


def load(path):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def closed_roots(tab):
    """Object ids of the page's closed shadow roots, ours excluded later."""
    found, stack = [], [tab.cdp("DOM.getDocument", {"depth": -1, "pierce": True})["root"]]
    while stack:
        node = stack.pop()
        for root in node.get("shadowRoots", ()):
            if root.get("shadowRootType") == "closed":
                found.append(root["backendNodeId"])
            stack.append(root)
        stack.extend(node.get("children", ()))
    ids = []
    for backend in found[:200]:
        with contextlib.suppress(CdpError):
            ids.append(tab.cdp("DOM.resolveNode", {"backendNodeId": backend})["object"]["objectId"])
    return ids


def collect(tab, mode, arg=None, value=True, roots=None):
    """Runs COLLECT. With value=False the answer is an element's object id."""
    document = tab.cdp("Runtime.evaluate", {"expression": "document"})["result"]["objectId"]
    r = tab.cdp("Runtime.callFunctionOn", {
        "objectId": document, "functionDeclaration": COLLECT, "returnByValue": value,
        "arguments": [{"value": mode}, {"value": arg}]
        + [{"objectId": i} for i in (closed_roots(tab) if roots is None else roots)]})
    if "exceptionDetails" in r:
        raise CdpError("collect %s: %s" % (mode, r["exceptionDetails"].get("exception", {}).get("description", "")[:300]))
    return r["result"].get("value") if value else r["result"].get("objectId")


def call(tab, obj, function):
    r = tab.cdp("Runtime.callFunctionOn",
                {"objectId": obj, "functionDeclaration": function, "returnByValue": True})
    return r["result"].get("value")


RECT = ("function () { const r = this.getBoundingClientRect(); return {x: r.x, y: r.y, w: r.width,"
        " h: r.height, vw: innerWidth, vh: innerHeight} }")


def centred(tab, obj):
    call(tab, obj, "function () { this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'}) }")
    time.sleep(0.4)
    return call(tab, obj, RECT)


def click_at(tab, rect):
    tab.mouse(rect["x"] + rect["w"] / 2, rect["y"] + rect["h"] / 2)


def quiet(tab, still=1500, most=10000):
    with contextlib.suppress(CdpError):
        tab.js(QUIET % (still, still, most))


def dismiss_banner(tab, chrome):
    obj = collect(tab, "banner", value=False)
    if obj:
        text = call(tab, obj, "function () { const t = this.innerText || this.value; this.click(); return t }")
        return (text or "").strip()[:60]
    # Consent managers that live in a frame of another origin.
    frames = [t for t in chrome.cdp("Target.getTargets")["targetInfos"]
              if t["type"] == "iframe" and re.search(r"consent|privacy|cmp|sp-prod|cookie", t["url"])]
    for frame in frames[:4]:
        with contextlib.suppress(CdpError):
            inner = chrome.cdp("Target.attachToTarget", {"targetId": frame["targetId"], "flatten": True})["sessionId"]
            r = chrome.cdp("Runtime.evaluate", {"expression": "(%s).call(document, 'banner', null)?.click() ?? 0"
                                                % COLLECT.strip(), "returnByValue": True}, inner, timeout=5)
            chrome.cdp("Target.detachFromTarget", {"sessionId": inner})
            if r["result"].get("type") == "undefined":
                return "(in a frame)"
    return None


def prepare(tab, chrome, site, started):
    """Waits for the page, clears its cookie banner and applies open=."""
    info = {}

    def loaded():
        state = tab.js("location.href != 'about:blank' && document.readyState")
        return state == "complete" or (state == "interactive" and time.time() - started > 15)
    try:
        te.wait(loaded, max(1, 30 - (time.time() - started)), "load")
    except AssertionError:
        info["slow"] = True
    quiet(tab)
    url = tab.js("location.href")
    if url.startswith(("chrome-error:", "about:")):
        info["error"] = "did not load"
        return info
    info["status_code"] = tab.js("performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0")
    info["cookie"] = dismiss_banner(tab, chrome)
    if info["cookie"]:
        quiet(tab, 800, 4000)
    if site["open"]:
        obj = collect(tab, "open", site["open"], value=False)
        info["opened"] = bool(obj)
        if obj:
            click_at(tab, centred(tab, obj))
            quiet(tab)
    return info


def blocked_reason(status, seen):
    """Why this is not the page asked for, or None."""
    if status in (403, 429, 503):
        return "status %d" % status
    words = seen["title"] + " " + (seen["body"] if len(seen["body"]) < 1500 else "")
    found = re.search(r"just a moment|verify(ing)? (that )?you('re| are) (a )?human|unusual traffic|"
                      r"are you a robot|access denied|you have been blocked|checking your browser|"
                      r"confirm (that )?you('re| are) (a )?human|prove your humanity|"
                      r"performing security verification|press (&|and) hold", words, re.I)
    if found and not any(i["type"] == "password" for i in seen["inputs"]):
        return found.group(0).lower()
    captcha = re.compile(r"recaptcha|hcaptcha|challenges\.cloudflare|arkoselabs|funcaptcha|captcha-delivery|datadome")
    if not seen["inputs"] and not seen["buttons"] and len(seen["body"]) < 400 and any(
            captcha.search((f["src_origin"] or "") + (f["src_path"] or "")) for f in seen["frames"] if f["visible"]):
        return "captcha only"
    return None


def screenshot(tab, path):
    data = tab.cdp("Page.captureScreenshot")["data"]
    with open(path, "wb") as f:
        f.write(base64.b64decode(data))
