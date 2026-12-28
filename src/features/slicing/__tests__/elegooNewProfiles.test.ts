import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';

import { addPrinterProfileFromPreset, getProfileStoreSnapshot } from '@/features/profiles/profileStore';
import { getProfileNetworkUiAdapter } from '@/features/plugins/pluginRegistry';
import { resolveSlicingFormatDefinition } from '../formats/registry';
import { runSliceExportOrchestrator } from '../sliceExportOrchestrator';
import { installFakeWindow } from '@/utils/__tests__/helpers/fakeWindow';
import { cubeModel } from './helpers/captureAppSliceJob';
import { fakeSliceMeshStore, NOT_A_STORE_COMMAND } from './helpers/fakeSliceMeshStore';
import { appMaterial, material } from './helpers/sliceJobFixtures';

const FILES = ['plugins/elegoo/printers/saturn-series.json', 'plugins/elegoo/printers/mars-series.json', 'plugins/elegoo/printers/jupiter-series.json'];

type Entry = { presetId: string; profileVersion: number; buildVolumeMm: { height: number }; display: Record<string, unknown>; networkSupport: string | null } & Record<string, unknown>;

const readCurrent = (file: string) => JSON.parse(readFileSync(file, 'utf8')) as Entry[];
const canon = (value: unknown): unknown => Array.isArray(value)
  ? value.map(canon)
  : value && typeof value === 'object'
    ? Object.fromEntries(Object.keys(value).sort().map((key) => [key, canon((value as Record<string, unknown>)[key])]))
    : value;
const checksum = (entry: unknown) => createHash('sha256').update(JSON.stringify(canon(entry))).digest('hex').slice(0, 16);

// Fixed expected values: SHA-256 (first 16 hex) of each existing profile (keys sorted), computed from commit 41d58d38.
// Mars 5 GOO is the intended change: build height 150 and profileVersion + 1. Update only on purpose.
const EXISTING: Array<[string, string]> = [
  ['elegoo-saturn-4-ultra-16k-ctb', '062c8edda6f33af6'],
  ['elegoo-saturn-4-ultra-16k-goo', '97f4a0a8bb8ab96d'],
  ['elegoo-saturn-4-ultra-ctb', '4b6c90a87d9588dd'],
  ['elegoo-saturn-4-goo', '81d1581bd80399cd'],
  ['elegoo-saturn-3-ultra-ctb', '1dda3c1c1d1e5de9'],
  ['elegoo-saturn-3-ctb', 'bd60ae32f03c197f'],
  ['elegoo-saturn-2-14k-ctb', '31bfd9a9af0f8871'],
  ['elegoo-saturn-2-ctb', 'da434afd8cdf3992'],
  ['elegoo-mars-5-ultra-ctb', '2e4ec89c5a5c1e03'],
  ['elegoo-mars-5-goo', '8d81499ae09871cf'],
  ['elegoo-mars-4-ultra-ctb', 'e72963217ce03b9f'],
  ['elegoo-mars-4-max-goo', 'b8afe90cfd6d1acb'],
  ['elegoo-mars-4-dlp-goo', 'f2432caacc413cc1'],
  ['elegoo-mars-4-goo', 'e5d77d244a5719d8'],
  ['elegoo-mars-3-pro-ctb', '87dddb5f88bf8525'],
  ['elegoo-mars-3-ctb', '23b7e26a30320934'],
  ['elegoo-mars-2-pro-ctb', '562e318f18447291'],
  ['elegoo-mars-2-ctb', 'cf1c3added9ff878'],
  ['elegoo-jupiter-2-goo', 'ad0b84038455c11e'],
  ['elegoo-jupiter-se-ctb', '4c633b65b4b1f7ac'],
  ['elegoo-jupiter-ctb', 'b1c66691b3c2fe3e'],
];

const NEW_GOO = [
  { id: 'elegoo-saturn-3-ultra-goo', mode: 'twostage', ctb: 'elegoo-saturn-3-ultra-ctb' },
  { id: 'elegoo-saturn-4-ultra-goo', mode: 'tilting', ctb: 'elegoo-saturn-4-ultra-ctb' },
  { id: 'elegoo-mars-5-ultra-goo', mode: 'tilting', ctb: 'elegoo-mars-5-ultra-ctb' },
];
// Pixel mirroring as CHITUBOX lays out the part: 180° (false/true) for Saturn 3 Ultra,
// Saturn 4 Ultra and Mars 5 Ultra; 16K, Saturn 4 and Mars 5 keep true/false.
const ROTATED = { mirrorX: false, mirrorY: true };
const UNROTATED = { mirrorX: true, mirrorY: false };
const NEW_LUMEN = [
  { id: 'elegoo-saturn-4-ultra-16k-lumen', height: 220, ...UNROTATED },
  { id: 'elegoo-saturn-4-ultra-lumen', height: 220, ...ROTATED },
  { id: 'elegoo-saturn-4-lumen', height: 220, ...UNROTATED },
  { id: 'elegoo-saturn-3-ultra-lumen', height: 260, ...ROTATED },
  { id: 'elegoo-mars-5-lumen', height: 150, ...UNROTATED },
  { id: 'elegoo-mars-5-ultra-lumen', height: 165, ...ROTATED },
];

function allCurrent(): Entry[] {
  return FILES.flatMap(readCurrent);
}

test('the new preset ids exist exactly once', () => {
  const ids = allCurrent().map((entry) => entry.presetId);
  assert.equal(new Set(ids).size, ids.length, 'preset ids are not unique');
  for (const wanted of [...NEW_GOO.map((p) => p.id), ...NEW_LUMEN.map((p) => p.id)]) {
    assert.equal(ids.filter((id) => id === wanted).length, 1, wanted);
  }
});

test('existing elegoo profiles are unchanged except the Mars 5 height and version', () => {
  const current = FILES.flatMap(readCurrent);
  for (const [presetId, expected] of EXISTING) {
    const now = current.find((entry) => entry.presetId === presetId);
    assert.ok(now, `${presetId} disappeared`);
    assert.equal(checksum(now), expected, `${presetId} changed`);
  }
  const mars5 = current.find((entry) => entry.presetId === 'elegoo-mars-5-goo')!;
  assert.equal(mars5.buildVolumeMm.height, 150);
  // order of the existing entries is kept (per file, as in commit 41d58d38)
  const known = new Set(EXISTING.map(([id]) => id));
  const keptOrder = FILES.flatMap(readCurrent).map((e) => e.presetId).filter((id) => known.has(id));
  assert.deepEqual(keptOrder, EXISTING.map(([id]) => id));
});

test('each new entry follows the profile of the same printer', () => {
  const ids = allCurrent().map((entry) => entry.presetId);
  const after = (anchor: string, wanted: string) => assert.equal(ids[ids.indexOf(anchor) + 1] === wanted || ids[ids.indexOf(anchor) + 2] === wanted, true, `${wanted} after ${anchor}`);
  after('elegoo-saturn-4-ultra-16k-goo', 'elegoo-saturn-4-ultra-16k-lumen');
  after('elegoo-saturn-4-ultra-ctb', 'elegoo-saturn-4-ultra-goo');
  after('elegoo-saturn-4-ultra-ctb', 'elegoo-saturn-4-ultra-lumen');
  after('elegoo-saturn-4-goo', 'elegoo-saturn-4-lumen');
  after('elegoo-saturn-3-ultra-ctb', 'elegoo-saturn-3-ultra-goo');
  after('elegoo-saturn-3-ultra-ctb', 'elegoo-saturn-3-ultra-lumen');
  after('elegoo-mars-5-ultra-ctb', 'elegoo-mars-5-ultra-goo');
  after('elegoo-mars-5-ultra-ctb', 'elegoo-mars-5-ultra-lumen');
  after('elegoo-mars-5-goo', 'elegoo-mars-5-lumen');
});

test('the new GOO profiles copy the device data of the CTB profile of the same printer', () => {
  const entries = allCurrent();
  for (const { id, mode, ctb } of NEW_GOO) {
    const goo = entries.find((e) => e.presetId === id)!;
    const base = entries.find((e) => e.presetId === ctb)!;
    const { display: gooDisplay, presetId: _a, name: _b, profileVersion, ...gooRest } = goo;
    const { display: ctbDisplay, presetId: _c, name: _d, profileVersion: _e, ...ctbRest } = base;
    assert.deepEqual(gooRest, ctbRest, `${id} device data`);
    assert.equal(profileVersion, 1);
    assert.equal(gooRest.networkSupport, 'sdcp');
    assert.deepEqual(gooDisplay, {
      resolutionX: ctbDisplay.resolutionX,
      resolutionY: ctbDisplay.resolutionY,
      outputFormat: '.goo',
      formatVersion: 'v3.0',
      settingsMode: mode,
      ...ROTATED,
    });
  }
});

async function captureJob(presetId: string) {
  const profileId = addPrinterProfileFromPreset(presetId);
  const printerProfile = getProfileStoreSnapshot().printerProfiles.find((entry) => entry.id === profileId);
  assert.ok(printerProfile, `printer ${presetId} was not stored`);
  const materialProfile = appMaterial(printerProfile, material({ label: 'new-profile', ditherEnabled: false }));
  const cube = cubeModel('cube', 10);
  let job: Record<string, unknown> | undefined;
  const reachedSlicer = new Error('captured native slice job');
  const store = fakeSliceMeshStore();
  const invoke = async (command: string, args?: unknown, options?: { headers?: Record<string, string> }) => {
    switch (command) {
      case 'plugin:event|listen': return 1;
      case 'plugin:event|unlisten': return undefined;
      case 'slice_solid_native_to_temp_path': {
        job = JSON.parse(store.takeSliceInput(args).jobJson) as Record<string, unknown>;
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
    await runSliceExportOrchestrator({ models: [cube], printerProfile, materialProfile, filenameBase: 'new-profile', outputMode: 'return' })
      .catch((error: unknown) => { if (error !== reachedSlicer) throw error; });
  } finally {
    restoreWindow();
  }
  assert.ok(job, 'the orchestrator never reached the native slicer');
  return { job, printerProfile };
}

const heightOf = (job: Record<string, unknown>) => {
  const metadata = JSON.parse(job.metadata_json as string) as { printer: { buildVolumeMm: { height: number } } };
  return metadata.printer.buildVolumeMm.height;
};

const modeOf = (job: Record<string, unknown>) => {
  const metadata = JSON.parse(job.metadata_json as string) as { printer: Record<string, unknown> };
  return metadata.printer.settingsMode ?? job.settings_mode;
};

for (const { id, mode, ctb } of NEW_GOO) {
  test(`${id} produces a V3.0 GOO job`, async () => {
    const { job } = await captureJob(id);
    const base = allCurrent().find((e) => e.presetId === ctb)!;
    assert.equal(job.output_format, '.goo');
    assert.equal(job.format_version, 'v3.0');
    assert.equal(modeOf(job), mode);
    assert.equal(job.mirror_x, false);
    assert.equal(job.mirror_y, true);
    assert.equal(heightOf(job), base.buildVolumeMm.height);
  });
}

// beta.11: V3.0 profiles for Saturn 4 and Mars 5 next to the V1.2 profiles, which stay as they are.
const NEW_GOO_V30 = [
  { id: 'elegoo-saturn-4-goo-v30', v12: 'elegoo-saturn-4-goo', name: 'Saturn 4 · GOO V3.0' },
  { id: 'elegoo-mars-5-goo-v30', v12: 'elegoo-mars-5-goo', name: 'Mars 5 · GOO V3.0' },
];

test('the V3.0 profiles for Saturn 4 and Mars 5 copy the V1.2 profile and only add formatVersion v3.0', () => {
  const entries = allCurrent();
  const ids = entries.map((entry) => entry.presetId);
  for (const { id, v12, name } of NEW_GOO_V30) {
    assert.equal(ids.filter((entry) => entry === id).length, 1, id);
    const v30 = entries.find((e) => e.presetId === id)!;
    const base = entries.find((e) => e.presetId === v12)!;
    assert.equal(v30.name, name);
    assert.equal(v30.profileVersion, 1);
    const { display: v30Display, presetId: _a, name: _b, profileVersion: _c, ...v30Rest } = v30;
    const { display: baseDisplay, presetId: _d, name: _e, profileVersion: _f, ...baseRest } = base;
    assert.deepEqual(v30Rest, baseRest, `${id} device data`);
    assert.equal(baseDisplay.formatVersion, undefined, `${v12} stays V1.2`);
    assert.deepEqual(v30Display, { ...baseDisplay, formatVersion: 'v3.0' });
  }
});

for (const { id, v12 } of NEW_GOO_V30) {
  test(`${id} produces a V3.0 twostage GOO job, ${v12} stays V1.2`, async () => {
    const { job } = await captureJob(id);
    assert.equal(job.output_format, '.goo');
    assert.equal(job.format_version, 'v3.0');
    assert.equal(modeOf(job), 'twostage');
    assert.equal(job.mirror_x, false);
    assert.equal(job.mirror_y, true);
    const { job: old } = await captureJob(v12);
    assert.notEqual(old.format_version, 'v3.0');
  });
}

for (const { id, height, mirrorX, mirrorY } of NEW_LUMEN) {
  test(`${id} produces a LUMEN job without network upload`, async () => {
    const { job, printerProfile } = await captureJob(id);
    assert.equal(job.output_format, '.lumen');
    assert.equal(job.format_version, 'v1');
    assert.equal(modeOf(job), 'standard');
    assert.equal(job.mirror_x, mirrorX);
    assert.equal(job.mirror_y, mirrorY);
    assert.equal(heightOf(job), height);
    assert.ok(!printerProfile.networkSupport, 'no network support');
    assert.ok(!getProfileNetworkUiAdapter(printerProfile.networkSupport), 'no upload adapter');
    const definition = resolveSlicingFormatDefinition({ printerProfile } as Parameters<typeof resolveSlicingFormatDefinition>[0]);
    assert.equal(definition?.pluginId, 'lumen');
    assert.equal(definition?.outputFormat, '.lumen');
  });
}
