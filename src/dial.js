import { makeGlass } from './glass.js';

// The main window's way around: the glass wheel, half outside the left edge, turned like the dial
// on a camera. A picture of the user's own stands behind it, and the glass bends it.

const TAU = Math.PI * 2;
const WEDGES = 14;
const STEP = TAU / WEDGES;
const CORE = 0.3;
const still = matchMedia('(prefers-reduced-motion: reduce)');

export class Dial {
  constructor(nav) {
    Object.assign(this, { nav, pick: 0, turn: null, heat: 0.0, fade: 1, now: null, before: null, pan: 0 });
    this.strip = document.createElement('canvas');
    this.pen = this.strip.getContext('2d');
    this.canvas = document.createElement('canvas');
    nav.prepend(this.strip, this.canvas);
    addEventListener('resize', () => this.fit());
  }

  look({ plain }) {
    if (!this.glass || this.plain !== plain) {
      this.plain = plain;
      const fresh = document.createElement('canvas');
      (this.glass?.canvas || this.canvas).replaceWith(fresh);
      this.glass = makeGlass(fresh, plain);
    }
    this.fit();
  }

  fit() {
    const [W, H] = [innerWidth, innerHeight];
    this.r = Math.round(Math.max(150, Math.min(H * 0.37, W * 0.22, 290)));
    this.h = H;
    this.w = Math.round(this.r * 1.62);
    this.cy = H / 2;
    this.wide = Math.round(this.r * 0.8); // of the picture
    document.documentElement.style.setProperty('--dial', `${this.r}px`);
    document.documentElement.style.setProperty('--dial-wide', `${this.w}px`);
    // only the picture shows; the ground beside it is there for the glass to bend
    this.strip.style.clipPath = `inset(0 ${this.w - this.wide}px 0 0)`;
    this.glass.size(this.w, this.h);
    const k = Math.min(2, devicePixelRatio || 1);
    Object.assign(this.strip, { width: this.w * k, height: this.h * k });
    this.k = k;
    this.fresh = true;
    this.labels();
    this.wake();
  }

  /** Where label i stands, clockwise from the top. */
  angle(i) {
    return TAU / 4 + (i - (this.count - 1) / 2) * STEP;
  }

  labels() {
    const keys = [...this.nav.querySelectorAll('.key')];
    this.count = keys.length;
    keys.forEach((e, i) => {
      const a = this.angle(i);
      e.style.left = `${Math.round(this.r * Math.sin(a))}px`;
      e.style.top = `${Math.round(this.cy - this.r * Math.cos(a))}px`;
    });
    if (this.turn === null && keys.length) this.turn = this.angle(Math.max(0, this.pick));
  }

  /** Turns the lit wedge to label i (-1: no label is the open page). */
  to(i) {
    this.pick = i;
    this.labels();
    this.wake();
  }

  /** A picture to stand behind the glass (an Image), or null. */
  picture(img) {
    if (img === this.now) return;
    Object.assign(this, { before: this.now, now: img, fade: this.now || this.before ? 0 : 1, fresh: true });
    this.wake();
  }

  compose() {
    const { pen, k, w, h, wide } = this;
    const style = getComputedStyle(document.documentElement);
    pen.setTransform(k, 0, 0, k, 0, 0);
    pen.globalAlpha = 1;
    pen.fillStyle = style.getPropertyValue('--ground');
    pen.fillRect(0, 0, w, h);
    pen.save();
    pen.beginPath();
    pen.rect(0, 0, wide, h);
    pen.clip();
    pen.fillStyle = style.getPropertyValue('--ink');
    pen.fillRect(0, 0, wide, h);
    for (const [img, seen] of [[this.before, 1], [this.now, this.fade]]) {
      if (!img || seen <= 0 || (img === this.before && this.fade >= 1)) continue;
      // fills the strip with a little to spare, so it can slide as the dial turns
      const scale = Math.max(wide / img.naturalWidth, (h * 1.16) / img.naturalHeight);
      const [iw, ih] = [img.naturalWidth * scale, img.naturalHeight * scale];
      pen.globalAlpha = seen;
      pen.drawImage(img, (wide - iw) / 2, (h - ih) / 2 + this.pan * h * 0.07, iw, ih);
    }
    pen.restore();
  }

  wake() {
    if (this.running || !this.glass) return;
    this.running = true;
    this.then = 0;
    requestAnimationFrame((t) => this.frame(t));
  }

  frame(now) {
    const dt = still.matches ? 9 : Math.min(0.034, this.then ? (now - this.then) / 1000 : 0.016);
    this.then = now;
    let moving = false;
    const toward = (v, goal, speed, near = 0.001) => {
      const next = goal + (v - goal) * Math.exp(-speed * dt);
      if (Math.abs(next - goal) < near) return goal;
      moving = true;
      return next;
    };
    if (this.pick >= 0) this.turn = toward(this.turn ?? 0, this.angle(this.pick), 11, 0.0004);
    this.heat = toward(this.heat, this.pick >= 0 ? 1 : 0, 10);
    const mid = this.count > 1 ? ((this.turn ?? 0) - TAU / 4) / (STEP * ((this.count - 1) / 2)) : 0;
    const pan = -Math.max(-1, Math.min(1, mid));
    if (this.fade < 1) {
      this.fade = toward(this.fade, 1, 7, 0.01);
      this.fresh = true;
    }
    if (pan !== this.pan || this.fresh) {
      Object.assign(this, { pan, fresh: false });
      this.compose();
      this.glass.behind(this.strip);
    }
    this.glass.draw({ x: 0, y: this.cy, r: this.r, turn: this.turn ?? 0, n: WEDGES, core: CORE, heat: [this.heat] });
    this.running = false;
    if (moving) {
      this.running = true;
      requestAnimationFrame((t) => this.frame(t));
    }
  }
}
