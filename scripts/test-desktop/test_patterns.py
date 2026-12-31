#!/usr/bin/env python3
"""Page habits that live sites cannot be used to test, on pages of our own, in
real Chrome with the real daemon: saving after all kinds of sign-up, signing in
with a provider, where the list is drawn, and generated passwords.

    cargo build -p voult-browser-host -p voultd -p voult-app && (cd apps/extension && npm run build:test)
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


def forgot():
    """A refused sign-in with a way out."""
    return failed_login(True) + ('<a id="forgot" href="/recover">Forgot password?</a> '
                                 '<a id="help" href="/done">Help centre</a>')


def recover():
    return ('<title>Reset your password</title><h1>Reset your password</h1><form action="/done">%s'
            '<button id="go">Send link</button></form><a id="home" href="/done">Home</a>') % EMAIL


def shadow_form():
    """The whole form is in a shadow root, which `submit` does not leave."""
    return """<x-signup></x-signup><script>
customElements.define('x-signup', class extends HTMLElement { connectedCallback() {
  const root = this.attachShadow({mode: 'closed'});
  root.innerHTML = `<h1>Create your account</h1><form>%s%s<button>Create account</button></form>`;
  window.parts = {u: root.querySelector('#email'), p: root.querySelector('#p')};
  root.querySelector('form').onsubmit = (e) => { e.preventDefault(); this.remove();
    document.body.insertAdjacentHTML('beforeend', '<p id="in">Welcome</p>'); };
}});
</script>""" % (EMAIL, NEWPASS)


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


def server_login(refused):
    """No script at all: a refusal is the same page again, with a sentence."""
    error = '<p role="alert" id="err">Wrong email or password.</p>' if refused else ""
    return post_form("/server-login", LOGINMAIL + CURPASS + error, "Sign in", "Sign in")


def registered():
    return post_form("/server-login", LOGINMAIL + CURPASS, "Log in", "Log in").replace(
        "<h1>Log in</h1>", "<h1>Log in</h1><p>Account created. Please log in.</p>")


# A provider that signs in without leaving: the page only draws itself anew.
SIGNED_IN = "root.innerHTML = '<main><h2>Hello</h2><p>Your projects</p></main>'"


def framed_google():
    """The provider's own button, in the provider's frame, wrapped as theirs is."""
    frame = ('<div><div><iframe id="g" src="https://accounts.google.com:{port}/gsi/button" title="Sign in" '
             'style="width:260px;height:44px;border:0"></iframe></div></div>')
    return social(frame, '<p id="blank" style="margin-top:200px;height:100px">Terms apply.</p>'
                  "<script>addEventListener('message', () => setTimeout(() => %s, 500));</script>" % SIGNED_IN,
                  "Log in to Store")


def gsi_button():
    return ('<style>body{margin:0;padding:0}</style><button type="button" style="width:100%;height:44px" '
            "onclick=\"parent.postMessage('in', '*')\">Sign in with Google</button>")


def led_link():
    link = '<p>Or sign up with</p><a id="g" style="cursor:pointer;color:#06c">Google</a>'
    return social(link, '<p id="blank" style="margin-top:200px;height:100px">Terms apply.</p>'
                  "<script>g.onclick = () => setTimeout(() => %s, 500);</script>" % SIGNED_IN,
                  "Create your account")


def late_buttons():
    """A dialog with the buttons, drawn long after the page and closed again."""
    return """<h1>Log in to Store</h1><div id="box"></div><script>
const show = () => box.innerHTML = '<button type="button" id="g">Continue with Google</button>';
const hide = () => box.innerHTML = '';
</script>"""


def below_fold():
    google = '<button type="button" class="btn social" id="g">%s<span>Continue with Google</span></button>' % GLYPH
    github = '<button type="button" class="btn social" id="gh">%s<span>Continue with GitHub</span></button>' % GLYPH
    return ('<h1>Log in to Store</h1><p id="blank" style="height:100px">Welcome to Store.</p>'
            '<div style="height:1800px"></div><div style="display:flex;gap:8px">%s%s</div>'
            '<p id="terms" style="height:100px">By continuing you agree to the terms.</p>'
            '<div style="height:900px"></div>') % (google, github)


def div_modal():
    """A modal that is only a box, closed by the page's own Escape."""
    return """<main><h1>Store</h1><button id="open">Log in</button></main>
<div id="d" style="display:none;position:fixed;inset:0;background:#0006">
<form id="f" style="background:#fff;margin:60px auto;padding:20px;width:300px"><h2>Log in</h2>%s%s<button id="go">Log in</button></form></div>
<script>document.getElementById('open').onclick = () => d.style.display = 'block';
f.onsubmit = (e) => e.preventDefault();
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') d.style.display = 'none'; });</script>""" % (LOGINMAIL, CURPASS)


def hidden_step(kind):
    """The password step waits in the page, out of the user's sight."""
    password, box = CURPASS, '<div id="box" style="height:0;overflow:hidden">'
    if kind == "aside":
        password = CURPASS.replace("<input ", '<input tabindex="-1" ')
        box = '<div id="box" aria-hidden="true" style="position:absolute;left:520px;top:80px">'
    return ('<div class="card"><h1>Sign in</h1><form id="f">%s%s%s</div><button id="go">Next</button></form></div>'
            "<script>f.onsubmit = (e) => { e.preventDefault(); box.removeAttribute('style');"
            "box.removeAttribute('aria-hidden'); p.tabIndex = 0; };</script>") % (LOGINMAIL, box, password)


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
        "/forgot": forgot, "/recover": recover, "/shadow-form": shadow_form,
        "/registered": registered, "/oauth/frame": framed_google, "/oauth/led": led_link,
        "/oauth/below": below_fold, "/oauth/late": late_buttons, "/div-modal": div_modal,
        "/step/clipped": lambda: hidden_step("clipped"), "/step/aside": lambda: hidden_step("aside"),
        "/oauth/fields": lambda: fields_and_button(True), "/oauth/nobutton": lambda: fields_and_button(False),
    }
    if path in fixed:
        return fixed[path]()
    if path == "/gsi/button" and host == "accounts.google.com":
        return gsi_button()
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
        elif path == "/server-login" and self.command == "POST" and parse_qs(body.decode())["password"] == [RIGHT]:
            status = 303
            headers["location"] = "/home"
        else:
            page = (server_login(self.command == "POST") if path == "/server-login"
                    else render(host, path, query))
            data = ('<!doctype html><html><head><meta charset=utf-8><title>%s</title>%s</head><body>%s</body></html>'
                    % ("Store", CSS, page.replace("{port}", port))).encode()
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
    """While the page still asks who the user is, it may just have refused them."""
    problems = Problems(w, "failed_login")

    def refused_then_right(path, done, refused):
        w.seed()
        w.tab.go(w.url(path))
        enter(w.tab, "#u", USER)
        enter(w.tab, "#p", "first-try-pw-1")
        w.tab.click("#go")
        wait(lambda: w.tab.js(refused), what="refused")
        no_card(w.tab, 4)
        enter(w.tab, "#u", USER)
        enter(w.tab, "#p", RIGHT)
        w.tab.click("#go")
        path_is(w.tab, done)
        save_card(w, password=RIGHT, shot="failed" + path.split("?")[0].replace("/", "-"))

    script = "window.err && err.textContent"
    problems.case("with_form", lambda: refused_then_right("/failed?form", "/welcome", script))
    problems.case("no_form", lambda: refused_then_right("/failed", "/welcome", script))
    problems.case("server_rendered", lambda: refused_then_right(
        "/server-login", "/home", "document.readyState === 'complete' && !!document.getElementById('err')"))
    problems.done()


def test_gave_up(w):
    """The password was wrong and the user goes elsewhere: nothing to save."""
    problems = Problems(w, "gave_up")

    def run(link, path, submit=True):
        w.seed()
        w.tab.go(w.url("/forgot"))
        enter(w.tab, "#u", USER)
        enter(w.tab, "#p", "wrong-try-pw-1")
        if submit:
            w.tab.click("#go")
            wait(lambda: w.tab.js("err.textContent"), what="refused")
        w.tab.click(link)
        path_is(w.tab, path)
        no_card(w.tab)
        if path == "/recover":
            w.tab.click("#home")
            path_is(w.tab, "/done")
            no_card(w.tab)
        assert not w.items()

    problems.case("forgot", lambda: run("#forgot", "/recover"))
    problems.case("forgot_unsent", lambda: run("#forgot", "/recover", submit=False))
    problems.case("help", lambda: run("#help", "/done"))
    problems.done()


def test_generated_kept(w):
    """Leaving without pressing anything: the new password is known nowhere else."""
    w.tab.go(w.url("/spa"))
    enter(w.tab, "#email", USER)
    value, _ = generate(w)
    time.sleep(0.3)
    w.tab.go(w.url("/done"))
    save_card(w, password=value, shot="generated-kept")


def test_shadow_form(w):
    w.tab.go(w.url("/shadow-form"))
    for part, text in (("u", USER), ("p", PW)):
        tap(w.tab, "parts." + part)
        w.tab.cdp("Input.insertText", {"text": text})
        time.sleep(0.25)
    w.tab.key("Enter", 13)
    wait(lambda: w.tab.js("!!document.getElementById('in')"), what="signed up")
    save_card(w, shot="shadow-form")


def test_popup_pending(w):
    """The toolbar popup offers it too, for when a page cannot show the card."""
    w.seed(w.login("other@example.com", "other-pw-1"))
    w.tab.go(w.url("/spa"))
    fill_in(w.tab)
    w.tab.click("#go")
    w.tab.see(SAVE)
    popup = w.action_popup()
    popup.shows(SAVE)
    popup.shows(USER)
    popup.shot("patterns-popup-pending")
    popup.press_dom("Save")
    wait(lambda: (USER, PW) in [(i["username"], i["password"]) for i in w.items()], what="saved")
    wait(lambda: SAVE not in w.tab.ui(), what="the card in the page gone")


def test_signup_to_login(w):
    """A sign-up may well end on the sign-in form; it was not refused."""
    w.tab.go(w.url("/signup?to=/registered"))
    fill_in(w.tab)
    w.tab.click("#go")
    path_is(w.tab, "/registered")
    assert "Account created" in w.tab.js("document.body.innerText")
    save_card(w, shot="registered")


def test_worker_stopped(w):
    """Chrome may stop the worker under an open card, which forgets the login."""
    problems = Problems(w, "worker_stopped")

    def open_card():
        w.seed()
        w.tab.go(w.url("/spa"))
        fill_in(w.tab)
        w.tab.click("#go")
        w.tab.see(SAVE)
        te.stop_worker(w)

    def save():
        open_card()
        w.tab.press("Save")
        w.tab.see("There is nothing to save any more.")
        assert not w.items(), "saved %r" % w.items()

    def never():
        open_card()
        w.tab.press("More options")
        w.tab.press("Never for this site")
        wait(lambda: w.seen("never"), what="never sent after a restart")
        no_card(w.tab, 2)
        w.tab.go(w.url("/spa"))
        fill_in(w.tab)
        w.tab.click("#go")
        path_is(w.tab, "/welcome")
        no_card(w.tab)
        assert not w.items()

    problems.case("save", save)
    problems.case("never", never)
    problems.done()


def test_card_stays(w):
    w.tab.go(w.url("/spa"))
    fill_in(w.tab)
    w.tab.click("#go")
    w.tab.press("Choose folder")
    w.tab.press("Work")

    def card():
        return [n["backendNodeId"] for n in ours(w.tab, role="dialog")]

    first = card()
    assert len(first) == 1, "cards %r" % first
    w.tab.js("""(() => { let n = 0; setInterval(() => {
      history.replaceState({n: ++n}, '', '/welcome?tick=' + n);
      document.body.innerHTML = '<main><h2>Welcome</h2><p>tick ' + n + '</p></main>';
    }, 500); })()""")
    end = time.time() + 20
    while time.time() < end:
        assert card() == first and SAVE in w.tab.ui(), "the card changed: %r %r" % (card(), w.tab.ui())
        time.sleep(1)
    assert "Work" in w.tab.ui(), "folder forgotten: %r" % w.tab.ui()
    w.tab.shot("patterns-card-stays")
    save_card(w)
    assert w.items()[0]["folder"] == w.folders["Work"], "filed in %r" % w.items()[0]["folder"]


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


def ringed(w, element="g"):
    """The ring is up and around the site's button."""
    ring = wait(lambda: our_rect(w.tab, cls="ring"), what="ring")
    time.sleep(0.8)  # the page may still be scrolling to it
    ring, button = our_rect(w.tab, cls="ring"), page_rect(w.tab, element)
    assert ring and ring[0] <= button[0] and ring[1] <= button[1] and ring[2] >= button[2] and ring[3] >= button[3] \
        and ring[2] - ring[0] <= button[2] - button[0] + 20 and ring[3] - ring[1] <= button[3] - button[1] + 20, \
        "ring %r, button %r" % (ring, button)


def the_offer(tab):
    return our_rect(tab, aria_label="Voult: saved sign-ins")


def in_corner(tab):
    rect, width = the_offer(tab), tab.js("document.documentElement.clientWidth")
    assert rect and abs(rect[1] - 16) < 1 and 0 <= width - rect[2] <= 32, "offer at %r of %r" % (rect, width)


def test_offer(w):
    """Opening the page is enough: nothing is clicked or typed before it shows."""
    problems = Problems(w, "offer")

    def shows():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/buttons"))
        w.tab.see("Sign in with Google")
        in_corner(w.tab)
        w.tab.shot("patterns-offer")
        time.sleep(3)  # it stays
        before = w.tab.js("[g.getAttribute('style'), g.outerHTML]")
        w.tab.press("Sign in with Google")
        ringed(w)
        w.tab.shot("patterns-ring")
        assert the_offer(w.tab) is None, "still open"
        assert w.tab.js("window.clicked === undefined"), "Voult clicked the site's button"
        assert w.tab.js("[g.getAttribute('style'), g.outerHTML]") == before, "the page's element was changed"
        w.tab.click("#g")
        wait(lambda: w.tab.js("window.clicked") == 1, what="the real click reaches the button")
        wait(lambda: our_rect(w.tab, cls="ring") is None, what="ring cleared")
        no_card(w.tab, 2)

    def closed():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/buttons"))
        w.tab.see("Sign in with Google")
        w.tab.press("Close")
        w.tab.js("document.body.append('later')")
        w.tab.click("#blank")
        no_card(w.tab, 3)

    def others():
        """A password login waits for its field, and another provider has no button here."""
        w.seed(w.login(), {"url": w.origin(), "sso": [{"provider": "slack", "account": "sam"}], "title": "Shop"})
        for path in ("/oauth/fields", "/oauth/buttons", "/failed?form"):
            w.tab.go(w.url(path))
            no_card(w.tab, 3)

    def beside_password():
        w.seed(w.login(), sso_login(w))
        w.tab.go(w.url("/oauth/fields"))
        w.tab.see("Sign in with Google")
        in_corner(w.tab)
        assert "sam@example.com" not in w.tab.ui(), "a password login on load: %r" % w.tab.ui()
        w.tab.click("#u")
        wait(lambda: the_list(w.tab), what="the list under the field")
        w.tab.see("sam@example.com")
        assert len([r for r in rows(w.tab) if "Google" in r]) == 1, "shown twice: %r" % rows(w.tab)
        w.tab.shot("patterns-offer-and-list")
        w.tab.key("Escape", 27)
        w.tab.press("Close")
        w.tab.click("#u")  # closed in the corner, it is still under the field
        wait(lambda: len(rows(w.tab)) == 2, what="both in the list, have %r" % rows(w.tab))

    def lock():
        w.seed(sso_login(w), state="locked")
        w.tab.go(w.url("/oauth/buttons"))
        no_card(w.tab, 3)
        w.set_state("unlocked")
        w.tab.see("Sign in with Google")
        w.set_state("locked")
        no_card_soon(w.tab)

    def drawn_late():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/late"))
        no_card(w.tab, 6)
        w.tab.js("show()")
        w.tab.see("Sign in with Google")
        w.tab.js("hide()")
        no_card_soon(w.tab)

    for name, run in (("others", others), ("closed", closed), ("shows", shows),
                      ("beside_password", beside_password), ("lock", lock), ("drawn_late", drawn_late)):
        problems.case(name, run)
    problems.done()


def no_card_soon(tab):
    wait(lambda: tab.ui() == "", 5, "gone")
    no_card(tab, 1.5)


def test_field_offer(w):
    problems = Problems(w, "field_offer")

    def ring():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/fields"))
        w.tab.see("Sign in with Google")
        w.tab.press("Close")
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


def rows(tab):
    """The rows of our list, top to bottom."""
    return [" ".join(te.text_of(n).split()) for n in ours(tab, cls="row")]


def signed_in_card(w):
    w.tab.see("Signed in with Google?")
    w.tab.press("Save")
    saved_sso(w, "google")


def test_frame_button(w):
    problems = Problems(w, "frame_button")

    def unsaved():
        w.seed()
        w.tab.go(w.url("/oauth/frame"))
        tap(w.tab, "g")
        wait(lambda: "Hello" in w.tab.js("document.body.innerText"), what="signed in")
        signed_in_card(w)
        w.tab.shot("patterns-frame-saved")

    def pointed_at():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/frame"))
        w.tab.press("Sign in with Google")
        ringed(w)
        w.tab.shot("patterns-frame-ring")
        assert not w.seen("check_sso"), "noticed a click before there was one"
        tap(w.tab, "g")
        wait(lambda: our_rect(w.tab, cls="ring") is None, 3, "ring cleared")
        wait(lambda: "Hello" in w.tab.js("document.body.innerText"), what="signed in")
        # Saved already, so no card: that the daemon is asked shows the click.
        wait(lambda: w.seen("check_sso"), what="the click in the frame was noticed")
        no_card(w.tab, 2)

    problems.case("click", unsaved)
    problems.case("pick_then_click", pointed_at)
    problems.done()


def test_modal_escape(w):
    problems = Problems(w, "modal_escape")

    def run(path, is_open):
        w.seed(w.login())
        w.tab.go(w.url(path))
        w.tab.click("#open")
        time.sleep(0.4)
        w.tab.click("#u")
        wait(lambda: the_list(w.tab), what="list")
        time.sleep(0.4)
        w.tab.key("Escape", 27)
        wait(lambda: the_list(w.tab) is None, 3, "list closed")
        time.sleep(0.6)
        assert w.tab.js(is_open), "the first Escape closed the site's modal too"
        w.tab.key("Escape", 27)
        wait(lambda: not w.tab.js(is_open), 3, "the second Escape did not reach the site")

    problems.case("dialog", lambda: run("/modal-login", "d.open"))
    problems.case("div", lambda: run("/div-modal", "d.style.display === 'block'"))
    problems.done()


def test_below_fold(w):
    """Both providers at once, and the page scrolls to the one picked."""
    github = {"url": w.origin(), "sso": [{"provider": "github", "account": "octo-sam"}], "title": "Shop GitHub"}
    w.seed(sso_login(w), github)
    for label, element in (("Sign in with Google", "g"), ("Sign in with GitHub", "gh")):
        w.tab.go(w.url("/oauth/below"))
        assert page_rect(w.tab, "g")[1] > 1900, "the button is not below the fold"
        wait(lambda: len(rows(w.tab)) == 2, what="both providers, have %r" % rows(w.tab))
        in_corner(w.tab)
        w.tab.shot("patterns-below-fold")
        assert w.tab.js("scrollY") == 0, "scrolled by itself"
        w.tab.press(label)
        ringed(w, element)
        at = page_rect(w.tab, element)
        assert 0 <= at[1] and at[3] <= w.tab.js("innerHeight"), "not in view: %r" % (at,)
        w.tab.shot("patterns-below-ring-" + element)


def test_led_link(w):
    problems = Problems(w, "led_link")

    def pointed_at():
        w.seed(sso_login(w))
        w.tab.go(w.url("/oauth/led"))
        w.tab.press("Sign in with Google")
        ringed(w)
        w.tab.shot("patterns-led-ring")

    def noticed():
        w.seed()
        w.tab.go(w.url("/oauth/led"))
        w.tab.click("#g")
        signed_in_card(w)

    problems.case("ring", pointed_at)
    problems.case("click", noticed)
    problems.done()


def test_hidden_step(w):
    problems = Problems(w, "hidden_step")
    passwords = {"sam@example.com": te.SECRET, "alex@example.com": "alex-pw-333"}

    def run(kind):
        w.seed(*[w.login(name, password) for name, password in passwords.items()])
        w.tab.go(w.url("/step/" + kind))
        w.tab.click("#u")
        wait(lambda: len(rows(w.tab)) == 2, what="both logins")
        # The second one, so that being first later is because it was picked.
        name = next(n for n in passwords if n in rows(w.tab)[1])
        w.tab.press(name)
        wait(lambda: w.tab.value("#u") == name, what="user name filled")
        time.sleep(1)
        assert w.tab.value("#p") == "", "the hidden field was filled"
        assert not w.seen("fill"), "the password was asked for"
        w.tab.click("#go")
        time.sleep(0.6)
        w.tab.click("#p")
        wait(lambda: len(rows(w.tab)) == 2, what="the list on the revealed field")
        assert name in rows(w.tab)[0], "picked %s, listed %r" % (name, rows(w.tab))
        w.tab.shot("patterns-hidden-step-" + kind)
        w.tab.press(name)
        wait(lambda: w.tab.value("#p") == passwords[name], what="password filled")
        assert w.tab.value("#u") == name

    problems.case("clipped", lambda: run("clipped"))
    problems.case("aside", lambda: run("aside"))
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
                     VOULT_DATA_DIR=os.path.join(d.root, "data"), VOULT_LOG_LEVEL="debug",
                     VOULT_ALLOW_CONTROLLED_BROWSER="1")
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
