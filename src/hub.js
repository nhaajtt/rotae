import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Dial } from './dial.js';
import { extOf, flatActions, loadContext, menuFor, noteUse } from './menu.js';
import { pic, thumb } from './pics.js';
import { runTarget } from './run.js';
import { initTheme, onLook } from './theme.js';
import { addView, choice, errorLine, h, head, key, LINUX, name, part, row, settings, settingsSections, shared, toggle, views } from './ui.js';
import './features.js';
import './recipes.js';
import './share-ui.js';
import './welcome.js';
import './activity.js';
import './pentest.js';
import './wheel-page.js';

initTheme({ bar: true });

const $main = document.getElementById('main');
const $nav = document.getElementById('nav');

let apps = [];
let files = []; // files the actions page works on
Object.defineProperty(shared, 'files', {
  get: () => files,
  set: (v) => {
    files = v;
    backdrop();
  },
});
Object.defineProperty(shared, 'apps', { get: () => apps });
const state = { view: 'actions' };

// --- the dial and the picture behind it ------------------------------------------------------

const dial = new Dial($nav);
onLook((look) => dial.look(look));

const load = (src) =>
  new Promise((done) => {
    const img = new Image();
    img.onload = () => done(img);
    img.onerror = () => done(null);
    img.src = src;
  });

let desktop; // the user's desktop picture, asked for once
shared.desktop = () => (desktop ??= invoke('desktop_picture').then((src) => (src ? load(src) : null), () => null));

/** The file being worked on stands behind the dial; without one, the desktop picture does. */
let wanted = 0;
async function backdrop() {
  const my = ++wanted;
  const t = files[0] ? await thumb(files[0], 1200) : null;
  const img = (t && !t.icon && (await load(t.src))) || (await shared.desktop());
  if (my === wanted) dial.picture(img);
}

function nav() {
  const pages = views.filter((v) => !v.hidden);
  $nav.querySelectorAll('.key').forEach((b) => b.remove());
  for (const v of pages) {
    const badge = v.badge?.();
    const b = key(v.label, () => show(v.id), '', { 'aria-current': v.id === state.view ? 'page' : null });
    if (badge) b.append(h('i', { class: 'badge' }, String(badge)));
    $nav.append(b);
  }
  dial.to(pages.findIndex((v) => v.id === state.view));
}

// the wheel of a mouse turns the dial
let turned = 0;
$nav.addEventListener('wheel', (e) => {
  if (Date.now() - turned < 160 || Math.abs(e.deltaY) < 8) return;
  turned = Date.now();
  const pages = views.filter((v) => !v.hidden);
  const next = pages.findIndex((v) => v.id === state.view) + Math.sign(e.deltaY);
  if (pages[next]) show(pages[next].id);
});

shared.show = (id) => show(id);
shared.nav = () => nav();
shared.view = () => state.view;

let showing = 0;

export function show(id) {
  const arriving = id !== state.view || !$main.childElementCount;
  state.view = id;
  nav();
  $main.replaceChildren();
  $main.className = `page-${id}`;
  if (arriving) {
    $main.scrollTop = 0;
    $main.classList.add('arriving');
  }
  // pages render after awaiting things; once another page is open, a late one must not add to it
  const my = ++showing;
  const root = { append: (...nodes) => my === showing && $main.append(...nodes.filter(Boolean)) };
  Promise.resolve(views.find((v) => v.id === id)?.render(root)).catch((e) => my === showing && complain(e));
}

function complain(e) {
  const p = errorLine();
  p.say(e);
  $main.prepend(p);
  setTimeout(() => p.remove(), 6000);
}

// --- Actions: everything that can be done with the files ("More" on the wheel) ----------------

/** The files being worked on: their pictures, their name, and what page this is about them. */
shared.subject = (title) => {
  const first = h('span', { translate: 'no' }, name(files[0]));
  const more = files.length > 1 && h('span', {}, `and ${files.length - 1} more`);
  return h(
    'header',
    { class: 'subject' },
    h('div', { class: 'pile', 'aria-hidden': 'true' }, files.slice(0, 3).map((p) => pic(p, 320))),
    title
      ? h('div', {}, h('h1', {}, title), h('p', { class: 'soft', title: files.join('\n') }, first, more && ' ', more))
      : h('div', {}, h('h1', { title: files.join('\n') }, first), h('p', { class: 'soft' }, more || h('span', { translate: 'no' }, extOf(files[0]).toUpperCase()))),
  );
};

function match(item, q) {
  const hay = `${item.name} ${item.title || ''} ${item.keywords || ''}`.toLowerCase();
  return q
    .toLowerCase()
    .split(/\s+/)
    .every((w) => hay.includes(w));
}

/** [[heading, [actions]]]: the middle of the wheel, what comes in several kinds, then the rest. */
function groupsFor(paths) {
  const m = menuFor(paths, apps);
  const groups = [['Quickest', [{ ...m.center, name: m.center.label, parent: 'center' }]]];
  const own = [];
  const single = [];
  const open = [];
  for (const it of flatActions(m.all)) {
    const whole = m.all.find((x) => x.id === it.parent);
    if (whole?.sub) {
      if (groups.at(-1)[2] !== whole.id) groups.push([whole.label, [], whole.id]);
      groups.at(-1)[1].push(it);
    } else if (/^(recipe|cmd)-/.test(it.id)) own.push(it);
    else if (it.app) open.push(it);
    else single.push(it);
  }
  if (own.length) groups.splice(1, 0, ['Yours', own]);
  groups.push(['One step', single], ['Open with', open]);
  return { kind: m.kind, groups: groups.filter(([, list]) => list.length) };
}

async function run(it, kind) {
  if (!it) return;
  if (it.ask) {
    asking = it;
    return show('ask');
  }
  if (it.parent && it.parent !== 'center') noteUse(kind, it.parent);
  try {
    await runTarget(it, files);
  } catch (e) {
    complain(e);
    return;
  }
  // editors and the phone/upload pages open in their own place: keep this window for them
  if (!it.editor && !it.share) getCurrentWindow().hide();
}

/** Nothing here yet: a place to drop files, and the last results to go on with. */
async function empty(root) {
  root.append(
    head('Drop a file.'),
    h(
      'div',
      { class: 'drop', id: 'dropzone' },
      h('p', {}, LINUX ? 'Everything Rotae can do with it shows up here.' : 'Everything Rotae can do with it shows up here. Anywhere else, drag a file and hold Shift.'),
      key('Paste', paste, 'ink', { title: 'Files or a picture you copied (Ctrl+V)' }),
    ),
  );
  const last = (await invoke('get_history').catch(() => [])).flatMap((r) => r.outputs || []);
  const recent = [...new Set(last)].slice(0, 8);
  if (!recent.length) return;
  root.append(
    h(
      'section',
      { class: 'recent' },
      h('h2', {}, 'Go on with'),
      h(
        'div',
        { class: 'sheet' },
        recent.map((p) => h('button', { type: 'button', title: p, onclick: () => ((shared.files = [p]), show('actions')) }, pic(p, 320), h('span', { translate: 'no' }, name(p)))),
      ),
    ),
  );
}

addView({
  id: 'actions',
  label: 'Actions',
  order: 0,
  render(root) {
    if (!files.length) return empty(root);
    const { kind, groups } = groupsFor(files);
    const count = groups.reduce((n, [, list]) => n + list.length, 0);
    const q = h('input', { type: 'search', class: 'search', placeholder: `Search ${count} actions…`, 'aria-label': 'Search actions', 'aria-controls': 'actions-list' });
    const list = h('div', { class: 'list', id: 'actions-list', role: 'listbox', 'aria-label': 'Actions' });
    const none = h('p', { class: 'soft', role: 'status', hidden: true }, 'Nothing matches.');
    let shown = []; // [{ it, e }] in reading order
    let sel = 0;
    const select = (i, scroll = true) => {
      sel = Math.max(0, Math.min(i, shown.length - 1));
      shown.forEach(({ e }, j) => e.setAttribute('aria-selected', String(j === sel)));
      if (shown.length) q.setAttribute('aria-activedescendant', `action-${sel}`);
      else q.removeAttribute('aria-activedescendant');
      if (scroll) shown[sel]?.e.scrollIntoView({ block: 'nearest' });
    };
    const option = (it) => {
      const i = shown.length;
      const e = h('div', { class: 'key', id: `action-${i}`, role: 'option', onclick: () => run(it, kind), onmousemove: () => i !== sel && select(i, false) }, it.label);
      shown.push({ it, e });
      return e;
    };
    const paint = () => {
      const words = q.value.trim();
      shown = [];
      list.replaceChildren(
        ...groups.flatMap(([title, items]) => {
          const fits = items.filter((it) => match(it, words));
          return fits.length ? h('div', { class: 'group', role: 'group', 'aria-label': title }, h('b', {}, title), h('div', { class: 'keys' }, fits.map(option))) : [];
        }),
      );
      none.hidden = shown.length > 0;
      select(words ? 0 : sel, false);
    };
    /** Moves to the nearest action in the line above or below. */
    const line = (dir) => {
      const from = shown[sel]?.e.getBoundingClientRect();
      let best = null;
      shown.forEach(({ e }, i) => {
        const b = e.getBoundingClientRect();
        const dy = (b.top - from.top) * dir;
        const far = dy * 4 + Math.abs(b.left - from.left);
        if (dy > 8 && (!best || far < best.far)) best = { far, i };
      });
      if (best) select(best.i);
    };
    q.addEventListener('input', paint);
    q.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') line(1);
      else if (e.key === 'ArrowUp') line(-1);
      else if (e.key === 'ArrowRight' && q.selectionStart === q.value.length) select(sel + 1);
      else if (e.key === 'ArrowLeft' && (sel > 0 || !q.value)) select(sel - 1);
      else if (e.key === 'Enter') return run(shown[sel]?.it, kind);
      else return;
      e.preventDefault();
    });
    const top = shared.subject();
    top.append(key('Put down', () => ((shared.files = []), show('actions')), '', { title: 'Choose other files' }));
    root.append(top, q, list, none);
    paint();
    setTimeout(() => q.focus({ preventScroll: true }), 30);
  },
});

// --- Ask: actions that need a password or a confirmation first --------------------------------

let asking = null;

addView({
  id: 'ask',
  label: 'Confirm',
  order: 1,
  hidden: true,
  render(root) {
    const it = asking;
    if (!it) return show('actions');
    const form = h('form', { class: 'ask' }, it.danger && h('p', { class: 'danger' }, it.danger));
    const inputs = [];
    const field = (label, f, more) => {
      const inp = h('input', { type: f.type || 'text', required: true, autocomplete: 'off', step: f.number ? 'any' : null, min: f.number ? '0' : null });
      inputs.push([{ ...f, ...more }, inp]);
      form.append(h('label', { class: 'row' }, h('div', { class: 'what' }, label), inp));
    };
    for (const f of it.ask) {
      field(f.label, f);
      if (f.confirm) field(`${f.label} again`, f, { again: f.key });
    }
    const err = errorLine();
    const submit = h('button', { type: 'submit', class: 'key ink' }, it.danger ? 'Yes, do it' : 'Run');
    form.append(err, h('div', { class: 'keys' }, submit, key('Cancel', () => show('actions'))));
    form.onsubmit = async (e) => {
      e.preventDefault();
      // double Enter or click must not queue the job twice
      if (submit.disabled) return;
      const values = {};
      for (const [f, inp] of inputs) {
        if (f.again) {
          if (inp.value !== values[f.again]) return err.say('The two entries are different.');
        } else values[f.key] = f.number ? Number(inp.value) : inp.value;
      }
      err.say('');
      submit.disabled = true;
      try {
        // a pentest tool's authorization question was answered: the backend checks this too
        const confirmed = it.danger && it.action?.op === 'pentest' ? { confirmed: true } : {};
        await runTarget({ ...it, ask: undefined, action: { ...it.action, ...values, ...confirmed } }, files);
        asking = null;
        getCurrentWindow().hide();
      } catch (x) {
        err.say(x);
        submit.disabled = false;
      }
    };
    root.append(shared.subject(it.name || it.label), form);
    setTimeout(() => (inputs[0]?.[1] || submit).focus(), 30);
  },
});

// --- Settings ------------------------------------------------------------------------------

addView({
  id: 'settings',
  label: 'Settings',
  order: 90,
  async render(root) {
    const s = await settings.load();
    const auto = await invoke('get_autostart');
    const save = (patch) => settings.set(patch).catch(complain);
    root.append(
      head('Settings'),
      part(
        'The wheel',
        'Everything runs on this computer. What needs the internet stays off until you turn it on.',
        LINUX
          ? toggle('Drag menu', 'Drag a file to the glowing strip at the screen edge (on X11 also: hold Shift while dragging).', s.enabled, (v) => settings.set({ enabled: v }))
          : toggle('Shift + drag menu', 'Start dragging a file, then hold Shift.', s.enabled, (v) => settings.set({ enabled: v })),
        // Linux can't tell which program a drag comes from
        !LINUX && toggle('Only from File Explorer and desktop', null, s.explorer_only, (v) => settings.set({ explorer_only: v })),
        LINUX &&
          row(
            'Drop strip',
            'Where the glowing strip waits for files dragged to the screen edge.',
            choice([['right', 'Right'], ['left', 'Left'], ['top', 'Top'], ['off', 'Off']], s.zone_edge || 'right', (v) => save({ zone_edge: v }), 'Drop strip'),
          ),
        // Quick look listens for Ctrl+Space in Explorer, which only exists on Windows
        !LINUX && toggle('Quick look', 'In File Explorer, Ctrl+Space previews the selected file and Ctrl+Shift+Space lists what Rotae can do with it, with no dragging.', s.peek, (v) => settings.set({ peek: v })),
        toggle(LINUX ? 'Start at login' : 'Start with Windows', null, auto, (v) => invoke('set_autostart', { on: v })),
      ),
      part(
        'Look',
        null,
        row('Appearance', null, choice([['system', 'Automatic'], ['light', document.documentElement.lang === 'vi' ? 'Sáng' : 'Light'], ['dark', 'Dark']], s.theme || 'system', (v) => save({ theme: v }), 'Appearance')),
        row('Language', null, choice([['en', 'English'], ['vi', 'Tiếng Việt']], document.documentElement.lang, (v) => settings.set({ lang: v }).then(() => location.reload(), complain), 'Language')),
        toggle('Reduce transparency', 'A plain wheel instead of glass: easier to read and lighter on slow graphics.', !!s.reduce_transparency, (v) => settings.set({ reduce_transparency: v })),
      ),
    );
    // one part failing (a check that errors) must not hide the ones after it
    for (const extra of settingsSections) {
      try {
        root.append(await extra(s));
      } catch (e) {
        invoke('ui_log', { msg: `settings section failed: ${e}` });
      }
    }
  },
});

// --- Opening -------------------------------------------------------------------------------

function open(req) {
  if (!req) return;
  // reopened from the tray or a toast without files: don't show the last run's files
  if (req.paths?.length) shared.files = req.paths;
  else if (!req.item) shared.files = [];
  if (req.item) asking = req.item;
  show(req.view === 'more' ? 'actions' : req.view || state.view);
}

listen('hub:open', ({ payload }) => open(payload));

// files dropped onto the window
getCurrentWebview().onDragDropEvent((e) => {
  const { type, paths } = e.payload;
  document.body.classList.toggle('over', type === 'over' || type === 'enter');
  if (type === 'drop' && paths.length) {
    shared.files = paths;
    show(state.view === 'rename' ? 'rename' : 'actions');
  }
});

async function paste() {
  try {
    shared.files = await invoke('clipboard_files');
    show('actions');
  } catch (e) {
    complain(e);
  }
}

addEventListener('keydown', (e) => {
  if (e.ctrlKey && e.key.toLowerCase() === 'v' && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target.isContentEditable)) paste();
  if (e.key === 'Escape') getCurrentWindow().hide();
});

(async () => {
  // finding the installed apps takes seconds the first time: the page is up before that, and the
  // lists that name apps are drawn again unless something has been typed by then
  const loading = loadContext(invoke);
  open((await invoke('hub_take')) || { view: 'actions' });
  apps = (await loading).apps;
  const lists = state.view === 'menu' || (state.view === 'actions' && files.length);
  if (lists && !$main.querySelector('input')?.value) show(state.view);
})();
