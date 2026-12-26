import assert from 'node:assert/strict';
import test from 'node:test';
import type { MessageDescriptor } from '@lingui/core';

import { FootCalibrationError, FootCalibrationOverlapError } from '@/features/calibration/footCalibration';
import { formatSliceFailureMessage, resolveSliceRunStop, sliceErrorText } from '@/features/slicing/sliceFailure';

const translate = (descriptor: MessageDescriptor) => descriptor.message ?? descriptor.id;

function abortError(): Error {
  const error = new Error('The operation was aborted.');
  error.name = 'AbortError';
  return error;
}

test('every slice error ends the run in a closable state with a message (R8-5)', () => {
  const errors: unknown[] = [
    new Error('Native slicer crashed'),
    'invoke rejected with a string',
    { message: 'plain object error' },
    new FootCalibrationOverlapError(),
    { code: 'foot-calibration-overlap' },
    new Error('   '),
    null,
    undefined,
    42,
    {},
  ];
  for (const error of errors) {
    const stop = resolveSliceRunStop(translate, error);
    assert.equal(stop.stage, 'failed', String(error));
    assert.equal(stop.phase, 'Failed');
    assert.ok(stop.message && stop.message.trim().length > 0, `message for ${String(error)}`);
  }
});

test('an abort ends the run as cancelled without an error message', () => {
  assert.deepEqual(resolveSliceRunStop(translate, abortError()), {
    stage: 'cancelled',
    phase: 'Cancelled',
    message: null,
  });
});

test('the error text comes from the error itself, or a generic text', () => {
  assert.equal(formatSliceFailureMessage(translate, new Error(' Out of memory ')), 'Out of memory');
  assert.equal(formatSliceFailureMessage(translate, 'os error 112'), 'os error 112');
  assert.equal(formatSliceFailureMessage(translate, { message: 'from IPC' }), 'from IPC');
  assert.equal(formatSliceFailureMessage(translate, null), 'Unknown slicing error.');
  assert.equal(formatSliceFailureMessage(translate, new Error('')), 'Unknown slicing error.');
  assert.equal(sliceErrorText({ message: 7 }), '');
});

test('every foot calibration refusal gets its own remedy, also from the engine text (R8-5 review)', () => {
  const cases: Array<[unknown, RegExp]> = [
    [new FootCalibrationError('foot-calibration-renamed'), /original name/],
    [new FootCalibrationError('foot-calibration-tilted'), /flat on the plate/],
    [new FootCalibrationError('foot-calibration-scaled'), /must not be scaled/],
    [new FootCalibrationError('foot-calibration-mode'), /"Foot compensation by" to Slicer/],
    ['Slicing failed: invalid compensation: foot-calibration-zone-occupied: calibration zone 3 on layer 1: …', /within 2 mm/],
  ];
  for (const [error, pattern] of cases) {
    const stop = resolveSliceRunStop(translate, error);
    assert.equal(stop.stage, 'failed');
    assert.match(stop.message ?? '', pattern);
  }
});

test('overlapping foot calibration zones get an understandable remedy, not the raw text', () => {
  for (const error of [new FootCalibrationOverlapError(), { code: 'foot-calibration-overlap', message: 'x' }]) {
    const text = formatSliceFailureMessage(translate, error);
    assert.match(text, /too close together/);
    assert.match(text, /90° steps \(0°, 90°, 180°, 270°\)/);
    assert.match(text, /2 mm/);
    assert.doesNotMatch(text, /Foot calibration zones overlap/);
  }
});
