import assert from 'node:assert/strict';
import test from 'node:test';

import {
  addMaterialProfile,
  addPrinterProfileFromPreset,
  getProfileStoreSnapshot,
  removeMaterialProfile,
  removePrinterProfile,
  type MaterialProfile,
} from '../profileStore';
import { materialFieldsFromBundle } from '../materialBundleImport';
import { installExternalProfilePlugin, uninstallExternalProfilePlugin } from '@/features/plugins/pluginRegistry';

const PLUGIN_ID = 'test.material-bundle-import';
const materialById = (id: string) => getProfileStoreSnapshot().materialProfiles.find((m) => m.id === id);

/** Fields an import does not take over on purpose (see materialBundleImport.ts). */
const EXCLUDED = ['id', 'printerProfileId', 'locked', 'compatiblePrinterProfileIds'] as const;
const comparable = (m: MaterialProfile | undefined) => {
  const copy: Record<string, unknown> = { ...m };
  for (const key of EXCLUDED) delete copy[key];
  return copy;
};

function withPrinters(run: (owner: string, other: string) => void) {
  installExternalProfilePlugin({
    schemaVersion: 1,
    id: PLUGIN_ID,
    name: 'Bundle Import',
    version: '1.0.0',
    printerPresets: [{
      presetId: 'test.bundle-import-printer',
      profileVersion: 1,
      manufacturer: 'Test',
      name: 'Bundle Printer',
      buildVolumeMm: { width: 100, depth: 60, height: 120 },
      display: { resolutionX: 2048, resolutionY: 1152, outputFormat: '.png' },
    }],
  });
  const owner = addPrinterProfileFromPreset('test.bundle-import-printer');
  const other = addPrinterProfileFromPreset('test.bundle-import-printer');
  try {
    run(owner, other);
  } finally {
    removePrinterProfile(other);
    removePrinterProfile(owner);
    uninstallExternalProfilePlugin(PLUGIN_ID);
  }
}

test('material bundle export -> import keeps every field but id, printer, lock and sharing', () => {
  withPrinters((owner, other) => {
    const sourceId = addMaterialProfile(owner, {
      name: 'Grey Resin',
      brand: 'ELEGOO',
      color: '#808080',
      currencyCode: 'EUR',
      bottlePrice: 29.9,
      bottleCapacityMl: 500,
      resinFamily: 'abs-like',
      scaleCompensationPct: { x: 0.2, y: 0.3, z: -0.1 },
      bottomToleranceMm: -0.15,
      bottomToleranceTaper: 'linear',
      footCompensationBy: 'printer',
      layerHeightMm: 0.03,
      normalExposureSec: 2.1,
      bottomExposureSec: 25,
      bottomLayerCount: 4,
      liftDistanceMm: 5,
      liftSpeedMmMin: 70,
      retractSpeedMmMin: 160,
      minimumAaAlphaPercent: 40,
      locked: true,
      compatiblePrinterProfileIds: [other],
    });
    // Export writes the stored profile as-is.
    const exported = JSON.parse(JSON.stringify({ version: 1, material: materialById(sourceId) }));
    const importedId = addMaterialProfile(other, materialFieldsFromBundle(exported, 'Material 1', undefined));
    try {
      const imported = materialById(importedId);
      assert.deepEqual(comparable(imported), comparable(materialById(sourceId)));
      assert.equal(imported?.bottomToleranceMm, -0.15);
      assert.equal(imported?.bottomToleranceTaper, 'linear');
      assert.equal(imported?.footCompensationBy, 'printer');
      assert.equal(imported?.color, '#808080');
      assert.equal(imported?.locked, false);
      assert.equal(imported?.compatiblePrinterProfileIds, undefined);
    } finally {
      removeMaterialProfile(importedId);
      removeMaterialProfile(sourceId);
    }
  });
});

test('an old bundle without the new fields imports as before', () => {
  const fields = materialFieldsFromBundle({
    version: 1,
    material: { name: ' Old ', brand: 'B', layerHeightMm: 0.05, bottomLayerCount: 3.6, minimumAaAlphaPercent: 150 },
  }, 'Material 2', undefined);
  for (const key of ['bottomToleranceMm', 'bottomToleranceTaper', 'footCompensationBy', 'color']) {
    assert.equal(key in fields, false, `${key} stays absent`);
  }
  assert.equal(fields.name, 'Old');
  assert.equal(fields.bottomLayerCount, 4);
  assert.equal(fields.minimumAaAlphaPercent, 100);
  assert.equal(fields.normalExposureSec, 2.5);
  assert.deepEqual(fields.scaleCompensationPct, { x: 0, y: 0, z: 0 });
});

test('invalid values fall back to the defaults; a payload without material throws', () => {
  const fields = materialFieldsFromBundle({
    material: {
      bottomToleranceMm: 'x',
      bottomToleranceTaper: 'curvy',
      footCompensationBy: 'bogus',
      color: 42,
      scaleCompensationPct: { x: 'abc', y: null },
      normalExposureSec: null,
    },
  }, 'Material 3', undefined);
  assert.equal('bottomToleranceMm' in fields, false);
  assert.equal('bottomToleranceTaper' in fields, false);
  assert.equal('footCompensationBy' in fields, false);
  assert.equal('color' in fields, false);
  assert.deepEqual(fields.scaleCompensationPct, { x: 0, y: 0, z: 0 });
  assert.equal(fields.normalExposureSec, 2.5);
  assert.equal(fields.name, 'Material 3');
  assert.throws(() => materialFieldsFromBundle({}, 'x', undefined));
  assert.throws(() => materialFieldsFromBundle(null, 'x', undefined));
});
