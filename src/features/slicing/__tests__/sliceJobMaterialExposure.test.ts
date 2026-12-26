import assert from 'node:assert/strict';
import test from 'node:test';

import { assembleSliceJob, describeSliceJobModel, resolveSliceJobMaterialExposure } from '../sliceJobAssembly';
import { cubeModel } from './helpers/captureAppSliceJob';
import { MATERIALS, PRINTERS, appMaterial, material } from './helpers/sliceJobFixtures';

/**
 * RayCraft R9-5 (B1): the stats card showed the material's top-level exposure
 * (2.5 s / 28 s) while GOO/CTB files got the plugin field defaults (2 s / 25 s).
 * The values the UI reads must be the ones the job carries to the encoder.
 */

for (const printer of PRINTERS) {
  for (const fixture of MATERIALS) {
    test(`shown exposure equals the job's: ${printer.label}, material ${fixture.label}`, () => {
      const printerProfile = printer.appPrinter();
      const materialProfile = appMaterial(printerProfile, material(fixture));
      const job = assembleSliceJob({
        printerProfile,
        materialProfile,
        scene: { totalLayers: 10, tallestObjectHeightMm: 1, models: [describeSliceJobModel(cubeModel('c', 1))] },
      });
      const jobMaterial = (JSON.parse(job.metadataJson) as { material: Record<string, unknown> }).material;
      const shown = resolveSliceJobMaterialExposure({ printerProfile, materialProfile });
      assert.equal(shown.normalExposureSec, jobMaterial.normalExposureSec);
      assert.equal(shown.bottomExposureSec, jobMaterial.bottomExposureSec);
      assert.equal(shown.bottomLayerCount, jobMaterial.bottomLayerCount);
    });
  }
}

test('a GOO material without stored plugin values shows the plugin defaults, as the file gets them', () => {
  const printerProfile = PRINTERS[0].appPrinter();
  const materialProfile = appMaterial(printerProfile, {
    ...material({ label: 'b1', ditherEnabled: false }),
    normalExposureSec: 2.5,
    bottomExposureSec: 28,
  });
  const shown = resolveSliceJobMaterialExposure({ printerProfile, materialProfile });
  assert.equal(shown.normalExposureSec, 2);
  assert.equal(shown.bottomExposureSec, 25);
});
