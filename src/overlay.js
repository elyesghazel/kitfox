// kitfox overlay: glow border, agent cursor with curved glide and click ripple, highlight ring,
// caption pill and arrow-key hints. Runs in kitfox's isolated sandbox; the host element is
// pointer-events:none with a closed shadow root, and the snapshot collector skips it.
(() => {
  if (globalThis.__kf) return;
  const AGENT = __KF_AGENT_NAME__;
  const host = document.createElement('div');
  host.id = '__kf_host';
  host.setAttribute('aria-hidden', 'true');
  host.style.cssText = 'all:initial;position:fixed;inset:0;z-index:2147483647;pointer-events:none;';
  const root = host.attachShadow({ mode: 'closed' });
  root.innerHTML = `
  <style>
    :host { all: initial }
    * { box-sizing: border-box }
    .glow { position:fixed; inset:0; pointer-events:none; opacity:0; transition:opacity .35s ease;
      box-shadow: inset 0 0 0 2px rgba(255,138,76,.9), inset 0 0 60px 6px rgba(255,138,76,.28); }
    .glow.on { opacity:1; animation: breathe 2.4s ease-in-out infinite }
    @keyframes breathe { 50% { box-shadow: inset 0 0 0 2px rgba(255,138,76,.55), inset 0 0 90px 10px rgba(255,138,76,.18) } }
    .cursor { position:fixed; left:0; top:0; width:0; height:0; opacity:0; transition:opacity .25s; will-change:transform }
    .cursor.on { opacity:1 }
    .cursor svg { position:absolute; left:-3px; top:-2px; filter: drop-shadow(0 3px 6px rgba(0,0,0,.35)) }
    .tag { position:absolute; left:20px; top:20px; white-space:nowrap; font:600 12px/1 ui-sans-serif,system-ui,sans-serif;
      color:#fff; background:#ff8a4c; padding:5px 9px 6px; border-radius:999px 999px 999px 4px;
      box-shadow:0 4px 14px rgba(255,138,76,.45); letter-spacing:.02em }
    .ripple { position:fixed; width:12px; height:12px; margin:-6px 0 0 -6px; border-radius:50%;
      border:2px solid #ff8a4c; opacity:.9; pointer-events:none; animation: rip .55s ease-out forwards }
    @keyframes rip { to { transform: scale(4.2); opacity:0 } }
    .ring { position:fixed; border:2px solid #ff8a4c; border-radius:8px; background:rgba(255,138,76,.10);
      opacity:0; transition: opacity .2s, left .25s, top .25s, width .25s, height .25s; box-shadow:0 0 0 4px rgba(255,138,76,.15) }
    .ring.on { opacity:1 }
    .cap { position:fixed; left:50%; bottom:26px; transform:translate(-50%,14px); opacity:0; transition:opacity .25s, transform .25s;
      display:flex; gap:10px; align-items:center; background:rgba(20,18,24,.88); color:#f4f1ee; backdrop-filter: blur(8px);
      font:500 14px/1 ui-sans-serif,system-ui,sans-serif; padding:10px 16px; border-radius:999px;
      border:1px solid rgba(255,138,76,.45); box-shadow:0 10px 30px rgba(0,0,0,.35); max-width:80vw }
    .cap.on { opacity:1; transform:translate(-50%,0) }
    .txt { overflow:hidden; text-overflow:ellipsis; white-space:nowrap }
    .dot { flex:none; width:8px; height:8px; border-radius:50%; background:#ff8a4c; animation: pulse 1s ease-in-out infinite }
    @keyframes pulse { 50% { transform:scale(.55); opacity:.5 } }
    .keys { position:fixed; right:22px; bottom:24px; display:flex; gap:6px; opacity:0; transition:opacity .2s }
    .keys.on { opacity:1 }
    .k { width:34px; height:34px; display:grid; place-items:center; border-radius:8px; background:rgba(20,18,24,.85);
      color:#f4f1ee; font:600 15px ui-sans-serif,system-ui; border:1px solid rgba(255,255,255,.14); transition: all .08s }
    .k.hit { background:#ff8a4c; color:#fff; transform:translateY(2px) scale(.94); border-color:#ff8a4c }
  </style>
  <div class="glow"></div>
  <div class="ring"></div>
  <div class="keys"><div class="k" data-k="left">←</div><div class="k" data-k="up">↑</div><div class="k" data-k="down">↓</div><div class="k" data-k="right">→</div></div>
  <div class="cap"><span class="dot"></span><span class="txt"></span></div>
  <div class="cursor">
    <svg width="26" height="30" viewBox="0 0 26 30"><path d="M3 2 L3 22 L8.2 17.4 L11.6 25.5 L15.2 24 L11.8 16 L18.8 15.6 Z" fill="#ff8a4c" stroke="#fff" stroke-width="1.8" stroke-linejoin="round"/></svg>
    <div class="tag"></div>
  </div>`;
  const $ = (s) => root.querySelector(s);
  const glow = $('.glow'), cur = $('.cursor'), ring = $('.ring'), cap = $('.cap'), txt = $('.txt'), keys = $('.keys');
  $('.tag').textContent = AGENT;
  const attach = () => {
    if (host.isConnected) return;
    if (document.documentElement) document.documentElement.appendChild(host);
  };
  if (document.documentElement) attach();
  else document.addEventListener('DOMContentLoaded', attach, { once: true });
  let pos = { x: innerWidth * 0.8, y: innerHeight * 0.85 };
  const place = (x, y) => { cur.style.transform = `translate(${x}px,${y}px)`; pos = { x, y }; };
  place(pos.x, pos.y);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
  const api = {
    start(text) { attach(); glow.classList.add('on'); cur.classList.add('on'); if (text) api.say(text); },
    stop() { glow.classList.remove('on'); cur.classList.remove('on'); cap.classList.remove('on'); ring.classList.remove('on'); keys.classList.remove('on'); },
    destroy() { api.stop(); host.remove(); delete globalThis.__kf; },
    say(text) { attach(); txt.textContent = text; cap.classList.add('on'); },
    hush() { cap.classList.remove('on'); },
    showKeys(on = true) { keys.classList.toggle('on', on); },
    hit(name) { api.showKeys(true); const k = root.querySelector(`.k[data-k="${name}"]`); if (!k) return; k.classList.add('hit'); setTimeout(() => k.classList.remove('hit'), 140); },
    highlight(rect) {
      if (!rect) { ring.classList.remove('on'); return; }
      const p = 6;
      Object.assign(ring.style, { left: rect.x - p + 'px', top: rect.y - p + 'px', width: rect.w + 2 * p + 'px', height: rect.h + 2 * p + 'px' });
      ring.classList.add('on');
    },
    setPos(x, y) { place(x, y); },
    async moveTo(x, y, ms = 650) {
      attach();
      cur.classList.add('on');
      const a = { ...pos }, dx = x - a.x, dy = y - a.y, d = Math.hypot(dx, dy);
      if (d < 2) return;
      const bend = Math.min(120, d * 0.22) * (dx > 0 ? -1 : 1);
      const cx = (a.x + x) / 2 + (-dy / d) * bend, cy = (a.y + y) / 2 + (dx / d) * bend;
      const dur = Math.max(260, Math.min(ms, 260 + d * 0.9));
      const t0 = performance.now();
      await new Promise((res) => {
        const step = (now) => {
          const t = Math.min(1, (now - t0) / dur), e = ease(t), u = 1 - e;
          place(u * u * a.x + 2 * u * e * cx + e * e * x, u * u * a.y + 2 * u * e * cy + e * e * y);
          t < 1 ? requestAnimationFrame(step) : res();
        };
        requestAnimationFrame(step);
        setTimeout(res, dur + 400); // hidden tabs do not run rAF
      });
      place(x, y);
    },
    async click() {
      const r = document.createElement('div'); r.className = 'ripple'; r.style.left = pos.x + 'px'; r.style.top = pos.y + 'px';
      root.appendChild(r); setTimeout(() => r.remove(), 600);
      cur.animate([{ transform: `translate(${pos.x}px,${pos.y}px) scale(1)` }, { transform: `translate(${pos.x}px,${pos.y}px) scale(.82)` }, { transform: `translate(${pos.x}px,${pos.y}px) scale(1)` }], { duration: 180 });
      await sleep(120);
    },
    pos: () => pos,
  };
  globalThis.__kf = api;
  if (__KF_AUTOSTART__) api.start();
})();
