import assert from 'node:assert/strict';
import test from 'node:test';

import { presetDisplayDefaultsForFormatChange } from '../outputFormatUtils';

const preset = { outputFormat: '.goo', formatVersion: 'v3.0', settingsMode: 'tilting' };

test('switching back to the preset format restores the preset version and mode', () => {
  const current = { outputFormat: '.lumen', formatVersion: 'v1', settingsMode: 'standard' };
  assert.deepEqual(
    presetDisplayDefaultsForFormatChange(current, { outputFormat: '.goo' }, preset),
    { formatVersion: 'v3.0', settingsMode: 'tilting' },
  );
});

test('a version or mode named in the same edit is kept', () => {
  const current = { outputFormat: '.lumen', formatVersion: 'v1', settingsMode: 'standard' };
  assert.deepEqual(
    presetDisplayDefaultsForFormatChange(current, { outputFormat: '.goo', formatVersion: 'v1.2' }, preset),
    { settingsMode: 'tilting' },
  );
});

test('no change of format, other fields, or another target format leave the user alone', () => {
  const goo = { outputFormat: '.goo', formatVersion: 'v1.2', settingsMode: 'simple' };
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { outputFormat: '.goo' }, preset), {});
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { formatVersion: 'v3.0' }, preset), {});
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { settingsMode: 'simple' }, preset), {});
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { outputFormat: '.ctb' }, preset), {});
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { outputFormat: '.lumen' }, preset), {});
  assert.deepEqual(presetDisplayDefaultsForFormatChange(goo, { outputFormat: '.ctb' }, null), {});
});

test('a preset without version or mode adds nothing', () => {
  const current = { outputFormat: '.lumen' };
  assert.deepEqual(presetDisplayDefaultsForFormatChange(current, { outputFormat: '.goo' }, { outputFormat: '.goo' }), {});
});
