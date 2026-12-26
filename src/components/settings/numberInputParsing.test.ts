import assert from 'node:assert/strict';
import test from 'node:test';

import { isTypedTextAccepted, normalizeNumberText } from './numberInputParsing';

test('a minus sign is refused unless the field allows negative values', () => {
  assert.equal(isTypedTextAccepted('-', 0), false);
  assert.equal(isTypedTextAccepted('-0.3', 0), false);
  assert.equal(isTypedTextAccepted('1e-1', 0), false);
  assert.equal(isTypedTextAccepted('0.3', 0), true);
});

test('a minus sign is accepted as the first character when min is negative', () => {
  assert.equal(isTypedTextAccepted('-', -5), true);
  assert.equal(isTypedTextAccepted('-0,15', -1), true);
  assert.equal(isTypedTextAccepted('0-1', -5), false);
  assert.equal(isTypedTextAccepted('--1', -5), false);
  assert.equal(isTypedTextAccepted('0.3', -5), true);
});

test('a single decimal comma reads as a point only when asked to', () => {
  assert.equal(normalizeNumberText(' 0,25 ', true), '0.25');
  assert.equal(normalizeNumberText('-0,15', true), '-0.15');
  assert.equal(normalizeNumberText('3,', true), '3.');
  assert.equal(normalizeNumberText('0,25', false), '0,25');
  assert.equal(Number(normalizeNumberText('0,25', false)), Number.NaN);
});

test('several commas or comma plus point stay invalid', () => {
  for (const text of ['1,2,3', '1.000,5', '1,5.2']) {
    assert.ok(Number.isNaN(Number(normalizeNumberText(text, true))), text);
  }
});
