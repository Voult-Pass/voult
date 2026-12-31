#!/usr/bin/env python3
"""An agent signs in to a book shop through Voult, with nothing faked but the
shop: the `voult` command, the real daemon, the extension in real Chrome, and
for one test the real window of the app.

    cargo build -p voult-browser-host -p voultd -p voult-app -p voult-agent
    (cd apps/extension && npm run build && npm run build:test)
    python3 -B scripts/test-desktop/test_agents.py              # all
    python3 -B scripts/test-desktop/test_agents.py library spa  # some

The agent's own browser tab is one of the same Chrome, steered over CDP. That
makes every tab a controlled one and Chrome a controlled browser, so most tests
use the extension's test build and `VOULT_ALLOW_CONTROLLED_BROWSER`; the last
three check that without them Voult refuses.
"""

import json
import os
import re
import ssl
import subprocess
import sys
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs

sys.dont_write_bytecode = True

import test_extension as te  # noqa: E402
from chrome import Chrome  # noqa: E402
from desktop import Desktop  # noqa: E402
from test_extension import Tab, wait  # noqa: E402

VOULT = os.path.join(te.ROOT, "target", "debug", "voult")
REAL_DIST = os.path.join(te.ROOT, "apps", "extension", "dist")
SHOP = "books.example"  # .localhost would be refused
USER, SECRET = "reader-Zq7@example.com", "B00k-worm-pw!"
BOOKS = ["Dune", "Emma", "Ulysses"]

SIGNED_IN = "Signed in. Reload your page."
NOT = "Not signed in. Ask the user what to do; do not try again by yourself."
NO_FORM = "There is no sign-in form at that address. You may be signed in already."
CONTROLLED = "This browser is controlled as a whole. Connect through a browser extension instead."
PERSON = "The user has to finish in the Voult window in Chrome."
OFF_TAB = "Voult is off here"

NAME = '<input name="user" autocomplete="username" placeholder="Email">'
PASS = '<input name="pass" type="password" autocomplete="current-password" placeholder="Password">'
FORM = '<h1>Sign in</h1><form method="post" action="%s">%s<button>%s</button></form>'
# Name, then password in its place, then a request by script: no page is loaded.
SPA = """<h1>Sign in</h1><div id="app"><input id="n" autocomplete="username" placeholder="Email">
<button id="b">Next</button></div><script>
let name = '';
document.querySelector('#b').onclick = () => {
  name = document.querySelector('#n').value;
  document.querySelector('#app').innerHTML = '<input id="p" type="password" placeholder="Password"><button id="c">Sign in</button>';
  document.querySelector('#c').onclick = async () => {
    const body = new URLSearchParams({user: name, pass: document.querySelector('#p').value});
    const r = await fetch('/session', {method: 'POST', body});
    if (r.ok) document.querySelector('#app').innerHTML = '';
    if (r.ok) document.querySelector('h1').textContent = 'Welcome back';
  };
};
</script>"""


class Shop(BaseHTTPRequestHandler):
    """Hands a cookie to whoever gives the right password."""

    logins = []  # (user, password) of every attempt

    def send(self, body, status=200, **headers):
        data = ("<!doctype html><meta charset=utf-8><title>Books</title>" + body).encode()
        self.send_response(status)
        self.send_header("content-type", "text/html")
        self.send_header("content-length", str(len(data)))
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        path = self.path.partition("?")[0]
        known = "sid=reader" in (self.headers["cookie"] or "")
        if path == "/library":
            if known:
                return self.send("<h1>Your library</h1><ul>%s</ul>" % "".join("<li>%s</li>" % b for b in BOOKS))
            return self.send("", 303, location="/login")
        pages = {"/login": FORM % ("/session", NAME + PASS, "Sign in"),
                 "/step": FORM % ("/step2", NAME, "Next"),
                 "/code-login": FORM % ("/code", NAME + PASS, "Sign in"),
                 "/spa": SPA}
        self.send(pages.get(path, "<p>Nothing to see.</p>"))

    def do_POST(self):
        fields = parse_qs(self.rfile.read(int(self.headers["content-length"] or 0)).decode())
        one = lambda name: fields.get(name, [""])[0]
        right = one("user") == USER and one("pass") == SECRET
        cookie = {"set_cookie": "sid=reader; Path=/; Secure"}
        if self.path == "/step2":
            return self.send(FORM % ("/session", '<input type="hidden" name="user" value="%s">' % one("user") + PASS, "Sign in"))
        if self.path == "/number":
            ok = one("code") == "123456"
            return self.send("", 303, location="/library", **cookie) if ok else self.send("No", 403)
        self.logins.append((one("user"), one("pass")))
        if self.path == "/code":
            assert right
            return self.send('<h1>Enter the code</h1><p>We sent you a code.</p><form method="post" action="/number">'
                             '<input name="code" autocomplete="one-time-code"><button>Continue</button></form>')
        if right:
            return self.send("", 303, location="/library", **cookie)
        self.send("<p>Wrong password.</p>" + FORM % ("/session", NAME + PASS, "Sign in"))

    def log_message(self, *_):
        pass


class World(te.World):
    said = []  # everything the agent was told

    def url(self, path, host=SHOP):
        return super().url(path, host)

    def agent(self, *args, limit=50_000):
        env = {**self.d.env, "VOULT_AGENT_LIMIT_MS": str(limit)}
        return subprocess.Popen([VOULT, *args], env=env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    def heard(self, process):
        text = process.communicate(timeout=70)[0].strip()
        self.said.append(text)
        return process.returncode, text

    def login_agent(self, path, host=SHOP):
        return self.agent("login", self.url(path, host), "--reason", "list your books")

    def question(self, logins=True):
        def there():
            asked = self.ask("status")["sign_in"]
            return asked if asked and (not logins or asked["logins"] is not None) else None
        return wait(there, 15, "the question")

    def answer(self, item=None):
        self.ask("answer_sign_in", id=self.question()["id"], item=item, browser=None)

    def allow(self):
        [login] = self.question()["logins"]
        self.answer(login["item"])

    def popups(self):
        return [t for t in self.chrome.cdp("Target.getTargets")["targetInfos"]
                if t["type"] == "page" and t["targetId"] != self.tab.target]

    def ready(self, **settings):
        """Agents allowed, one login for the shop, nobody signed in."""
        now = self.ask("settings")
        self.ask("set_settings", settings={**now, "agents": True, **settings})
        self.save(USER, SECRET, self.url("/login"), "Book shop")
        self.chrome.cdp("Storage.clearCookies")
        Shop.logins.clear()

    def books(self):
        """What the agent finds in its own tab."""
        self.tab.go(self.url("/library"))
        return self.tab.js("[...document.querySelectorAll('li')].map(l => l.textContent)")


def eq(got, wanted):
    assert got == wanted, "%r, not %r" % (got, wanted)


def test_library(w):
    """The whole point: one password, one Allow, and the list is there."""
    w.ready()
    assert w.books() == []
    w.set_state("locked")
    asked = w.login_agent("/login")
    # Without the vault nobody knows whether there is a login.
    assert w.question(logins=False)["logins"] is None
    w.set_state("unlocked")
    question = w.question()
    assert question["site"] == w.origin(SHOP), question
    assert question["reason"] == "list your books", question
    assert question["program"] and len(question["browsers"]) == 1, question
    w.allow()
    eq(w.heard(asked), (0, SIGNED_IN))
    assert w.books() == BOOKS
    assert Shop.logins == [(USER, SECRET)]
    wait(lambda: not w.popups(), what="Voult's window closed")
    [entry] = w.ask("agent_log")
    assert entry["result"] == "signed_in" and entry["site"] == w.origin(SHOP), entry


def test_window(w):
    """The same with the app's real window and a real mouse."""
    w.ready()
    import test_app
    # GPUI builds the accessibility tree only when the session asks for it.
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                    "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"],
                   env=w.d.env, check=True, stdout=subprocess.DEVNULL)
    w.stop_windows()  # the stand-in that asked for the browser
    w.real_app()
    asked = w.login_agent("/login")
    w.question()
    w.d.wait_window("^Voult request$", 20, focused=True)
    test_app.wait_node(w.d, "Allow", "button", timeout=20)
    time.sleep(1.5)
    w.d.screenshot(os.path.join(te.OUT, "agent-question.png"))
    w.d.key("Return")  # Allow is not what a key does
    time.sleep(0.5)
    assert w.ask("status")["sign_in"], "answered by a key"
    test_app.click(w.d, "Allow", "button", window="Voult request")
    eq(w.heard(asked), (0, SIGNED_IN))
    assert w.books() == BOOKS


def test_forms(w):
    """Name and password on two pages, and in one page that never loads anew."""
    for path in ("/step", "/spa"):
        w.ready() if path == "/step" else w.chrome.cdp("Storage.clearCookies")
        Shop.logins.clear()
        asked = w.login_agent(path)
        w.allow()
        eq(w.heard(asked), (0, SIGNED_IN))
        assert w.books() == BOOKS, path
        assert Shop.logins == [(USER, SECRET)], path


def test_code(w):
    """A code is the user's to type, in Voult's window."""
    w.ready()
    asked = w.login_agent("/code-login")
    w.allow()
    wait(lambda: w.heard(w.agent("status"))[1].endswith(PERSON), 20, "the user is asked for")
    [popup] = w.popups()
    window = Tab(w.chrome, popup["targetId"])
    window.type("[name=code]", "123456")
    window.click("button")
    # The agent was told at once, so that it can tell the user, and waits on.
    eq(w.heard(asked), (3, PERSON))
    eq(w.heard(w.agent("status", "--wait")), (0, "Voult is unlocked.\nLatest sign-in: " + SIGNED_IN))
    assert w.books() == BOOKS


def test_refused(w):
    """Every no is the same to the agent, whatever the reason."""
    w.ready()
    heard = []
    # Nothing saved for that shop: the user can only say no.
    asked = w.login_agent("/login", "other.example")
    assert w.question()["logins"] == []
    w.answer()
    heard.append(w.heard(asked))
    # A no.
    asked = w.login_agent("/login")
    w.answer()
    heard.append(w.heard(asked))
    # Once more, at once: no window.
    windows = len(w.windows())
    heard.append(w.heard(w.login_agent("/login")))
    assert len(w.windows()) == windows
    # The site refuses the password.
    w.new_daemon()
    [row] = w.ask("list")["items"]
    w.ask("save", item=row["id"], fields={"password": {"text": "an-old-one"}})
    asked = w.login_agent("/login")
    w.allow()
    heard.append(w.heard(asked))
    assert Shop.logins == [(USER, "an-old-one")], "tried once"
    # The user closes Voult's window.
    asked = w.login_agent("/code-login?slow")
    w.question()
    w.ask("save", item=row["id"], fields={"password": {"text": SECRET}})
    w.allow()
    wait(w.popups, what="Voult's window")
    w.chrome.cdp("Target.closeTarget", {"targetId": w.popups()[0]["targetId"]})
    heard.append(w.heard(asked))
    assert heard == [(1, NOT)] * 5, heard
    assert w.books() == []


def test_two_accounts(w):
    w.ready()
    w.save("second@example.com", "wrong", w.url("/login"), "Book shop, work")
    w.save("", "x", w.url("/login", "sub." + SHOP), "Related")
    asked = w.login_agent("/login")
    logins = w.question()["logins"]
    assert sorted(l["username"] for l in logins) == sorted([USER, "second@example.com"])
    w.answer(next(l["item"] for l in logins if l["username"] == USER))
    eq(w.heard(asked), (0, SIGNED_IN))


def test_no_form(w):
    w.ready()
    asked = w.login_agent("/nothing")
    w.allow()
    eq(w.heard(asked), (1, NO_FORM))
    assert not Shop.logins


def test_lock_ends_it(w):
    w.ready()
    asked = w.login_agent("/code-login")
    w.allow()
    wait(lambda: w.heard(w.agent("status"))[1].endswith(PERSON), 20, "the user is asked for")
    eq(w.heard(w.agent("lock")), (0, "Voult is locked."))
    assert w.vault_state() == "locked"
    eq(w.heard(asked), (3, PERSON))
    eq(w.heard(w.agent("status")), (0, "Voult is locked.\nLatest sign-in: " + NOT))


def test_off(w):
    """As it comes, agents get nothing."""
    code, text = w.heard(w.login_agent("/login"))
    assert code == 1 and "switched on" in text, text
    assert w.ask("status")["sign_in"] is None


def test_real_tab_is_refused(w):
    """The build that users get, in a tab that a program is attached to."""
    w.ready()
    w.tab.go(w.url("/login"))
    w.tab.click("[name=pass]")
    w.tab.see(OFF_TAB)
    assert USER not in w.tab.ui()
    assert not w.tab.value("[name=pass]")


test_real_tab_is_refused.dist = REAL_DIST


def test_controlled_browser(w):
    """A daemon that was not told to look away."""
    w.ready()
    asked = w.login_agent("/login")
    eq(w.heard(asked), (1, CONTROLLED))
    assert w.ask("status")["sign_in"] is None
    popup = w.popup_tab()
    popup.shows("controls")
    assert USER not in popup.body()


test_controlled_browser.looks = True


def windows(self):
    """The windows Voult opened so far."""
    try:
        with open(os.path.join(self.dir, "windows")) as f:
            return f.read().splitlines()
    except FileNotFoundError:
        return []


def new_daemon(self):
    """The same vault with a daemon that remembers no refusals."""
    self.stop_daemon()
    self.start_daemon()
    self.set_state("unlocked")
    wait(lambda: self.ask("browsers") and self.connected(), 20, "the browser back")


World.windows, World.new_daemon = windows, new_daemon


def connected(self):
    """Whether Chrome has found the daemon again."""
    popup = self.popup_tab()
    try:
        popup.shows("Book shop", 5)
        return True
    except AssertionError:
        return False
    finally:
        self.close(popup)


World.connected = connected


def audit(w):
    """No password reached the agent, and no log names a site or a login."""
    said = "\n".join(w.said)
    for value in (USER, SECRET, "second@example.com", "Book shop"):
        assert value not in said, said
    secret = [USER, SECRET, SHOP, "Book shop", "list your books"]
    for name in ("daemon.log", "app.log"):
        path = os.path.join(w.dir, name)
        if os.path.exists(path):
            with open(path, errors="replace") as f:
                text = f.read()
            assert not [v for v in secret if v in text], name
            assert not re.search(r"https?://", text), name
    print("ok   audit of %d answers and the logs" % len(w.said))


def run(tests, dist, looks):
    """One Chrome with one build of the extension, and its tests."""
    failed = 0
    with Desktop() as d:
        cert, key = os.path.join(d.root, "cert.pem"), os.path.join(d.root, "key.pem")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=voult-test", "-keyout", key, "-out", cert],
                       check=True, capture_output=True)
        server = ThreadingHTTPServer(("127.0.0.1", 0), Shop)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        tap = os.path.join(d.root, "tap")
        d.env.update(TAP_DIR=tap, VOULT_DAEMON=os.path.join(tap, "voultd"),
                     VOULT_APP=os.path.join(tap, "voult-app"), VOULT_TRAY="/nonexistent",
                     VOULT_DATA_DIR=os.path.join(d.root, "data"), VOULT_LOG_LEVEL="debug", VOULT_LAN="off")
        if not looks:
            d.env["VOULT_ALLOW_CONTROLLED_BROWSER"] = "1"
        world = World(d, server.server_port)
        chrome = Chrome(d, extra_args=["--host-resolver-rules=MAP * 127.0.0.1", "--ignore-certificate-errors"])
        # The tap stands between Chrome and the host, where the daemon looks for
        # the browser.
        chrome.install_native_host("app.voult.host", te.HOST if looks else te.TAP, te.EXTENSION)
        d.move(600, 400)
        try:
            world.new_vault()
            chrome.launch()
            assert chrome.load_extension(dist) == te.EXTENSION
            d.wait(lambda: d.windows(), 20)
            world.attach(chrome)
            world.approve()
            for test in tests:
                name, started = test.__name__[5:], time.time()
                try:
                    for t in world.popups():
                        chrome.cdp("Target.closeTarget", {"targetId": t["targetId"]})
                    if looks:
                        world.new_vault()
                        world.approve()
                    else:
                        world.fresh()
                    test(world)
                    print("ok   %s (%.1fs)" % (name, time.time() - started), flush=True)
                except Exception:
                    failed += 1
                    print("FAIL %s" % name, flush=True)
                    traceback.print_exc()
                    d.screenshot(os.path.join(te.OUT, "fail-%s.png" % name))
            try:
                audit(world)
            except Exception:
                failed += 1
                traceback.print_exc()
        finally:
            if not looks:
                world.kill_hosts()
            world.stop_daemon()
            world.stop_windows()
            server.shutdown()
    return failed


def main():
    os.makedirs(te.OUT, exist_ok=True)
    wanted = sys.argv[1:]
    groups = {}
    for name, test in list(globals().items()):
        if name.startswith("test_") and callable(test) and (not wanted or name[5:] in wanted):
            key = (getattr(test, "dist", te.DIST), getattr(test, "looks", False))
            groups.setdefault(key, []).append(test)
    failed = sum(run(tests, dist, looks) for (dist, looks), tests in groups.items())
    print("failed: %d" % failed)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
