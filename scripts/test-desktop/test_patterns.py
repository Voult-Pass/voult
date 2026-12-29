#!/usr/bin/env python3
"""Page habits that live sites cannot be used to test, on pages of our own, in
real Chrome with the real daemon: saving after all kinds of sign-up, signing in
with a provider, where the list is drawn, and generated passwords.

    cargo build -p voult-browser-host -p voultd -p voult-app && (cd apps/extension && npm run build)
    python3 -B scripts/test-desktop/test_patterns.py                  # all
    python3 -B scripts/test-desktop/test_patterns.py spa_signup offer # some

Built on `test_extension.py`, and each test starts from a new vault.
`VOULT_DIST` names another copy of the extension build.
"""

import json
import os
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
from chrome import Chrome, CdpError  # noqa: E402
from desktop import Desktop  # noqa: E402
from test_extension import EXTENSION, OUT, TAP, Tab, World, wait  # noqa: E402

DIST = os.environ.get("VOULT_DIST", te.DIST)
RIGHT = "second-try-pw-2"  # the only password /api/login takes

# -- pages ---------------------------------------------------------------

CSS = """<style>
body{font:15px system-ui,sans-serif;margin:0;padding:32px;background:#fff;color:#111}
.card{max-width:360px}.field{display:flex;flex-direction:column;gap:4px;margin:0 0 14px}
input{font:inherit;padding:8px;width:260px;border:1px solid #bbb;border-radius:6px}
button,.btn{font:inherit;padding:9px 16px;border:1px solid #888;border-radius:6px;background:#eee;cursor:pointer}
.social{display:flex;gap:8px;align-items:center;width:280px;justify-content:center;margin:8px 0}
</style>"""


def field(ident, label, attrs=""):
    return ('<div class="field"><label for="%s">%s</label><input id="%s" %s></div>'
            % (ident, label, ident, attrs))


EMAIL = field("email", "Email address", 'type="email" name="email" autocomplete="email"')
NEWPASS = field("p", "Password", 'type="password" name="password" autocomplete="new-password"')
CURPASS = field("p", "Password", 'type="password" name="password" autocomplete="current-password"')
LOGINMAIL = field("u", "Email", 'type="email" name="email" autocomplete="username"')


def signup_form(heading="Create your account", button="Create account", extra=""):
    return '<div class="card"><h1>%s</h1>%s%s%s<button id="go" type="button">%s</button></div>' % (
        heading, EMAIL, NEWPASS, extra, button)


# What a single page app does when the server said yes.
WELCOME = """<script>
window.welcome = () => {
  document.body.innerHTML = '<main><h2>Welcome</h2><p>Your workspace is ready.</p></main>';
  history.pushState({}, '', '/welcome');
};
</script>"""


def spa_signup():
    return ('<div id="root">%s</div>' % signup_form()) + WELCOME + """<script>
go.onclick = async () => {
  go.disabled = true;
  await fetch('/api/ok', {method: 'POST', body: JSON.stringify({email: email.value, password: p.value})});
  welcome();
};
</script>"""


def post_form(action, inner, button, heading):
    return ('<div class="card"><h1>%s</h1><form method="post" action="%s">%s'
            '<button id="go">%s</button></form></div>') % (heading, action, inner, button)


def steps_spa():
    return """<div id="root"></div><script>
const step = (html, next) => { root.innerHTML = html; const f = root.querySelector('form');
  if (f) f.onsubmit = async (e) => { e.preventDefault(); await fetch('/api/ok', {method: 'POST'}); next(); }; };
const one = () => step('<div class="card"><h1>Create your account</h1><form>%s<button id="go">Continue</button></form></div>', two);
const two = () => { history.pushState({}, '', '/steps/password');
  step('<div class="card"><h1>Choose a password</h1><form>%s<button id="go">Create account</button></form></div>', three); };
const three = () => { history.pushState({}, '', '/steps/verify');
  step('<main><h2>Verify your email</h2><p>We sent you a link.</p></main>'); };
one();
</script>""" % (EMAIL, NEWPASS)


def failed_login(form):
    inner = LOGINMAIL + CURPASS + '<p id="err" role="alert"></p>'
    body = ('<form id="f">%s<button id="go">Sign in</button></form>' % inner if form
            else inner + '<button id="go" type="button">Sign in</button>')
    return '<div id="root"><div class="card"><h1>Sign in</h1>%s</div></div>' % body + WELCOME + """<script>
const send = async (e) => {
  e.preventDefault();
  const r = await fetch('/api/login', {method: 'POST', body: JSON.stringify({password: p.value})});
  if (r.ok) welcome(); else err.textContent = 'Wrong password';
};
%s
</script>""" % ("f.onsubmit = send;" if form else "go.onclick = send;")


def div_signup():
    """Nothing we would take for a button."""
    return ('<div class="card"><h1>Create your account</h1>%s%s<div id="go" class="btn">Create account</div></div>'
            '<script>go.onclick = () => location.assign("/done");</script>') % (EMAIL, NEWPASS)


def toggle_signup():
    return """<div class="card"><h1>Create your account</h1>%s
<div class="field"><label for="p">Password</label><div style="position:relative;width:278px">
<input id="p" type="password" autocomplete="new-password">
<button type="button" id="eye" style="position:absolute;right:4px;top:4px;border:0;background:none;padding:4px">
<svg width="18" height="18" viewBox="0 0 18 18"><circle cx="9" cy="9" r="4"/></svg></button></div></div>
<button type="button" id="show">Show password</button> <button type="button" id="go">Create account</button></div>
<p id="blank" style="height:80px">Terms apply.</p>
<script>for (const b of [eye, show]) b.onclick = () => p.type = p.type === 'password' ? 'text' : 'password';</script>""" % EMAIL


def change_password():
    return post_form("/submit?next=/settings/done",
                     field("cur", "Current password", 'type="password" autocomplete="current-password"')
                     + field("p", "New password", 'type="password" autocomplete="new-password"')
                     + field("p2", "Confirm new password", 'type="password" autocomplete="new-password"'),
                     "Change password", "Change your password")


def modal_login():
    return """<main><h1>Store</h1><button id="open">Log in</button></main>
<dialog id="d"><form id="f"><h2>Log in</h2>%s%s<button id="go">Log in</button></form></dialog>
<script>open_ = document.getElementById('open'); open_.onclick = () => d.showModal();
f.onsubmit = (e) => e.preventDefault();</script>""" % (LOGINMAIL, CURPASS)


def modal_signup(after):
    return """<main><h1>Store</h1><button id="open">Sign up</button></main>
<dialog id="d"><form id="f"><h2>Create your account</h2>%s%s<button id="go">Create account</button></form></dialog>
<dialog id="next"><h2>Tell us about your team</h2><p>Step 1 of 3</p><button>Skip</button></dialog>
<script>document.getElementById('open').onclick = () => d.showModal();
f.onsubmit = async (e) => { e.preventDefault(); await fetch('/api/ok', {method: 'POST'}); d.close();
  document.querySelector('main').innerHTML = '<h2>Welcome</h2>'; %s };</script>""" % (EMAIL, NEWPASS, after)


def window_opener():
    return """<main><h1>Store</h1><p>Join us to continue.</p>
<button id="open">Get started</button></main>
<script>document.getElementById('open').onclick = () => window.open('/popup-signup', 'w', 'popup,width=500,height=600');</script>"""


def window_signup():
    return """<div class="card"><h1>Create your account</h1><form id="f">%s%s<button id="go">Create account</button></form></div>
<script>f.onsubmit = async (e) => { e.preventDefault(); await fetch('/api/ok', {method: 'POST'}); window.close(); };</script>""" % (EMAIL, NEWPASS)


GLYPH = '<svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true"><rect width="18" height="18" rx="4"/></svg>'
GOOGLE = '<button type="button" class="btn social" id="g" data-provider="google">%s<span>Continue with Google</span></button>' % GLYPH
IDP = "https://idp.example.org:{port}/authorize?back="


def social(buttons, script, heading="Welcome back"):
    return '<div id="root"><div class="card"><h1>%s</h1>%s</div></div>%s' % (heading, buttons, script)


def redirect_login(buttons):
    return social(buttons, """<script>for (const b of document.querySelectorAll('.social')) b.addEventListener('click', (e) => {
  e.preventDefault(); location.assign('%s' + encodeURIComponent(location.origin)); });</script>""" % IDP)


def popup_login():
    return social(GOOGLE, """<script>g.onclick = () => window.open('%s' + encodeURIComponent(location.origin) + '&popup=1',
  'oauth', 'popup,width=500,height=600');
addEventListener('message', () => root.innerHTML = '<main><h2>Hello</h2><p>Your projects</p></main>');</script>""" % IDP)


def idp(query):
    back = query.get("back", [""])[0]
    if "popup" in query:
        script = "allow.onclick = () => { opener.postMessage('ok', '*'); window.close(); };"
    else:
        script = ("allow.onclick = () => location.assign(%s + '/oauth/home');"
                  "cancel.onclick = () => location.assign(%s + '/oauth/login');") % (json.dumps(back), json.dumps(back))
    return ('<main><h1>Example ID</h1><p>Share your profile?</p><button id="allow">Allow</button> '
            '<button id="cancel">Cancel</button></main><script>%s</script>') % script


def buttons_only():
    github = '<button type="button" class="btn social" id="gh">%s<span>Continue with GitHub</span></button>' % GLYPH
    google = ('<button type="button" class="btn social" id="g" style="letter-spacing: normal">%s'
              '<span>Continue with Google</span></button>') % GLYPH
    return ('<div class="card"><h1>Log in to Store</h1>%s%s</div><p id="blank" style="margin-top:200px;height:100px">'
            'By continuing you agree to the terms.</p>'
            '<script>g.onclick = () => { window.clicked = 1 }; gh.onclick = () => { window.clicked = 2 };</script>') % (google, github)


def fields_and_button(button):
    g = ('<p>or</p><button type="button" class="btn social" id="g">%s<span>Continue with Google</span></button>'
         '<script>g.onclick = () => { window.clicked = 1 };</script>') % GLYPH
    return post_form("/submit?next=/done", LOGINMAIL + CURPASS, "Log in", "Log in") + (g if button else "")


SELECT_ = '<select name="topic"><option>Sales</option></select>'
NEGATIVES = {
    "newsletter": '<footer><h3>Join our newsletter</h3><form>' + field("a", "Email", 'type="email" name="email" placeholder="you@company.com"')
                  + '<button>Subscribe</button></form></footer>',
    "contact": '<h1>Contact us</h1><form>' + field("n", "Your name", 'name="name"') + field("a", "Email", 'type="email" name="email"')
               + '<textarea name="message"></textarea><button>Send message</button></form>',
    "checkout": '<h1>Checkout</h1><form>' + field("a", "Email", 'type="email" name="email" autocomplete="email"')
                + field("c", "Card number", 'name="cardnumber" autocomplete="cc-number" inputmode="numeric"')
                + field("e", "Expiry", 'name="exp" autocomplete="cc-exp"')
                + field("v", "CVC", 'name="cvc" autocomplete="cc-csc" inputmode="numeric"') + '<button>Pay now</button></form>',
    "search": '<header><form role="search" action="/search">' + field("q", "Search", 'type="text" name="q" placeholder="Search products"')
              + '<button>Search</button></form></header>',
    "invite": '<h1>Invite your team</h1><form>' + field("a", "Teammate's email", 'type="email" name="invite_email"')
              + '<button>Send invite</button></form>',
    "comment": '<h2>Leave a comment</h2><form>' + field("n", "Name", 'name="author"') + field("a", "Email", 'type="email" name="email"')
               + '<textarea name="comment"></textarea><button>Post comment</button></form>',
    "profile": '<h1>Profile settings</h1><form>' + field("n", "Display name", 'name="display_name"')
               + field("a", "Email", 'type="email" name="email" autocomplete="email"') + SELECT_ + '<button>Save changes</button></form>',
    "otp": '<h1>Enter verification code</h1><form>' + field("o", "Code", 'name="otp" autocomplete="one-time-code" inputmode="numeric" maxlength="6"')
           + '<button>Verify</button></form>',
}

LOGINFORM = ('<form id="f" style="margin:0">' + field("u", "Email", 'type="email" name="email" autocomplete="username"')
             + CURPASS + '<button id="go">Log in</button></form>'
             '<script>f.onsubmit = (e) => e.preventDefault();</script>')


def position(name):
    page = lambda inner, style="": "<style>%s</style>%s" % (style, inner)
    if name == "transformed":
        return page('<div style="transform:translate(120px,70px) scale(.9);transform-origin:0 0">%s</div>' % LOGINFORM)
    if name == "fixed_header":
        return page('<header style="position:fixed;top:0;right:0;left:0;background:#eee;padding:12px">%s</header>'
                    '<div style="height:2000px"></div><script>addEventListener("load",()=>scrollTo(0,300))</script>' % LOGINFORM)
    if name == "scrolled_box":
        return page('<div id="box" style="height:320px;width:420px;overflow:auto;border:1px solid #999;margin:80px">'
                    '<div style="height:500px"></div>%s<div style="height:600px"></div></div>'
                    '<script>box.scrollTop = 460</script>' % LOGINFORM)
    if name == "bottom_modal":
        return page('<div style="position:fixed;inset:0;background:#0006"><div style="position:fixed;left:40px;bottom:8px;'
                    'background:#fff;padding:12px">%s</div></div>' % LOGINFORM)
    if name == "rtl":
        return page('<div dir="rtl">%s</div>' % LOGINFORM)
    if name == "padded":
        return page('<div class="wrap">%s</div>' % LOGINFORM,
                    ".wrap .field input{border:0;padding:0;outline:0}.wrap .field{width:300px}"
                    ".wrap .field label{margin-bottom:6px}.wrap .field input{margin:0}"
                    ".wrap .field{border:1px solid #888;padding:14px 16px;border-radius:8px}")
    if name == "zoom":
        return page(LOGINFORM, "html{zoom:1.5}")
    if name == "sliding":
        return page('<button id="open">Log in</button><div id="m" style="display:none;position:fixed;left:200px;top:120px;'
                    'background:#fff;border:1px solid #999;padding:16px">%s</div><script>document.getElementById("open").onclick=()=>{'
                    'm.style.display="block";m.animate([{transform:"translateY(-110px)"},{transform:"none"}],400);u.focus()}</script>' % LOGINFORM)
    if name == "shift":
        return page('<div id="top"></div>%s<script>window.shift=()=>setTimeout(()=>top_.style.height="200px",500);'
                    'const top_=document.getElementById("top")</script>' % LOGINFORM)
    return page(LOGINFORM)


def shadow(mode):
    return """<login-box></login-box><script>
customElements.define('login-box', class extends HTMLElement {
  connectedCallback() {
    const root = this.attachShadow({mode: '%s'});
    root.innerHTML = '<style>input{display:block;margin:0 0 12px;padding:8px;width:260px}</style><h2>Sign in</h2>'
      + '<form method="post" action="/submit?next=/done"><label>Email<input type="email" name="email" autocomplete="username"></label>'
      + '<label>Password<input type="password" autocomplete="current-password"></label><button>Sign in</button></form>';
    window.parts = {u: root.querySelector('input[type=email]'), p: root.querySelector('input[type=password]'),
                    go: root.querySelector('button')};
  }
});
</script>""" % mode


# name -> (password attributes, hint under the field, the page's own check)
RULES = {
    "maxlength16": ('maxlength="16"', "", "v.length >= 8 && v.length <= 16"),
    "exactly16": ("", "Your password must be exactly 16 characters.", "v.length === 16"),
    "minlength24": ('minlength="24"', "", "v.length >= 24"),
    "pattern_alnum": ('pattern="[A-Za-z0-9]{8,}"', "Letters and numbers only.", "/^[A-Za-z0-9]{8,}$/.test(v)"),
    "passwordrules": ('passwordrules="minlength: 10; maxlength: 18; required: lower; required: upper; required: digit; required: [!#];"',
                      "", "v.length >= 10 && v.length <= 18 && /[a-z]/.test(v) && /[A-Z]/.test(v) && /\\d/.test(v) && /[!#]/.test(v) && /^[A-Za-z0-9!#]+$/.test(v)"),
    "allowed_symbols": ("", "At least 8 characters, with at least one special character. Allowed special characters: ! @ # $",
                        "v.length >= 8 && /[!@#$]/.test(v) && /^[A-Za-z0-9!@#$]+$/.test(v)"),
    "max12_nosymbols": ("", "Maximum 12 characters. No special characters.", "v.length <= 12 && /^[A-Za-z0-9]+$/.test(v)"),
    "start_letter": ("", "Must be at least 8 characters and must start with a letter.", "v.length >= 8 && /^[A-Za-z]/.test(v)"),
    "four_classes": ("", "Use at least 8 characters, including one uppercase letter, one lowercase letter, one number and one special character.",
                     "v.length >= 8 && /[a-z]/.test(v) && /[A-Z]/.test(v) && /\\d/.test(v) && /[^A-Za-z0-9]/.test(v)"),
    "repeats": ("", "8-20 characters. No more than 2 identical characters in a row.", "v.length >= 8 && v.length <= 20 && !/(.)\\1\\1/.test(v)"),
    "three_of_four": ("", "At least 12 characters and 3 of the following 4: lowercase letters, uppercase letters, numbers, symbols.",
                      "v.length >= 12 && [/[a-z]/,/[A-Z]/,/\\d/,/[^A-Za-z0-9]/].filter(r => r.test(v)).length >= 3"),
    "lookahead": ('pattern="(?=.*\\d)(?=.*[A-Z]).{8,14}" title="8 to 14 characters with a number and a capital letter"', "",
                  "/^(?=.*\\d)(?=.*[A-Z]).{8,14}$/.test(v)"),
    "maxlength6": ('maxlength="6"', "", "false"),
}


def rules_page(name):
    attrs, hint, check = RULES[name]
    pw = 'type="password" autocomplete="new-password" ' + attrs
    return ('<div class="card"><h1>Create your account</h1><form>%s%s%s%s<button>Create account</button></form></div>'
            "<script>window.check = (v) => %s;</script>") % (
        EMAIL, field("p", "Password", pw + ' aria-describedby="hint"'),
        '<p id="hint">%s</p>' % hint if hint else "", field("p2", "Confirm password", pw), check)


def render(host, path, query):
    to = query.get("to", [""])[0]
    fixed = {
        "/spa": spa_signup, "/steps/spa": steps_spa, "/div-signup": div_signup, "/toggle": toggle_signup,
        "/settings/password": change_password, "/modal-login": modal_login, "/opener": window_opener,
        "/popup-signup": window_signup, "/oauth/popup": popup_login, "/oauth/buttons": buttons_only,
        "/oauth/fields": lambda: fields_and_button(True), "/oauth/nobutton": lambda: fields_and_button(False),
    }
    if path in fixed:
        return fixed[path]()
    if path == "/authorize":
        return idp(query)
    if path == "/failed":
        return failed_login("form" in query)
    if path == "/modal-signup":
        return modal_signup("")
    if path == "/modal-next":
        return modal_signup("document.getElementById('next').showModal();")
    if path == "/steps/email":
        return post_form("/submit?next=/steps/password", EMAIL, "Continue", "Create your account")
    if path == "/steps/password":
        return post_form("/submit?next=/steps/verify", NEWPASS, "Create account", "Choose a password")
    if path == "/steps/verify":
        return "<main><h2>Verify your email</h2><p>We sent you a link.</p></main>"
    if path == "/signup":
        return post_form("/submit?next=" + (to or "/done"), EMAIL + NEWPASS, "Sign up", "Create your account")
    if path == "/chain":
        return post_form("/submit?next=/chain/bounce", EMAIL + NEWPASS, "Sign up", "Create your account")
    if path == "/chain/bounce":
        return "<p>One moment...</p><script>setTimeout(() => location.replace('/chain/final'), 300)</script>"
    if path == "/oauth/login":
        return redirect_login(GOOGLE)
    if path == "/oauth/home":
        return "<main><h1>Home</h1><p>Your projects.</p></main>"
    if path == "/oauth/facebook":
        return social('<a class="btn social" id="b" href="/auth/facebook">Log in with Facebook</a>',
                      "<script>b.onclick = (e) => { e.preventDefault(); location.assign('%s' + encodeURIComponent(location.origin)) };</script>" % IDP,
                      "Sign in")
    if path == "/oauth/gitlab":
        return redirect_login('<button type="button" class="btn social" data-testid="oauth-gitlab">%s<span>GitLab</span></button>' % GLYPH
                              + '<button type="button" class="btn social" data-testid="oauth-bitbucket">%s<span>Bitbucket</span></button>' % GLYPH)
    if path == "/oauth/linkedin":
        return redirect_login('<button type="button" class="btn social" aria-label="Sign in with LinkedIn" style="width:44px">%s</button>' % GLYPH)
    if path.startswith("/no/"):
        return NEGATIVES[path[4:]]
    if path.startswith("/pos/"):
        return position(path[5:])
    if path.startswith("/shadow/"):
        return shadow(path[8:])
    if path.startswith("/rules/"):
        return rules_page(path[7:])
    return "<main><h2>Welcome</h2><p>Your account is ready.</p></main>"


class Site(BaseHTTPRequestHandler):
    def reply(self):
        path, _, raw = self.path.partition("?")
        query = parse_qs(raw, keep_blank_values=True)
        host = self.headers["host"].split(":")[0]
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        port = str(self.server.server_port)
        status, headers, data = 200, {"content-type": "text/html; charset=utf-8"}, b""
        if path == "/submit":
            status = 303
            headers["location"] = query["next"][0].replace("{port}", port)
        elif path == "/api/ok":
            data = b"{}"
        elif path == "/api/login":
            status = 200 if json.loads(body)["password"] == RIGHT else 401
            data = b"{}"
        else:
            data = ('<!doctype html><html><head><meta charset=utf-8><title>%s</title>%s</head><body>%s</body></html>'
                    % ("Store", CSS, render(host, path, query).replace("{port}", port))).encode()
        self.send_response(status)
        for name, value in {**headers, "content-length": str(len(data)), "cache-control": "no-store"}.items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)

    do_GET = do_POST = reply

    def log_message(self, *_):
        pass


# -- helpers -------------------------------------------------------------

USER = "new@example.com"
PW = "typed-by-hand-pw-7"
SAVE = "Save this login?"


def enter(tab, selector, text):
    """As a person does it: click, type, a short pause."""
    tab.type(selector, text)
    time.sleep(0.25)


def fill_in(tab, username=USER, password=PW):
    enter(tab, "#email", username)
    enter(tab, "#p", password)


def path_is(tab, path, timeout=10):
    wait(lambda: tab.js("location.pathname") == path, timeout, "path %s" % path)


def stored(w, username, password, origin):
    def found():
        items = w.items()
        return [(i["username"], i["password"], i["urls"]) for i in items] == [(username, password, [origin])]
    try:
        wait(found, 10)
    except AssertionError:
        raise AssertionError("expected one item %r, have %r" % (
            (username, password, origin), [(i["username"], i["password"], i["urls"]) for i in w.items()]))


def save_card(w, password=PW, username=USER, origin=None, tab=None, shot=None, heading=SAVE):
    tab = tab or w.tab
    tab.see(heading)
    if shot:
        tab.shot("patterns-" + shot)
    tab.press("Update" if heading != SAVE else "Save")
    stored(w, username, password, origin or w.origin())


def no_card(tab, seconds=4):
    """Watched all along, not only at the end."""
    end = time.time() + seconds
    while time.time() < end:
        ui = tab.ui()
        assert ui == "", "shown: %r" % ui[:200]
        time.sleep(0.3)


def point_of(tab, expression):
    return tab.js("(() => { const r = (%s).getBoundingClientRect();"
                  "return [r.x + r.width / 2, r.y + r.height / 2] })()" % expression)


def tap(tab, expression):
    tab.mouse(*point_of(tab, expression))


def page_target(w, part, timeout=10):
    """The tab of another window, once it has loaded."""
    target = wait(lambda: next((t for t in w.chrome.cdp("Target.getTargets")["targetInfos"]
                                if t["type"] == "page" and part in t["url"]), None), timeout, "window " + part)
    tab = Tab(w.chrome, target["targetId"])
    wait(lambda: tab.js("document.readyState") == "complete", what="window loaded")
    time.sleep(0.5)
    return tab


def ours(tab, **wanted):
    """Our elements by tag, class or attribute."""
    for n in tab.nodes():
        attrs = dict(zip(n.get("attributes", [])[::2], n.get("attributes", [])[1::2]))
        if all(wanted[k] in attrs.get("class", "").split() if k == "cls" else attrs.get(k.replace("_", "-")) == wanted[k]
               for k in wanted):
            yield n


def quad(tab, **node):
    try:
        q = tab.cdp("DOM.getContentQuads", node)["quads"][0]
    except (CdpError, IndexError):
        return None
    return min(q[0::2]), min(q[1::2]), max(q[0::2]), max(q[1::2])


def page_rect(tab, expression):
    r = tab.cdp("Runtime.evaluate", {"expression": expression})["result"]
    return quad(tab, objectId=r["objectId"]) if "objectId" in r else None


def our_rect(tab, **wanted):
    for n in ours(tab, **wanted):
        return quad(tab, backendNodeId=n["backendNodeId"])
    return None


def the_list(tab):
    return our_rect(tab, aria_label="Voult suggestions")


class Problems:
    """Many cases in one test: all are run, then all are told."""

    def __init__(self, w, test):
        self.w, self.test, self.found = w, test, []

    def case(self, name, run):
        try:
            run()
        except Exception as error:
            shot = "patterns-fail-%s-%s" % (self.test, name)
            try:
                self.w.tab.shot(shot)
            except CdpError:
                shot = "(no screenshot)"
            self.found.append("%s: %s [%s]" % (name, str(error)[:400], os.path.join(OUT, shot + ".png")))
            print("     FAIL %s/%s: %s" % (self.test, name, str(error)[:400]), flush=True)

    def done(self):
        assert not self.found, "\n" + "\n".join(self.found)


# -- saving --------------------------------------------------------------

def test_spa_signup(w):
    w.tab.go(w.url("/spa"))
    fill_in(w.tab)
    w.tab.click("#go")
    path_is(w.tab, "/welcome")
    w.tab.see(SAVE)
    w.tab.js("document.body.style.minHeight = '3000px'")
    end = time.time() + 6
    for n in range(5):
        w.tab.js("history.replaceState({n: %d}, '', '/welcome?step=%d')" % (n, n))
        w.tab.mouse(200, 400 + n * 20)
        w.tab.js("scrollTo(0, %d)" % (n * 150))
        w.tab.cdp("Input.dispatchMouseEvent", {"type": "mouseWheel", "x": 300, "y": 300, "deltaX": 0, "deltaY": 120})
        w.tab.key("Escape", 27)
        time.sleep(max(0, (end - time.time()) / (5 - n)))
    assert SAVE in w.tab.ui(), "the card went away: %r" % w.tab.ui()
    save_card(w, shot="spa")


def test_card_wiped(w):
    w.tab.go(w.url("/spa"))
    fill_in(w.tab)
    w.tab.click("#go")
    w.tab.see(SAVE)
    time.sleep(1)
    w.tab.js("""(() => {
      window.wiped = 0;
      const root = document.documentElement;
      const clear = () => { for (const c of [...root.children]) if (c !== document.head && c !== document.body) c.remove(); };
      clear();
      const body = document.createElement('body');
      body.innerHTML = '<main><h2>Dashboard</h2></main>';
      document.body.replaceWith(body);
      new MutationObserver((list, observer) => {
        for (const m of list) for (const n of m.addedNodes) {
          if (n.nodeType === 1 && !['HEAD', 'BODY'].includes(n.tagName) && window.wiped < 2) { window.wiped++; n.remove(); }
        }
        if (window.wiped >= 2) observer.disconnect();
      }).observe(root, {childList: true});
    })()""")
    wait(lambda: w.tab.js("window.wiped") == 2, 10, "the card was not put back twice (removed %s times)"
         % w.tab.js("window.wiped"))
    time.sleep(1.5)
    save_card(w, shot="wiped")


def test_steps_signup(w):
    problems = Problems(w, "steps_signup")

    def documents():
        w.seed()
        w.tab.go(w.url("/steps/email"))
        enter(w.tab, "#email", USER)
        w.tab.click("#go")
        path_is(w.tab, "/steps/password")
        time.sleep(0.8)
        enter(w.tab, "#p", PW)
        w.tab.click("#go")
        path_is(w.tab, "/steps/verify")
        save_card(w, shot="steps")

    def one_document():
        w.seed()
        w.tab.go(w.url("/steps/spa"))
        enter(w.tab, "#email", USER)
        w.tab.click("#go")
        path_is(w.tab, "/steps/password")
        time.sleep(0.8)
        enter(w.tab, "#p", PW)
        w.tab.click("#go")
        path_is(w.tab, "/steps/verify")
        save_card(w, shot="steps-spa")

    problems.case("two_documents", documents)
    problems.case("one_document", one_document)
    problems.done()


def test_redirect_chain(w):
    w.tab.go(w.url("/chain"))
    fill_in(w.tab)
    w.tab.click("#go")
    path_is(w.tab, "/chain/final")
    save_card(w, shot="chain")


def test_subdomain(w):
    problems = Problems(w, "subdomain")
    accounts = "accounts.example.com"

    def sign_up(to_host):
        w.seed()
        w.tab.go(w.url("/signup?to=" + w.origin(to_host) + "/welcome", accounts))
        fill_in(w.tab)
        w.tab.click("#go")
        wait(lambda: w.tab.js("location.host + location.pathname") == "%s:%d/welcome" % (to_host, w.port),
             what="landed on " + to_host)

    def same_site():
        sign_up("www.example.com")
        save_card(w, origin=w.origin(accounts), shot="subdomain")

    def other_site():
        sign_up("other.example.net")
        no_card(w.tab)
        badge = w.worker("chrome.tabs.query({active: true, lastFocusedWindow: true})"
                         ".then(([t]) => chrome.action.getBadgeText({tabId: t.id}))")
        assert badge == "1", "badge %r" % badge
        popup = w.action_popup()
        popup.shows(SAVE)
        popup.shows(USER)
        popup.shot("patterns-other-site-popup")
        popup.press_dom("Save")
        stored(w, USER, PW, w.origin(accounts))

    problems.case("same_site", same_site)
    problems.case("other_site", other_site)
    problems.done()


def test_github_io(w):
    w.tab.go(w.url("/signup?to=" + w.origin("b.github.io") + "/welcome", "a.github.io"))
    fill_in(w.tab)
    w.tab.click("#go")
    wait(lambda: w.tab.js("location.hostname + location.pathname") == "b.github.io/welcome", what="landed")
    no_card(w.tab, 6)
    assert not w.items()


def test_window(w):
    w.tab.go(w.url("/opener"))
    w.tab.click("#open")
    child = page_target(w, "/popup-signup")
    fill_in(child)
    child.click("#go")
    wait(lambda: not any("/popup-signup" in t["url"] for t in w.chrome.cdp("Target.getTargets")["targetInfos"]),
         what="the window closed itself")
    w.chrome.cdp("Target.activateTarget", {"targetId": w.tab.target})
    save_card(w, shot="window")


def test_locked(w):
    w.seed(state="locked")
    w.tab.go(w.url("/spa"))
    fill_in(w.tab)
    w.tab.click("#go")
    path_is(w.tab, "/welcome")
    no_card(w.tab, 3)
    w.set_state("unlocked")
    save_card(w, shot="locked")


def test_failed_login(w):
    problems = Problems(w, "failed_login")

    def run(query):
        w.seed()
        w.tab.go(w.url("/failed" + query))
        enter(w.tab, "#u", USER)
        enter(w.tab, "#p", "first-try-pw-1")
        w.tab.click("#go")
        wait(lambda: w.tab.js("err.textContent"), what="refused")
        time.sleep(4)  # as long as it takes to read that and retype
        early = w.tab.ui()
        print("     note failed_login%s: after the refusal the page shows %r" % (query, early[:80]))
        enter(w.tab, "#p", RIGHT)
        w.tab.click("#go")
        path_is(w.tab, "/welcome")
        time.sleep(3.5)
        save_card(w, password=RIGHT, shot="failed")

    problems.case("with_form", lambda: run("?form"))
    problems.case("no_form", lambda: run(""))
    problems.done()


def generate(w, tab=None):
    """Presses "Generate a password"; the value and the seconds it took."""
    tab = tab or w.tab
    tab.click("#p")
    where = wait(lambda: tab.button("Generate a password"), what="the offer to generate")
    time.sleep(0.45)
    where = tab.button("Generate a password")
    started = time.time()
    tab.mouse(*where)
    while not tab.value("#p"):
        assert time.time() - started < 5, "nothing generated"
        time.sleep(0.01)
    return tab.value("#p"), time.time() - started


def test_generated(w):
    problems = Problems(w, "generated")

    def run(path, done):
        w.seed()
        w.tab.go(w.url(path))
        enter(w.tab, "#email", USER)
        value, _ = generate(w)
        time.sleep(0.4)
        w.tab.click("#go")
        path_is(w.tab, done)
        save_card(w, password=value, shot="generated" + path.replace("/", "-"))

    problems.case("spa", lambda: run("/spa", "/welcome"))
    problems.case("leaving", lambda: run("/div-signup", "/done"))
    problems.done()


def test_change_password(w):
    w.seed(w.login(USER, "old-password-pw-1"))
    w.tab.go(w.url("/settings/password"))
    for selector, text in (("#cur", "old-password-pw-1"), ("#p", PW), ("#p2", PW)):
        enter(w.tab, selector, text)
    w.tab.click("#go")
    path_is(w.tab, "/settings/done")
    w.tab.see("Update the password?")
    w.tab.shot("patterns-change")
    w.tab.press("Update")
    wait(lambda: [(i["username"], i["password"]) for i in w.items()] == [(USER, PW)], what="updated")


def test_modal(w):
    problems = Problems(w, "modal")

    def login():
        w.seed(w.login())
        w.tab.go(w.url("/modal-login"))
        w.tab.click("#open")
        time.sleep(0.4)
        if w.tab.button("sam@example.com") is None:
            w.tab.click("#u")  # showModal focuses the first field itself
        w.tab.press("sam@example.com")
        wait(lambda: w.tab.value("#p") == te.SECRET, what="filled from the list in the dialog")

    def signup(path, shot):
        w.seed()
        w.tab.go(w.url(path))
        w.tab.click("#open")
        time.sleep(0.4)
        fill_in(w.tab)
        w.tab.click("#go")
        wait(lambda: w.tab.js("!d.open"), what="dialog closed")
        save_card(w, shot=shot)

    problems.case("login_suggestions", login)
    problems.case("signup_closes", lambda: signup("/modal-signup", "modal"))
    problems.case("other_dialog_open", lambda: signup("/modal-next", "modal-next"))
    problems.done()


def test_show_toggle(w):
    w.tab.go(w.url("/toggle"))
    fill_in(w.tab)
    for button, shown in (("#eye", "text"), ("#eye", "password"), ("#show", "text")):
        w.tab.click(button)
        wait(lambda: w.tab.js("p.type") == shown, what="toggled")
        time.sleep(0.3)
    w.tab.click("#blank")
    no_card(w.tab, 5)


# -- signing in with a provider -------------------------------------------

def saved_sso(w, provider, host="shop.localhost"):
    def found():
        return [i for i in w.items() if i["urls"] == [w.origin(host)]
                and [s["provider"] for s in i["sso"]] == [provider] and not i["has_password"]]
    try:
        wait(found, 10)
    except AssertionError:
        raise AssertionError("no %s item for %s, have %r" % (provider, host, [(i["urls"], i["sso"]) for i in w.items()]))


def through_idp(w, button="#g", answer="#allow"):
    w.tab.click(button)
    wait(lambda: w.tab.js("location.hostname + '|' + document.readyState") == "idp.example.org|complete", what="at the provider")
    time.sleep(0.6)
    w.tab.click(answer)


def test_redirect_flow(w):
    w.tab.go(w.url("/oauth/login"))
    through_idp(w, answer="#cancel")
    path_is(w.tab, "/oauth/login")
    no_card(w.tab)
    through_idp(w)
    path_is(w.tab, "/oauth/home")
    w.tab.see("Signed in with Google?")
    w.tab.shot("patterns-oauth-redirect")
    w.tab.press("Save")
    saved_sso(w, "google")
    before = len(w.seen("check_sso"))
    w.tab.go(w.url("/oauth/login"))
    through_idp(w)
    path_is(w.tab, "/oauth/home")
    wait(lambda: len(w.seen("check_sso")) > before, what="asked the daemon again")
    no_card(w.tab)


def test_popup_flow(w):
    w.tab.go(w.url("/oauth/popup"))
    w.tab.click("#g")
    child = page_target(w, "/authorize")
    child.click("#allow")
    w.chrome.cdp("Target.activateTarget", {"targetId": w.tab.target})
    wait(lambda: "Hello" in w.tab.js("document.body.innerText"), what="signed in")
    w.tab.see("Signed in with Google?")
    w.tab.shot("patterns-oauth-popup")
    w.tab.press("Save")
    saved_sso(w, "google")


def test_providers(w):
    problems = Problems(w, "providers")

    def run(path, provider, label, button, host):
        w.tab.go(w.url(path, host))
        through_idp(w, button)
        path_is(w.tab, "/oauth/home")
        w.tab.see("Signed in with %s?" % label)
        w.tab.press("Save")
        saved_sso(w, provider, host)

    problems.case("facebook", lambda: run("/oauth/facebook", "facebook", "Facebook", "#b", "shop.localhost"))
    problems.case("gitlab", lambda: run("/oauth/gitlab", "gitlab", "GitLab", ".social", "news.localhost"))
    problems.case("linkedin", lambda: run("/oauth/linkedin", "linkedin", "LinkedIn", ".social", "mail.localhost"))
    problems.done()


def sso_login(w):
    return {"url": w.origin(), "sso": [{"provider": "google", "account": "sam@gmail.example"}]}


def ringed(w):
    """The ring is up and around the site's button."""
    ring = wait(lambda: our_rect(w.tab, cls="ring"), what="ring")
    time.sleep(0.8)  # the page may still be scrolling to it
    ring, button = our_rect(w.tab, cls="ring"), page_rect(w.tab, "g")
    assert ring and ring[0] <= button[0] and ring[1] <= button[1] and ring[2] >= button[2] and ring[3] >= button[3] \
        and ring[2] - ring[0] <= button[2] - button[0] + 20 and ring[3] - ring[1] <= button[3] - button[1] + 20, \
        "ring %r, button %r" % (ring, button)


def test_offer(w):
    w.seed(sso_login(w))
    w.tab.go(w.url("/oauth/buttons"))
    no_card(w.tab, 3)
    assert not w.seen("logins_for"), "asked for logins on load"
    w.tab.click("#blank")
    wait(lambda: w.tab.button("Sign in with Google"), what="the offer")
    time.sleep(0.5)
    listed, button = the_list(w.tab), page_rect(w.tab, "g")
    w.tab.shot("patterns-offer")
    assert -0.5 <= listed[1] - button[3] <= 12.5, "list %r not below button %r" % (listed, button)
    before = w.tab.js("[g.getAttribute('style'), g.outerHTML]")
    w.tab.press("Sign in with Google")
    ringed(w)
    w.tab.shot("patterns-ring")
    assert w.tab.js("window.clicked === undefined"), "Voult clicked the site's button"
    assert w.tab.js("[g.getAttribute('style'), g.outerHTML]") == before, "the page's element was changed"
    w.tab.click("#g")
    wait(lambda: w.tab.js("window.clicked") == 1, what="the real click reaches the button")
    wait(lambda: our_rect(w.tab, cls="ring") is None, what="ring cleared")


def test_field_offer(w):
    problems = Problems(w, "field_offer")

    def ring():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/fields"))
        w.tab.click("#u")
        w.tab.press("Sign in with Google")
        ringed(w)
        assert w.tab.js("window.clicked === undefined") and w.tab.value("#p") == "" and not w.seen("fill")

    def missing():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/nobutton"))
        w.tab.click("#u")
        w.tab.press("Sign in with Google")
        w.tab.see("You sign in with Google here")
        w.tab.see("Voult does not see that button on this page")
        w.tab.shot("patterns-note")
        assert our_rect(w.tab, cls="ring") is None

    problems.case("ring", ring)
    problems.case("missing_button", missing)
    problems.done()


# -- where ----------------------------------------------------------------

def test_negatives(w):
    problems = Problems(w, "negatives")
    w.seed(w.login())
    w.tab.go(w.url("/oauth/nobutton"))  # the control: here it does list
    w.tab.click("#u")
    w.tab.see("sam@example.com")

    def run(name):
        w.tab.go(w.url("/no/" + name))
        before = len(w.seen("logins_for"))
        for ident in w.tab.js("[...document.querySelectorAll('input')].map(i => i.id)"):
            w.tab.click("#" + ident)
            time.sleep(0.5)
            ui = w.tab.ui()
            assert ui == "", "on #%s: %r" % (ident, ui[:120])
        time.sleep(0.5)
        assert len(w.seen("logins_for")) == before, "logins_for was asked"

    for name in NEGATIVES:
        problems.case(name, lambda: run(name))
    problems.done()


def beside(w, expression):
    """The list is just below or above the field, and inside the window."""
    listed, at = the_list(w.tab), page_rect(w.tab, expression)
    assert listed, "no list"
    width, height = w.tab.js("[innerWidth, innerHeight]")
    below, above = listed[1] - at[3], at[1] - listed[3]
    assert -0.5 <= below <= 12.5 or -0.5 <= above <= 12.5, \
        "gap below %.1f, above %.1f (list %r, field %r)" % (below, above, listed, at)
    assert listed[0] >= -0.5 and listed[1] >= -0.5 and listed[2] <= width + 0.5 and listed[3] <= height + 0.5, \
        "outside the %dx%d window: %r" % (width, height, listed)
    assert listed[0] < at[2] and listed[2] > at[0], "not by the field across: list %r, field %r" % (listed, at)


def test_position(w):
    problems = Problems(w, "position")
    w.seed(w.login())

    def opened(name, start="#u"):
        w.tab.go(w.url("/pos/" + name))
        tap(w.tab, "document.querySelector(%s)" % json.dumps(start))
        wait(lambda: the_list(w.tab), what="list")
        time.sleep(1.2)

    def plain(name):
        opened(name)
        beside(w, "u")
        w.tab.shot("patterns-pos-" + name)

    def small():
        size = {"width": 800, "height": 420, "deviceScaleFactor": 1, "mobile": False}
        w.tab.cdp("Emulation.setDeviceMetricsOverride", size)
        try:
            w.tab.go(w.url("/pos/bottom_modal"))
            w.tab.click("#p")
            wait(lambda: the_list(w.tab), what="list")
            time.sleep(0.8)
            beside(w, "p")
            w.tab.shot("patterns-pos-bottom_modal")
        finally:
            w.tab.cdp("Emulation.clearDeviceMetricsOverride")

    def sliding():
        opened("sliding", "#open")
        beside(w, "u")
        w.tab.shot("patterns-pos-sliding")

    def shift():
        opened("shift")
        beside(w, "u")
        w.tab.js("shift()")
        time.sleep(1.3)
        beside(w, "u")
        w.tab.shot("patterns-pos-shift")

    def removed():
        opened("removed")
        w.tab.js("u.remove()")
        wait(lambda: the_list(w.tab) is None, 3, "list still there after the field was removed")

    def recreated():
        opened("recreated")
        w.tab.js("(() => { const u = document.querySelector('#u'), c = u.cloneNode(); "
                 "c.style.marginTop = '90px'; u.replaceWith(c); })()")
        time.sleep(1)
        if the_list(w.tab):
            beside(w, "document.querySelector('#u')")

    for name in ("transformed", "fixed_header", "scrolled_box", "rtl", "padded", "zoom"):
        problems.case(name, lambda: plain(name))
    for run in (small, sliding, shift, removed, recreated):
        problems.case(run.__name__, run)
    problems.done()


def test_shadow(w):
    problems = Problems(w, "shadow")

    def run(mode):
        w.seed()

        def typed(part, text):
            tap(w.tab, "parts." + part)
            w.tab.cdp("Input.insertText", {"text": text})
            time.sleep(0.25)

        w.tab.go(w.url("/shadow/" + mode))
        typed("u", USER)
        typed("p", PW)
        tap(w.tab, "parts.go")
        path_is(w.tab, "/done")
        save_card(w, shot="shadow-" + mode)
        w.tab.go(w.url("/shadow/" + mode))
        tap(w.tab, "parts.u")
        w.tab.see(USER)
        time.sleep(0.5)
        listed, at = the_list(w.tab), page_rect(w.tab, "parts.u")
        assert -0.5 <= listed[1] - at[3] <= 12.5, "list %r, field %r" % (listed, at)
        w.tab.press(USER)
        wait(lambda: w.tab.js("parts.p.value") == PW and w.tab.js("parts.u.value") == USER, what="filled")

    problems.case("open", lambda: run("open"))
    problems.case("closed", lambda: run("closed"))
    problems.done()


# -- generator ------------------------------------------------------------

def test_rules(w):
    problems = Problems(w, "rules")
    w.seed()

    def run(name):
        w.tab.go(w.url("/rules/" + name))
        if name == "maxlength6":
            w.tab.click("#p")
            time.sleep(1.5)
            assert "Generate" not in w.tab.ui(), "offered: %r" % w.tab.ui()
            return
        value, seconds = generate(w)
        print("     rules %-16s %3d ms  length %d" % (name, seconds * 1000, len(value)), flush=True)
        assert w.tab.js("check(p.value)"), "the page refuses %r" % value
        wait(lambda: w.tab.value("#p2") == value, 2, "confirmation differs: %r / %r" % (value, w.tab.value("#p2")))
        assert seconds < 0.5, "took %d ms" % (seconds * 1000)

    for name in RULES:
        problems.case(name, lambda: run(name))
    problems.done()


def main():
    os.makedirs(OUT, exist_ok=True)
    tests = [(n[5:], f) for n, f in globals().items() if n.startswith("test_")]
    wanted = sys.argv[1:]
    unknown = set(wanted) - {n for n, _ in tests}
    assert not unknown, "no such tests: %s" % unknown
    failed = []
    with Desktop(x11=True) as d:
        cert, key = os.path.join(d.root, "cert.pem"), os.path.join(d.root, "key.pem")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=voult-test", "-keyout", key, "-out", cert],
                       check=True, capture_output=True)
        server = ThreadingHTTPServer(("127.0.0.1", 0), Site)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        tap_dir = os.path.join(d.root, "tap")
        d.env.update(TAP_DIR=tap_dir, VOULT_DAEMON=os.path.join(tap_dir, "voultd"),
                     VOULT_APP=os.path.join(tap_dir, "voult-app"), VOULT_TRAY="/nonexistent",
                     VOULT_DATA_DIR=os.path.join(d.root, "data"), VOULT_LOG_LEVEL="debug")
        world = World(d, server.server_port)
        chrome = Chrome(d, extra_args=["--host-resolver-rules=MAP * 127.0.0.1",
                                       "--ignore-certificate-errors"])
        chrome.install_native_host("app.voult.host", TAP, EXTENSION)
        d.move(600, 400)
        try:
            world.new_vault()
            chrome.launch()
            assert chrome.load_extension(DIST) == EXTENSION
            d.wait(lambda: d.windows(), 20)
            world.attach(chrome)
            world.approve()
            for name, test in tests:
                if wanted and name not in wanted:
                    continue
                started = time.time()
                try:
                    for t in chrome.cdp("Target.getTargets")["targetInfos"]:
                        if t["type"] == "page" and t["targetId"] != world.tab.target:
                            chrome.cdp("Target.closeTarget", {"targetId": t["targetId"]})
                    world.fresh()
                    test(world)
                    print("ok   %s (%.1fs)" % (name, time.time() - started), flush=True)
                except Exception:
                    failed.append(name)
                    print("FAIL %s (%.1fs)" % (name, time.time() - started), flush=True)
                    traceback.print_exc(file=sys.stdout)
                    try:
                        world.tab.shot("patterns-fail-" + name)
                        d.screenshot(os.path.join(OUT, "patterns-fail-%s-screen.png" % name))
                    except Exception:
                        pass
            try:
                te.audit(world)
            except Exception:
                failed.append("audit")
                traceback.print_exc(file=sys.stdout)
        finally:
            world.kill_hosts()
            world.stop_daemon()
            world.stop_windows()
    server.shutdown()
    print("failed: %d %s" % (len(failed), " ".join(failed)))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
