import type * as THREE from 'three';
import type { ModelMeshModifiers } from '@/features/mesh-modifiers/types';

type HolePunchBakeState = Pick<
  ModelMeshModifiers,
  | 'holePunchAppliedPlacements'
  | 'holePunchesBakedIntoGeometry'
  | 'holePunchSourcePositionsBase64'
  | 'holePunchSourcePositionCount'
  | 'holePunchesBakedOverHollowing'
>;

/** Holes that were cut into the hollowed body: they live only in the hollowed geometry. */
export function holesBakedOverHollowing(modifiers: ModelMeshModifiers | null | undefined): boolean {
  return modifiers?.holePunchesBakedIntoGeometry === true && modifiers.holePunchesBakedOverHollowing === true;
}

/** Whether the geometry a hollowing Apply starts from already has the baked holes in it. */
export function holesBakedIntoHollowingSource(modifiers: ModelMeshModifiers | null | undefined): boolean {
  return modifiers?.holePunchesBakedIntoGeometry === true && modifiers.holePunchesBakedOverHollowing !== true;
}

/**
 * Hole-punch fields once the hollowing is removed and its source restored. Holes cut before
 * hollowing are in that source and stay baked. Holes cut into the hollowed body are not: they
 * become drafts again, and the hole-punch source (the hollowed body) is dropped, or the next
 * punch would bring the removed hollowing back.
 */
export function holePunchStateAfterHollowingRemoved(
  modifiers: ModelMeshModifiers | null | undefined,
): HolePunchBakeState {
  if (holesBakedOverHollowing(modifiers)) {
    return {
      holePunchAppliedPlacements: [],
      holePunchesBakedIntoGeometry: false,
      holePunchSourcePositionsBase64: undefined,
      holePunchSourcePositionCount: undefined,
      holePunchesBakedOverHollowing: undefined,
    };
  }
  return {
    holePunchAppliedPlacements: modifiers?.holePunches ?? [],
    holePunchesBakedIntoGeometry: modifiers?.holePunchesBakedIntoGeometry === true,
    holePunchSourcePositionsBase64: modifiers?.holePunchSourcePositionsBase64,
    holePunchSourcePositionCount: modifiers?.holePunchSourcePositionCount,
    holePunchesBakedOverHollowing: undefined,
  };
}

/**
 * Whether a punch result's source is the hollowed body. A reused stored source keeps what it
 * was (true, false for a source from before the hollowing, or unknown); a source taken from the
 * current geometry is hollowed when the hollowing is baked.
 */
export function punchSourceIsHollowed(
  modifiers: ModelMeshModifiers | null | undefined,
  reusesStoredSource: boolean,
): boolean | undefined {
  if (reusesStoredSource) return modifiers?.holePunchesBakedOverHollowing;
  const hollowing = modifiers?.hollowing;
  return hollowing?.enabled === true && hollowing.bakedIntoGeometry === true ? true : undefined;
}

/**
 * Key for the stored punch source. Two snapshots of one model with the same vertex count
 * (say, a shell opened at Y Min and one opened at Y Max) must not share a key, or the backend
 * punches the one stored first, so the key carries a hash of the snapshot itself.
 */
export function holePunchSourceKey(modelId: string, positionCount: number, positionsBase64: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < positionsBase64.length; i += 1) {
    hash ^= positionsBase64.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `${modelId}::hole-source:${positionCount}:${positionsBase64.length}:${(hash >>> 0).toString(16)}`;
}

/** Enclosed volume of a closed triangle mesh (absolute, in the geometry's units cubed). */
export function geometryVolume(geometry: THREE.BufferGeometry): number {
  const position = geometry.getAttribute('position');
  if (!position) return 0;
  const index = geometry.getIndex();
  const count = index ? index.count : position.count;
  let sum = 0;
  for (let i = 0; i + 2 < count; i += 3) {
    const a = index ? index.getX(i) : i;
    const b = index ? index.getX(i + 1) : i + 1;
    const c = index ? index.getX(i + 2) : i + 2;
    const ax = position.getX(a); const ay = position.getY(a); const az = position.getZ(a);
    const bx = position.getX(b); const by = position.getY(b); const bz = position.getZ(b);
    const cx = position.getX(c); const cy = position.getY(c); const cz = position.getZ(c);
    sum += ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx);
  }
  return Math.abs(sum) / 6;
}

/** A hollowed body holds clearly less than the solid it came from; holes alone take little. */
const HOLLOWED_VOLUME_RATIO = 0.8;

/**
 * Whether restoring or punching the stored hole-punch source would drop the applied hollowing:
 * the source is the solid from before punching, and the hollowing was applied over the holes.
 * Known from `holePunchesBakedOverHollowing` (false); scenes saved before that field existed
 * are told by volume: the current, hollowed body holds clearly less than such a source.
 */
export function punchSourceLacksHollowing(
  modifiers: ModelMeshModifiers | null | undefined,
  source: THREE.BufferGeometry,
  current: THREE.BufferGeometry,
): boolean {
  const hollowing = modifiers?.hollowing;
  if (!hollowing?.enabled || !hollowing.bakedIntoGeometry) return false;
  const marker = modifiers?.holePunchesBakedOverHollowing;
  if (marker === true) return false;
  if (marker === false) return true;
  const sourceVolume = geometryVolume(source);
  return sourceVolume > 0 && geometryVolume(current) < sourceVolume * HOLLOWED_VOLUME_RATIO;
}
