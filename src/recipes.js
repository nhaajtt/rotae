import { invoke } from '@tauri-apps/api/core';
import { SAMPLES, buildMenu, flatActions, prefs, savePrefs } from './menu.js';
import { addView, errorLine, h, head, key, part, settings, shared } from './ui.js';

// Recipes (several actions in a row), the user's own commands, and folders that run a recipe
// on every new file. Recipes and commands appear under More and climb onto the wheel when used.

const KINDS = ['any', ...Object.keys(SAMPLES).filter((k) => k !== 'mixed')];
const uid = () => Math.random().toString(36).slice(2, 9);

/** Actions a recipe step can use: plain jobs only (no editors, apps or questions). */
function stepChoices(kind) {
  const raw = buildMenu(SAMPLES[kind === 'any' ? 'other' : kind]);
  return flatActions([...raw.items, ...(raw.extra || [])]).filter((a) => a.action && !a.ask && !a.editor && !a.app && a.action.op !== 'chain');
}

const KIND_NAMES = { any: 'any file', image: 'pictures', video: 'videos', audio: 'audio', pdf: 'PDF', text: 'text', office: 'Office', exe: 'programs', archive: 'archives', other: 'other files' };

/** Actions joined in the order they run; with drop(i), clicking one takes it out. */
const chain = (names, drop) => h('div', { class: 'chain' }, names.map((n, i) => h(drop ? 'button' : 'span', { class: 'key', type: drop ? 'button' : null, title: drop ? 'Click to remove' : null, onclick: drop ? () => drop(i) : () => {} }, n)));

addView({
  id: 'recipes',
  label: 'Recipes',
  order: 20,
  async render(root) {
    const recipes = prefs().recipes || [];
    const s = await settings.load();
    root.append(head('Recipes'), h('p', { class: 'lead' }, 'Several actions in one drop. They stand on the wheel with the others, and a folder can run one on every new file by itself.'));

    const remove = (part, id) => {
      const q = prefs();
      savePrefs({ ...q, [part]: q[part].filter((x) => x.id !== id) });
      shared.show('recipes');
    };
    if (recipes.length) {
      root.append(
        h('div', {}, recipes.map((r) => h('div', { class: 'row recipe' }, h('div', { class: 'what' }, h('span', { translate: 'no' }, r.name), h('small', {}, KIND_NAMES[r.kind] || r.kind)), chain(r.steps.map((x) => x.name)), key('Delete', () => remove('recipes', r.id))))),
      );
    }

    // --- a new recipe
    let kind = 'image';
    const steps = [];
    const err = errorLine();
    const title = h('input', { type: 'text', placeholder: 'Recipe name, e.g. "Web photo"', 'aria-label': 'Recipe name' });
    const kinds = h('select', { 'aria-label': 'For' }, KINDS.map((k) => h('option', { value: k, selected: k === kind }, KIND_NAMES[k] || k)));
    const sofar = h('div', { class: 'row' });
    const choices = h('div', {});
    const paint = () => {
      sofar.replaceChildren(steps.length ? chain(steps.map((x) => x.name), (i) => (steps.splice(i, 1), paint())) : h('span', { class: 'soft' }, 'Click the actions below in the order they should run.'));
      const groups = new Map();
      for (const a of stepChoices(kind)) {
        const [whole, part] = a.name.split(' › ');
        const title = part ? whole : 'One step';
        if (!groups.has(title)) groups.set(title, []);
        groups.get(title).push(key(part || whole, () => (steps.push({ name: a.name, action: a.action }), paint())));
      }
      choices.replaceChildren(...[...groups].map(([title, keys]) => h('div', { class: 'group' }, h('b', {}, title), h('div', { class: 'keys' }, keys))));
    };
    kinds.onchange = () => ((kind = kinds.value), (steps.length = 0), paint());
    paint();
    const save = () => {
      if (!title.value.trim() || !steps.length) return err.say('Give it a name and at least one step.');
      const q = prefs();
      q.recipes = [...(q.recipes || []), { id: uid(), name: title.value.trim(), kind, steps }];
      savePrefs(q);
      shared.show('recipes');
    };
    root.append(part('New recipe', null, h('div', { class: 'row' }, title, kinds, key('Save recipe', save, 'ink')), sofar, err, h('div', { style: 'padding-top:12px' }, choices)));

    // --- own commands
    const own = { name: h('input', { type: 'text', placeholder: 'Name' }), exts: h('input', { type: 'text', placeholder: 'Extensions (empty = all)' }), command: h('input', { type: 'text', placeholder: 'magick {file} -resize 50% "{stem} small.{ext}"' }) };
    const add = () => {
      if (!own.name.value.trim() || !own.command.value.trim()) return;
      const q = prefs();
      q.commands = [...(q.commands || []), { id: uid(), name: own.name.value.trim(), exts: own.exts.value, command: own.command.value.trim() }];
      savePrefs(q);
      shared.show('recipes');
    };
    root.append(
      part(
        'Your commands',
        'Runs in the file’s folder. {file} {dir} {name} {stem} {ext} are filled in. New files in the folder count as the result.',
        ...(prefs().commands || []).map((c) => h('div', { class: 'row' }, h('div', { class: 'what' }, h('span', { translate: 'no' }, c.name), h('small', { class: 'code', translate: 'no' }, c.command)), key('Delete', () => remove('commands', c.id)))),
        h('div', { class: 'row' }, own.name, own.exts),
        h('div', { class: 'row' }, own.command, key('Add', add)),
      ),
    );

    // --- watched folders (stored by the app itself, they run without any window open)
    const folder = h('input', { type: 'text', placeholder: 'C:\\Users\\you\\Downloads', 'aria-label': 'Folder' });
    const which = h('select', { 'aria-label': 'Recipe' }, recipes.map((r) => h('option', { value: r.id, translate: 'no' }, r.name)));
    const only = h('input', { type: 'text', placeholder: 'only these extensions (optional)' });
    const werr = errorLine();
    const watch = async () => {
      const path = folder.value.trim().replace(/^"|"$/g, '');
      try {
        if (!(await invoke('folder_exists', { path }))) return werr.say('That folder does not exist.');
        const r = recipes.find((x) => x.id === which.value);
        if (!r) return;
        const exts = only.value.split(/[\s,;]+/).map((e) => e.replace(/^\./, '').toLowerCase()).filter(Boolean);
        await settings.set({ watches: [...s.watches, { folder: path, exts, title: r.name, action: { op: 'chain', steps: r.steps.map((x) => x.action) } }] });
        shared.show('recipes');
      } catch (e) {
        werr.say(e);
      }
    };
    const stop = async (i) => {
      try {
        await settings.set({ watches: s.watches.filter((_, j) => j !== i) });
        shared.show('recipes');
      } catch (e) {
        werr.say(e);
      }
    };
    root.append(
      part(
        'Watched folders',
        'New files that land in the folder get the recipe. Files already there are left alone.',
        ...s.watches.map((w, i) => h('div', { class: 'row', translate: 'no' }, h('div', { class: 'what' }, w.folder, h('small', {}, `${w.title}${w.exts.length ? ` · ${w.exts.join(', ')}` : ''}`)), h('span', { translate: 'yes' }, key('Stop', () => stop(i))))),
        ...(recipes.length ? [h('div', { class: 'row' }, folder, which), h('div', { class: 'row' }, only, key('Watch', watch))] : [h('div', { class: 'row soft' }, 'Make a recipe first.')]),
        werr,
      ),
    );
  },
});
