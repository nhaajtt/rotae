import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ctx, defaultOf, loadContext, menuFor, noteUse } from './menu.js';
import { pic } from './pics.js';
import { runTarget } from './run.js';
import { initTheme, onLook } from './theme.js';
import { Wheel } from './wheel.js';

initTheme();

// The wheel around the dragged file. Explorer keeps the drag to itself, so the app reads the
// files and follows the pointer, and tells this page where it is.
const wheel = new Wheel(document.getElementById('wheel'));
onLook(({ plain }) => wheel.plain(plain));
addEventListener('resize', () => wheel.fit());
loadContext(invoke);

let paths = [];
let warnings = []; // files pretending to be another type
let waiting = false; // Linux Shift-drag: up before the drag has brought its files
let menu = null;
let locked = false; // a number key picked the wedge; ignore the pointer until release

const name = (p) => p.split(/[\\/]/).pop();
const line = (tag, text, plain) => Object.assign(document.createElement(tag), { textContent: text, translate: !plain });

/** What a drop at the current point does. */
function target(hot = wheel.hot) {
  if (!menu || !hot) return null;
  if (hot.ring === 0) return menu.center;
  const item = menu.items[hot.i];
  if (hot.ring === 2) return item.sub[hot.j];
  return item.more ? item : defaultOf(item);
}

// --- the middle: the file itself, and what letting go does to it

let file = null; // its picture

function tells(hot) {
  if (!menu) return waiting ? 'Drop here' : 'Not supported';
  if (warnings.length) return 'Fake file type';
  return (target(hot) || menu.center).label;
}

/** Actions that only turn or shrink a picture show it on the picture in the middle. */
function act(hot) {
  const a = target(hot)?.action;
  let move = '';
  if (a?.op === 'rotate') move = `rotate(${a.deg}deg) scale(${a.deg % 180 ? 0.72 : 1})`;
  if (a?.op === 'flip') move = a.horizontal === false || a.dir === 'v' ? 'scaleY(-1)' : 'scaleX(-1)';
  if (a?.op === 'resize') move = `scale(${Math.max(0.35, (a.value || 50) / 100)})`;
  if (file) file.style.transform = move;
}

const says = line('span', '');
wheel.onpick = (hot) => {
  says.textContent = tells(hot);
  act(hot);
};

function middle() {
  file = paths.length ? pic(paths[0], 160) : null;
  const title = paths.length > 1 ? line('b', `${paths.length} files`) : line('b', paths.length ? name(paths[0]) : '', true);
  says.textContent = tells(null);
  wheel.middle.replaceChildren(...[file, title, says].filter(Boolean));
}

// --- opening

// apps installed (or add-ons downloaded) since start show up on the wheel without a restart
let contextAt = Date.now();
let shown = 0;
let opening = 0; // which opening of the wheel the page is showing (the second message of one opening is the files)
let screenPic = null; // the screen behind, taken when the opening began

listen('overlay:show', async ({ payload }) => {
  const same = payload.sid && payload.sid === opening; // the files of a wheel that is already waiting
  opening = payload.sid || 0;
  const my = ++shown;
  document.body.classList.remove('parked');
  document.body.classList.toggle('quiet', !!payload.quiet);
  if (Date.now() - contextAt > 60000) {
    contextAt = Date.now();
    setTimeout(() => loadContext(invoke), 1500);
  }
  pending = null; // a move queued for the last wheel must not stall this one
  paths = payload.paths || [];
  waiting = !!payload.waiting;
  locked = false;
  warnings = payload.warnings || [];
  document.body.classList.toggle('warn', warnings.length > 0);
  menu = paths.length ? menuFor(paths, ctx.apps) : null;
  wheel.show(false);
  wheel.reset();
  wheel.warned = warnings.length > 0;
  wheel.set(menu ? menu.items : []);
  middle();
  if (!same) screenPic = null;
  wheel.behind(same ? screenPic : null);
  // Windows Shift-drag: nothing is drawn until the drag has told what it carries
  if (payload.quiet) {
    if (payload.backdrop) pictureBehind(payload.backdrop, my, payload.sid);
    return;
  }
  wheel.show();
  if (!payload.backdrop) return;
  pictureBehind(payload.backdrop, my, 0);
});

/** The glass bends the screen as it was a moment before the wheel came up. */
async function pictureBehind(url, my, sid) {
  const screen = new Image();
  screen.src = url;
  try {
    await screen.decode();
  } catch {
    return;
  }
  if (sid && sid !== opening) return; // a newer opening has begun
  if (sid) screenPic = screen;
  if (sid || my === shown) wheel.behind(screen);
}

async function drop() {
  const { hot } = wheel;
  const t = target();
  const files = paths;
  invoke('ui_log', { msg: `drop: wedge ${JSON.stringify(hot)}, action ${t ? t.label : 'none'}` });
  // an action picked from around More counts for that action, so it can earn a wedge
  if (t && hot?.ring > 0) noteUse(menu.kind, t.from || menu.items[hot.i].id);
  // close first: opening a window can take a moment, and a new Shift-drag in that time
  // must not have its fresh wheel closed by this one
  close();
  try {
    if (t?.more) await invoke('open_hub', { paths: files, view: 'more', item: null });
    else if (t?.ask) await invoke('open_hub', { paths: files, view: 'ask', item: t });
    else await runTarget(t, files);
  } catch (e) {
    invoke('ui_log', { msg: `drop failed: ${e}` });
  }
}

function close() {
  wheel.show(false);
  menu = null;
  invoke('overlay_hide');
}

// Linux: back to the drop strip at the screen edge
listen('overlay:parked', () => document.body.classList.add('parked'));

listen('overlay:key', ({ payload: n }) => {
  if (!menu) return;
  if (n === 0) return close();
  if (n <= menu.items.length) {
    wheel.pick({ ring: 1, i: n - 1 });
    locked = true;
  }
});

// Pentest user mode switched on or off, or tools installed: rebuild what the wheel offers
listen('settings', () => loadContext(invoke));

function hover([x, y]) {
  if (locked) return;
  const k = window.devicePixelRatio || 1;
  if (menu) wheel.hover(x / k, y / k);
}

// mice report up to 1000 moves a second; handle only the latest one per frame
let pending = null;
listen('overlay:move', ({ payload }) => {
  if (!pending)
    requestAnimationFrame(() => {
      const p = pending;
      pending = null; // cleared first: a throw in hover must not leave moves blocked
      if (p) hover(p);
    });
  pending = payload;
});

listen('overlay:drop', ({ payload }) => {
  pending = null;
  hover(payload);
  drop();
});

addEventListener('keydown', (e) => e.key === 'Escape' && close());
