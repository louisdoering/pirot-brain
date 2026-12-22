/* Pirot Brain app. Vanilla JS, no dependencies, works offline. */
(() => {
  "use strict";
  const $ = s => document.querySelector(s);
  const $$ = s => [...document.querySelectorAll(s)];
  const esc = s => String(s ?? "").replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const native = !!(window.ipc && window.ipc.postMessage);
  if (native) document.body.classList.add("native");

  async function api(url, body) {
    const opt = body === undefined ? {} : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) };
    const r = await fetch(url, opt);
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw Object.assign(new Error(j.error || r.statusText), { status: r.status });
    return j;
  }

  /* ------------------------------------------------------------ state */
  let cfg = {}, boot = {};
  let G = { nodes: [], links: [], byId: new Map() };
  let version = -1, offset = null, events = [], syncing = new Set();
  let cur = null, editing = false, wide = false, view = "graph", unseen = 0;
  const store = {
    get: (k, d) => { try { return JSON.parse(localStorage.getItem("pirot." + k)) ?? d; } catch { return d; } },
    set: (k, v) => { try { localStorage.setItem("pirot." + k, JSON.stringify(v)); } catch {} },
  };
  const openFolders = new Set(store.get("open", []));
  let recent = store.get("recent", []);

  /* ------------------------------------------------------------ helpers */
  const fmtN = n => n >= 1e6 ? (n / 1e6).toFixed(1).replace(/\.0$/, "") + "M" : n >= 1e4 ? Math.round(n / 1e3) + "k" : n >= 1e3 ? (n / 1e3).toFixed(1).replace(/\.0$/, "") + "k" : String(n);
  const plural = (n, a, b) => `${fmtN(n)} ${n === 1 ? a : b}`;
  function ago(ms) {
    const s = (Date.now() - ms) / 1000;
    if (s < 45) return "just now";
    if (s < 3600) return Math.round(s / 60) + " min ago";
    if (s < 86400) return Math.round(s / 3600) + " h ago";
    if (s < 86400 * 7) return Math.round(s / 86400) + " d ago";
    return new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
  }
  const clock = ms => new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  function dayLabel(ms) {
    const d = new Date(ms), t = new Date();
    const diff = Math.round((new Date(t.toDateString()) - new Date(d.toDateString())) / 864e5);
    if (diff === 0) return "Today";
    if (diff === 1) return "Yesterday";
    return d.toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long" });
  }
  const bytes = b => b > 1 << 20 ? (b / (1 << 20)).toFixed(1) + " MB" : Math.max(1, Math.round(b / 1024)) + " KB";
  const stemOf = rel => { const f = rel.split("/").pop(); return /\.(md|markdown|mdx|txt)$/i.test(f) ? f.replace(/\.[^.]+$/, "") : f; };
  const isAI = who => who && who !== "you" && who !== "pirot";
  const AI_NAMES = { "claude-code": "Claude Code", codex: "Codex", gemini: "Gemini CLI", opencode: "opencode", "claude-desktop": "Claude Desktop", cursor: "Cursor", vscode: "VS Code", windsurf: "Windsurf", lmstudio: "LM Studio" };
  const aiName = w => AI_NAMES[w] || w;
  // "active now" for 2 minutes after the last call
  const seen = (t, now = Date.now()) => !t ? "Not used yet" : now - t < 120000 ? "Active now" : `Used ${ago(t)}`;

  let toastT;
  // toast(msg) or toast(msg, ms, {label, run}) for one action, e.g. Undo
  function toast(msg, ms = 2800, action) {
    const t = $("#toast");
    t.textContent = msg;
    t.classList.toggle("act", !!action);
    if (action) {
      const b = document.createElement("button");
      b.textContent = action.label;
      b.onclick = () => { t.classList.toggle("show", false); action.run(); };
      t.append(b);
    }
    t.classList.add("show");
    clearTimeout(toastT);
    toastT = setTimeout(() => t.classList.remove("show"), ms);
  }

  async function copy(text, msg = "Copied") {
    try { await navigator.clipboard.writeText(text); }
    catch {
      const ta = document.createElement("textarea");
      ta.value = text; document.body.appendChild(ta); ta.select();
      document.execCommand("copy"); ta.remove();
    }
    toast(msg);
  }

  // the window has no title bar: dragging empty chrome moves it
  document.addEventListener("mousedown", e => {
    if (!native || e.button !== 0 || !e.target.hasAttribute?.("data-drag")) return;
    window.ipc.postMessage("drag");
  });

  const PX = window.PirotPixels;
  const ICON = {
    doc: PX.icon("doc"), code: PX.icon("code"), folder: PX.icon("folder"), link: PX.icon("link"),
    tw: PX.icon("tw"), cmd: PX.icon("cmd"), plus: PX.icon("plus"),
  };
  const P = Object.fromEntries(["type", "by", "time", "tags", "size", "links", "sum"].map(k => [k, PX.icon(k)]));
  $$("[data-px]").forEach(el => { el.outerHTML = PX.icon(el.dataset.px, el.dataset.px === "drop" ? "big" : "ic", el.dataset.px === "drop" ? 36 : 16); });

  /* ------------------------------------------------------------ settings + theme */
  const mq = matchMedia("(prefers-color-scheme: dark)");
  function applyCfg() {
    const root = document.documentElement;
    const theme = cfg.theme === "system" ? (mq.matches ? "dark" : "light") : (cfg.theme || "light");
    root.dataset.theme = theme;
    root.dataset.font = cfg.font || "sans";
    root.dataset.motion = cfg.motion === false ? "off" : "on";
    $("#pirot").classList.toggle("off", cfg.companion === false);
    if (window.Pirot) Pirot.redraw();
    readColors();
    graphDirty = true;
    kick();
  }
  mq.addEventListener("change", () => cfg.theme === "system" && applyCfg());

  /* the logged-in person's name from the system, so every Mac shows its own user */
  const me = () => esc(boot?.user || "You");
  async function setCfg(patch) {
    Object.assign(cfg, patch);
    applyCfg();
    try {
      boot = await api("/api/config", patch);
      cfg = boot.config;
    } catch (e) { toast(e.message); }
    if ("graph_sources" in patch || "extensions" in patch) loadGraph(true);
  }

  /* ------------------------------------------------------------ graph */
  const cv = $("#graph"), ctx = cv.getContext("2d");
  let W = 0, H = 0, dpr = 1;
  const cam = { x: 0, y: 0, k: 1 };
  let N = [], L = [], alpha = 0, hover = null, graphDirty = true, raf = 0, pulses = [], intro = 0;
  let colors = {}, autoFit = false, mine = false; // mine: the user moved the camera, so leave it alone
  function readColors() {
    const cs = getComputedStyle(document.documentElement);
    const v = k => cs.getPropertyValue(k).trim();
    const light = document.documentElement.dataset.theme === "light";
    colors = {
      mem: light ? "#354B60" : "#B8D0DE",
      ai: light ? "#101820" : "#F0F5F7",
      src: light ? "#A9BFCE" : "#3F5B74",
      folder: light ? "#7394AC" : "#7394AC",
      edge: light ? "rgba(53,75,96,.18)" : "rgba(184,208,222,.14)",
      tree: light ? "rgba(53,75,96,.08)" : "rgba(184,208,222,.06)",
      hiEdge: light ? "rgba(16,24,32,.55)" : "rgba(240,245,247,.55)",
      label: v("--soft"), labelHi: v("--hi"), muted: v("--muted"), bg: v("--bg"), sheet: v("--sheet"),
      pulse: light ? "#354B60" : "#F0F5F7",
    };
    renderLegend();
  }

  /* islands: notes that link to each other share one quiet colour, so topics stand apart
     without the graph turning into confetti. Six hues, picked to sit next to the blues. */
  const HUES = {
    light: ["#2F7A78", "#B7862F", "#B25F6E", "#6D5A9C", "#5F7F3E", "#3F82B5"],
    dark: ["#6CC3B9", "#E2B860", "#E58FA0", "#A796DA", "#A3C47A", "#7DB9E8"],
  };
  const hue = i => i == null ? null : HUES[document.documentElement.dataset.theme === "light" ? "light" : "dark"][i];
  let groups = [];
  const hueOf = new Map(); // group key -> hue index, kept while the app runs so colours don't jump
  function computeGroups() {
    const mem = N.filter(n => !n.folder && !n.s);
    const adj = new Map(mem.map(n => [n, []]));
    for (const l of L) if (!l.tree && adj.has(l.a) && adj.has(l.b)) { adj.get(l.a).push(l.b); adj.get(l.b).push(l.a); }
    // label propagation, hubs first, so each island takes its hub's label
    const order = [...mem].sort((a, b) => b.d - a.d || (a.id < b.id ? -1 : 1));
    const lab = new Map(order.map((n, i) => [n, i]));
    for (let it = 0; it < 12; it++) {
      let changed = 0;
      for (const n of order) {
        const nb = adj.get(n); if (!nb.length) continue;
        const cnt = new Map();
        for (const m of nb) cnt.set(lab.get(m), (cnt.get(lab.get(m)) || 0) + 1);
        let best = lab.get(n), bc = cnt.get(best) || 0;
        for (const [l, c] of cnt) if (c > bc || (c === bc && l < best)) { best = l; bc = c; }
        if (best !== lab.get(n)) { lab.set(n, best); changed++; }
      }
      if (!changed) break;
    }
    const by = new Map();
    for (const n of mem) { const l = lab.get(n); if (!by.has(l)) by.set(l, []); by.get(l).push(n); }
    const gs = [...by.values()].filter(g => g.length >= 3).map(g => {
      g.sort((a, b) => b.d - a.d);
      return { key: "m:" + g[0].id, name: g[0].t, nodes: g, hub: g[0] };
    });
    // every linked folder is an island of its own
    const src = new Map();
    for (const n of N) if (n.s && !n.folder) { const k = n.r.split("/")[1] || ""; if (!src.has(k)) src.set(k, []); src.get(k).push(n); }
    for (const [k, g] of src) if (g.length >= 3) gs.push({ key: "s:" + k, name: k, nodes: g, src: true });
    gs.sort((a, b) => (a.src - b.src) || b.nodes.length - a.nodes.length);
    for (const n of N) n.hi = null;
    const taken = new Set(), keep = gs.slice(0, 6);
    for (const g of keep) if (hueOf.has(g.key) && !taken.has(hueOf.get(g.key))) { g.hi = hueOf.get(g.key); taken.add(g.hi); }
    for (const g of keep) if (g.hi == null) { g.hi = [0, 1, 2, 3, 4, 5].find(i => !taken.has(i)); taken.add(g.hi); hueOf.set(g.key, g.hi); }
    for (const g of keep) for (const n of g.nodes) n.hi = g.hi;
    groups = keep;
    renderLegend();
  }
  function renderLegend() {
    const light = document.documentElement.dataset.theme === "light";
    const chips = groups.map((g, i) => `<button data-g="${i}" title="Show ${esc(g.name)} (${g.nodes.length})"><i style="background:${hue(g.hi)}"></i>${esc(g.name.length > 22 ? g.name.slice(0, 21) + "…" : g.name)}</button>`).join("");
    $("#legend").innerHTML = chips +
      `<span class="lg-key"><i style="background:${colors.mem};box-shadow:0 0 0 3px ${light ? "rgba(53,75,96,.18)" : "rgba(184,208,222,.24)"}"></i>Written by AI</span>` +
      `<span class="lg-key"><i class="ring"></i>Folder</span>` +
      (G.rels?.length ? `<button class="lg-rel${showRels ? " on" : ""}" data-rels title="Show typed relations as arrows (depends on, part of, replaces …)"><i class="arrow"></i>Relations ${G.rels.length}</button>` : "");
  }
  let showRels = localStorage.getItem("pirot.rels") === "1";
  /* focus modes: every dot stays where it is, the ones that don't match step back */
  let gmode = "";
  const gmatch = p => {
    const n = G.byId?.get(p.id); if (!n) return false;
    if (gmode === "fresh") return n.tier === "fresh";
    if (gmode === "archive") return n.tier === "archive";
    if (gmode === "ai") return !!n.by;
    if (gmode === "care") return !!health?.issues.some(i => i.items.includes(n.id));
    return true;
  };
  $("#gmodes").addEventListener("click", e => {
    const b = e.target.closest("[data-gm]"); if (!b) return;
    gmode = b.dataset.gm;
    $$("#gmodes button").forEach(x => x.classList.toggle("on", x === b));
    graphDirty = true; kick();
    const hits = N.filter(p => !p.folder && gmatch(p));
    if (gmode && hits.length) fit(hits);
    else if (gmode) toast({ fresh: "Nothing changed in the last 14 days.", ai: "No memories by an AI yet.", care: "Nothing needs care.", archive: "Nothing in the archive yet." }[gmode]);
  });
  $("#legend").addEventListener("click", e => {
    if (e.target.closest("[data-rels]")) { showRels = !showRels; localStorage.setItem("pirot.rels", showRels ? "1" : "0"); renderLegend(); graphDirty = true; kick(); return; }
    const b = e.target.closest("[data-g]"); if (!b) return;
    const g = groups[+b.dataset.g]; if (!g) return;
    fit(g.nodes);
    const now = performance.now();
    g.nodes.slice(0, 40).forEach((n, i) => pulses.push({ node: n, t0: now + 200 + i * 18, write: false }));
    kick();
  });

  function resize() {
    const r = cv.getBoundingClientRect();
    dpr = window.devicePixelRatio || 1;
    W = r.width; H = r.height;
    cv.width = Math.max(1, W * dpr); cv.height = Math.max(1, H * dpr);
    if (!mine && W && N.length) fit(null, true); // the window opens small and grows: keep everything in view
    graphDirty = true; kick();
  }
  new ResizeObserver(resize).observe(cv);

  /* the layout is remembered, so the graph is there at once and every note keeps its place */
  let placesT = 0;
  const placesKey = () => "places:" + (G.stats?.root || "");
  function keepPlaces() {
    if (placesT || N.length > 6000) return;
    placesT = setTimeout(() => { placesT = 0; store.set(placesKey(), Object.fromEntries(N.map(n => [n.id, [Math.round(n.x), Math.round(n.y)]]))); }, 1500);
  }
  function buildGraph(data) {
    const first = !N.length, saved = first ? store.get(placesKey(), {}) : {};
    const old = first ? new Map(Object.entries(saved).map(([id, [x, y]]) => [id, { x, y }])) : new Map(N.map(n => [n.id, n]));
    const spread = 14 * Math.sqrt(data.nodes.length + 1);
    let placed = 0;
    const showSrc = cfg.graph_sources !== false;
    const nodes = [], links = [], fmap = new Map();
    const center = () => { const i = ++placed, a = i * 2.39996, r = Math.min(spread, 40 + 26 * Math.sqrt(i)); return [Math.cos(a) * r, Math.sin(a) * r]; };
    const folder = path => {
      if (!path) return null;
      if (fmap.has(path)) return fmap.get(path);
      const id = "f:" + path, o = old.get(id);
      const parent = folder(path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
      const [x, y] = o ? [o.x, o.y] : parent ? [parent.x + (Math.random() - .5) * 40, parent.y + (Math.random() - .5) * 40] : center();
      const f = { id, t: path.split("/").pop(), path, folder: true, x, y, vx: 0, vy: 0, d: 0, rad: 3.2, src: path.startsWith("Sources") };
      if (path === "Sources") f.t = "Linked folders";
      fmap.set(path, f); nodes.push(f);
      if (parent) links.push({ a: f, b: parent, tree: true });
      return f;
    };
    for (const n of data.nodes) {
      if (n.s && !showSrc) continue;
      const o = old.get(n.id);
      const dir = n.r.includes("/") ? n.r.slice(0, n.r.lastIndexOf("/")) : "";
      const f = folder(dir);
      const [x, y] = o ? [o.x, o.y] : f ? [f.x + (Math.random() - .5) * 30, f.y + (Math.random() - .5) * 30] : center();
      const node = { ...n, x, y, vx: o?.vx || 0, vy: o?.vy || 0, rad: n.s ? 2.4 + Math.min(3, Math.sqrt(n.d) * .8) : 3.6 + Math.min(9, Math.sqrt(n.d) * 1.9) };
      nodes.push(node);
      if (f) { links.push({ a: node, b: f, tree: true }); f.d++; }
    }
    const byId = new Map(nodes.map(n => [n.id, n]));
    for (const [a, b] of data.links) {
      const A = byId.get(a), B = byId.get(b);
      if (A && B) links.push({ a: A, b: B });
    }
    for (const f of fmap.values()) f.rad = 2.6 + Math.min(5, Math.sqrt(f.d) * .7);
    const small = Math.min(1, Math.max(.5, Math.pow(1200 / data.nodes.length, .3)));
    for (const n of byId.values()) n.rad *= small;
    N = nodes; L = links;
    G.byIdNode = byId;
    const known = nodes.filter(n => old.has(n.id)).length;
    alpha = !known ? 1 : first ? (known === nodes.length ? .02 : .3) : known === nodes.length && old.size === nodes.length ? Math.max(alpha, .06) : Math.max(alpha, .3);
    if (first && nodes.length) {
      // settle most of the way before the first picture instead of showing a knot that unfolds
      const t0 = performance.now();
      while (alpha > .12 && performance.now() - t0 < 140) step();
      intro = performance.now(); autoFit = alpha > .06;
      fit(null, true);
    }
    graphDirty = true; kick();
  }

  const head = new Int32Array(1 << 14);
  let next = new Int32Array(0), gx = next, gy = next;
  function step() {
    const n = N.length;
    if (!n) return;
    // repulsion via a uniform grid in flat arrays: O(n), every pair is looked at once
    const cell = 90, mask = head.length - 1;
    if (next.length < n) { next = new Int32Array(n); gx = new Int32Array(n); gy = new Int32Array(n); }
    head.fill(-1);
    const rep = 450 * alpha;
    for (let i = 0; i < n; i++) {
      const p = N[i], cx = Math.floor(p.x / cell), cy = Math.floor(p.y / cell);
      gx[i] = cx; gy[i] = cy;
      for (let dx = -1; dx <= 1; dx++) for (let dy = -1; dy <= 1; dy++) {
        const X = cx + dx, Y = cy + dy;
        for (let j = head[(Math.imul(X, 73856093) ^ Math.imul(Y, 19349663)) & mask]; j >= 0; j = next[j]) {
          if (gx[j] !== X || gy[j] !== Y) continue;
          const q = N[j];
          let x = p.x - q.x, y = p.y - q.y, d2 = x * x + y * y;
          if (d2 > cell * cell) continue;
          if (d2 < .01) { x = Math.random() - .5; y = Math.random() - .5; d2 = .25; }
          const f = rep / d2;
          x *= f; y *= f;
          p.vx += x; p.vy += y; q.vx -= x; q.vy -= y;
        }
      }
      const h = (Math.imul(cx, 73856093) ^ Math.imul(cy, 19349663)) & mask;
      next[i] = head[h]; head[h] = i;
    }
    for (const l of L) {
      const a = l.a, b = l.b, x = b.x - a.x, y = b.y - a.y, d = Math.sqrt(x * x + y * y) || 1;
      const len = l.tree ? (a.src ? 16 : 34) + a.rad : 70, s = (l.tree ? .06 : .045) * alpha;
      const f = (d - len) / d * s;
      a.vx += x * f; a.vy += y * f; b.vx -= x * f; b.vy -= y * f;
    }
    const g = .012 * alpha * Math.min(1, Math.sqrt(600 / n));
    for (const p of N) {
      p.vx -= p.x * g; p.vy -= p.y * g;
      if (p.fixed) { p.vx = p.vy = 0; continue; }
      p.vx *= .78; p.vy *= .78;
      const v = Math.hypot(p.vx, p.vy);
      if (v > 30) { p.vx *= 30 / v; p.vy *= 30 / v; }
      p.x += p.vx; p.y += p.vy;
    }
    alpha *= .982;
    if (alpha < .06 && alpha > .015) keepPlaces();
    if (autoFit && alpha < .06) { autoFit = false; if (!mine) fit(); }
  }

  let steps = 0;
  function kick() { if (!raf) raf = requestAnimationFrame(frame); }
  function frame(t) {
    raf = 0;
    if (view !== "graph" && !pulses.length) return;
    const moving = alpha > .015;
    if (moving) { const t0 = performance.now(); do step(); while (performance.now() - t0 < 5 && alpha > .015 && ++steps % 3); }
    if (moving || graphDirty || pulses.length || camAnim || t - intro < 800) { draw(t); graphDirty = false; }
    if (alpha > .015 || pulses.length || camAnim || t - intro < 800) kick();
  }

  // the dotted paper under the graph moves and scales with the camera
  let paperSig = "";
  function paper() {
    let g = 24 * cam.k; while (g < 14) g *= 2; while (g > 48) g /= 2;
    const ox = ((W / 2 - cam.x * cam.k) % g + g) % g, oy = ((H / 2 - cam.y * cam.k) % g + g) % g;
    const sig = `${g.toFixed(1)} ${ox.toFixed(1)} ${oy.toFixed(1)}`;
    if (sig === paperSig) return;
    paperSig = sig;
    const v = $("#v-graph").style;
    v.backgroundSize = `${g}px ${g}px`; v.backgroundPosition = `${ox}px ${oy}px`;
  }
  const toScreen = (x, y) => [(x - cam.x) * cam.k + W / 2, (y - cam.y) * cam.k + H / 2];
  const toWorld = (x, y) => [(x - W / 2) / cam.k + cam.x, (y - H / 2) / cam.k + cam.y];

  // round dots drawn once per colour and size, then copied: thousands of nodes cost almost nothing
  const stamps = new Map();
  function stamp(style, q) {
    const key = style + q + "@" + dpr; let c = stamps.get(key);
    if (!c) {
      if (stamps.size > 600) stamps.clear();
      c = document.createElement("canvas"); c.width = c.height = Math.ceil((q + 2) * dpr);
      const x = c.getContext("2d"); x.fillStyle = style; x.beginPath(); x.arc(c.width / 2, c.width / 2, q / 2 * dpr, 0, 6.2832); x.fill();
      stamps.set(key, c);
    }
    return c;
  }
  function draw(t) {
    if (camAnim) stepCam(t);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, H);
    paper();
    if (!N.length) return;
    const fade = cfg.motion === false ? 1 : Math.max(0, Math.min(1, (t - intro) / 250));
    ctx.globalAlpha = fade;
    ctx.translate(W / 2, H / 2); ctx.scale(cam.k, cam.k); ctx.translate(-cam.x, -cam.y);
    const focus = hover || (cur && G.byIdNode?.get(cur.id)) || null;
    const nb = new Set();
    if (focus) { nb.add(focus); for (const l of L) { if (l.a === focus) nb.add(l.b); else if (l.b === focus) nb.add(l.a); } }
    const lw = 1 / cam.k;
    const vx0 = cam.x - W / 2 / cam.k, vx1 = cam.x + W / 2 / cam.k, vy0 = cam.y - H / 2 / cam.k, vy1 = cam.y + H / 2 / cam.k;
    const seen = l => { const a = l.a, b = l.b; return !((a.x < vx0 && b.x < vx0) || (a.x > vx1 && b.x > vx1) || (a.y < vy0 && b.y < vy0) || (a.y > vy1 && b.y > vy1)); };
    // edges
    ctx.lineWidth = lw;
    ctx.strokeStyle = colors.tree; ctx.beginPath();
    for (const l of L) if (l.tree && seen(l)) { ctx.moveTo(l.a.x, l.a.y); ctx.lineTo(l.b.x, l.b.y); }
    ctx.stroke();
    ctx.strokeStyle = colors.edge; ctx.beginPath();
    const tinted = new Map();
    for (const l of L) {
      if (l.tree || (focus && (l.a === focus || l.b === focus)) || !seen(l)) continue;
      if (l.a.hi != null && l.a.hi === l.b.hi) { let b = tinted.get(l.a.hi); if (!b) tinted.set(l.a.hi, b = []); b.push(l); continue; }
      ctx.moveTo(l.a.x, l.a.y); ctx.lineTo(l.b.x, l.b.y);
    }
    ctx.stroke();
    ctx.globalAlpha = fade * (focus ? .25 : .42) * Math.max(.3, Math.min(1, 4000 / L.length));
    for (const [hi, ls] of tinted) {
      ctx.strokeStyle = hue(hi); ctx.beginPath();
      for (const l of ls) { ctx.moveTo(l.a.x, l.a.y); ctx.lineTo(l.b.x, l.b.y); }
      ctx.stroke();
    }
    ctx.globalAlpha = fade;
    if (focus) {
      ctx.strokeStyle = colors.hiEdge; ctx.lineWidth = 1.3 * lw; ctx.beginPath();
      for (const l of L) if (l.a === focus || l.b === focus) { ctx.moveTo(l.a.x, l.a.y); ctx.lineTo(l.b.x, l.b.y); }
      ctx.stroke();
    }
    // typed relations: arrows with their kind, always for the focused note, all when switched on
    if (G.rels?.length && G.byIdNode) {
      ctx.font = `${11 / cam.k}px -apple-system, BlinkMacSystemFont, system-ui, sans-serif`;
      ctx.textAlign = "center"; ctx.textBaseline = "middle";
      for (const [f, to, kind] of G.rels) {
        const a = G.byIdNode.get(f), b = G.byIdNode.get(to);
        if (!a || !b || !(showRels || a === focus || b === focus)) continue;
        const dx = b.x - a.x, dy = b.y - a.y, d = Math.hypot(dx, dy) || 1, ux = dx / d, uy = dy / d;
        const x1 = a.x + ux * (a.rad + 3), y1 = a.y + uy * (a.rad + 3), x2 = b.x - ux * (b.rad + 4), y2 = b.y - uy * (b.rad + 4);
        const old = kind === "supersedes";
        ctx.strokeStyle = ctx.fillStyle = old ? colors.muted || colors.edge : colors.hiEdge;
        ctx.globalAlpha = fade * (focus && a !== focus && b !== focus ? .3 : .9);
        ctx.lineWidth = 1.2 * lw; ctx.setLineDash(old ? [4 * lw, 3 * lw] : []);
        ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke(); ctx.setLineDash([]);
        const s = 6 * lw;
        ctx.beginPath(); ctx.moveTo(x2, y2); ctx.lineTo(x2 - ux * s - uy * s * .6, y2 - uy * s + ux * s * .6); ctx.lineTo(x2 - ux * s + uy * s * .6, y2 - uy * s - ux * s * .6); ctx.closePath(); ctx.fill();
        if (cam.k > .7 || a === focus || b === focus) {
          ctx.globalAlpha *= .85;
          ctx.fillText(kind === "supersedes" ? "replaces" : kind.replace(/_/g, " "), (x1 + x2) / 2 - uy * 8 * lw, (y1 + y2) / 2 + ux * 8 * lw);
        }
      }
      ctx.globalAlpha = fade;
    }
    // nodes, one path per colour and strength, so thousands of them stay smooth
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const k = cam.k, motion = cfg.motion !== false, since = t - intro;
    const popping = motion && since < 700;
    const fills = new Map(), halos = new Map(), rings = new Map(), many = N.length > 800;
    const put = (m, style, a, x, y, r) => {
      if (many && m !== rings) { const q = Math.max(1, Math.round(r * 2)), im = stamp(style, q), w = im.width / dpr; ctx.globalAlpha = fade * a; ctx.drawImage(im, x - w / 2, y - w / 2, w, w); return; }
      const key = style + "|" + a.toFixed(2); let b = m.get(key); if (!b) m.set(key, b = { style, a, p: new Path2D() }); b.p.moveTo(x + r, y); b.p.arc(x, y, r, 0, 6.2832); };
    for (let i = 0; i < N.length; i++) {
      const p = N[i], x = (p.x - cam.x) * k + W / 2, y = (p.y - cam.y) * k + H / 2;
      if (x < -40 || x > W + 40 || y < -40 || y > H + 40) continue;
      let r = Math.max(1.3, p.rad * k);
      if (popping) {
        const a = Math.min(1, (since - (i % 40) * 6) / 320);
        if (a <= 0) continue;
        r *= 1 - Math.pow(1 - a, 3);
      }
      let a = (focus && !nb.has(p) ? .28 : 1) * (gmode && !p.folder && !gmatch(p) ? .12 : 1);
      if (p.folder) { put(rings, colors.folder, a, x, y, r); continue; }
      const h = hue(p.hi), c = h || (p.s ? colors.src : p.by ? colors.ai : colors.mem);
      if (h && p.s) a *= .55;
      put(fills, c, a, x, y, r);
      if (p.by && !p.s && r > 2) put(halos, c, a * .2, x, y, r + Math.min(5, 2 + r * .4));
    }
    const paint = (m, how) => { for (const b of m.values()) { ctx.globalAlpha = fade * b.a; if (how) { ctx.strokeStyle = b.style; ctx.lineWidth = 1.5; ctx.stroke(b.p); } else { ctx.fillStyle = b.style; ctx.fill(b.p); } } };
    paint(halos); paint(fills); paint(rings, true);
    ctx.globalAlpha = fade;
    const sel = cur && G.byIdNode?.get(cur.id);
    if (sel) {
      const [x, y] = toScreen(sel.x, sel.y);
      ctx.strokeStyle = colors.labelHi; ctx.lineWidth = 1.75;
      ctx.beginPath(); ctx.arc(x, y, sel.rad * k + 5, 0, 6.2832); ctx.stroke();
    }
    // pulses: what the AI is touching right now
    const now = performance.now();
    pulses = pulses.filter(p => now - p.t0 < 1600);
    for (const p of pulses) {
      const n = p.node, a = (now - p.t0) / 1600; if (a < 0) continue;
      const e = 1 - Math.pow(1 - a, 3), [x, y] = toScreen(n.x, n.y), r = n.rad * k;
      ctx.strokeStyle = ctx.fillStyle = hue(n.hi) || colors.pulse;
      ctx.globalAlpha = .22 * (1 - a); ctx.beginPath(); ctx.arc(x, y, r + 4 + e * (p.write ? 34 : 20), 0, 6.2832); ctx.fill();
      ctx.globalAlpha = .9 * (1 - a); ctx.lineWidth = 2; ctx.beginPath(); ctx.arc(x, y, r + 3 + e * (p.write ? 34 : 20), 0, 6.2832); ctx.stroke();
      if (p.write && a > .15) { const e2 = 1 - Math.pow(1 - (a - .15) / .85, 3); ctx.globalAlpha = .6 * (1 - a); ctx.beginPath(); ctx.arc(x, y, r + 3 + e2 * 18, 0, 6.2832); ctx.stroke(); }
    }
    ctx.globalAlpha = fade;
    // labels
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.textAlign = "center"; ctx.textBaseline = "top";
    const fs = 11.5;
    ctx.font = `${fs}px -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif`;
    const hubs = topHubs;
    const drawn = new Map(), room = 34 + Math.round(W * H / 9000);
    let count = 0;
    ctx.lineJoin = "round"; ctx.lineWidth = 3.5; ctx.strokeStyle = colors.sheet;
    for (const p of byDegree) {
      if (count >= room && !nb.has(p) && p !== sel) continue;
      const k = cam.k;
      let show = cfg.labels || nb.has(p) || p === sel;
      if (!show) {
        if (p.folder) show = k > .7 && (!p.path.includes("/") || k > 1.3) || hubs.has(p);
        else show = hubs.has(p) || (k > 1.5 && p.d > 0) || k > 2.4;
      }
      if (!show) continue;
      const [sx, sy] = toScreen(p.x, p.y);
      if (sx < -80 || sx > W + 80 || sy < -20 || sy > H + 20) continue;
      const y = sy + p.rad * k + 4;
      // skip labels that would overlap one already drawn (cheap collision test)
      const gx = Math.floor(sx / 70), gy = Math.floor(y / 13);
      let hit = false;
      if (!nb.has(p)) for (let i = -1; i < 2 && !hit; i++) for (let j = -1; j < 2 && !hit; j++) { const d = drawn.get((gx + i) * 4096 + gy + j); hit = !!d && Math.abs(d[0] - sx) < 70 && Math.abs(d[1] - y) < 13; }
      if (hit) continue;
      drawn.set(gx * 4096 + gy, [sx, y]); count++;
      const txt = p.t.length > 34 ? p.t.slice(0, 32) + "…" : p.t;
      ctx.globalAlpha = fade * (focus && !nb.has(p) ? .3 : 1);
      ctx.fillStyle = p === focus || p === sel ? colors.labelHi : p.folder ? colors.muted : colors.label;
      ctx.strokeText(txt, sx, y); // a thin edge in the paper colour keeps names readable over lines
      ctx.fillText(txt, sx, y);
    }
    ctx.globalAlpha = 1;
  }
  let topHubs = new Set(), byDegree = [];
  function computeHubs() {
    byDegree = [...N].sort((a, b) => (b.folder ? 1e3 : b.d) - (a.folder ? 1e3 : a.d));
    const files = N.filter(n => !n.folder && n.d > 0).sort((a, b) => b.d - a.d);
    topHubs = new Set(files.slice(0, Math.max(6, Math.min(14, files.length >> 3))));
    if (N.filter(n => !n.folder).length <= 24) for (const n of N) topHubs.add(n);
  }

  // camera animation
  let camAnim = null;
  function animCam(x, y, k) {
    if (cfg.motion === false) { Object.assign(cam, { x, y, k }); graphDirty = true; kick(); return; }
    camAnim = { from: { ...cam }, to: { x, y, k }, t0: performance.now() };
    kick();
  }
  function stepCam(t) {
    const a = Math.min(1, (t - camAnim.t0) / 520), e = 1 - Math.pow(1 - a, 3);
    for (const k of ["x", "y", "k"]) cam[k] = camAnim.from[k] + (camAnim.to[k] - camAnim.from[k]) * e;
    if (a >= 1) camAnim = null;
  }
  function visibleW() { return $("#doc").classList.contains("open") && !$("#doc").classList.contains("page") ? W - $("#doc").offsetWidth : W; }
  function fit(only, now) {
    mine = !!only?.length;
    const pts = only?.length ? only : N.length ? N : [{ x: 0, y: 0 }];
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const p of pts) { x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y); }
    const vw = visibleW();
    const k = Math.min(only ? 1.8 : 2.2, Math.max(.08, Math.min((vw - 160) / (x1 - x0 + 1), (H - 160) / (y1 - y0 + 1))));
    const x = (x0 + x1) / 2 + (W - vw) / 2 / k, y = (y0 + y1) / 2;
    if (now) { camAnim = null; Object.assign(cam, { x, y, k }); graphDirty = true; kick(); } else animCam(x, y, k);
  }
  function centerOn(n) {
    if (!n) return;
    const vw = visibleW(), k = Math.max(cam.k, 1.1);
    const [sx, sy] = toScreen(n.x, n.y);
    if (sx > 60 && sx < vw - 60 && sy > 60 && sy < H - 60 && cam.k >= 1) return;
    mine = true;
    animCam(n.x + (W - vw) / 2 / k, n.y, k);
  }

  // interaction
  function pick(mx, my) {
    const [wx, wy] = toWorld(mx, my);
    let best = null, bd = Infinity;
    for (const p of N) {
      const d = Math.hypot(p.x - wx, p.y - wy), r = p.rad + 6 / cam.k;
      if (d < r && d < bd) { bd = d; best = p; }
    }
    return best;
  }
  let drag = null;
  cv.addEventListener("pointerdown", e => {
    const r = cv.getBoundingClientRect(), mx = e.clientX - r.left, my = e.clientY - r.top;
    const n = pick(mx, my);
    drag = { n, sx: e.clientX, sy: e.clientY, cx: cam.x, cy: cam.y, moved: false };
    camAnim = null;
    cv.setPointerCapture(e.pointerId);
    cv.classList.add("drag");
  });
  cv.addEventListener("pointermove", e => {
    const r = cv.getBoundingClientRect(), mx = e.clientX - r.left, my = e.clientY - r.top;
    if (drag) {
      const dx = e.clientX - drag.sx, dy = e.clientY - drag.sy;
      if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
      if (drag.n && drag.moved) {
        const [wx, wy] = toWorld(mx, my);
        drag.n.x = wx; drag.n.y = wy; drag.n.fixed = true;
        alpha = Math.max(alpha, .25);
      } else if (!drag.n) {
        mine = true; cam.x = drag.cx - dx / cam.k; cam.y = drag.cy - dy / cam.k;
      }
      graphDirty = true; kick();
      return;
    }
    const n = pick(mx, my);
    if (n !== hover) { hover = n; cv.classList.toggle("over", !!n); graphDirty = true; kick(); }
  });
  cv.addEventListener("pointerup", e => {
    cv.classList.remove("drag");
    if (!drag) return;
    const d = drag; drag = null;
    if (d.n) d.n.fixed = false;
    if (!d.moved && d.n) {
      if (d.n.folder) revealFolder(d.n.path);
      else openDoc(d.n.id);
    }
  });
  cv.addEventListener("pointerleave", () => { if (hover && !drag) { hover = null; graphDirty = true; kick(); } });
  cv.addEventListener("dblclick", e => { if (!pick(e.offsetX, e.offsetY)) fit(); });
  cv.addEventListener("wheel", e => {
    e.preventDefault();
    camAnim = null; mine = true;
    const r = cv.getBoundingClientRect(), mx = e.clientX - r.left, my = e.clientY - r.top;
    // pinch (ctrlKey) and mouse wheels zoom; two-finger trackpad scroll pans
    const trackpadPan = !e.ctrlKey && (Math.abs(e.deltaX) > 0 || (e.deltaMode === 0 && Math.abs(e.deltaY) < 40 && !Number.isInteger(e.deltaY)));
    if (trackpadPan) { cam.x += e.deltaX / cam.k; cam.y += e.deltaY / cam.k; }
    else {
      const [wx, wy] = toWorld(mx, my);
      const f = Math.exp(-e.deltaY * (e.ctrlKey ? .012 : .0022));
      cam.k = Math.min(6, Math.max(.05, cam.k * f));
      const [nx, ny] = toWorld(mx, my);
      cam.x += wx - nx; cam.y += wy - ny;
    }
    graphDirty = true; kick();
  }, { passive: false });
  $("#zIn").onclick = () => { mine = true; animCam(cam.x, cam.y, Math.min(6, cam.k * 1.4)); };
  $("#zOut").onclick = () => { mine = true; animCam(cam.x, cam.y, Math.max(.05, cam.k / 1.4)); };
  $("#zFit").onclick = () => fit();

  async function loadGraph(force) {
    const g = await api("/api/graph");
    version = g.version;
    G.nodes = g.nodes; G.links = g.links; G.tags = g.tags; G.stats = g.stats; G.rels = g.rels || [];
    G.byId = new Map(g.nodes.map(n => [n.id, n]));
    buildGraph(g);
    computeHubs();
    computeGroups();
    renderTree();
    renderStats();
    if (health) loadHealth();
    $("#emptyGraph").hidden = g.nodes.length > 0;
    if (view === "activity") renderActivity();
    // the open note changed or went away outside this window
    if (cur && !editing && !saveBusy) {
      const n = G.byId.get(cur.id);
      if (!n) closeDoc();
      else if (n.m !== cur.mtime) reopen();
    }
    if (force) alpha = Math.max(alpha, .6);
  }

  function renderStats() {
    const s = G.stats || {};
    $("#stats").textContent = [plural(s.notes || 0, "memory", "memories"), s.files ? plural(s.files, "linked file", "linked files") : "", `${fmtN(s.tokens || 0)} tokens`].filter(Boolean).join(", ");
    setCrumbs();
  }
  function setCrumbs() {
    $("#crumbs").textContent = { activity: "Activity", review: "Review", health: "Health" }[view] || "Graph";
  }

  /* ------------------------------------------------------------ sidebar tree */
  function treeOf(prefixFilter) {
    const root = { dirs: new Map(), files: [], count: 0 };
    for (const n of G.nodes) {
      if (!prefixFilter(n.r)) continue;
      const parts = n.r.split("/");
      let node = root;
      root.count++;
      const start = n.r.startsWith("Sources/") ? 2 : 0;
      for (let i = start; i < parts.length - 1; i++) {
        let d = node.dirs.get(parts[i]);
        if (!d) node.dirs.set(parts[i], d = { dirs: new Map(), files: [], count: 0, path: parts.slice(0, i + 1).join("/") });
        d.count++;
        node = d;
      }
      node.files.push(n);
    }
    return root;
  }
  function rowsOf(node, depth, out) {
    const dirs = [...node.dirs.entries()].sort((a, b) => a[0].localeCompare(b[0]));
    for (const [name, d] of dirs) {
      const open = openFolders.has(d.path);
      out.push(`<div class="row${open ? " open" : ""}" data-folder="${esc(d.path)}" style="padding-left:${4 + depth * 14}px" role="treeitem" aria-expanded="${open}"><span class="tw">${ICON.tw}</span>${ICON.folder}<span class="nm">${esc(name)}</span><span class="ct">${d.count}</span></div>`);
      if (open) rowsOf(d, depth + 1, out);
    }
    const files = node.files.slice().sort((a, b) => a.t.localeCompare(b.t));
    const max = node.showAll ? Infinity : 300;
    files.slice(0, max).forEach(n => {
      out.push(`<div class="row${cur && cur.id === n.id ? " on" : ""}" data-id="${n.id}" style="padding-left:${22 + depth * 14}px" role="treeitem">${n.md ? ICON.doc : ICON.code}<span class="nm">${esc(n.md ? n.t : n.r.split("/").pop())}</span>${n.by && !n.s ? `<span class="ai" title="Written by ${esc(n.by)}"></span>` : ""}</div>`);
    });
    if (files.length > max) out.push(`<div class="tree-empty" style="padding-left:${22 + depth * 14}px">${files.length - max} more files. Use search (⌘K) to find them.</div>`);
  }
  function renderTree() {
    const mem = treeOf(r => !r.startsWith("Sources/"));
    const out = [];
    rowsOf(mem, 0, out);
    $("#tree").innerHTML = out.length ? out.join("") : `<div class="tree-empty">No memories yet. <button data-act="new">Write one</button> or ask your AI to remember something.</div>`;
    const src = [];
    for (const s of cfg.sources || []) {
      const path = "Sources/" + s.name, open = openFolders.has(path);
      const t = treeOf(r => r.startsWith(path + "/"));
      const st = syncing.has(s.name) ? `<span class="st sync" title="Syncing…"></span>` : s.error ? `<span class="st err" title="${esc(s.error)}"></span>` : `<span class="ct">${fmtN(t.count)}</span>`;
      src.push(`<div class="row${open ? " open" : ""}" data-folder="${esc(path)}" style="padding-left:4px" title="${esc(s.path)}" role="treeitem" aria-expanded="${open}"><span class="tw">${ICON.tw}</span>${ICON.link}<span class="nm">${esc(s.name)}</span>${st}</div>`);
      if (open) rowsOf(t, 1, src);
    }
    $("#srcTree").innerHTML = src.length ? src.join("") : `<div class="tree-empty">Link folders from your computer so your AI can search them. <button data-act="link">Link a folder</button> or drop one onto the window.</div>`;
  }
  function revealFolder(path) {
    const parts = path.split("/");
    for (let i = 1; i <= parts.length; i++) openFolders.add(parts.slice(0, i).join("/"));
    store.set("open", [...openFolders]);
    renderTree();
    $(`.row[data-folder="${CSS.escape(path)}"]`)?.scrollIntoView({ block: "nearest" });
  }
  function onTreeClick(e) {
    const act = e.target.closest("[data-act]");
    if (act) return runAct(act.dataset.act);
    const row = e.target.closest(".row");
    if (!row) return;
    if (row.dataset.folder) {
      const p = row.dataset.folder;
      openFolders.has(p) ? openFolders.delete(p) : openFolders.add(p);
      store.set("open", [...openFolders]);
      renderTree();
      const fn = G.byIdNode?.get("f:" + p);
      if (fn && view === "graph" && openFolders.has(p)) { pulses.push({ node: fn, t0: performance.now() }); kick(); }
    } else if (row.dataset.id) openDoc(row.dataset.id);
  }
  $("#tree").addEventListener("click", onTreeClick);
  $("#srcTree").addEventListener("click", onTreeClick);
  function markTree() {
    $$(".row.on").forEach(r => r.classList.remove("on"));
    if (cur) $$(`.row[data-id="${cur.id}"]`).forEach(r => { r.classList.add("on"); r.scrollIntoView({ block: "nearest" }); });
  }

  /* ------------------------------------------------------------ markdown */
  let broken = new Set();
  const unesc = s => s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");
  function inline(s) {
    const codes = [];
    s = s.replace(/`([^`]+)`/g, (_, c) => { codes.push(c); return `\u0000${codes.length - 1}\u0000`; });
    s = s.replace(/\[\[([^\]|#]+)(?:#[^\]|]*)?(?:\|([^\]]+))?\]\]/g, (_, t, a) => `<a class="wl${broken.has(unesc(t.trim())) ? " broken" : ""}" data-t="${t.trim()}">${a || t}</a>`);
    s = s.replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2" data-ext="1">$1</a>');
    s = s.replace(/(^|[\s(])(https?:\/\/[^\s<)]+[^\s<).,;:!?])/g, '$1<a href="$2" data-ext="1">$2</a>');
    s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>").replace(/(^|[^*\w])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>");
    s = s.replace(/~~([^~]+)~~/g, "<del>$1</del>");
    s = s.replace(/(^|\s|\()#([\p{L}\p{N}_\-/]*\p{L}[\p{L}\p{N}_\-/]*)/gu, '$1<span class="tag">#$2</span>');
    return s.replace(/\u0000(\d+)\u0000/g, (_, i) => `<code>${codes[+i]}</code>`);
  }
  const REL_NAMES = { depends_on: "Depends on", part_of: "Part of", supersedes: "Replaces", superseded_by: "Replaced by", contradicts: "Contradicts", caused_by: "Caused by", fixes: "Fixes", example_of: "Example of", see_also: "See also" };
  /** Markdown to HTML. `off`: line number of the first line in the file, makes checkboxes clickable. */
  function md(src, off = null) {
    const Ls = src.replace(/\r/g, "").split("\n"), out = [];
    let para = [];
    const lists = []; // open lists, outermost first: { kind, ind }
    const fp = () => { if (para.length) { out.push("<p>" + inline(esc(para.join("\n"))).replace(/ {2,}\n/g, "<br>") + "</p>"); para = []; } };
    const pop = () => out.push(`</li></${lists.pop().kind}>`);
    const cl = () => { while (lists.length) pop(); };
    for (let i = 0; i < Ls.length; i++) {
      const l = Ls[i]; let m;
      if (/^\s*```/.test(l)) {
        fp(); if (!/^\s/.test(l)) cl(); const buf = [], ind = l.match(/^\s*/)[0].length;
        while (++i < Ls.length && !/^\s*```/.test(Ls[i])) buf.push(Ls[i].slice(Math.min(ind, Ls[i].match(/^\s*/)[0].length)));
        out.push("<pre><code>" + esc(buf.join("\n")) + "</code></pre>");
      } else if ((m = l.match(/^(#{1,6})\s+(.*)/))) { fp(); cl(); out.push(`<h${m[1].length}>${inline(esc(m[2]))}</h${m[1].length}>`); }
      else if (/^\s*\|.*\|\s*$/.test(l) && /^\s*\|?\s*:?-{2,}/.test(Ls[i + 1] || "")) {
        fp(); cl();
        const cells = r => r.trim().replace(/^\||\|$/g, "").replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, "[[$1\u0001$2]]").split("|").map(c => inline(esc(c.trim().replace(/\u0001/g, "|"))));
        let h = "<table><thead><tr>" + cells(l).map(c => `<th>${c}</th>`).join("") + "</tr></thead><tbody>";
        i++;
        while (i + 1 < Ls.length && /^\s*\|.*\|\s*$/.test(Ls[i + 1])) h += "<tr>" + cells(Ls[++i]).map(c => `<td>${c}</td>`).join("") + "</tr>";
        out.push(h + "</tbody></table>");
      }
      else if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(l)) { fp(); cl(); out.push("<hr>"); }
      else if ((m = l.match(/^\s*(?:[-*]\s+)?([A-Za-z][\w -]{1,23})::\s*(\[\[.+)$/))) {
        fp(); cl(); const k = m[1].trim().toLowerCase().replace(/[ -]/g, "_");
        out.push(`<p class="rel"><span>${esc(REL_NAMES[k] || m[1].trim())}</span>${inline(esc(m[2]))}</p>`);
      }
      else if ((m = l.match(/^(\s*)([-*+]|(\d+)[.)])\s+(.*)/))) {
        fp();
        const ind = m[1].replace(/\t/g, "    ").length, kind = m[3] ? "ol" : "ul";
        while (lists.length && ind < lists[lists.length - 1].ind) pop();
        let top = lists[lists.length - 1];
        if (top && ind < top.ind + 2 && top.kind !== kind) { pop(); top = lists[lists.length - 1]; }
        if (!top || ind >= top.ind + 2) { lists.push({ kind, ind }); out.push(kind === "ol" && +m[3] !== 1 ? `<ol start="${+m[3]}">` : `<${kind}>`); }
        else out.push("</li>");
        const c = m[4].match(/^\[( |x|X)\]\s+(.*)/);
        const box = c ? `<input type="checkbox"${off === null ? " disabled" : ` data-l="${off + i}"`}${c[1] !== " " ? " checked" : ""} aria-label="Done">` : "";
        out.push(`<li${c ? ` class="task${c[1] !== " " ? " done" : ""}"` : ""}>${box}${inline(esc(c ? c[2] : m[4]))}`);
      } else if (/^>\s?/.test(l)) {
        fp(); cl(); const buf = [l];
        while (i + 1 < Ls.length && /^>\s?/.test(Ls[i + 1])) buf.push(Ls[++i]);
        out.push("<blockquote>" + md(buf.map(x => x.replace(/^>\s?/, "")).join("\n")) + "</blockquote>");
      }
      else if (!l.trim()) { fp(); if (!/^\s*([-*+]|\d+[.)])\s|^\s{2,}\S/.test(Ls[i + 1] || "")) cl(); }
      else if (lists.length && /^\s{2,}/.test(l)) out.push(" " + inline(esc(l.trim())));
      else { cl(); para.push(l.trimStart()); }
    }
    fp(); cl();
    return out.join("");
  }
  function splitFront(raw) {
    const m = raw.match(/^\uFEFF?---\r?\n([\s\S]*?)\r?\n---\r?\n?/);
    return m ? raw.slice(m[0].length) : raw;
  }
  const lineCount = t => t.split("\n").length;
  function stripTitle(body, title) {
    const m = body.match(/^\s*#\s+(.+)\n?/);
    return m && m[1].trim() === title.trim() ? body.slice(m[0].length) : body;
  }

  /* ------------------------------------------------------------ document */
  const doc = $("#doc");
  async function openDoc(id, { edit = false } = {}) {
    if (editing) { await saveNow(); if (cur?.conflict) return toast("Choose which version to keep first."); }
    let note;
    try { note = await api("/api/note?id=" + encodeURIComponent(id)); }
    catch (e) { toast(e.message); return; }
    cur = note;
    broken = new Set(note.broken);
    recent = [note.id, ...recent.filter(x => x !== note.id)].slice(0, 8);
    store.set("recent", recent);
    if (!doc.classList.contains("open")) wide = cfg.open_mode === "page";
    doc.classList.toggle("page", wide);
    doc.classList.add("open");
    setEditing(edit && !note.src);
    renderDoc();
    $("#docScroll").scrollTop = 0;
    markTree();
    graphDirty = true; kick();
    if (view === "graph" && !wide) setTimeout(() => centerOn(G.byIdNode?.get(note.id)), 60);
  }
  function closeDoc() {
    if (editing && cur?.conflict) return toast("Choose which version to keep first."); // never drop unsaved text
    if (editing) saveNow();
    setEditing(false);
    doc.classList.remove("open");
    cur = null;
    $("#dMenu").hidden = true;
    markTree();
    graphDirty = true; kick();
  }

  function renderDoc() {
    const n = cur;
    const folders = n.rel.split("/").slice(0, -1);
    if (folders[0] === "Sources") folders.splice(0, 1, "Linked folders");
    $("#docPath").innerHTML = [...folders.map(esc), `<b>${esc(n.title)}</b>`].join(" / ");
    $("#dTitle").textContent = n.title;
    $("#dEdit").hidden = n.src;
    $("#dEdit").textContent = editing ? "Done" : "Edit";
    $("#dEdit").classList.toggle("on", editing);
    $("#dWide").title = wide ? "Open as side peek" : "Open as full page";
    const m = n.meta || {};
    const KIND = { fact: "Fact", decision: "Decision", entity: "Person or thing", problem: "Problem and fix", lesson: "Lesson", source: "Source", overview: "Overview", term: "Term", open: "Open item", review: "Weekly review" };
    const type = n.src ? `Linked file <span class="chip">${esc(n.rel.split("/")[1])}</span>` : n.md ? (KIND[m.type] || "Memory") : "File";
    const by = n.src ? null : n.by ? `<span class="chip ai">${esc(aiName(n.by))}</span>` : me();
    const sure = m.certainty ? `<span class="cert c-${esc(m.certainty)}">${esc(m.certainty.replace("-", " "))}</span>${m.confidence ? `<span class="faint">${Math.round(+m.confidence * 100)}%</span>` : ""}` : "";
    const wl = t => { const x = (t || "").replace(/^\[\[|\]\]$/g, ""); const k = G.nodes.find(o => o.t.toLowerCase() === x.toLowerCase()); return k ? `<button class="chip" data-id="${k.id}">${esc(x)}</button>` : esc(x); };
    const valid = m.valid_from ? `since ${esc(m.valid_from)}${m.valid_until ? `, until ${esc(m.valid_until)}` : ""}` : "";
    const tags = n.tags.map(t => `<button class="chip" data-tag="${esc(t)}">#${esc(t)}</button>`).join("");
    const rows = [
      [P.type, "Type", type],
      m.superseded_by && [P.time, "Replaced by", wl(m.superseded_by)],
      (m.private === "true" || n.rel.startsWith("Private/")) && [P.type, "Private", "Never shown to an AI"],
      sure && [P.sum, "Certainty", sure],
      m.project && [P.type, "Project", esc(m.project)],
      valid && [P.time, "Valid", valid],
      m.rule && [P.sum, "Rule", esc(m.rule)],
      m.applies_to && [P.tags, "Applies to", esc(m.applies_to)],
      m.aliases && [P.tags, "Also called", esc(m.aliases.replace(/^\[|\]$/g, ""))],
      m.status && m.type === "open" && [P.type, "Status", `${esc(m.status)}${m.priority ? `, ${esc(m.priority)} priority` : ""}`],
      by && [P.by, "Written by", by],
      [P.time, "Updated", `<span title="${new Date(n.mtime).toLocaleString("en-GB")}">${ago(n.mtime)}</span>`],
      n.summary && n.md && [P.sum, "Summary", esc(n.summary)],
      tags && [P.tags, "Tags", tags],
      [P.size, "Size", `${fmtN(n.tokens)} tokens`],
      n.md && [P.links, "Links", `${n.back.length} in, ${n.out.length} out`],
    ].filter(Boolean);
    $("#props").innerHTML = `<dl class="props">${rows.map(([ic, k, v]) => `<dt>${ic}${k}</dt><dd>${v}</dd>`).join("")}</dl>` +
      (n.src ? `<div class="notice"><span>Read-only copy of <b>${esc(n.origin || n.rel)}</b>. Edits to the original sync here automatically.</span>${n.origin ? `<button class="btn ghost" data-m="origin">Open original</button>` : ""}</div>` : "");
    const body = $("#dBody");
    if (n.md) {
      const b = stripTitle(splitFront(n.raw), n.title);
      body.innerHTML = b.trim() ? md(b, n.src ? null : lineCount(n.raw) - lineCount(b)) : `<p class="empty-doc">Empty. Press ⌘E to write.</p>`;
    } else {
      const lines = n.raw.replace(/\r/g, "").split("\n");
      const cap = 5000;
      body.innerHTML = `<pre class="file"><code>${lines.slice(0, cap).map((l, i) => `<span data-n="${i + 1}">${esc(l)}</span>`).join("")}</code></pre>` +
        (lines.length > cap ? `<p class="empty-doc">${lines.length - cap} more lines. Open the original to see everything.</p>` : "");
    }
    const chips = arr => arr.map(x => `<button class="chip" data-id="${x.id}"><span class="dot${x.src ? " f" : ""}"></span>${esc(x.t)}</button>`).join("");
    let r = "";
    if (n.back.length) r += `<h4>Linked from</h4><div class="list">${chips(n.back)}</div>`;
    if (n.out.length) r += `<h4>Links to</h4><div class="list">${chips(n.out)}</div>`;
    if (n.suggest.length) r += `<h4>Mentioned here but not linked</h4><div class="list">${chips(n.suggest)}</div>`;
    $("#refs").innerHTML = r;
    $("#refs").hidden = editing;
    $$("#dMenu [data-m=origin]").forEach(b => b.hidden = !n.origin);
    $$("#dMenu [data-m=delete]").forEach(b => { b.hidden = n.src; b.textContent = "Move to trash"; delete b.dataset.armed; });
    $$("#dMenu [data-m=reveal]").forEach(b => b.textContent = navigator.platform.startsWith("Mac") ? "Show in Finder" : "Show in folder");
  }

  function setEditing(on) {
    editing = on;
    $("#conflict").hidden = true;
    $("#dTitle").hidden = on;
    $("#dTitleIn").hidden = !on;
    $("#dBody").hidden = on;
    $("#dText").hidden = !on;
    $("#refs").hidden = on;
    $("#saved").textContent = "";
    if (on && cur) {
      $("#dTitleIn").value = stemOf(cur.rel);
      $("#dText").value = cur.raw;
      autoGrow();
    }
    $("#dEdit").textContent = on ? "Done" : "Edit";
    $("#dEdit").classList.toggle("on", on);
  }
  function autoGrow() { const t = $("#dText"); t.style.height = "auto"; t.style.height = t.scrollHeight + "px"; }

  /* Saving. The text is taken at the moment of the call and writes run one after another, so closing
     or switching notes mid-save loses nothing. The server compares with the text we started from:
     if an AI changed the note meanwhile, you choose which version stays. */
  let saveT = 0, saveChain = Promise.resolve(), saveBusy = 0;
  function queueSave() { $("#saved").textContent = "Editing"; clearTimeout(saveT); saveT = setTimeout(saveNow, 400); }
  function saveNow(force = false) {
    clearTimeout(saveT);
    if (!cur || cur.src || !editing) return saveChain;
    const note = cur, raw = $("#dText").value, title = $("#dTitleIn").value.trim() || stemOf(cur.rel);
    saveBusy++;
    saveChain = saveChain.then(() => writeNote(note, raw, title, force === true)).finally(() => saveBusy--);
    return saveChain;
  }
  async function writeNote(note, raw, title, force) {
    const label = t => { if (cur === note) $("#saved").textContent = t; };
    if (raw === note.raw && title === stemOf(note.rel)) return label("Saved");
    if (note.conflict && !force) return;
    label("Saving…");
    try {
      const r = await api("/api/note", { id: note.id, title, raw, base: note.raw, force });
      const renamed = r.id !== note.id;
      Object.assign(note, { id: r.id, rel: r.rel, raw: r.raw, conflict: false });
      // a rename also changes the heading in the text
      const ta = $("#dText");
      if (cur === note && editing && r.raw !== raw && ta.value === raw) {
        const at = ta.selectionStart + r.raw.length - raw.length;
        ta.value = r.raw; ta.setSelectionRange(at, at);
      }
      if (cur === note) { $("#conflict").hidden = true; if (renamed) markTree(); }
      label("Saved");
    } catch (e) {
      label("Not saved");
      if (e.status === 409 && cur === note && editing) { note.conflict = true; $("#conflict").hidden = false; return; }
      toast(`Not saved: ${e.message}`, 12000, { label: "Copy my text", run: () => copy(raw, "Your text is on the clipboard") });
    }
  }
  $("#conflict").addEventListener("click", async e => {
    const b = e.target.closest("[data-k]"); if (!b || !cur) return;
    if (b.dataset.k === "mine") { await saveNow(true); return toast("Kept your version. The other one is in .pirot/backups/notes", 5000); }
    const mine = $("#dText").value, note = cur;
    $("#conflict").hidden = true;
    setEditing(false);
    await copy(mine);
    note.conflict = false;
    await reopen();
    toast("Showing the other version. Your text is on the clipboard.", 5000);
  });
  /** Load the open note again, keeping the reading position. */
  async function reopen() {
    const id = cur?.id; if (!id) return;
    const note = await api("/api/note?id=" + encodeURIComponent(id)).catch(() => null);
    if (!note || cur?.id !== id || editing) return;
    const y = $("#docScroll").scrollTop;
    cur = note; broken = new Set(note.broken);
    renderDoc();
    $("#docScroll").scrollTop = y;
  }
  /** A checkbox in the text: change just that line in the file. */
  async function tick(box) {
    const note = cur, ls = note.raw.split("\n"), i = +box.dataset.l;
    if (!/\[[ xX]\]/.test(ls[i] || "")) return reopen();
    ls[i] = ls[i].replace(/\[[ xX]\]/, box.checked ? "[x]" : "[ ]");
    box.closest("li").classList.toggle("done", box.checked);
    const raw = ls.join("\n"), base = note.raw;
    note.raw = raw;
    saveBusy++;
    saveChain = saveChain.then(() => api("/api/note", { id: note.id, title: stemOf(note.rel), raw, base }))
      .catch(e => { toast(e.status === 409 ? "This memory just changed. Showing the new version." : e.message); return cur === note && reopen(); })
      .finally(() => saveBusy--);
  }
  $("#dText").addEventListener("input", () => { autoGrow(); queueSave(); });
  $("#dTitleIn").addEventListener("change", () => saveNow()); // once, when the name is finished
  $("#dTitleIn").addEventListener("keydown", e => { if (e.key === "Enter") { e.preventDefault(); $("#dText").focus(); } });
  $("#dText").addEventListener("keydown", e => {
    if (e.key === "Tab") { e.preventDefault(); document.execCommand("insertText", false, "  "); }
  });

  async function toggleEdit() {
    if (!cur || cur.src) return;
    if (editing) {
      const note = cur;
      await saveNow();
      if (cur !== note || note.conflict) return;
      setEditing(false);
      renderDoc();
      await reopen();
    } else {
      setEditing(true);
      renderDoc();
      $("#dText").focus();
    }
  }
  $("#dEdit").onclick = toggleEdit;
  $("#dClose").onclick = closeDoc;
  $("#dWide").onclick = () => { wide = !wide; doc.classList.toggle("page", wide); renderDoc(); graphDirty = true; kick(); };
  $("#dMore").onclick = e => { e.stopPropagation(); $("#dMenu").hidden = !$("#dMenu").hidden; };
  document.addEventListener("click", e => { if (!e.target.closest("#dMenu, #dMore")) $("#dMenu").hidden = true; });
  doc.addEventListener("click", async e => {
    const m = e.target.closest("[data-m]");
    if (m) {
      const k = m.dataset.m;
      if (k === "reveal") api("/api/reveal", { id: cur.id }).catch(er => toast(er.message));
      if (k === "origin") api("/api/open", { path: cur.origin }).catch(er => toast(er.message));
      if (k === "copy") copy(`[[${cur.title}]]`);
      if (k === "delete") {
        if (!m.dataset.armed) { m.dataset.armed = "1"; m.textContent = "Click again to move to trash"; return; }
        await trashNote(cur.id, cur.title);
      }
      $("#dMenu").hidden = true;
      return;
    }
    const wl = e.target.closest("a.wl");
    if (wl) { e.preventDefault(); return openByTitle(wl.dataset.t); }
    const ext = e.target.closest("a[data-ext]");
    if (ext) { e.preventDefault(); return void api("/api/open", { url: ext.getAttribute("href") }).catch(er => toast(er.message)); }
    const box = e.target.closest("input[data-l]");
    if (box) return tick(box);
    const chip = e.target.closest("[data-id]");
    if (chip && chip.closest(".refs, .props")) return openDoc(chip.dataset.id);
    const tag = e.target.closest("[data-tag]");
    if (tag) return openPalette("#" + tag.dataset.tag);
  });
  async function openByTitle(t) {
    const f = s => s.toLowerCase().trim();
    const n = G.nodes.find(x => f(x.t) === f(t)) || G.nodes.find(x => f(stemOf(x.r)) === f(t));
    if (n) return openDoc(n.id);
    try {
      const r = await api("/api/note", { title: t, raw: `# ${t}\n\n` });
      await loadGraph();
      openDoc(r.id, { edit: true });
      toast(`Created “${t}”`);
    } catch (e) { toast(e.message); }
  }
  async function newMemory(title = "") {
    try {
      const r = await api("/api/note", { title, raw: "" });
      await loadGraph();
      await openDoc(r.id, { edit: true });
      const ti = $("#dTitleIn");
      ti.focus(); ti.select();
    } catch (e) { toast(e.message); }
  }

  /* ------------------------------------------------------------ delete, with undo */
  async function trashNote(id, title) {
    try {
      const r = await api("/api/delete", { id });
      if (cur && cur.id === id) closeDoc();
      await loadGraph();
      toast(`Moved “${title}” to trash`, 6000, { label: "Undo", run: async () => {
        try { const x = await api("/api/restore", { trash: r.trash }); await loadGraph(); toast(`Restored “${title}”`); openDoc(x.id); }
        catch (er) { toast(er.message, 5000); }
      } });
    } catch (er) { toast(er.message, 5000); }
  }

  /* right-click on a memory: open, copy link, show in Finder, move to trash */
  let ctxId = null;
  const ctxM = $("#ctxMenu");
  const unmark = () => $$(".row.ctx-on").forEach(r => r.classList.toggle("ctx-on", false));
  function openCtx(id, x, y) {
    const n = G.byId.get(id); if (!n) return;
    ctxId = id;
    const del = ctxM.querySelector('[data-c="delete"]');
    del.hidden = !!n.s; del.previousElementSibling.hidden = !!n.s;
    ctxM.hidden = false;
    const r = ctxM.getBoundingClientRect();
    ctxM.style.left = Math.min(x, innerWidth - r.width - 8) + "px";
    ctxM.style.top = Math.min(y, innerHeight - r.height - 8) + "px";
    ctxM.focus({ preventScroll: true });
  }
  const closeCtx = () => { ctxM.hidden = true; ctxId = null; unmark(); };
  document.addEventListener("contextmenu", e => {
    const row = e.target.closest(".row[data-id]");
    if (!row) return;
    e.preventDefault();
    unmark();
    row.classList.add("ctx-on");
    openCtx(row.dataset.id, e.clientX, e.clientY);
  });
  document.addEventListener("mousedown", e => { if (!ctxM.hidden && !e.target.closest("#ctxMenu")) closeCtx(); });
  ctxM.addEventListener("keydown", e => {
    if (e.key === "Escape") { closeCtx(); e.stopPropagation(); }
    if (e.key === "Backspace" || e.key === "Delete") ctxM.querySelector('[data-c="delete"]').click();
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const bs = [...ctxM.querySelectorAll("button:not([hidden])")], i = bs.indexOf(document.activeElement);
      bs[(i + (e.key === "ArrowDown" ? 1 : bs.length - 1)) % bs.length].focus(); e.preventDefault();
    }
  });
  ctxM.addEventListener("click", async e => {
    const b = e.target.closest("[data-c]"); if (!b || !ctxId) return;
    const id = ctxId, n = G.byId.get(id), c = b.dataset.c;
    closeCtx();
    if (c === "open") openDoc(id);
    if (c === "wide") { await openDoc(id); if (!wide) $("#dWide").click(); }
    if (c === "copy") copy(`[[${n.t}]]`);
    if (c === "reveal") api("/api/reveal", { id }).catch(er => toast(er.message));
    if (c === "delete") trashNote(id, n.t);
  });

  /* ------------------------------------------------------------ views */
  function setView(v) {
    view = v;
    $$(".view").forEach(s => s.classList.toggle("on", s.id === "v-" + v));
    $$(".nav-i[data-view]").forEach(b => b.classList.toggle("on", b.dataset.view === v));
    if (v === "activity") { unseen = 0; updateBadge(); renderActivity(); }
    if (v === "review") loadReview();
    if (v === "health") loadDash();
    if (health) $("#healNote").hidden = v === "health" || !health.issues.some(i => i.severity !== "info");
    if (v === "graph") { graphDirty = true; kick(); }
    if ((wide || v !== "graph") && doc.classList.contains("open")) closeDoc();
    setCrumbs();
  }
  $$(".nav-i[data-view]").forEach(b => b.onclick = () => setView(b.dataset.view));
  function updateBadge() {
    const b = $("#actBadge");
    b.hidden = !unseen;
    b.textContent = unseen > 99 ? "99+" : unseen;
  }

  /* ------------------------------------------------------------ activity */
  const READ_OPS = new Set(["context", "ask", "search", "read", "links", "overview", "map", "open", "peek", "terms", "rel", "relations", "timeline", "lessons", "start"]);
  function evText(e) {
    const q = e.q ? `<span class="q">“${esc(e.q)}”</span>` : "";
    const who = e.who === "you" ? me() : e.who === "pirot" ? "Pirot" : esc(aiName(e.who));
    const verb = {
      context: `pulled context for ${q}`,
      ask: `asked about ${q}`,
      search: `searched for ${q}`,
      map: "looked at the map",
      open: `opened ${q}`,
      peek: `skimmed ${q}`,
      terms: "looked up the glossary",
      rel: q ? `followed the relations of ${q}` : "looked at the relations",
      relations: q ? `followed the relations of ${q}` : "looked at the relations",
      timeline: q ? `looked at the history of ${q}` : "looked at the timeline",
      lessons: "read the lessons",
      todo: q ? `worked on the open item ${q}` : "looked at the open items",
      pack: `prepared an answer for ${q}`,
      start: q ? `started work in ${q}` : "started work",
      fact: `saved a project fact: ${q}`,
      handoff: "left a handoff for the next AI",
      health: "checked the brain's health",
      heal: "repaired what was safe to repair",
      heal_plan: "checked what could be repaired",
      heal_apply: "repaired what was safe to repair",
      review: `wrote the weekly review ${q}`,
      maintain: `maintenance ${esc(e.q || "")}`,
      snapshot: "took a snapshot",
      rollback: `rolled back to ${q}`,
      read: `read ${q}`,
      links: `explored the links of ${q}`,
      write: `saved ${q}`,
      propose: `proposed ${q} for review`,
      accept: `accepted ${q}`,
      overview: "looked at the overview",
      create: `created ${q}`,
      delete: `moved ${q} to trash`,
      restore: `restored ${q}`,
      link: `linked the folder ${q}`,
      sync: `synced ${q}, ${plural(e.tok, "file", "files")} changed`,
    }[e.op] || `${esc(e.op)} ${q}`;
    return `<b>${who}</b> ${verb}`;
  }
  function renderActivity(fresh = new Set()) {
    const list = events.slice(-400).reverse();
    const today = new Date().toDateString();
    const td = events.filter(e => isAI(e.who) && new Date(e.t).toDateString() === today);
    const reads = td.filter(e => READ_OPS.has(e.op)).length, writes = td.filter(e => e.op === "write").length;
    const tok = td.filter(e => READ_OPS.has(e.op)).reduce((s, e) => s + (e.tok || 0), 0);
    $("#actSum").textContent = td.length
      ? `Today your AI looked something up ${reads === 1 ? "once" : reads + " times"} and saved ${plural(writes, "memory", "memories")}. ${fmtN(tok)} tokens served from your brain.`
      : "Everything your AI reads and saves shows up here as it happens.";
    if (!list.length) {
      $("#actList").innerHTML = `<div class="act-empty"><p>No activity yet. Connect an AI in Settings, then ask it to remember something. Each read and write will appear here, and the graph lights up where it looks.</p><button class="btn" data-act="ai">Set up AI access</button></div>`;
      return;
    }
    let h = "", lastDay = "";
    for (const e of list) {
      const d = dayLabel(e.t);
      if (d !== lastDay) { h += `<div class="day">${d}</div>`; lastDay = d; }
      const ids = (e.ids || []).map(id => G.byId.get(id)).filter(Boolean);
      const chips = ids.length && e.op !== "read" || ids.length > 1 ? `<div class="list">${ids.slice(0, 8).map(n => `<button class="chip" data-id="${n.id}"><span class="dot${n.s ? " f" : ""}"></span>${esc(n.t)}</button>`).join("")}${ids.length > 8 ? `<span class="chip">+${ids.length - 8}</span>` : ""}</div>` : "";
      const av = e.who === "you" ? `<span class="av you">${me()[0].toUpperCase()}</span>` : `<span class="av">${esc((e.who || "?")[0].toUpperCase())}</span>`;
      const meta = READ_OPS.has(e.op) && e.tok ? `${clock(e.t)}<br>${fmtN(e.tok)} tokens` : clock(e.t);
      h += `<div class="ev${fresh.has(e) ? " new" : ""}">${av}<div class="ev-b"><div class="ev-t">${evText(e)}</div>${chips}</div><div class="ev-m">${meta}</div></div>`;
    }
    $("#actList").innerHTML = h;
  }
  $("#v-activity").addEventListener("click", e => {
    const c = e.target.closest("[data-id]"); if (c) return openDoc(c.dataset.id);
    const a = e.target.closest("[data-act]"); if (a) runAct(a.dataset.act);
  });

  /* ------------------------------------------------------------ health
     A quiet line in the sidebar when something needs care. "Repair" runs only the safe fixes
     (backups first); the rest is listed in Settings → Storage → Health. */
  let health = null, healT = 0;
  async function loadHealth() {
    clearTimeout(healT); healT = setTimeout(loadHealth, 90000);
    try { health = await api("/api/health"); } catch { return; }
    const el = $("#healNote"), loud = health.issues.filter(i => i.severity !== "info");
    el.hidden = !loud.length || view === "health";
    $("#hlBadge").hidden = !loud.length; $("#hlBadge").textContent = loud.length;
    if (!loud.length) return;
    const auto = loud.some(i => i.heal === "auto"), first = loud[0];
    el.innerHTML = `<span class="heal-t"><b>${loud.length === 1 ? esc(first.cause) : `${loud.length} things need care`}</b>${loud.length > 1 ? `<span>${esc(first.cause)}</span>` : ""}</span>` +
      (auto ? `<button class="btn ghost" data-heal>Repair</button>` : `<button class="btn ghost" data-healview>Show</button>`);
  }
  $("#healNote").addEventListener("click", async e => {
    if (e.target.closest("[data-healview]")) return setView("health");
    const b = e.target.closest("[data-heal]"); if (!b) return;
    b.disabled = true; b.textContent = "Repairing…";
    try { const r = await api("/api/heal", {}); toast(r.log.filter(l => !l.startsWith("left")).join(". ")); health = r.report; await loadGraph(); }
    catch (er) { toast(er.message, 5000); }
    loadHealth();
  });

  /* ------------------------------------------------------------ health dashboard */
  const CERT = [["confirmed", "Confirmed"], ["likely", "Likely"], ["assumed", "Assumed"], ["maybe-stale", "Maybe stale"], ["conflicting", "Conflicting"], ["replaced", "Replaced"], ["file", "Linked files"]];
  async function loadDash() {
    let d, c; try { [d, c] = await Promise.all([api("/api/dashboard"), api("/api/care")]); } catch (e) { $("#hlSum").textContent = e.message; return; }
    const loud = d.issues.filter(i => i.severity !== "info");
    $("#hlSum").innerHTML = `<b class="hl-score" data-s="${d.score >= 90 ? "good" : d.score >= 70 ? "ok" : "low"}">${d.score}</b> of 100. ` +
      (loud.length ? `${loud.length === 1 ? "One thing needs" : `${loud.length} things need`} care.` : d.issues.length ? "Nothing urgent, a few small things below." : "Nothing needs care.");
    const pl = (n, w) => `${fmtN(n)} ${n === 1 ? w : w.endsWith("y") ? w.slice(0, -1) + "ies" : w + "s"}`;
    const facts = [
      [pl(d.notes, "memory"), d.files ? `and ${pl(d.files, "linked file")}` : ""],
      [`${d.notes ? Math.round(d.ai / d.notes * 100) : 0}% written by AI`, ""],
      [pl(d.islands.length, "island"), ""],
      [d.review ? `${d.review} waiting in Review` : "Review is empty", ""],
      [d.open ? pl(d.open, "open item") : "No open items", ""],
      [`${d.tiers.fresh || 0} fresh, ${d.tiers.work || 0} in use, ${d.tiers.archive || 0} archived`, ""],
      ...(d.private ? [[`${d.private} private, never shown to an AI`, ""]] : []),
    ];
    const total = Object.values(d.certainty).reduce((a, b) => a + b, 0) || 1;
    const bar = CERT.filter(([k]) => d.certainty[k]).map(([k, l]) => `<span class="c-${k}" style="flex:${d.certainty[k]}" title="${l}: ${d.certainty[k]}"></span>`).join("");
    const key = CERT.filter(([k]) => d.certainty[k]).map(([k, l]) => `<span><i class="c-${k}"></i>${l} <b>${d.certainty[k]}</b></span>`).join("");
    const act = i => i.heal === "auto" ? `<button class="btn ghost" data-heal>Repair</button>` : ["LINK_BROKEN", "SUPERSEDED_LINKED", "DUPLICATE"].includes(i.code) ? `<button class="btn ghost" data-heal data-then="review">Propose a fix</button>` : i.code === "REVIEW_WAITING" ? `<button class="btn ghost" data-go="review">Open Review</button>` : i.notes.length === 1 ? `<button class="btn ghost" data-id="${i.notes[0].id}">Open</button>` : "";
    const issue = i => `<div class="hl-i sev-${i.severity}">
        <div class="hl-i-h"><span class="hl-dot"></span><p>${esc(i.cause)}</p>${act(i)}</div>
        ${i.plan.length ? `<ul>${i.plan.slice(0, 5).map(p => `<li>${esc(p)}</li>`).join("")}</ul>` : ""}
        ${i.notes.length ? `<div class="hl-notes">${i.notes.slice(0, 8).map(n => `<button class="chip" data-id="${n.id}">${esc(n.t)}</button>`).join("")}</div>` : ""}
        <details><summary>${esc(i.code)} · ${{ auto: "Pirot can fix this itself", proposal: "fixed through Review", decision: "needs your decision" }[i.heal]}</summary><p>${esc((i.explain || "").split("\n").slice(1).join(" ").replace(/^what: /, "").replace(" fix: ", " "))}</p></details>
      </div>`;
    $("#hlBody").innerHTML =
      `<p class="hl-facts">${facts.map(f => `<span>${f[0]}${f[1] ? ` ${f[1]}` : ""}</span>`).join("")}</p>` +
      (d.issues.length ? `<h2 class="hl-h">Needs care</h2>${d.issues.map(issue).join("")}` : `<p class="hl-calm">Links resolve, every AI note has its fields, and the AI connections are current.</p>`) +
      `<h2 class="hl-h">How sure the brain is</h2><div class="hl-bar">${bar}</div><p class="hl-key">${key}</p>` +
      `<h2 class="hl-h">Islands</h2><p class="hl-sub">Topics the brain groups itself into. An AI starts here with <code>pirot map</code>.</p>` +
      `<ul class="hl-isl">${d.islands.map(g => `<li><button data-id="${g.hub}"><b>${esc(g.name)}</b><span>${esc(g.desc)}</span></button></li>`).join("")}</ul>` +
      careHtml(c) +
      (d.gaps.length ? `<h2 class="hl-h">Asked, never answered</h2><p class="hl-sub">Questions an AI asked more than once that nothing in the brain answers yet.</p><ul class="hl-gaps">${d.gaps.map(g => `<li>${esc(g.q)}<span>${g.n}×, ${ago(g.last)}</span></li>`).join("")}</ul>` : "");
    $("#hlBadge").hidden = !loud.length; $("#hlBadge").textContent = loud.length;
    const st = c.selftest;
    if (st?.worse) $("#hlBody").insertAdjacentHTML("afterbegin", `<div class="hl-decide"><p><b>The last maintenance run made things worse.</b> ${st.problems.slice(0, 3).map(esc).join(". ")}.</p><p class="hl-sub">The brain before the run is kept as snapshot ${esc(st.snapshot)}. Rolling back moves today's versions to the trash, so you can still get them back.</p><div><button class="btn" data-keep>Keep the changes</button><button class="btn ghost" data-roll="${esc(st.snapshot)}">Roll back</button></div></div>`);
    if (c.maint.running) setTimeout(() => view === "health" && loadDash(), 15000);
  }
  function careHtml(c) {
    const m = c.maint, tools = { "claude-code": "Claude Code", codex: "Codex" };
    const runs = c.runs.map(r => `<li><span>${new Date(r.t).toLocaleDateString("en-GB", { day: "numeric", month: "short" })}</span>${tools[r.tool] || esc(r.tool)} ${esc(r.status)}, ${r.proposals} proposal${r.proposals === 1 ? "" : "s"}${r.selftest?.worse ? ", made things worse" : ""}</li>`).join("");
    const snaps = c.snapshots.map(s => `<li><span>${new Date(s.t).toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}</span>${esc(s.why || "snapshot")} · ${s.files} notes · health ${s.score}<button class="btn ghost" data-roll="${esc(s.name)}">Roll back</button></li>`).join("");
    const why = m.why_not && m.on ? `Next run waits: ${esc(m.why_not)}.` : "";
    return `<h2 class="hl-h">This week</h2>
      <div class="hl-week doc-body">${md(c.week.body)}</div>
      <p class="hl-act">${c.week.id ? `<button class="btn ghost" data-id="${c.week.id}">Open ${esc(c.week.title)}</button>` : `<button class="btn ghost" data-week>Save as note</button>`}${c.week.last_id ? `<button class="btn ghost" data-id="${c.week.last_id}">Last week</button>` : ""}</p>
      <h2 class="hl-h">Maintenance</h2>
      <p class="hl-sub">${m.found ? `Your ${tools[m.found]} tidies the brain: fixes links, fills missing fields, merges duplicates, describes islands. It only proposes; every change waits in Review. Pirot takes a snapshot first and checks the brain afterwards.` : "Needs Claude Code or Codex on this Mac."}</p>
      ${m.found ? `<div class="hl-maint">
        <label class="hl-sw"><input type="checkbox" data-m="maint_on" ${m.on ? "checked" : ""}><span>Run by itself, at night (${esc(m.window)}h), every ${m.every} days, at most ${m.minutes} minutes</span></label>
        <p class="hl-sub">It waits while you or an AI used the brain in the last 45 minutes. Pirot can't see how much of your plan is left, so runs stay short.${why ? " " + why : ""}</p>
        <p class="hl-act">${m.running ? `<span class="hl-run">Running…</span>` : `<button class="btn ghost" data-run ${m.tasks ? "" : "disabled"}>${m.tasks ? `Run now (${m.tasks} task${m.tasks === 1 ? "" : "s"})` : "Nothing to do"}</button>`}<button class="btn ghost" data-snap>Take a snapshot</button></p>
      </div>` : ""}
      ${runs ? `<ul class="hl-runs">${runs}</ul>` : ""}
      ${snaps ? `<details class="hl-snaps"><summary>Snapshots (${c.snapshots.length})</summary><ul class="hl-runs">${snaps}</ul></details>` : ""}`;
  }
  $("#hlBody").addEventListener("click", async e => {
    const n = e.target.closest("[data-id]"); if (n && !n.closest(".hl-week")) return openDoc(n.dataset.id);
    const wl = e.target.closest(".hl-week a.wl"); if (wl) { const k = G.nodes.find(x => x.t.toLowerCase() === (wl.dataset.t || "").toLowerCase()); if (k) openDoc(k.id); return; }
    const g = e.target.closest("[data-go]"); if (g) return setView(g.dataset.go);
    const t = e.target.closest("[data-m]");
    if (t) { await setCfg({ [t.dataset.m]: t.checked }); return loadDash(); }
    const act = async (fn, ok) => { try { const r = await fn(); if (ok) toast(ok(r)); } catch (er) { toast(er.message, 5000); } loadDash(); };
    if (e.target.closest("[data-run]")) return act(() => api("/api/maintain", {}), () => "Maintenance started. Proposals will appear in Review.");
    if (e.target.closest("[data-snap]")) return act(() => api("/api/snapshot", {}), r => `Snapshot taken: ${r.files} notes.`);
    if (e.target.closest("[data-keep]")) return act(() => api("/api/selftest/keep", {}));
    if (e.target.closest("[data-week]")) return act(async () => { const r = await api("/api/week", {}); await loadGraph(); return r; }, r => `Saved ${r.title}.`);
    const rb = e.target.closest("[data-roll]");
    if (rb) {
      if (!rb.classList.contains("sure")) { rb.classList.add("sure"); rb.textContent = "Roll back? Click again"; return; }
      return act(async () => { const r = await api("/api/rollback", { name: rb.dataset.roll }); await loadGraph(); return r; }, r => r.text);
    }
    const b = e.target.closest("[data-heal]"); if (!b) return;
    b.disabled = true; b.textContent = "Repairing…";
    try { const r = await api("/api/heal", {}); toast(r.log.filter(l => !l.startsWith("left") && !l.startsWith("nothing")).join(". ") || "Nothing Pirot can fix on its own here."); await loadGraph(); } catch (er) { toast(er.message, 5000); }
    if (b.dataset.then) { loadReview(); return setView(b.dataset.then); }
    loadDash(); loadHealth();
  });

  /* ------------------------------------------------------------ review inbox
     What an AI wrote but a person should see first: a possible contradiction, low confidence,
     content from outside. Accepting makes it a normal memory; discarding keeps a copy in
     .pirot/inbox/discarded. Nothing here is searchable until accepted. */
  let review = [], revTypes = [], revEdit = null;
  async function loadReview() {
    let r; try { r = await api("/api/inbox"); } catch { return; }
    review = r.items; revTypes = r.types;
    const b = $("#revBadge");
    b.hidden = !review.length; b.textContent = review.length > 99 ? "99+" : review.length;
    if (view === "review") renderReview();
  }
  // "[[Deploy steps]] (ck9iw)" in a gate message -> the title in bold
  const revMsg = t => esc(t[0].toUpperCase() + t.slice(1)).replace(/\[\[([^\]]+)\]\](?: \(\w+\))?/g, "<b>$1</b>");
  function revCard(p) {
    const d = p.draft, add = p.mode === "append", who = aiName(d.origin?.by || "") || "An AI";
    if (revEdit === p.pid) {
      const opts = revTypes.map(t => `<option value="${t.id}"${t.id === d.kind ? " selected" : ""} title="${esc(t.hint)}">${t.id}</option>`).join("");
      return `<div class="rv on-edit" data-pid="${p.pid}">` +
        (add ? "" : `<label class="rv-f"><span>Title</span><input class="in" data-f="title" value="${esc(d.title)}"></label>` +
          `<div class="rv-row"><label class="rv-f"><span>Type</span><select class="in" data-f="kind">${opts}</select></label>` +
          `<label class="rv-f grow"><span>Tags</span><input class="in" data-f="tags" value="${esc((d.tags || []).join(", "))}"></label></div>` +
          `<label class="rv-f"><span>Summary, one sentence</span><input class="in" data-f="summary" value="${esc(d.summary)}"></label>`) +
        `<label class="rv-f"><span>${add ? "Text to add" : "Text"}</span><textarea class="in" data-f="body" rows="7">${esc(d.body)}</textarea></label>` +
        `<div class="rv-act"><button class="btn" data-rv="save">Save and accept</button><button class="btn ghost" data-rv="cancel">Cancel</button></div></div>`;
    }
    if (p.mode === "fix" || p.mode === "merge") {
      const x = d.extra || {}, link = s => esc(s).replace(/\[\[([^\]]+)\]\]/g, "<b>$1</b>");
      const diff = p.mode === "fix" ? `<div class="rv-diff"><del>${esc(x.from || "")}]]</del><ins>${esc(x.to || "")}]]</ins></div>` : "";
      return `<div class="rv rv-fix" data-pid="${p.pid}"><div class="rv-h"><span class="rv-k">${p.mode === "fix" ? "repair" : "duplicate"}</span><h3>${esc(p.target?.t || d.title)}</h3><span class="rv-m">Pirot, ${ago(p.created)}</span></div>` +
        `<p class="rv-s">${link(d.summary)}</p>${diff}` +
        `<div class="rv-act"><button class="btn" data-rv="accept">${p.mode === "fix" ? "Apply" : "Mark as replaced"}</button>${p.target?.id ? `<button class="btn ghost" data-id="${p.target.id}">Open note</button>` : ""}<button class="btn ghost" data-rv="discard">Discard</button></div></div>`;
    }
    const head = `<div class="rv-h"><span class="rv-k">${add ? "addition" : esc(d.kind)}</span><h3>${esc(d.title)}</h3><span class="rv-m">${esc(who)}, ${ago(p.created)}</span></div>`;
    const into = add && p.target ? `<p class="rv-to">Adds to <button class="chip" data-id="${p.target.id}"><span class="dot"></span>${esc(p.target.t)}</button></p>` : "";
    const sum = !add && d.summary ? `<p class="rv-s">${esc(d.summary)}</p>` : "";
    const vs = p.conflicts.length ? p.conflicts.map(c => `<div class="rv-vs"><div><span class="rv-l">Saved before</span><button class="rv-old" data-id="${c.id}">${esc(c.t)}</button><p>${esc(c.summary)}</p></div><div><span class="rv-l">New</span><b>${esc(d.title)}</b><p>${esc(d.summary)}</p></div></div>`).join("") : "";
    const flags = p.conflicts.length ? p.flags.filter(f => !f.startsWith("may contradict")) : p.flags;
    const why = flags.length ? `<p class="rv-why">${flags.map(revMsg).join(" ")}</p>` : "";
    const meta = [d.tags?.length ? d.tags.map(t => "#" + esc(t)).join(" ") : "", d.project ? esc(d.project) : "", `confidence ${Math.round((d.confidence || 0) * 100)}%`, d.untrusted ? "from outside" : ""].filter(Boolean).join("&ensp;");
    const repl = p.conflicts.length === 1 ? `<button class="btn" data-rv="replace" title="The old memory is kept and marked as replaced">Replace “${esc(p.conflicts[0].t)}”</button><button class="btn ghost" data-rv="accept">Keep both</button>` : `<button class="btn" data-rv="accept">Accept</button>`;
    return `<div class="rv" data-pid="${p.pid}">${head}${into}${sum}${vs}<div class="rv-body d-body">${md(d.body)}</div>${why}<div class="rv-meta">${meta}</div>` +
      `<div class="rv-act">${repl}<button class="btn ghost" data-rv="edit">Edit</button><button class="btn ghost" data-rv="discard">Discard</button></div></div>`;
  }
  function renderReview() {
    $("#revSum").textContent = review.length
      ? `${plural(review.length, "memory", "memories")} your AI wrote ${review.length === 1 ? "waits" : "wait"} for you. ${review.length === 1 ? "It isn't" : "They aren't"} searchable until you accept.`
      : "";
    $("#revList").innerHTML = review.length ? review.map(revCard).join("")
      : `<div class="act-empty"><p>Nothing to review. Clean, confident memories go straight into your brain; this is where the rest waits: possible contradictions, low confidence, and text from web pages or files.</p></div>`;
  }
  $("#v-review").addEventListener("click", async e => {
    const c = e.target.closest("[data-id]"); if (c) return openDoc(c.dataset.id);
    const btn = e.target.closest("[data-rv]"); if (!btn) return;
    const card = btn.closest(".rv"), pid = card.dataset.pid, p = review.find(x => x.pid === pid), act = btn.dataset.rv;
    if (act === "edit") { revEdit = pid; renderReview(); card.parentNode.querySelector(`[data-pid="${pid}"] .in`)?.focus(); return; }
    if (act === "cancel") { revEdit = null; return renderReview(); }
    let edit = {};
    if (act === "replace") edit.supersedes = [p.conflicts[0].t];
    if (act === "save") {
      for (const f of card.querySelectorAll("[data-f]")) edit[f.dataset.f] = f.dataset.f === "tags" ? f.value.split(",").map(x => x.trim()).filter(Boolean) : f.value;
    }
    btn.disabled = true;
    try {
      if (act === "discard") { await api("/api/inbox/discard", { pid }); toast("Discarded. A copy stays in .pirot/inbox/discarded"); }
      else { const r = await api("/api/inbox/accept", { pid, edit }); toast(act === "replace" ? "Accepted. The old memory is kept, marked as replaced" : "Accepted"); if (r.id) Pirot?.react?.("write"); }
      revEdit = null;
      card.classList.add("gone");
      await new Promise(r => setTimeout(r, 180));
      await loadReview();
    } catch (err) { btn.disabled = false; toast("Not accepted: " + err.message.replace(/\[\[([^\]]+)\]\](?: \(\w+\))?/g, "“$1”"), 7000); }
  });

  /* ------------------------------------------------------------ live pulse */
  let lastBubble = 0, srcSig = "";
  async function pulse() {
    let r;
    try { r = await api("/api/pulse" + (offset === null ? "" : "?since=" + offset)); }
    catch { return; }
    const first = offset === null;
    offset = r.offset;
    const sig = JSON.stringify([r.sources, r.syncing]);
    if (sig !== srcSig) {
      srcSig = sig;
      cfg.sources = r.sources;
      syncing = new Set(r.syncing);
      renderTree();
      if (!$("#settings").hidden && setSection === "folders") renderSettings();
    }
    if (r.version !== version) await loadGraph();
    if (!r.events.length) return;
    const fresh = new Set(r.events);
    events.push(...r.events);
    if (events.length > 1000) events = events.slice(-800);
    if (first) { if (view === "activity") renderActivity(); return; }
    if (r.events.some(e => e.op === "propose")) loadReview();
    const ai = r.events.filter(e => isAI(e.who));
    if (ai.length && view !== "activity") { unseen += ai.length; updateBadge(); }
    if (view === "activity") renderActivity(fresh);
    for (const e of r.events) {
      const write = e.op === "write" || e.op === "create";
      for (const id of e.ids || []) {
        const n = G.byIdNode?.get(id);
        if (n) pulses.push({ node: n, t0: performance.now() + Math.random() * 120, write });
      }
    }
    kick();
    const last = ai[ai.length - 1];
    if (last && cfg.companion !== false && window.Pirot) {
      const firstT = last.ids?.length ? G.byId.get(last.ids[0])?.t : "";
      const what = last.op === "write" ? `saved <b>${esc(last.q)}</b>`
        : last.op === "propose" ? `wants to save <b>${esc(last.q)}</b>. It waits in Review`
        : last.op === "handoff" ? `left a handoff for the next AI`
        : last.op === "start" ? `started work in <b>${esc(last.q || "a folder")}</b>`
        : last.op === "fact" ? `saved a project fact`
        : firstT ? `is reading <b>${esc(firstT)}</b>`
        : last.op === "search" || last.op === "context" ? `looked for <b>${esc(last.q)}</b>` : "is looking around";
      const msg = `${esc(aiName(last.who))} ${what}`;
      liveAi();
      // now and then Pirot flies over to the dot the AI is reading and pecks at it
      const target = view === "graph" && Date.now() - lastVisit > 20000 && G.byIdNode?.get(last.ids?.[0]);
      let flew = false;
      if (target) {
        const r = cv.getBoundingClientRect(), [x, y] = toScreen(target.x, target.y);
        if (x > 40 && x < visibleW() - 40 && y > 40 && y < H - 40) { lastVisit = Date.now(); flew = true; lastBubble = Date.now(); Pirot.visit(r.left + x, r.top + y, msg); }
      }
      if (!flew) {
        Pirot.react(last.op === "write" || last.op === "handoff" || last.op === "fact" ? "write" : "read");
        if (Date.now() - lastBubble > 2200) { lastBubble = Date.now(); Pirot.say(msg, 3800); }
      }
    }
  }
  let lastVisit = 0;

  /* connected AIs, in the sidebar: who can reach the brain, and who is using it right now */
  let liveT = 0;
  async function liveAi() {
    clearTimeout(liveT); liveT = setTimeout(liveAi, 20000);
    let r; try { r = await api("/api/ai/live"); } catch { return; }
    const el = $("#aiLive"), list = r.clients.filter(c => c.connected).sort((a, b) => b.last_seen - a.last_seen);
    el.hidden = !list.length;
    if (!list.length) return;
    const row = c => {
      const now = c.last_seen && r.now - c.last_seen < 120000;
      return `<span class="ai-row${now ? " now" : ""}"><i class="ai-dot${now ? " now" : ""}"></i><span class="n">${esc(c.name)}</span><span class="t">${now ? "now" : c.last_seen ? ago(c.last_seen) : ""}</span></span>`;
    };
    el.innerHTML = `<span class="ai-h">Connected AIs</span>` + list.slice(0, 4).map(row).join("") + (list.length > 4 ? `<span class="ai-more">+${list.length - 4} more</span>` : "");
  }
  $("#aiLive").addEventListener("click", () => openSettings("ai"));
  (function loop() { pulse().finally(() => setTimeout(loop, document.hidden ? 4000 : 1200)); })();

  /* ------------------------------------------------------------ palette (⌘K) */
  const pal = $("#palette"), palIn = $("#palIn"), palList = $("#palList");
  let palItems = [], palSel = 0, palSeq = 0;
  const COMMANDS = () => [
    { t: "New memory", k: "⌘N", run: () => newMemory() },
    { t: "Link a folder", run: () => linkFolder() },
    { t: "Show graph", run: () => setView("graph") },
    { t: "Show activity", run: () => setView("activity") },
    { t: "Show health", run: () => setView("health") },
    { t: "Show review", run: () => setView("review") },
    { t: "Open settings", k: "⌘,", run: () => openSettings() },
    { t: "Set up AI access", run: () => openSettings("ai") },
    { t: "Copy briefing for any AI", run: () => fetch("/a/start", { headers: { "X-Agent": "you" } }).then(r => r.text()).then(t => copy(t, "Briefing copied. Paste it into any AI chat.")) },
    { t: "Sync linked folders now", run: () => api("/api/sources/sync", {}).then(() => toast("Syncing linked folders")) },
    { t: document.documentElement.dataset.theme === "dark" ? "Switch to light theme" : "Switch to dark theme", run: () => setCfg({ theme: document.documentElement.dataset.theme === "dark" ? "light" : "dark" }) },
  ];
  function openPalette(q = "") {
    pal.hidden = false;
    palIn.value = q;
    palIn.focus();
    palIn.setSelectionRange(q.length, q.length);
    runPalette();
  }
  function closePalette() { pal.hidden = true; }
  async function runPalette() {
    const q = palIn.value.trim(), seq = ++palSeq;
    const cmds = COMMANDS().filter(c => !q || c.t.toLowerCase().includes(q.toLowerCase()));
    let hits = [], us = 0, fixed = null;
    if (q) {
      try { const r = await api("/api/search?k=30&q=" + encodeURIComponent(q)); hits = r.hits; us = r.us; fixed = r.fixed; } catch {}
      if (seq !== palSeq) return;
    }
    palItems = [];
    let h = "";
    if (!q) {
      const rec = recent.map(id => G.byId.get(id)).filter(Boolean).slice(0, 6);
      if (rec.length) { h += `<li class="grp">Recent</li>`; rec.forEach(n => { palItems.push({ id: n.id }); h += item(n.md ? ICON.doc : ICON.code, esc(n.t), "", n.r); }); }
    } else {
      const words = (fixed || q).toLowerCase().split(/\s+/).filter(w => w.length > 1 && !w.startsWith("#"));
      const hl = s => { let x = esc(s); for (const w of words) x = x.replace(new RegExp(`(${w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi"), "<mark>$1</mark>"); return x; };
      if (hits.length) h += `<li class="grp">${fixed ? `Nothing for “${esc(q)}”. Closest matches` : "Memories and files"}</li>`;
      hits.forEach(x => { palItems.push({ id: x.id }); h += item(/\.(md|markdown|mdx|txt)$/i.test(x.r) ? ICON.doc : ICON.code, hl(x.t), hl(x.snip), x.r.startsWith("Sources/") ? x.r.slice(8) : x.r); });
      if (!hits.length) { palItems.push({ create: q }); h += `<li class="none" data-i="0">${ICON.plus}Create a memory called “${esc(q)}”</li>`; }
    }
    if (q && !q.startsWith("#")) {
      // the same text an agent gets from `pirot ctx`, ready to paste into a web chat
      const ask = { t: `Copy AI context for “${q}”`, run: () => fetch(`/a/context?budget=${cfg.budget || 600}&q=` + encodeURIComponent(q), { headers: { "X-Agent": "you" } }).then(r => r.text()).then(t => copy(t, "Context copied. Paste it into any AI chat.")) };
      cmds.unshift(ask);
    }
    if (cmds.length) { h += `<li class="grp">Commands</li>`; cmds.forEach(c => { palItems.push({ cmd: c }); h += item(ICON.cmd, esc(c.t), "", c.k || ""); }); }
    palList.innerHTML = h;
    palSel = 0; markPal();
    $("#palFoot").innerHTML = q ? `<span>${plural(hits.length, "result", "results")} in ${(us / 1000).toFixed(2)} ms</span><span>↑↓ to move, ↵ to open</span>` : `<span>Type to search everything in your brain. Use #tag to filter.</span><span>esc to close</span>`;
    function item(ic, t, s, p) { return `<li data-i="${palItems.length - 1}" role="option">${ic}<div class="tx"><div class="t">${t}</div>${s ? `<div class="s">${s}</div>` : ""}</div>${p ? `<span class="p">${esc(p)}</span>` : ""}</li>`; }
  }
  function markPal() {
    palList.querySelectorAll("[data-i]").forEach(li => li.classList.toggle("sel", +li.dataset.i === palSel));
    palList.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
  }
  function choosePal(i) {
    const it = palItems[i]; if (!it) return;
    closePalette();
    if (it.id) openDoc(it.id);
    else if (it.cmd) it.cmd.run();
    else if (it.create) newMemory(it.create);
  }
  let palT = 0;
  palIn.addEventListener("input", () => { clearTimeout(palT); palT = setTimeout(runPalette, 25); });
  palIn.addEventListener("keydown", e => {
    if (e.key === "ArrowDown") { e.preventDefault(); palSel = Math.min(palItems.length - 1, palSel + 1); markPal(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); palSel = Math.max(0, palSel - 1); markPal(); }
    else if (e.key === "Enter") { e.preventDefault(); choosePal(palSel); }
    else if (e.key === "Escape") { e.preventDefault(); closePalette(); }
  });
  palList.addEventListener("mousemove", e => { const li = e.target.closest("[data-i]"); if (li && +li.dataset.i !== palSel) { palSel = +li.dataset.i; markPal(); } });
  palList.addEventListener("click", e => { const li = e.target.closest("[data-i]"); if (li) choosePal(+li.dataset.i); });
  pal.addEventListener("mousedown", e => { if (e.target === pal) closePalette(); });
  $("#navSearch").onclick = () => openPalette();

  /* ------------------------------------------------------------ linked folders */
  async function linkFolder() {
    try {
      const r = await api("/api/pick", {});
      if (r.path) await addFolder(r.path);
    } catch (e) { toast(e.message); }
  }
  async function addFolder(path) {
    try {
      const r = await api("/api/sources/add", { path });
      boot = r.boot; cfg = boot.config; syncing = new Set(boot.syncing);
      openFolders.add("Sources/" + r.name); store.set("open", [...openFolders]);
      renderTree();
      toast(`Linked “${r.name}”. Copying files…`);
      if (!$("#settings").hidden) renderSettings();
      return true;
    } catch (e) { toast(e.message, 4200); return false; }
  }
  window.pirotDragHover = on => { $("#dropzone").hidden = !on; };
  window.pirotDrop = async paths => {
    $("#dropzone").hidden = true;
    for (const p of paths) await addFolder(p);
  };

  /* ------------------------------------------------------------ settings */
  let setSection = "appearance";
  function openSettings(section) {
    if (section) setSection = section;
    $("#settings").hidden = false;
    renderSettings();
  }
  function closeSettings() { $("#settings").hidden = true; }
  const seg = (key, opts) => `<div class="seg" data-key="${key}">${opts.map(([v, l]) => `<button data-v='${JSON.stringify(v)}' class="${JSON.stringify(cfg[key]) === JSON.stringify(v) ? "on" : ""}">${l}</button>`).join("")}</div>`;
  const sw = key => `<button class="sw${cfg[key] !== false ? " on" : ""}" data-sw="${key}" role="switch" aria-checked="${cfg[key] !== false}"></button>`;
  const opt = (l, d, ctrl) => `<div class="opt"><div><div class="l">${l}</div>${d ? `<div class="d">${d}</div>` : ""}</div>${ctrl}</div>`;
  const codeBox = (txt) => `<div class="code-box"><pre>${esc(txt)}</pre><button class="btn ghost" data-copy="${esc(txt)}">Copy</button></div>`;

  function renderSettings() {
    $$("#setNav button").forEach(b => b.classList.toggle("on", b.dataset.s === setSection));
    const exe = boot.exe || "pirot", url = boot.url || location.origin;
    let h = "";
    if (setSection === "appearance") {
      h = `<h2>Appearance</h2><p class="lead">How Pirot looks on this computer.</p>` +
        opt("Theme", "", seg("theme", [["dark", "Dark"], ["light", "Light"], ["system", "System"]])) +
        opt("Document font", "The typeface memories are shown in.", seg("font", [["sans", "Sans"], ["serif", "Serif"], ["mono", "Mono"]])) +
        opt("Open memories as", "Side peek keeps the graph visible next to the memory.", seg("open_mode", [["peek", "Side peek"], ["page", "Full page"]])) +
        opt("Always show labels", "Name every dot in the graph, not only hubs and the ones you hover.", sw("labels")) +
        opt("Show linked files in the graph", "Turn off to see only your memories.", sw("graph_sources")) +
        opt("Animations", "Graph motion, transitions and pulses.", sw("motion")) +
        opt("Pirot", "The bird reacts when an AI reads or writes your brain.", sw("companion"));
    } else if (setSection === "folders") {
      const cards = (cfg.sources || []).map(s => {
        const st = syncing.has(s.name) ? "Syncing…" : s.last_sync ? `${plural(s.files, "file", "files")}, ${bytes(s.bytes)}, synced ${ago(s.last_sync)}` : "Not synced yet";
        return `<div class="src-card"><div class="meta"><div class="nm">${esc(s.name)}</div><div class="pth" title="${esc(s.path)}">${esc(s.path)}</div><div class="${s.error ? "err" : "pth"}">${esc(s.error || st)}</div></div>` +
          `<button class="btn ghost" data-sync="${esc(s.name)}"${syncing.has(s.name) ? " disabled" : ""}>Sync now</button><button class="btn danger" data-remove="${esc(s.name)}">Remove</button></div>`;
      }).join("");
      h = `<h2>Linked folders</h2><p class="lead">Pirot keeps a synced, read-only copy of each folder inside your brain, so any AI can search it instantly. Your originals are never changed.</p>` +
        (cards || `<p class="lead">No folders linked yet.</p>`) +
        `<div class="row-btns"><button class="btn" data-act="link">Link a folder…</button>${(cfg.sources || []).length ? `<button class="btn ghost" data-syncall>Sync all now</button>` : ""}</div>` +
        `<p class="lead" style="margin-top:10px">You can also drop a folder onto the window.</p>` +
        `<h3>Sync</h3>` +
        opt("Check for changes", "Pirot also syncs every time the app starts.", seg("sync_minutes", [[0, "Manually"], [5, "5 min"], [15, "15 min"], [60, "Hourly"]])) +
        opt("File types", "Extensions that are copied and searchable.", `<input class="in" style="width:300px" data-list="extensions" value="${esc((cfg.extensions || []).join(", "))}">`) +
        opt("Skip folders named", "Never copied, wherever they appear.", `<input class="in" style="width:300px" data-list="exclude" value="${esc((cfg.exclude || []).join(", "))}">`) +
        opt("Largest file", "Bigger files are skipped, in KB.", `<input class="in num" type="number" min="16" max="16384" data-num="max_file_kb" value="${cfg.max_file_kb}">`);
    } else if (setSection === "ai") {
      const json = JSON.stringify({ mcpServers: { pirot: { command: exe, args: ["--vault", (G.stats || {}).root || "", "mcp"] } } }, null, 2);
      const agents = `## Memory: Pirot Brain\nThe user keeps a local second brain that all their AIs share. Use it from the shell:\n- Starting work in a project: \`pirot start\` shows its saved facts and what the last AI did.\n- Before asking the user or re-reading many files: \`pirot ctx "question"\`.\n- Worth keeping: \`pirot save "Title" "text"\`; a fact about this project: \`pirot fact "text"\`.\n- Before you finish real work: \`pirot handoff "done: … · next: …"\`.`;
      h = `<h2>AI access</h2><p class="lead">Pirot works with Claude Code and Codex. Open either in any terminal and your brain is already there. Everything stays on this computer.</p>` +
        `<h3>Let your AI connect itself</h3><p class="lead">Tell Claude Code or Codex: <i>“Connect yourself to Pirot Brain.”</i> If it doesn't know how, give it this line. It works in a session that is already open.</p>` +
        codeBox(`Run \`${aiState?.shell?.cmd_ok === false ? exe : "pirot"} connect\` to connect yourself to Pirot Brain, then \`pirot start\`.`) +
        opt("Connect new AI tools automatically", "When you install another AI tool, Pirot adds itself the next time the app starts.", sw("auto_connect")) +
        `<h3>In the terminal</h3><p class="lead">Works with any AI that can run a shell command, with or without MCP. Pirot only edits its own marked lines, and keeps a backup of every file it touches.</p>` +
        `<div id="aiTerm"></div>` +
        opt("Teach AIs about the brain", "A short block in CLAUDE.md and AGENTS.md tells each AI the four commands below. Your own text stays as it is.", sw("shell_notes")) +
        opt("Brief Claude Code when a session starts", "Every new session opens with the project's facts and the last AI's handoff, about 250 tokens.", sw("brief_on_start")) +
        codeBox(`pirot start\npirot ctx "how do we deploy?"\npirot save "Title" "text"\npirot handoff "done … · next …"`) +
        `<div id="aiTools"><p class="lead">Looking for AI tools…</p></div>` +
        `<h3>Other MCP apps</h3><p class="lead">For an app Pirot doesn't know yet, add this to its MCP config.</p>` + codeBox(json) +
        `<h3>Instructions for other agents</h3><p class="lead">For an agent Pirot doesn't set up itself: paste this into its instructions.</p>` + codeBox(agents) +
        `<h3>Over HTTP</h3><p class="lead">While the app is open, scripts can use plain-text endpoints.</p>` + codeBox(`curl "${url}/a/context?q=your+question&budget=400"`) +
        `<h3>Context size</h3>` +
        opt("Default budget", "Tokens returned by brain_context when the agent doesn't ask for a size.", `<input class="in num" type="number" min="100" max="8000" step="50" data-num="budget" value="${cfg.budget}">`) +
        `<h3>See what an AI sees</h3><p class="lead">Ask a question the way an agent would. You get the exact text it receives.</p>` +
        `<div class="preview"><input class="in" id="pvIn" placeholder="e.g. how do linked folders work"><button class="btn" id="pvGo">Preview</button></div><div id="pvOut"></div>`;
    } else {
      const s = G.stats || {};
      h = `<h2>Storage</h2><p class="lead">Your brain is a normal folder of Markdown files. Back it up, sync it, or open it in any editor.</p>` +
        `<dl class="kv"><dt>Brain folder</dt><dd>${esc(s.root || "")}</dd><dt>Memories</dt><dd>${fmtN(s.notes || 0)}</dd><dt>Linked files</dt><dd>${fmtN(s.files || 0)}</dd><dt>Links</dt><dd>${fmtN(s.links || 0)}</dd><dt>Total size</dt><dd>${fmtN(s.tokens || 0)} tokens</dd><dt>Index time</dt><dd>${(s.ms || 0).toFixed(1)} ms</dd></dl>` +
        `<div class="row-btns"><button class="btn ghost" data-revealroot>${navigator.platform.startsWith("Mac") ? "Show in Finder" : "Show folder"}</button></div>` +
        `<p class="lead" style="margin-top:18px">Memories you delete go to <code>.pirot/trash</code> inside the brain folder. Settings and the activity log live in <code>.pirot</code> too.</p>`;
    }
    $("#setBody").innerHTML = h;
    if (setSection === "ai") loadAi();
  }

  /* AI tools: found on this computer, connected with one switch, model picked per tool */
  let aiState = null;
  async function loadAi(data) {
    try { aiState = data || await api("/api/ai"); } catch (e) { $("#aiTools").innerHTML = `<p class="lead">${esc(e.message)}</p>`; return; }
    const el = $("#aiTools"); if (!el) return;
    const sh = aiState.shell, tm = $("#aiTerm");
    if (sh && tm) tm.innerHTML = opt("<code>pirot</code> command",
      sh.cmd_ok ? `Installed at ${esc(sh.cmd)}. Type <code>pirot doctor</code> in a terminal to check every AI.` : cfg.shell_cmd === false ? "Off. AIs get the full path to the app instead." : `Not installed yet. It goes to ${esc(sh.cmd)}.`,
      sw("shell_cmd"));
    const found = aiState.clients.filter(c => c.installed || c.connected);
    const missing = aiState.clients.filter(c => !c.installed && !c.connected);
    const card = c => {
      const on = c.connected && !c.off;
      const st = !c.connected ? (c.off ? "Turned off. Switch on to connect." : "Not connected yet.")
        : !c.current ? "Points to an older copy of Pirot. Switch off and on to update."
        : c.kind === "terminal" ? "Connected. Every new session sees your brain." : "Connected. Restart the app once to see your brain.";
      const model = c.model_in_app ? `<span class="ai-m in-app">Model is picked inside ${esc(c.name)}</span>`
        : (() => {
          const opts = [...c.models];
          if (c.model && !opts.some(m => m.id === c.model)) opts.unshift({ id: c.model, label: c.model });
          return `<label class="ai-m"><span>Model</span><select class="in" data-model="${c.id}">` +
            `<option value="">Tool default</option>${opts.map(m => `<option value="${esc(m.id)}"${m.id === c.model ? " selected" : ""}>${esc(m.label)}</option>`).join("")}` +
            `<option value="__other">Other model…</option></select></label>`;
        })();
      const active = c.last_seen && aiState.now - c.last_seen < 120000;
      const tags = on && c.via?.length ? `<span class="ai-via">${c.via.map(v => `<i title="${v === "MCP" ? "Tools over MCP" : v === "Terminal" ? "Knows the pirot command from its instruction file" : "Gets a briefing when a session starts"}">${v}</i>`).join("")}</span>` : "";
      const use = on ? `<div class="ai-use${active ? " now" : ""}">${seen(c.last_seen, aiState.now)}${c.calls_24h ? ` · ${plural(c.calls_24h, "call", "calls")} today, ${fmtN(c.tokens_24h)} tokens` : ""}</div>` : "";
      return `<div class="ai-card${on ? " on" : ""}"><div class="ai-ic">${PX.icon(c.kind === "terminal" ? "term" : c.kind === "editor" ? "code" : "app")}</div>` +
        `<div class="meta"><div class="nm">${esc(c.name)}${on ? `<span class="ai-dot${active ? " now" : ""}" title="${active ? "Active now" : "Connected"}"></span>` : ""}${tags}</div>${use}<div class="pth">${esc(st)}</div>${model}</div>` +
        `<button class="sw${on ? " on" : ""}" data-ai="${c.id}" role="switch" aria-checked="${on}" aria-label="Connect ${esc(c.name)}"></button></div>`;
    };
    const conn = found.filter(c => c.connected && !c.off), act = conn.filter(c => c.last_seen && aiState.now - c.last_seen < 120000);
    el.innerHTML = `<h3>Found on this computer</h3><p class="lead ai-sum">${conn.length ? `<b>${conn.length} of ${found.length}</b> connected${act.length ? `. Active now: <b>${act.map(c => esc(c.name)).join(", ")}</b>` : ""}.` : "Nothing connected yet. Switch a tool on below."}</p>` + (found.length ? found.map(card).join("") : `<p class="lead">Neither Claude Code nor Codex is installed yet. Install one, then reopen this page.</p>`) +
      (missing.length ? `<p class="lead ai-missing">Also supported: ${missing.map(c => esc(c.name)).join(", ")}. Pirot connects them as soon as they're installed.</p>` : "");
  }
  $("#setBody").addEventListener("click", async e => {
    const b = e.target.closest("[data-ai]"); if (!b) return;
    const c = aiState.clients.find(x => x.id === b.dataset.ai), on = !(c.connected && !c.off);
    b.classList.toggle("on", on); b.disabled = true;
    try {
      await loadAi(await api("/api/ai/connect", { id: c.id, on }));
      toast(on ? `${c.name} can now use your brain.` : `${c.name} is disconnected. Pirot won't add it back.`);
      if (on) Pirot.react("write");
    } catch (er) { toast(er.message, 4200); loadAi(); }
  });
  $("#setBody").addEventListener("change", async e => {
    const t = e.target.closest("[data-model]"); if (!t) return;
    const c = aiState.clients.find(x => x.id === t.dataset.model);
    if (t.value === "__other") {
      // swap the menu for a text field to type any model name the tool accepts
      const inp = document.createElement("input");
      Object.assign(inp, { className: "in", placeholder: "Model name, then Enter", spellcheck: false });
      inp.dataset.model = c.id; t.replaceWith(inp); inp.focus();
      return;
    }
    try {
      await loadAi(await api("/api/ai/model", { id: c.id, model: t.value.trim() }));
      toast(t.value.trim() ? `${c.name} now starts with ${t.value.trim()}.` : `${c.name} uses its default model again.`);
    } catch (er) { toast(er.message, 4200); }
  });
  $("#setNav").addEventListener("click", e => { const b = e.target.closest("[data-s]"); if (b) { setSection = b.dataset.s; renderSettings(); $("#setBody").scrollTop = 0; } });
  $("#setBody").addEventListener("click", async e => {
    const t = e.target;
    const sg = t.closest(".seg button");
    if (sg) { await setCfg({ [sg.parentElement.dataset.key]: JSON.parse(sg.dataset.v) }); return renderSettings(); }
    const s = t.closest("[data-sw]");
    if (s) { await setCfg({ [s.dataset.sw]: cfg[s.dataset.sw] === false }); return renderSettings(); }
    if (t.closest("[data-copy]")) return copy(t.closest("[data-copy]").dataset.copy);
    if (t.closest("[data-act]")) return runAct(t.closest("[data-act]").dataset.act);
    if (t.closest("[data-syncall]")) { await api("/api/sources/sync", {}); syncing = new Set((cfg.sources || []).map(x => x.name)); renderTree(); return renderSettings(); }
    const sy = t.closest("[data-sync]");
    if (sy) { await api("/api/sources/sync", { name: sy.dataset.sync }); syncing.add(sy.dataset.sync); renderTree(); return renderSettings(); }
    const rm = t.closest("[data-remove]");
    if (rm) {
      if (!rm.dataset.armed) { rm.dataset.armed = "1"; rm.textContent = "Remove copy?"; return; }
      try {
        boot = await api("/api/sources/remove", { name: rm.dataset.remove }); cfg = boot.config;
        toast(`Removed the copy of “${rm.dataset.remove}”. Your original folder is untouched.`, 3600);
        if (cur && cur.rel.startsWith("Sources/" + rm.dataset.remove + "/")) closeDoc();
        loadGraph(); renderSettings();
      } catch (er) { toast(er.message); }
      return;
    }
    if (t.closest("[data-revealroot]")) return api("/api/reveal", {}).catch(er => toast(er.message));
    if (t.id === "pvGo") return preview();
  });
  $("#setBody").addEventListener("change", async e => {
    const t = e.target;
    if (t.dataset.list) await setCfg({ [t.dataset.list]: t.value.split(",").map(x => x.trim().replace(/^\./, "")).filter(Boolean) });
    if (t.dataset.num) await setCfg({ [t.dataset.num]: Math.max(+t.min || 0, Math.min(+t.max || 1e9, parseInt(t.value) || 0)) });
  });
  $("#setBody").addEventListener("keydown", e => {
    if (e.target.id === "pvIn" && e.key === "Enter") preview();
    if (e.target.matches("input[data-model]") && e.key === "Enter") e.target.blur();
  });
  async function preview() {
    const q = $("#pvIn").value.trim(); if (!q) return;
    const r = await api(`/api/ctx?budget=${cfg.budget}&q=${encodeURIComponent(q)}`);
    $("#pvOut").innerHTML = `<p class="lead" style="margin:14px 0 0">${fmtN(r.tokens)} tokens, the agent can ask for more.</p>` + codeBox(r.text);
  }
  $("#setClose").onclick = closeSettings;
  $("#settings").addEventListener("mousedown", e => { if (e.target.id === "settings") closeSettings(); });
  $("#setBtn").onclick = () => openSettings();

  /* ------------------------------------------------------------ actions + keys */
  function runAct(a) {
    if (a === "new") newMemory();
    if (a === "link") linkFolder();
    if (a === "ai") openSettings("ai");
  }
  document.addEventListener("click", e => { const a = e.target.closest("#emptyGraph [data-act]"); if (a) runAct(a.dataset.act); });
  $("#newBtn").onclick = () => newMemory();
  $("#linkBtn").onclick = () => linkFolder();

  document.addEventListener("keydown", e => {
    const mod = e.metaKey || e.ctrlKey;
    const typing = /INPUT|TEXTAREA/.test(document.activeElement?.tagName);
    if (mod && e.key.toLowerCase() === "k") { e.preventDefault(); pal.hidden ? openPalette() : closePalette(); return; }
    if (mod && e.key.toLowerCase() === "n") { e.preventDefault(); newMemory(); return; }
    if (mod && e.key === ",") { e.preventDefault(); openSettings(); return; }
    if (mod && e.key.toLowerCase() === "e" && cur) { e.preventDefault(); toggleEdit(); return; }
    if (mod && e.key.toLowerCase() === "s" && editing) { e.preventDefault(); saveNow(); return; }
    if (e.key === "Escape") {
      if (!pal.hidden) return closePalette();
      if (!$("#settings").hidden) return closeSettings();
      if (!$("#dMenu").hidden) { $("#dMenu").hidden = true; return; }
      if (editing) return toggleEdit();
      if (cur) return closeDoc();
    }
    if (typing || mod) return;
    if (e.key === "f" && view === "graph") fit();
    if (e.key === "/") { e.preventDefault(); openPalette(); }
  });

  /* ------------------------------------------------------------ splash: Pirot assembles pixel by pixel */
  function splash() {
    const el = $("#splash");
    const reduce = cfg.motion === false || matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduce || document.hidden || sessionStorage.pirotSplash) { el.hidden = true; return Promise.resolve(); }
    sessionStorage.pirotSplash = 1;
    const S = 6, cv = $("#splashCv"), c = cv.getContext("2d");
    cv.width = PX.SW * S; cv.height = PX.SH * S;
    const off = document.createElement("canvas"); off.width = PX.SW; off.height = PX.SH;
    PX.drawBird(off.getContext("2d"), 1, { frame: "idle", look: [1, 0], tick: 0 });
    const d = off.getContext("2d").getImageData(0, 0, PX.SW, PX.SH).data, px = [];
    for (let i = 0; i < d.length; i += 4) if (d[i + 3]) px.push([(i / 4) % PX.SW, (i / 4 / PX.SW) | 0, `rgb(${d[i]},${d[i + 1]},${d[i + 2]})`]);
    // reveal from the bottom up with some noise, like a sprite loading on an old screen
    px.sort((a, b) => (b[1] + Math.random() * 9) - (a[1] + Math.random() * 9));
    return new Promise(done => {
      const t0 = performance.now(), dur = 320;
      let shown = 0;
      const tick = t => {
        const n = Math.min(px.length, Math.ceil(px.length * Math.min(1, (t - t0) / dur)));
        for (; shown < n; shown++) { const [x, y, col] = px[shown]; c.fillStyle = col; c.fillRect(x * S, y * S, S, S); }
        if (shown < px.length) return requestAnimationFrame(tick);
        el.classList.add("t");
        setTimeout(() => { el.classList.add("out"); done(); setTimeout(() => (el.hidden = true), 180); }, 160);
      };
      requestAnimationFrame(tick);
    });
  }

  /* ------------------------------------------------------------ start */
  (async () => {
    try {
      boot = await api("/api/boot");
      cfg = boot.config;
      syncing = new Set(boot.syncing);
    } catch (e) { toast("Could not reach the brain: " + e.message, 6000); }
    applyCfg();
    const intro0 = splash();
    if (window.Pirot) Pirot.init($("#pirot"), $("#bird"), $("#bubble"));
    liveAi();
    loadReview();
    loadHealth();
    $("#bird").addEventListener("click", () => {
      const s = G.stats || {};
      const lastAI = [...events].reverse().find(e => isAI(e.who));
      Pirot.react("read");
      Pirot.say(`${plural(s.notes || 0, "memory", "memories")}${s.files ? ` and ${plural(s.files, "linked file", "linked files")}` : ""}. ` + (lastAI ? `Last AI visit: <b>${esc(lastAI.who)}</b>, ${ago(lastAI.t)}.` : "No AI has visited yet."), 4200);
    });
    await loadGraph();
    setView("graph");
    await intro0;
    intro = performance.now(); kick(); // nodes pop in once the splash lifts
    if (window.Pirot) { Pirot.react("hello"); }
  })();
})();
