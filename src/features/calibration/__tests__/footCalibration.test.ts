import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import * as THREE from 'three';

import type { LoadedModel } from '@/features/scene/useSceneCollectionManager';
import { addPrinterProfileFromPreset, getProfileStoreSnapshot, type MaterialProfile } from '@/features/profiles/profileStore';
import {
  materialBottomToleranceTaper,
  materialFootCompensationBy,
  pickBottomToleranceMm,
} from '@/features/profiles/dimensionalCompensation';
import {
  buildFootCalibrationStl,
  FOOT_CALIBRATION_CENTRES_MM,
  FOOT_CALIBRATION_DEFAULT_VALUES_MM,
  footCalibrationFileName,
  footCalibrationErrorCode,
  footCalibrationZones,
  isFootCalibrationMesh,
  isFootCalibrationOverlapError,
  parseFootCalibrationName,
  type FootCalibrationErrorCode,
} from '../footCalibration';
import { buildSceneSliceRun, resolveSceneSliceJob } from '../../../../scripts/cli/sceneSliceJob';
import { describeSliceJobModel } from '@/features/slicing/sliceJobAssembly';
import { PRINTERS } from '@/features/slicing/__tests__/helpers/sliceJobFixtures';
import { resolveDimensionalCompensation } from '@/features/slicing/sliceJobAssembly';
import { captureAppSliceJob, cubeModel } from '@/features/slicing/__tests__/helpers/captureAppSliceJob';
import { appMaterial, material } from '@/features/slicing/__tests__/helpers/sliceJobFixtures';
import { runSliceExportOrchestrator } from '@/features/slicing/sliceExportOrchestrator';
import { installFakeWindow } from '@/utils/__tests__/helpers/fakeWindow';
import { fakeSliceMeshStore, NOT_A_STORE_COMMAND } from '@/features/slicing/__tests__/helpers/fakeSliceMeshStore';

/** Set to a folder to write the captured app jobs and meshes for CLI runs. */
const DUMP_DIR = process.env.R8_DUMP_DIR;

function printer(presetId: string) {
  const id = addPrinterProfileFromPreset(presetId);
  const stored = getProfileStoreSnapshot().printerProfiles.find((entry) => entry.id === id);
  assert.ok(stored, `printer ${presetId} was not stored`);
  return stored;
}

function modelFromStl(name: string, buffer: ArrayBuffer): LoadedModel {
  const view = new DataView(buffer);
  const count = view.getUint32(80, true);
  const positions = new Float32Array(count * 9);
  for (let t = 0; t < count; t += 1) {
    for (let k = 0; k < 9; k += 1) positions[t * 9 + k] = view.getFloat32(84 + t * 50 + 12 + k * 4, true);
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  geometry.computeBoundingBox();
  const bbox = geometry.boundingBox!;
  const center = bbox.getCenter(new THREE.Vector3());
  return {
    id: name,
    name,
    fileUrl: '',
    color: '#a3a3a3',
    visible: true,
    polygonCount: count,
    geometry: { geometry, bbox, center, size: bbox.getSize(new THREE.Vector3()), flatteningPlanes: [] },
    transform: { position: center.clone(), rotation: new THREE.Euler(), scale: new THREE.Vector3(1, 1, 1) },
  };
}

async function captureWithMesh(models: LoadedModel[], printerProfile: ReturnType<typeof printer>, materialProfile: MaterialProfile) {
  let job: Record<string, unknown> | undefined;
  let mesh: Uint8Array | undefined;
  const reachedSlicer = new Error('captured native slice job');
  const store = fakeSliceMeshStore();
  const invoke = async (command: string, args?: unknown, options?: { headers?: Record<string, string> }) => {
    switch (command) {
      case 'plugin:event|listen': return 1;
      case 'plugin:event|unlisten': return undefined;
      case 'slice_solid_native_to_temp_path': {
        const input = store.takeSliceInput(args);
        job = JSON.parse(input.jobJson) as Record<string, unknown>;
        mesh = new Uint8Array(input.bytes);
        throw reachedSlicer;
      }
      default: {
        const answered = store.answer(command, args, options);
        if (answered === NOT_A_STORE_COMMAND) throw new Error(`Unexpected native command: ${command}`);
        return answered;
      }
    }
  };
  const restoreWindow = installFakeWindow({
    dispatchEvent: () => true,
    __TAURI_INTERNALS__: { invoke, transformCallback: () => 1 },
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
  });
  try {
    await runSliceExportOrchestrator({ models, printerProfile, materialProfile, filenameBase: 'r8', outputMode: 'return' })
      .catch((error: unknown) => { if (error !== reachedSlicer) throw error; });
  } finally {
    restoreWindow();
  }
  assert.ok(job && mesh);
  return { job, mesh };
}

function dump(name: string, job: Record<string, unknown>, mesh: Uint8Array) {
  if (!DUMP_DIR) return;
  mkdirSync(DUMP_DIR, { recursive: true });
  const rest: Record<string, unknown> = { ...job, mesh_encoding: 'raw_f32', output_path: null };
  delete rest.triangles_xyz;
  writeFileSync(join(DUMP_DIR, `${name}.json`), JSON.stringify(rest, null, 1));
  writeFileSync(join(DUMP_DIR, `${name}.bin`), mesh);
}

test('old profiles keep their shape: no taper, no owner, flat and slicer by default', () => {
  assert.deepEqual(pickBottomToleranceMm({ bottomToleranceMm: -0.15 }), { bottomToleranceMm: -0.15 });
  assert.equal(materialBottomToleranceTaper({}), 'flat');
  assert.equal(materialFootCompensationBy({}), 'slicer');
  assert.deepEqual(pickBottomToleranceMm({ bottomToleranceTaper: 'flat', footCompensationBy: 'slicer' }), {});
  assert.deepEqual(
    pickBottomToleranceMm({ bottomToleranceTaper: 'linear', footCompensationBy: 'printer' }),
    { bottomToleranceTaper: 'linear', footCompensationBy: 'printer' },
  );
  assert.equal(materialFootCompensationBy({ footCompensationBy: 'bogus' }), 'slicer');
});

test('printer or nobody: no bottom tolerance in the job, shrinkage unchanged', () => {
  const meta = JSON.stringify({ material: { bottomLayerCount: 4 }, goo: { transitionLayerCount: 3 } });
  const base = { scaleCompensationPct: { x: 0.25, y: 0.25, z: 0 }, bottomToleranceMm: -0.15 } as MaterialProfile;
  const slicer = resolveDimensionalCompensation(base, meta, '.goo');
  assert.deepEqual(slicer, { scaleCompensationPct: { x: 0.25, y: 0.25, z: 0 }, bottomToleranceMm: -0.15, bottomToleranceLayers: 7 });
  for (const by of ['printer', 'none'] as const) {
    const fields = resolveDimensionalCompensation({ ...base, footCompensationBy: by, bottomToleranceTaper: 'linear' }, meta, '.goo');
    assert.deepEqual(fields, { scaleCompensationPct: { x: 0.25, y: 0.25, z: 0 } }, by);
  }
  const linear = resolveDimensionalCompensation({ ...base, bottomToleranceTaper: 'linear' }, meta, '.goo');
  assert.equal(linear.bottomToleranceTaper, 'linear');
});

test('the file name carries the six values and parses back', () => {
  const name = footCalibrationFileName(FOOT_CALIBRATION_DEFAULT_VALUES_MM);
  assert.equal(name, 'RayCraft-Fusskalibrierung_0_-0.05_-0.1_-0.15_-0.2_-0.25.stl');
  assert.deepEqual(parseFootCalibrationName(name.replace(/\.stl$/, '')), [0, -0.05, -0.1, -0.15, -0.2, -0.25]);
  assert.deepEqual(parseFootCalibrationName(`${name.replace(/\.stl$/, '')} (2)`), [0, -0.05, -0.1, -0.15, -0.2, -0.25]);
  assert.equal(parseFootCalibrationName('cube'), null);
  assert.throws(() => footCalibrationFileName([0, 0, 0, 0, 0, -1.5]), /outside/);
});

test('the STL holds six 10 mm cubes and their numbers', () => {
  const model = modelFromStl('cal', buildFootCalibrationStl());
  const size = model.geometry.size;
  assert.ok(Math.abs(size.x - 42) < 1e-6 && Math.abs(size.y - 26) < 1e-6, `${size.x} × ${size.y}`);
  assert.ok(Math.abs(size.z - 5.6) < 1e-5);
  // 6 cubes + strokes of 1..6 (1, 5, 5, 4, 5, 6) at 12 triangles each.
  assert.equal(model.polygonCount, (6 + 1 + 5 + 5 + 4 + 5 + 6) * 12);
});

test('zones follow the model on the plate and refuse overlapping layouts', () => {
  const model = modelFromStl('RayCraft-Fusskalibrierung_0_-0.05_-0.1_-0.15_-0.2_-0.25', buildFootCalibrationStl());
  model.transform.position.x += 30;
  model.transform.position.y -= 10;
  const zones = footCalibrationZones([model]);
  assert.equal(zones.length, 6);
  FOOT_CALIBRATION_CENTRES_MM.forEach(([cx, cy], i) => {
    const z = zones[i];
    assert.ok(Math.abs((z.xMinMm + z.xMaxMm) / 2 - (cx + 30)) < 1e-6);
    assert.ok(Math.abs((z.yMinMm + z.yMaxMm) / 2 - (cy - 10)) < 1e-6);
    assert.ok(Math.abs(z.xMaxMm - z.xMinMm - 14) < 1e-6);
    assert.equal(z.toleranceMm, FOOT_CALIBRATION_DEFAULT_VALUES_MM[i]);
  });
  model.transform.rotation.z = Math.PI / 2;
  assert.equal(footCalibrationZones([model]).length, 6, '90° is fine');
  model.transform.rotation.z = Math.PI / 4;
  // A typed error, so the slicing modal can show the translated remedy (R8-5).
  assert.throws(() => footCalibrationZones([model]), (error: unknown) => (
    isFootCalibrationOverlapError(error) && /overlap/.test((error as Error).message) && /90°/.test((error as Error).message)
  ));
  model.transform.rotation.z = 0;
  assert.deepEqual(footCalibrationZones([cubeModel('other', 10)]), []);
});

test('app jobs: slicer / printer / nobody, flat and linear, and the calibration print', async () => {
  const printerProfile = printer('elegoo-saturn-4-ultra-16k-goo');
  const base = appMaterial(printerProfile, material({ label: 'r8', ditherEnabled: false }));
  const comp = { ...base, scaleCompensationPct: { x: 0.25, y: 0.25, z: 0 }, bottomToleranceMm: -0.15 };
  const cube = cubeModel('cube', 20);
  const cases: Array<[string, MaterialProfile]> = [
    ['app_slicer_flat', comp],
    ['app_slicer_linear', { ...comp, bottomToleranceTaper: 'linear' }],
    ['app_printer', { ...comp, footCompensationBy: 'printer' }],
    ['app_none', { ...comp, footCompensationBy: 'none' }],
  ];
  const jobs: Record<string, Record<string, unknown>> = {};
  for (const [name, mat] of cases) {
    const { job, mesh } = await captureWithMesh([cube], printerProfile, mat);
    jobs[name] = job;
    dump(name, job, mesh);
  }
  assert.equal(jobs.app_slicer_flat.bottom_tolerance_mm, -0.15);
  assert.equal('bottom_tolerance_taper' in jobs.app_slicer_flat, false);
  assert.equal(jobs.app_slicer_linear.bottom_tolerance_taper, 'linear');
  for (const name of ['app_printer', 'app_none']) {
    assert.equal('bottom_tolerance_mm' in jobs[name], false, name);
    assert.equal('bottom_tolerance_layers' in jobs[name], false, name);
    assert.deepEqual(jobs[name].scale_compensation_pct, { x: 0.25, y: 0.25, z: 0 }, name);
  }

  const cal = modelFromStl('RayCraft-Fusskalibrierung_0_-0.05_-0.1_-0.15_-0.2_-0.25', buildFootCalibrationStl());
  const { job, mesh } = await captureWithMesh([cal], printerProfile, base);
  dump('app_cal', job, mesh);
  const zones = job.bottom_tolerance_zones as Array<Record<string, number>>;
  assert.equal(zones.length, 6);
  assert.deepEqual(zones.map((z) => z.tolerance_mm), [0, -0.05, -0.1, -0.15, -0.2, -0.25]);
  assert.equal(job.bottom_tolerance_mm, 0);
  assert.ok((job.bottom_tolerance_layers as number) > 0);

  const plain = await captureAppSliceJob({ models: [cube], printerProfile, materialProfile: base });
  for (const key of ['bottom_tolerance_mm', 'bottom_tolerance_layers', 'bottom_tolerance_taper', 'bottom_tolerance_zones']) {
    assert.equal(key in plain, false, `${key} absent without compensation`);
  }
});

// ─── R8-5: findings of the independent review ──────────────────────────────────

const CAL_NAME = 'RayCraft-Fusskalibrierung_0_-0.05_-0.1_-0.15_-0.2_-0.25';
const CAL_VALUES = [0, -0.05, -0.1, -0.15, -0.2, -0.25];
const META = JSON.stringify({ material: { bottomLayerCount: 4 }, goo: { transitionLayerCount: 3 } });

function fails(code: FootCalibrationErrorCode) {
  return (error: unknown) => footCalibrationErrorCode(error) === code;
}

/** The model as `scene slice` hands it over today (`toFootCalibrationModel`): name, visibility, transform. */
function asVoxlModel(model: LoadedModel) {
  return { name: model.name, visible: model.visible, transform: model.transform };
}

test('finding 1: calibration zones need "Foot compensation by: Slicer", otherwise a clear refusal', async () => {
  const zones = footCalibrationZones([modelFromStl(CAL_NAME, buildFootCalibrationStl())]);
  const slicer = resolveDimensionalCompensation({ bottomToleranceMm: -0.15 } as MaterialProfile, META, '.goo', zones);
  assert.equal(slicer.bottomToleranceZones?.length, 6);
  for (const by of ['printer', 'none'] as const) {
    assert.throws(
      () => resolveDimensionalCompensation({ footCompensationBy: by } as MaterialProfile, META, '.goo', zones),
      fails('foot-calibration-mode'),
      by,
    );
    // Without a calibration model nothing changes.
    assert.deepEqual(resolveDimensionalCompensation({ footCompensationBy: by } as MaterialProfile, META, '.goo'), {});
  }

  // App: the export refuses before the slicer is reached.
  const printerProfile = printer('elegoo-saturn-4-ultra-16k-goo');
  const base = appMaterial(printerProfile, material({ label: 'r8-5', ditherEnabled: false }));
  const cal = modelFromStl(CAL_NAME, buildFootCalibrationStl());
  await assert.rejects(captureWithMesh([cal], printerProfile, { ...base, footCompensationBy: 'printer' }), fails('foot-calibration-mode'));

  // Headless `scene slice`: the same assembly refuses the same job.
  const saturn = PRINTERS.find((p) => p.label.startsWith('Saturn 4 Ultra 16K'));
  assert.ok(saturn);
  const cliJob = (by: 'slicer' | 'none') => resolveSceneSliceJob({
    printer: saturn.cliPrinter(),
    material: { ...material({ label: 'r8-5', ditherEnabled: false }), footCompensationBy: by },
  });
  const geometry = { maxZMm: 6, models: [describeSliceJobModel(cal)], bottomToleranceZones: zones };
  assert.throws(() => buildSceneSliceRun(cliJob('none'), geometry, 'p.bin', 'out', 'job.json'), fails('foot-calibration-mode'));
  const ok = buildSceneSliceRun(cliJob('slicer'), geometry, 'p.bin', 'out', 'job.json');
  assert.equal((JSON.parse(ok.jobJson!) as { bottom_tolerance_zones: unknown[] }).bottom_tolerance_zones.length, 6);
});

test('finding 2: a renamed calibration model is refused; copies keep their zones', () => {
  const stl = buildFootCalibrationStl();
  assert.throws(() => footCalibrationZones([modelFromStl('Würfeltest', stl)]), fails('foot-calibration-renamed'));
  assert.throws(() => footCalibrationZones([modelFromStl(`${CAL_NAME}_7`, stl)]), fails('foot-calibration-renamed'));
  for (const copy of [`${CAL_NAME} (2)`, `${CAL_NAME} Copy`, `${CAL_NAME} Copy 3`, `${CAL_NAME} Kopie 2`, `${CAL_NAME} Copy Copy`]) {
    const zones = footCalibrationZones([modelFromStl(copy, stl)]);
    assert.deepEqual(zones.map((z) => z.toleranceMm), CAL_VALUES, copy);
  }
  // Only the generated mesh is recognised: another model of 384 triangles is a normal part.
  const other = modelFromStl('Würfeltest', stl);
  assert.equal(isFootCalibrationMesh(other), true);
  assert.equal(isFootCalibrationMesh({ ...other, geometry: { ...other.geometry, size: new THREE.Vector3(42, 26, 6) } }), false);
  assert.equal(isFootCalibrationMesh({ ...other, polygonCount: 383 }), false);
  assert.deepEqual(footCalibrationZones([cubeModel('other', 10)]), []);
  // `scene slice` passes no mesh data yet, so there a renamed model is only skipped (see R8-5 protocol).
  assert.deepEqual(footCalibrationZones([asVoxlModel(modelFromStl('Würfeltest', stl))]), []);
});

test('finding 3: only the complete name format counts', () => {
  const head = 'RayCraft-Fusskalibrierung_0_-0.05_-0.1_-0.15_-0.2';
  assert.equal(parseFootCalibrationName(`${head}_0.2e1`), null, 'no partial number');
  assert.equal(parseFootCalibrationName(`${head}_-0.25_7`), null, 'no seventh value');
  assert.equal(parseFootCalibrationName(`${head}_-0.25x`), null);
  assert.equal(parseFootCalibrationName(`${head}_-.25`), null);
  assert.equal(parseFootCalibrationName(`${head}_01`), null);
  assert.equal(parseFootCalibrationName(`Mein ${CAL_NAME}`), null, 'nothing before the prefix');
  assert.deepEqual(parseFootCalibrationName(`${CAL_NAME}.stl`), CAL_VALUES);
  assert.deepEqual(parseFootCalibrationName(` ${CAL_NAME} Copy 2 `), CAL_VALUES);
  assert.deepEqual(parseFootCalibrationName(`${CAL_NAME} (3)`), CAL_VALUES);
  assert.equal(parseFootCalibrationName(`${CAL_NAME} (x)`), null);
});

test('finding 4: tilted or scaled calibration cubes are refused, turning about Z is fine', () => {
  const check = (edit: (m: LoadedModel) => void) => {
    const model = modelFromStl(CAL_NAME, buildFootCalibrationStl());
    edit(model);
    return model;
  };
  for (const tilt of [(m: LoadedModel) => { m.transform.rotation.x = Math.PI / 2; }, (m: LoadedModel) => { m.transform.rotation.y = (10 * Math.PI) / 180; }]) {
    const model = check(tilt);
    assert.throws(() => footCalibrationZones([model]), fails('foot-calibration-tilted'));
    assert.throws(() => footCalibrationZones([asVoxlModel(model)]), fails('foot-calibration-tilted'), 'scene slice too');
  }
  for (const s of [[2, 2, 2], [0.8, 0.8, 0.8], [1, 1, 1.2], [-1, 1, 1]]) {
    const model = check((m) => m.transform.scale.set(s[0], s[1], s[2]));
    assert.throws(() => footCalibrationZones([model]), fails('foot-calibration-scaled'), s.join(','));
    assert.throws(() => footCalibrationZones([asVoxlModel(model)]), fails('foot-calibration-scaled'), 'scene slice too');
  }
  for (const deg of [90, 180, 10]) {
    const model = check((m) => { m.transform.rotation.z = (deg * Math.PI) / 180; });
    assert.equal(footCalibrationZones([model]).length, 6, `${deg}° about Z`);
  }
});

test('the messages of every calibration refusal are English text with the remedy', () => {
  assert.equal(footCalibrationErrorCode('slice failed: foot-calibration-zone-occupied: calibration zone 2 on layer 1'), 'foot-calibration-zone-occupied');
  assert.equal(footCalibrationErrorCode(new Error('other')), null);
  assert.throws(() => footCalibrationZones([modelFromStl('x', buildFootCalibrationStl())]), /original name/);
});
