import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { fixFor, runFix } from './fixes.js';
import { pic } from './pics.js';
import { addView, choice, h, head, key, name, shared } from './ui.js';
import { ago, doneTitle } from './words.js';

// Everything Rotae did, newest first, kept across restarts. Failures show what went wrong,
// why, and a button for the fix; successes show the files they made.

const SEEN = 'rotae.seen'; // newest job id the user has looked at
let history = [];
let filter = 'all';
let first = true; // the list is not there yet when the window opens right on this page

const failed = (r) => r.state === 'error' || r.state === 'partial';
const unseen = () => history.filter((r) => failed(r) && r.id > Number(localStorage.getItem(SEEN) || 0)).length;

async function load() {
  history = await invoke('get_history').catch(() => []);
  shared.nav?.();
  // redrawing marks every failure as seen: only do that while someone is looking at the list,
  // or a failure that arrives while the window is hidden would never light up the badge
  const opening = first;
  first = false;
  if (shared.view?.() !== 'activity' || (!opening && (document.hidden || !document.hasFocus()))) return;
  const main = document.getElementById('main');
  // a download or a fix in progress would be reset by a redraw: the next click or tab redraws anyway
  if (main?.querySelector('button[data-busy]')) return;
  const top = main?.scrollTop || 0;
  shared.show('activity');
  requestAnimationFrame(() => main && (main.scrollTop = top));
}

/** Why a job failed and what can be done about it. */
function why(r) {
  const fix = fixFor(r.error);
  const how = h('p', {}, fix.how);
  const say = (e) => (how.textContent = String(e));
  const keys = h('div', { class: 'keys' });
  if (fix.action) {
    const b = key(fix.action.label, async () => {
      b.disabled = true;
      b.dataset.busy = '1';
      if (fix.action.kind === 'addon') b.textContent = 'Downloading…';
      try {
        await runFix(fix.action, invoke, `${r.title}: ${r.error}`);
        if (fix.action.kind === 'addon') b.textContent = 'Installed';
        else b.disabled = false;
      } catch (e) {
        b.disabled = false;
        b.textContent = fix.action.label;
        say(e);
      } finally {
        delete b.dataset.busy;
      }
    }, 'ink');
    keys.append(b);
  }
  if (r.action) keys.append(key('Try again', () => invoke('run_action', { paths: r.files, action: r.action, title: r.title }).catch(say)));
  if (fix.action?.kind !== 'report') keys.append(key('Report', () => invoke('report_bug', { context: `${r.title}: ${r.error}` }).catch(say)));
  return h('div', { class: 'why' }, h('p', {}, h('b', {}, fix.why)), how, h('p', { class: 'code', translate: 'no' }, r.error), keys);
}

const names = (list) => `${list.slice(0, 3).map(name).join(', ')}${list.length > 3 ? ` +${list.length - 3}` : ''}`;

function job(r) {
  const bad = failed(r);
  const made = r.outputs[0];
  return h(
    'article',
    { class: `job${bad ? ' failed' : ''}` },
    pic(made || r.files[0] || '', 200),
    h(
      'div',
      {},
      h('h3', {}, h('span', {}, bad ? r.title : doneTitle(r.title)), bad && ', ', bad && h('span', {}, r.state === 'partial' ? 'partly failed' : 'failed')),
      h('p', { title: [...r.files, ...r.outputs].join('\n'), translate: 'no' }, names(made ? r.outputs : r.files)),
      h('p', {}, h('span', {}, ago(r.time)), r.note && ' · ', r.note && h('span', {}, r.note)),
    ),
    h(
      'div',
      { class: 'keys' },
      made && key('Use again', () => ((shared.files = r.outputs), shared.show('actions'))),
      made && key('Show', () => invoke('reveal', { path: made }).catch(() => {})),
    ),
    bad && r.error && why(r),
  );
}

addView({
  id: 'activity',
  label: 'Activity',
  order: 5,
  badge: unseen,
  render(root) {
    // opening the list counts as having seen every failure in it
    if (history[0]) localStorage.setItem(SEEN, String(history[0].id));
    shared.nav?.();
    const list = history.filter((r) => filter === 'all' || (filter === 'failed' ? failed(r) : !failed(r)));
    root.append(
      head('Activity', choice([['all', 'All'], ['failed', 'Failed'], ['done', 'Done']], filter, (v) => ((filter = v), shared.show('activity')), 'Filter')),
      ...list.slice(0, 100).map(job),
      !list.length && h('p', { class: 'lead' }, filter === 'failed' ? 'No failures.' : 'Nothing yet. Drag a file and hold Shift.'),
      history.length > 0 && key('Clear list', () => invoke('clear_history').then(load)),
    );
  },
});

listen('history', load);
addEventListener('focus', () => shared.view?.() === 'activity' && load());
load();
