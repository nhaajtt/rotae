import { invoke } from '@tauri-apps/api/core';
import { extOf } from './menu.js';

// Pictures of the user's own files, asked for once and kept while the window lives.

const kept = new Map();

/** { src, icon } of a file at about this size, or null. */
export function thumb(path, size = 160) {
  const key = `${size}|${path}`;
  if (!kept.has(key)) {
    if (kept.size > 400) kept.delete(kept.keys().next().value);
    kept.set(key, invoke('thumb', { path, size }).catch(() => null));
  }
  return kept.get(key);
}

/** A renamed or rewritten file gets a new picture. */
export const forgetThumbs = () => kept.clear();

/** An element that shows the file's type in letters until its picture is there. */
export function pic(path, size = 160, cls = '') {
  const e = document.createElement('span');
  e.className = `pic ${cls}`;
  e.translate = false;
  e.textContent = (extOf(path) || '').toUpperCase().slice(0, 5);
  thumb(path, size).then((t) => {
    if (!t) return;
    const img = new Image();
    img.alt = '';
    img.draggable = false;
    img.onload = () => {
      e.classList.toggle('icon', t.icon);
      e.replaceChildren(img);
    };
    img.src = t.src;
  });
  return e;
}
