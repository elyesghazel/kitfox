// kitfox page runtime. Evaluated in an isolated sandbox: it shares the DOM with the page
// but none of its JavaScript globals, so page scripts cannot see the ref map or tamper with it.
(() => {
  if (globalThis.__kfrt) return;
  const HOST_ID = '__kf_host';
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'TITLE', 'OPTION', 'DATALIST']);
  const INLINE = new Set(['inline', 'inline-block', 'inline-flex', 'inline-grid', 'inline-table', 'contents', 'ruby', 'table-cell']);
  const ROLES = new Set(['button', 'link', 'checkbox', 'radio', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio',
    'switch', 'option', 'combobox', 'textbox', 'searchbox', 'slider', 'spinbutton', 'treeitem']);
  const INTERACTIVE_SEL = 'a,button,input,select,textarea,summary,[role],[onclick],[tabindex],[contenteditable]';
  const MAX_NODES = 60000;

  const ws = (s) => (s || '').replace(/\s+/g, ' ').trim();
  const cap = (s, n) => (s.length > n ? s.slice(0, n - 1) + '…' : s);

  function roleOf(el, st, parentPointer) {
    const ar = (el.getAttribute('role') || '').trim().split(/\s+/)[0];
    if (ar && ROLES.has(ar)) return ar;
    switch (el.tagName) {
      case 'A': if (el.hasAttribute('href')) return 'link'; break;
      case 'BUTTON': return 'button';
      case 'INPUT': {
        const t = (el.type || 'text').toLowerCase();
        if (t === 'hidden') return null;
        if (t === 'button' || t === 'submit' || t === 'reset' || t === 'image') return 'button';
        if (t === 'checkbox' || t === 'radio') return t;
        if (t === 'range') return 'slider';
        if (t === 'file') return 'file';
        if (t === 'search') return 'searchbox';
        return 'textbox';
      }
      case 'SELECT': return el.multiple ? 'listbox' : 'combobox';
      case 'TEXTAREA': return 'textbox';
      case 'SUMMARY': return 'button';
      case 'LABEL': return null;
    }
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return 'textbox';
    // Script-driven controls: the outermost element that shows a pointer cursor.
    if (st.cursor === 'pointer' && !parentPointer) return 'clickable';
    return null;
  }

  function nameOf(el) {
    let n = '';
    const lb = el.getAttribute('aria-labelledby');
    if (lb) n = lb.split(/\s+/).map((id) => { const e = document.getElementById(id); return e ? e.textContent : ''; }).join(' ');
    if (!ws(n)) n = el.getAttribute('aria-label') || '';
    const tag = el.tagName;
    const field = tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA';
    if (!ws(n) && field && el.labels && el.labels.length) n = Array.from(el.labels).map((l) => l.innerText).join(' ');
    if (!ws(n) && tag === 'INPUT') {
      const t = (el.type || '').toLowerCase();
      if (t === 'button' || t === 'submit' || t === 'reset') n = el.value || (t === 'submit' ? 'Submit' : t === 'reset' ? 'Reset' : '');
      if (t === 'image') n = el.alt || '';
    }
    if (!ws(n) && !field) n = el.innerText || '';
    if (!ws(n) && el.querySelector) { const img = el.querySelector('img[alt]'); if (img) n = img.alt; }
    if (!ws(n)) n = el.getAttribute('placeholder') || el.getAttribute('title') || '';
    if (!ws(n) && el.querySelector) { const t = el.querySelector('svg title'); if (t) n = t.textContent; }
    return cap(ws(n), 100);
  }

  function shortHref(el) {
    const raw = el.getAttribute('href') || '';
    if (/^\s*javascript:/i.test(raw)) return 'javascript:';
    try {
      const u = new URL(el.href, location.href);
      if (u.origin === location.origin) {
        if (u.pathname === location.pathname && u.search === location.search && u.hash) return u.hash;
        return cap(u.pathname + u.search + u.hash, 140);
      }
      // other sites: query strings are mostly tracking noise
      if (!curOpts.hrefs && u.search) return cap(u.origin + u.pathname, 100) + '?…';
      return cap(u.href, 140);
    } catch (e) { return cap(raw, 140); }
  }

  let curOpts = {};
  const normName = (s) => { try { s = decodeURIComponent(s); } catch (e) { /* keep raw */ } return s.toLowerCase().replace(/[_\s-]+/g, ' ').trim(); };

  // An href that only repeats the link text (`"Life cycle" -> #Life_cycle`, `"Tokyo" -> /wiki/Tokyo`)
  // or points at the current page adds tokens but no information.
  function redundantHref(h, name) {
    if (curOpts.hrefs) return false;
    if (h === location.pathname + location.search) return true;
    const last = h.startsWith('#') ? h.slice(1) : h.split(/[?#]/)[0].split('/').filter(Boolean).pop() || '';
    return !!name && normName(last) === normName(name);
  }

  function info(el, role) {
    const o = { role, name: nameOf(el) };
    const tag = el.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA') {
      const t = (el.type || 'text').toLowerCase();
      if (t === 'checkbox' || t === 'radio') o.checked = el.checked;
      else if (t === 'password') { o.type = 'password'; if (el.value) o.value = '***'; }
      else if (role === 'textbox' || role === 'searchbox' || role === 'slider') {
        if (el.value) o.value = cap(el.value, 200);
        if (tag === 'INPUT' && t !== 'text' && t !== 'search' && t !== 'range') o.type = t;
        if (!o.value && el.placeholder && el.placeholder !== o.name) o.placeholder = cap(ws(el.placeholder), 60);
      }
    } else if (tag === 'SELECT') {
      o.value = Array.from(el.selectedOptions).map((x) => ws(x.text)).join(', ');
      const opts = Array.from(el.options).map((x) => ws(x.text));
      o.options = opts.slice(0, 12);
      if (opts.length > 12) o.more = opts.length - 12;
    } else if (role === 'textbox' && el.isContentEditable) {
      const v = ws(el.innerText);
      if (v) o.value = cap(v, 200);
    }
    const a = (k) => el.getAttribute(k);
    if (a('aria-checked')) o.checked = a('aria-checked') === 'mixed' ? 'mixed' : a('aria-checked') === 'true';
    const states = [];
    if (el.disabled || a('aria-disabled') === 'true') states.push('disabled');
    if (a('aria-expanded')) states.push(a('aria-expanded') === 'true' ? 'expanded' : 'collapsed');
    if (tag === 'SUMMARY' && el.parentElement && el.parentElement.tagName === 'DETAILS') states.push(el.parentElement.open ? 'expanded' : 'collapsed');
    if (a('aria-selected') === 'true') states.push('selected');
    if (a('aria-pressed') === 'true') states.push('pressed');
    if (el.required) states.push('required');
    if (el.readOnly && (tag === 'INPUT' || tag === 'TEXTAREA')) states.push('readonly');
    if (document.activeElement === el) states.push('focused');
    if (states.length) o.states = states;
    if (role === 'link') { const h = shortHref(el); if (!redundantHref(h, o.name)) o.href = h; }
    return o;
  }

  function kindOf(el) {
    const t = el.tagName;
    if (/^H[1-6]$/.test(t)) return 'h' + t[1];
    if (el.getAttribute('role') === 'heading') return 'h' + Math.min(6, Math.max(1, +(el.getAttribute('aria-level') || 2)));
    if (t === 'LI') return 'li';
    return null;
  }

  function childrenOf(node) {
    if (node.shadowRoot) return node.shadowRoot.childNodes;
    if (node.tagName === 'SLOT') { const a = node.assignedNodes({ flatten: true }); if (a.length) return a; }
    return node.childNodes;
  }

  function snapshot(opts) {
    opts = opts || {};
    curOpts = opts;
    const vw = innerWidth, vh = innerHeight;
    const docW = Math.max(document.documentElement.scrollWidth, vw);
    const refs = new Map();
    const lines = [];
    let cur = null, pending = null, n = 0, visited = 0;

    const flush = () => {
      if (cur) {
        const segs = [];
        for (const s of cur.segs) {
          if (typeof s === 'string' && typeof segs[segs.length - 1] === 'string') segs[segs.length - 1] += s;
          else segs.push(s);
        }
        const out = segs.map((s) => (typeof s === 'string' ? s.replace(/\s+/g, ' ') : s));
        if (typeof out[0] === 'string') out[0] = out[0].trimStart();
        if (typeof out[out.length - 1] === 'string') out[out.length - 1] = out[out.length - 1].trimEnd();
        const keep = out.filter((s) => s !== '');
        if (keep.length) lines.push(cur.k ? { k: cur.k, s: keep } : { s: keep });
      }
      cur = null;
    };
    const push = (seg) => {
      if (!cur) { cur = { k: pending, segs: [] }; pending = null; }
      cur.segs.push(seg);
    };

    function walk(node, parentPointer) {
      if (++visited > MAX_NODES) return;
      if (node.nodeType === 3) {
        const t = node.data;
        if (cur || /\S/.test(t)) push(t);
        return;
      }
      if (node.nodeType !== 1) return;
      const el = node;
      if (el.id === HOST_ID || SKIP.has(el.tagName)) return;
      if (el.getAttribute('aria-hidden') === 'true' || el.hidden) return;
      const st = getComputedStyle(el);
      if (st.display === 'none' || st.visibility === 'hidden' || st.visibility === 'collapse' || st.opacity === '0') return;
      if (st.display !== 'contents') {
        const r = el.getBoundingClientRect();
        // screen-reader-only pattern and things parked off the page
        if (r.width <= 1 && r.height <= 1 && (st.overflow !== 'visible' || st.clip !== 'auto' || st.clipPath !== 'none')) return;
        if (r.right <= 0 || r.bottom + scrollY <= 0 || r.left >= docW) return;
        if (opts.viewportOnly && (r.bottom <= 0 || r.top >= vh || r.right <= 0 || r.left >= vw) && (r.width || r.height)) return;
      }
      const tag = el.tagName;
      if (tag === 'BR') { flush(); return; }
      const inline = INLINE.has(st.display);
      const pointer = st.cursor === 'pointer';
      const role = roleOf(el, st, parentPointer);
      if (role) {
        const o = info(el, role);
        if (role !== 'clickable' || (o.name && o.name.length <= 80)) {
          const ref = 'e' + (++n);
          refs.set(ref, el);
          o.ref = ref;
          if (!inline) flush();
          push(o);
          if (!inline) flush();
          return;
        }
      }
      if (tag === 'LABEL' && el.control && el.control !== el) {
        // The control's accessible name already carries the label text, so print the control once.
        const c = el.control;
        const cr = c.getBoundingClientRect();
        const shown = cr.width > 1 && cr.height > 1 && (!c.checkVisibility || c.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }));
        if (shown) {
          if (el.contains(c)) { if (!inline) flush(); walk(c, pointer); if (!inline) flush(); }
          return;
        }
        // Visually hidden input styled through its label (custom checkboxes): the label is the target.
        const crole = roleOf(c, getComputedStyle(c), false);
        if (crole) {
          const o = info(c, crole);
          if (!o.name) o.name = cap(ws(el.innerText), 100);
          const ref = 'e' + (++n);
          refs.set(ref, el);
          o.ref = ref;
          if (!inline) flush();
          push(o);
          if (!inline) flush();
          return;
        }
      }
      const lname = el.localName;
      if (tag === 'IMG') {
        const alt = ws(el.getAttribute('alt'));
        if (alt && el.width >= 16 && el.height >= 16) push(' [image: ' + cap(alt, 80) + '] ');
        return;
      }
      if (tag === 'IFRAME' || tag === 'FRAME') {
        push(' [iframe' + (el.title ? ': ' + cap(ws(el.title), 60) : '') + '] ');
        return;
      }
      if (lname === 'svg') {
        const l = el.getAttribute('aria-label');
        if (l) push(' ' + cap(ws(l), 60) + ' ');
        return;
      }
      if (tag === 'DETAILS' && !el.open) {
        flush();
        const s = el.querySelector(':scope > summary');
        if (s) walk(s, pointer);
        flush();
        return;
      }
      if (st.display === 'table-cell' && cur && cur.segs.length) push(' | ');
      if (!inline) { flush(); pending = kindOf(el) || pending; }
      for (const c of childrenOf(el)) walk(c, pointer);
      if (!inline) { flush(); pending = null; }
    }

    walk(document.body || document.documentElement, false);
    flush();
    globalThis.__kfRefs = refs;
    globalThis.__kfRefsUrl = location.href;
    const se = document.scrollingElement || document.documentElement;
    return {
      title: document.title, url: location.href, vw, vh,
      sy: Math.round(scrollY), sh: Math.round(se.scrollHeight),
      lines, refs: n, capped: visited > MAX_NODES,
    };
  }

  function isVisible(el) {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    return el.checkVisibility ? el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) : true;
  }

  function byText(q) {
    const needle = ws(q).toLowerCase();
    const cands = Array.from(document.querySelectorAll(INTERACTIVE_SEL)).filter((e) => !e.closest('#' + HOST_ID) && isVisible(e));
    const named = cands.map((e) => [e, nameOf(e).toLowerCase()]);
    for (const test of [(s) => s === needle, (s) => s.startsWith(needle), (s) => s.includes(needle)]) {
      const hit = named.find(([, s]) => s && test(s));
      if (hit) return hit[0];
    }
    // Any visible text, then its closest clickable ancestor.
    const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let t;
    while ((t = tw.nextNode())) {
      if (t.data.toLowerCase().includes(needle) && t.parentElement && isVisible(t.parentElement)) {
        const p = t.parentElement;
        return p.closest(INTERACTIVE_SEL) || p;
      }
    }
    return null;
  }

  function resolve(t) {
    if (t.kind === 'ref') {
      const el = globalThis.__kfRefs && globalThis.__kfRefs.get(t.q);
      if (!el) throw new Error(`kitfox: unknown ref @${t.q}. Refs come from the latest snapshot of this page; run \`kitfox snapshot\` again`);
      if (!el.isConnected) throw new Error(`kitfox: ref @${t.q} is stale (the element left the page). Run \`kitfox snapshot\` again`);
      return el;
    }
    let el = null;
    if (t.kind !== 'text') {
      try {
        const all = Array.from(document.querySelectorAll(t.q));
        el = all.find(isVisible) || all[0] || null;
      } catch (e) {
        if (t.kind === 'css') throw new Error('kitfox: invalid CSS selector ' + JSON.stringify(t.q));
      }
    }
    if (!el && t.kind !== 'css') el = byText(t.q);
    if (!el) throw new Error('kitfox: nothing matches ' + JSON.stringify(t.q) + ' (tried ' + (t.kind === 'auto' ? 'CSS and text' : t.kind) + ')');
    return el;
  }

  // Resolve a target, bring it into view and return where to click.
  function locate(t) {
    const el = resolve(t);
    let r = el.getBoundingClientRect();
    if (r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) {
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      r = el.getBoundingClientRect();
    }
    const x = Math.min(Math.max(r.left + r.width / 2, 1), innerWidth - 1);
    const y = Math.min(Math.max(r.top + r.height / 2, 1), innerHeight - 1);
    const st = getComputedStyle(el);
    return {
      x, y, rect: { x: r.x, y: r.y, w: r.width, h: r.height },
      name: nameOf(el), tag: el.tagName.toLowerCase(), type: (el.type || '').toLowerCase(),
      role: roleOf(el, st, false), visible: isVisible(el),
      editable: el.isContentEditable || el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'file', 'range', 'color'].includes((el.type || 'text').toLowerCase())),
    };
  }

  // After a real click on a field: make sure it has focus, then optionally clear it.
  function prepareField(t, clear) {
    const el = resolve(t);
    if (!(document.activeElement === el || el.contains(document.activeElement))) el.focus();
    if (clear) {
      if (el.isContentEditable) {
        const range = document.createRange(); range.selectNodeContents(el);
        const sel = getSelection(); sel.removeAllRanges(); sel.addRange(range);
      } else if (typeof el.select === 'function') {
        try { el.select(); } catch (e) { /* some input types have no selection */ }
      }
    }
    return { focused: document.activeElement === el, hasValue: !!(el.value || (el.isContentEditable && el.textContent)) };
  }

  function selectOption(t, text) {
    const el = resolve(t);
    if (el.tagName !== 'SELECT') throw new Error('kitfox: not a <select>');
    const want = ws(text).toLowerCase();
    const opts = Array.from(el.options);
    const o = opts.find((x) => ws(x.text).toLowerCase() === want || x.value.toLowerCase() === want) ||
      opts.find((x) => ws(x.text).toLowerCase().includes(want));
    if (!o) throw new Error('kitfox: no option ' + JSON.stringify(text) + '; options: ' + opts.map((x) => ws(x.text)).join(' | '));
    el.value = o.value;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
    return ws(o.text);
  }

  function pageInfo() {
    const se = document.scrollingElement || document.documentElement;
    return { title: document.title, url: location.href, ready: document.readyState, vw: innerWidth, vh: innerHeight,
      sy: Math.round(scrollY), sh: Math.round(se.scrollHeight) };
  }

  function scroll(o) {
    if (o.target) { resolve(o.target).scrollIntoView({ block: 'center', behavior: 'instant' }); return pageInfo(); }
    const h = innerHeight;
    const amt = o.amount || Math.round(h * 0.8);
    if (o.dir === 'top') scrollTo({ top: 0, behavior: 'instant' });
    else if (o.dir === 'bottom') scrollTo({ top: (document.scrollingElement || document.documentElement).scrollHeight, behavior: 'instant' });
    else scrollBy({ top: o.dir === 'up' ? -amt : o.dir === 'down' ? amt : 0, left: o.dir === 'left' ? -amt : o.dir === 'right' ? amt : 0, behavior: 'instant' });
    return pageInfo();
  }

  function waitCheck(o) {
    let found;
    if (o.kind === 'css') { try { found = Array.from(document.querySelectorAll(o.q)).some(isVisible); } catch (e) { throw new Error('kitfox: invalid CSS selector ' + JSON.stringify(o.q)); } }
    else if (o.kind === 'text') found = !!document.body && ws(document.body.innerText).toLowerCase().includes(ws(o.q).toLowerCase());
    else {
      let css = false;
      try { css = Array.from(document.querySelectorAll(o.q)).some(isVisible); } catch (e) { /* not a selector */ }
      found = css || (!!document.body && ws(document.body.innerText).toLowerCase().includes(ws(o.q).toLowerCase()));
    }
    return { found, ready: document.readyState };
  }

  globalThis.__kfrt = { snapshot, locate, prepareField, selectOption, pageInfo, scroll, waitCheck };
})();
