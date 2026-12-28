import assert from 'node:assert/strict';
import test from 'node:test';

import { decideAutosaveGate, resolveSceneAutosaveEnablement } from '../useSceneAutosave';

// Handtest beta.11 S5 (A1): right after a slice the app sits in the print view,
// automatic autosave is paused there, and the forced flush of the plugin guard
// was gated on the same flag. It wrote nothing and the guard warned
// "could not be secured" although autosave was on.

function forcedGate(enabled: boolean) {
  return decideAutosaveGate({
    enabled,
    desktop: true,
    suppressedUntil: 0,
    cooldownUntil: 0,
    now: 1_000,
    modelCount: 1,
    navigationBusy: false,
    forced: true,
    // The normal tick right after the slice already wrote this revision.
    revision: 3,
    lastPersistedRevision: 3,
  });
}

test('print view: automatic ticks pause, an explicit flush still writes', () => {
  const gates = resolveSceneAutosaveEnablement({ settingEnabled: true, slicingBusy: false, printingMode: true });
  assert.equal(gates.enabled, false);
  assert.equal(gates.flushEnabled, true);
  assert.deepEqual(forcedGate(gates.flushEnabled), { action: 'run' });
});

test('old wiring (flush gated on the paused flag) skipped the forced write: the false alarm', () => {
  const gates = resolveSceneAutosaveEnablement({ settingEnabled: true, slicingBusy: false, printingMode: true });
  assert.deepEqual(forcedGate(gates.enabled), { action: 'skip', reason: 'disabled', retainDirty: true });
});

test('counter-check: autosave switched off or a slice running never counts as writable', () => {
  const off = resolveSceneAutosaveEnablement({ settingEnabled: false, slicingBusy: false, printingMode: true });
  assert.deepEqual(off, { enabled: false, flushEnabled: false });
  assert.equal(forcedGate(off.flushEnabled).action, 'skip');
  const slicing = resolveSceneAutosaveEnablement({ settingEnabled: true, slicingBusy: true, printingMode: false });
  assert.deepEqual(slicing, { enabled: false, flushEnabled: false });
});

test('design view: unchanged behaviour', () => {
  assert.deepEqual(
    resolveSceneAutosaveEnablement({ settingEnabled: true, slicingBusy: false, printingMode: false }),
    { enabled: true, flushEnabled: true },
  );
});
