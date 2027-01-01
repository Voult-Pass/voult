// Runs in the page. `closed` are the closed shadow roots, which script cannot
// find but the debugger can; with them one walk sees the whole document. Keys
// have to come out the same in `survey` and `check`, so both use this.
function (mode, arg, ...closed) {
  const byHost = new Map(closed.map((r) => [r.host, r]));
  const all = [], depth = new Map();
  (function walk(root, shadow) {
    for (const el of root.querySelectorAll('*')) {
      if (all.length > 40000) return;
      all.push(el);
      if (shadow) depth.set(el, shadow);
      const s = el.shadowRoot || byHost.get(el);
      // Our own UI is not part of the page.
      if (s && !(el.popover === 'manual' && s.querySelector('.surface,.ring'))) walk(s, el.shadowRoot ? 'open' : 'closed');
    }
  })(document, null);
  const cut = (v, n = 200) => String(v ?? '').replace(/\s+/g, ' ').trim().slice(0, n);
  // Generated parts of names differ on every load.
  const stable = (v) => cut(v, 80)
    .replace(/:r[0-9a-z]+:|«r[0-9a-z]+»|_r_[0-9a-z]+_/gi, '#')
    .replace(/\b(?=[A-Za-z0-9]*\d)(?=[A-Za-z0-9]*[A-Za-z])[A-Za-z0-9]{10,}\b/g, '#')
    .replace(/[0-9a-f]{8,}|\d{2,}/gi, '#');
  const counts = new Map();
  const keyed = (base) => {
    const n = (counts.get(base) || 0) + 1;
    counts.set(base, n);
    return n > 1 ? base + '#' + n : base;
  };
  const seen = (el) => {
    const r = el.getBoundingClientRect();
    return r.width >= 2 && r.height >= 2 && r.right + scrollX > 0 && r.bottom + scrollY > 0 &&
      el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  };
  const rect = (el) => {
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) };
  };
  const up = (el) => el.parentElement || el.getRootNode().host || null;
  const inside = (el, selector) => {
    for (let n = el; n; n = up(n)) if (n.matches(selector)) return n;
    return null;
  };
  const TEXT = ['text', 'email', 'password', 'tel', 'number', 'search', 'url'];
  const inputs = all.filter((el) => el.localName === 'input' && TEXT.includes(el.type)).map((el) => ({
    el,
    key: keyed(['input', el.getAttribute('type'), el.getAttribute('name'), el.id,
      el.getAttribute('autocomplete'), el.getAttribute('placeholder')].map(stable).join('|')),
  }));
  const CLICK = 'button, a[href], [role=button], [role=link], input[type=button], input[type=submit]';
  const clickables = all.filter((el) => el.matches(CLICK));
  const nameOf = (el) => cut(el.innerText || el.value || el.getAttribute('aria-label') || el.title, 120);
  const hrefOf = (el) => {
    try { const u = new URL(el.href, location.href); return u.host + u.pathname; } catch { return ''; }
  };
  const providersIn = (el) => {
    const imgs = [...el.querySelectorAll('img[alt], svg title')].map((i) => i.getAttribute('alt') || i.textContent);
    const words = [el.innerText, el.value, el.getAttribute('aria-label'), el.title, ...imgs].map((v) => cut(v, 160)).join(' | ');
    let link = '';
    if (el.href) {
      try {
        const u = new URL(el.href, location.href);
        // A site's links to itself name the site, not a provider.
        if (u.host !== location.host) link = u.host + u.pathname;
        else if (/auth|sso|login|signin|connect|session/i.test(u.pathname)) link = u.pathname + u.search;
      } catch { /* not an address */ }
    }
    const raw = `${words} ${el.getAttribute('class') || ''} ${el.id} ${el.getAttribute('data-testid') || ''} ${link}`;
    const tokens = new Set([...raw.toLowerCase().split(/[^a-z]+/),
      ...raw.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase().split(/[^a-z]+/)]);
    const low = raw.toLowerCase();
    const found = ['google', 'github', 'microsoft', 'facebook', 'twitter', 'linkedin', 'gitlab', 'bitbucket',
      'discord', 'amazon'].filter((p) => low.includes(p));
    found.push(...['apple', 'slack', 'sso'].filter((p) => tokens.has(p)));
    if (/(with|via|using) x\b/i.test(words) || /\/\/(x|twitter)\.com\/i\/oauth|api\.twitter\.com\/oauth/.test(el.href || '')) found.push('x');
    return found;
  };
  const buttons = clickables.map((el) => ({
    el,
    key: keyed(['button', el.localName, stable(el.id), stable(el.getAttribute('data-testid')),
      stable(el.getAttribute('aria-label')), stable(nameOf(el).slice(0, 60)), stable(el.title),
      el.href ? stable(hrefOf(el)) : ''].join('|')),
  }));

  // Some sites serve one of several pages at random: the same field or button
  // then keeps its name or id and little else.
  if (mode === 'alike') {
    const list = arg.startsWith('input|') ? inputs : buttons;
    if (list.some((i) => i.key === arg)) return arg;
    const part = (key) => key.split('|').slice(1, 3).join('|');
    const same = arg.split('|')[2] ? list.filter((i) => part(i.key) === part(arg)) : [];
    return same.length === 1 ? same[0].key : arg;
  }
  if (mode === 'input') return inputs.find((i) => i.key === arg)?.el ?? null;
  if (mode === 'button') {
    if (!arg.startsWith('iframe ')) return buttons.find((b) => b.key === arg)?.el ?? null;
    return all.find((el) => el.localName === 'iframe' && seen(el) && el.src.includes(arg.slice(7))) ?? null;
  }
  // Without boxes: a site may copy what is typed into hidden twins of its own.
  if (mode === 'undrawn') return inputs.filter((i) => i.el.getBoundingClientRect().width < 2).map((i) => i.key);
  if (mode === 'values') return Object.fromEntries(inputs.map((i) => [i.key, i.el.value]));
  if (mode === 'clear') { for (const i of inputs) if (i.el.value === arg[0] || i.el.value === arg[1]) i.el.value = ''; return true; }
  // A button that could send something off is never pressed.
  const risky = (el) => {
    const form = inside(el, 'form');
    if (!form) return false;
    const fields = 'input:not([type=hidden]):not([type=checkbox]):not([type=radio]):not([type=submit]):not([type=button])';
    return !!form.querySelector('input[type=password]') || (el.type === 'submit' && !!form.querySelector(fields));
  };
  if (mode === 'open') {
    const want = arg.toLowerCase();
    const named = clickables.filter((el) => seen(el) && !risky(el));
    return named.find((el) => nameOf(el).toLowerCase() === want) ??
      named.find((el) => nameOf(el).toLowerCase().includes(want)) ?? null;
  }
  if (mode === 'banner') {
    // Refusing first; accepting only when there is no other way.
    const texts = ['reject all', 'reject all cookies', 'reject', 'necessary only', 'only necessary',
      'necessary cookies only', 'use necessary cookies only', 'only necessary cookies', 'essential only',
      'only essential', 'allow essential cookies', 'accept only essential cookies', 'decline', 'decline all',
      'decline optional cookies', 'deny', 'deny all', 'refuse all', 'alle ablehnen', 'ablehnen', 'tout refuser',
      'continuer sans accepter', 'odrzuć', 'rechazar todas', 'accept', 'accept all', 'accept all cookies',
      'accept cookies', 'allow all', 'allow all cookies', 'i agree', 'agree', 'got it', 'alle akzeptieren',
      'zustimmen und weiter'];
    const banner = (el) => {
      for (let n = el, i = 0; n && i < 12; n = up(n), i++) {
        const t = n.textContent || '';
        if (t.length < 6000 && /cookie|consent|gdpr|datenschutz|données|tracking|privacy/i.test(t)) return true;
      }
      return false;
    };
    const fields = (el) => inside(el, 'form')?.querySelector('input[type=password], input[type=email], input[type=text]');
    const fit = clickables.filter((el) => seen(el) && !fields(el) && banner(el))
      .map((el) => [texts.indexOf(nameOf(el).toLowerCase().replace(/[.!→]+$/, '').trim()), el])
      .filter(([i]) => i >= 0).sort((a, b) => a[0] - b[0]);
    return fit[0]?.[1] ?? null;
  }

  // mode === 'survey'
  const label = (el) => {
    const by = (el.getAttribute('aria-labelledby') || '').split(/\s+/)
      .map((id) => id && el.getRootNode().getElementById?.(id)?.textContent).filter(Boolean);
    return cut([...[...(el.labels || [])].map((l) => l.innerText), el.getAttribute('aria-label'), ...by]
      .filter(Boolean).join(' | '));
  };
  const attrs = (el) => Object.fromEntries([...el.attributes].filter((a) => a.name !== 'value' && a.name !== 'style')
    .slice(0, 40).map((a) => [a.name, a.value.slice(0, 200)]));
  const shown = inputs.filter((i) => seen(i.el) && !i.el.disabled);
  const scopes = new Set();
  for (const { el } of shown) {
    let scope = inside(el, 'form');
    if (!scope) { scope = el; for (let i = 0; i < 4 && up(scope) && up(scope) !== document.body; i++) scope = up(scope); }
    scopes.add(scope);
  }
  const frames = all.filter((el) => el.localName === 'iframe').map((el) => {
    let url = null;
    try { url = el.src ? new URL(el.src, location.href) : null; } catch { /* not an address */ }
    let own = null;
    try { own = el.contentDocument?.querySelectorAll('input:not([type=hidden])').length ?? null; } catch { /* another origin */ }
    const provider = url && Object.entries({ google: /accounts\.google\.com/, apple: /appleid\.(cdn-)?apple/,
      microsoft: /login\.microsoftonline|login\.live/, facebook: /facebook\.com\/.*login/, github: /github\.com\/login/ })
      .find(([, re]) => re.test(url.host + url.pathname))?.[0];
    return { src_origin: url ? url.origin : null, src_path: url ? url.pathname.slice(0, 120) : null,
      cross_origin: !!url && url.origin !== location.origin, inputs: own, provider: provider || null,
      title: cut(el.title, 80), visible: seen(el), rect: rect(el),
      key: url ? 'iframe ' + url.host + url.pathname.slice(0, 80) : null };
  }).slice(0, 40);
  return {
    url: location.href, title: cut(document.title),
    body: cut(document.body?.innerText, 3000),
    inputs: shown.slice(0, 40).map(({ el, key }) => ({
      key, type: el.type, attrs: attrs(el), label: label(el), rect: rect(el),
      shadow: depth.get(el) || null, form: !!inside(el, 'form'),
    })),
    buttons: buttons.filter((b) => seen(b.el)).map((b) => ({ ...b, providers: providersIn(b.el) }))
      .filter((b) => b.providers.length).slice(0, 60).map(({ el, key, providers }) => ({
        key, providers, tag: el.localName, text: nameOf(el), aria: cut(el.getAttribute('aria-label')),
        title: cut(el.title), href: el.href ? cut(el.href) : '', rect: rect(el), shadow: depth.get(el) || null,
      })),
    frames,
    form_text: [...scopes].map((s) => cut(s.innerText, 1500)).join(' || ').slice(0, 1500),
  };
}
