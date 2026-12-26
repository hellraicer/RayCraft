import * as THREE from 'three';
import type { HollowingPanelState } from './HollowingPanel';
import type { ModelHollowingModifier } from '@/features/mesh-modifiers/types';
import {
  computeVoxelResolution,
  getUniformScaleFactorForThickness,
  worldMmToLocalMm,
} from '@/utils/geometryScaling';
import { quaternionFromGlobalEuler } from '@/utils/rotation';
import type { HollowOptions } from '@/utils/meshHollowing';

export type HollowApplySettings = Pick<
  HollowingPanelState,
  'mode' | 'voxelSizeMm' | 'shellThicknessMm' | 'infillMode' | 'infillCellMm' | 'infillBeamRadiusMm' | 'openFace' | 'hiveEnabled'
>;

/** Hive cell size and wall (world mm). The hive step skips ceilings no wider than one cell. */
export const HIVE_CELL_MM = 12;
export const HIVE_WALL_MM = 0.8;

/** Largest relative difference between the scale axes that still counts as even scaling. */
const HIVE_UNIFORM_SCALE_TOLERANCE = 1e-4;

/**
 * Whether the hive may be used at this scale. The hive is computed in the model's local space
 * with one scale factor, so on an unevenly scaled model its walls would come out thinner than
 * set along the stretched axes. Hive is off there (with a message) rather than wrong.
 */
export function hiveScaleIsUniform(scale: { x: number; y: number; z: number }): boolean {
  const axes = [Math.abs(scale.x), Math.abs(scale.y), Math.abs(scale.z)];
  if (!axes.every((v) => Number.isFinite(v) && v > 0)) return false;
  const lo = Math.min(...axes);
  const hi = Math.max(...axes);
  return (hi - lo) / hi <= HIVE_UNIFORM_SCALE_TOLERANCE;
}

/**
 * Whether Apply leaves the hive to the re-punch step that follows: holes are already in the
 * source, and only that step stands the hive with clearances in front of them. Apply itself then
 * hollows without hive, so neither its result (on undo) nor a failed re-punch has cell walls in
 * front of a hole.
 */
export function hiveDeferredToPunch(
  holesAlreadyInSource: boolean,
  settings: Pick<HollowApplySettings, 'mode' | 'hiveEnabled'>,
  scale: { x: number; y: number; z: number },
): boolean {
  return holesAlreadyInSource && Boolean(settings.hiveEnabled) && settings.mode === 'cavity' && hiveScaleIsUniform(scale);
}

/**
 * What a hive notice belongs to: the model, the source it was hollowed from and the resulting
 * mesh. Removing the hollowing or undoing it changes one of them, so the notice goes away.
 */
export type HiveNoticeKey = { modelId: string; sourcePositionsBase64: string | undefined; polygonCount: number };

export function hiveNoticeApplies(
  key: HiveNoticeKey,
  model: { id: string; polygonCount?: number; hollowing: ModelHollowingModifier | null | undefined } | null | undefined,
): boolean {
  if (!model || model.id !== key.modelId) return false;
  const hollowing = model.hollowing;
  if (!hollowing?.enabled || !hollowing.bakedIntoGeometry || !hollowing.hiveEnabled) return false;
  return hollowing.sourcePositionsBase64 === key.sourcePositionsBase64 && model.polygonCount === key.polygonCount;
}

/** The settings an applied hollowing was made with, as Apply takes them from the panel. */
export function hollowSettingsFromModifier(hollowing: ModelHollowingModifier): HollowApplySettings {
  return {
    mode: hollowing.mode,
    voxelSizeMm: hollowing.voxelSizeMm,
    shellThicknessMm: hollowing.shellThicknessMm,
    infillMode: hollowing.infillMode ?? 'lattice',
    infillCellMm: hollowing.infillCellMm ?? 4.2426,
    infillBeamRadiusMm: hollowing.infillBeamRadiusMm ?? 0.35,
    openFace: hollowing.openFace,
    hiveEnabled: hollowing.hiveEnabled,
  };
}

/**
 * The options Apply hollows with: world-millimetre settings turned into the model's local
 * space, the voxel grid sized on the source, and the scene rotation for the grid. Shared by
 * Apply and by re-hollowing before holes are punched again, so both hollow the same way.
 */
export function buildApplyHollowOptions(
  settings: HollowApplySettings,
  sourceGeometry: THREE.BufferGeometry,
  transform: { scale: THREE.Vector3; rotation: THREE.Euler },
  blockedVoxelIndices: number[],
): HollowOptions {
  const shellScaleFactor = getUniformScaleFactorForThickness(transform.scale);
  const bbox = sourceGeometry.boundingBox ?? new THREE.Box3().setFromBufferAttribute(
    sourceGeometry.getAttribute('position') as THREE.BufferAttribute,
  );
  const bboxSize = bbox.getSize(new THREE.Vector3());
  const maxExtent = Math.max(bboxSize.x, bboxSize.y, bboxSize.z);
  const applyQuat = quaternionFromGlobalEuler(transform.rotation);
  return {
    mode: settings.mode,
    voxelResolution: computeVoxelResolution(worldMmToLocalMm(settings.voxelSizeMm, shellScaleFactor), maxExtent),
    shellThicknessMm: worldMmToLocalMm(settings.shellThicknessMm, shellScaleFactor),
    blockedVoxelIndices,
    infillMode: settings.infillMode,
    infillCellMm: worldMmToLocalMm(settings.infillCellMm, shellScaleFactor),
    infillBeamRadiusMm: worldMmToLocalMm(settings.infillBeamRadiusMm, shellScaleFactor),
    openFace: settings.openFace,
    drainHoles: [],
    previewCavityOnly: false,
    smoothInternalSurfaces: true,
    internalChamferPasses: 2,
    rotationQuat: [applyQuat.x, applyQuat.y, applyQuat.z, applyQuat.w],
    // Sent in every mode: the native side refuses it outside the cavity mode and says so.
    // Not on an unevenly scaled model (see hiveScaleIsUniform); the caller says so.
    ...(settings.hiveEnabled && hiveScaleIsUniform(transform.scale)
      ? { hive: { cellMm: worldMmToLocalMm(HIVE_CELL_MM, shellScaleFactor), wallMm: worldMmToLocalMm(HIVE_WALL_MM, shellScaleFactor) } }
      : {}),
  };
}
