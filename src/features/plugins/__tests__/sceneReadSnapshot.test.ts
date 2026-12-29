import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import * as THREE from 'three';

import type { MaterialProfile, PrinterProfile } from '@/features/profiles/profileStore';
import type { LoadedModel } from '@/features/scene/useSceneCollectionManager';
import type { PlateFrame } from '@/features/scene/plates/plateLayout';
import type { ModelMeshModifiers } from '@/features/mesh-modifiers/types';
import { assembleSliceJob, resolveSliceJobMaterialExposure } from '@/features/slicing/sliceJobAssembly';
import { appMaterial, material, PRINTERS } from '@/features/slicing/__tests__/helpers/sliceJobFixtures';
import {
  buildSceneReadSnapshot,
  GeometryRevisionCounter,
  SceneReadError,
  type SceneReadInputs,
} from '../sceneReadSnapshot';
import { sceneAnswerPayload } from '../pluginAnalysis';

/**
 * `sceneReadSnapshot` against the contract's example data
 * (`rust/dragonfruit-plugin-sdk/examples/read_data`): the same four models, two
 * plates and printer, and the plugin-side numbers from `expected_values.json`.
 */

const DATA = join(__dirname, '../../../../rust/dragonfruit-plugin-sdk/examples/read_data');
const example = JSON.parse(readFileSync(join(DATA, 'scene_read_response.json'), 'utf-8'));
const expected = JSON.parse(readFileSync(join(DATA, 'expected_values.json'), 'utf-8'));
const TOL = expected.tolerance as number;

type Vec3 = [number, number, number];

function close(actual: number, wanted: number, what: string) {
  assert.ok(Math.abs(actual - wanted) <= TOL, `${what}: ${actual} vs ${wanted}`);
}

function closeAll(actual: readonly number[], wanted: readonly number[], what: string) {
  assert.equal(actual.length, wanted.length, what);
  actual.forEach((value, index) => close(value, wanted[index], `${what}[${index}]`));
}

/** A box from `min` to `max` as a triangle soup; `drop` faces removed (open box). */
function boxGeometry(max: Vec3, drop = 0): THREE.BufferGeometry {
  const [x, y, z] = max;
  const v: Vec3[] = [[0, 0, 0], [x, 0, 0], [x, y, 0], [0, y, 0], [0, 0, z], [x, 0, z], [x, y, z], [0, y, z]];
  const faces = [
    [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
    [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
  ].slice(0, 12 - drop);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(new Float32Array(faces.flatMap((f) => f.flatMap((i) => v[i]))), 3));
  return geometry;
}

function tetraGeometry(size: number): THREE.BufferGeometry {
  const v: Vec3[] = [[0, 0, 0], [size, 0, 0], [0, size, 0], [0, 0, size]];
  const faces = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(new Float32Array(faces.flatMap((f) => f.flatMap((i) => v[i]))), 3));
  return geometry;
}

/** A model placed the way the example names it; `center` is the geometry's centre field. */
function exampleModel(id: string, geometry: THREE.BufferGeometry, extra: Partial<LoadedModel> = {}): LoadedModel {
  const entry = example.models.find((model: { modelId: string }) => model.modelId === id);
  const t = entry.transform;
  geometry.computeBoundingBox();
  const bbox = geometry.boundingBox!;
  return {
    id,
    name: entry.name,
    fileUrl: 'file:///C:/Users/someone/secret-folder/model.stl',
    sourcePath: 'C:\\Users\\someone\\secret-folder\\model.stl',
    color: '#a3a3a3',
    visible: entry.visible,
    polygonCount: 0,
    geometry: {
      geometry,
      bbox,
      center: new THREE.Vector3(...(t.centerOffsetMm as Vec3)),
      size: bbox.getSize(new THREE.Vector3()),
      flatteningPlanes: [],
    },
    transform: {
      position: new THREE.Vector3(...(t.positionMm as Vec3)),
      rotation: new THREE.Euler(...(t.rotationRad as Vec3)),
      scale: new THREE.Vector3(...(t.scale as Vec3)),
    },
    ...extra,
  };
}

function exampleFrames(): PlateFrame[] {
  return example.plates.map((plate: { plateId: string; index: number; offsetMm: [number, number]; boundsMm: { min: [number, number]; max: [number, number] } }) => ({
    id: plate.plateId,
    index: plate.index,
    dxMm: plate.offsetMm[0],
    dyMm: plate.offsetMm[1],
    minX: plate.boundsMm.min[0],
    minY: plate.boundsMm.min[1],
    maxX: plate.boundsMm.max[0],
    maxY: plate.boundsMm.max[1],
  }));
}

function examplePrinter(extra: Partial<PrinterProfile> = {}): PrinterProfile {
  return {
    id: 'printer-profile-0001',
    name: 'Synthetic 8K',
    officialPresetId: 'synthetic.printer-8k',
    buildVolumeMm: { width: 138.24, depth: 77.76, height: 160 },
    display: { resolutionX: 7680, resolutionY: 4320, outputFormat: '.goo', mirrorX: false, mirrorY: true },
    network: { ipAddress: '192.168.77.66', hostName: 'printer.local' } as unknown as PrinterProfile['network'],
    ...extra,
  };
}

const HOLLOWED: ModelMeshModifiers = {
  hollowing: {
    enabled: true,
    bakedIntoGeometry: false,
    sourcePositionsBase64: 'AAAA',
    sourcePositionCount: 3,
    mode: 'cavity',
    voxelSizeMm: 0.5,
    shellThicknessMm: 2,
    openFace: 'z_min',
  },
};

function exampleInputs(overrides: Partial<SceneReadInputs> = {}): SceneReadInputs {
  return {
    models: [
      exampleModel('m-0001-box', boxGeometry([20, 10, 4])),
      exampleModel('m-0002-openbox', boxGeometry([10, 10, 10], 1)),
      exampleModel('m-0003-mirrored', boxGeometry([6, 4, 2])),
      exampleModel('m-0004-hidden', tetraGeometry(6), {
        materialProfileId: 'synthetic.resin-tough',
        geometry: {
          ...exampleModel('m-0004-hidden', tetraGeometry(6)).geometry,
          nativePreview: { originalTriangleCount: 8, previewTriangleCount: 4 },
        },
      }),
    ],
    plateFrames: exampleFrames(),
    plateOriginMode: 'center',
    printerProfile: examplePrinter(),
    materialProfile: null,
    revisions: new GeometryRevisionCounter(),
    meshModifiersOf: (model) => (model.id === 'm-0002-openbox' ? HOLLOWED : undefined),
    ...overrides,
  };
}

function worldBox(matrix: number[], geometry: THREE.BufferGeometry) {
  const m = new THREE.Matrix4().fromArray(matrix);
  const box = new THREE.Box3();
  const position = geometry.getAttribute('position');
  const point = new THREE.Vector3();
  for (let i = 0; i < position.count; i += 1) box.expandByPoint(point.fromBufferAttribute(position, i).applyMatrix4(m));
  return box;
}

test('the snapshot matches the example: matrices, plates, flags and every model, hidden ones too', () => {
  const inputs = exampleInputs();
  const { scene } = buildSceneReadSnapshot(inputs);
  assert.equal(scene.units, 'mm');
  assert.equal(scene.coordinateSystem, 'right-handed-z-up');
  assert.deepEqual(scene.axes, example.axes);
  assert.equal(scene.plateOriginMode, 'center');
  assert.deepEqual(scene.plates, example.plates);
  assert.deepEqual(scene.supports, { includedInMesh: false });
  assert.deepEqual(scene.models.map((model) => model.modelId), example.models.map((model: { modelId: string }) => model.modelId));

  for (const [index, model] of scene.models.entries()) {
    const want = example.models[index];
    const values = expected.models[model.modelId];
    const what = model.modelId;
    assert.equal(model.visible, want.visible, `${what} visible`);
    assert.equal(model.plateId, want.plateId, `${what} plate`);
    assert.equal(model.triangleCount, values.triangleCount, `${what} triangles`);
    assert.equal(model.vertexCount, null, `${what} vertexCount is only known after meshRead`);
    assert.equal(model.analysis, null);
    assert.equal(model.geometryReduced, want.geometryReduced, `${what} reduced`);
    assert.equal(model.originalTriangleCount, want.originalTriangleCount, `${what} original`);
    assert.equal(model.unbakedModifiers, want.unbakedModifiers, `${what} unbaked`);
    assert.equal(model.resinProfileId, want.resinProfileId, `${what} resin`);
    assert.equal(model.transform.rotationConvention, 'extrinsic-xyz');
    assert.equal(model.transform.matrixOrder, 'column-major');
    assert.equal(model.transform.mirrored, want.transform.mirrored, `${what} mirrored`);
    closeAll(model.transform.positionMm, want.transform.positionMm, `${what} position`);
    closeAll(model.transform.rotationRad, want.transform.rotationRad, `${what} rotation`);
    closeAll(model.transform.scale, want.transform.scale, `${what} scale`);
    closeAll(model.transform.centerOffsetMm, want.transform.centerOffsetMm, `${what} center`);
    closeAll(model.transform.modelToWorld, want.transform.modelToWorld, `${what} modelToWorld`);

    // World and plate-local bounds as the plugin computes them, against expected_values.json.
    const geometry = inputs.models[index].geometry.geometry;
    const box = worldBox(model.transform.modelToWorld, geometry);
    closeAll(box.min.toArray(), values.bboxWorldMm.min, `${what} world min`);
    closeAll(box.max.toArray(), values.bboxWorldMm.max, `${what} world max`);
    const plate = scene.plates.find((entry) => entry.plateId === model.plateId)!;
    closeAll([box.min.x - plate.offsetMm[0], box.min.y - plate.offsetMm[1], box.min.z], values.bboxPlateLocalMm.min, `${what} plate-local min`);
    closeAll([box.max.x - plate.offsetMm[0], box.max.y - plate.offsetMm[1], box.max.z], values.bboxPlateLocalMm.max, `${what} plate-local max`);
  }
});

test('the printer is the example printer; no paths and no network data leave the app', () => {
  const { scene } = buildSceneReadSnapshot(exampleInputs());
  assert.equal(scene.printer.presetId, example.printer.presetId);
  assert.equal(scene.printer.profileId, example.printer.profileId);
  assert.deepEqual(scene.printer.display, { ...example.printer.display, mirrorY: true });
  closeAll([scene.printer.pixelSizeUm.x, scene.printer.pixelSizeUm.y], [18, 18], 'pixel size');
  assert.deepEqual(scene.printer.buildVolumeMm, example.printer.buildVolumeMm);
  const text = JSON.stringify(scene);
  for (const secret of ['secret-folder', 'file:', '192.168', 'printer.local', 'C:\\\\']) {
    assert.ok(!text.includes(secret), `the snapshot leaks ${secret}`);
  }
  assert.ok(!('network' in scene.printer));
});

test('a printer of the user\'s own has no preset; X and Y pixels may differ', () => {
  const printer = examplePrinter({
    officialPresetId: undefined,
    id: 'own-printer',
    buildVolumeMm: { width: (11520 * 14) / 1000, depth: (5120 * 19) / 1000, height: 220 },
    display: { resolutionX: 11520, resolutionY: 5120, outputFormat: '.goo' },
    pixelSize: { x: 14, y: 19 },
  });
  const { scene } = buildSceneReadSnapshot(exampleInputs({ printerProfile: printer }));
  assert.equal(scene.printer.presetId, null);
  assert.equal(scene.printer.profileId, 'own-printer');
  closeAll([scene.printer.pixelSizeUm.x, scene.printer.pixelSizeUm.y], [14, 19], 'pixel size');
});

test('without a resin every resin value is null, never guessed', () => {
  const { scene } = buildSceneReadSnapshot(exampleInputs({ materialProfile: null }));
  for (const value of Object.values(scene.resin)) assert.equal(value, null);
});

for (const printerFixture of PRINTERS.slice(0, 3)) {
  test(`resin values are the ones the slice job carries: ${printerFixture.label}`, () => {
    const printerProfile = printerFixture.appPrinter();
    const materialProfile = appMaterial(printerProfile, {
      ...material({ label: `scene-read-${printerFixture.label}`, ditherEnabled: false, perFormatSettings: true }),
      liftDistanceMm: 7,
      liftSpeedMmMin: 55,
      retractSpeedMmMin: 140,
      scaleCompensationPct: { x: 0.5, y: 0.25, z: 0 },
    } as MaterialProfile);
    const { scene } = buildSceneReadSnapshot(exampleInputs({ printerProfile, materialProfile }));
    const job = assembleSliceJob({
      printerProfile,
      materialProfile,
      scene: { totalLayers: 1, tallestObjectHeightMm: 1, models: [] },
    });
    const jobMaterial = (JSON.parse(job.metadataJson) as { material: Record<string, number> }).material;
    const exposure = resolveSliceJobMaterialExposure({ printerProfile, materialProfile });
    assert.equal(scene.resin.profileId, materialProfile.id);
    assert.equal(scene.resin.layerHeightMm, job.layerHeightMm);
    assert.equal(scene.resin.normalExposureSec, exposure.normalExposureSec);
    assert.equal(scene.resin.bottomExposureSec, exposure.bottomExposureSec);
    assert.equal(scene.resin.bottomLayerCount, exposure.bottomLayerCount);
    assert.equal(scene.resin.liftDistanceMm, jobMaterial.liftDistanceMm);
    assert.equal(scene.resin.liftSpeedMmMin, jobMaterial.liftSpeedMmMin);
    assert.equal(scene.resin.retractSpeedMmMin, jobMaterial.retractSpeedMmMin);
    assert.deepEqual(scene.resin.scaleCompensationPct, job.scaleCompensationPct);
    assert.equal(scene.resin.bottomToleranceMm, job.bottomToleranceMm ?? 0);
    assert.equal(scene.printer.display.mirrorX, job.mirrorX);
    assert.equal(scene.printer.display.mirrorY, job.mirrorY);
    assert.equal(scene.printer.presetId, printerProfile.officialPresetId ?? null);
  });
}

test('the fingerprint is stable for the same scene and changes with what the plugin reads', () => {
  const inputs = exampleInputs();
  const first = buildSceneReadSnapshot(inputs);
  const again = buildSceneReadSnapshot(inputs);
  assert.equal(again.fingerprint, first.fingerprint);
  assert.ok(first.fingerprint.length <= 512);

  inputs.models[0].transform.position.x += 1;
  const moved = buildSceneReadSnapshot(inputs);
  assert.notEqual(moved.fingerprint, first.fingerprint);

  const hidden = buildSceneReadSnapshot({ ...inputs, models: inputs.models.map((m, i) => (i === 1 ? { ...m, visible: false } : m)) });
  assert.notEqual(hidden.fingerprint, moved.fingerprint);

  const resin = buildSceneReadSnapshot({ ...inputs, printerProfile: examplePrinter({ display: { ...examplePrinter().display, mirrorY: false } }) });
  assert.notEqual(resin.fingerprint, moved.fingerprint);
});

test('an edit of the geometry counts its geometryRevision up and changes the fingerprint', () => {
  const inputs = exampleInputs();
  const before = buildSceneReadSnapshot(inputs);
  assert.deepEqual(before.scene.models.map((model) => model.geometryRevision), [1, 1, 1, 1]);
  const position = inputs.models[2].geometry.geometry.getAttribute('position') as THREE.BufferAttribute;
  position.needsUpdate = true;
  const after = buildSceneReadSnapshot(inputs);
  assert.deepEqual(after.scene.models.map((model) => model.geometryRevision), [1, 1, 2, 1]);
  assert.notEqual(after.fingerprint, before.fingerprint);
  assert.equal(buildSceneReadSnapshot(inputs).fingerprint, after.fingerprint);
});

test('no models, pending geometry and a missing printer give read error codes', () => {
  const code = (inputs: SceneReadInputs) => {
    try {
      buildSceneReadSnapshot(inputs);
      return 'none';
    } catch (error) {
      return error instanceof SceneReadError ? error.code : 'other';
    }
  };
  assert.equal(code(exampleInputs({ models: [] })), 'no-scene');
  assert.equal(code(exampleInputs({ geometryPending: true })), 'geometry-pending');
  assert.equal(code(exampleInputs({ printerProfile: null })), 'internal');
});

test('the answer payload carries the scene, only the fingerprint, or an error; it never throws', () => {
  const inputs = exampleInputs();
  const scene = JSON.parse(sceneAnswerPayload('scene', () => buildSceneReadSnapshot(inputs)));
  assert.ok(scene.fingerprint && scene.scene.models.length === 4);
  const fingerprint = JSON.parse(sceneAnswerPayload('fingerprint', () => buildSceneReadSnapshot(inputs)));
  assert.deepEqual(Object.keys(fingerprint), ['fingerprint']);
  const empty = JSON.parse(sceneAnswerPayload('scene', () => buildSceneReadSnapshot(exampleInputs({ models: [] }))));
  assert.equal(empty.error.code, 'no-scene');
  const broken = JSON.parse(sceneAnswerPayload('scene', () => { throw new TypeError('boom'); }));
  assert.deepEqual(broken.error, { code: 'internal', message: 'boom' });
});

/** Every key path of a JSON value; array elements share the path `[]`. Paths holding null go to `nulls`. */
function keyPaths(value: unknown, at = '', out = new Set<string>(), nulls = new Set<string>()): Set<string> {
  if (value === null) nulls.add(at);
  if (Array.isArray(value)) value.forEach((item) => keyPaths(item, `${at}[]`, out, nulls));
  else if (value !== null && typeof value === 'object') {
    for (const [key, item] of Object.entries(value)) {
      out.add(`${at}.${key}`);
      keyPaths(item, `${at}.${key}`, out, nulls);
    }
  }
  return out;
}

test('the SDK test data has exactly the fields RayCraft sends: snapshot plus the host fields', () => {
  // The host adds these (src-tauri plugin_read_session.rs, scene answer).
  const HOST = { type: 'sceneReadResult', id: 1, contract: 'raycraft.sceneRead', contractVersion: 1, appVersion: 'x', hostSessionId: 'hs', sceneRevision: 1 };
  const { scene } = buildSceneReadSnapshot(exampleInputs());
  const nulls = new Set<string>();
  const sent = [...keyPaths({ ...HOST, ...scene }, '', new Set(), nulls)].sort();
  const data = [...keyPaths(example)].sort();
  // A value the contract allows to be null (e.g. resin.scaleCompensationPct) has no inner fields then.
  const underNull = (path: string) => [...nulls].some((at) => path.startsWith(`${at}.`));
  assert.deepEqual(sent.filter((path) => !data.includes(path)), [], 'RayCraft sends fields the test data lacks');
  assert.deepEqual(data.filter((path) => !sent.includes(path) && !underNull(path)), [], 'the test data has fields RayCraft does not send');
});
