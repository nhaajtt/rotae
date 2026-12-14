import assert from 'node:assert/strict';
import { test } from 'node:test';
const r = (b) => b.map((v) => Math.round(v * 1e6) / 1e6);
import { centred, describe, foundNote, kindOf, nudge, summary } from '../../src/boxes.js';

test('a box says what it looks like', () => {
  assert.equal(kindOf('', true), 'face');
  assert.equal(kindOf('Payment card number', false), 'text');
  assert.equal(kindOf('Payment QR code (bank account)', false), 'code');
  assert.equal(kindOf('', false), 'hand');
});

test('the overview counts each kind in plain words', () => {
  assert.equal(summary([]), 'no areas');
  assert.equal(summary([{ kind: 'face' }]), '1 face');
  assert.equal(summary([{ kind: 'face' }, { kind: 'face' }, { kind: 'text' }, { kind: 'hand' }]), '2 faces, 1 text and 1 area added by hand');
});

test('arrow keys move a box and Alt resizes it, never out of the picture', () => {
  assert.deepEqual(r(nudge([0.1, 0.1, 0.2, 0.2], 'ArrowRight')), [0.105, 0.1, 0.2, 0.2]);
  assert.deepEqual(nudge([0.8, 0.1, 0.2, 0.2], 'ArrowRight'), [0.8, 0.1, 0.2, 0.2]);
  assert.deepEqual(r(nudge([0.1, 0.1, 0.2, 0.2], 'ArrowDown', { resize: true, shift: true })), [0.1, 0.1, 0.2, 0.22]);
  assert.equal(r(nudge([0.9, 0.1, 0.1, 0.2], 'ArrowRight', { resize: true }))[2], 0.1);
  assert.equal(nudge([0.1, 0.1, 0.005, 0.2], 'ArrowLeft', { resize: true })[2], 0.005, 'never smaller than the least size');
  assert.deepEqual(nudge([0.1, 0.1, 0.2, 0.2], 'a'), [0.1, 0.1, 0.2, 0.2]);
});

test('the name read aloud has the kind, the place and the keys', () => {
  const t = describe('Face', [0.12, 0.3, 0.1, 0.15]);
  assert.match(t, /^Face, 12 percent from the left, 30 percent from the top, 10 by 15 percent\./);
  assert.match(t, /Delete removes it/);
});

test('the window never says safe or all, and always asks the person to look', () => {
  for (const boxes of [[], [{ kind: 'face' }], [{ kind: 'text' }, { kind: 'code' }]]) {
    for (const looked of [true, false]) {
      const t = foundNote(boxes, looked);
      assert.doesNotMatch(t, /\b(safe|all|every|everything|nothing left)\b/i, t);
      assert.match(t, /look through the whole picture yourself/);
    }
  }
  assert.ok(centred().every((v) => v > 0 && v < 1));
});
