import { h, shared } from './ui.js';

// A piece of the user's own desktop on a page: the picture they have there, for the wheel's glass
// to bend. Without one it is plain grey.

const BARE = '#4b4845';

/** Fills a canvas with a picture, the way a desktop shows it. */
export function cover(canvas, img, w, tall, k) {
  Object.assign(canvas, { width: Math.round(w * k), height: Math.round(tall * k) });
  const pen = canvas.getContext('2d');
  pen.scale(k, k);
  pen.fillStyle = BARE;
  pen.fillRect(0, 0, w, tall);
  if (!img) return;
  const scale = Math.max(w / img.naturalWidth, tall / img.naturalHeight);
  const [iw, ih] = [img.naturalWidth * scale, img.naturalHeight * scale];
  pen.drawImage(img, (w - iw) / 2, (tall - ih) / 2, iw, ih);
}

/** onready runs whenever the desktop has been drawn (again). */
export function makeDesk(onready) {
  const back = h('canvas', {});
  const el = h('div', { class: 'desk' }, back);
  const draw = async () => {
    const img = await shared.desktop();
    const { clientWidth: w, clientHeight: tall } = el;
    if (!w) return;
    cover(back, img, w, tall, Math.min(2, devicePixelRatio || 1));
    onready?.(img);
  };
  new ResizeObserver(draw).observe(el);
  return {
    el,
    /** The part of the desktop behind a box, as a canvas of its own. */
    behind(x, y, w, tall) {
      const k = back.width / el.clientWidth;
      const c = h('canvas', { width: Math.round(w * k), height: Math.round(tall * k) });
      const pen = c.getContext('2d');
      pen.fillStyle = BARE;
      pen.fillRect(0, 0, c.width, c.height);
      pen.drawImage(back, -x * k, -y * k);
      return c;
    },
  };
}
