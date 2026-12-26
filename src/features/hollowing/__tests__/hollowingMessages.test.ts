import assert from 'node:assert/strict';
import test from 'node:test';
import type { MessageDescriptor } from '@lingui/core';
import { hiveOutcomeMessage, openFaceOutcomeMessage } from '../hollowingMessages';
import { localeFormat } from '@/utils/localeNumber';

// Fills the source text's placeholders, the way an untranslated catalog would.
const translate = (descriptor: MessageDescriptor) => (descriptor.message ?? '').replace(
  /\{(\w+)\}/g,
  (_, name: string) => String((descriptor.values as Record<string, unknown>)[name]),
);

const noCavity = { status: 'no_cavity_at_face', cavityDepthMm: 3.69, reachMm: 3.3, cutDepthMm: 0 };

// App test R7 (tests/r7_app 46): the German panel read "3.7 mm … (3.3 mm)".
test('open-face depths use the locale decimal separator', () => {
  const de = openFaceOutcomeMessage(noCavity, translate, localeFormat('de'));
  assert.ok(de?.includes('3,7 mm'), de ?? '');
  assert.ok(de?.includes('(3,3 mm)'), de ?? '');
  const en = openFaceOutcomeMessage(noCavity, translate, localeFormat('en'));
  assert.ok(en?.includes('3.7 mm') && en.includes('(3.3 mm)'), en ?? '');
  const cut = openFaceOutcomeMessage({ ...noCavity, status: 'opened_flat_cut', cutDepthMm: 1.25 }, translate, localeFormat('fr'));
  assert.ok(cut?.includes('1,3 mm') || cut?.includes('1,2 mm'), cut ?? '');
  assert.equal(openFaceOutcomeMessage({ ...noCavity, status: 'opened_through_ceiling' }, translate, localeFormat('de')), null);
});

// Codex R8 1/5: the user learns why the hive was dropped and how much resin it would have cost.
test('hive outcome names the filled share and a refused punch', () => {
  const filled = hiveOutcomeMessage({ status: 'filled_too_much', filledShare: 0.638 }, translate);
  assert.ok(filled?.includes('64 % of the cavity') && filled.includes('Move the holes'), filled ?? '');
  assert.match(hiveOutcomeMessage({ status: 'punch_refused' }, translate) ?? '', /could not be punched.*Nothing was changed/);
  assert.equal(hiveOutcomeMessage({ status: 'applied', filledShare: 0 }, translate), null);
  const rounded = hiveOutcomeMessage({ status: 'filled_too_much', filledShare: -0.00003 }, translate);
  assert.ok(rounded?.includes(' 0 % of the cavity') && !rounded.includes('-'), rounded ?? '');
});
