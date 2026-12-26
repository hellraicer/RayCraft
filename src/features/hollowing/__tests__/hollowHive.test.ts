import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import {
  buildApplyHollowOptions,
  hiveDeferredToPunch,
  hiveNoticeApplies,
  hiveScaleIsUniform,
  hollowSettingsFromModifier,
  HIVE_CELL_MM,
  HIVE_WALL_MM,
} from '../hollowApplyOptions';
import { serializeHollowingModifier } from '../hollowingSerialize';
import { hiveOutcomeMessage, hiveUnevenScaleMessage } from '../hollowingMessages';
import {
  clearHivePendingForPunch,
  markHivePendingForPunch,
  punchesThroughHive,
  takeHivePendingForPunch,
} from '@/features/hole-punching/rehollowPunchSource';
import type { ModelHollowingModifier } from '@/features/mesh-modifiers/types';

const box = () => {
  const geometry = new THREE.BoxGeometry(40, 40, 40);
  geometry.computeBoundingBox();
  return geometry;
};

const modifier: ModelHollowingModifier = {
  enabled: true,
  bakedIntoGeometry: true,
  mode: 'cavity',
  voxelSizeMm: 0.65,
  shellThicknessMm: 2,
  openFace: 'z_max',
};

const transform = (scale = 1) => ({ scale: new THREE.Vector3(scale, scale, scale), rotation: new THREE.Euler() });
const identity = (text: { message?: string } | string) => (typeof text === 'string' ? text : text.message ?? '');

test('a modifier without the hive field hollows and serializes as before', () => {
  const options = buildApplyHollowOptions(hollowSettingsFromModifier(modifier), box(), transform(), []);
  assert.equal('hive' in options, false);
  assert.equal(serializeHollowingModifier(modifier).includes('hive'), false);
  assert.equal(
    serializeHollowingModifier({ ...modifier, hiveEnabled: false }),
    serializeHollowingModifier(modifier),
  );
  assert.equal(punchesThroughHive(modifier), false);
});

test('the hive goes to the native side in model millimetres', () => {
  const options = buildApplyHollowOptions(
    hollowSettingsFromModifier({ ...modifier, hiveEnabled: true }),
    box(),
    transform(2),
    [],
  );
  assert.deepEqual(options.hive, { cellMm: HIVE_CELL_MM / 2, wallMm: HIVE_WALL_MM / 2 });
});

test('an open face added after the hive still asks the native side, which refuses it', () => {
  const options = buildApplyHollowOptions(
    hollowSettingsFromModifier({ ...modifier, hiveEnabled: true, mode: 'shell_open_face' }),
    box(),
    transform(),
    [],
  );
  assert.equal(options.mode, 'shell_open_face');
  assert.ok(options.hive, 'the request reaches hive_stage, which answers blocked_open_face');
});

test('only an applied cavity hollowing with hive punches through the hive', () => {
  assert.equal(punchesThroughHive({ ...modifier, hiveEnabled: true }), true);
  assert.equal(punchesThroughHive({ ...modifier, hiveEnabled: true, mode: 'shell_open_face' }), false);
  assert.equal(punchesThroughHive({ ...modifier, hiveEnabled: true, mode: 'infill' }), false);
  assert.equal(punchesThroughHive({ ...modifier, hiveEnabled: true, bakedIntoGeometry: false }), false);
});

// Codex R8 4: the hollowing defers its hive to the re-punch; only that punch may store hiveEnabled.
test('a hive deferred to the re-punch is taken once and can be withdrawn', () => {
  assert.equal(punchesThroughHive(modifier, true), true, 'pending hive routes the punch through the hive');
  assert.equal(punchesThroughHive({ ...modifier, mode: 'infill' }, true), false);
  markHivePendingForPunch('m1');
  assert.equal(takeHivePendingForPunch('m2'), false);
  assert.equal(takeHivePendingForPunch('m1'), true);
  assert.equal(takeHivePendingForPunch('m1'), false, 'taken once');
  markHivePendingForPunch('m1');
  clearHivePendingForPunch('m1');
  assert.equal(takeHivePendingForPunch('m1'), false, 'a cancelled re-punch leaves no hive behind');
});

test('the user is told when the hive was left out', () => {
  assert.equal(hiveOutcomeMessage({ status: 'applied' }, identity), null);
  assert.equal(hiveOutcomeMessage(undefined, identity), null);
  assert.match(hiveOutcomeMessage({ status: 'blocked_open_face' }, identity) ?? '', /without hive/);
  assert.match(hiveOutcomeMessage({ status: 'failed' }, identity) ?? '', /without hive/);
});

test('an unevenly scaled model gets no hive, and nothing else changes for it', () => {
  const uneven = { scale: new THREE.Vector3(1, 1, 2), rotation: new THREE.Euler() };
  const withHive = buildApplyHollowOptions(hollowSettingsFromModifier({ ...modifier, hiveEnabled: true }), box(), uneven, []);
  const without = buildApplyHollowOptions(hollowSettingsFromModifier(modifier), box(), uneven, []);
  assert.equal('hive' in withHive, false);
  assert.deepEqual(withHive, without);
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(2, 2, 2)), true);
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(-2, 2, 2)), true, 'a mirror keeps the walls');
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(1, 1, 1.00001)), true);
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(1, 1, 1.01)), false);
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(1, 0, 1)), false);
  assert.equal(hiveScaleIsUniform(new THREE.Vector3(1, Number.NaN, 1)), false);
  assert.match(hiveUnevenScaleMessage(identity), /evenly scaled/);
});

test('the hive notice belongs to the applied result, not only to the model', () => {
  const key = { modelId: 'm', sourcePositionsBase64: 'src', polygonCount: 10 };
  const hollowing = { ...modifier, hiveEnabled: true, sourcePositionsBase64: 'src' };
  assert.equal(hiveNoticeApplies(key, { id: 'm', polygonCount: 10, hollowing }), true);
  assert.equal(hiveNoticeApplies(key, { id: 'other', polygonCount: 10, hollowing }), false);
  assert.equal(hiveNoticeApplies(key, { id: 'm', polygonCount: 10, hollowing: undefined }), false, 'removed');
  assert.equal(hiveNoticeApplies(key, { id: 'm', polygonCount: 10, hollowing: { ...hollowing, bakedIntoGeometry: false } }), false, 'undone to the draft');
  assert.equal(hiveNoticeApplies(key, { id: 'm', polygonCount: 12, hollowing }), false, 'another result');
  assert.equal(hiveNoticeApplies(key, { id: 'm', polygonCount: 10, hollowing: { ...hollowing, sourcePositionsBase64: 'x' } }), false);
  assert.equal(hiveNoticeApplies(key, null), false);
});
test('with holes already in the source, Apply leaves the hive to the re-punch step', () => {
  const one = new THREE.Vector3(1, 1, 1);
  assert.equal(hiveDeferredToPunch(true, { mode: 'cavity', hiveEnabled: true }, one), true);
  assert.equal(hiveDeferredToPunch(false, { mode: 'cavity', hiveEnabled: true }, one), false);
  assert.equal(hiveDeferredToPunch(true, { mode: 'cavity', hiveEnabled: undefined }, one), false);
  assert.equal(hiveDeferredToPunch(true, { mode: 'shell_open_face', hiveEnabled: true }, one), false);
  assert.equal(hiveDeferredToPunch(true, { mode: 'cavity', hiveEnabled: true }, new THREE.Vector3(1, 2, 1)), false);
});