import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

import { addPrinterProfileFromPreset, getProfileStoreSnapshot, type MaterialProfile } from '@/features/profiles/profileStore';
import {
  assertDimensionalCompensation,
  materialBottomToleranceMm,
  pickBottomToleranceMm,
  scaleCompensationFactor,
} from '@/features/profiles/dimensionalCompensation';
import { runSliceExportOrchestrator } from '../sliceExportOrchestrator';
import {
  buildNativeSliceJob,
  resolveBottomToleranceLayerCount,
  resolveDimensionalCompensation,
  resolveSliceLayerCount,
  type AssembledSliceJob,
} from '../sliceJobAssembly';
import { toNativeMetadataPayload } from '../tauri/nativeSlicerBridge';
import { installFakeWindow } from '@/utils/__tests__/helpers/fakeWindow';
import { cubeModel } from './helpers/captureAppSliceJob';
import { fakeSliceMeshStore, NOT_A_STORE_COMMAND } from './helpers/fakeSliceMeshStore';
import { appMaterial, material } from './helpers/sliceJobFixtures';

const COMPENSATION_KEYS = ['scale_compensation_pct', 'bottom_tolerance_mm', 'bottom_tolerance_layers'];

function printer(presetId: string) {
  const id = addPrinterProfileFromPreset(presetId);
  const stored = getProfileStoreSnapshot().printerProfiles.find((entry) => entry.id === id);
  assert.ok(stored, `printer ${presetId} was not stored`);
  return stored;
}

async function captureJobAndMesh(presetId: string, overrides: Partial<MaterialProfile>) {
  const printerProfile = printer(presetId);
  const materialProfile = {
    ...appMaterial(printerProfile, material({ label: 'compensation', ditherEnabled: false })),
    ...overrides,
  };
  const cube = cubeModel('compensation-cube', 10);
  cube.transform.position.x += 40;

  let job: Record<string, unknown> | undefined;
  let mesh: Float32Array | undefined;
  const reachedSlicer = new Error('captured native slice job');
  const store = fakeSliceMeshStore();
  const invoke = async (command: string, args?: unknown, options?: { headers?: Record<string, string> }) => {
    switch (command) {
      case 'plugin:event|listen':
        return 1;
      case 'plugin:event|unlisten':
        return undefined;
      case 'slice_solid_native_to_temp_path': {
        const input = store.takeSliceInput(args);
        job = JSON.parse(input.jobJson) as Record<string, unknown>;
        mesh = new Float32Array(input.bytes.buffer.slice(input.bytes.byteOffset, input.bytes.byteOffset + input.bytes.byteLength));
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
    await runSliceExportOrchestrator({
      models: [cube],
      printerProfile,
      materialProfile,
      filenameBase: 'compensation',
      outputMode: 'return',
    }).catch((error: unknown) => {
      if (error !== reachedSlicer) throw error;
    });
  } finally {
    restoreWindow();
  }
  assert.ok(job && mesh, 'the orchestrator never reached the native slicer');
  return { job, mesh };
}

function maxCoordinate(mesh: Float32Array, axis: 0 | 1 | 2) {
  let max = -Infinity;
  for (let i = axis; i < mesh.length; i += 3) max = Math.max(max, mesh[i]);
  return max;
}

test('the factor is 1 + pct / 100, so 0.25 % is 100.25 %', () => {
  assert.equal(scaleCompensationFactor(0.25), 1.0025);
  assert.equal(scaleCompensationFactor(0), 1);
});

test('a profile saved before bottomToleranceMm reads as 0 and stays without the field', () => {
  assert.equal(materialBottomToleranceMm({}), 0);
  assert.deepEqual(pickBottomToleranceMm({}), {});
  assert.deepEqual(pickBottomToleranceMm({ bottomToleranceMm: 0 }), {});
  assert.deepEqual(pickBottomToleranceMm({ bottomToleranceMm: 'x' }), {});
  assert.deepEqual(pickBottomToleranceMm({ bottomToleranceMm: -0.15 }), { bottomToleranceMm: -0.15 });
});

test('out-of-range or non-finite compensation is refused', () => {
  assert.throws(() => assertDimensionalCompensation({ x: 6, y: 0, z: 0 }, 0), /outside ±5 %/);
  assert.throws(() => assertDimensionalCompensation({ x: 0, y: Number.NaN, z: 0 }, 0), /Scale compensation Y/);
  assert.throws(() => assertDimensionalCompensation({ x: 0, y: 0, z: 0 }, -1.5), /outside ±1 mm/);
  assert.doesNotThrow(() => assertDimensionalCompensation({ x: 0.25, y: 0.25, z: 0 }, -0.15));
});

test('the bottom tolerance covers the bottom and transition layers, format settings first', () => {
  const goo = JSON.stringify({ material: { bottomLayerCount: 4 }, goo: { transitionLayerCount: 3 }, ctb: { transitionLayerCount: 9 } });
  assert.equal(resolveBottomToleranceLayerCount(goo, '.goo'), 7);
  const ctb = JSON.stringify({ material: { bottomLayerCount: 5 }, ctb: { transitionLayerCount: 2 } });
  assert.equal(resolveBottomToleranceLayerCount(ctb, '.ctb'), 7);
  assert.equal(resolveBottomToleranceLayerCount(JSON.stringify({ material: { bottomLayerCount: 6 } }), '.nanodlp'), 6);
});

test('an uncompensated material adds no field to the job', () => {
  const fields = resolveDimensionalCompensation(
    { scaleCompensationPct: { x: 0, y: 0, z: 0 } } as MaterialProfile,
    JSON.stringify({ material: { bottomLayerCount: 4 } }),
    '.goo',
  );
  assert.deepEqual(fields, {});
});

test('the layer count covers the Z-scaled height and the build height is enforced', () => {
  const printerProfile = { buildVolumeMm: { width: 200, depth: 100, height: 30.1 } } as never;
  assert.equal(resolveSliceLayerCount({ maxZMm: 30, printerProfile, layerHeightMm: 0.05 }).totalLayers, 600);
  assert.throws(
    () => resolveSliceLayerCount({ maxZMm: 30, printerProfile, layerHeightMm: 0.05, scaleZPct: 1 }),
    /above the printer's 30.1 mm build height/,
  );
  const tall = { buildVolumeMm: { width: 200, depth: 100, height: 220 } } as never;
  assert.equal(resolveSliceLayerCount({ maxZMm: 30, printerProfile: tall, layerHeightMm: 0.05, scaleZPct: 1 }).totalLayers, 606);
});

test('compensation fields reach the native payload and Rust declares them', () => {
  const assembled = {
    antiAliasing: { antiAliasingLevel: 'Off' },
    layerDataKind: 'rle',
    scaleCompensationPct: { x: 0.25, y: 0.25, z: 0 },
    bottomToleranceMm: -0.15,
    bottomToleranceLayers: 7,
  } as unknown as AssembledSliceJob;
  const job = buildNativeSliceJob(assembled, { pngCompressionMode: 'auto', aaOnSupportsFallback: false, modelTriangleCount: 0 });
  const payload = toNativeMetadataPayload({ ...job, trianglesXYZ: new Float32Array(0) } as never) as Record<string, unknown>;
  assert.deepEqual(payload.scale_compensation_pct, { x: 0.25, y: 0.25, z: 0 });
  assert.equal(payload.bottom_tolerance_mm, -0.15);
  assert.equal(payload.bottom_tolerance_layers, 7);

  const rust = readFileSync(new URL('../../../../src-tauri/src/main.rs', import.meta.url), 'utf8');
  const struct = rust.slice(rust.indexOf('struct SliceJobMetadata {'), rust.indexOf('\n}', rust.indexOf('struct SliceJobMetadata {')));
  for (const key of COMPENSATION_KEYS) {
    assert.match(struct, new RegExp(`\\b${key}:`), `SliceJobMetadata declares ${key}`);
  }
});

test('taper and calibration zones reach the native payload and Rust declares them', () => {
  const zone = { xMinMm: -23, yMinMm: 1, xMaxMm: -9, yMaxMm: 15, toleranceMm: -0.1 };
  const assembled = {
    antiAliasing: { antiAliasingLevel: 'Off' },
    layerDataKind: 'rle',
    bottomToleranceMm: 0,
    bottomToleranceLayers: 7,
    bottomToleranceTaper: 'linear',
    bottomToleranceZones: [zone],
  } as unknown as AssembledSliceJob;
  const job = buildNativeSliceJob(assembled, { pngCompressionMode: 'auto', aaOnSupportsFallback: false, modelTriangleCount: 0 });
  const payload = toNativeMetadataPayload({ ...job, trianglesXYZ: new Float32Array(0) } as never) as Record<string, unknown>;
  assert.equal(payload.bottom_tolerance_mm, 0);
  assert.equal(payload.bottom_tolerance_layers, 7);
  assert.equal(payload.bottom_tolerance_taper, 'linear');
  assert.deepEqual(payload.bottom_tolerance_zones, [{ x_min_mm: -23, y_min_mm: 1, x_max_mm: -9, y_max_mm: 15, tolerance_mm: -0.1 }]);

  const rust = readFileSync(new URL('../../../../src-tauri/src/main.rs', import.meta.url), 'utf8');
  const struct = rust.slice(rust.indexOf('struct SliceJobMetadata {'), rust.indexOf('\n}', rust.indexOf('struct SliceJobMetadata {')));
  for (const key of ['bottom_tolerance_taper', 'bottom_tolerance_zones']) {
    assert.match(struct, new RegExp(`\\b${key}:`), `SliceJobMetadata declares ${key}`);
  }
});

test('the app job for the Saturn 16K GOO carries the compensation and an unscaled mesh', async () => {
  const { job, mesh } = await captureJobAndMesh('elegoo-saturn-4-ultra-16k-goo', {
    scaleCompensationPct: { x: 0.25, y: 0.25, z: 1 },
    bottomToleranceMm: -0.15,
  });
  assert.deepEqual(job.scale_compensation_pct, { x: 0.25, y: 0.25, z: 1 });
  assert.equal(job.bottom_tolerance_mm, -0.15);
  const metadata = JSON.parse(job.metadata_json as string) as Record<string, Record<string, number>>;
  const transition = metadata.goo?.transitionLayerCount ?? 0;
  assert.equal(job.bottom_tolerance_layers, metadata.material.bottomLayerCount + transition);
  // The engine scales; the mesh the app sends stays as modelled.
  assert.ok(Math.abs(maxCoordinate(mesh, 0) - 45) < 1e-3, `max x ${maxCoordinate(mesh, 0)}`);
  assert.ok(Math.abs(maxCoordinate(mesh, 2) - 10) < 1e-3, `max z ${maxCoordinate(mesh, 2)}`);
  const layerHeight = job.layer_height_mm as number;
  assert.equal(job.total_layers, Math.ceil((10 * 1.01) / layerHeight));
});

test('the app job for a NanoDLP printer compensates the burn-in layers only', async () => {
  // NanoDLP's TransitionalLayer is an on/off switch in the resin profile, not a
  // layer count, and the app does not put it in the job: only the burn-in count.
  const { job } = await captureJobAndMesh('concepts3d-athena2-16k8b-nanodlp', { bottomToleranceMm: -0.15 });
  assert.equal(job.output_format, '.nanodlp');
  assert.equal(job.bottom_tolerance_mm, -0.15);
  const metadata = JSON.parse(job.metadata_json as string) as Record<string, Record<string, unknown>>;
  assert.equal(metadata.ctb, undefined);
  assert.equal(metadata.material.transitionLayerCount, undefined);
  assert.equal(job.bottom_tolerance_layers, metadata.material.bottomLayerCount);
});

test('the app job without compensation carries none of the new fields', async () => {
  const { job } = await captureJobAndMesh('elegoo-saturn-4-ultra-16k-goo', {});
  for (const key of COMPENSATION_KEYS) {
    assert.equal(key in job, false, `${key} absent`);
  }
});
