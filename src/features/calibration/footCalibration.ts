/**
 * Foot (elephant's foot) calibration print: six 10 × 10 × 5 mm cubes in one
 * model, each with its own bottom tolerance. Idea from the Saturn CFW's
 * six-zone EFC calibration; this is an own implementation (no CFW code).
 *
 * The values travel in the model name, so they survive saving and reopening
 * the scene and copying (copy suffixes are accepted). A renamed calibration
 * mesh is recognised by its triangles and size and refused with a message
 * rather than printed with the material's value. At slice time `footCalibrationZones` turns each cube into a plate
 * rectangle with its value; the engine applies it there instead of the
 * material's bottom tolerance.
 *
 * Layout seen from above (front of the plate at the bottom), zone numbers are
 * raised on the top face:
 *
 *     1  2  3
 *     4  5  6
 */
import * as THREE from 'three';
import { quaternionFromGlobalEuler } from '@/utils/rotation';
import { BOTTOM_TOLERANCE_MM_LIMIT } from '@/features/profiles/dimensionalCompensation';
import type { BottomToleranceZone } from '@/features/slicing/sliceJobAssembly';
import { FootCalibrationError, footCalibrationErrorCode } from './footCalibrationErrors';

export { FootCalibrationError, footCalibrationErrorCode, type FootCalibrationErrorCode } from './footCalibrationErrors';

export const FOOT_CALIBRATION_ZONE_COUNT = 6;
/** Bottom tolerance per zone in mm; negative shrinks. Around the usual 0.15 mm foot. */
export const FOOT_CALIBRATION_DEFAULT_VALUES_MM: readonly number[] = [0, -0.05, -0.1, -0.15, -0.2, -0.25];
export const FOOT_CALIBRATION_CUBE_MM = 10;
export const FOOT_CALIBRATION_HEIGHT_MM = 5;
const PITCH_MM = 16;
/** Space kept around each cube inside its zone; more than the largest radius (1 mm). */
const ZONE_MARGIN_MM = 2;
const LABEL_HEIGHT_MM = 0.6;
/** Labels start on the top face, so no two shells share volume. */
const LABEL_SINK_MM = 0;
const NAME_PREFIX = 'RayCraft-Fusskalibrierung';

/** Cube centres relative to the model's bounding-box centre, zone order. */
export const FOOT_CALIBRATION_CENTRES_MM: ReadonlyArray<readonly [number, number]> = [
  [-PITCH_MM, PITCH_MM / 2], [0, PITCH_MM / 2], [PITCH_MM, PITCH_MM / 2],
  [-PITCH_MM, -PITCH_MM / 2], [0, -PITCH_MM / 2], [PITCH_MM, -PITCH_MM / 2],
];

/** Rounds to 0.01 mm and checks the limit; throws on a bad value. */
export function normalizeFootCalibrationValues(values: readonly number[]): number[] {
  if (values.length !== FOOT_CALIBRATION_ZONE_COUNT) {
    throw new Error(`Foot calibration needs ${FOOT_CALIBRATION_ZONE_COUNT} values, got ${values.length}.`);
  }
  return values.map((value, i) => {
    const n = Number(value);
    if (!Number.isFinite(n) || Math.abs(n) > BOTTOM_TOLERANCE_MM_LIMIT) {
      throw new Error(`Zone ${i + 1}: ${value} mm is outside ±${BOTTOM_TOLERANCE_MM_LIMIT} mm.`);
    }
    return Math.round(n * 100) / 100;
  });
}

/** File name of the calibration model; the values are part of it. */
export function footCalibrationFileName(values: readonly number[]): string {
  const parts = normalizeFootCalibrationValues(values).map((v) => (Object.is(v, -0) ? 0 : v).toString());
  return `${NAME_PREFIX}_${parts.join('_')}.stl`;
}

/**
 * The whole name: prefix, exactly six plain decimals, an optional `.stl`, then
 * only what the app appends to a copy: " (2)" on import, " Copy", " Copy 2" or
 * their translation ("Kopie 2") on paste and duplicate, possibly repeated. A
 * value like `0.2e1` or a seventh value is no calibration name (R8-5).
 */
const NAME_PATTERN = new RegExp(
  `^${NAME_PREFIX}((?:_-?(?:0|[1-9]\\d*)(?:\\.\\d+)?){${FOOT_CALIBRATION_ZONE_COUNT}})`
  + '(?:\\.stl)?(?:\\s+(?:\\(\\d+\\)|\\p{L}+(?:\\s+\\d+)?))*$',
  'iu',
);

/** The zone values a model name carries, or null when it is no calibration model. */
export function parseFootCalibrationName(name: string): number[] | null {
  const match = NAME_PATTERN.exec(name.trim());
  if (!match) return null;
  const values = match[1].split('_').filter((p) => p.length > 0).map(Number);
  try {
    return normalizeFootCalibrationValues(values);
  } catch {
    return null;
  }
}

type Box = [number, number, number, number, number, number];

/** Seven-segment strokes for 1–6 inside a 3 × 5 mm cell; boxes do not overlap. */
function digitBoxes(digit: number, cx: number, cy: number, z0: number, z1: number): Box[] {
  const w = 3;
  const h = 5;
  const t = 0.8;
  const x0 = cx - w / 2;
  const x1 = cx + w / 2;
  const yTop = cy + h / 2;
  const yBot = cy - h / 2;
  const yMid = cy;
  const seg: Record<string, Box> = {
    a: [x0, yTop - t, z0, x1, yTop, z1],
    g: [x0, yMid - t / 2, z0, x1, yMid + t / 2, z1],
    d: [x0, yBot, z0, x1, yBot + t, z1],
    f: [x0, yMid + t / 2, z0, x0 + t, yTop - t, z1],
    b: [x1 - t, yMid + t / 2, z0, x1, yTop - t, z1],
    e: [x0, yBot + t, z0, x0 + t, yMid - t / 2, z1],
    c: [x1 - t, yBot + t, z0, x1, yMid - t / 2, z1],
  };
  // "1" as one full-height stroke so it reads as a digit, not two dashes.
  if (digit === 1) return [[x1 - t, yBot, z0, x1, yTop, z1]];
  const strokes: Record<number, string> = { 2: 'abged', 3: 'abgcd', 4: 'fgbc', 5: 'afgcd', 6: 'afgedc' };
  return strokes[digit].split('').map((key) => seg[key]);
}

/** Twelve outward-facing triangles of an axis-aligned box. */
function boxTriangles(b: Box): number[][] {
  const [x0, y0, z0, x1, y1, z1] = b;
  const p = [
    [x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0],
    [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1],
  ];
  const quads: Array<[number, number, number, number]> = [
    [0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [3, 0, 4, 7],
  ];
  const tris: number[][] = [];
  for (const [a, b2, c, d] of quads) {
    tris.push([...p[a], ...p[b2], ...p[c]], [...p[a], ...p[c], ...p[d]]);
  }
  return tris;
}

/** Binary STL of the six cubes with their raised zone numbers, centred on the origin. */
export function buildFootCalibrationStl(): ArrayBuffer {
  const half = FOOT_CALIBRATION_CUBE_MM / 2;
  const top = FOOT_CALIBRATION_HEIGHT_MM;
  const boxes: Box[] = [];
  FOOT_CALIBRATION_CENTRES_MM.forEach(([cx, cy], i) => {
    boxes.push([cx - half, cy - half, 0, cx + half, cy + half, top]);
    boxes.push(...digitBoxes(i + 1, cx, cy, top - LABEL_SINK_MM, top + LABEL_HEIGHT_MM));
  });
  const tris = boxes.flatMap(boxTriangles);
  const buffer = new ArrayBuffer(84 + tris.length * 50);
  const view = new DataView(buffer);
  const header = 'RayCraft foot calibration, 6 zones';
  for (let i = 0; i < header.length; i += 1) view.setUint8(i, header.charCodeAt(i));
  view.setUint32(80, tris.length, true);
  let at = 84;
  for (const t of tris) {
    const u = new THREE.Vector3(t[3] - t[0], t[4] - t[1], t[5] - t[2]);
    const v = new THREE.Vector3(t[6] - t[0], t[7] - t[1], t[8] - t[2]);
    const n = u.cross(v).normalize();
    view.setFloat32(at, n.x, true);
    view.setFloat32(at + 4, n.y, true);
    view.setFloat32(at + 8, n.z, true);
    for (let k = 0; k < 9; k += 1) view.setFloat32(at + 12 + k * 4, t[k], true);
    at += 50;
  }
  return buffer;
}

/**
 * What `footCalibrationZones` needs of a scene model. `polygonCount` and
 * `geometry.size` (the app's `LoadedModel` has both) let it recognise the
 * calibration mesh under another name; without them a renamed model is only
 * skipped.
 */
export type FootCalibrationModel = {
  name: string;
  visible?: boolean;
  polygonCount?: number;
  geometry?: { size?: { x: number; y: number; z: number } };
  transform: {
    position: THREE.Vector3;
    rotation: THREE.Euler;
    scale: THREE.Vector3;
  };
};

/** The calibration cubes' zones would overlap, so a cube could pick up its neighbour's value. */
export class FootCalibrationOverlapError extends FootCalibrationError {
  constructor() {
    super('foot-calibration-overlap');
    this.name = 'FootCalibrationOverlapError';
  }
}

/** Whether an error is the calibration overlap, also after it crossed a boundary that kept only its fields. */
export function isFootCalibrationOverlapError(error: unknown): boolean {
  return footCalibrationErrorCode(error) === 'foot-calibration-overlap';
}

let calibrationTriangles: number | undefined;
/** Triangles of the generated calibration mesh. */
function footCalibrationTriangleCount(): number {
  calibrationTriangles ??= new DataView(buildFootCalibrationStl()).getUint32(80, true);
  return calibrationTriangles;
}

/** Outer size of the generated mesh: three cubes across, two deep, labels on top. */
const CALIBRATION_SIZE_MM = [
  2 * PITCH_MM + FOOT_CALIBRATION_CUBE_MM,
  PITCH_MM + FOOT_CALIBRATION_CUBE_MM,
  FOOT_CALIBRATION_HEIGHT_MM + LABEL_HEIGHT_MM,
] as const;

/** Whether a model's mesh is the generated calibration mesh (same triangles, same size). */
export function isFootCalibrationMesh(model: Pick<FootCalibrationModel, 'polygonCount' | 'geometry'>): boolean {
  const size = model.geometry?.size;
  if (model.polygonCount !== footCalibrationTriangleCount() || !size) return false;
  return [size.x, size.y, size.z].every((v, i) => Math.abs(v - CALIBRATION_SIZE_MM[i]) < 0.01);
}

const SCALE_EPSILON = 1e-4;
/** cos(0.1°): a vertical axis tilted less than this counts as flat. */
const FLAT_COS = Math.cos((0.1 * Math.PI) / 180);

/**
 * Plate zones of every visible calibration model, in the slice mesh frame
 * (world minus the plate offset). Each zone is the cube's footprint plus a
 * margin. Throws a `FootCalibrationError` when zones would overlap, when the
 * cubes are tilted about X/Y (only some would touch the plate) or scaled (the
 * test is made for 10 mm cubes), and when the calibration mesh was renamed and
 * lost its values.
 */
export function footCalibrationZones(
  models: readonly FootCalibrationModel[],
  plateOffsetMm?: { dxMm: number; dyMm: number },
): BottomToleranceZone[] {
  const zones: BottomToleranceZone[] = [];
  const half = FOOT_CALIBRATION_CUBE_MM / 2;
  for (const model of models) {
    if (model.visible === false) continue;
    const values = parseFootCalibrationName(model.name);
    if (!values) {
      if (isFootCalibrationMesh(model)) throw new FootCalibrationError('foot-calibration-renamed');
      continue;
    }
    const { scale } = model.transform;
    if ([scale.x, scale.y, scale.z].some((s) => Math.abs(s - 1) > SCALE_EPSILON)) {
      throw new FootCalibrationError('foot-calibration-scaled');
    }
    const rotation = quaternionFromGlobalEuler(model.transform.rotation);
    if (new THREE.Vector3(0, 0, 1).applyQuaternion(rotation).z < FLAT_COS) {
      throw new FootCalibrationError('foot-calibration-tilted');
    }
    const matrix = new THREE.Matrix4().compose(model.transform.position, rotation, scale);
    // The generated STL is centred on its bounding box, which is what the
    // scene subtracts as `geometry.center`; only Z of the centre matters here.
    const zMid = 0;
    FOOT_CALIBRATION_CENTRES_MM.forEach(([cx, cy], i) => {
      const box = new THREE.Box3();
      for (const [dx, dy] of [[-half, -half], [half, -half], [half, half], [-half, half]]) {
        box.expandByPoint(new THREE.Vector3(cx + dx, cy + dy, zMid).applyMatrix4(matrix));
      }
      zones.push({
        xMinMm: box.min.x - ZONE_MARGIN_MM - (plateOffsetMm?.dxMm ?? 0),
        yMinMm: box.min.y - ZONE_MARGIN_MM - (plateOffsetMm?.dyMm ?? 0),
        xMaxMm: box.max.x + ZONE_MARGIN_MM - (plateOffsetMm?.dxMm ?? 0),
        yMaxMm: box.max.y + ZONE_MARGIN_MM - (plateOffsetMm?.dyMm ?? 0),
        toleranceMm: values[i],
      });
    });
  }
  for (let i = 0; i < zones.length; i += 1) {
    for (let j = i + 1; j < zones.length; j += 1) {
      const a = zones[i];
      const b = zones[j];
      if (a.xMinMm < b.xMaxMm && b.xMinMm < a.xMaxMm && a.yMinMm < b.yMaxMm && b.yMinMm < a.yMaxMm) {
        throw new FootCalibrationOverlapError();
      }
    }
  }
  return zones;
}

/** Window event that asks the scene to import the calibration cubes. */
export const FOOT_CALIBRATION_EVENT = 'raycraft:add-foot-calibration';

/** The calibration model as a file for the normal mesh import. */
export function createFootCalibrationFile(values: readonly number[]): File {
  return new File([buildFootCalibrationStl()], footCalibrationFileName(values), { type: 'model/stl' });
}

/** Asks the scene (see `useImportExportManager`) to import the calibration cubes. */
export function requestFootCalibrationModel(values: readonly number[]): void {
  const normalized = normalizeFootCalibrationValues(values);
  if (typeof window === 'undefined') return;
  window.dispatchEvent(new CustomEvent(FOOT_CALIBRATION_EVENT, { detail: { values: normalized } }));
}