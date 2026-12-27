import assert from 'node:assert/strict';
import test from 'node:test';
import { placeMenuVertically } from '@/utils/verticalMenuPlacement';

const base = { triggerTop: 400, triggerBottom: 436, viewportHeight: 677 };

test('opens below when there is room', () => {
  assert.deepEqual(placeMenuVertically({ ...base, menuHeight: 100 }), { placement: 'below', top: 442 });
});

test('flips above when only the top has room', () => {
  assert.deepEqual(placeMenuVertically({ ...base, menuHeight: 250 }), { placement: 'above', top: 144 });
});

test('caps the height on the larger side when neither fits', () => {
  assert.deepEqual(placeMenuVertically({ ...base, menuHeight: 900 }), { placement: 'above', top: 8, maxHeight: 386 });
  assert.deepEqual(
    placeMenuVertically({ triggerTop: 20, triggerBottom: 56, viewportHeight: 300, menuHeight: 900 }),
    { placement: 'below', top: 62, maxHeight: 230 },
  );
});
