import { makeDesk } from './desk.js';
import { buildMenu, menuFor, menuKind, MORE, prefs, SAMPLES, savePrefs } from './menu.js';
import { onLook } from './theme.js';
import { addView, h, head, key, shared } from './ui.js';
import { Wheel } from './wheel.js';

// Wheel: the wheel itself, as it opens around each kind of file, to arrange by clicking.

const NAMES = { image: 'Pictures', video: 'Videos', audio: 'Audio', pdf: 'PDF', text: 'Text', office: 'Office', exe: 'Programs', archive: 'Archives', other: 'Other', mixed: 'Mixed' };
let kind = 'image';
let chosen = null; // id of the action being arranged
let wheel = null;
onLook(({ plain }) => wheel?.plain(plain));

/** Changes the wheel's preferences for this kind of file and draws the page again. */
function change(f) {
  const p = prefs();
  const set = (part, on) => {
    p[part] ??= {};
    const list = new Set(p[part][kind] || []);
    on ? list.add(chosen) : list.delete(chosen);
    p[part][kind] = [...list];
  };
  f(p, set);
  savePrefs(p);
  shared.show('menu');
}

addView({
  id: 'menu',
  label: 'Wheel',
  order: 80,
  render(root) {
    if (shared.files.length) kind = menuKind(shared.files);
    const tabs = h('div', { class: 'keys' }, Object.keys(SAMPLES).map((k) => key(NAMES[k], () => ((shared.files = []), (kind = k), (chosen = null), shared.show('menu')), '', { 'aria-pressed': String(k === kind) })));
    const menu = menuFor(SAMPLES[kind], shared.apps);
    const p = prefs();
    const says = h('p', { class: 'says' }, 'Click an action to move it.');
    const desk = makeDesk(() => {
      wheel.fit();
      wheel.behind(desk.behind(0, 0, desk.el.clientWidth, desk.el.clientHeight));
      wheel.show();
    });
    const host = h('div', {});
    desk.el.append(host, says);
    wheel = new Wheel(host, { radius: 164, core: 0.34, plain: document.documentElement.classList.contains('plain'), numbers: false });
    const items = menu.items.map((it) => (it.more ? MORE : { label: it.label, id: it.id }));
    wheel.set(items);
    wheel.middle.append(h('b', {}, 'In the middle'), h('span', {}, menu.center.label));
    host.onpointermove = (e) => {
      const b = host.getBoundingClientRect();
      wheel.hover(e.clientX - b.left, e.clientY - b.top);
      host.style.cursor = wheel.hot?.ring === 1 ? 'pointer' : '';
    };
    const rest = () => wheel.pick(items.some((it) => it.id === chosen) ? { ring: 1, i: items.findIndex((it) => it.id === chosen) } : null);
    host.onpointerleave = rest;
    host.onclick = () => {
      const it = wheel.hot?.ring === 1 && items[wheel.hot.i];
      if (it && it !== MORE) arrange(it.id);
    };

    // what can be done with the chosen action
    const bar = h('div', { class: 'row' });
    const all = [...buildMenu(SAMPLES[kind], shared.apps).items, ...menu.all].map((it) => ({ ...it, id: it.id || it.label.toLowerCase() }));
    const arrange = (id) => {
      chosen = id;
      const it = all.find((x) => x.id === id);
      others.querySelectorAll('.key').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === id)));
      if (!it) {
        bar.hidden = true;
        return;
      }
      const on = items.some((x) => x.id === id);
      const uses = p.usage?.[`${kind}:${id}`] || 0;
      const middle = p.center?.[kind] === id;
      bar.hidden = false;
      bar.replaceChildren(
        h('div', { class: 'what' }, h('span', {}, it.label), h('small', {}, h('span', {}, on ? 'on the wheel' : 'under More'), uses > 0 && h('span', {}, ` · used ${uses}×`))),
        key(middle ? 'In the middle' : 'Put in the middle', () => change((q) => ((q.center ??= {}), (q.center[kind] = middle ? undefined : id))), middle ? 'ink' : ''),
        on ? key('Take off the wheel', () => change((_, set) => (set('hidden', true), set('pinned', false)))) : key('Put on the wheel', () => change((_, set) => (set('hidden', false), set('pinned', true))), 'ink'),
      );
      rest();
    };
    const others = h('div', { class: 'keys' }, menu.all.filter((it) => !items.some((x) => x.id === it.id)).map((it) => key(it.label, () => arrange(it.id), '', { 'data-id': it.id })));
    const reset = key('As it was', () =>
      change((q) => {
        for (const part of ['hidden', 'center', 'pinned']) if (q[part]) delete q[part][kind];
        for (const k of Object.keys(q.usage || {})) if (k.startsWith(`${kind}:`)) delete q.usage[k];
        chosen = null;
      }),
    );
    reset.title = 'Forget your changes and what you use most';
    root.append(head('Wheel', reset), tabs, desk.el, bar, h('section', { class: 'recent' }, h('h2', {}, 'Under More'), h('p', { class: 'soft' }, 'One search away. What you use often moves onto the wheel by itself.'), others));
    arrange(chosen);
  },
});
