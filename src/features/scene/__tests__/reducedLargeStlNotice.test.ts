import assert from 'node:assert/strict';
import test from 'node:test';
import { i18n, type MessageDescriptor } from '@lingui/core';

import { reducedLargeStlNotice, reducedStlImportFrom, reportReducedLargeStl } from '../sceneImportMessages';

i18n.loadAndActivate({ locale: 'en', messages: {} });
const translate = (descriptor: MessageDescriptor) => i18n._(descriptor);
const digits = (text: string) => text.replace(/[^0-9]/g, '');

test('a single reduced STL names the file, the original and loaded counts and the slicing consequence', () => {
  const text = reportReducedLargeStl(
    [{ name: 'big.stl', originalTriangleCount: 9_000_000, loadedTriangleCount: 4_100_000 }],
    translate,
  );
  assert.match(text, /big\.stl/);
  assert.ok(digits(text).includes('9000000'));
  assert.ok(digits(text).includes('4100000'));
  assert.match(text, /Slicing and export also use the reduced mesh/);
});

test('several reduced STL files are bundled into one message', () => {
  const text = reportReducedLargeStl(
    [
      { name: 'a.stl', originalTriangleCount: 5_000_000, loadedTriangleCount: 4_000_000 },
      { name: 'b.stl', originalTriangleCount: 9_000_000, loadedTriangleCount: 4_200_000 },
    ],
    translate,
  );
  assert.match(text, /^2 very large STL files/);
  assert.match(text, /a\.stl/);
  assert.match(text, /b\.stl/);
  assert.match(text, /Slicing and export also use the reduced meshes/);
});

test('without a reduction there is no notice', () => {
  assert.equal(reducedStlImportFrom('small.stl', undefined), null);
  assert.equal(reducedStlImportFrom('small.stl', null), null);
  assert.equal(reducedLargeStlNotice([], translate), null);
  const item = reducedStlImportFrom('big.stl', { originalTriangleCount: 9_000_000, previewTriangleCount: 4_000_000 });
  assert.deepEqual(item, { name: 'big.stl', originalTriangleCount: 9_000_000, loadedTriangleCount: 4_000_000 });
  assert.match(reducedLargeStlNotice([item!], translate) ?? '', /big\.stl/);
});

test('the import hook builds the notice only through these helpers', async () => {
  const { readFileSync } = await import('node:fs');
  const source = readFileSync('src/features/scene/useSceneCollectionManager.ts', 'utf8');
  assert.match(source, /reducedStlImportFrom\(file\.name, geom\.nativePreview\)/);
  assert.match(source, /const reducedNotice = reducedLargeStlNotice\(reducedStlImports, _\)/);
  assert.doesNotMatch(source, /reportReducedLargeStl\(/);
});
