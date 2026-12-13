import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { cover, makeDesk } from './desk.js';
import { defaultOf, menuFor, SAMPLES } from './menu.js';
import { onLook } from './theme.js';
import { addView, choice, h, head, key, LINUX, part, row, settings, toggle } from './ui.js';
import { Wheel } from './wheel.js';

// First launch (and tray › How to use): Rotae has no window of its own, so this hands the user a
// file to drag and lets them open the wheel around it, on a piece of their own desktop.

let wheel = null;
onLook(({ plain }) => wheel?.plain(plain));

const START = LINUX ? 'Drag this picture.' : 'Drag this picture, then hold Shift.';

function practice() {
  const says = h('p', { class: 'says', role: 'status' }, START);
  const face = h('canvas', {});
  const file = h('button', { type: 'button', class: 'desk-file home', 'aria-label': 'Practice file' }, face, h('span', { translate: 'no' }, 'Photo.heic'));
  const host = h('div', {});
  const desk = makeDesk((img) => {
    cover(face, img, 92, 64, 2);
    home();
  });
  desk.el.append(host, file, says);
  wheel = new Wheel(host, { radius: 138, core: 0.36 });
  const mine = wheel;
  const menu = menuFor(SAMPLES.image);
  const word = h('span', {}, '');
  mine.set(menu.items);
  mine.middle.append(h('b', { translate: 'no' }, 'Photo.heic'), word);
  const target = () => {
    const { hot } = mine;
    if (!hot) return null;
    if (hot.ring === 0) return menu.center;
    return hot.ring === 2 ? menu.items[hot.i].sub[hot.j] : defaultOf(menu.items[hot.i]) || menu.items[hot.i];
  };
  mine.onpick = () => (word.textContent = (target() || menu.center).label);
  const home = () => (file.style.transform = `translate(${desk.el.clientWidth / 2 - 56}px, ${desk.el.clientHeight / 2 - 60}px)`);

  let held = null; // where the pointer took the file
  let shift = false;
  let at = [0, 0];
  let corner = [0, 0]; // of the wheel
  const openWheel = () => {
    if (mine.shown || !held) return;
    const [w, tall] = [desk.el.clientWidth, desk.el.clientHeight];
    // the whole wheel stays on the desktop
    const keep = (v, side) => Math.max(Math.min(176, side / 2), Math.min(v, side - Math.min(176, side / 2)));
    corner = [keep(at[0], w) - 280, keep(at[1], tall) - 280];
    Object.assign(host.style, { left: `${corner[0]}px`, top: `${corner[1]}px` });
    mine.reset();
    mine.set(menu.items);
    mine.fit();
    mine.behind(desk.behind(corner[0], corner[1], 560, 560));
    mine.show();
    mine.pick({ ring: 0 });
    says.textContent = 'Let go on what you want.';
  };
  const move = (e) => {
    const b = desk.el.getBoundingClientRect();
    at = [e.clientX - b.left, e.clientY - b.top];
    file.style.transform = `translate(${at[0] - held[0]}px, ${at[1] - held[1]}px)`;
    if (e.shiftKey || shift || LINUX) openWheel();
    else says.textContent = 'Now hold Shift.';
    if (mine.shown) mine.hover(at[0] - corner[0], at[1] - corner[1]);
  };
  const up = () => {
    removeEventListener('pointermove', move);
    held = null;
    file.classList.remove('held');
    file.classList.add('home');
    home();
    if (!mine.shown) return (says.textContent = START);
    const t = target();
    mine.show(false);
    says.textContent = t ? 'That’s it. With a real file, the result is saved next to it.' : START;
  };
  file.onpointerdown = (e) => {
    const b = file.getBoundingClientRect();
    held = [e.clientX - b.left, e.clientY - b.top];
    file.classList.remove('home');
    file.classList.add('held');
    addEventListener('pointermove', move);
    addEventListener('pointerup', up, { once: true });
    addEventListener('pointercancel', up, { once: true });
    e.preventDefault();
  };
  const keyed = (e) => {
    if (!desk.el.isConnected) return (removeEventListener('keydown', keyed), removeEventListener('keyup', keyed));
    if (e.key !== 'Shift') return;
    shift = e.type === 'keydown';
    if (shift && held) openWheel();
  };
  addEventListener('keydown', keyed);
  addEventListener('keyup', keyed);
  return desk.el;
}

addView({
  id: 'welcome',
  label: 'Welcome',
  order: 0,
  hidden: true,
  async render(root) {
    const s = await settings.load();
    const auto = await invoke('get_autostart');
    // video and audio need FFmpeg; offer it here so the first video drop just works
    const ff = (await invoke('tools_status').catch(() => [])).find((t) => t.id === 'ffmpeg');
    let media = null;
    if (ff && !ff.installed && ff.hint) {
      media = row('Video and audio', 'Needs FFmpeg from your distribution:', h('span', { class: 'code', translate: 'no' }, ff.hint));
    } else if (ff && !ff.installed) {
      const btn = key('Download', async () => {
        btn.disabled = true;
        btn.textContent = 'Downloading…';
        try {
          await invoke('tools_install', { id: 'ffmpeg' });
          btn.textContent = 'Installed';
        } catch (e) {
          btn.disabled = false;
          btn.textContent = 'Retry';
          btn.title = String(e);
        }
      });
      media = row('Video and audio', 'Needs the free FFmpeg add-on (≈90 MB, official Windows build). You can also do this later in Settings.', btn);
    }
    root.append(
      head('Try it here.', key('Done', () => getCurrentWindow().hide(), 'ink')),
      h('p', { class: 'lead' }, LINUX ? 'For real files: drag one to the glowing strip at the edge of the screen. On X11 you can also hold Shift while dragging.' : 'It works the same with any file in File Explorer or on the desktop. Keys 1 to 8 pick too, Esc cancels.'),
      practice(),
      part(
        'To start with',
        'Rotae waits by the clock, under the purple Ro tile. There is no window to keep open.',
        row('Language', null, choice([['en', 'English'], ['vi', 'Tiếng Việt']], document.documentElement.lang, (v) => settings.set({ lang: v }).then(() => location.reload(), (x) => invoke('ui_log', { msg: `setting failed: ${x}` })), 'Language')),
        toggle(LINUX ? 'Start at login' : 'Start with Windows', 'So the wheel is always there when you drag.', auto, (v) => invoke('set_autostart', { on: v })),
        media,
      ),
    );
    settings.value = s;
  },
});
