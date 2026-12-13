import { makeGlass } from './glass.js';

// The wheel as a thing on the page: its glass, its labels, and what lies under the pointer.
// Used by the wheel around a dragged file, by the practice wheel and by the Wheel page.
// Angles start at the top and run clockwise; wedge 0 is at the top.

const TAU = Math.PI * 2;
const still = matchMedia('(prefers-reduced-motion: reduce)');
const place = (r, a) => [r * Math.sin(a), -r * Math.cos(a)];

export class Wheel {
  /** host: an element filled by the wheel. radius in CSS pixels; core as a share of it. */
  constructor(host, { radius = 150, core = 0.36, plain = false, numbers = true } = {}) {
    Object.assign(this, { host, radius, core, numbers, items: [], hot: null, parent: -1, shown: false });
    this.canvas = document.createElement('canvas');
    this.labels = document.createElement('div');
    this.middle = document.createElement('div');
    this.labels.className = 'labels';
    this.middle.className = 'middle';
    host.classList.add('wheel');
    host.append(this.canvas, this.labels, this.middle);
    this.plain(plain);
    this.reset();
  }

  plain(on) {
    if (this.glass && this.isPlain === on) return;
    this.isPlain = on;
    const fresh = document.createElement('canvas');
    (this.glass?.canvas || this.canvas).replaceWith(fresh);
    this.glass = makeGlass(fresh, on);
    this.fit();
  }

  fit() {
    const { clientWidth: w, clientHeight: h } = this.host;
    Object.assign(this, { w, h, cx: w / 2, cy: h / 2 });
    this.glass.size(w, h);
    this.wake();
  }

  behind(picture, ground) {
    this.glass.behind(picture, ground);
    this.wake();
  }

  reset() {
    Object.assign(this, { open: 0, pop: 0, spring: 0, turn: 0, heat: [], grow: 0, warm: [], hot: null, parent: -1, ring: null, bad: 0 });
  }

  /** items: [{ label, sub?: [{ label }] }] */
  set(items) {
    this.items = items;
    this.hot = null;
    this.parent = -1;
    this.ring = null;
    this.heat = items.map(() => 0);
    this.labels.replaceChildren(...items.map((it, i) => this.label(it, this.numbers ? i + 1 : null)));
    this.wake();
  }

  label(it, n) {
    const e = document.createElement('span');
    e.className = 'tagged';
    if (n) e.append(Object.assign(document.createElement('i'), { textContent: n }));
    e.append(it.label);
    return e;
  }

  show(on = true) {
    this.shown = on;
    if (on) this.host.classList.add('open');
    else this.host.classList.remove('open');
    this.wake();
  }

  get step() {
    return TAU / Math.max(1, this.items.length);
  }

  /** The outer ring: where its options lie around wedge i. */
  arc(i) {
    const n = this.items[i].sub.length;
    const each = Math.min(0.6, 5.6 / n);
    return { mid: i * this.step, half: (each * n) / 2, each, n };
  }

  openRing(i) {
    if (this.parent === i) return;
    this.parent = i;
    this.labels.querySelectorAll('.outer').forEach((e) => e.remove());
    const sub = this.items[i]?.sub;
    this.ring = sub ? this.arc(i) : null;
    this.warm = sub ? sub.map(() => 0) : [];
    this.grow = 0;
    this.since = null;
    if (sub)
      for (const s of sub) {
        const e = this.label(s);
        e.classList.add('outer');
        this.labels.append(e);
      }
    this.wake();
  }

  /** What is at a point of the host: { ring: 0 } the middle, { ring: 1, i }, { ring: 2, i, j }, or null. */
  at(x, y) {
    const dx = x - this.cx;
    const dy = y - this.cy;
    const r = Math.hypot(dx, dy) / this.radius;
    if (r <= this.core + 0.02) return { ring: 0 };
    if (!this.items.length) return null;
    const a = (Math.atan2(dx, -dy) + TAU) % TAU;
    const wedge = { ring: 1, i: Math.floor(((a + this.step / 2) % TAU) / this.step) };
    if (r <= 1.02) return wedge;
    if (this.ring && r <= 1.68) {
      const from = (((a - this.ring.mid + this.ring.half) % TAU) + TAU) % TAU;
      const j = Math.floor(from / this.ring.each);
      if (j < this.ring.n) return { ring: 2, i: this.parent, j };
    }
    // the labels stand half outside the rim
    return r <= 1.24 ? wedge : null;
  }

  /** The pointer moved to a point of the host. Returns what it is on now. */
  hover(x, y) {
    let h = this.at(x, y);
    // an outer ring that opens right under the pointer waits until the pointer moves
    if (h?.ring === 2 && this.since && Math.hypot(x - this.since[0], y - this.since[1]) < 10) h = { ring: 1, i: this.parent };
    this.pick(h, [x, y]);
    return this.hot;
  }

  pick(h, from = null) {
    if (JSON.stringify(h) === JSON.stringify(this.hot)) return;
    this.hot = h;
    if (h?.ring === 1) {
      const opened = this.parent !== h.i;
      this.openRing(this.items[h.i]?.sub ? h.i : -1);
      if (opened) this.since = from;
    }
    if (h?.ring === 0) this.openRing(-1);
    [...this.labels.children].forEach((e) => e.classList.remove('hot'));
    const [own, outer] = [this.labels.querySelectorAll('.tagged:not(.outer)'), this.labels.querySelectorAll('.outer')];
    if (h?.ring) own[h.i]?.classList.add('hot');
    if (h?.ring === 2) outer[h.j]?.classList.add('hot');
    this.middle.classList.toggle('hot', h?.ring === 0);
    this.onpick?.(h);
    this.wake();
  }

  wake() {
    if (this.running || !this.glass) return;
    this.running = true;
    this.then = 0;
    requestAnimationFrame((t) => this.frame(t));
  }

  frame(now) {
    const dt = still.matches ? 1 : Math.min(0.034, this.then ? (now - this.then) / 1000 : 0.016);
    this.then = now;
    let moving = false;
    // closer to the goal by a share of the way that does not depend on the frame rate
    const toward = (v, goal, speed) => {
      if (still.matches) return goal;
      const next = goal + (v - goal) * Math.exp(-speed * dt);
      if (Math.abs(next - goal) < 0.002) return goal;
      moving = true;
      return next;
    };
    if (this.shown && this.open < 1) {
      // opens with a little spring
      if (still.matches) this.open = 1;
      else {
        this.spring += ((1 - this.open) * 620 - this.spring * 34) * dt;
        this.open += this.spring * dt;
        moving = true;
        if (Math.abs(1 - this.open) < 0.002 && Math.abs(this.spring) < 0.05) this.open = 1;
      }
    } else if (this.shown && this.open > 1) {
      this.spring += ((1 - this.open) * 620 - this.spring * 34) * dt;
      this.open += this.spring * dt;
      if (Math.abs(1 - this.open) < 0.002) this.open = 1;
      else moving = true;
    } else if (!this.shown) this.open = this.spring = 0;
    this.pop = this.shown ? toward(this.pop, 1, 15) : 0;
    this.grow = toward(this.grow, this.ring ? 1 : 0, 17);
    this.bad = toward(this.bad, this.warned ? 1 : 0, 14);
    const { hot } = this;
    this.heat = this.heat.map((v, i) => toward(v, hot?.ring && hot.i === i ? (hot.ring === 1 ? 1 : 0.6) : 0, 20));
    this.warm = this.warm.map((v, j) => toward(v, hot?.ring === 2 && hot.j === j ? 1 : 0, 22));
    this.paint();
    this.running = false;
    if (moving) {
      this.running = true;
      requestAnimationFrame((t) => this.frame(t));
    }
  }

  paint() {
    const R = this.radius * this.open;
    const turn = (1 - this.open) * -0.5;
    const from = R * 1.06;
    const ring = this.ring ? { mid: this.ring.mid, half: this.ring.half, from, to: from + this.radius * 0.58 * this.grow, n: this.ring.n } : undefined;
    this.glass.draw({ x: this.cx, y: this.cy, r: R, turn, n: this.items.length || 1, core: this.core, heat: this.heat, warm: this.warm, bad: this.bad, ring });
    let i = 0;
    let j = 0;
    for (const e of this.labels.children) {
      let r;
      let a;
      let seen = this.pop;
      if (e.classList.contains('outer')) {
        a = this.ring.mid - this.ring.half + (j++ + 0.5) * this.ring.each;
        r = this.radius * (1.06 + 0.29 * this.grow);
        seen *= this.grow;
      } else {
        a = i++ * this.step;
        // labels under the outer ring step inside
        const away = this.ring ? Math.abs(((a - this.ring.mid + Math.PI * 3) % TAU) - Math.PI) : 9;
        const inside = this.ring && away < this.ring.half + 0.3 ? this.grow : 0;
        r = this.radius * (1 - 0.27 * inside) * (0.8 + 0.2 * this.pop);
      }
      const [x, y] = place(r, a + (1 - this.open) * -0.2);
      e.style.transform = `translate(${(this.cx + x).toFixed(1)}px, ${(this.cy + y).toFixed(1)}px) translate(-50%, -50%) scale(${(0.7 + 0.3 * seen).toFixed(3)})`;
      e.style.opacity = seen.toFixed(3);
    }
    this.middle.style.transform = `translate(${this.cx}px, ${this.cy}px) translate(-50%, -50%) scale(${this.open.toFixed(3)})`;
    this.middle.style.opacity = this.pop.toFixed(3);
  }
}
