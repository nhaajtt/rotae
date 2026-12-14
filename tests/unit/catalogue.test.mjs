// The actions the wheel offers for one file of each type, as the Rust tests run them on real samples
// (src-tauri/src/engines/catalogue_tests.rs reads golden/catalogue.json).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { golden, memoryStorage } from './golden.mjs';

globalThis.localStorage = memoryStorage();
const { menuFor, flatActions } = await import('../../src/menu.js');

const TYPES = ['png', 'jpg', 'gif', 'svg', 'mp4', 'mp3', 'wav', 'pdf', 'txt', 'md', 'json', 'csv', 'html', 'yaml', 'xml', 'docx', 'xlsx', 'zip', 'exe', 'bin'];

test('the catalogue of actions per file type', () => {
  localStorage.clear();
  const out = {};
  for (const ext of TYPES) {
    const seen = new Map();
    for (const a of flatActions(menuFor([`a.${ext}`], []).all)) if (a.action) seen.set(JSON.stringify(a.action), a.action);
    out[ext] = [...seen.values()];
    assert.ok(out[ext].length > 0, `${ext} has actions`);
  }
  golden('catalogue', out);
});
