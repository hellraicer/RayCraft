import assert from 'node:assert/strict';
import test from 'node:test';

import { bottomToleranceBlockedReason } from '../dimensionalCompensation';
import {
  outputFormatSupportsBottomTolerance,
  outputFormatUsesPngLayers,
} from '@/features/slicing/formats/registry';

const base = { outputFormat: '.goo', formatVersion: 'v3.0', usesPngLayers: false, isMultiTank: false };

/** What the profile editor passes for a printer's output format. */
const reasonFor = (outputFormat: string | null, formatVersion: string | null = null, isMultiTank = false) =>
  bottomToleranceBlockedReason({
    outputFormat,
    formatVersion,
    usesPngLayers: outputFormatUsesPngLayers(outputFormat),
    bottomToleranceSupported: outputFormatSupportsBottomTolerance(outputFormat),
    isMultiTank,
  });

test('GOO V1.2 / V3.0, CTB and the other raw-mask formats can apply a bottom tolerance', () => {
  assert.equal(bottomToleranceBlockedReason(base), null);
  assert.equal(bottomToleranceBlockedReason({ ...base, formatVersion: 'v1.2' }), null);
  assert.equal(bottomToleranceBlockedReason({ ...base, outputFormat: '.ctb', formatVersion: null }), null);
  assert.equal(bottomToleranceBlockedReason({ ...base, outputFormat: '.azf', formatVersion: 'pwsz' }), null);
});

test('PNG-layer formats without the flag, GOO V5 and multi-tank printers are blocked', () => {
  assert.match(bottomToleranceBlockedReason({ ...base, outputFormat: '.nanodlp', usesPngLayers: true }) ?? '', /PNG/);
  assert.match(bottomToleranceBlockedReason({ ...base, outputFormat: '.zip', usesPngLayers: true, bottomToleranceSupported: false }) ?? '', /PNG/);
  assert.match(bottomToleranceBlockedReason({ ...base, formatVersion: 'v5.1' }) ?? '', /V5/);
  assert.match(bottomToleranceBlockedReason({ ...base, isMultiTank: true }) ?? '', /multi-tank/);
});

test('the bottomToleranceSupported flag lifts only the PNG-layer block', () => {
  assert.equal(bottomToleranceBlockedReason({ ...base, outputFormat: '.nanodlp', usesPngLayers: true, bottomToleranceSupported: true }), null);
  assert.match(
    bottomToleranceBlockedReason({ ...base, outputFormat: '.nanodlp', usesPngLayers: true, bottomToleranceSupported: true, isMultiTank: true }) ?? '',
    /multi-tank/,
  );
});

test('a V5 version string only blocks GOO', () => {
  assert.equal(bottomToleranceBlockedReason({ ...base, outputFormat: '.ctb', formatVersion: 'v5.1' }), null);
});

test('through the format registry: NanoDLP is free, other PNG-layer formats stay blocked, GOO/CTB unchanged', () => {
  assert.equal(outputFormatSupportsBottomTolerance('.nanodlp'), true);
  assert.equal(reasonFor('.nanodlp'), null);
  // Formats without a builtin definition count as PNG layers and carry no flag.
  for (const format of ['.zip', '.lys', '.png-stack', null]) {
    assert.equal(outputFormatSupportsBottomTolerance(format), false, String(format));
    assert.match(reasonFor(format) ?? '', /PNG/, String(format));
  }
  assert.equal(reasonFor('.goo', 'v3.0'), null);
  assert.equal(reasonFor('.ctb'), null);
  assert.match(reasonFor('.goo', 'v5.0') ?? '', /V5/);
  assert.match(reasonFor('.goo', 'v3.0', true) ?? '', /multi-tank/);
  assert.equal(outputFormatSupportsBottomTolerance('.goo'), false);
  assert.equal(outputFormatSupportsBottomTolerance('.ctb'), false);
});
