// Rules for the cover boxes of the picture editor. Boxes are [left, top, width, height] as fractions of the picture.
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
export const MIN = 0.005;

/** The group a box belongs to in the overview: faces, text, codes, or an area the person drew. */
export function kindOf(label, face) {
  if (face) return 'face';
  const l = String(label || '').toLowerCase();
  if (!l) return 'hand';
  if (l.includes('qr code')) return 'code';
  return 'text';
}

export const KIND_NAMES = { face: ['face', 'faces'], text: ['text', 'texts'], code: ['code', 'codes'], hand: ['area added by hand', 'areas added by hand'] };

/** "3 faces, 2 texts and 1 area added by hand", or "no areas". */
export function summary(boxes) {
  const n = { face: 0, text: 0, code: 0, hand: 0 };
  for (const b of boxes) n[b.kind] += 1;
  const parts = Object.keys(n)
    .filter((k) => n[k])
    .map((k) => `${n[k]} ${KIND_NAMES[k][n[k] === 1 ? 0 : 1]}`);
  if (!parts.length) return 'no areas';
  return parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`;
}

/** What a screen reader says for a box: what it looks like, where it is, how big, and what the keys do. */
export function describe(label, b) {
  const pct = (v) => Math.round(v * 100);
  return `${label}, ${pct(b[0])} percent from the left, ${pct(b[1])} percent from the top, ${pct(b[2])} by ${pct(b[3])} percent. Arrow keys move it, Alt with arrow keys resizes it, Delete removes it.`;
}

/** Moves a box, or with `resize` changes its size, always staying inside the picture. */
export function nudge(b, key, { shift = false, resize = false } = {}) {
  const s = shift ? 0.02 : 0.005;
  const d = { ArrowLeft: [-s, 0], ArrowRight: [s, 0], ArrowUp: [0, -s], ArrowDown: [0, s] }[key];
  if (!d) return b;
  if (resize) return [b[0], b[1], clamp(b[2] + d[0], MIN, 1 - b[0]), clamp(b[3] + d[1], MIN, 1 - b[1])];
  return [clamp(b[0] + d[0], 0, 1 - b[2]), clamp(b[1] + d[1], 0, 1 - b[3]), b[2], b[3]];
}

/** A box for the "Add an area" button: in the middle, large enough to see. */
export function centred() {
  return [0.35, 0.4, 0.3, 0.2];
}

/** The text under the picture after the boxes were found: what was found, and that more may be there. */
export function foundNote(boxes, looked) {
  const base = boxes.length ? `Found ${summary(boxes)}.` : 'Found no areas to cover.';
  return `${base} ${looked ? 'Rotae can miss things and box things that are not private: ' : ''}look through the whole picture yourself and add an area for anything else.`;
}
