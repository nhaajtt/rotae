// The scroll story: the wheel opens over a photo, then rolls across six files. What it has passed is the result.
// The same canvas then moves on to the list of wheels and to the name at the end of the page.
import { Glass } from "./glass.js";
import { say, onLang } from "./lang.js";

const $ = (id) => document.getElementById(id), root = document.documentElement;
const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v)), mix = (a, b, t) => a + (b - a) * t;
const ease = (t) => t * t * (3 - 2 * t);
const GROUND = [214 / 255, 214 / 255, 213 / 255];
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;

let glass = null;
const canvas = $("glass");
if (!calm) try { glass = new Glass(canvas); } catch (error) { console.info("Pictures instead of the glass wheel:", error.message); }
if (!glass) root.classList.add("flat");
else start();

function start() {
  root.classList.add("live");
  const { gl } = glass;
  let dirty = true, here = null;
  const wake = () => { dirty = true; };

  // --- pictures ---
  const load = (url, options) => {
    const tex = glass.texture(), img = new Image();
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 0, 0, 0]));
    const ready = new Promise((done) => { img.onload = () => { glass.fill(tex, img, options); wake(); done(); }; img.onerror = done; });
    img.src = url;
    return { tex, ready };
  };
  const still = $("still");
  const big = innerWidth * Math.min(devicePixelRatio, 2) > 1300;
  const photo = load(big ? "pictures/zenit.webp" : "pictures/zenit-1200.webp", { mips: true });
  const cut = load("pictures/zenit-cut.webp", { mips: true }), traced = load("pictures/zenit-svg.webp", { mips: true });
  photo.ready.then(() => { root.classList.add("drawn"); wake(); });

  const FILES = [
    { was: photo, came: cut, traced, ratio: 1.5 },
    { was: "lens.png", came: "lens-4x.webp", ratio: 1.5, hard: true },
    { was: "page.webp", came: "page-text.webp", ratio: 1.5 },
    { film: "../media/zenit.mp4", poster: "zenit-film.webp", ratio: 16 / 9 },
    { was: "roll.webp", came: "roll-json.webp", ratio: 1.5 },
    { was: "invoice.webp", came: "invoice-bytes.webp", ratio: 1.5 },
  ];
  let film = null, asked = false;
  function loadRest() {
    if (asked) return;
    asked = true;
    for (const file of FILES) {
      if (typeof file.was === "string") { file.was = load("pictures/" + file.was, { mips: !file.hard, hard: file.hard }); file.came = load("pictures/" + file.came, { mips: true }); }
      if (file.film) {
        file.was = file.came = load("pictures/" + file.poster);
        film = Object.assign(document.createElement("video"), { muted: true, loop: true, playsInline: true, preload: "auto", src: "pictures/" + file.film });
      }
    }
    wake();
  }
  (window.requestIdleCallback || setTimeout)(() => photo.ready.then(loadRest));

  // the watermark, as the app lays it: the words, over and over, on a slant
  const mark = glass.texture(gl.REPEAT);
  {
    const c = document.createElement("canvas"); c.width = c.height = 512;
    const x = c.getContext("2d");
    x.translate(256, 256); x.rotate(-0.46); x.font = "600 50px 'Wix Madefor Display', sans-serif"; x.textAlign = "center"; x.textBaseline = "middle"; x.fillStyle = "#fff";
    x.fillText("© Halcyon Studio", 0, 0);
    glass.fill(mark, c, { mips: true });
  }

  // --- the first screen and the roll ---
  const stage = $("top"), pin = $("pin"), ui = $("wheel"), hubName = $("hub-name"), hubText = $("hub-text"), hubPic = $("hub-pic");
  const labels = [...document.querySelectorAll("#labels button")], captions = [...document.querySelectorAll(".file")], tags = [...document.querySelectorAll("#tags > span")];
  const hello = $("hello"), toast = $("toast"), toastText = $("toast-text");
  let V = 1, W = 1, tall = false, home = null, roll = null, travel = 0, lead = 0, offs = [];
  function measure() {
    W = pin.clientWidth; V = pin.clientHeight; tall = W < V * 0.9;
    const a = still.getBoundingClientRect(), b = pin.getBoundingClientRect();
    home = { x: a.left - b.left, y: a.top - b.top, w: a.width, h: a.height };
    home.cx = home.x + home.w * 0.66; home.cy = home.y + home.h * 0.5;
    home.r = tall ? Math.min(W * 0.41, V * 0.23) : Math.min(V * 0.348, W * 0.22, V - home.cy - 54, W - home.cx - 108);
    if (tall) {
      const r = Math.min(W * 0.4, V * 0.205), w = r * 1.88;
      roll = { cx: W / 2, cy: 60 + (V - 60 - 216) * 0.5, r, along: 1, side: w, gap: 62 };
    } else {
      const r = Math.min(V * 0.33, W * 0.23);
      roll = { cx: W / 2, cy: V * 0.4, r, along: 0, side: r * 1.86, gap: Math.max(70, W * 0.06) };
    }
    let at = 0;
    offs = FILES.map((f) => {
      const w = tall ? roll.side : roll.side * f.ratio, h = tall ? roll.side / f.ratio : roll.side, o = { at, w, h, len: tall ? h : w };
      at += o.len + roll.gap;
      return o;
    });
    const last = offs[offs.length - 1];
    lead = offs[0].len * 0.36;
    travel = last.at + last.len * 0.6 - lead;
    for (const tag of tags) tag.hidden = false;
    wake();
  }

  let hot = -1, lift = 0, liftTo = 0, fan = 0, spread = 0, spreadTo = 0, open = 0, openTo = 0, openV = 0, tilt = [0, 0], tiltTo = [0, 0];
  let pull = [0, 0], pullTo = [0, 0], held = null, idle = 0, touched = false, spot = 0, shown = -1, told = "";
  const NAMES = labels.map((b) => ({ en: b.dataset.en, vi: b.dataset.vi, out: b.dataset.out, size: b.dataset.size }));
  const word = (k) => say(NAMES[k].en, NAMES[k].vi);
  function choose(k) { if (k !== hot && k >= 0) { hot = k; lift = Math.min(lift, 0.35); } liftTo = k >= 0 ? 1 : 0; labels.forEach((b, i) => b.classList.toggle("on", i === k)); hub(); wake(); }
  function drop(k) {
    touched = true; choose(k); fan = k; spreadTo = 1;
    toastText.textContent = say(`${word(k)}: ${NAMES[k].out}, ${NAMES[k].size}. Saved next to the original.`, `${word(k)}: ${NAMES[k].out}, ${NAMES[k].size}. Lưu cạnh file gốc.`);
    toast.classList.add("on");
    wake();
  }
  function undo() { spreadTo = 0; toast.classList.remove("on"); wake(); }
  $("undo").addEventListener("click", undo);
  labels.forEach((b, i) => {
    b.addEventListener("click", () => (spreadTo && fan === i ? undo() : drop(i)));
    b.addEventListener("pointerenter", () => { touched = true; if (!spreadTo) choose(i); });
    b.addEventListener("focus", () => { touched = true; if (!spreadTo) choose(i); });
  });
  const inHero = () => spot < 0.12;
  function hub() {
    const r = captions[shown];
    let name, text;
    if (shown < 0 || inHero()) { name = "zenit.jpg"; text = hot >= 0 ? word(hot) : "828 KB"; }
    else { name = ""; text = say(r.dataset.en, r.dataset.vi); }
    const key = name + text;
    if (key === told) return;
    told = key;
    hubName.textContent = name; hubText.textContent = text;
    hubPic.hidden = !name;
    ui.classList.toggle("rolling", !name);
    ui.classList.toggle("bad", !name && shown === 5);
  }
  onLang(() => { told = ""; hub(); wake(); });

  const place = () => { const b = pin.getBoundingClientRect(); return (e) => [e.clientX - b.left, e.clientY - b.top]; };
  const wedgeAt = (x, y) => {
    const dx = x - wheel.x, dy = y - wheel.y, r = Math.hypot(dx, dy) / wheel.r;
    if (r > 1.02) return -2;
    if (r < 0.3) return -1;
    return ((Math.round((Math.atan2(dx, -dy) - wheel.turn) / (Math.PI / 4)) % 8) + 8) % 8;
  };
  const wheel = { x: 0, y: 0, r: 0, turn: 0, n: 8 };
  canvas.addEventListener("pointerdown", (e) => {
    if (here !== story || !inHero() || open < 0.9) return;
    const [x, y] = place()(e), k = wedgeAt(x, y);
    if (k === -2) return;
    held = { x, y, k, moved: false, id: e.pointerId };
    touched = true;
    if (e.pointerType === "mouse") { canvas.setPointerCapture(e.pointerId); e.preventDefault(); }
  });
  canvas.addEventListener("pointermove", (e) => {
    if (here !== story) return;
    const [x, y] = place()(e);
    tiltTo = [clamp((x - wheel.x) / W, -0.5, 0.5), clamp((y - wheel.y) / V, -0.5, 0.5)];
    if (held) {
      if (!held.moved && Math.hypot(x - held.x, y - held.y) > 6) { held.moved = true; undo(); canvas.classList.add("held"); }
      if (held.moved) pullTo = [x - held.x, y - held.y];
    } else if (inHero() && e.pointerType === "mouse") {
      const k = wedgeAt(x, y);
      canvas.classList.toggle("over", k !== -2);
      if (k >= 0 && !spreadTo) { touched = true; choose(k); }
    }
    wake();
  });
  const let_go = (e) => {
    if (!held) return;
    if (!held.moved && e.type === "pointerup" && held.k >= 0) { if (spreadTo && fan === held.k) undo(); else drop(held.k); }
    else if (!held.moved && e.type === "pointerup") undo();
    held = null; pullTo = [0, 0];
    canvas.classList.remove("held");
    wake();
  };
  canvas.addEventListener("pointerup", let_go);
  canvas.addEventListener("pointercancel", let_go);
  addEventListener("keydown", (e) => {
    if (here !== story || !inHero() || e.ctrlKey || e.metaKey || e.altKey || /^(INPUT|TEXTAREA)$/.test(e.target.tagName)) return;
    if (e.key >= "1" && e.key <= "8") drop(Number(e.key) - 1);
    else if (e.key === "Escape") undo();
  });

  // A file comes in under the cursor, Shift goes down, the wheel opens.
  function arrive() {
    const carry = $("carry");
    if (scrollY > innerHeight * 0.3) { openTo = 1; return; }
    carry.classList.add("go");
    setTimeout(() => { openTo = 1; wake(); }, 1150);
    setTimeout(() => carry.classList.remove("go"), 2300);
  }

  const story = {
    host: pin, range: stage,
    frame(now, dt) {
      const top = stage.getBoundingClientRect().top, want = clamp(-top / V, 0, 99);
      spot = Math.abs(want - spot) > 3 ? want : mix(spot, want, 1 - Math.exp(-dt * 14));
      if (Math.abs(want - spot) > 0.0004) wake(); else spot = want;
      // springs
      openV += ((openTo - open) * 120 - openV * 15) * Math.min(dt, 0.03); open += openV * Math.min(dt, 0.03);
      if (Math.abs(openTo - open) + Math.abs(openV) > 0.002) wake(); else open = openTo;
      lift = mix(lift, liftTo, 1 - Math.exp(-dt * 11)); if (Math.abs(lift - liftTo) > 0.004) wake();
      const s0 = spread; spread += clamp(spreadTo - spread, -dt * 2.1, dt * 1.35); if (s0 !== spread) wake();
      for (const i of [0, 1]) { pull[i] = mix(pull[i], pullTo[i], 1 - Math.exp(-dt * (held ? 26 : 9))); if (Math.abs(pull[i] - pullTo[i]) > 0.1) wake(); tilt[i] = mix(tilt[i], tiltTo[i], 1 - Math.exp(-dt * 6)); if (Math.abs(tilt[i] - tiltTo[i]) > 0.002) wake(); }
      if (inHero() && open > 0.95 && !touched && now - idle > 1900) { idle = now; choose((hot + 1) % 8); }

      const raw = clamp((spot - 0.08) / 0.95), t = ease(raw), hero = 1 - clamp(raw / 0.45);
      if (spot > 0.12 && spreadTo) undo();
      // how far the files have moved under the wheel
      const depth = stage.offsetHeight / V - 1, along = clamp((spot - 0.55) / (depth - 0.62)) * travel;
      wheel.x = mix(home.cx + pull[0], roll.cx, t); wheel.y = mix(home.cy + pull[1], roll.cy, t);
      wheel.r = mix(home.r, roll.r, t) * Math.max(open, 0);
      wheel.turn = along / roll.r + t * 0.0 + (tilt[0] * 0.10 - pull[0] * 0.0006) * hero;

      const files = offs.map((o, i) => {
        const f = FILES[i], go = o.at - along - lead + (i ? (1 - t) * (tall ? V : W) : 0);
        const x = tall ? roll.cx - o.w / 2 : roll.cx + go, y = tall ? roll.cy + go : roll.cy - o.h / 2;
        const box = i ? { x, y, w: o.w, h: o.h } : { x: mix(home.x, x, t), y: mix(home.y, y, t), w: mix(home.w, o.w, t), h: mix(home.h, o.h, t) };
        return { ...box, was: f.was?.tex, came: f.came?.tex, traced: f.traced?.tex, soft: i || !tall ? 0 : 0.16 * (1 - t) };
      });
      const mid = (i) => (tall ? files[i].y + files[i].h / 2 - roll.cy : files[i].x + files[i].w / 2 - roll.cx);
      let near = 0;
      for (let i = 1; i < files.length; i++) if (Math.abs(mid(i)) < Math.abs(mid(near))) near = i;
      const showing = raw < 0.6 ? -1 : near;
      if (showing !== shown) { shown = showing; captions.forEach((c, i) => c.classList.toggle("on", i === shown)); told = ""; }
      hub();

      // the film plays while it is on the screen
      if (film) {
        const f = files[3], on = raw > 0.5 && f.x < W && f.x + f.w > 0 && f.y < V && f.y + f.h > 0;
        if (on && film.paused) film.play().catch(() => {});
        if (!on && !film.paused) film.pause();
        if (on && film.readyState > 2) { glass.fill(FILES[3].was.tex, film); wake(); }
      }
      const badness = clamp(1 - Math.abs(mid(5)) / (offs[5].len * 0.62)) * (raw >= 1 ? 1 : 0);

      // words that travel with the pictures
      hello.style.opacity = String(clamp(1 - raw / 0.28)); hello.style.transform = `translateY(${-raw * 120}px)`;
      hello.inert = raw > 0.3; root.classList.toggle("deep", fan === 1 && spread > 0.4 && hero > 0);
      if (tall) pin.style.setProperty("--floor", String(clamp((raw - 0.3) / 0.3)));
      ui.style.transform = `translate(${wheel.x}px, ${wheel.y}px)`;
      ui.style.setProperty("--r", `${wheel.r}px`);
      ui.style.setProperty("--open", String(clamp((open - 0.75) * 4)));
      const lab = clamp(1 - raw / 0.18) * clamp((open - 0.75) * 4);
      labels.forEach((b, i) => {
        const a = (i * Math.PI) / 4 + wheel.turn, far = wheel.r + 12;
        b.style.opacity = String(lab); b.style.visibility = lab > 0.02 ? "visible" : "hidden";
        b.style.transform = `translate(${Math.sin(a) * far}px, ${-Math.cos(a) * far}px) translate(${(Math.sin(a) * 0.5 - 0.5) * 100}%, ${(-Math.cos(a) * 0.5 - 0.5) * 100}%)`;
      });
      tags.forEach((tag, i) => {
        const f = files[i >> 1], after = i % 2;
        if (raw < 0.75 || f.x > W || f.x + f.w < 0) { tag.style.opacity = "0"; return; }
        let x, y, away;
        if (tall) { x = f.x; y = after ? f.y + f.h + 6 : f.y - 28; away = after ? roll.cy - roll.r - (y + 24) : y - roll.cy - roll.r; }
        else { x = after ? f.x : f.x + f.w - tag.offsetWidth; y = f.y - 34; away = after ? roll.cx - roll.r * 0.75 - (f.x + tag.offsetWidth) : x - roll.cx - roll.r * 0.75; }
        tag.style.transform = `translate(${x}px, ${y}px)`;
        tag.style.opacity = String(clamp(away / 40 + 0.4) * clamp((raw - 0.75) * 4));
      });

      glass.draw({ files, ground: GROUND, wheel, mark, axis: tall ? [0, 1] : [1, 0], hero, hot: hero > 0 ? hot : -1, lift: lift * hero * (1 - ease(spread)), fan, spread: spread * (hero > 0 ? 1 : 0), seam: clamp((raw - 0.5) / 0.35), bad: badness });
    },
    measure,
  };

  // --- what fits which file ---
  const dial = $("dial"), KINDS = JSON.parse($("kinds-data").textContent), names = $("dial-labels"), more = $("dial-more"), moreTitle = $("dial-count");
  const kindButtons = [...document.querySelectorAll("#kinds button")];
  const word_ = document.createElement("canvas"), wordTex = glass.texture();
  let wide = [];
  let kind = 0, spin = 0, spinTo = 0, n = 8, dw = 1, dh = 1;
  function spell() {
    const dpr = Math.min(devicePixelRatio, 2);
    word_.width = dw * dpr; word_.height = dh * dpr;
    const x = word_.getContext("2d"), text = KINDS[kind].ext;
    x.clearRect(0, 0, word_.width, word_.height);
    x.fillStyle = "#272524"; x.textAlign = "center"; x.textBaseline = "alphabetic";
    x.font = "600 100px 'Wix Madefor Display', sans-serif";
    const size = Math.min((word_.width * 0.96) / x.measureText(text).width, (word_.height * 0.62) / 100) * 100;
    x.font = `600 ${size}px 'Wix Madefor Display', sans-serif`;
    x.fillText(text, word_.width / 2, word_.height / 2 + size * 0.27);
    glass.fill(wordTex, word_);
  }
  function list() {
    const k = KINDS[kind];
    n = k.wheel.length;
    names.replaceChildren(...k.wheel.map(([en, vi]) => Object.assign(document.createElement("li"), { textContent: say(en, vi) })));
    wide = [...names.children].map((li) => li.offsetWidth);
    more.textContent = k.more.map(([en, vi]) => say(en, vi)).join(", ");
    moreTitle.textContent = say(`And ${k.more.length} more under More`, `Và ${k.more.length} việc nữa trong mục Thêm`);
    kindButtons.forEach((b, i) => b.setAttribute("aria-pressed", String(i === kind)));
  }
  const dialWheel = { x: 0, y: 0, r: 0, turn: 0, n: 8 };
  const kinds = {
    host: dial, range: dial,
    measure() { dw = dial.clientWidth; dh = dial.clientHeight; wide = [...names.children].map((li) => li.offsetWidth); spell(); wake(); },
    frame(now, dt) {
      spin = mix(spin, spinTo, 1 - Math.exp(-dt * 7)); if (Math.abs(spin - spinTo) > 0.001) wake(); else spin = spinTo;
      const r = Math.min(dh * 0.36, dw * 0.3), still_ = clamp(1 - Math.abs(spin - spinTo) * 3);
      Object.assign(dialWheel, { x: dw / 2, y: dh / 2, r, turn: spin, n });
      [...names.children].forEach((li, i) => {
        const a = (i * 2 * Math.PI) / n, far = r + 12, w = wide[i] || 0;
        const x = clamp(dw / 2 + Math.sin(a) * far + (Math.sin(a) * 0.5 - 0.5) * w, 6, dw - w - 6);
        li.style.opacity = String(still_);
        li.style.transform = `translate(${x}px, ${dh / 2 - Math.cos(a) * far}px) translateY(${(-Math.cos(a) * 0.5 - 0.5) * 100}%)`;
      });
      glass.draw({ files: [{ was: wordTex, came: wordTex, x: 0, y: 0, w: dw, h: dh }], ground: GROUND, wheel: { ...dialWheel, core: 0 } });
    },
  };
  kindButtons.forEach((b, i) => b.addEventListener("click", () => {
    if (i === kind) return;
    kind = i; spell(); list();
    const unit = (2 * Math.PI) / n;
    spinTo = Math.round((spin + 2.2) / unit) * unit; spin = Math.max(spin, spinTo - 2.4);
    wake();
  }));
  onLang(list);

  // --- the name, which is the Latin for wheels ---
  const end = $("name"), texA = glass.texture(), texB = glass.texture();
  let ew = 1, eh = 1, at = 0;
  const ending = {
    host: end, range: end,
    measure() {
      ew = end.clientWidth; eh = end.clientHeight;
      const dpr = Math.min(devicePixelRatio, 2);
      for (const [tex, text] of [[texA, "Rotae"], [texB, say("Wheels", "Bánh xe")]]) {
        const c = document.createElement("canvas"); c.width = ew * dpr; c.height = eh * dpr;
        const x = c.getContext("2d");
        x.fillStyle = "#272524"; x.textBaseline = "alphabetic"; x.font = "600 100px 'Wix Madefor Display', sans-serif";
        try { x.letterSpacing = "-5px"; } catch {}
        const size = Math.min((c.width * 0.965 - c.height * 0.4 * 2.3) / x.measureText(text).width, (c.height * 0.8) / 100) * 100;
        x.font = `600 ${size}px 'Wix Madefor Display', sans-serif`;
        try { x.letterSpacing = `${-size * 0.05}px`; } catch {}
        x.fillText(text, c.width * 0.02, c.height / 2 + size * 0.28);
        glass.fill(tex, c);
      }
      wake();
    },
    frame(now, dt) {
      const b = end.getBoundingClientRect(), want = clamp((innerHeight - b.top - eh * 0.25) / (eh * 0.72));
      at = mix(at, want, 1 - Math.exp(-dt * 8)); if (Math.abs(at - want) > 0.0005) wake();
      const r = eh * 0.4, x = mix(-r * 1.2, ew - r * 1.12, at);
      glass.draw({ files: [{ was: texA, came: texB, x: 0, y: 0, w: ew, h: eh }], ground: GROUND, wheel: { x, y: eh * 0.53, r, turn: x / r, n: 8, core: 0.3 }, seam: 1 });
    },
  };
  onLang(() => { if (here === ending) ending.measure(); });

  // --- one canvas, three places ---
  const scenes = [story, kinds, ending];
  let last = performance.now();
  // The canvas leaves a picture of itself behind when it moves on, so nothing blinks out.
  function leave(scene, now) {
    scene.frame(now, 0.06);
    const g = (scene.ghost ||= Object.assign(document.createElement("canvas"), { className: "glass" }));
    g.width = canvas.width; g.height = canvas.height;
    g.getContext("2d").drawImage(canvas, 0, 0);
    if (!g.isConnected) scene.host.prepend(g);
  }
  function rehearse() {
    for (const scene of [kinds, ending]) { here = scene; scene.host.prepend(canvas); fit(); leave(scene, performance.now()); }
    here = null;
  }
  function settle() {
    let best = null, most = 0;
    for (const scene of scenes) {
      const b = scene.range.getBoundingClientRect(), seen = Math.min(b.bottom, innerHeight) - Math.max(b.top, 0);
      if (seen > most) { most = seen; best = scene; }
    }
    if (best !== here) {
      if (here) leave(here, performance.now());
      here = best;
      if (here) { here.host.prepend(canvas); if (here.ghost) here.host.prepend(here.ghost); fit(); }
    }
  }
  function fit() {
    if (!here) return;
    const w = here.host.clientWidth, h = here.host.clientHeight, dpr = Math.min(devicePixelRatio, 2, Math.sqrt(5.2e6 / (w * h)));
    glass.size(w, h, Math.max(dpr * fine, 0.6));
    here.measure();
  }
  // On a slow graphics chip the glass gets coarser instead of the page getting slower.
  let fine = 1, slow = 0, waiting = 0, ready = false;
  new ResizeObserver(() => { cancelAnimationFrame(waiting); waiting = requestAnimationFrame(() => { if (ready) { rehearse(); settle(); } }); }).observe(root);
    addEventListener("scroll", wake, { passive: true });
  function tick(now) {
    const dt = Math.min((now - last) / 1000, 0.06);
    last = now;
    settle();
    if (here && (dirty || (here === story && inHero() && !touched && now - idle > 1900))) {
      dirty = false; here.frame(now, dt);
      slow = mix(slow, dt, 0.06);
      if (slow > 0.027 && fine > 0.5) { fine *= 0.75; slow = 0; fit(); }
    }
    requestAnimationFrame(tick);
  }
  canvas.addEventListener("webglcontextlost", () => { root.classList.remove("live", "drawn"); root.classList.add("flat"); });
  Promise.all([photo.ready, document.fonts.load("600 60px 'Wix Madefor Display'", "Rotae")]).then(() => {
    ready = true; list(); rehearse(); settle(); requestAnimationFrame(tick); arrive();
  });
}
