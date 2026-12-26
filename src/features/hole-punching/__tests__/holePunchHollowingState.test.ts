import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import {
  geometryVolume,
  holePunchSourceKey,
  punchSourceLacksHollowing,
  holePunchStateAfterHollowingRemoved,
  holesBakedIntoHollowingSource,
  punchSourceIsHollowed,
} from '../holePunchHollowingState';
import type { ModelHolePunchPlacement, ModelMeshModifiers } from '@/features/mesh-modifiers/types';

const hole: ModelHolePunchPlacement = {
  id: 'h1', centerNorm: [0.5, 0, 0.5], radiusMm: 2, depthMm: 3, direction: [0, 1, 0],
};
const hollowing = {
  enabled: true, bakedIntoGeometry: true, mode: 'shell_open_face', voxelSizeMm: 0.65,
  shellThicknessMm: 2, openFace: 'y_min',
} as const;

// App test R7 (tests/r7_app 38-41): hollow (Y Min), punch, Remove Hollowing, hollow (Z Max),
// punch -> the punch restored the Y Min shell from the stale hole-punch source.
test('holes punched into the hollowed body become drafts when the hollowing is removed', () => {
  const punchedOverHollow: ModelMeshModifiers = {
    hollowing,
    holePunches: [hole],
    holePunchAppliedPlacements: [hole],
    holePunchesBakedIntoGeometry: true,
    holePunchSourcePositionsBase64: 'WU1JTi1TSEVMTA==',
    holePunchSourcePositionCount: 3,
    holePunchesBakedOverHollowing: true,
  };
  const after = holePunchStateAfterHollowingRemoved(punchedOverHollow);
  assert.equal(after.holePunchesBakedIntoGeometry, false);
  assert.deepEqual(after.holePunchAppliedPlacements, []);
  assert.equal(after.holePunchSourcePositionsBase64, undefined, 'the stale Y Min shell is dropped');
  assert.equal(after.holePunchSourcePositionCount, undefined);
  assert.equal(after.holePunchesBakedOverHollowing, undefined);

  // Re-applying the hollowing over such holes must not treat them as already in its source.
  assert.equal(holesBakedIntoHollowingSource(punchedOverHollow), false);
});

test('holes punched before hollowing stay baked when the hollowing is removed', () => {
  const punchedBeforeHollow: ModelMeshModifiers = {
    hollowing,
    holePunches: [hole],
    holePunchAppliedPlacements: [hole],
    holePunchesBakedIntoGeometry: true,
    holePunchSourcePositionsBase64: 'U09MSUQ=',
    holePunchSourcePositionCount: 3,
  };
  const after = holePunchStateAfterHollowingRemoved(punchedBeforeHollow);
  assert.equal(after.holePunchesBakedIntoGeometry, true);
  assert.deepEqual(after.holePunchAppliedPlacements, [hole]);
  assert.equal(after.holePunchSourcePositionsBase64, 'U09MSUQ=');
  assert.equal(holesBakedIntoHollowingSource(punchedBeforeHollow), true);
  assert.equal(holesBakedIntoHollowingSource({}), false);
});

test('a punch records whether its source is the hollowed body', () => {
  assert.equal(punchSourceIsHollowed({ hollowing }, false), true, 'fresh source from a hollowed body');
  assert.equal(punchSourceIsHollowed({ hollowing: { ...hollowing, bakedIntoGeometry: false } }, false), undefined);
  assert.equal(punchSourceIsHollowed({}, false), undefined, 'solid model');
  assert.equal(punchSourceIsHollowed({ hollowing }, true), undefined, 'a reused pre-hollow source stays as it was');
  assert.equal(punchSourceIsHollowed({ hollowing, holePunchesBakedOverHollowing: true }, true), true);
  assert.equal(punchSourceIsHollowed({ hollowing, holePunchesBakedOverHollowing: false }, true), false, 'a pre-hollow source stays marked');
});

test('stored punch sources with the same vertex count get different keys', () => {
  const a = holePunchSourceKey('m', 3, 'AAAAAAAAAAAA');
  const b = holePunchSourceKey('m', 3, 'AAAAAAAAAAAB');
  assert.notEqual(a, b);
  assert.equal(a, holePunchSourceKey('m', 3, 'AAAAAAAAAAAA'));
});

const box = (size: number) => new THREE.BoxGeometry(size, size, size).toNonIndexed();

test('the volume of a closed mesh', () => {
  assert.ok(Math.abs(geometryVolume(box(10)) - 1000) < 1e-6);
  assert.ok(Math.abs(geometryVolume(new THREE.BoxGeometry(2, 3, 4)) - 24) < 1e-6, 'indexed too');
});

test('restoring the stored source would drop the hollowing only for holes punched before it', () => {
  const solid = box(10);
  const hollowedBody = box(8); // 512 of 1000: clearly less than the solid
  const base = { hollowing, holePunchesBakedIntoGeometry: true } as ModelMeshModifiers;
  assert.equal(punchSourceLacksHollowing({ ...base, holePunchesBakedOverHollowing: false }, solid, hollowedBody), true);
  assert.equal(punchSourceLacksHollowing({ ...base, holePunchesBakedOverHollowing: true }, hollowedBody, hollowedBody), false);
  assert.equal(punchSourceLacksHollowing({ ...base, hollowing: undefined }, solid, hollowedBody), false, 'no hollowing');
  assert.equal(
    punchSourceLacksHollowing({ ...base, hollowing: { ...hollowing, bakedIntoGeometry: false } }, solid, hollowedBody),
    false,
    'a hollowing draft is not in the geometry',
  );
  // Scenes saved before the marker: told by volume.
  assert.equal(punchSourceLacksHollowing(base, solid, hollowedBody), true, 'legacy: solid source, hollowed body');
  assert.equal(punchSourceLacksHollowing(base, hollowedBody, box(7.9)), false, 'legacy: hollowed source, holes only');
});
