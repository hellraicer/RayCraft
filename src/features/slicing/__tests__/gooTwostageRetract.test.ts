import assert from 'node:assert/strict';
import test from 'node:test';

import { addPrinterProfileFromPreset, getProfileStoreSnapshot } from '@/features/profiles/profileStore';
import { captureAppSliceJob, cubeModel } from './helpers/captureAppSliceJob';
import { appMaterial } from './helpers/sliceJobFixtures';

// GOO two-stage form: "Retract Distance 2" (normal and burn-in, default 1.5 mm)
// lands where the GOO encoder reads it; stored materials without it get 1.5.
async function gooMetadata(presetId: string, stored: Record<string, number>) {
  const profileId = addPrinterProfileFromPreset(presetId);
  const printer = getProfileStoreSnapshot().printerProfiles.find((entry) => entry.id === profileId);
  assert.ok(printer, `printer ${presetId} was not stored`);
  const raw = { name: 'retract2', ...stored, antiAliasingSettings: { ditherEnabled: false, ditherBitDepth: 4, ditherDeviceGamma: 2.2 }, localSettingsByOutput: { '.goo': stored } } as never;
  const job = await captureAppSliceJob({ models: [cubeModel('cube', 10)], printerProfile: printer, materialProfile: appMaterial(printer, raw), extraOptions: { antiAliasing: { preset: 'raw' } } });
  return (JSON.parse(job.metadata_json) as { goo: Record<string, unknown> }).goo;
}

test('a stored two-stage GOO material without retract distance 2 gets the 1.5 mm default', async () => {
  const goo = await gooMetadata('elegoo-saturn-4-goo', { liftDistanceMm: 3, liftDistance2Mm: 4 });
  assert.equal(goo.retractDistance2Mm, 1.5);
  assert.equal(goo.bottomRetractDistance2Mm, 1.5);
});

test('a set retract distance 2 reaches the GOO metadata (Mars 5 as CHITUBOX: 2 mm)', async () => {
  const goo = await gooMetadata('elegoo-mars-5-goo', { liftDistanceMm: 2, liftDistance2Mm: 3, retractDistance2Mm: 2, bottomRetractDistance2Mm: 2 });
  assert.equal(goo.retractDistance2Mm, 2);
  assert.equal(goo.bottomRetractDistance2Mm, 2);
});
