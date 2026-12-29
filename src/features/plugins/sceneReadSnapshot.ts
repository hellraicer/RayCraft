import * as THREE from 'three';

import type { MaterialProfile, PrinterProfile } from '@/features/profiles/profileStore';
import type { LoadedModel } from '@/features/scene/useSceneCollectionManager';
import type { PlateFrame, PlateOriginMode } from '@/features/scene/plates/plateLayout';
import { resolveModelPlateId } from '@/features/scene/plates/plateLayout';
import { resolveModelMeshModifiers } from '@/features/mesh-modifiers/meshModifierStore';
import { hasHollowingToBake } from '@/features/mesh-modifiers/unappliedModifiers';
import type { ModelMeshModifiers } from '@/features/mesh-modifiers/types';
import { ExportManager } from '@/features/export/logic/ExportManager';
import { assembleSliceJob, type AssembledSliceJob } from '@/features/slicing/sliceJobAssembly';
import { quaternionFromGlobalEuler } from '@/utils/rotation';

/**
 * The scene as `raycraft.sceneRead` v1 hands it to a plugin (`20_lesevertrag_v1.md`).
 *
 * Pure: the caller passes the live models, plates and profiles; nothing here reads
 * a store or the network. The host adds `type`, `id`, `contract`, `contractVersion`,
 * `appVersion`, `hostSessionId` and `sceneRevision` (`plugin_scene_bridge.rs`).
 *
 * Printer and resin values are the ones a slice of this scene would use: the slice
 * job is assembled with the slicer's own `assembleSliceJob` and its numbers read
 * back, rather than rebuilt here. A value without a source is `null`. File paths
 * and the printer's network settings are never part of the snapshot.
 */

export type SceneReadErrorCode = 'stale-revision' | 'unknown-model' | 'no-scene' | 'geometry-pending' | 'internal';

export class SceneReadError extends Error {
  constructor(readonly code: SceneReadErrorCode, message: string) {
    super(message);
    this.name = 'SceneReadError';
  }
}

type Vec2 = [number, number];
type Vec3 = [number, number, number];

export type SceneReadPlate = {
  plateId: string;
  index: number;
  offsetMm: Vec2;
  boundsMm: { min: Vec2; max: Vec2 };
};

export type SceneReadPrinter = {
  presetId: string | null;
  profileId: string | null;
  display: {
    resolutionX: number;
    resolutionY: number;
    mirrorX: boolean;
    mirrorY: boolean;
    outputFormat: string | null;
  };
  pixelSizeUm: { x: number; y: number };
  buildVolumeMm: { width: number | null; depth: number | null; height: number | null };
};

export type SceneReadResin = {
  profileId: string | null;
  name: string | null;
  brand: string | null;
  resinFamily: string | null;
  layerHeightMm: number | null;
  normalExposureSec: number | null;
  bottomExposureSec: number | null;
  bottomLayerCount: number | null;
  scaleCompensationPct: { x: number; y: number; z: number } | null;
  bottomToleranceMm: number | null;
  liftDistanceMm: number | null;
  liftSpeedMmMin: number | null;
  retractSpeedMmMin: number | null;
};

export type SceneReadModel = {
  modelId: string;
  name: string;
  visible: boolean;
  plateId: string | null;
  geometryRevision: number;
  vertexCount: number | null;
  triangleCount: number;
  geometryReduced: boolean;
  originalTriangleCount: number;
  unbakedModifiers: boolean;
  resinProfileId: string | null;
  transform: {
    positionMm: Vec3;
    rotationRad: Vec3;
    rotationConvention: 'extrinsic-xyz';
    scale: Vec3;
    centerOffsetMm: Vec3;
    modelToWorld: number[];
    matrixOrder: 'column-major';
    mirrored: boolean;
  };
  analysis: null;
};

/** `sceneReadResult` without the fields the host fills in. */
export type SceneReadBody = {
  units: 'mm';
  coordinateSystem: 'right-handed-z-up';
  axes: { x: 'right'; y: 'back'; z: 'up' };
  plateOriginMode: PlateOriginMode;
  plates: SceneReadPlate[];
  printer: SceneReadPrinter;
  resin: SceneReadResin;
  supports: { includedInMesh: false };
  models: SceneReadModel[];
};

/**
 * Per-model `geometryRevision`: starts at 1 and counts up whenever the model's
 * geometry signature changes. Like the host's `sceneRevision` it restarts with
 * the program, which is why plugins compare it only with `hostSessionId`.
 */
export class GeometryRevisionCounter {
  private readonly seen = new Map<string, { signature: string; revision: number }>();

  observe(modelId: string, signature: string): number {
    const known = this.seen.get(modelId);
    if (known && known.signature === signature) return known.revision;
    const revision = (known?.revision ?? 0) + 1;
    this.seen.set(modelId, { signature, revision });
    return revision;
  }
}

export type SceneReadInputs = {
  models: readonly LoadedModel[];
  plateFrames: readonly PlateFrame[];
  plateOriginMode: PlateOriginMode;
  /** As `getActivePrinterProfile` returns it (build volume resolved). */
  printerProfile: PrinterProfile | null;
  /** As `getActiveMaterialProfile` returns it (per-format settings applied). */
  materialProfile: MaterialProfile | null;
  /** True while an import or a geometry swap is still running. */
  geometryPending?: boolean;
  revisions: GeometryRevisionCounter;
  /** Defaults to the store the slicer reads (`resolveModelMeshModifiers`). */
  meshModifiersOf?: (model: LoadedModel) => ModelMeshModifiers | undefined;
  /** Defaults to `ExportManager.computeModelGeometrySignature`. */
  geometrySignatureOf?: (model: LoadedModel) => string;
};

export type SceneReadSnapshot = {
  scene: SceneReadBody;
  /** Same scene, same fingerprint; compared by the host, never interpreted. */
  fingerprint: string;
};

function finiteOrNull(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function positiveOrNull(value: unknown): number | null {
  const number = finiteOrNull(value);
  return number !== null && number > 0 ? number : null;
}

function textOrNull(value: unknown): string | null {
  return typeof value === 'string' && value.trim().length > 0 ? value : null;
}

/** The slice job for this printer and resin, or `null` when it cannot be built. */
function assembleProbeJob(printer: PrinterProfile, material: MaterialProfile): AssembledSliceJob | null {
  try {
    return assembleSliceJob({
      printerProfile: printer,
      materialProfile: material,
      scene: { totalLayers: 1, tallestObjectHeightMm: 1, models: [] },
      createdAt: new Date(0),
    });
  } catch {
    return null;
  }
}

function jobMaterial(job: AssembledSliceJob | null): Record<string, unknown> | null {
  if (!job) return null;
  try {
    const material = (JSON.parse(job.metadataJson) as { material?: unknown }).material;
    return material && typeof material === 'object' ? material as Record<string, unknown> : null;
  } catch {
    return null;
  }
}

function describePrinter(printer: PrinterProfile, job: AssembledSliceJob | null): SceneReadPrinter {
  const resolutionX = Math.max(0, Math.round(Number(printer.display.resolutionX) || 0));
  const resolutionY = Math.max(0, Math.round(Number(printer.display.resolutionY) || 0));
  const width = positiveOrNull(printer.buildVolumeMm?.width);
  const depth = positiveOrNull(printer.buildVolumeMm?.depth);
  // The slicer lays the build width over the panel's source pixels, so this is the
  // pixel pitch a slice has. A declared pixel size is the fallback.
  const derivedX = width !== null && resolutionX > 0 ? (width * 1000) / resolutionX : null;
  const derivedY = depth !== null && resolutionY > 0 ? (depth * 1000) / resolutionY : null;
  const pixelX = derivedX ?? positiveOrNull(printer.pixelSize?.x);
  const pixelY = derivedY ?? positiveOrNull(printer.pixelSize?.y);
  if (pixelX === null || pixelY === null) {
    throw new SceneReadError('internal', 'the printer profile has no usable pixel size');
  }
  return {
    presetId: textOrNull(printer.officialPresetId),
    profileId: textOrNull(printer.id),
    display: {
      resolutionX,
      resolutionY,
      mirrorX: job ? job.mirrorX : printer.display.mirrorX === true,
      mirrorY: job ? job.mirrorY : printer.display.mirrorY === true,
      outputFormat: textOrNull(printer.display.outputFormat),
    },
    pixelSizeUm: { x: pixelX, y: pixelY },
    buildVolumeMm: { width, depth, height: positiveOrNull(printer.buildVolumeMm?.height) },
  };
}

const NO_RESIN: SceneReadResin = {
  profileId: null,
  name: null,
  brand: null,
  resinFamily: null,
  layerHeightMm: null,
  normalExposureSec: null,
  bottomExposureSec: null,
  bottomLayerCount: null,
  scaleCompensationPct: null,
  bottomToleranceMm: null,
  liftDistanceMm: null,
  liftSpeedMmMin: null,
  retractSpeedMmMin: null,
};

function describeResin(material: MaterialProfile | null, job: AssembledSliceJob | null): SceneReadResin {
  if (!material) return { ...NO_RESIN };
  // `material.*` in the job metadata is what the encoders read: the profile with its
  // per-format settings, or a format plugin's own values.
  const sliced = jobMaterial(job);
  const pick = (key: keyof MaterialProfile): number | null => (
    finiteOrNull(sliced?.[key]) ?? finiteOrNull(material[key])
  );
  const bottomLayerCount = pick('bottomLayerCount');
  return {
    profileId: textOrNull(material.id),
    name: textOrNull(material.name),
    brand: textOrNull(material.brand),
    resinFamily: textOrNull(material.resinFamily),
    layerHeightMm: job ? job.layerHeightMm : positiveOrNull(material.layerHeightMm),
    normalExposureSec: pick('normalExposureSec'),
    bottomExposureSec: pick('bottomExposureSec'),
    bottomLayerCount: bottomLayerCount === null ? null : Math.max(0, Math.round(bottomLayerCount)),
    // What the slicer applies; without a job it is unknown whether it would.
    scaleCompensationPct: job ? (job.scaleCompensationPct ?? { x: 0, y: 0, z: 0 }) : null,
    bottomToleranceMm: job ? (job.bottomToleranceMm ?? 0) : null,
    liftDistanceMm: pick('liftDistanceMm'),
    liftSpeedMmMin: pick('liftSpeedMmMin'),
    retractSpeedMmMin: pick('retractSpeedMmMin'),
  };
}

function describePlates(frames: readonly PlateFrame[]): SceneReadPlate[] {
  return frames.map((frame) => ({
    plateId: frame.id,
    index: frame.index,
    offsetMm: [frame.dxMm, frame.dyMm],
    boundsMm: { min: [frame.minX, frame.minY], max: [frame.maxX, frame.maxY] },
  }));
}

/** `T · Rz·Ry·Rx · S · (v − centerOffset)`, as the slicer composes it. */
export function modelToWorldMatrix(model: Pick<LoadedModel, 'transform' | 'geometry'>): THREE.Matrix4 {
  const { position, rotation, scale } = model.transform;
  const center = model.geometry.center;
  const placed = new THREE.Matrix4().compose(position, quaternionFromGlobalEuler(rotation), scale);
  return placed.multiply(new THREE.Matrix4().makeTranslation(-center.x, -center.y, -center.z));
}

function triangleCountOf(geometry: THREE.BufferGeometry): number {
  const index = geometry.getIndex();
  if (index) return Math.floor(index.count / 3);
  const position = geometry.getAttribute('position');
  return position ? Math.floor(position.count / 3) : 0;
}

function describeModel(
  model: LoadedModel,
  frames: readonly PlateFrame[],
  revision: number,
  modifiers: ModelMeshModifiers | undefined,
): SceneReadModel {
  const geometry = model.geometry.geometry;
  const triangleCount = triangleCountOf(geometry);
  const preview = model.geometry.nativePreview;
  const matrix = modelToWorldMatrix(model);
  const { position, rotation, scale } = model.transform;
  const center = model.geometry.center;
  const plateId = frames.length > 0 ? resolveModelPlateId({ model, frames }) : '';
  return {
    modelId: model.id,
    name: model.name,
    visible: model.visible,
    plateId: plateId || null,
    geometryRevision: revision,
    // The welded count is only known after meshRead.
    vertexCount: null,
    triangleCount,
    geometryReduced: Boolean(preview),
    originalTriangleCount: preview ? preview.originalTriangleCount : triangleCount,
    unbakedModifiers: hasHollowingToBake(modifiers),
    resinProfileId: textOrNull(model.materialProfileId),
    transform: {
      positionMm: [position.x, position.y, position.z],
      rotationRad: [rotation.x, rotation.y, rotation.z],
      rotationConvention: 'extrinsic-xyz',
      scale: [scale.x, scale.y, scale.z],
      centerOffsetMm: [center.x, center.y, center.z],
      modelToWorld: matrix.elements.slice(),
      matrixOrder: 'column-major',
      mirrored: matrix.determinant() < 0,
    },
    analysis: null,
  };
}

/**
 * `printer` and `resin` exactly as `sceneRead` describes them, for the
 * `printSettings` attachment of an action (contract v2 §5.2). `null` without a
 * usable printer profile.
 */
export function describePrintSettings(
  printer: PrinterProfile | null,
  material: MaterialProfile | null,
): { printer: SceneReadPrinter; resin: SceneReadResin } | null {
  if (!printer) return null;
  const job = material ? assembleProbeJob(printer, material) : null;
  try {
    return { printer: describePrinter(printer, job), resin: describeResin(material, job) };
  } catch {
    return null;
  }
}

/** Two FNV-1a runs with different seeds: 64 bits, enough to tell scenes apart. */
export function fingerprintText(text: string): string {
  let a = 0x811c9dc5;
  let b = 0x01000193 ^ 0x5bd1e995;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    a = Math.imul(a ^ code, 0x01000193);
    b = Math.imul(b ^ code, 0x01000193) ^ (b >>> 13);
  }
  const hex = (value: number) => (value >>> 0).toString(16).padStart(8, '0');
  return `v1-${text.length.toString(16)}-${hex(a)}${hex(b)}`;
}

/**
 * The scene snapshot and its fingerprint.
 *
 * @throws SceneReadError `no-scene` without models, `geometry-pending` while an
 * import or geometry swap is running, `internal` when the printer is missing.
 */
export function buildSceneReadSnapshot(inputs: SceneReadInputs): SceneReadSnapshot {
  if (inputs.models.length === 0) {
    throw new SceneReadError('no-scene', 'no models are in the scene');
  }
  if (inputs.geometryPending) {
    throw new SceneReadError('geometry-pending', 'geometry is still loading');
  }
  for (const model of inputs.models) {
    if (!model.geometry?.geometry?.getAttribute('position')) {
      throw new SceneReadError('geometry-pending', 'geometry is still loading');
    }
  }
  const printer = inputs.printerProfile;
  if (!printer) {
    throw new SceneReadError('internal', 'no printer profile is active');
  }
  const signatureOf = inputs.geometrySignatureOf ?? ((model: LoadedModel) => ExportManager.computeModelGeometrySignature(model));
  const modifiersOf = inputs.meshModifiersOf ?? resolveModelMeshModifiers;
  const job = inputs.materialProfile ? assembleProbeJob(printer, inputs.materialProfile) : null;

  const signatures: string[] = [];
  const models = inputs.models.map((model) => {
    const signature = signatureOf(model);
    signatures.push(`${model.id}=${signature}`);
    return describeModel(model, inputs.plateFrames, inputs.revisions.observe(model.id, signature), modifiersOf(model));
  });
  const scene: SceneReadBody = {
    units: 'mm',
    coordinateSystem: 'right-handed-z-up',
    axes: { x: 'right', y: 'back', z: 'up' },
    plateOriginMode: inputs.plateOriginMode,
    plates: describePlates(inputs.plateFrames),
    // Same objects as describePrintSettings, the attachment of an action.
    printer: describePrinter(printer, job),
    resin: describeResin(inputs.materialProfile, job),
    supports: { includedInMesh: false },
    models,
  };
  // Geometry by signature (geometryRevision follows from it), everything else by value.
  const stable = JSON.stringify({
    ...scene,
    models: models.map((model) => ({ ...model, geometryRevision: undefined })),
  });
  return { scene, fingerprint: fingerprintText(`${signatures.join('|')}#${stable}`) };
}
