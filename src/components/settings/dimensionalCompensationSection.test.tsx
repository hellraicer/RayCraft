import assert from 'node:assert/strict';
import test from 'node:test';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '@lingui/react';
import { i18n } from '@/i18n';
import { DimensionalCompensationSection, ReplacementMaterialEditorShell, type MaterialDraft } from './profileFormAtoms';

const draft = (bottomToleranceMm?: number) => ({
  scaleCompensationPct: { x: 0.25, y: 0, z: 0 },
  ...(bottomToleranceMm === undefined ? {} : { bottomToleranceMm }),
}) as unknown as MaterialDraft;

const render = (d: MaterialDraft, reason: string | null) => renderToStaticMarkup(
  <I18nProvider i18n={i18n}>
    <DimensionalCompensationSection draft={d} onChange={() => {}} bottomToleranceBlockedReason={reason} />
  </I18nProvider>,
);

const bottomInput = (html: string) => {
  const label = html.indexOf('Bottom tolerance (mm)');
  assert.ok(label >= 0, 'bottom tolerance field present');
  const input = html.slice(label).match(/<input[^>]*>/);
  assert.ok(input);
  return input[0];
};

test('all four fields are shown and usable when the format supports the ablation', () => {
  const html = render(draft(), null);
  for (const label of ['Shrinkage X (+%)', 'Shrinkage Y (+%)', 'Shrinkage Z (+%)', 'Bottom tolerance (mm)', 'Dimensional Compensation']) {
    assert.ok(html.includes(label), label);
  }
  assert.doesNotMatch(bottomInput(html), /\sdisabled(?:=|(?=\s|>))/);
  assert.ok(!html.includes('bottom-tolerance-blocked'));
});

test('a blocked format disables the bottom tolerance at 0 and says why; shrinkage stays usable', () => {
  const html = render(draft(), 'this output format stores PNG layers.');
  assert.match(bottomInput(html), /\sdisabled(?:=|(?=\s|>))/);
  assert.ok(html.includes('stores PNG layers'));
  assert.ok(html.includes('Shrinkage X (+%)'));
  assert.doesNotMatch(html.slice(html.indexOf('Shrinkage X')).match(/<input[^>]*>/)![0], /\sdisabled(?:=|(?=\s|>))/);
});

test('a stored bottom tolerance on a blocked format stays visible and resettable', () => {
  const html = render(draft(-0.15), 'GOO V5 stores column blocks.');
  const input = bottomInput(html);
  assert.doesNotMatch(input, /\sdisabled(?:=|(?=\s|>))/);
  assert.match(input, /value="-0\.15"/);
  assert.ok(html.includes('set it to 0'));
});

const renderWithNote = (d: MaterialDraft, reason: string | null) => renderToStaticMarkup(
  <I18nProvider i18n={i18n}>
    <DimensionalCompensationSection draft={d} onChange={() => {}} bottomToleranceBlockedReason={reason} bottomTolerancePrinterSideNote />
  </I18nProvider>,
);

test('a NanoDLP printer gets a usable field plus the printer-side compensation note', () => {
  const html = renderWithNote(draft(), null);
  assert.doesNotMatch(bottomInput(html), /\sdisabled(?:=|(?=\s|>))/);
  assert.ok(html.includes('bottom-tolerance-printer-side-note'));
  assert.ok(html.includes('Burn-in Erode'));
  assert.ok(!html.includes('bottom-tolerance-blocked'));
});

test('without the flag, or when blocked, the printer-side note stays hidden', () => {
  assert.ok(!render(draft(), null).includes('bottom-tolerance-printer-side-note'));
  assert.ok(!renderWithNote(draft(), 'multi-tank printers cannot apply it.').includes('bottom-tolerance-printer-side-note'));
});

const renderShell =(tabs: Array<{ id: string; title: string; order: number }>, activeTabId: string, reason: string | null = null) => renderToStaticMarkup(
  <I18nProvider i18n={i18n}>
    <ReplacementMaterialEditorShell
      tabs={tabs}
      activeTabId={activeTabId}
      onActiveTabChange={() => {}}
      draft={draft(-0.15)}
      onDraftChange={() => {}}
      outputFormat=".goo"
      adapter={null}
      localSettingsByOutput={{}}
      onLocalSettingsByOutputChange={() => {}}
      bottomToleranceBlockedReason={reason}
    />
  </I18nProvider>,
);

const TABS = [
  { id: 'simple', title: 'Simple', order: 10 },
  { id: 'meta', title: 'Meta', order: 20 },
  { id: 'anti-aliasing', title: 'Anti-Aliasing', order: 30 },
];

test('the plugin editor shell shows the section on its first tab, with the stored values', () => {
  const html = renderShell(TABS, 'simple');
  assert.ok(html.includes('Dimensional Compensation'));
  assert.ok(html.includes('Shrinkage X (+%)'));
  assert.match(bottomInput(html), /value="-0\.15"/);
});

test('the plugin editor shell passes the blocked reason on to the section', () => {
  const html = renderShell(TABS, 'simple', 'multi-tank printers cannot apply it.');
  assert.ok(html.includes('bottom-tolerance-blocked'));
  assert.ok(html.includes('multi-tank printers cannot apply it.'));
});

test('without any tab the shell shows no compensation section', () => {
  assert.ok(!renderShell([], 'simple').includes('Dimensional Compensation'));
});

// App test R7 (tests/r7_app 67): the German UI showed the NanoDLP note in German but the
// line below it, the field names, help texts and the blocked note in English, because they
// never reached the catalog. The test stub renders <Trans> as English, so this reads the
// compiled catalogs instead.
test('the dimensional compensation section is translated in every language', async () => {
  const { generateMessageId } = await import('@lingui/message-utils/generateMessageId');
  const sources = [
    'NanoDLP can also shrink the burn-in layers (Burn-in Erode / Elephant Foot Compensation in the resin profile). Use only one of the two, or the bottom is corrected twice.',
    'Compensate in one place only: if the printer firmware already applies shrinkage or bottom compensation, leave these at 0, or the part is corrected twice.',
    'Dimensional Compensation',
    'Shrinkage {axisName} (+%)',
    'Enlarges {axisName} by this percentage before slicing: 0.25 prints at 100.25 %. XY scales about the plate centre, Z from the plate.',
    'Bottom tolerance (mm)',
    'Grows (positive) or shrinks (negative) every outline of the bottom and transition layers by this distance, after shrinkage compensation. Structures that would vanish are kept and reported.',
    'Bottom tolerance is not available here: {blockedReason}',
    'A value is stored and the slice will be refused; set it to 0.',
    'multi-tank printers cannot apply it.',
    'this output format stores PNG layers.',
    'GOO V5 stores column blocks.',
  ];
  const { messages: en } = await import('@/locales/en.js') as { messages: Record<string, unknown> };
  for (const source of sources) assert.ok(en[generateMessageId(source)], `en: ${source.slice(0, 30)}`);
  for (const locale of ['de', 'es', 'fr', 'it', 'nl', 'pt', 'cs', 'sk']) {
    const { messages } = await import(`@/locales/${locale}.js`) as { messages: Record<string, unknown> };
    for (const source of sources) {
      const id = generateMessageId(source);
      assert.ok(messages[id], `${locale}: ${source.slice(0, 30)}`);
      assert.notDeepEqual(messages[id], en[id], `${locale} differs from English: ${source.slice(0, 30)}`);
    }
  }
});

test('every blocked reason the profile check gives has a translation', async () => {
  const { bottomToleranceBlockedReason } = await import('@/features/profiles/dimensionalCompensation');
  const { generateMessageId } = await import('@lingui/message-utils/generateMessageId');
  const { messages: de } = await import('@/locales/de.js') as { messages: Record<string, unknown> };
  const base = { outputFormat: '.goo', formatVersion: 'v3', usesPngLayers: false, isMultiTank: false };
  const reasons = [
    bottomToleranceBlockedReason({ ...base, isMultiTank: true }),
    bottomToleranceBlockedReason({ ...base, outputFormat: '.zip', usesPngLayers: true }),
    bottomToleranceBlockedReason({ ...base, formatVersion: 'v5.1' }),
  ];
  for (const reason of reasons) {
    assert.ok(reason);
    assert.ok(de[generateMessageId(reason)], `translated: ${reason}`);
  }
});
