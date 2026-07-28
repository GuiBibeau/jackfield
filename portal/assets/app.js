/* jackfield portal — shared runtime.
   Vanilla JS. All API calls are same-origin relative paths per API_CONTRACT.md.
   Every page must render sensibly when the API is unreachable. */
(() => {
  'use strict';

  const $ = (sel, root) => (root || document).querySelector(sel);
  const $$ = (sel, root) => Array.from((root || document).querySelectorAll(sel));

  const NO_SIGNAL = 'No signal. Point your agent at https://api.jackfield.dev/mcp and the field lights up.';

  /* ---------------- utilities ---------------- */

  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'
  }[c]));

  async function api(path, opts) {
    const o = opts || {};
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), o.timeout || 8000);
    try {
      const headers = {};
      if (o.body !== undefined) headers['Content-Type'] = 'application/json';
      if (o.key) headers['Authorization'] = 'Bearer ' + o.key;
      const res = await fetch(path, {
        method: o.method || 'GET',
        headers,
        body: o.body === undefined ? undefined : JSON.stringify(o.body),
        signal: ctrl.signal
      });
      const text = await res.text();
      let json = null;
      try { json = text ? JSON.parse(text) : null; } catch (_) { /* non-JSON body */ }
      return { ok: res.ok, status: res.status, json, headers: res.headers, offline: false };
    } catch (_) {
      return { ok: false, status: 0, json: null, headers: null, offline: true };
    } finally {
      clearTimeout(timer);
    }
  }

  const fmt = {
    int: (n) => Number(n || 0).toLocaleString('en-US'),
    credits: (micro) => (Number(micro || 0) / 1e6).toLocaleString('en-US', { maximumFractionDigits: 4 }),
    creditsN: (c) => Number(c || 0).toLocaleString('en-US', { maximumFractionDigits: 4 }),
    usdc: (credits) => (Number(credits || 0) / 10000).toLocaleString('en-US', { maximumFractionDigits: 6 }),
    ms: (v) => {
      const n = Number(v || 0);
      return n >= 1000 ? (n / 1000).toFixed(2) + ' s' : Math.round(n) + ' ms';
    },
    uptime: (s) => {
      s = Math.floor(Number(s || 0));
      const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600),
            m = Math.floor((s % 3600) / 60), sec = s % 60;
      if (d > 0) return d + 'd ' + h + 'h';
      if (h > 0) return h + 'h ' + m + 'm';
      if (m > 0) return m + 'm ' + sec + 's';
      return sec + 's';
    },
    clock: (iso) => {
      const d = new Date(iso);
      return isNaN(d) ? String(iso) : d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    },
    hour: (iso) => {
      const d = new Date(iso);
      return isNaN(d) ? String(iso) : d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
    }
  };

  function token(name, fallback) {
    const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
    return v || fallback;
  }

  /* clipboard */
  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch (_) {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try { ok = document.execCommand('copy'); } catch (_) { ok = false; }
      ta.remove();
      return ok;
    }
  }

  function makeCopyBtn(getText) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'copy-btn';
    btn.textContent = 'copy';
    btn.setAttribute('aria-label', 'Copy to clipboard');
    btn.addEventListener('click', async () => {
      const ok = await copyText(getText());
      btn.textContent = ok ? 'copied' : 'failed';
      btn.classList.toggle('copied', ok);
      setTimeout(() => { btn.textContent = 'copy'; btn.classList.remove('copied'); }, 1400);
    });
    return btn;
  }

  function initCopyButtons(root) {
    $$('.codeblock', root).forEach((block) => {
      if (block.querySelector('.copy-btn')) return;
      const pre = block.querySelector('pre');
      if (!pre) return;
      const btn = makeCopyBtn(() => pre.innerText.replace(/\n+$/, '\n').trimEnd());
      const head = block.querySelector('.codeblock-head');
      if (head) head.appendChild(btn);
      else block.insertBefore(btn, block.firstChild);
    });
  }

  /* toast */
  let toastRoot = null;
  function toast(msg, kind) {
    if (!toastRoot) {
      toastRoot = document.createElement('div');
      toastRoot.id = 'jf-toast-root';
      toastRoot.setAttribute('aria-live', 'polite');
      document.body.appendChild(toastRoot);
    }
    const el = document.createElement('div');
    el.className = 'toast' + (kind ? ' ' + kind : '');
    el.textContent = msg;
    toastRoot.appendChild(el);
    setTimeout(() => el.remove(), 3800);
  }

  /* codeblock builder for dynamic content */
  function codeBlock(label, text) {
    const fig = document.createElement('figure');
    fig.className = 'codeblock';
    const head = document.createElement('figcaption');
    head.className = 'codeblock-head';
    const span = document.createElement('span');
    span.textContent = label;
    head.appendChild(span);
    const pre = document.createElement('pre');
    const code = document.createElement('code');
    code.textContent = text;
    pre.appendChild(code);
    head.appendChild(makeCopyBtn(() => code.textContent));
    fig.appendChild(head);
    fig.appendChild(pre);
    return fig;
  }

  /* localStorage key store */
  const KEY_STORE = 'jf.console.key';
  const store = {
    get() {
      try { return JSON.parse(localStorage.getItem(KEY_STORE)) || null; } catch (_) { return null; }
    },
    set(o) { try { localStorage.setItem(KEY_STORE, JSON.stringify(o)); } catch (_) { /* private mode */ } },
    clear() { try { localStorage.removeItem(KEY_STORE); } catch (_) { } }
  };

  /* schema helpers (catalog + console share these) */
  function schemaTypeLabel(p) {
    if (!p) return 'any';
    if (p.enum) return 'enum';
    if (p.type === 'array') return 'array<' + ((p.items && p.items.type) || 'any') + '>';
    return p.type || 'any';
  }

  function schemaConstraints(p) {
    const c = [];
    if (!p) return c;
    if (p.enum) c.push(p.enum.map(String).join(' | '));
    if (p.default !== undefined) c.push('default ' + JSON.stringify(p.default));
    if (p.minimum !== undefined) c.push('min ' + p.minimum);
    if (p.maximum !== undefined) c.push('max ' + p.maximum);
    if (p.minLength !== undefined) c.push('minLen ' + p.minLength);
    if (p.maxLength !== undefined) c.push('maxLen ' + p.maxLength);
    if (p.minItems !== undefined) c.push('minItems ' + p.minItems);
    if (p.maxItems !== undefined) c.push('maxItems ' + p.maxItems);
    if (p.pattern !== undefined) c.push('pattern ' + p.pattern);
    return c;
  }

  function exampleArgs(tool) {
    if (tool.examples && tool.examples.length && tool.examples[0].args) return tool.examples[0].args;
    const out = {};
    const schema = tool.params_schema || {};
    const req = schema.required || [];
    const props = schema.properties || {};
    req.forEach((name) => {
      const p = props[name] || {};
      if (p.enum) out[name] = p.enum[0];
      else if (p.type === 'number' || p.type === 'integer') out[name] = p.minimum !== undefined ? p.minimum : 1;
      else if (p.type === 'boolean') out[name] = true;
      else if (p.type === 'array') out[name] = [];
      else if (p.type === 'object') out[name] = {};
      else out[name] = 'hello';
    });
    return out;
  }

  function curlInvoke(origin, name, args, key) {
    return 'curl -s ' + origin + '/v1/tools/' + name + '/invoke \\\n' +
      "  -H 'Authorization: Bearer " + (key || 'jf_sk_your_key') + "' \\\n" +
      "  -H 'Content-Type: application/json' \\\n" +
      "  -d '" + JSON.stringify({ args: args }) + "'";
  }

  /* =========================================================
     landing
     ========================================================= */
  async function initLanding() {
    const led = $('#health-led');
    const statusLine = $('#hero-status-text');
    const r = await api('/v1/health', { timeout: 3500 });
    if (r.json && r.json.ok) {
      const h = r.json;
      const tools = $('#stat-tools'); if (tools) tools.textContent = fmt.int(h.tools);
      const ver = $('#stat-version'); if (ver) ver.textContent = 'v' + h.version;
      const up = $('#stat-uptime'); if (up) up.textContent = fmt.uptime(h.uptime_s);
      $$('[data-live="tools"]').forEach((el) => { el.textContent = fmt.int(h.tools); });
      if (led) led.classList.add('on');
      if (statusLine) statusLine.textContent = 'Patched. ' + fmt.int(h.tools) + ' tools on the field.';
    } else {
      if (statusLine) statusLine.textContent = NO_SIGNAL;
    }
  }

  /* =========================================================
     catalog
     ========================================================= */
  function initCatalog() {
    const grid = $('#tool-grid');
    const chipsBox = $('#category-chips');
    const search = $('#catalog-search');
    const statusEl = $('#catalog-status');
    const emptyEl = $('#catalog-empty');
    const drawer = $('#tool-drawer');
    const backdrop = $('#drawer-backdrop');
    const drawerBody = $('#drawer-content');
    const drawerClose = $('#drawer-close');

    const state = { tools: [], categories: [], q: '', cat: null, opener: null };

    function matches(t) {
      if (state.cat && t.category !== state.cat) return false;
      if (!state.q) return true;
      const q = state.q.toLowerCase();
      return (t.name + ' ' + t.title + ' ' + t.description + ' ' + (t.tags || []).join(' '))
        .toLowerCase().includes(q);
    }

    function render() {
      const list = state.tools.filter(matches);
      grid.textContent = '';
      const frag = document.createDocumentFragment();
      list.forEach((t) => {
        const li = document.createElement('li');
        li.className = 'tool-card';
        li.innerHTML =
          '<div class="tool-card-top"><h3><button type="button" class="tool-open" data-tool="' + esc(t.name) + '">' +
          esc(t.title) + '</button></h3><span class="price-pill">' + esc(t.price_credits) + ' cr</span></div>' +
          '<code class="tool-name">' + esc(t.name) + '</code>' +
          '<p>' + esc(t.description) + '</p>' +
          '<div class="tool-tags">' + (t.tags || []).slice(0, 4).map((g) => '<span class="tag">' + esc(g) + '</span>').join('') +
          '<span class="tag">' + esc(t.category) + '</span></div>';
        frag.appendChild(li);
      });
      grid.appendChild(frag);
      emptyEl.hidden = list.length > 0 || state.tools.length === 0;
      if (state.tools.length) {
        statusEl.textContent = (state.q || state.cat)
          ? fmt.int(list.length) + ' of ' + fmt.int(state.tools.length) + ' tools'
          : 'Patched. ' + fmt.int(state.tools.length) + ' tools on the field. ' + fmt.int(state.categories.length) + ' categories.';
      }
    }

    function renderChips() {
      chipsBox.textContent = '';
      const mk = (label, count, value) => {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'chip';
        b.setAttribute('aria-pressed', String(state.cat === value));
        b.innerHTML = esc(label) + (count != null ? ' <span class="count">' + fmt.int(count) + '</span>' : '');
        b.addEventListener('click', () => {
          state.cat = value;
          renderChips();
          render();
        });
        return b;
      };
      chipsBox.appendChild(mk('all', state.tools.length, null));
      state.categories.forEach((c) => chipsBox.appendChild(mk(c.name, c.count, c.name)));
    }

    /* drawer */
    function drawerFocusables() {
      return $$('button, a[href], input, select, textarea, [tabindex]:not([tabindex="-1"])', drawer)
        .filter((el) => !el.disabled && el.offsetParent !== null);
    }

    function openDrawer(name) {
      state.opener = document.activeElement;
      drawer.hidden = false;
      backdrop.hidden = false;
      document.body.style.overflow = 'hidden';
      drawerBody.innerHTML = '<p class="muted mono" style="font-size:13px">loading ' + esc(name) + ' …</p>';
      drawerClose.focus();
      history.replaceState(null, '', '#' + encodeURIComponent(name));
      loadDetail(name);
    }

    async function loadDetail(name) {
      const r = await api('/v1/tools/' + encodeURIComponent(name));
      if (drawer.hidden) return;
      if (r.offline) {
        drawerBody.innerHTML = '<p class="drawer-error">API unreachable — cannot load the manifest.</p>';
        return;
      }
      if (!r.json || !r.json.ok || !r.json.tool) {
        const msg = r.json && r.json.error ? r.json.error.code + ' — ' + r.json.error.message : 'HTTP ' + r.status;
        drawerBody.innerHTML = '<p class="drawer-error">' + esc(msg) + '</p>';
        return;
      }
      const t = r.json.tool;
      const schema = t.params_schema || {};
      const props = schema.properties || {};
      const required = new Set(schema.required || []);
      const usd = (t.price_credits / 10000);

      const box = document.createElement('div');

      const head = document.createElement('div');
      head.className = 'drawer-head';
      head.innerHTML = '<div><h2 id="drawer-title">' + esc(t.title) + '</h2>' +
        '<code class="tool-name">' + esc(t.name) + '</code></div>';
      box.appendChild(head);

      const meta = document.createElement('div');
      meta.className = 'meta-grid';
      meta.innerHTML =
        '<div><span class="panel-label">price</span><span class="val">' + esc(t.price_credits) + ' cr · $' + usd.toFixed(4).replace(/0+$/, '').replace(/\.$/, '.0') + '</span></div>' +
        '<div><span class="panel-label">category</span><span class="val">' + esc(t.category) + '</span></div>' +
        '<div><span class="panel-label">timeout</span><span class="val">' + fmt.int(t.timeout_ms) + ' ms</span></div>' +
        '<div><span class="panel-label">executor</span><span class="val">' + esc(t.executor_kind || '—') + '</span></div>';
      box.appendChild(meta);

      const desc = document.createElement('p');
      desc.className = 'desc';
      desc.textContent = t.description;
      box.appendChild(desc);

      const names = Object.keys(props);
      const ph = document.createElement('h3');
      ph.textContent = 'parameters';
      box.appendChild(ph);
      if (names.length === 0) {
        const none = document.createElement('p');
        none.className = 'muted';
        none.style.fontSize = '14px';
        none.textContent = 'No parameters. Send {"args":{}}.';
        box.appendChild(none);
      } else {
        const scroll = document.createElement('div');
        scroll.className = 'table-scroll';
        const tbl = document.createElement('table');
        tbl.className = 'data params-table';
        tbl.innerHTML = '<thead><tr><th scope="col">param</th><th scope="col">type</th><th scope="col">req</th><th scope="col">description</th></tr></thead>';
        const tb = document.createElement('tbody');
        names.forEach((n) => {
          const p = props[n] || {};
          const tr = document.createElement('tr');
          const cons = schemaConstraints(p);
          tr.innerHTML =
            '<td><code>' + esc(n) + '</code></td>' +
            '<td><code>' + esc(schemaTypeLabel(p)) + '</code>' +
            (cons.length ? '<span class="cons">' + esc(cons.join(' · ')) + '</span>' : '') + '</td>' +
            '<td>' + (required.has(n) ? '<span class="ok-text mono">yes</span>' : '<span class="muted mono">—</span>') + '</td>' +
            '<td>' + esc(p.description || '') + '</td>';
          tb.appendChild(tr);
        });
        tbl.appendChild(tb);
        scroll.appendChild(tbl);
        box.appendChild(scroll);
      }

      const eh = document.createElement('h3');
      eh.textContent = 'invoke it';
      box.appendChild(eh);
      box.appendChild(codeBlock('curl', curlInvoke(location.origin, t.name, exampleArgs(t), null)));

      const links = document.createElement('p');
      links.style.marginTop = '16px';
      links.innerHTML = '<a class="btn btn-small" href="/console/#play=' + encodeURIComponent(t.name) + '">Open in console</a>';
      box.appendChild(links);

      drawerBody.textContent = '';
      drawerBody.appendChild(box);
    }

    function closeDrawer() {
      drawer.hidden = true;
      backdrop.hidden = true;
      document.body.style.overflow = '';
      history.replaceState(null, '', location.pathname + location.search);
      if (state.opener && document.contains(state.opener)) state.opener.focus();
      state.opener = null;
    }

    drawerClose.addEventListener('click', closeDrawer);
    backdrop.addEventListener('click', closeDrawer);
    document.addEventListener('keydown', (e) => {
      if (drawer.hidden) return;
      if (e.key === 'Escape') { e.preventDefault(); closeDrawer(); }
      if (e.key === 'Tab') {
        const f = drawerFocusables();
        if (!f.length) return;
        const first = f[0], last = f[f.length - 1];
        if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
        else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
      }
    });

    grid.addEventListener('click', (e) => {
      const card = e.target.closest('.tool-card');
      if (!card) return;
      const btn = card.querySelector('.tool-open');
      if (btn && !e.target.closest('.tool-open')) { openDrawer(btn.dataset.tool); return; }
      if (e.target.closest('.tool-open')) openDrawer(e.target.closest('.tool-open').dataset.tool);
    });

    let debounce = null;
    search.addEventListener('input', () => {
      clearTimeout(debounce);
      debounce = setTimeout(() => { state.q = search.value.trim(); render(); }, 120);
    });

    (async () => {
      statusEl.textContent = 'polling /v1/tools …';
      const [tr, cr] = await Promise.all([
        api('/v1/tools?limit=500'),
        api('/v1/categories')
      ]);
      if (!tr.json || !tr.json.ok) {
        statusEl.textContent = '';
        emptyEl.hidden = false;
        emptyEl.textContent = NO_SIGNAL;
        return;
      }
      state.tools = tr.json.tools || [];
      state.categories = (cr.json && cr.json.ok && cr.json.categories) || [];
      renderChips();
      render();
      const openFromHash = () => {
        if (location.hash.length > 1) {
          const name = decodeURIComponent(location.hash.slice(1));
          if (state.tools.some((t) => t.name === name) && drawer.hidden) openDrawer(name);
        }
      };
      window.addEventListener('hashchange', openFromHash);
      openFromHash();
    })();
  }

  /* =========================================================
     console
     ========================================================= */
  function initConsole() {
    const banner = $('#console-banner');
    const origin = location.origin;

    /* ---- key section ---- */
    const keyNone = $('#key-none');
    const keyActive = $('#key-active');
    const keyReveal = $('#key-reveal');

    function setBanner(html, kind) {
      banner.innerHTML = html ? '<div class="notice ' + (kind || '') + '">' + html + '</div>' : '';
    }

    function renderSnippets() {
      const k = (store.get() || {}).key || 'jf_sk_your_key';
      const curlEl = $('#snip-curl');
      const claudeEl = $('#snip-claude');
      const mcpEl = $('#snip-mcp');
      if (curlEl) curlEl.textContent = curlInvoke(origin, 'text_uppercase', { text: 'hello' }, k);
      if (claudeEl) claudeEl.textContent =
        'claude mcp add --transport http jackfield ' + origin + '/mcp \\\n  --header "Authorization: Bearer ' + k + '"';
      if (mcpEl) mcpEl.textContent = JSON.stringify({
        mcpServers: {
          jackfield: {
            type: 'http',
            url: origin + '/mcp',
            headers: { Authorization: 'Bearer ' + k }
          }
        }
      }, null, 2);
      const note = $('#snip-note');
      if (note) note.textContent = store.get()
        ? 'These include your stored key. Treat them like passwords.'
        : 'No key stored yet — snippets show a placeholder. Create a key above and they personalize.';
    }

    async function refreshMe(quiet) {
      const rec = store.get();
      if (!rec) { renderKeyState(); return; }
      const r = await api('/v1/keys/me', { key: rec.key });
      if (r.offline) {
        if (!quiet) setBanner('API unreachable. The console needs the gateway running on this origin. Static content still works; live panels will retry on refresh.', 'err');
        return;
      }
      if (r.status === 401) {
        setBanner('Stored key was rejected (<code>401 unauthorized</code>). It may have been created against another database. Forget it and create a new one.', 'err');
        return;
      }
      if (r.json && r.json.ok) {
        setBanner('');
        const me = r.json;
        $('#balance-credits').textContent = fmt.credits(me.balance_micro);
        $('#balance-usd').textContent = '= ' + fmt.usdc(me.balance_micro / 1e6) + ' USDC';
        $('#total-invocations').textContent = fmt.int(me.totals && me.totals.invocations);
        $('#total-spent').textContent = fmt.credits(me.totals && me.totals.credits_spent_micro);
        $('#key-meta').innerHTML =
          '<span class="mono">label: <strong>' + esc(me.label || '—') + '</strong></span>' +
          '<span class="mono">key: <strong>' + esc(me.key_prefix || (rec.key || '').slice(0, 10)) + '…</strong></span>' +
          '<span class="mono muted">created ' + esc((me.created_at || '').slice(0, 10)) + '</span>';
      }
    }

    function renderKeyState() {
      const rec = store.get();
      keyNone.hidden = !!rec;
      keyActive.hidden = !rec;
      renderSnippets();
      if (rec) { refreshMe(); loadUsage(); }
    }

    $('#create-key-form').addEventListener('submit', async (e) => {
      e.preventDefault();
      const label = $('#key-label').value.trim() || 'console';
      const btn = $('#btn-create-key');
      btn.disabled = true;
      const r = await api('/v1/keys', { method: 'POST', body: { label: label } });
      btn.disabled = false;
      if (r.offline) { toast('API unreachable.', 'err'); return; }
      if (r.status === 401 || r.status === 403) {
        setBanner('Key creation is open only in dev mode; otherwise it requires the admin token. Paste an existing key instead.', 'err');
        return;
      }
      if (r.json && r.json.ok && r.json.key) {
        store.set({ key: r.json.key, key_id: r.json.key_id, label: r.json.label, created: new Date().toISOString() });
        $('#key-reveal-value').textContent = r.json.key;
        keyReveal.hidden = false;
        renderKeyState();
        toast('Key created. Balance: 0 credits — top up below.');
      } else {
        const msg = r.json && r.json.error ? r.json.error.message : 'HTTP ' + r.status;
        toast('Key creation failed: ' + msg, 'err');
      }
    });

    $('#btn-copy-key').addEventListener('click', async () => {
      const ok = await copyText($('#key-reveal-value').textContent);
      toast(ok ? 'Key copied.' : 'Copy failed — select it manually.', ok ? 'ok' : 'err');
    });

    $('#use-key-form').addEventListener('submit', (e) => {
      e.preventDefault();
      const k = $('#key-paste').value.trim();
      if (!/^jf_sk_[a-z0-9]{16,}$/.test(k)) {
        $('#paste-error').textContent = 'Expected format: jf_sk_ followed by 26 lowercase base32 characters.';
        return;
      }
      $('#paste-error').textContent = '';
      store.set({ key: k, label: null, created: new Date().toISOString() });
      keyReveal.hidden = true;
      renderKeyState();
    });

    $('#btn-forget').addEventListener('click', () => {
      store.clear();
      keyReveal.hidden = true;
      setBanner('');
      renderKeyState();
      toast('Key forgotten locally. It is still valid server-side.');
    });

    $('#btn-refresh-me').addEventListener('click', () => { refreshMe(); loadUsage(); });

    /* ---- top-up ---- */
    const topupCredits = $('#topup-credits');
    const topupUsd = $('#topup-usd');
    function updateTopupUsd() {
      const c = Number(topupCredits.value || 0);
      topupUsd.textContent = c > 0 ? fmt.int(c) + ' credits = ' + fmt.usdc(c) + ' USDC' : '';
    }
    topupCredits.addEventListener('input', updateTopupUsd);
    updateTopupUsd();

    $('#topup-form').addEventListener('submit', async (e) => {
      e.preventDefault();
      const rec = store.get();
      if (!rec) { toast('No key stored.', 'err'); return; }
      const credits = Math.max(1, Math.floor(Number(topupCredits.value || 0)));
      const out = $('#topup-result');
      out.textContent = '';
      const r = await api('/v1/credits/topup', { method: 'POST', body: { credits: credits, dev: true }, key: rec.key });
      if (r.offline) { toast('API unreachable.', 'err'); return; }
      if (r.json && r.json.ok && r.json.credited_micro !== undefined) {
        toast('+' + fmt.credits(r.json.credited_micro) + ' credits · receipt network: ' + ((r.json.receipt || {}).network || '?'));
        refreshMe(true);
      } else if (r.status === 402) {
        out.appendChild(codeBlock('402 challenge', JSON.stringify(r.json, null, 2)));
        const p = document.createElement('p');
        p.className = 'code-note';
        p.innerHTML = 'Dev grants are off — this gateway wants a real x402 payment. See <a href="/docs/x402.html">the x402 guide</a>.';
        out.appendChild(p);
      } else {
        const msg = r.json && r.json.error ? r.json.error.code + ' — ' + r.json.error.message : 'HTTP ' + r.status;
        toast('Top-up failed: ' + msg, 'err');
      }
    });

    /* ---- playground ---- */
    const picker = $('#tool-search');
    const listbox = $('#tool-listbox');
    const pickerStatus = $('#picker-status');
    const fieldsBox = $('#invoke-fields');
    const toolInfo = $('#tool-info');
    const invokeBtn = $('#btn-invoke');
    const resultBox = $('#invoke-result');

    let tools = [];
    let currentTool = null;
    let activeIdx = -1;
    let filtered = [];

    function closeList() {
      listbox.hidden = true;
      picker.setAttribute('aria-expanded', 'false');
      activeIdx = -1;
      picker.removeAttribute('aria-activedescendant');
    }

    function openList() {
      const q = picker.value.trim().toLowerCase();
      filtered = tools.filter((t) =>
        !q || (t.name + ' ' + t.title + ' ' + (t.tags || []).join(' ')).toLowerCase().includes(q)
      ).slice(0, 50);
      listbox.textContent = '';
      filtered.forEach((t, i) => {
        const li = document.createElement('li');
        li.id = 'tool-opt-' + i;
        li.setAttribute('role', 'option');
        li.setAttribute('aria-selected', 'false');
        li.innerHTML = '<span>' + esc(t.name) + '</span><span class="t">' + esc(t.price_credits) + ' cr · ' + esc(t.category) + '</span>';
        li.addEventListener('mousedown', (e) => { e.preventDefault(); selectTool(t.name); });
        listbox.appendChild(li);
      });
      listbox.hidden = filtered.length === 0;
      picker.setAttribute('aria-expanded', String(filtered.length > 0));
    }

    function setActive(i) {
      const opts = $$('li', listbox);
      opts.forEach((o) => o.setAttribute('aria-selected', 'false'));
      if (i >= 0 && i < opts.length) {
        activeIdx = i;
        opts[i].setAttribute('aria-selected', 'true');
        picker.setAttribute('aria-activedescendant', opts[i].id);
        opts[i].scrollIntoView({ block: 'nearest' });
      }
    }

    picker.addEventListener('input', () => { openList(); setActive(-1); });
    picker.addEventListener('focus', () => { if (tools.length) openList(); });
    picker.addEventListener('blur', () => setTimeout(closeList, 150));
    picker.addEventListener('keydown', (e) => {
      if (listbox.hidden && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { openList(); }
      if (e.key === 'ArrowDown') { e.preventDefault(); setActive(Math.min(activeIdx + 1, filtered.length - 1)); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(Math.max(activeIdx - 1, 0)); }
      else if (e.key === 'Enter') {
        e.preventDefault();
        if (activeIdx >= 0 && filtered[activeIdx]) selectTool(filtered[activeIdx].name);
        else if (filtered.length === 1) selectTool(filtered[0].name);
        else {
          const exact = tools.find((t) => t.name === picker.value.trim());
          if (exact) selectTool(exact.name);
        }
      }
      else if (e.key === 'Escape') { closeList(); }
    });

    async function selectTool(name) {
      picker.value = name;
      closeList();
      fieldsBox.textContent = '';
      resultBox.textContent = '';
      toolInfo.hidden = true;
      invokeBtn.disabled = true;
      pickerStatus.textContent = 'loading manifest …';
      const r = await api('/v1/tools/' + encodeURIComponent(name));
      if (!r.json || !r.json.ok || !r.json.tool) {
        pickerStatus.textContent = r.offline ? 'API unreachable.' : 'Could not load ' + name + '.';
        return;
      }
      currentTool = r.json.tool;
      pickerStatus.textContent = '';
      buildForm(currentTool);
      invokeBtn.disabled = false;
    }

    function buildForm(t) {
      toolInfo.hidden = false;
      toolInfo.innerHTML =
        '<span><strong>' + esc(t.title) + '</strong></span>' +
        '<span class="muted">' + esc(t.name) + '</span>' +
        '<span class="price-pill">' + esc(t.price_credits) + ' cr</span>' +
        '<span class="muted">timeout ' + fmt.int(t.timeout_ms) + ' ms</span>' +
        '<span class="muted">' + esc(t.executor_kind || '') + '</span>';

      const schema = t.params_schema || {};
      const props = schema.properties || {};
      const required = new Set(schema.required || []);
      const ex = (t.examples && t.examples.length && t.examples[0].args) || {};
      fieldsBox.textContent = '';

      const names = Object.keys(props);
      if (!names.length) {
        const p = document.createElement('p');
        p.className = 'muted';
        p.style.fontSize = '14px';
        p.textContent = 'No parameters — this tool takes {"args":{}}.';
        fieldsBox.appendChild(p);
        return;
      }

      names.forEach((name) => {
        const p = props[name] || {};
        const row = document.createElement('div');
        row.className = 'form-row';
        const id = 'arg-' + name;
        const isReq = required.has(name);
        const exVal = ex[name];

        const label = document.createElement('label');
        label.className = 'field-label';
        label.setAttribute('for', id);
        label.innerHTML = esc(name) + (isReq ? ' <span class="req" title="required">*</span>' : '') +
          ' <span class="muted">· ' + esc(schemaTypeLabel(p)) + '</span>';

        let input;
        if (p.enum) {
          input = document.createElement('select');
          if (!isReq) {
            const o = document.createElement('option');
            o.value = ''; o.textContent = '— omit —';
            input.appendChild(o);
          }
          p.enum.forEach((v) => {
            const o = document.createElement('option');
            o.value = String(v); o.textContent = String(v);
            input.appendChild(o);
          });
          if (exVal !== undefined) input.value = String(exVal);
          input.dataset.kind = typeof (p.enum[0]) === 'number' ? 'number' : 'string';
          input.dataset.enum = '1';
        } else if (p.type === 'boolean') {
          row.classList.add('check-row-wrap');
          input = document.createElement('input');
          input.type = 'checkbox';
          input.dataset.kind = 'boolean';
          if (exVal === true) input.checked = true;
          if (!isReq) input.dataset.optional = '1';
        } else if (p.type === 'number' || p.type === 'integer') {
          input = document.createElement('input');
          input.type = 'number';
          if (p.type === 'integer') input.step = '1'; else input.step = 'any';
          if (p.minimum !== undefined) input.min = p.minimum;
          if (p.maximum !== undefined) input.max = p.maximum;
          if (exVal !== undefined) input.value = exVal;
          input.dataset.kind = 'number';
        } else if (p.type === 'array') {
          input = document.createElement('textarea');
          input.rows = 3;
          input.placeholder = 'one item per line, or a JSON array';
          if (Array.isArray(exVal)) {
            input.value = exVal.every((v) => typeof v !== 'object')
              ? exVal.join('\n')
              : JSON.stringify(exVal, null, 2);
          }
          input.dataset.kind = 'array';
          input.dataset.itemType = (p.items && p.items.type) || 'string';
        } else if (p.type === 'object') {
          input = document.createElement('textarea');
          input.rows = 4;
          input.placeholder = '{ JSON object }';
          if (exVal !== undefined) input.value = JSON.stringify(exVal, null, 2);
          input.dataset.kind = 'object';
        } else {
          const long = exVal !== undefined && String(exVal).length > 60;
          input = document.createElement(long ? 'textarea' : 'input');
          if (!long) input.type = 'text';
          else input.rows = 3;
          if (exVal !== undefined) input.value = typeof exVal === 'string' ? exVal : JSON.stringify(exVal);
          input.dataset.kind = 'string';
        }
        input.id = id;
        input.dataset.arg = name;
        input.dataset.required = isReq ? '1' : '';

        row.appendChild(label);
        if (p.type === 'boolean') {
          const wrap = document.createElement('div');
          wrap.className = 'check-row';
          wrap.appendChild(input);
          const t2 = document.createElement('span');
          t2.className = 'muted';
          t2.style.fontSize = '13px';
          t2.textContent = 'true when checked' + (isReq ? '' : ' (sent only if checked)');
          wrap.appendChild(t2);
          row.appendChild(wrap);
        } else {
          row.appendChild(input);
        }
        if (p.description) {
          const help = document.createElement('span');
          help.className = 'field-help';
          help.textContent = p.description;
          row.appendChild(help);
        }
        const errEl = document.createElement('span');
        errEl.className = 'args-error';
        errEl.dataset.errFor = name;
        row.appendChild(errEl);
        fieldsBox.appendChild(row);
      });
    }

    function collectArgs() {
      const args = {};
      let clientError = false;
      $$('[data-arg]', fieldsBox).forEach((el) => {
        const name = el.dataset.arg;
        const kind = el.dataset.kind;
        const required = el.dataset.required === '1';
        const errEl = fieldsBox.querySelector('[data-err-for="' + name + '"]');
        if (errEl) errEl.textContent = '';
        if (kind === 'boolean') {
          if (el.checked) args[name] = true;
          else if (required) args[name] = false;
          return;
        }
        const raw = el.value;
        if (raw === '' || raw == null) return; // omitted; server validates required
        if (kind === 'number') {
          const n = Number(raw);
          if (Number.isNaN(n)) { if (errEl) errEl.textContent = 'not a number'; clientError = true; return; }
          args[name] = n;
        } else if (kind === 'array') {
          const trimmed = raw.trim();
          if (trimmed.startsWith('[')) {
            try { args[name] = JSON.parse(trimmed); }
            catch (_) { if (errEl) errEl.textContent = 'invalid JSON array'; clientError = true; }
          } else {
            const itemType = el.dataset.itemType;
            const items = trimmed.split('\n').map((s) => s.trim()).filter((s) => s !== '');
            args[name] = itemType === 'number' || itemType === 'integer'
              ? items.map(Number)
              : items;
          }
        } else if (kind === 'object') {
          try { args[name] = JSON.parse(raw); }
          catch (_) { if (errEl) errEl.textContent = 'invalid JSON'; clientError = true; }
        } else if (el.dataset.enum === '1' && el.dataset.kind === 'number') {
          args[name] = Number(raw);
        } else {
          args[name] = raw;
        }
      });
      return { args, clientError };
    }

    $('#invoke-form').addEventListener('submit', async (e) => {
      e.preventDefault();
      if (!currentTool) return;
      const { args, clientError } = collectArgs();
      if (clientError) return;
      const rec = store.get();
      resultBox.textContent = '';
      invokeBtn.disabled = true;
      const started = performance.now();
      const r = await api('/v1/tools/' + encodeURIComponent(currentTool.name) + '/invoke', {
        method: 'POST',
        body: { args: args },
        key: rec ? rec.key : undefined,
        timeout: (currentTool.timeout_ms || 10000) + 8000
      });
      const rtt = Math.round(performance.now() - started);
      invokeBtn.disabled = false;
      renderInvokeResult(r, rtt);
      if (r.json && r.json.ok) refreshMe(true);
    });

    function renderInvokeResult(r, rtt) {
      resultBox.textContent = '';
      const status = document.createElement('div');
      status.className = 'invoke-status';
      if (r.offline) {
        status.innerHTML = '<span class="led err"></span><span class="err-text">API unreachable</span>';
        resultBox.appendChild(status);
        return;
      }
      const charged = r.headers && r.headers.get('X-Credits-Charged');
      if (r.json && r.json.ok) {
        const u = r.json.usage || {};
        status.innerHTML =
          '<span class="led on"></span>' +
          '<span class="ok-text">200</span>' +
          '<span>' + esc(fmt.creditsN(u.credits)) + ' cr charged' + (charged ? ' (' + esc(charged) + ' µcr)' : '') + '</span>' +
          '<span>' + esc(fmt.ms(u.latency_ms)) + ' server · ' + esc(fmt.ms(rtt)) + ' round-trip</span>' +
          (u.request_id ? '<span class="muted">req ' + esc(String(u.request_id).slice(0, 13)) + '…</span>' : '');
        resultBox.appendChild(status);
        resultBox.appendChild(codeBlock('result', JSON.stringify(r.json.result, null, 2)));
        return;
      }
      /* error paths. NB: a raw x402 challenge carries error as a STRING, the
         envelope carries it as an object — handle both. */
      const rawErr = r.json && r.json.error;
      const err = rawErr && typeof rawErr === 'object' ? rawErr : null;
      const challengeMsg = typeof rawErr === 'string' ? rawErr : null;
      const isChallenge = r.status === 402 && r.json && r.json.accepts;
      status.innerHTML =
        '<span class="led err"></span>' +
        '<span class="err-text">HTTP ' + r.status +
        (err && err.code ? ' · ' + esc(err.code) : '') + '</span>' +
        '<span>' + esc(fmt.ms(rtt)) + ' round-trip</span>';
      resultBox.appendChild(status);
      if ((err && err.message) || challengeMsg) {
        const p = document.createElement('p');
        p.style.fontSize = '14px';
        p.textContent = err && err.message ? err.message : challengeMsg;
        resultBox.appendChild(p);
      }
      if (err && err.code === 'invalid_args' && err.details && Array.isArray(err.details.errors)) {
        const ul = document.createElement('ul');
        ul.className = 'invalid-args-list';
        err.details.errors.forEach((it) => {
          const li = document.createElement('li');
          li.innerHTML = '<code>' + esc(it.path || '/') + '</code> — ' + esc(it.message || '');
          ul.appendChild(li);
        });
        resultBox.appendChild(ul);
      }
      if (isChallenge || (r.status === 402 && r.json)) {
        resultBox.appendChild(codeBlock('402 challenge', JSON.stringify(r.json, null, 2)));
        const p = document.createElement('p');
        p.className = 'code-note';
        p.innerHTML = (store.get()
          ? 'Insufficient credits — top up above, or pay the challenge per call.'
          : 'No key attached — this is the pay-per-call challenge.') +
          ' See <a href="/docs/x402.html">the x402 guide</a>.';
        resultBox.appendChild(p);
      } else if (r.json && !err) {
        resultBox.appendChild(codeBlock('response', JSON.stringify(r.json, null, 2)));
      }
    }

    /* ---- usage ---- */
    const chartCanvas = $('#usage-chart');
    const chartTip = $('#chart-tip');
    const chartEmpty = $('#chart-empty');
    let chartPoints = [];
    let hoverIdx = -1;

    function niceCeil(v) {
      if (v <= 1) return 1;
      const pow = Math.pow(10, Math.floor(Math.log10(v)));
      for (const m of [1, 2, 5, 10]) {
        if (m * pow >= v) return m * pow;
      }
      return 10 * pow;
    }

    function drawChart() {
      const canvas = chartCanvas;
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const cw = canvas.clientWidth, ch = canvas.clientHeight;
      if (!cw || !ch) return;
      canvas.width = Math.round(cw * dpr);
      canvas.height = Math.round(ch * dpr);
      const ctx = canvas.getContext('2d');
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, cw, ch);

      const cAccent = token('--accent', '#FF6A1A');
      const cLine = token('--line', '#232B35');
      const cMuted = token('--muted', '#8B97A5');
      const cText = token('--text', '#E7ECF1');
      const cSurface = token('--surface', '#141A21');

      const pts = chartPoints;
      const padL = 40, padR = 14, padT = 14, padB = 24;
      const w = cw - padL - padR, h = ch - padT - padB;
      const maxC = Math.max.apply(null, [1].concat(pts.map((p) => p.count)));
      const yMax = niceCeil(maxC);
      const x = (i) => padL + (pts.length <= 1 ? w / 2 : (i * w) / (pts.length - 1));
      const y = (v) => padT + h - (v / yMax) * h;

      ctx.font = '10px ' + token('--mono', 'monospace');

      /* gridlines: hairline, solid, recessive */
      const ticks = yMax >= 4 ? [0, yMax / 4, yMax / 2, (3 * yMax) / 4, yMax] : [0, yMax / 2, yMax];
      ctx.strokeStyle = cLine;
      ctx.lineWidth = 1;
      ctx.fillStyle = cMuted;
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      ticks.forEach((tv) => {
        const ty = Math.round(y(tv)) + 0.5;
        ctx.beginPath();
        ctx.moveTo(padL, ty);
        ctx.lineTo(cw - padR, ty);
        ctx.stroke();
        if (Number.isInteger(tv)) ctx.fillText(String(tv), padL - 8, ty);
      });

      /* x tick labels every 4 buckets */
      ctx.textAlign = 'center';
      ctx.textBaseline = 'top';
      pts.forEach((p, i) => {
        if (i % 4 === 0 || i === pts.length - 1) {
          ctx.fillText(fmt.hour(p.t), x(i), padT + h + 8);
        }
      });

      if (!pts.length || pts.every((p) => p.count === 0)) {
        chartEmpty.hidden = false;
        return;
      }
      chartEmpty.hidden = true;

      /* area wash ~10% */
      ctx.beginPath();
      pts.forEach((p, i) => { i ? ctx.lineTo(x(i), y(p.count)) : ctx.moveTo(x(0), y(p.count)); });
      ctx.lineTo(x(pts.length - 1), y(0));
      ctx.lineTo(x(0), y(0));
      ctx.closePath();
      ctx.fillStyle = 'rgba(255, 106, 26, 0.09)';
      ctx.fill();

      /* the line: 2px, round */
      ctx.beginPath();
      pts.forEach((p, i) => { i ? ctx.lineTo(x(i), y(p.count)) : ctx.moveTo(x(0), y(p.count)); });
      ctx.strokeStyle = cAccent;
      ctx.lineWidth = 2;
      ctx.lineJoin = 'round';
      ctx.lineCap = 'round';
      ctx.stroke();

      /* hover crosshair */
      if (hoverIdx >= 0 && hoverIdx < pts.length) {
        const hx = x(hoverIdx);
        ctx.strokeStyle = cMuted;
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(Math.round(hx) + 0.5, padT);
        ctx.lineTo(Math.round(hx) + 0.5, padT + h);
        ctx.stroke();
      }

      /* dot helper: 2px surface ring */
      function dot(px, py, r) {
        ctx.beginPath();
        ctx.arc(px, py, r + 2, 0, Math.PI * 2);
        ctx.fillStyle = cSurface;
        ctx.fill();
        ctx.beginPath();
        ctx.arc(px, py, r, 0, Math.PI * 2);
        ctx.fillStyle = cAccent;
        ctx.fill();
      }

      /* end dot + hover dot */
      dot(x(pts.length - 1), y(pts[pts.length - 1].count), 4);
      if (hoverIdx >= 0 && hoverIdx < pts.length) dot(x(hoverIdx), y(pts[hoverIdx].count), 5);

      /* selective direct label: the peak only */
      let maxI = 0;
      pts.forEach((p, i) => { if (p.count > pts[maxI].count) maxI = i; });
      if (pts[maxI].count > 0) {
        ctx.fillStyle = cText;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'bottom';
        ctx.font = '11px ' + token('--mono', 'monospace');
        ctx.fillText(fmt.int(pts[maxI].count), x(maxI), y(pts[maxI].count) - 8);
      }
    }

    function chartHover(e) {
      if (!chartPoints.length) return;
      const rect = chartCanvas.getBoundingClientRect();
      const mx = e.clientX - rect.left;
      const padL = 40, padR = 14;
      const w = rect.width - padL - padR;
      const n = chartPoints.length;
      let i = Math.round(((mx - padL) / w) * (n - 1));
      i = Math.max(0, Math.min(n - 1, i));
      if (i !== hoverIdx) {
        hoverIdx = i;
        drawChart();
        const p = chartPoints[i];
        chartTip.hidden = false;
        chartTip.innerHTML =
          '<span class="t">' + esc(fmt.hour(p.t)) + '</span><br>' +
          fmt.int(p.count) + ' calls · ' + fmt.int(p.errors) + ' errors<br>' +
          '<span class="t">' + esc(fmt.credits(p.credits_micro)) + ' cr · avg ' + esc(fmt.ms(p.avg_latency_ms)) + '</span>';
        const wrap = chartCanvas.parentElement.getBoundingClientRect();
        let tx = e.clientX - wrap.left + 14;
        const ty = e.clientY - wrap.top + 14;
        if (tx + chartTip.offsetWidth > wrap.width - 8) tx = tx - chartTip.offsetWidth - 28;
        chartTip.style.left = tx + 'px';
        chartTip.style.top = ty + 'px';
      }
    }

    if (chartCanvas) {
      chartCanvas.addEventListener('pointermove', chartHover);
      chartCanvas.addEventListener('pointerleave', () => {
        hoverIdx = -1;
        chartTip.hidden = true;
        drawChart();
      });
      let raf = 0;
      window.addEventListener('resize', () => {
        cancelAnimationFrame(raf);
        raf = requestAnimationFrame(drawChart);
      });
    }

    async function loadUsage() {
      const rec = store.get();
      const usageEmpty = $('#usage-empty');
      if (!rec) return;
      const [ur, tr] = await Promise.all([
        api('/v1/usage?limit=50', { key: rec.key }),
        api('/v1/usage/timeseries?hours=24', { key: rec.key })
      ]);
      if (ur.json && ur.json.ok) {
        const s = ur.json.summary || {};
        $('#u-count').textContent = fmt.int(s.count);
        $('#u-ok').textContent = fmt.int(s.ok_count);
        const uerr = $('#u-err');
        uerr.textContent = fmt.int(s.error_count);
        uerr.classList.toggle('bad', (s.error_count || 0) > 0);
        $('#u-credits').textContent = fmt.credits(s.credits_spent_micro);
        $('#u-latency').textContent = fmt.ms(s.avg_latency_ms);
        const rows = $('#usage-rows');
        rows.textContent = '';
        const inv = ur.json.invocations || [];
        usageEmpty.hidden = inv.length > 0;
        inv.forEach((it) => {
          const tr2 = document.createElement('tr');
          const okStatus = it.status === 'ok';
          tr2.innerHTML =
            '<td class="mono" title="' + esc(it.ts) + '">' + esc(fmt.clock(it.ts)) + '</td>' +
            '<td><code>' + esc(it.tool) + '</code></td>' +
            '<td><span class="badge ' + (okStatus ? 'badge-ok' : 'badge-err') + '">' + esc(it.status) + '</span>' +
            (it.error_code ? ' <span class="mono muted" style="font-size:11px">' + esc(it.error_code) + '</span>' : '') + '</td>' +
            '<td class="num">' + esc(fmt.credits(it.credits_micro)) + '</td>' +
            '<td class="num">' + esc(fmt.ms(it.latency_ms)) + '</td>' +
            '<td class="mono muted">' + esc(it.source || '') + '</td>';
          rows.appendChild(tr2);
        });
      }
      if (tr.json && tr.json.ok) {
        chartPoints = tr.json.points || [];
        hoverIdx = -1;
        drawChart();
        /* table view relief for the chart */
        const tb = $('#chart-table-rows');
        if (tb) {
          tb.textContent = '';
          chartPoints.forEach((p) => {
            const tr3 = document.createElement('tr');
            tr3.innerHTML = '<td class="mono">' + esc(fmt.hour(p.t)) + '</td>' +
              '<td class="num">' + fmt.int(p.count) + '</td>' +
              '<td class="num">' + fmt.int(p.errors) + '</td>' +
              '<td class="num">' + esc(fmt.credits(p.credits_micro)) + '</td>' +
              '<td class="num">' + esc(fmt.ms(p.avg_latency_ms)) + '</td>';
            tb.appendChild(tr3);
          });
        }
      }
    }

    $('#btn-usage-refresh').addEventListener('click', loadUsage);

    /* ---- boot ---- */
    function playFromHash() {
      const m = location.hash.match(/^#play=(.+)$/);
      if (!m) return;
      const name = decodeURIComponent(m[1]);
      if (tools.some((t) => t.name === name)) selectTool(name);
    }
    window.addEventListener('hashchange', playFromHash);
    renderKeyState();
    renderSnippets();
    (async () => {
      const r = await api('/v1/tools?limit=500');
      if (r.json && r.json.ok) {
        tools = r.json.tools || [];
        pickerStatus.textContent = 'Patched. ' + fmt.int(tools.length) + ' tools on the field.';
        playFromHash();
      } else {
        pickerStatus.textContent = NO_SIGNAL;
      }
    })();
  }

  /* ---------------- boot ---------------- */
  document.addEventListener('DOMContentLoaded', () => {
    initCopyButtons(document);
    const page = document.body.dataset.page;
    if (page === 'landing') initLanding();
    else if (page === 'catalog') initCatalog();
    else if (page === 'console') initConsole();
    /* docs + 404: copy buttons only */
  });
})();
