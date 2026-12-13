import { invoke } from '@tauri-apps/api/core';

// Shared building blocks for the main window and the pages that plug into it.

export const h = (tag, props = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else if (v !== false && v != null) e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) e.append(k);
  return e;
};
export const name = (p) => p.split(/[\\/]/).pop();

/** A round control: key('Show', run), key('Run', run, 'ink'). */
export const key = (text, onclick, cls = '', props = {}) => h('button', { type: 'button', class: `key ${cls}`, onclick, ...props }, text);

/** A page's headline, with what belongs at its right. */
export const head = (title, ...right) => h('header', { class: 'head' }, h('h1', {}, title), ...right);

/** A part of a page: its name and a word about it on the left, its rows on the right. */
export const part = (title, note, ...rows) => h('section', { class: 'part' }, h('div', { class: 'about' }, h('h2', {}, title), note && h('p', { class: 'soft' }, note)), h('div', { class: 'rows' }, ...rows));

/** One row: what it is, and the control that changes it. */
export const row = (what, hint, ...control) => h('div', { class: 'row' }, h('div', { class: 'what' }, what, hint && h('small', {}, hint)), ...control);

/** One choice out of a few: options [[value, text]]. */
export function choice(options, on, pick, label) {
  const box = h('div', { class: 'choice', role: 'group', 'aria-label': label });
  for (const [v, text] of options) {
    box.append(
      key(text, () => {
        [...box.children].forEach((b, i) => b.setAttribute('aria-pressed', String(options[i][0] === v)));
        pick(v);
      }, '', { 'aria-pressed': String(v === on) }),
    );
  }
  return box;
}

/** The line that says what went wrong, empty until it does. */
export function errorLine() {
  const p = h('p', { class: 'wrong', role: 'alert', hidden: true });
  return Object.assign(p, {
    say(e) {
      p.hidden = !e;
      p.textContent = e ? String(e.message || e) : '';
    },
  });
}

/** Running on Linux (WebKitGTK); Windows uses WebView2. */
export const LINUX = /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);

/** State the main window shares with its pages (files is wired up by hub.js). */
export const shared = { files: [], show: () => {} };

// Pages register here.
export const views = [];
export function addView(v) {
  views.push(v);
  views.sort((a, b) => (a.order ?? 50) - (b.order ?? 50));
}

export function toggle(label, hint, checked, onchange) {
  const sw = h('input', { type: 'checkbox', class: 'switch' });
  sw.checked = checked;
  sw.onchange = async () => {
    const v = sw.checked;
    try {
      await onchange(v);
    } catch (e) {
      // the change didn't stick: show the switch as it really is
      sw.checked = !v;
      invoke('ui_log', { msg: `setting failed: ${e}` });
    }
  };
  return h('label', { class: 'row' }, h('div', { class: 'what' }, label, hint && h('small', {}, hint)), sw);
}

export const settings = {
  value: {},
  async load() {
    this.value = await invoke('get_settings');
    return this.value;
  },
  async set(patch) {
    this.value = await invoke('update_settings', { patch });
  },
};

/** The backend shows this for a saved key; sending exactly this back means "unchanged". */
export const MASK = '••••••••';

/** Wires a key field: shows the mask, clears it to type a new key, and never sends the mask itself. */
export function secretField(input, name) {
  let saved = input.value; // what the backend holds, as the window sees it
  // the mask is selected on focus: typing replaces it with a new key, Delete removes the saved one
  input.addEventListener('focus', () => {
    if (input.value === MASK) setTimeout(() => input.select());
  });
  input.addEventListener('change', async () => {
    let v = input.value.trim();
    if (v === MASK) return;
    // typed after the mask instead of over it: only the new part is the key
    if (v.startsWith(MASK)) v = v.slice(MASK.length).trim();
    try {
      await settings.set({ [name]: v });
      saved = v ? MASK : '';
      input.value = saved;
    } catch (e) {
      invoke('ui_log', { msg: `setting failed: ${e}` });
    }
  });
}

/** Other modules add parts to the settings page (features, keys, …). */
export const settingsSections = [];
