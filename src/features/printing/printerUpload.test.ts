import assert from 'node:assert/strict';
import test from 'node:test';
import { readyPlateIdAfterUpload, requiresUploadConfirmation, resolveUploadFileName } from '@/features/printing/printerUpload';

test('resolveUploadFileName keeps the artifact extension', () => {
  assert.equal(resolveUploadFileName('part.goo', 'ctb'), 'part.goo');
  assert.equal(resolveUploadFileName('part.ctb', 'goo'), 'part.ctb');
});

test('resolveUploadFileName takes the output format extension only when the name has none', () => {
  assert.equal(resolveUploadFileName('part', 'goo'), 'part.goo');
  assert.equal(resolveUploadFileName('part', '.ctb'), 'part.ctb');
  assert.equal(resolveUploadFileName('part', null), 'part');
});

test('no plate is ready, and nothing auto-starts, before the printer confirmed the file', () => {
  assert.equal(readyPlateIdAfterUpload(false, 1234), null);
  assert.equal(readyPlateIdAfterUpload(true, 1234), 1234);
});

test('only SDCP uploads require the printer to confirm the file', () => {
  assert.equal(requiresUploadConfirmation('sdcp'), true);
  assert.equal(requiresUploadConfirmation(' SDCP '), true);
  assert.equal(requiresUploadConfirmation('athena'), false);
  assert.equal(requiresUploadConfirmation('nanodlp'), false);
  assert.equal(requiresUploadConfirmation(undefined), false);
});

test('modes without confirmation keep the resolved plate', () => {
  assert.equal(readyPlateIdAfterUpload(false, 1234, false), 1234);
  assert.equal(readyPlateIdAfterUpload(false, 1234, true), null);
});
