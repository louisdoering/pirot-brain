/* Pirot: the pixel parrot, plus the pixel kit the rest of the app draws with.
   Everything here is hand-placed pixels. No images, no fonts. */
(() => {
  "use strict";
  // o outline · L light · B base · M mid · D dark · e eye · h halftone B/M · d halftone M/D
  const BASE = [
    "......oo",
    ".....oLLo",
    ".....oLBLo..ooooo",
    "......oLBLooLLLLLoo",
    ".......oLBLLBBBBBLLo",
    "........oLBBBBBBBBBLo",
    ".......oLBBBBBBBBLLLLo",
    ".......oBBBBBBBBLLLLLLoo",
    "......oLBBBBBBBLLLeeLLDDo",
    "......oBBBBBBBBLLLeeLLDMMo",
    "......oBBBBBBBBBLLLLLLDMMMo",
    "......oBBBBBBBBBBLMMLoDDMMo",
    "......oBBBBBBBBBBBBBoeoDDMo",
    ".....oBBBBBBBBBBBBBBoeeoDDo",
    ".....ohBhBBBBBBBBBBBBooooDo",
    "....ohhhhhBBBBBBBBBBBo..oo",
    "....ohhhhhhBBBBBBBBBBo",
    "...oMMMMMMMMBBBBBBBBBo",
    "...oMMMMMMMMBBBBBBBBBo",
    "...oDMDMDMDMDBBBBBBBo",
    "...odddddddddBBBBBBBo",
    "...odddddddddBBBBBBo",
    "...odddddddddoBBBBo",
    "...oDdddddddooooooo",
    "...oDdddddoo.oMo.oMo",
    ".oooDddDDoooooMoooMooooooo",
    "oMMoDddDDoMMMMMMMMMMMMMMMMo",
    ".oooDddDDooDDDDDDDDDDDDDDo",
    "...oDddDDo.ooooooooooooooo",
    "...oDddDo",
    "....oddDo",
    "....oddo",
    ".....oo",
  ];
  const UP = [
    "......oo",
    ".....oLLo",
    ".....oLBLo..ooooo",
    "......oLBLooLLLLLoo",
    "oo.....oLBLLBBBBBLLo",
    "oDo.....oLBBBBBBBBBLo",
    "oDMo...oLBBBBBBBBLLLLo",
    "oDdMo..oBBBBBBBBLLLLLLoo",
    ".oDdMooLBBBBBBBLLLeeLLDDo",
    ".oDddMoBBBBBBBBLLLeeLLDMMo",
    "..oDdMMhoBBBBBBBLLLLLLDMMMo",
    "..oDddMhhoBBBBBBBLMMLoDDMMo",
    "...oDdMhhhoBBBBBBBBBoeoDDMo",
    "...oDdMMhBBoBBBBBBBBoeeoDDo",
    "....oDdMhhBBBBBBBBBBBoo.oDo",
    ".....ooMhBBBBBBBBBBBBo...o",
    "......ooBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBo",
    "....oooBBBBBBoBBBBo",
    "...oDdddddddo.ooooo",
    "...oDdddddoo.oMo.oMo",
  ];
  const MID = [
    "",
    "", "", "", "", "", "", "", "", "", "", "",
    ".....ohhhhhBBBBBBBBBoeoDDMo",
    ".....ohhhhhhBBBBBBBBoeeoDDo",
    "....oMMMMMMMMBBBBBBBBoo.oDo",
    "....oMMMMMMMMBBBBBBBBo...o",
    "....oDMDMDMDMDBBBBBBBo",
    "....odddddddddBBBBBBBo",
    "....odddddddddBBBBBBBo",
    "....odddddddddBBBBBBo",
    ".....ooBBBBBBBBBBBBBo",
    "......oBBBBBBBBBBBBo",
    "....oooBBBBBBoBBBBo",
    "...oDdddddddo.ooooo",
    "...oDdddddoo.oMo.oMo",
  ];
  const SW = 28, SH = BASE.length; // sprite size in pixels
  const grid = rows => rows.map(r => r.padEnd(SW, ".").split(""));
  const base = grid(BASE);
  // a frame only replaces the rows it defines; the face (x >= 15) always comes from the base
  const frame = rows => base.map((r, y) => (rows[y] ? rows[y].padEnd(SW, ".").split("") : r).map((c, x) => x >= 15 && y < 16 ? base[y][x] : c));
  const FRAMES = { idle: base, up: frame(UP), mid: frame(MID) };

  const PAL = { o: "#0b1117", L: "#F0F5F7", B: "#B8D0DE", M: "#7394AC", D: "#354B60", e: "#101820" };
  const EYE = [18, 8]; // top-left of the 2×2 eye

  /** Draw the parrot into ctx. Units are sprite pixels; s = device pixels per sprite pixel. */
  function drawBird(ctx, s, st, ox = 0, oy = 0) {
    const map = FRAMES[st.frame] || base;
    const head = st.head || 0;
    const put = (x, y, c) => { ctx.fillStyle = c; ctx.fillRect((ox + x) * s, (oy + y) * s, s, s); };
    const row = (y, dy) => {
      const r = map[y];
      for (let x = 0; x < SW; x++) {
        let ch = r[x];
        if (ch === ".") continue;
        if (ch === "h") ch = (x + y) & 1 ? "M" : "B";
        else if (ch === "d") ch = (x + y + (st.shimmer ? st.tick : 0)) & 1 ? "D" : "M";
        if (ch === "e" && y >= EYE[1] && y <= EYE[1] + 1 && x >= EYE[0] && x <= EYE[0] + 1 && st.blink) ch = y === EYE[1] ? "L" : "e";
        put(x, y + dy, PAL[ch]);
      }
    };
    const NECK = 13;
    if (head < 0) row(NECK, 0);
    for (let y = NECK + 1; y < SH; y++) row(y, 0);
    for (let y = 0; y <= NECK; y++) row(y, head);
    if (!st.blink) put(EYE[0] + (st.look[0] > 0 ? 1 : 0), EYE[1] + head + (st.look[1] > 0 ? 1 : 0), PAL.L);
  }

  /* ------------------------------------------------------------ pixel icons (7×7, drawn at 2px) */
  const ICONS = {
    search: [".###...", "#...#..", "#...#..", "#...#..", ".###...", "....##.", ".....##"],
    graph: ["##.....", "##..##.", "..#.##.", "..#.#..", ".#..#..", "##..##.", "##..##."],
    activity: [".......", "..#....", "..#..#.", ".#.#.#.", "##.#.##", "...##..", "......."],
    health: [".......", ".##.##.", "#######", "#######", ".#####.", "..###..", "...#..."],
    review: ["...#...", "...#...", ".#.#.#.", "..###..", "#..#..#", "#.....#", "#######"],
    settings: ["..#.#..", ".#####.", "###.###", "##...##", "###.###", ".#####.", "..#.#.."],
    doc: ["####...", "#..##..", "#...##.", "#....#.", "#.##.#.", "#....#.", "######."],
    code: [".......", ".......", ".#...#.", "#..#..#", ".#...#.", ".......", "......."],
    folder: [".......", "###....", "#..####", "#.....#", "#.....#", "#######", "......."],
    link: [".......", "###....", "#..####", "#..#..#", "#.###.#", "#..#..#", "#######"],
    plus: [".......", "...#...", "...#...", ".#####.", "...#...", "...#...", "......."],
    term: ["#######", "#.....#", "#.#...#", "#..#..#", "#.#.###", "#.....#", "#######"],
    app: ["#######", "#######", "#.....#", "#.....#", "#.....#", "#.....#", "#######"],
    minus: [".......", ".......", ".......", ".#####.", ".......", ".......", "......."],
    close: [".......", ".#...#.", "..#.#..", "...#...", "..#.#..", ".#...#.", "......."],
    wide: ["...####", ".....##", "....#.#", "...#...", "#.#....", "##.....", "####..."],
    more: [".......", ".......", ".......", "#..#..#", ".......", ".......", "......."],
    fit: ["##...##", "#.....#", ".......", ".......", ".......", "#.....#", "##...##"],
    cmd: [".......", "....#..", ".....#.", "#######", ".....#.", "....#..", "......."],
    type: [".......", ".#####.", ".#...#.", ".#...#.", ".#...#.", ".#####.", "......."],
    by: ["..###..", "..###..", "..###..", ".......", ".#####.", "#######", "#######"],
    time: [".#####.", "#..#..#", "#..#..#", "#..##.#", "#.....#", "#.....#", ".#####."],
    tags: ["#####..", "#.#..#.", "#.....#", "#....#.", "#...#..", "#..#...", "###...."],
    size: [".......", "#######", ".......", "#####..", ".......", "######.", "......."],
    links: [".......", ".#.....", "#######", ".#.....", ".....#.", "#######", ".....#."],
    sum: [".......", "#######", ".......", "#######", ".......", "####...", "......."],
    tw: [".#...", ".##..", ".###.", ".##..", ".#..."],
    drop: ["..........", "####......", "#..#######", "#........#", "#...##...#", "#..####..#", "#...##...#", "#...##...#", "#........#", "##########"],
  };
  function icon(name, cls = "ic", px = 2) {
    const m = ICONS[name]; if (!m) return "";
    const w = m[0].length, h = m.length;
    let r = "";
    m.forEach((row, y) => { let x = 0; while (x < w) { if (row[x] === "#") { let e = x; while (row[e] === "#") e++; r += `M${x} ${y}h${e - x}v1h${x - e}z`; x = e; } else x++; } });
    return `<svg class="${cls} px" viewBox="0 0 ${w} ${h}" width="${w * px}" height="${h * px}" shape-rendering="crispEdges" aria-hidden="true"><path d="${r}" fill="currentColor"/></svg>`;
  }

  /* ------------------------------------------------------------ pixel discs for the graph */
  const discs = [];
  function disc(r) { // horizontal spans [dy, x0, w] of a pixel circle of radius r
    if (discs[r]) return discs[r];
    const out = [];
    for (let y = -r; y < r; y++) {
      const yy = y + .5, w = Math.round(Math.sqrt(Math.max(0, r * r - yy * yy)));
      if (w > 0) out.push([y, -w, w * 2]);
    }
    return (discs[r] = out);
  }
  function ring(r) { // outline cells of a pixel circle
    const key = "r" + r; if (discs[key]) return discs[key];
    const inside = (x, y) => (x + .5) ** 2 + (y + .5) ** 2 <= r * r;
    const out = [];
    for (let y = -r - 1; y <= r; y++) for (let x = -r - 1; x <= r; x++)
      if (inside(x, y) && (!inside(x + 1, y) || !inside(x - 1, y) || !inside(x, y + 1) || !inside(x, y - 1))) out.push([x, y]);
    return (discs[key] = out);
  }

  /* ------------------------------------------------------------ the companion */
  const COLS = 36, ROWS = 42, OX = 4, OY = 8, SCALE = 3;
  const SPARK = [".#.", "###", ".#."], Z = ["###", "..#", ".#.", "#..", "###"];
  const wait = ms => new Promise(r => setTimeout(r, ms));

  const P = {
    st: { frame: "idle", blink: false, look: [1, 0], tick: 0, shimmer: false, head: 0 },
    hopY: 0, busy: false, sayT: 0, fx: [], sleeping: false, lastPoke: Date.now(),
    pos: { x: 0, y: 0 }, facing: 1, held: false, flying: false, dragged: false, nextIdle: Date.now() + 9000,

    init(el, canvas, bubble) {
      this.el = el; this.cv = canvas; this.bubble = bubble;
      canvas.width = COLS * SCALE; canvas.height = ROWS * SCALE;
      this.ctx = canvas.getContext("2d");
      const wake = () => { this.lastPoke = Date.now(); if (this.sleeping) this.wake(); };
      document.addEventListener("pointermove", e => {
        const r = this.cv.getBoundingClientRect();
        const ex = r.left + (OX + EYE[0] + 1) * (r.width / COLS), ey = r.top + (OY + EYE[1] + 1) * (r.height / ROWS);
        const d = Math.sign(e.clientX - ex) || 1;
        this.st.look = [this.facing < 0 ? -d : d, e.clientY > ey + 30 ? 1 : 0];
        wake();
      });
      // typing anywhere: Pirot nods along now and then
      let keys = 0;
      document.addEventListener("keydown", e => {
        wake();
        const typing = e.target.closest && e.target.closest("input, textarea, [contenteditable]");
        if (typing && !this.busy && !this.held && ++keys % 7 === 0) { this.st.head = 1; setTimeout(() => { if (!this.busy && !this.sleeping) this.st.head = 0; }, 110); }
      });
      canvas.addEventListener("pointerenter", () => { if (!this.busy) this.tilt(); });
      this.dragging(canvas);
      let last = 0;
      const loop = t => {
        if (t - last > 83) { // 12 fps keeps it feeling like a sprite
          last = t; this.st.tick++;
          if (!this.busy && !this.sleeping && !this.held) {
            if (Math.random() < .016) { this.st.blink = true; setTimeout(() => { if (!this.sleeping) this.st.blink = false; }, 140); }
            if (Date.now() - this.lastPoke > 60000) this.sleep();
            else if (Date.now() > this.nextIdle) this.idle();
          }
          this.render(t);
        }
        requestAnimationFrame(loop);
      };
      requestAnimationFrame(loop);
      this.logo();
    },

    render(t) {
      const c = this.ctx, s = SCALE;
      c.clearRect(0, 0, COLS * s, ROWS * s);
      // breathing: the body drops one pixel every other beat
      if (this.held) { this.st.frame = ["up", "mid", "up", "idle"][this.st.tick % 4]; this.st.head = -1; }
      else if (this.flying) this.st.frame = ["up", "mid", "idle", "mid"][this.st.tick % 4];
      const breathe = this.busy || this.sleeping ? 0 : (Math.floor(t / 700) % 2);
      const sleepBreath = this.sleeping ? Math.floor(t / 1400) % 2 : 0;
      drawBird(c, s, this.st, OX, OY + breathe + sleepBreath + this.hopY);
      // effects: sparkles and sleep z's, faded in hard steps
      this.fx = this.fx.filter(f => t - f.t0 < f.life);
      for (const f of this.fx) {
        const a = (t - f.t0) / f.life;
        if (f.kind === "spark") {
          if (a > .66 && (this.st.tick & 1)) continue;
          c.fillStyle = a < .33 ? PAL.L : PAL.B;
          const m = a < .25 || a > .75 ? ["#"] : SPARK;
          m.forEach((r, y) => [...r].forEach((ch, x) => ch === "#" && c.fillRect((f.x + x) * s, (f.y + y) * s, s, s)));
        } else if (f.kind === "dust") {
          const d = Math.floor(a * 4);
          c.fillStyle = a < .5 ? PAL.B : PAL.M;
          c.fillRect((f.x - d) * s, (f.y - (d >> 1)) * s, s, s);
          c.fillRect((f.x + 3 + d) * s, (f.y - (d >> 1)) * s, s, s);
        } else if (f.kind === "alert") {
          if (a > .7 && (this.st.tick & 1)) continue;
          c.fillStyle = PAL.D;
          c.fillRect(f.x * s, f.y * s, s, 3 * s);
          c.fillRect(f.x * s, (f.y + 4) * s, s, s);
        } else {
          const y = f.y - Math.floor(a * 6);
          c.fillStyle = a > .7 ? PAL.D : PAL.M;
          Z.forEach((r, yy) => [...r].forEach((ch, x) => ch === "#" && c.fillRect((f.x + x) * s, (y + yy) * s, s, s)));
        }
      }
      if (this.sleeping && t - (this.lastZ || 0) > 1500) { this.lastZ = t; this.fx.push({ kind: "z", x: OX + 22 + (this.st.tick % 3), y: OY - 1, t0: t, life: 1500 }); }
    },

    logo() {
      const c = document.getElementById("logoBird"); if (!c) return;
      const s = Math.max(1, Math.round(window.devicePixelRatio || 1));
      c.width = SW * s; c.height = SH * s;
      drawBird(c.getContext("2d"), s, { frame: "idle", look: [1, 0], tick: 0 });
    },

    say(html, ms = 3600) {
      this.bubble.innerHTML = `<div class="b-in">${html}</div><i class="b-tail"></i>`;
      this.bubble.classList.remove("show");
      void this.bubble.offsetWidth;
      this.bubble.classList.add("show");
      clearTimeout(this.sayT);
      if (ms) this.sayT = setTimeout(() => this.bubble.classList.remove("show"), ms);
    },
    hush() { this.bubble.classList.remove("show"); },

    sleep() { this.sleeping = true; this.st.blink = true; this.st.head = 1; },
    wake() { this.sleeping = false; this.st.blink = false; this.st.head = 0; this.fx = this.fx.filter(f => f.kind !== "z"); },

    async flap(n = 3) {
      for (let i = 0; i < n; i++) for (const f of ["mid", "up", "up", "mid", "idle"]) { this.st.frame = f; await wait(70); }
      this.st.frame = "idle";
    },
    async hop() { for (const y of [-1, -2, -3, -3, -2, -1, 0]) { this.hopY = y; await wait(55); } },
    async peck(n = 2) { for (let i = 0; i < n; i++) { for (const h of [1, 2, 2, 1, 0]) { this.st.head = h; await wait(60); } await wait(80); } },
    async tilt() { this.st.head = -1; await wait(420); if (!this.sleeping) this.st.head = 0; },
    sparkle(n = 5) {
      const t = performance.now();
      for (let i = 0; i < n; i++) this.fx.push({ kind: "spark", x: OX + 2 + Math.floor(Math.random() * 26), y: OY - 5 + Math.floor(Math.random() * 14), t0: t + i * 90, life: 650 });
    },

    /** React to what an agent did: reads make Pirot peck, writes make it flap and sparkle. */
    async react(kind) {
      this.lastPoke = Date.now();
      if (this.sleeping) this.wake();
      if (this.busy) return;
      this.busy = true;
      try {
        if (kind === "write") { this.st.shimmer = true; this.sparkle(6); await Promise.all([this.flap(3), this.hop()]); this.st.shimmer = false; }
        else if (kind === "read") await this.peck(2);
        else { this.sparkle(3); await Promise.all([this.hop(), this.tilt()]); }
      } finally { this.busy = false; this.hopY = 0; this.st.head = 0; }
    },
    redraw() { this.logo(); },

    /* ---------------------------------------------------------- moving around */
    still() { return document.documentElement.dataset.motion === "off" || matchMedia("(prefers-reduced-motion: reduce)").matches; },
    setPos(x, y) {
      // snap to the sprite grid, so it moves in whole pixels like the rest of it
      this.pos = { x, y };
      const q = v => Math.round(v / SCALE) * SCALE;
      this.el.style.transform = x || y ? `translate(${q(x)}px, ${q(y)}px)` : "";
    },
    face(d) { if (d && d !== this.facing) { this.facing = d; this.cv.classList.toggle("flip", d < 0); this.st.look = [1, 0]; } },
    /** Where Pirot may go: inside the graph area, measured from its home spot. */
    bounds() {
      const pr = this.el.offsetParent.getBoundingClientRect(), r = this.el.getBoundingClientRect();
      const hl = r.left - this.pos.x, ht = r.top - this.pos.y;
      return { x0: pr.left - hl - 6, x1: pr.right - hl - r.width + 6, y0: pr.top - ht - 10, y1: pr.bottom - ht - r.height + 4, hl, ht, w: r.width, h: r.height };
    },

    dragging(cv) {
      cv.addEventListener("pointerdown", e => {
        if (e.button !== 0) return;
        const sx = e.clientX, sy = e.clientY, ox = this.pos.x, oy = this.pos.y;
        let moved = false, b = null, lastX = sx;
        cv.setPointerCapture(e.pointerId);
        const mv = ev => {
          const dx = ev.clientX - sx, dy = ev.clientY - sy;
          if (!moved) {
            if (Math.hypot(dx, dy) < 5) return;
            moved = true; b = this.bounds(); this.grab();
          }
          if (Math.abs(ev.clientX - lastX) > 3) { this.face(Math.sign(ev.clientX - lastX)); lastX = ev.clientX; }
          this.setPos(Math.max(b.x0, Math.min(b.x1, ox + dx)), Math.max(b.y0, Math.min(b.y1, oy + dy)));
        };
        const up = () => {
          cv.removeEventListener("pointermove", mv); cv.removeEventListener("pointerup", up); cv.removeEventListener("pointercancel", up);
          window.removeEventListener("pointerup", up); window.removeEventListener("blur", up);
          if (this.held === false && !moved) return;
          if (moved && this.held) { this.dragged = true; setTimeout(() => (this.dragged = false), 50); this.letGo(); }
        };
        cv.addEventListener("pointermove", mv); cv.addEventListener("pointerup", up); cv.addEventListener("pointercancel", up);
        // released outside the window or the app lost focus mid-drag: let go anyway
        window.addEventListener("pointerup", up); window.addEventListener("blur", up);
      });
      // a drag is not a click
      cv.addEventListener("click", e => { if (this.dragged) e.stopImmediatePropagation(); }, true);
    },
    grab() {
      this.lastPoke = Date.now();
      if (this.sleeping) this.wake();
      this.busy = true; this.held = true; this.hush();
      this.el.classList.add("held");
      this.fx.push({ kind: "alert", x: OX + 21, y: OY - 7, t0: performance.now(), life: 700 });
    },
    async letGo() {
      this.held = false; this.st.head = 0; this.st.frame = "idle";
      this.el.classList.remove("held");
      await wait(260);
      await this.home();
      this.busy = false;
    },
    /** Fly back to the corner and land. */
    async home() {
      if (this.still()) { this.setPos(0, 0); this.face(1); return; }
      await this.flyTo(0, 0);
      this.face(1);
      await this.land();
    },
    async land() {
      this.fx.push({ kind: "dust", x: OX + 10, y: OY + SH - 1, t0: performance.now(), life: 420 });
      for (const y of [1, 1, 0]) { this.hopY = y; await wait(70); }
      this.hopY = 0;
    },
    /** Fly along an arc to (tx, ty), relative to home. */
    async flyTo(tx, ty) {
      this.el.classList.add("flying");
      const fx = this.pos.x, fy = this.pos.y, dist = Math.hypot(tx - fx, ty - fy);
      if (dist < 3) { this.setPos(tx, ty); return; }
      if (Math.abs(tx - fx) > 4) this.face(Math.sign(tx - fx));
      const dur = Math.min(1500, 380 + dist * 1.15), arc = Math.min(90, 18 + dist * .22), t0 = performance.now();
      this.flying = true;
      await new Promise(done => {
        const step = now => {
          if (this.held) return done();
          const a = Math.min(1, (now - t0) / dur), e = a < .5 ? 2 * a * a : 1 - (-2 * a + 2) ** 2 / 2;
          this.setPos(fx + (tx - fx) * e, fy + (ty - fy) * e - Math.sin(Math.PI * a) * arc);
          a < 1 ? requestAnimationFrame(step) : done();
        };
        requestAnimationFrame(step);
      });
      this.flying = false; this.st.frame = "idle";
      this.el.classList.remove("flying");
    },
    /** Fly to a point on screen (where an AI is reading), peck, fly home. */
    async visit(cx, cy, msg) {
      if (this.busy || this.held || this.still() || this.sleeping) return false;
      this.busy = true;
      try {
        const b = this.bounds();
        const tx = Math.max(b.x0, Math.min(b.x1, cx - b.hl - b.w * .45)), ty = Math.max(b.y0, Math.min(b.y1, cy - b.ht - b.h + 8));
        if (Math.hypot(tx, ty) < 60) return false;
        this.hush();
        await this.flyTo(tx, ty);
        if (this.held) return false;
        await this.land();
        if (msg) this.say(msg, 2600);
        await this.peck(2);
        await wait(1400);
        this.hush();
        if (this.held) return false;
        await this.home();
        return true;
      } finally { if (!this.held) { this.busy = false; this.st.head = 0; } this.hopY = 0; }
    },

    /** Small things a bird does on its own, every 8–16 s while nobody needs it. */
    async idle() {
      this.nextIdle = Date.now() + 8000 + Math.random() * 8000;
      if (this.still() || this.busy) return;
      this.busy = true;
      try {
        const r = Math.random();
        if (r < .26) { // look around
          for (const l of [[-1, 0], [-1, 0], [1, 0], [1, 1]]) { this.st.look = l; await wait(380); }
        } else if (r < .46) { // preen
          for (const h of [1, 2, 2, 1, 2, 2, 1, 0]) { this.st.head = h; await wait(110); }
        } else if (r < .62) { // stretch the wings
          this.st.frame = "mid"; await wait(160); this.st.frame = "up"; await wait(520); this.st.frame = "mid"; await wait(120); this.st.frame = "idle";
        } else if (r < .84) { // a few steps out and back
          const d = -(1 + Math.floor(Math.random() * 3)) * 9;
          this.face(-1);
          for (let x = 0; x >= d; x -= 3) { if (this.held) return; this.setPos(x, 0); this.hopY = (x / 3) & 1 ? -1 : 0; await wait(110); }
          this.hopY = 0; await wait(500); this.st.look = [1, 1]; await this.peck(1);
          this.face(1);
          for (let x = d; x <= 0; x += 3) { if (this.held) return; this.setPos(x, 0); this.hopY = (x / 3) & 1 ? -1 : 0; await wait(110); }
          if (!this.held) this.setPos(0, 0);
        } else { // two little hops
          await this.hop(); await wait(120); await this.hop();
        }
      } finally { if (!this.held) { this.busy = false; this.st.head = 0; this.st.frame = "idle"; } this.hopY = 0; }
    },
  };

  window.Pirot = P;
  window.PirotPixels = { drawBird, icon, disc, ring, PAL, SW, SH, BASE };
})();
