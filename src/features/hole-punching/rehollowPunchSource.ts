import * as THREE from 'three';
import type { ModelHollowingModifier } from '@/features/mesh-modifiers/types';
import { getRotationQuatTuple, resolveBlockedVoxelValidity } from '@/features/mesh-modifiers/hollowingGrid';
import { buildApplyHollowOptions, hollowSettingsFromModifier } from '@/features/hollowing/hollowApplyOptions';
import { hollowFromGeometry, type HiveStageReport, type HivePunchSpec } from '@/utils/meshHollowing';

export type RehollowOutcome =
  | { kind: 'ok'; geometry: THREE.BufferGeometry }
  | { kind: 'unavailable' }
  | { kind: 'failed'; reason: string };

/**
 * Hollows the solid from before punching again, with the settings the applied hollowing was
 * made with, so changed holes can be punched into a hollowed body without the old ones. The
 * caller owns `source`; the returned geometry is new.
 */
export async function rehollowPrePunchSource(
  source: THREE.BufferGeometry,
  hollowing: ModelHollowingModifier,
  transform: { scale: THREE.Vector3; rotation: THREE.Euler },
): Promise<RehollowOutcome> {
  const blocked = hollowing.blockedVoxelIndices ?? [];
  const blockedValid = blocked.length === 0
    || resolveBlockedVoxelValidity(hollowing, getRotationQuatTuple(transform.rotation)) !== 'stale';
  const options = buildApplyHollowOptions(
    hollowSettingsFromModifier(hollowing),
    source,
    transform,
    blockedValid ? blocked : [],
  );
  let result: Awaited<ReturnType<typeof hollowFromGeometry>>;
  try {
    result = await hollowFromGeometry(source, options);
  } catch (error) {
    return { kind: 'failed', reason: error instanceof Error ? error.message : String(error) };
  }
  if (!result) return { kind: 'unavailable' };
  if (result.report && 'removedVoxels' in result.report && result.report.removedVoxels === 0) {
    return { kind: 'failed', reason: 'no voxels removed' };
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(result.positions, 3));
  geometry.computeVertexNormals();
  geometry.computeBoundingBox();
  geometry.computeBoundingSphere();
  return { kind: 'ok', geometry };
}

/**
 * Whether holes in this model are punched by the hive step: an applied cavity hollowing with hive,
 * or one whose Apply left the hive to the re-punch that follows (`hivePending`).
 */
export function punchesThroughHive(hollowing: ModelHollowingModifier | null | undefined, hivePending = false): boolean {
  return Boolean(hollowing?.enabled && hollowing.bakedIntoGeometry && (hollowing.hiveEnabled || hivePending) && hollowing.mode === 'cavity');
}

// Models whose Apply hollowed without hive because holes were already in the source: the
// re-punch that follows builds the hive and only then records it, so undoing or losing that
// step leaves a model recorded as it is, without hive.
const hivePendingForPunch = new Set<string>();

export function markHivePendingForPunch(modelId: string): void {
  hivePendingForPunch.add(modelId);
}

export function clearHivePendingForPunch(modelId: string): void {
  hivePendingForPunch.delete(modelId);
}

/** Whether the hive is pending for this model's next punch; the mark is used up. */
export function takeHivePendingForPunch(modelId: string): boolean {
  return hivePendingForPunch.delete(modelId);
}

export type HivePunchOutcome =
  | { kind: 'ok'; geometry: THREE.BufferGeometry; prePunch: THREE.BufferGeometry; hive: HiveStageReport | undefined }
  | { kind: 'unavailable' }
  | { kind: 'failed'; reason: string };

/**
 * Hollows the solid from before punching again with the hive, then punches `punches` in the same
 * native call, so no cell wall stands in front of a hole and nothing the punch cuts off stays.
 * `punches` are in `solid`'s local space. Returns the punched body and the body before the
 * punch (the source for punching changed holes); the caller owns `solid` and both results.
 */
export async function rehollowAndPunchWithHive(
  solid: THREE.BufferGeometry,
  hollowing: ModelHollowingModifier,
  transform: { scale: THREE.Vector3; rotation: THREE.Euler },
  punches: HivePunchSpec[],
): Promise<HivePunchOutcome> {
  const blocked = hollowing.blockedVoxelIndices ?? [];
  const blockedValid = blocked.length === 0
    || resolveBlockedVoxelValidity(hollowing, getRotationQuatTuple(transform.rotation)) !== 'stale';
  const options = buildApplyHollowOptions(
    hollowSettingsFromModifier(hollowing),
    solid,
    transform,
    blockedValid ? blocked : [],
  );
  if (!options.hive) return { kind: 'failed', reason: 'hive is off' };
  options.hive = { ...options.hive, punches: { punches } };
  let result: Awaited<ReturnType<typeof hollowFromGeometry>>;
  try {
    result = await hollowFromGeometry(solid, options);
  } catch (error) {
    return { kind: 'failed', reason: error instanceof Error ? error.message : String(error) };
  }
  if (!result) return { kind: 'unavailable' };
  if (result.report && 'removedVoxels' in result.report && result.report.removedVoxels === 0) {
    return { kind: 'failed', reason: 'no voxels removed' };
  }
  const punch = result.report.hive?.punch;
  if (!result.prePunchPositions || !punch) return { kind: 'failed', reason: 'no punch result' };
  if (punch.punchCount > 0 && punch.outputTriangleCount === punch.sourceTriangleCount) {
    return { kind: 'failed', reason: 'the holes could not be punched' };
  }
  const toGeometry = (positions: Float32Array) => {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
    geometry.computeVertexNormals();
    geometry.computeBoundingBox();
    geometry.computeBoundingSphere();
    return geometry;
  };
  return {
    kind: 'ok',
    geometry: toGeometry(result.positions),
    prePunch: toGeometry(result.prePunchPositions),
    hive: result.report.hive,
  };
}