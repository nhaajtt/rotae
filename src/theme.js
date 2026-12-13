import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { setLanguage } from './i18n.js';

const dark = matchMedia('(prefers-color-scheme: dark)');
let current = { theme: 'system', lang: 'en' };
const told = new Set();

/** Windows with a title bar of their own pass true: the bar takes the colour of the page. */
let barred = false;

function apply() {
  const isDark = current.theme === 'dark' || (current.theme !== 'light' && dark.matches);
  document.documentElement.classList.toggle('dark', isDark);
  document.documentElement.classList.toggle('plain', !!current.reduce_transparency);
  setLanguage(current.lang || 'en');
  if (barred) invoke('title_bar', { dark: isDark }).catch(() => {});
  told.forEach((f) => f({ dark: isDark, plain: !!current.reduce_transparency }));
}

/** Runs now and whenever the look changes: f({ dark, plain }). */
export function onLook(f) {
  told.add(f);
  f({ dark: document.documentElement.classList.contains('dark'), plain: !!current.reduce_transparency });
}

/** Applies light or dark and the language from the settings, and keeps them in step. */
export async function initTheme({ bar = false } = {}) {
  barred = bar;
  apply();
  dark.addEventListener('change', apply);
  listen('settings', (e) => {
    current = e.payload;
    apply();
  });
  try {
    current = await invoke('get_settings');
  } catch {
    // no backend answer: the defaults stay
  }
  apply();
}
