import assert from 'node:assert/strict';
import test from 'node:test';

import { addPrinterProfileFromPreset, getProfileStoreSnapshot } from '@/features/profiles/profileStore';
import { runSliceExportOrchestrator } from '../sliceExportOrchestrator';
import { installFakeWindow } from '@/utils/__tests__/helpers/fakeWindow';
import { cubeModel } from './helpers/captureAppSliceJob';
import { fakeSliceMeshStore, NOT_A_STORE_COMMAND } from './helpers/fakeSliceMeshStore';
import { appMaterial, material } from './helpers/sliceJobFixtures';

function printer(presetId: string) {
  const id = addPrinterProfileFromPreset(presetId);
  const stored = getProfileStoreSnapshot().printerProfiles.find((entry) => entry.id === id);
  assert.ok(stored, `printer ${presetId} was not stored`);
  return stored;
}

async function captureJobAndMesh(presetId: string, offsetMm: { x: number; y: number }) {
  const printerProfile = printer(presetId);
  const materialProfile = appMaterial(printerProfile, material({ label: 'orientation', ditherEnabled: false }));
  const cube = cubeModel('offset-cube', 10);
  cube.transform.position.x += offsetMm.x;
  cube.transform.position.y += offsetMm.y;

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
      filenameBase: 'orientation',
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

function xyCentre(mesh: Float32Array) {
  let minX = Infinity; let maxX = -Infinity; let minY = Infinity; let maxY = -Infinity;
  for (let i = 0; i < mesh.length; i += 3) {
    minX = Math.min(minX, mesh[i]); maxX = Math.max(maxX, mesh[i]);
    minY = Math.min(minY, mesh[i + 1]); maxY = Math.max(maxY, mesh[i + 1]);
  }
  return { x: (minX + maxX) / 2, y: (minY + maxY) / 2 };
}

test('Saturn 4 Ultra 16K GOO hands the slicer the CHITUBOX orientation for an off-centre part', async () => {
  const { job, mesh } = await captureJobAndMesh('elegoo-saturn-4-ultra-16k-goo', { x: 40, y: 20 });
  assert.equal(job.output_format, '.goo');
  assert.equal(job.format_version, 'v3.0');
  assert.equal(job.mirror_x, true);
  assert.equal(job.mirror_y, false);
  assert.ok(Math.abs((job.build_width_mm as number) - 211.68) < 1e-6, `build width ${job.build_width_mm}`);
  assert.ok(Math.abs((job.build_depth_mm as number) - 118.37) < 1e-6, `build depth ${job.build_depth_mm}`);
  const metadata = JSON.parse(job.metadata_json as string) as { printer: Record<string, unknown> };
  assert.equal(metadata.printer.mirrorX, true);
  assert.equal(metadata.printer.mirrorY, false);

  // The plate position reaches the slicer in plate millimetres; mirroring happens there.
  const centre = xyCentre(mesh);
  assert.ok(Math.abs(centre.x - 40) < 1e-3, `x centre ${centre.x}`);
  assert.ok(Math.abs(centre.y - 20) < 1e-3, `y centre ${centre.y}`);
});

test('Saturn 4 Ultra 16K CTB keeps its orientation', async () => {
  const { job } = await captureJobAndMesh('elegoo-saturn-4-ultra-16k-ctb', { x: 40, y: 20 });
  assert.equal(job.output_format, '.ctb');
  assert.equal(job.mirror_x, false);
  assert.equal(job.mirror_y, true);
});
