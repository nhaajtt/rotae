// User flows checked by tests/ui/run.mjs. Each one opens a window with a scenario for the fake
// backend (see mock-tauri.js), acts like a user and checks what the window asked the backend to do.
const files3 = ['C:\\samples\\photo.png', 'C:\\samples\\clip.mp4', 'C:\\samples\\report.pdf'];
const png = 'C:\\samples\\photo.png';
const pdf = 'C:\\samples\\report.pdf';

import { readFileSync } from 'node:fs';
const AXE = readFileSync(new URL('../../node_modules/axe-core/axe.min.js', import.meta.url), 'utf8');

/** Runs axe-core in the page and returns what a screen reader or keyboard user would trip on. */
const axeIssues = async (p) => {
  await p.eval(AXE);
  return p.eval(`axe.run(document, { resultTypes: ['violations'] }).then((r) => r.violations.filter((v) => ['serious', 'critical'].includes(v.impact)).map((v) => v.id + ': ' + v.nodes.slice(0, 3).map((n) => n.target.join(' ')).join(' | ')))`);
};

const show = (p, paths, more = {}) => p.emit('overlay:show', { paths, ...more });

export const flows = [
  // --- the wheel -------------------------------------------------------------------------
  {
    name: 'wheel: dropping on a wedge runs that action on the dragged files',
    path: '/overlay.html',
    size: [560, 560],
    async run(p, assert) {
      await show(p, [png]);
      await p.waitFor(`document.querySelector('#wheel.open')`);
      await p.sleep(300);
      await p.emit('overlay:drop', [280, 170]);
      await p.waitFor(`window.__calls.some(c => c[0] === 'overlay_hide')`);
      const ran = [...(await p.calls('run_action')), ...(await p.calls('open_editor')), ...(await p.calls('open_hub'))];
      assert.equal(ran.length, 1, JSON.stringify(await p.calls()));
      assert.deepEqual(ran[0][1].paths ?? [ran[0][1].path], [png]);
    },
  },
  {
    name: 'wheel: number keys pick a wedge (run on release), 0 closes',
    path: '/overlay.html',
    size: [560, 560],
    async run(p, assert) {
      await show(p, [pdf]);
      await p.waitFor(`document.querySelector('#wheel.open')`);
      await p.sleep(300);
      await p.emit('overlay:key', 0);
      await p.waitFor(`window.__calls.some(c => c[0] === 'overlay_hide')`);
      assert.equal((await p.calls('run_action')).length, 0);
      await show(p, [pdf]);
      await p.waitFor(`document.querySelector('#wheel.open')`);
      await p.sleep(300);
      await p.emit('overlay:key', 1);
      // the key only picks the wedge; letting go of the mouse anywhere then runs it
      await p.emit('overlay:drop', [5, 5]);
      await p.waitFor(`window.__calls.filter(c => c[0] === 'overlay_hide').length === 2`);
      const ran = [...(await p.calls('run_action')), ...(await p.calls('open_editor')), ...(await p.calls('open_hub'))];
      assert.equal(ran.length, 1);
    },
  },
  {
    name: 'wheel: a disguised program shows the warning rim',
    path: '/overlay.html',
    size: [560, 560],
    async run(p, assert) {
      await show(p, ['C:\\Downloads\\invoice.pdf.exe'], { warnings: ['invoice.pdf.exe: looks like .pdf but is a program'] });
      await p.waitFor(`document.body.classList.contains('warn')`);
      assert.ok(true);
    },
  },
  {
    name: 'wheel: hover lights a wedge and drop in the middle runs the centre action',
    path: '/overlay.html',
    size: [560, 560],
    async run(p, assert) {
      await show(p, ['C:\\samples\\clip.mp4']);
      await p.waitFor(`document.querySelector('#wheel.open')`);
      await p.sleep(300);
      await p.emit('overlay:move', [280, 170]);
      await p.waitFor(`document.querySelector('#wheel .hot')`);
      await p.emit('overlay:drop', [280, 280]);
      await p.waitFor(`window.__calls.some(c => c[0] === 'overlay_hide')`);
      const ran = [...(await p.calls('run_action')), ...(await p.calls('open_editor'))];
      assert.equal(ran.length, 1);
    },
  },

  // --- hub -------------------------------------------------------------------------------
  {
    name: 'hub: picking an action runs it on the files and hides the window',
    path: '/hub.html',
    scn: { hub_take: { view: 'actions', paths: [png] } },
    async run(p, assert) {
      await p.waitFor(`document.querySelectorAll('.list [role=option]').length > 3`);
      await p.eval(`document.querySelector('input.search').value = 'jpg'; document.querySelector('input.search').dispatchEvent(new Event('input'))`);
      await p.sleep(100);
      await p.eval(`document.querySelector('input.search').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
      await p.waitFor(`window.__calls.some(c => ['run_action','open_editor','open_with','shelf_add'].includes(c[0]))`);
      const [cmd, args] = (await p.calls()).find((c) => ['run_action', 'open_editor', 'open_with', 'shelf_add'].includes(c[0]));
      assert.ok(cmd);
      assert.deepEqual(args.paths ?? [args.path], [png]);
    },
  },
  {
    name: 'hub: search with no match says so',
    path: '/hub.html',
    scn: { hub_take: { view: 'actions', paths: [png] } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('input.search')`);
      await p.eval(`document.querySelector('input.search').value = 'zzzzqqq'; document.querySelector('input.search').dispatchEvent(new Event('input'))`);
      await p.sleep(150);
      assert.equal(await p.eval(`document.querySelectorAll('.list [role=option]').length`), 0);
    },
  },
  {
    name: 'hub: a settings switch saves only that setting',
    path: '/hub.html',
    scn: { hub_take: { view: 'settings' } },
    async run(p, assert) {
      await p.waitFor(`document.querySelectorAll('input.switch').length > 2`);
      await p.eval(`(() => { const s = document.querySelector('input.switch'); s.click(); })()`);
      await p.waitFor(`window.__calls.some(c => c[0] === 'update_settings' || c[0] === 'set_autostart')`);
      const c = (await p.calls()).find((x) => x[0] === 'update_settings' || x[0] === 'set_autostart');
      if (c[0] === 'update_settings') assert.equal(Object.keys(c[1].patch).length, 1);
    },
  },
  {
    name: 'hub: language and theme come from settings',
    path: '/hub.html',
    scn: { hub_take: { view: 'settings' }, settings: { lang: 'vi', theme: 'dark' } },
    async run(p, assert) {
      await p.waitFor(`document.documentElement.lang === 'vi'`);
      assert.ok(await p.eval(`document.documentElement.classList.contains('dark')`));
      assert.ok(await p.waitFor(`/Cài đặt/.test(document.body.textContent)`));
    },
  },
  {
    name: 'hub: screen readers get the current view, the action list and translated labels',
    path: '/hub.html',
    scn: { hub_take: { view: 'actions', paths: [png] }, settings: { lang: 'vi' } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('[role=listbox] [role=option][aria-selected=true]')`);
      assert.equal(await p.eval(`document.querySelector('nav [aria-current=page]')?.textContent.trim().length > 0`), true);
      assert.equal(await p.eval(`document.querySelector('input.search').getAttribute('aria-activedescendant')`), 'action-0');
      await p.waitFor(`document.querySelector('input.search').getAttribute('aria-label') === 'Tìm thao tác'`);
      // the search box itself is translated too (it used to keep its English placeholder)
      assert.match(await p.eval(`document.querySelector('input.search').placeholder`), /^Tìm trong \d+ thao tác…$/);
    },
  },
  {
    name: 'hub: activity lists past jobs and a failed one offers a fix',
    path: '/hub.html',
    scn: { hub_take: { view: 'activity' } },
    async run(p, assert) {
      await p.waitFor(`/Make smaller/.test(document.querySelector('main').textContent)`);
      assert.match(await p.text('main'), /Convert to PNG/);
      assert.ok(await p.eval(`document.querySelector('main .why, main .error, main [data-fix]') !== null || /Try again|Report/.test(document.querySelector('main').textContent)`));
    },
  },
  {
    name: 'hub: rename previews new names and renames on confirm',
    path: '/hub.html',
    scn: { hub_take: { view: 'rename', paths: files3 } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('main input')`);
      assert.match(await p.text('main'), /photo/);
      await p.eval(`(() => { const i = document.querySelector('main input'); i.value = 'trip {n}'; i.dispatchEvent(new Event('input')); })()`);
      await p.eval(`[...document.querySelectorAll('main .key')].find((k) => k.textContent === 'Rename 3').click()`);
      await p.waitFor(`window.__calls.some(c => c[0] === 'rename_files')`);
      assert.deepEqual((await p.calls('rename_files'))[0][1].pairs[0], [png, 'C:\\samples\\trip 01.png']);
    },
  },
  {
    name: 'hub: shred asks before running',
    path: '/hub.html',
    scn: { hub_take: { view: 'actions', paths: [png] } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('input.search')`);
      await p.eval(`document.querySelector('input.search').value = 'shred'; document.querySelector('input.search').dispatchEvent(new Event('input'))`);
      await p.sleep(100);
      await p.eval(`document.querySelector('input.search').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
      await p.waitFor(`/Shred/.test(document.querySelector('main h1')?.textContent || '')`);
      assert.equal((await p.calls('run_action')).length, 0, 'shred must not run without confirmation');
    },
  },

  {
    name: 'hub: a recipe is made by clicking its steps',
    path: '/hub.html',
    scn: { hub_take: { view: 'recipes' } },
    async run(p, assert) {
      const press = (text) => p.eval(`[...document.querySelectorAll('main .key')].find((k) => k.textContent === ${JSON.stringify(text)}).click()`);
      await p.waitFor(`document.querySelector('main select')`);
      await p.eval(`document.querySelector('main input[type=text]').value = 'For the web'`);
      await press('50%');
      await press('WEBP');
      await press('Save recipe');
      await p.waitFor(`document.querySelector('main .recipe')`);
      const saved = JSON.parse(await p.eval(`localStorage.getItem('rotae.menu')`)).recipes;
      assert.deepEqual(saved[0].steps.map((x) => x.action.op), ['resize', 'convert']);
      assert.match(await p.text('main .recipe'), /For the web/);
    },
  },
  {
    name: 'hub: the practice wheel opens with Shift held and accepts a drop',
    path: '/hub.html',
    scn: { hub_take: { view: 'welcome' } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('.desk-file')`);
      await p.eval(`(() => {
        const f = document.querySelector('.desk-file'), b = f.getBoundingClientRect();
        window.__move = (x, y, shiftKey) => dispatchEvent(new PointerEvent('pointermove', { clientX: b.x + x, clientY: b.y + y, shiftKey, bubbles: true }));
        f.dispatchEvent(new PointerEvent('pointerdown', { clientX: b.x + 40, clientY: b.y + 30, bubbles: true }));
        __move(60, 60, false);
      })()`);
      assert.equal(await p.eval(`!!document.querySelector('.desk .wheel.open')`), false);
      await p.eval(`__move(64, 64, true)`);
      await p.waitFor(`document.querySelector('.desk .wheel.open')`);
      await p.sleep(400);
      await p.eval(`__move(64, -20, true); dispatchEvent(new PointerEvent('pointerup', { bubbles: true }))`);
      await p.waitFor(`/That’s it/.test(document.querySelector('.desk').textContent)`);
      assert.equal((await p.calls('run_action')).length, 0);
    },
  },

  // --- toast -----------------------------------------------------------------------------
  {
    name: 'toast: progress, then done with the result',
    path: '/toast.html',
    size: [420, 320],
    async run(p, assert) {
      await p.emit('job', { id: 1, title: 'Convert to PNG', state: 'running', percent: 0.5, done: 1, total: 2, outputs: [] });
      await p.waitFor(`document.getElementById('title').textContent.includes('Convert')`);
      await p.emit('job', { id: 1, title: 'Convert to PNG', state: 'done', percent: 1, done: 2, total: 2, outputs: [png] });
      await p.waitFor(`!document.getElementById('show').hidden`);
      await p.click('#show');
      await p.waitFor(`window.__calls.some(c => c[0] === 'reveal')`);
      assert.deepEqual((await p.calls('reveal'))[0][1], { path: png });
    },
  },
  {
    name: 'toast: a failure explains why and how',
    path: '/toast.html',
    size: [420, 320],
    async run(p, assert) {
      await p.emit('job', { id: 2, title: 'Shrink', state: 'error', percent: 0, done: 0, total: 1, outputs: [], error: 'this PDF is already as small as it gets' });
      await p.waitFor(`document.body.classList.contains('failed')`);
      assert.ok((await p.text('#why')).length > 10);
      assert.ok((await p.text('#how')).length > 10);
    },
  },
  {
    name: 'toast: a job where some files failed shows what went wrong',
    path: '/toast.html',
    size: [420, 320],
    async run(p, assert) {
      // the backend reports these as "done" with an error (only history records say "partial")
      await p.emit('job', { id: 3, title: 'Rename', state: 'done', percent: 1, done: 1, total: 2, outputs: ['C:\\a 1.txt'], error: 'b.txt: access is denied' });
      await p.waitFor(`document.body.classList.contains('failed')`);
      assert.notEqual((await p.text('#state')).trim(), '');
      assert.ok((await p.text('#why')).length > 10);
    },
  },

  // --- peek, shelf, editor ---------------------------------------------------------------
  {
    name: 'peek: a text file is shown as text',
    path: `/peek.html?path=${encodeURIComponent('C:\\samples\\data.json')}`,
    size: [820, 600],
    async run(p, assert) {
      await p.waitFor(`document.querySelector('#view pre')`);
      assert.match(await p.text('#view pre'), /hello/);
      assert.equal((await p.calls('read_text'))[0][1].path, 'C:\\samples\\data.json');
    },
  },
  {
    name: 'peek: a camera RAW picture shows its details, not garbage text',
    path: `/peek.html?path=${encodeURIComponent('C:\\samples\\IMG_0001.CR3')}`,
    size: [820, 600],
    scn: { file_info: { is_dir: false, items: 0, size: 900000, modified: 1794990000 } },
    async run(p, assert) {
      await p.waitFor(`document.querySelector('#view dl, #view .info, #view table')`);
      assert.equal(await p.eval(`!!document.querySelector('#view pre')`), false);
      assert.equal((await p.calls('read_text')).length, 0);
    },
  },
  {
    name: 'peek: a disguised file shows the warning',
    path: `/peek.html?path=${encodeURIComponent('C:\\Downloads\\invoice.pdf.exe')}`,
    size: [820, 600],
    scn: { file_info: { is_dir: false, items: 0, size: 99999, modified: 1794990000, real_type: 'exe', warning: 'looks like .pdf but is a program' } },
    async run(p, assert) {
      await p.waitFor(`/looks like .pdf but is a program/.test(document.body.textContent)`);
      assert.ok(true);
    },
  },
  {
    name: 'shelf: lists kept files and clears them',
    path: '/shelf.html',
    size: [300, 460],
    scn: { shelf: files3 },
    async run(p, assert) {
      await p.waitFor(`document.querySelectorAll('#list li').length === 3`);
      await p.click('#clear');
      await p.sleep(150);
      assert.equal(await p.eval(`document.querySelectorAll('#list li').length`), 0);
    },
  },
  {
    name: 'shelf: dropped files are added once',
    path: '/shelf.html',
    size: [300, 460],
    async run(p, assert) {
      await p.emit('shelf:add', [png, png, pdf]);
      await p.sleep(150);
      assert.equal(await p.eval(`document.querySelectorAll('#list li').length`), 2);
    },
  },
  {
    name: 'editor: crop saves one crop job',
    path: `/editor.html?path=${encodeURIComponent(png)}&tool=crop`,
    size: [900, 680],
    async run(p, assert) {
      await p.waitFor(`!document.getElementById('save').disabled && document.querySelector('#stage img')?.complete`);
      await p.click('#save');
      await p.click('#save');
      await p.waitFor(`window.__calls.some(c => c[0] === 'run_action')`);
      await p.sleep(200);
      const runs = await p.calls('run_action');
      assert.equal(runs.length, 1, 'double click must not start two jobs');
      assert.equal(runs[0][1].action.op, 'crop');
      assert.deepEqual(runs[0][1].paths, [png]);
    },
  },
  {
    name: 'editor: Clean shows what the file gives away, lets every box be removed, and saves them',
    path: `/editor.html?path=${encodeURIComponent(png)}&tool=clean`,
    size: [1000, 720],
    async run(p, assert) {
      await p.waitFor(`document.querySelectorAll('.findings li').length === 4 && document.querySelectorAll('.cover-box').length === 2`);
      assert.match(await p.eval(`document.querySelector('.findings').textContent`), /GPS position[\s\S]*stays in the copy/);
      assert.equal(await p.eval(`document.getElementById('creds').closest('label').hidden`), false, 'credentials can be removed when the file has them');
      // remove the first box from the keyboard
      await p.eval(`(() => { const b = document.querySelector('.cover-box'); b.focus(); b.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true })); })()`);
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box').length`), 1);
      // each box says what it is, the overview lists them, a box can be added and resized from the keyboard
      assert.match(await p.eval(`document.querySelector('.cover-box').getAttribute('aria-label')`), /percent from the left.*Alt with arrow keys resizes/);
      assert.equal(await p.eval(`document.querySelectorAll('.overview li').length`), 1);
      assert.match(await p.eval(`document.querySelector('[role=status].value').textContent`), /^1 /);
      await p.click('.group button:not(.link)');
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box').length`), 2);
      assert.match(await p.eval(`document.querySelector('.overview').textContent`), /Area added by hand/);
      await p.eval(`(() => { const b = document.activeElement; b.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', altKey: true, shiftKey: true, bubbles: true })); })()`);
      assert.match(await p.eval(`document.activeElement.getAttribute('aria-label')`), /Area added by hand, 35 percent from the left, 40 percent from the top, 32 by 20 percent/);
      await p.eval(`document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true }))`);
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box').length`), 1);
      const note = await p.eval(`document.querySelector('.group [role=status]:not(.value)').textContent`);
      assert.match(note, /look through the whole picture yourself/);
      assert.doesNotMatch(note, /\b(safe|all|everything)\b/i);
      await p.eval(`document.querySelector('select').value = 'mosaic'`);
      await p.click('#creds');
      assert.equal(await p.eval(`document.getElementById('removenotes').closest('label').hidden`), false, 'notes can be removed when the file has them');
      assert.match(await p.eval(`document.getElementById('removenotes').closest('label').textContent`), /Also remove speaker notes \(3\)/);
      await p.click('#removenotes');
      await p.click('#save');
      await p.waitFor(`window.__calls.some(c => c[0] === 'run_action')`);
      const a = (await p.calls('run_action'))[0][1].action;
      assert.equal(a.op, 'clean');
      assert.equal(a.remove_credentials, true);
      assert.equal(a.remove_notes, true);
      assert.equal(a.boxes.length, 1);
      assert.equal(a.boxes[0].style, 'mosaic');
      assert.deepEqual(a.boxes[0].rect, [0.6, 0.5, 0.2, 0.3]);
    },
  },
  {
    name: 'editor: Clean covers areas on the pages of a PDF, also where the word stands again, and whole lines when asked',
    path: `/editor.html?path=${encodeURIComponent(pdf)}&tool=clean`,
    size: [1000, 720],
    async run(p, assert) {
      const pick = `document.querySelector('select[aria-label=Page]')`;
      await p.waitFor(`${pick}?.options.length >= 3 && document.querySelector('#stage img').naturalWidth > 0`);
      await p.eval(`[...document.querySelectorAll('button')].find((b) => b.textContent === 'Add an area').click()`);
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box:not([hidden])').length`), 1);
      await p.waitFor(`document.body.textContent.includes('A covered word stands at 1 other place without a box.')`);
      await p.eval(`[...document.querySelectorAll('button')].find((b) => b.textContent === 'Cover them too').click()`);
      await p.waitFor(`!document.body.textContent.includes('A covered word stands')`);
      // the box on the second page is listed but not drawn on the first
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box').length`), 2);
      assert.equal(await p.eval(`document.querySelectorAll('.cover-box:not([hidden])').length`), 1);
      assert.match(await p.eval(`document.querySelector('.overview').textContent`), /on page 1.*on page 2/);
      await p.eval(`${pick}.value = '1', ${pick}.dispatchEvent(new Event('change'))`);
      assert.deepEqual(await p.eval(`[...document.querySelectorAll('.cover-box')].map((b) => b.hidden)`), [true, false]);
      assert.match(await p.eval(`document.body.textContent`), /Choose this when somebody could guess from a short list of names\. Otherwise the length of a covered word can still be estimated\./);
      assert.equal(await p.eval(`document.getElementById('wholelines').checked`), false);
      await p.click('#wholelines');
      await p.click('#save');
      await p.waitFor(`window.__calls.some(c => c[0] === 'run_action')`);
      const a = (await p.calls('run_action'))[0][1].action;
      assert.equal(a.op, 'clean');
      assert.deepEqual(a.boxes, []);
      assert.deepEqual(a.pages, [{ page: 0, rects: [[0.35, 0.4, 0.3, 0.2]] }, { page: 1, rects: [[0.1, 0.2, 0.15, 0.02]] }]);
      assert.equal(a.whole_lines, true);
    },
  },
  {
    name: 'editor: the switch for whole lines is there in Vietnamese',
    path: `/editor.html?path=${encodeURIComponent(pdf)}&tool=clean`,
    scn: { settings: { lang: 'vi' } },
    size: [1000, 720],
    async run(p, assert) {
      await p.waitFor(`document.body.textContent.includes('Che cả dòng')`);
      assert.match(await p.eval(`document.body.textContent`), /Nếu không, vẫn có thể ước lượng được độ dài của chữ đã che\./);
    },
  },
  {
    name: 'editor: page order saves a pages job',
    path: `/editor.html?path=${encodeURIComponent(pdf)}&tool=pages`,
    size: [900, 680],
    async run(p, assert) {
      await p.waitFor(`document.querySelectorAll('#stage img').length >= 3`);
      await p.click('#save');
      await p.waitFor(`window.__calls.some(c => c[0] === 'run_action')`);
      assert.equal((await p.calls('run_action'))[0][1].action.op, 'pages');
    },
  },
  // --- axe-core on every window -----------------------------------------------------------
  {
    name: 'axe: the wheel has no serious accessibility problems',
    path: '/overlay.html',
    size: [560, 560],
    async run(p, assert) {
      await show(p, files3);
      await p.waitFor(`document.querySelector('#wheel.open')`);
      await p.sleep(300);
      assert.deepEqual(await axeIssues(p), []);
      assert.ok(await p.eval(`typeof axe === 'object' && axe.version`), 'axe ran');
    },
  },
  ...[
    ['the main window', '/hub.html'],
    ['the shelf', '/shelf.html'],
    ['the progress card', '/toast.html'],
    ['quick look', `/peek.html?path=${encodeURIComponent('C:\\samples\\data.json')}`],
    ['the picture editor', `/editor.html?path=${encodeURIComponent(png)}&tool=crop`],
    ['the Clean window', `/editor.html?path=${encodeURIComponent(png)}&tool=clean`],
    ['the Clean window of a PDF', `/editor.html?path=${encodeURIComponent(pdf)}&tool=clean`],
    ['the PDF page editor', `/editor.html?path=${encodeURIComponent(pdf)}&tool=pages`],
  ].map(([what, path]) => ({
    name: `axe: ${what} has no serious accessibility problems`,
    path,
    size: [900, 680],
    async run(p, assert) {
      await p.sleep(600);
      assert.deepEqual(await axeIssues(p), []);
    },
  })),
];
