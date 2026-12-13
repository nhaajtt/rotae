import { invoke } from '@tauri-apps/api/core';
import { addView, choice, errorLine, h, head, key, LINUX, name, part, row, secretField, settings, settingsSections, shared, toggle } from './ui.js';
import { forgetThumbs, pic } from './pics.js';

// Settings for optional features. Anything that talks to the internet is off or empty until the
// user fills it in here.

const ABOUT = {
  capa: ['capa', 'What a program can do (Mandiant)'],
  floss: ['FLOSS', 'Strings hidden or built at run time (Mandiant)'],
  upx: ['UPX', 'Unpacks programs compressed with UPX'],
  ai: ['AI images', 'Background removal and face blurring, on this PC (≈180 MB)'],
  upscale: ['Upscaling', 'Real-ESRGAN, sharp 2× and 4× enlargements; needs a Vulkan graphics card (≈45 MB)'],
  ffmpeg: ['FFmpeg', LINUX ? 'Needed for every video and audio action' : 'Needed for every video and audio action (official Windows build, ≈90 MB)'],
  yara: ['YARA-X', 'Scan programs with your own YARA rules (VirusTotal’s YARA-X)'],
  qpdf: ['qpdf', 'PDF passwords: protect and unlock'],
  whisper: ['Speech to text', 'Subtitles from speech, offline (whisper.cpp + 150 MB model)'],
};

const state = (good, text) => h('span', { class: `state ${good ? 'ok' : ''}` }, text);

function addon(t) {
  const [label, hint] = ABOUT[t.id] || [t.id, ''];
  if (t.hint) {
    // Linux: comes from the distribution (or pipx/cargo), not a download
    return h('div', { class: 'row' }, h('div', { class: 'what' }, label, h('small', {}, hint), h('small', { class: 'code', translate: 'no' }, t.hint)), state(t.installed, t.installed ? 'ready' : 'missing'));
  }
  if (t.installed) return row(label, hint, state(true, 'Installed'));
  const btn = key('Download', async () => {
    btn.disabled = true;
    btn.textContent = 'Downloading…';
    try {
      await invoke('tools_install', { id: t.id });
      btn.replaceWith(state(true, 'Installed'));
    } catch (e) {
      btn.disabled = false;
      btn.textContent = 'Retry';
      btn.title = String(e);
    }
  });
  return row(label, hint, btn);
}

settingsSections.push(async (s) => {
  const tools = await invoke('tools_status');
  const rules = h('input', { type: 'text', value: s.yara_rules || '', placeholder: 'Folder with .yar rules, e.g. C:\\Tools\\rules' });
  rules.onchange = () => settings.set({ yara_rules: rules.value.trim().replace(/^"|"$/g, '') }).catch((e) => invoke('ui_log', { msg: `setting failed: ${e}` }));
  // Windows Sandbox only exists on Windows Pro and Enterprise
  const sandbox = !LINUX && (await invoke('sandbox_ok'));
  return part(
    'Add-ons',
    LINUX ? null : 'Downloaded from their official GitHub releases.',
    ...tools.map(addon),
    h('label', { class: 'row' }, h('div', { class: 'what' }, 'YARA rules', h('small', {}, 'Used by YARA scan on programs.')), rules),
    !LINUX && row('Windows Sandbox', sandbox ? 'Available: programs can be opened in a throwaway sandbox.' : 'Not available on this PC (needs Windows Pro or Enterprise with the feature turned on).', state(sandbox, sandbox ? 'ready' : 'off')),
  );
});

settingsSections.push(async (s) => {
  const field = h('input', { type: 'password', placeholder: 'VirusTotal API key (optional)', value: s.vt_key || '' });
  secretField(field, 'vt_key');
  return part('Online services', null, h('label', { class: 'row' }, h('div', { class: 'what' }, 'VirusTotal', h('small', {}, 'Only the file’s SHA-256 is sent, never the file. Without a key the public report page opens instead.')), field));
});

settingsSections.push(async () =>
  part(
    LINUX ? 'File manager' : 'Explorer',
    null,
    toggle(
      'Right-click menu',
      LINUX ? 'Adds "Rotae…" to the right-click menu of Files (Nautilus), Dolphin, Nemo and Thunar.' : 'Adds "Rotae…" to Explorer’s menu (under "Show more options" on Windows 11).',
      await invoke('context_menu_on'),
      (on) => invoke('context_menu', { enable: on }),
    ),
  ),
);

// --- Batch rename --------------------------------------------------------------------------

const split = (p) => {
  const i = Math.max(p.lastIndexOf('\\'), p.lastIndexOf('/'));
  const dir = p.slice(0, i + 1);
  const file = p.slice(i + 1);
  const dot = file.lastIndexOf('.');
  return dot > 0 ? { dir, stem: file.slice(0, dot), ext: file.slice(dot) } : { dir, stem: file, ext: '' };
};

const cases = {
  keep: (s) => s,
  lower: (s) => s.toLowerCase(),
  upper: (s) => s.toUpperCase(),
  title: (s) => s.toLowerCase().replace(/(^|[\s_-])(\p{L})/gu, (_, a, b) => a + b.toUpperCase()),
  slug: (s) => s.normalize('NFD').replace(/[̀-ͯ]/g, '').replace(/đ/g, 'd').replace(/Đ/g, 'D').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''),
};

addView({
  id: 'rename',
  label: 'Rename',
  order: 10,
  render(root) {
    if (!shared.files.length) {
      root.append(head('Rename'), h('div', { class: 'drop', id: 'dropzone' }, h('p', {}, 'Drop the files to rename here, as many as you like.')));
      return;
    }
    const o = { pattern: '{name}', find: '', replace: '', regex: false, start: 1, pad: 2, kase: 'keep' };
    const input = (id, attrs = {}) => {
      const e = h('input', { type: 'text', value: o[id], ...attrs });
      e.oninput = () => ((o[id] = attrs.type === 'number' ? +e.value : e.value), paint());
      return e;
    };
    const field = (what, ...control) => h('label', { class: 'row' }, h('div', { class: 'what' }, what), ...control);
    const re = h('input', { type: 'checkbox', class: 'switch' });
    re.onchange = () => ((o.regex = re.checked), paint());
    const pattern = h('label', { class: 'row wide' }, h('div', { class: 'what' }, 'New name', h('small', {}, '{name} is the old name, {n} a counter, {date} today.')), input('pattern'));
    const letters = choice([['keep', 'As they are'], ['lower', 'lower'], ['upper', 'UPPER'], ['title', 'Title'], ['slug', 'web-safe']], o.kase, (v) => ((o.kase = v), paint()), 'Letters');
    const list = h('div', { class: 'names', translate: 'no' });
    const err = errorLine();
    const today = new Date().toISOString().slice(0, 10);
    const pictures = shared.files.map((p) => pic(p, 96));
    let plan = [];
    const paint = () => {
      err.say('');
      plan = shared.files.map((p, i) => {
        const { dir, stem, ext } = split(p);
        let to = o.pattern.replaceAll('{name}', stem).replaceAll('{n}', String(o.start + i).padStart(o.pad, '0')).replaceAll('{date}', today);
        if (o.find) {
          try {
            to = o.regex ? to.replace(new RegExp(o.find, 'g'), o.replace) : to.replaceAll(o.find, o.replace);
          } catch (e) {
            err.say(e);
          }
        }
        to = cases[o.kase](to).replace(/[<>:"/\\|?*]/g, '_').trim() || stem;
        return [p, dir + to + ext];
      });
      list.replaceChildren(...plan.flatMap(([a, b], i) => [pictures[i], h('span', { class: 'soft', title: a }, name(a)), h('span', { class: a === b ? 'soft' : 'new', title: b }, name(b))]));
    };
    const apply = key(`Rename ${shared.files.length}`, async () => {
      try {
        const n = await invoke('rename_files', { pairs: plan });
        forgetThumbs();
        shared.files = plan.map(([, b]) => b);
        apply.textContent = `Renamed ${n}`;
        // refresh the list, unless the user has moved on to another page meanwhile
        setTimeout(() => shared.view?.() === 'rename' && shared.show('rename'), 1200);
      } catch (e) {
        err.say(e);
      }
    }, 'ink');
    root.append(
      head('Rename', apply),
      h(
        'div',
        { class: 'grid' },
        pattern,
        field('Find', input('find')),
        field('Replace with', input('replace')),
        field('Find is a regular expression', h('span', { style: 'flex:1' }), re),
        field('Counter from', input('start', { type: 'number', min: 0 })),
        h('div', { class: 'row wide' }, h('div', { class: 'what', style: 'flex:1' }, 'Letters'), letters),
      ),
      err,
      list,
    );
    paint();
  },
});

settingsSections.push(async () => {
  const { getVersion } = await import('@tauri-apps/api/app');
  const status = h('span', { class: 'state' }, `Version ${await getVersion()}`);
  const btn = key('Check for updates', async () => {
    btn.disabled = true;
    status.textContent = 'Checking…';
    try {
      const { check } = await import('@tauri-apps/plugin-updater');
      const update = await check();
      if (!update) {
        status.textContent = 'You have the latest version.';
        return;
      }
      status.textContent = `Installing ${update.version}…`;
      await update.downloadAndInstall();
      const { relaunch } = await import('@tauri-apps/plugin-process');
      await relaunch();
    } catch (e) {
      status.textContent = String(e);
    } finally {
      btn.disabled = false;
    }
  });
  return part(
    'About',
    null,
    row('Updates', 'Updates are signed; only releases from the official repository are accepted.', status, btn),
    row('Report a problem', 'Opens a GitHub issue with your app and Windows version filled in. You see everything before it is sent.', key('Open log folder', () => invoke('open_logs')), key('Report', () => invoke('report_bug', { context: null }))),
  );
});
